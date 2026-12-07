use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::extensions::{ExtensionHost, Listed, NOT_INSTALLED, listed};
use super::extensions_identity::{Claim, may_touch};
use super::staging::{Journal, Owned, plugin_dir, root, valid_extension_id, write_atomic};

pub const SET_ENABLED: &str = "ac_extensions_set_enabled";
pub const SUSPENDED_FILE: &str = "suspended.json";
pub const MAX_SUSPENDED_BYTES: u64 = 256 * 1024;
pub const MAX_SUSPENDED: usize = 4096;
pub const TOO_MANY: &str = "Safe Mode can't remember any more paused extensions";
pub const TOO_LARGE: &str =
    "Safe Mode's record of paused extensions would grow past its size limit";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Suspended {
    pub profile: String,
    pub id: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    version: u32,
    suspended: Vec<Suspended>,
}

pub struct Suspensions {
    path: Option<PathBuf>,
    held: BTreeSet<Suspended>,
}

impl Suspensions {
    pub fn in_memory() -> Suspensions {
        Suspensions {
            path: None,
            held: BTreeSet::new(),
        }
    }

    pub fn load(data_dir: &Path) -> Suspensions {
        let path = root(data_dir).join(SUSPENDED_FILE);
        let held = crate::plugins::folders::read_regular_capped(&path, MAX_SUSPENDED_BYTES)
            .ok()
            .and_then(|text| serde_json::from_str::<Stored>(&text).ok())
            .unwrap_or_default()
            .suspended
            .into_iter()
            .filter(|entry| valid_extension_id(&entry.id) && !entry.profile.is_empty())
            .take(MAX_SUSPENDED)
            .collect();
        Suspensions {
            path: Some(path),
            held,
        }
    }

    pub fn held(&self) -> BTreeSet<Suspended> {
        self.held.clone()
    }

    pub fn holds(&self, profile: &str, id: &str) -> bool {
        self.held.contains(&Suspended {
            profile: profile.to_owned(),
            id: id.to_owned(),
        })
    }

    fn change(&mut self, entry: Suspended, held: bool) -> Result<(), String> {
        let mut next = self.held.clone();
        let changed = if held {
            next.insert(entry)
        } else {
            next.remove(&entry)
        };
        if !changed {
            return Ok(());
        }
        self.save(&next)?;
        self.held = next;
        Ok(())
    }

    fn save(&self, held: &BTreeSet<Suspended>) -> Result<(), String> {
        if held.len() > MAX_SUSPENDED {
            return Err(TOO_MANY.into());
        }
        let stored = Stored {
            version: 1,
            suspended: held.iter().cloned().collect(),
        };
        let bytes = serde_json::to_vec(&stored).map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_SUSPENDED_BYTES {
            return Err(TOO_LARGE.into());
        }
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        write_atomic(path, &bytes)
            .map_err(|error| format!("couldn't save which extensions Safe Mode paused ({error})"))
    }
}

fn still_ours(
    host: &dyn ExtensionHost,
    data_dir: &Path,
    owned: &[Owned],
    profile: &str,
    item: &Listed,
) -> bool {
    owned
        .iter()
        .filter(|owner| owner.profile == profile && owner.id == item.id)
        .any(|owner| {
            plugin_dir(data_dir, &owner.plugin).is_some_and(|owned_root| {
                may_touch(host, profile, &owned_root, &Claim::owned(owner), item)
            })
        })
}

fn gone(host: &dyn ExtensionHost, profile: &str, id: &str, problem: &str) -> bool {
    problem.contains(NOT_INSTALLED)
        || listed(host, profile).is_ok_and(|list| list.iter().all(|item| item.id != id))
}

fn owners(journal: &Mutex<Journal>) -> Vec<Owned> {
    let journal = journal.lock();
    let landed = journal
        .pending()
        .iter()
        .filter(|entry| entry.landed && !entry.discard)
        .filter_map(|entry| {
            Some(Owned {
                plugin: entry.plugin.clone(),
                name: entry.name.clone(),
                profile: entry.profile.clone(),
                id: entry.expected_id.clone()?,
                digest: entry.digest.clone(),
                crx: entry.crx,
                version: entry.version.clone(),
                manifest: entry.manifest.clone(),
            })
        });
    journal.all().iter().cloned().chain(landed).collect()
}

pub fn suspend(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    book: &Mutex<Suspensions>,
    data_dir: &Path,
) -> Vec<String> {
    let mut problems = Vec::new();
    let owned = owners(journal);
    for profile in host.profiles() {
        if !owned.iter().any(|owned| owned.profile == profile) {
            continue;
        }
        let list = match listed(host, &profile) {
            Ok(list) => list,
            Err(problem) => {
                problems.push(format!("{profile}: {problem}"));
                continue;
            }
        };
        for item in &list {
            if !owned
                .iter()
                .any(|owner| owner.profile == profile && owner.id == item.id)
            {
                continue;
            }
            let entry = Suspended {
                profile: profile.clone(),
                id: item.id.clone(),
            };
            if !still_ours(host, data_dir, &owned, &profile, item) {
                if let Err(problem) = book.lock().change(entry, false) {
                    problems.push(problem);
                }
                continue;
            }
            if !item.enabled {
                continue;
            }
            if let Err(problem) = book.lock().change(entry.clone(), true) {
                problems.push(problem);
                continue;
            }
            let args = json!({ "id": item.id, "enabled": false });
            if let Err(problem) = host.call(&profile, SET_ENABLED, args) {
                if gone(host, &profile, &item.id, &problem)
                    && let Err(dropped) = book.lock().change(entry, false)
                {
                    problems.push(dropped);
                }
                problems.push(format!("{} in {profile}: {problem}", item.id));
            }
        }
    }
    problems
}

pub fn resume(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    book: &Mutex<Suspensions>,
    data_dir: &Path,
) -> Vec<String> {
    let mut problems = Vec::new();
    let held = book.lock().held();
    let owned = owners(journal);
    for profile in host.profiles() {
        let mine: Vec<Suspended> = held
            .iter()
            .filter(|entry| entry.profile == profile)
            .cloned()
            .collect();
        if mine.is_empty() {
            continue;
        }
        let list = match listed(host, &profile) {
            Ok(list) => list,
            Err(problem) => {
                problems.push(format!("{profile}: {problem}"));
                continue;
            }
        };
        for entry in mine {
            let item = list
                .iter()
                .find(|item| item.id == entry.id)
                .filter(|item| still_ours(host, data_dir, &owned, &profile, item));
            if let Some(item) = item.filter(|item| !item.enabled) {
                let args = json!({ "id": entry.id, "enabled": true });
                match host.call(&profile, SET_ENABLED, args) {
                    Ok(_) => {}
                    Err(problem) if problem.contains(NOT_INSTALLED) => {}
                    Err(problem) => {
                        problems.push(format!("{} in {profile}: {problem}", item.id));
                        continue;
                    }
                }
            }
            if let Err(problem) = book.lock().change(entry, false) {
                problems.push(problem);
            }
        }
    }
    problems
}
