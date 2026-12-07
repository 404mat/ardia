use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::extensions::{ExtensionHost, NOT_INSTALLED, listed};
use super::staging::{Journal, root, valid_extension_id, write_atomic};

pub const SET_ENABLED: &str = "ac_extensions_set_enabled";
pub const SUSPENDED_FILE: &str = "suspended.json";
pub const MAX_SUSPENDED_BYTES: u64 = 256 * 1024;
pub const MAX_SUSPENDED: usize = 4096;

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
        let changed = if held {
            self.held.insert(entry)
        } else {
            self.held.remove(&entry)
        };
        if changed { self.save() } else { Ok(()) }
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        let stored = Stored {
            version: 1,
            suspended: self.held.iter().cloned().collect(),
        };
        let bytes = serde_json::to_vec_pretty(&stored).map_err(|error| error.to_string())?;
        write_atomic(path, &bytes)
            .map_err(|error| format!("couldn't save which extensions Safe Mode paused ({error})"))
    }
}

pub fn suspend(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    book: &Mutex<Suspensions>,
) -> Vec<String> {
    let mut problems = Vec::new();
    let owned = journal.lock().all().to_vec();
    for profile in host.profiles() {
        let ours: BTreeSet<&str> = owned
            .iter()
            .filter(|owned| owned.profile == profile)
            .map(|owned| owned.id.as_str())
            .collect();
        if ours.is_empty() {
            continue;
        }
        let list = match listed(host, &profile) {
            Ok(list) => list,
            Err(problem) => {
                problems.push(format!("{profile}: {problem}"));
                continue;
            }
        };
        for item in list.iter().filter(|item| ours.contains(item.id.as_str())) {
            if !item.enabled {
                continue;
            }
            let entry = Suspended {
                profile: profile.clone(),
                id: item.id.clone(),
            };
            if let Err(problem) = book.lock().change(entry.clone(), true) {
                problems.push(problem);
                continue;
            }
            let args = json!({ "id": item.id, "enabled": false });
            if let Err(problem) = host.call(&profile, SET_ENABLED, args) {
                let _ = book.lock().change(entry, false);
                problems.push(format!("{} in {profile}: {problem}", item.id));
            }
        }
    }
    problems
}

pub fn resume(host: &dyn ExtensionHost, book: &Mutex<Suspensions>) -> Vec<String> {
    let mut problems = Vec::new();
    let profiles = host.profiles();
    let held = book.lock().held();
    for entry in held
        .into_iter()
        .filter(|entry| profiles.contains(&entry.profile))
    {
        let args = json!({ "id": entry.id, "enabled": true });
        match host.call(&entry.profile, SET_ENABLED, args) {
            Ok(_) => {}
            Err(problem) if problem.contains(NOT_INSTALLED) => {}
            Err(problem) => {
                problems.push(format!("{} in {}: {problem}", entry.id, entry.profile));
                continue;
            }
        }
        if let Err(problem) = book.lock().change(entry, false) {
            problems.push(problem);
        }
    }
    problems
}
