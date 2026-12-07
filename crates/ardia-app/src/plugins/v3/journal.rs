use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::contributions::{SCRIPTS_NAME, valid_name};
use super::manifest::valid_id;
use super::provenance::Installed;
use super::staging::{
    JOURNAL_FILE, MAX_JOURNAL_BYTES, MAX_JOURNAL_ENTRIES, MAX_PENDING_PATH, PENDING_TTL_MS,
    clean_profile, root, valid_extension_id, write_atomic,
};

pub const MAX_VERSION_BYTES: usize = 64;
pub const MAX_PROOF_BYTES: usize = 64;
pub const TOO_LARGE: &str = "the plugin extension journal would grow past its size limit";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Owned {
    pub plugin: String,
    pub name: String,
    pub profile: String,
    pub id: String,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub crx: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub manifest: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub plugin: String,
    pub name: String,
    pub profile: String,
    #[serde(default)]
    pub expected_id: Option<String>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub crx: bool,
    #[serde(default)]
    pub discard: bool,
    #[serde(default)]
    pub since_ms: i64,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub landed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub manifest: String,
}

impl Pending {
    fn valid(&self) -> bool {
        valid_id(&self.plugin)
            && (valid_name(&self.name) || self.name == SCRIPTS_NAME)
            && clean_profile(&self.profile)
            && self.expected_id.as_deref().is_none_or(valid_extension_id)
            && (self.expected_id.is_some() || !self.discard)
            && self.path.len() <= MAX_PENDING_PATH
            && self.digest.len() <= 64
            && self.version.len() <= MAX_VERSION_BYTES
            && self.manifest.len() <= MAX_PROOF_BYTES
    }

    pub fn same_slot(&self, other: &Pending) -> bool {
        self.plugin == other.plugin
            && self.name == other.name
            && self.profile == other.profile
            && self.discard == other.discard
            && (!self.discard || self.expected_id == other.expected_id)
    }

    pub fn stale(&self, now_ms: i64) -> bool {
        now_ms.saturating_sub(self.since_ms) > PENDING_TTL_MS
    }

    fn attempt(&self, profile: &str, path: &str) -> bool {
        !self.discard && self.profile == profile && self.path == path
    }

    fn prove(&mut self, proof: &Installed) {
        let matches = self.crx && !self.version.is_empty() && proof.version == self.version;
        self.manifest = if matches {
            proof.manifest.clone()
        } else {
            String::new()
        };
    }
}

impl Owned {
    fn valid(&self) -> bool {
        valid_id(&self.plugin)
            && (valid_name(&self.name) || self.name == SCRIPTS_NAME)
            && clean_profile(&self.profile)
            && valid_extension_id(&self.id)
            && self.digest.len() <= 64
            && self.version.len() <= MAX_VERSION_BYTES
            && self.manifest.len() <= MAX_PROOF_BYTES
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    version: u32,
    owned: Vec<Owned>,
    pending: Vec<Pending>,
}

pub type Owed = Vec<(String, String)>;

type Slot = (String, String);

fn slot(profile: &str, path: &str) -> Slot {
    (profile.to_owned(), path.to_owned())
}

pub struct Journal {
    path: Option<PathBuf>,
    owned: Vec<Owned>,
    pending: Vec<Pending>,
    flying: BTreeSet<Slot>,
    attempts: BTreeMap<Slot, PathBuf>,
    reloads: BTreeMap<Slot, String>,
    owed: BTreeMap<String, Owed>,
}

pub fn encoded(owned: &[Owned], pending: &[Pending]) -> Result<Vec<u8>, String> {
    let stored = Stored {
        version: 1,
        owned: owned.to_vec(),
        pending: pending.to_vec(),
    };
    let bytes = serde_json::to_vec_pretty(&stored)
        .map_err(|error| format!("couldn't save the plugin extension journal ({error})"))?;
    if bytes.len() as u64 > MAX_JOURNAL_BYTES {
        return Err(TOO_LARGE.into());
    }
    Ok(bytes)
}

impl Journal {
    pub fn in_memory() -> Journal {
        Journal {
            path: None,
            owned: Vec::new(),
            pending: Vec::new(),
            flying: BTreeSet::new(),
            attempts: BTreeMap::new(),
            reloads: BTreeMap::new(),
            owed: BTreeMap::new(),
        }
    }

    pub fn load(data_dir: &Path) -> Journal {
        let path = root(data_dir).join(JOURNAL_FILE);
        let stored = crate::plugins::folders::read_regular_capped(&path, MAX_JOURNAL_BYTES)
            .ok()
            .and_then(|text| serde_json::from_str::<Stored>(&text).ok())
            .unwrap_or_default();
        Journal {
            path: Some(path),
            owned: stored
                .owned
                .into_iter()
                .filter(Owned::valid)
                .take(MAX_JOURNAL_ENTRIES)
                .collect(),
            pending: stored
                .pending
                .into_iter()
                .filter(Pending::valid)
                .take(MAX_JOURNAL_ENTRIES)
                .collect(),
            flying: BTreeSet::new(),
            attempts: BTreeMap::new(),
            reloads: BTreeMap::new(),
            owed: BTreeMap::new(),
        }
    }

