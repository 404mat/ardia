use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::crx;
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
    pub problems: Vec<String>,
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

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn under(base: &Path, loaded: &str) -> bool {
    let trimmed = |text: &str| {
        text.strip_prefix("/private")
            .filter(|rest| rest.starts_with("/var/") || rest.starts_with("/tmp/"))
            .unwrap_or(text)
            .to_owned()
    };
    !loaded.is_empty() && Path::new(&trimmed(loaded)).starts_with(trimmed(&path_text(base)))
}

fn installed_id(reply: &Value) -> Result<String, String> {
    if reply.get("canceled").and_then(Value::as_bool) == Some(true) {
        return Err("the install was canceled".into());
    }
    reply
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_extension_id(id))
        .map(str::to_owned)
        .ok_or_else(|| "the extension didn't load".into())
}

struct Round<'a> {
    host: &'a dyn ExtensionHost,
    journal: &'a Mutex<Journal>,
    plugin: &'a str,
    owned_root: &'a Path,
    out: Synced,
}

pub const ALREADY_HAD: &str = "you already had this extension, so the plugin leaves it alone";
pub const OTHER_ID: &str = "the updated package has a different extension id";

impl Round<'_> {
    fn problem(&mut self, profile: &str, wanted: &Wanted, problem: &str) {
        self.out
            .problems
            .push(format!("{} in {profile}: {problem}", wanted.name));
    }

    fn install_crx(
        &mut self,
        profile: &str,
        wanted: &Wanted,
        expected: &str,
        list: &[Listed],
    ) -> Result<(), String> {
        let id = self
            .host
            .call(
                profile,
                INSTALL_CRX,
                json!({ "path": path_text(&wanted.path) }),
            )
            .and_then(|reply| installed_id(&reply))?;
        if id == expected {
            return Ok(());
        }
        if !list.iter().any(|item| item.id == id) {
            let _ = self.host.call(profile, UNINSTALL, json!({ "id": id }));
        }
        Err(
            "the engine installed a different extension than the package names, so it was removed"
                .into(),
        )
    }

    fn install(&mut self, profile: &str, wanted: &Wanted, list: &[Listed]) {
        let installed = if wanted.crx {
            crx::id_from_file(&wanted.path).and_then(|expected| {
                if list.iter().any(|item| item.id == expected) {
                    return Err(ALREADY_HAD.to_owned());
                }
                self.install_crx(profile, wanted, &expected, list)
                    .map(|()| expected)
            })
        } else {
            crx::id_from_manifest_key(&wanted.path).and_then(|expected| {
                if let Some(expected) = expected
                    && let Some(item) = list.iter().find(|item| item.id == expected)
                    && !under(self.owned_root, &item.path)
                {
                    return Err(ALREADY_HAD.to_owned());
                }
                self.host
                    .call(profile, INSTALL, json!({ "path": path_text(&wanted.path) }))
                    .and_then(|reply| installed_id(&reply))
            })
        };
        let id = match installed {
            Ok(id) => id,
            Err(problem) => return self.problem(profile, wanted, &problem),
        };
        let preexisting = list.iter().find(|item| item.id == id);
        let ours = preexisting.is_none_or(|item| !wanted.crx && under(self.owned_root, &item.path));
        if !ours {
            return self.problem(profile, wanted, ALREADY_HAD);
        }
        let owned = Owned {
            plugin: self.plugin.to_owned(),
            name: wanted.name.clone(),
            profile: profile.to_owned(),
            id,
            digest: wanted.digest.clone(),
        };
        match self.journal.lock().record(owned.clone()) {
            Ok(()) => self.out.installed.push(owned),
            Err(problem) => self.out.problems.push(problem),
        }
    }

    fn refresh(&mut self, profile: &str, wanted: &Wanted, owned: Owned, list: &[Listed]) {
        let reply = if wanted.crx {
            crx::id_from_file(&wanted.path).and_then(|expected| {
                if expected != owned.id {
                    return Err(OTHER_ID.to_owned());
                }
                self.install_crx(profile, wanted, &expected, list)
            })
        } else {
            self.host
                .call(profile, RELOAD, json!({ "id": owned.id }))
                .map(|_| ())
        };
        if let Err(problem) = reply {
            self.out
                .problems
                .push(format!("{} in {profile}: {problem}", wanted.name));
            return;
        }
        let owned = Owned {
            digest: wanted.digest.clone(),
            ..owned
        };
        match self.journal.lock().record(owned.clone()) {
            Ok(()) => self.out.reloaded.push(owned),
            Err(problem) => self.out.problems.push(problem),
        }
    }

    fn remove(&mut self, owned: &Owned, list: Option<&[Listed]>) {
        let present = list.is_none_or(|list| list.iter().any(|item| item.id == owned.id));
        if present
            && let Err(problem) =
                self.host
                    .call(&owned.profile, UNINSTALL, json!({ "id": owned.id }))
            && !(list.is_none() && problem.contains(NOT_INSTALLED))
        {
            self.out
                .problems
                .push(format!("{} in {}: {problem}", owned.name, owned.profile));
            return;
        }
        let gone = self.journal.lock().forget(|known| known != owned);
        match gone {
            Ok(_) => self.out.removed.push(owned.clone()),
            Err(problem) => self.out.problems.push(problem),
        }
    }

    fn profile(&mut self, profile: &str, wanted: &[Wanted], keep: &BTreeSet<String>) {
        let list = match listed(self.host, profile) {
            Ok(list) => list,
            Err(problem) => {
                self.out
                    .problems
                    .push(format!("couldn't list extensions in {profile}: {problem}"));
                return;
            }
        };
        for item in wanted {
            let owned = self
                .journal
                .lock()
                .find(self.plugin, &item.name, profile)
                .cloned();
            match owned {
                Some(owned) if list.iter().any(|listed| listed.id == owned.id) => {
                    if owned.digest != item.digest {
                        self.refresh(profile, item, owned, &list);
                    }
                }
                Some(owned) => {
                    let _ = self.journal.lock().forget(|known| *known != owned);
                    self.install(profile, item, &list);
                }
                None => self.install(profile, item, &list),
            }
        }
        let stale: Vec<Owned> = self
            .journal
            .lock()
            .of(self.plugin)
            .into_iter()
            .filter(|owned| owned.profile == profile)
            .filter(|owned| !keep.contains(&owned.name))
            .filter(|owned| wanted.iter().all(|item| item.name != owned.name))
            .collect();
        for owned in stale {
            self.remove(&owned, Some(&list));
        }
    }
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
    let mut round = Round {
        host,
        journal,
        plugin,
        owned_root: &owned_root,
        out: Synced::default(),
    };
    for profile in &profiles {
        round.profile(profile, wanted, keep);
    }
    round.out
}

pub const PROFILE_NOT_LOADED: &str =
    "its profile isn't loaded, so the extension stays recorded until it is";

pub fn remove_all(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    data_dir: &Path,
    plugin: &str,
) -> Synced {
    let profiles = host.profiles();
    let owned = journal.lock().of(plugin);
    let mut round = Round {
        host,
        journal,
        plugin,
        owned_root: Path::new(""),
        out: Synced::default(),
    };
    for entry in owned {
        if profiles.contains(&entry.profile) {
            let list = listed(host, &entry.profile).ok();
            round.remove(&entry, list.as_deref());
        } else {
            round.out.problems.push(format!(
                "{} in {}: {PROFILE_NOT_LOADED}",
                entry.name, entry.profile
            ));
        }
    }
    if journal.lock().of(plugin).is_empty()
        && let Some(dir) = staging::plugin_dir(data_dir, plugin)
        && dir.exists()
        && let Err(error) = std::fs::remove_dir_all(&dir)
    {
        round
            .out
            .problems
            .push(format!("couldn't remove {}: {error}", dir.display()));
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
        .all()
        .iter()
        .map(|owned| owned.plugin.clone())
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
                && journal.lock().of(&name).is_empty()
            {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    out
}
