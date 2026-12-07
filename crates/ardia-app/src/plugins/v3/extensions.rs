use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::crx;
use super::extensions_round::{Round, now_ms, same_path, under};
use super::staging::{self, Journal, Owned, valid_extension_id};

pub const LIST: &str = "ac_extensions_list";
pub const INSTALL: &str = "ac_extensions_install";
pub const INSTALL_CRX: &str = "ac_extensions_install_crx";
pub const RELOAD: &str = "ac_extensions_reload";
pub const UNINSTALL: &str = "ac_extensions_uninstall";
pub const NOT_INSTALLED: &str = "No such extension";
pub const MOVED_FOLDER: &str = "The extension no longer loads from the expected folder";

pub trait ExtensionHost: Send + Sync {
    fn profiles(&self) -> Vec<String>;

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String>;

    fn install(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        self.call(profile, service, args)
    }

    fn install_at(
        &self,
        profile: &str,
        service: &str,
        _slot: &str,
        args: Value,
    ) -> Result<Value, String> {
        self.install(profile, service, args)
    }

    fn reload(&self, profile: &str, id: &str, path: &str) -> Result<Value, String> {
        self.call(profile, RELOAD, reload_args(id, path))
    }
}

pub fn reload_args(id: &str, path: &str) -> Value {
    json!({ "id": id, "path": path })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    pub path: PathBuf,
    pub crx: bool,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub path: String,
    pub name: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Synced {
    pub installed: Vec<Owned>,
    pub reloaded: Vec<Owned>,
    pub removed: Vec<Owned>,
    pub failed: Vec<String>,
    pub problems: Vec<String>,
    pub unsettled: BTreeSet<String>,
}

pub fn listed(host: &dyn ExtensionHost, profile: &str) -> Result<Vec<Listed>, String> {
    let reply = host.call(profile, LIST, json!({}))?;
    Ok(reply
        .get("extensions")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let text = |key: &str| {
                        item.get(key)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned()
                    };
                    let id = text("id");
                    valid_extension_id(&id).then(|| Listed {
                        id,
                        path: text("path"),
                        name: text("name"),
                        enabled: item.get("enabled").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

pub const ALREADY_HAD: &str = "you already had this extension, so the plugin leaves it alone";
pub const OTHER_ID: &str = "the updated package has a different extension id";
pub const NO_ANSWER: &str = "the engine didn't answer";

pub fn no_answer(service: &str) -> String {
    format!("{NO_ANSWER} {service} in time")
}

pub fn timed_out(problem: &str) -> bool {
    problem.starts_with(NO_ANSWER)
}

pub fn sync(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    data_dir: &Path,
    plugin: &str,
    wanted: &[Wanted],
    keep: &BTreeSet<String>,
) -> Synced {
    let Some(owned_root) = staging::plugin_dir(data_dir, plugin) else {
        return Synced {
            problems: vec![format!("{plugin:?} isn't a plugin id")],
            ..Synced::default()
        };
    };
    sweep_attempts(&owned_root, journal);
    let profiles = host.profiles();
    let mut round = Round::new(host, journal, plugin, &owned_root);
    let (owing, wanted): (Vec<Wanted>, Vec<Wanted>) = wanted.iter().cloned().partition(|item| {
        let path = super::extensions_round::path_text(&item.path);
        journal.lock().owes_rollback(&path)
    });
    let mut keep = keep.clone();
    for item in &owing {
        keep.insert(item.name.clone());
        round.out.unsettled.insert(item.name.clone());
        round
            .out
            .problems
            .push(format!("{}: {ROLLBACK_WAITS}", item.name));
    }
    for profile in &profiles {
        round.profile(profile, &wanted, &keep);
    }
    round.finish(&wanted);
    round.out
}

pub const ROLLED_BACK: &str =
    "another profile couldn't take the update, so this profile went back to the last copy";
pub const ROLLBACK_WAITS: &str = "the engine reloads it once its earlier reload finishes";
pub const ROLLBACK_SKIPPED: &str =
    "the extension no longer loads from the plugin's folder, so Ardia leaves it alone";
pub const STILL_RELOADING: &str = "the engine is still reloading it, so Ardia waits for that";
pub const ATTEMPTS: &str = ".attempts";

static ATTEMPT_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn snapshot_crx(owned_root: &Path, name: &str, target: &Path) -> Result<PathBuf, String> {
    let bytes = std::fs::read(target).map_err(|error| error.to_string())?;
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let dir = owned_root.join(ATTEMPTS);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let seq = ATTEMPT_SEQ.fetch_add(1, Ordering::Relaxed);
    let file = dir.join(format!("{name}-{digest}-{}-{seq}.crx", now_ms()));
    super::bridge_shim::write_new(&file, &bytes).map_err(|error| error.to_string())?;
    Ok(file)
}

pub fn drop_attempt(file: &Path) {
    let ours = file
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == ATTEMPTS);
    if ours {
        let _ = std::fs::remove_file(file);
    }
}

pub fn sweep_attempts(owned_root: &Path, journal: &Mutex<Journal>) {
    if owned_root.as_os_str().is_empty() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(owned_root.join(ATTEMPTS)) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.path();
        if !journal.lock().holds_attempt(&file) {
            drop_attempt(&file);
        }
    }
}

pub fn settle_late(
    journal: &Mutex<Journal>,
    profile: &str,
    path: &str,
    id: Option<&str>,
) -> Result<(), String> {
    let mut journal = journal.lock();
    let attempt = journal.take_attempt(profile, path);
    let landed = journal.landed_late(profile, path, id);
    drop(journal);
    if let Some(attempt) = attempt {
        drop_attempt(&attempt);
    }
    landed
}

pub fn reload_settled(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    profile: &str,
    path: &str,
) -> Option<String> {
    let owed = {
        let mut journal = journal.lock();
        journal.reload_end(profile, path);
        journal.rollback_due(path)?
    };
    if !staging::restore(Path::new(path)) {
        return Some(UNRESTORED.to_owned());
    }
    let mut said: Vec<String> = owed
        .iter()
        .map(|(who, id)| roll_back(host, journal, who, id, path))
        .collect();
    Some(match said.len() {
        0 => RESTORED.to_owned(),
        1 => said.remove(0),
        _ => owed
            .iter()
            .zip(said)
            .map(|((who, _), told)| format!("{who}: {told}"))
            .collect::<Vec<_>>()
            .join("; "),
    })
}

pub const RESTORED: &str = "the last confirmed copy is back";
pub const UNRESTORED: &str = "the last confirmed copy was gone, so nothing rolled back";

fn roll_back(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    profile: &str,
    id: &str,
    path: &str,
) -> String {
    let ours = journal.lock().owns(profile, id)
        && listed(host, profile).is_ok_and(|list| {
            list.iter()
                .any(|item| item.id == id && same_path(&item.path, Path::new(path)))
        });
    if !ours {
        return ROLLBACK_SKIPPED.to_owned();
    }
    if !journal.lock().reload_begin(profile, path, id) {
        return format!("{ROLLED_BACK}, but {STILL_RELOADING}");
    }
    let reply = host.reload(profile, id, path);
    if !matches!(&reply, Err(problem) if timed_out(problem)) {
        journal.lock().reload_end(profile, path);
    }
    match reply {
        Ok(_) => ROLLED_BACK.to_owned(),
        Err(error) => format!("{ROLLED_BACK}, but reloading it failed ({error})"),
    }
}

impl Round<'_> {
    fn finish(&mut self, wanted: &[Wanted]) {
        let commits = std::mem::take(&mut self.commits);
        let unanswered = std::mem::take(&mut self.unanswered);
        for item in wanted {
            let broken =
                self.out.unsettled.contains(&item.name) || self.out.failed.contains(&item.name);
            let mine = commits
                .iter()
                .filter(|commit| commit.owned.name == item.name);
            if broken {
                let loaded: Vec<Owned> = mine
                    .map(|commit| &commit.owned)
                    .chain(unanswered.iter().filter(|owned| owned.name == item.name))
                    .filter(|owned| !owned.crx)
                    .cloned()
                    .collect();
                self.roll_back(&item.path, loaded);
                continue;
            }
            if let Err(problem) = staging::confirm(&item.path) {
                self.out.failed.push(item.name.clone());
                self.out.problems.push(format!("{}: {problem}", item.name));
                continue;
            }
            for commit in mine {
                match self.journal.lock().record(commit.owned.clone()) {
                    Ok(()) if commit.refreshed => self.out.reloaded.push(commit.owned.clone()),
                    Ok(()) => {}
                    Err(problem) => self.out.problems.push(problem),
                }
            }
        }
    }

    fn roll_back(&mut self, target: &Path, loaded: Vec<Owned>) {
        let path = super::extensions_round::path_text(target);
        if self.journal.lock().reloading_anywhere(&path) {
            let owed = loaded
                .iter()
                .map(|owned| (owned.profile.clone(), owned.id.clone()))
                .collect();
            self.journal.lock().owe_rollback(&path, owed);
            let waits = format!("{ROLLED_BACK}; {ROLLBACK_WAITS}");
            for owned in &loaded {
                self.problem(&owned.profile, &owned.name, &waits);
            }
            return;
        }
        if !staging::restore(target) {
            return;
        }
        for owned in &loaded {
            let problem = match self.reload_call(&owned.profile, &owned.id, &path) {
                Ok(_) => ROLLED_BACK.to_owned(),
                Err(error) => format!("{ROLLED_BACK}, but reloading it failed ({error})"),
            };
            self.problem(&owned.profile, &owned.name, &problem);
        }
    }
}

pub const PROFILE_NOT_LOADED: &str =
    "its profile isn't loaded, so the extension stays recorded until it is";
pub const UNLISTED: &str = "the engine couldn't list extensions, so the record stays until it can";

pub fn remove_all(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    data_dir: &Path,
    plugin: &str,
) -> Synced {
    let profiles = host.profiles();
    let owned = journal.lock().of(plugin);
    let waiting: BTreeSet<String> = journal
        .lock()
        .pending_of(plugin)
        .into_iter()
        .map(|pending| pending.profile)
        .collect();
    let owned_root = staging::plugin_dir(data_dir, plugin).unwrap_or_default();
    sweep_attempts(&owned_root, journal);
    let mut round = Round::new(host, journal, plugin, &owned_root);
    let mut lists: BTreeMap<String, Result<Vec<Listed>, String>> = BTreeMap::new();
    let mut list_of = |profile: &str| {
        lists
            .entry(profile.to_owned())
            .or_insert_with(|| listed(host, profile))
            .clone()
    };
    for profile in waiting.iter().filter(|profile| profiles.contains(*profile)) {
        match list_of(profile) {
            Ok(list) => {
                round.reconcile_pending(profile, &[], &list);
            }
            Err(problem) => round
                .out
                .problems
                .push(format!("{profile}: {UNLISTED} ({problem})")),
        }
    }
    for entry in owned {
        if profiles.contains(&entry.profile) {
            match list_of(&entry.profile) {
                Ok(list) => round.remove(&entry, &list),
                Err(problem) => round.out.problems.push(format!(
                    "{} in {}: {UNLISTED} ({problem})",
                    entry.name, entry.profile
                )),
            }
        } else {
            round.out.problems.push(format!(
                "{} in {}: {PROFILE_NOT_LOADED}",
                entry.name, entry.profile
            ));
        }
    }
    if !journal.lock().holds(plugin)
        && !owned_root.as_os_str().is_empty()
        && owned_root.exists()
        && let Err(error) = std::fs::remove_dir_all(&owned_root)
    {
        round
            .out
            .problems
            .push(format!("couldn't remove {}: {error}", owned_root.display()));
    }
    round.out
}

pub fn reconcile_orphans(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    data_dir: &Path,
    keep: &BTreeSet<String>,
) -> Synced {
    let mut out = Synced::default();
    if host.profiles().is_empty() {
        out.problems.push("no profile is loaded yet".into());
        return out;
    }
    let orphans: BTreeSet<String> = journal
        .lock()
        .plugins()
        .into_iter()
        .filter(|plugin| !keep.contains(plugin))
        .collect();
    for plugin in orphans {
        let done = remove_all(host, journal, data_dir, &plugin);
        out.removed.extend(done.removed);
        out.problems.extend(done.problems);
    }
    if let Ok(entries) = std::fs::read_dir(staging::root(data_dir)) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if folder
                && super::manifest::valid_id(&name)
                && !keep.contains(&name)
                && !journal.lock().holds(&name)
            {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    out
}

pub type Foreign = BTreeMap<String, BTreeSet<String>>;

pub fn foreign_ids(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    owned_root: &Path,
) -> Foreign {
    let mut out = Foreign::new();
    for profile in host.profiles() {
        let mine = out.entry(profile.clone()).or_default();
        let Ok(list) = listed(host, &profile) else {
            continue;
        };
        let journal = journal.lock();
        let ours = |id: &str| {
            journal.owns(&profile, id)
                || journal.pending().iter().any(|entry| {
                    entry.profile == profile && entry.expected_id.as_deref() == Some(id)
                })
        };
        mine.extend(
            list.into_iter()
                .filter(|item| !ours(&item.id) && !under(owned_root, &item.path))
                .map(|item| item.id),
        );
    }
    out
}

pub fn vet(
    candidate: &Path,
    installed_at: &Path,
    crx: bool,
    journaled: &BTreeSet<String>,
    foreign: &Foreign,
) -> Result<(), String> {
    let id = if crx {
        crx::id_from_file(candidate)?
    } else {
        crx::unpacked_id(candidate, installed_at)?
    };
    if journaled.iter().any(|known| *known != id) {
        return Err(OTHER_ID.into());
    }
    let everywhere = !foreign.is_empty() && foreign.values().all(|ids| ids.contains(&id));
    if journaled.is_empty() && everywhere {
        return Err(ALREADY_HAD.into());
    }
    Ok(())
}

pub fn finish_staging(wanted: &[Wanted], synced: &Synced) -> Vec<String> {
    let mut problems = Vec::new();
    for item in wanted {
        if synced.unsettled.contains(&item.name) || synced.failed.contains(&item.name) {
            staging::restore(&item.path);
        } else if let Err(problem) = staging::confirm(&item.path) {
            problems.push(format!("{}: {problem}", item.name));
        }
    }
    problems
}