    fn commit(&mut self, owned: Vec<Owned>, pending: Vec<Pending>) -> Result<(), String> {
        let bytes = encoded(&owned, &pending)?;
        self.owned = owned;
        self.pending = pending;
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        write_atomic(path, &bytes)
            .map_err(|error| format!("couldn't save the plugin extension journal ({error})"))
    }

    pub fn pending(&self) -> &[Pending] {
        &self.pending
    }

    pub fn pending_of(&self, plugin: &str) -> Vec<Pending> {
        self.pending
            .iter()
            .filter(|pending| pending.plugin == plugin)
            .cloned()
            .collect()
    }

    pub fn plugins(&self) -> BTreeSet<String> {
        self.owned
            .iter()
            .map(|owned| owned.plugin.clone())
            .chain(self.pending.iter().map(|pending| pending.plugin.clone()))
            .collect()
    }

    pub fn holds(&self, plugin: &str) -> bool {
        self.owned.iter().any(|owned| owned.plugin == plugin)
            || self.pending.iter().any(|pending| pending.plugin == plugin)
    }

    pub fn begin(&mut self, pending: Pending) -> Result<(), String> {
        if !pending.valid() {
            return Err("the pending extension record isn't valid".into());
        }
        let mut next = self.pending.clone();
        next.retain(|known| !known.same_slot(&pending));
        if next.len() >= MAX_JOURNAL_ENTRIES {
            return Err("too many plugin extensions are waiting to install".into());
        }
        next.push(pending);
        self.commit(self.owned.clone(), next)
    }

    pub fn swap_pending(&mut self, gone: &Pending, next: Pending) -> Result<(), String> {
        if !next.valid() {
            return Err("the pending extension record isn't valid".into());
        }
        let mut list = self.pending.clone();
        list.retain(|known| !known.same_slot(gone) && !known.same_slot(&next));
        if list.len() >= MAX_JOURNAL_ENTRIES {
            return Err("too many plugin extensions are waiting to install".into());
        }
        list.push(next);
        self.commit(self.owned.clone(), list)
    }

    pub fn settle(&mut self, keep: impl Fn(&Pending) -> bool) -> Result<usize, String> {
        let next: Vec<Pending> = self.pending.iter().filter(|p| keep(p)).cloned().collect();
        let gone = self.pending.len() - next.len();
        if gone > 0 {
            self.commit(self.owned.clone(), next)?;
        }
        Ok(gone)
    }

    pub fn fly(&mut self, profile: &str, path: &str) {
        self.flying.insert(slot(profile, path));
    }

    pub fn fly_from(&mut self, profile: &str, path: &str, attempt: PathBuf) {
        self.fly(profile, path);
        self.attempts.insert(slot(profile, path), attempt);
    }

    pub fn land(&mut self, profile: &str, path: &str) {
        self.flying.remove(&slot(profile, path));
    }

    pub fn take_attempt(&mut self, profile: &str, path: &str) -> Option<PathBuf> {
        self.attempts.remove(&slot(profile, path))
    }

    pub fn holds_attempt(&self, file: &Path) -> bool {
        self.attempts.values().any(|known| known == file)
    }

    pub fn flying(&self, profile: &str, path: &str) -> bool {
        let key = slot(profile, path);
        self.flying.contains(&key) || self.reloads.contains_key(&key)
    }

    pub fn flying_anywhere(&self, path: &str) -> bool {
        self.owed.contains_key(path)
            || self
                .flying
                .iter()
                .chain(self.reloads.keys())
                .any(|(_, known)| known == path)
    }

    pub fn reloading_anywhere(&self, path: &str) -> bool {
        self.reloads.keys().any(|(_, known)| known == path)
    }

    pub fn settling_anywhere(&self, path: &str) -> bool {
        self.reloading_anywhere(path)
            || self
                .flying
                .iter()
                .any(|key| key.1 == path && !self.attempts.contains_key(key))
    }

    pub fn reload_begin(&mut self, profile: &str, path: &str, id: &str) -> bool {
        let key = slot(profile, path);
        if self.reloads.contains_key(&key) {
            return false;
        }
        self.reloads.insert(key, id.to_owned());
        true
    }

    pub fn reload_end(&mut self, profile: &str, path: &str) {
        self.reloads.remove(&slot(profile, path));
    }

    pub fn owe_rollback(&mut self, path: &str, loaded: Owed) {
        let owed = self.owed.entry(path.to_owned()).or_default();
        for entry in loaded {
            if !owed.contains(&entry) {
                owed.push(entry);
            }
        }
    }

    pub fn owes_rollback(&self, path: &str) -> bool {
        self.owed.contains_key(path)
    }

