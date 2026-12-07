use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::crx;
use super::extensions_round::{Round, under};
use super::staging::{self, Journal, Owned, valid_extension_id};

pub const LIST: &str = "ac_extensions_list";
pub const INSTALL: &str = "ac_extensions_install";
pub const INSTALL_CRX: &str = "ac_extensions_install_crx";
pub const RELOAD: &str = "ac_extensions_reload";
pub const UNINSTALL: &str = "ac_extensions_uninstall";
pub const NOT_INSTALLED: &str = "No such extension";

pub trait ExtensionHost: Send + Sync {
    fn profiles(&self) -> Vec<String>;

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String>;

    fn install(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        self.call(profile, service, args)
    }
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
    let profiles = host.profiles();
    let mut round = Round::new(host, journal, plugin, &owned_root);
    for profile in &profiles {
        round.profile(profile, wanted, keep);
    }
    round.finish(wanted);
    round.out
}

pub const ROLLED_BACK: &str =
    "another profile couldn't take the update, so this profile went back to the last copy";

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
                if staging::restore(&item.path) {
                    let loaded = mine
                        .map(|commit| &commit.owned)
                        .chain(unanswered.iter().filter(|owned| owned.name == item.name));
                    for owned in loaded.filter(|owned| !owned.crx) {
                        self.reload_back(owned);
                    }
                }
                continue;
            }
            staging::confirm(&item.path);
            for commit in mine {
                match self.journal.lock().record(commit.owned.clone()) {
                    Ok(()) if commit.refreshed => self.out.reloaded.push(commit.owned.clone()),
                    Ok(()) => {}
                    Err(problem) => self.out.problems.push(problem),
                }
            }
        }
    }

    fn reload_back(&mut self, owned: &Owned) {
        let reply = self
            .host
            .call(&owned.profile, RELOAD, json!({ "id": owned.id }));
        let problem = match reply {
            Ok(_) => ROLLED_BACK.to_owned(),
            Err(error) => format!("{ROLLED_BACK}, but reloading it failed ({error})"),
        };
        self.problem(&owned.profile, &owned.name, &problem);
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

pub fn finish_staging(wanted: &[Wanted], synced: &Synced) {
    for item in wanted {
        if synced.unsettled.contains(&item.name) || synced.failed.contains(&item.name) {
            staging::restore(&item.path);
        } else {
            staging::confirm(&item.path);
        }
    }
}