    pub fn rollback_owed(&self, path: &str) -> Option<Owed> {
        if self.settling_anywhere(path) {
            return None;
        }
        self.owed.get(path).cloned()
    }

    pub fn rollback_done(&mut self, path: &str) {
        self.owed.remove(path);
    }

    pub fn rollback_stuck(&self, path: &str) -> bool {
        self.owes_rollback(path) && !self.settling_anywhere(path)
    }

    pub fn busy_under(&self, base: &Path) -> bool {
        self.flying
            .iter()
            .chain(self.reloads.keys())
            .map(|(_, path)| path)
            .chain(self.owed.keys())
            .any(|path| super::extensions_round::under(base, path))
    }

    pub fn landed_late(
        &mut self,
        profile: &str,
        path: &str,
        id: Option<&str>,
        proof: &Installed,
    ) -> Result<(), String> {
        self.land(profile, path);
        self.attempts.remove(&slot(profile, path));
        let mut next = self.pending.clone();
        let mut stray = None;
        for entry in next.iter_mut().filter(|entry| entry.attempt(profile, path)) {
            match (id, entry.expected_id.as_deref()) {
                (Some(id), None) => {
                    entry.expected_id = Some(id.to_owned());
                    entry.landed = true;
                    entry.prove(proof);
                }
                (Some(id), Some(expected)) if expected != id => {
                    stray = Some(Pending {
                        discard: true,
                        expected_id: Some(id.to_owned()),
                        digest: String::new(),
                        landed: false,
                        version: String::new(),
                        manifest: String::new(),
                        ..entry.clone()
                    });
                }
                (Some(_), Some(_)) => {
                    entry.landed = true;
                    entry.prove(proof);
                }
                (None, _) => {}
            }
        }
        if id.is_none() {
            next.retain(|entry| !entry.attempt(profile, path));
        }
        if let Some(stray) = stray.filter(|_| id.is_some_and(valid_extension_id)) {
            next.retain(|known| !known.same_slot(&stray));
            next.push(stray);
        }
        if next == self.pending {
            return Ok(());
        }
        self.commit(self.owned.clone(), next)
    }

    pub fn all(&self) -> &[Owned] {
        &self.owned
    }

    pub fn of(&self, plugin: &str) -> Vec<Owned> {
        self.owned
            .iter()
            .filter(|owned| owned.plugin == plugin)
            .cloned()
            .collect()
    }

    pub fn find(&self, plugin: &str, name: &str, profile: &str) -> Option<&Owned> {
        self.owned
            .iter()
            .find(|owned| owned.plugin == plugin && owned.name == name && owned.profile == profile)
    }

    pub fn ids_of(&self, plugin: &str, name: &str) -> BTreeSet<String> {
        self.owned
            .iter()
            .filter(|owned| owned.plugin == plugin && owned.name == name)
            .map(|owned| owned.id.clone())
            .collect()
    }

    pub fn owns(&self, profile: &str, id: &str) -> bool {
        self.owned
            .iter()
            .any(|owned| owned.profile == profile && owned.id == id)
    }

    pub fn record(&mut self, owned: Owned) -> Result<(), String> {
        if !owned.valid() {
            return Err("the extension record isn't valid".into());
        }
        let mut next = self.owned.clone();
        next.retain(|known| {
            !(known.plugin == owned.plugin
                && known.name == owned.name
                && known.profile == owned.profile)
        });
        if next.len() >= MAX_JOURNAL_ENTRIES {
            return Err("too many plugin extensions are installed".into());
        }
        next.push(owned);
        self.commit(next, self.pending.clone())
    }

    pub fn clear_digests(&mut self, plugin: &str) -> Result<(), String> {
        let mut next = self.owned.clone();
        for owned in next.iter_mut().filter(|owned| owned.plugin == plugin) {
            owned.digest.clear();
        }
        self.commit(next, self.pending.clone())
    }

    pub fn clear_named_digests(
        &mut self,
        plugin: &str,
        names: &BTreeSet<String>,
    ) -> Result<(), String> {
        let mut next = self.owned.clone();
        for owned in next
            .iter_mut()
            .filter(|owned| owned.plugin == plugin && names.contains(&owned.name))
        {
            owned.digest.clear();
        }
        self.commit(next, self.pending.clone())
    }

    pub fn forget(&mut self, keep: impl Fn(&Owned) -> bool) -> Result<usize, String> {
        let next: Vec<Owned> = self.owned.iter().filter(|o| keep(o)).cloned().collect();
        let gone = self.owned.len() - next.len();
        if gone > 0 {
            self.commit(next, self.pending.clone())?;
        }
        Ok(gone)
    }

    pub fn save(&self) -> Result<(), String> {
        let bytes = encoded(&self.owned, &self.pending)?;
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        write_atomic(path, &bytes)
            .map_err(|error| format!("couldn't save the plugin extension journal ({error})"))
    }
}
