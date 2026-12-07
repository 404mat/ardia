use std::collections::BTreeSet;
use std::path::Path;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::crx;
use super::extensions::{
    ALREADY_HAD, ExtensionHost, INSTALL, INSTALL_CRX, Listed, NOT_INSTALLED, OTHER_ID,
    STILL_RELOADING, Synced, UNINSTALL, Wanted, drop_attempt, listed, snapshot_crx, timed_out,
};
use super::staging::{Journal, Owned, Pending};

pub use super::extensions_identity::{
    Claim, OFF_STORE_PACKED, in_crx_store, may_touch, now_ms, path_text, same_path, taken_over,
    under,
};
use super::extensions_identity::{installed_id, pending_claim, trimmed};
use super::provenance::{self, Installed};

pub const MISMATCH: &str = "the engine installed a different extension than the package names";
pub const STILL_INSTALLING: &str =
    "the engine is still installing it, so Ardia waits for that to finish";
pub const FORMAT_CHANGED: &str =
    "changing an installed extension between .crx and unpacked isn't supported; remove it first";

pub struct Commit {
    pub owned: Owned,
    pub refreshed: bool,
}

pub struct Round<'a> {
    pub host: &'a dyn ExtensionHost,
    pub journal: &'a Mutex<Journal>,
    pub plugin: &'a str,
    pub owned_root: &'a Path,
    pub now_ms: i64,
    pub out: Synced,
    pub commits: Vec<Commit>,
    pub unanswered: Vec<Owned>,
    pub held: BTreeSet<(String, String)>,
}

impl<'a> Round<'a> {
    pub fn new(
        host: &'a dyn ExtensionHost,
        journal: &'a Mutex<Journal>,
        plugin: &'a str,
        owned_root: &'a Path,
    ) -> Round<'a> {
        Round {
            host,
            journal,
            plugin,
            owned_root,
            now_ms: now_ms(),
            out: Synced::default(),
            commits: Vec::new(),
            unanswered: Vec::new(),
            held: BTreeSet::new(),
        }
    }

    pub fn problem(&mut self, profile: &str, name: &str, problem: &str) {
        self.out
            .problems
            .push(format!("{name} in {profile}: {problem}"));
    }

    fn unsettled(&mut self, profile: &str, name: &str, problem: &str) {
        self.out.unsettled.insert(name.to_owned());
        self.problem(profile, name, problem);
    }

    pub fn taken_over(&self, profile: &str, claim: &Claim<'_>, item: &Listed) -> bool {
        taken_over(self.host, profile, self.owned_root, claim, item)
    }

    pub fn may_touch(&self, profile: &str, claim: &Claim<'_>, item: &Listed) -> bool {
        may_touch(self.host, profile, self.owned_root, claim, item)
    }

    fn pending(&self, profile: &str, wanted: &Wanted, expected: Option<String>) -> Pending {
        Pending {
            plugin: self.plugin.to_owned(),
            name: wanted.name.clone(),
            profile: profile.to_owned(),
            expected_id: expected,
            path: path_text(&wanted.path),
            crx: wanted.crx,
            discard: false,
            since_ms: self.now_ms,
            digest: wanted.digest.clone(),
            landed: false,
            version: String::new(),
            manifest: String::new(),
        }
    }

    fn settle(&mut self, done: &Pending) {
        if let Err(problem) = self.journal.lock().settle(|known| !known.same_slot(done)) {
            self.out.problems.push(problem);
        }
    }

    fn rollback(&mut self, profile: &str, wanted: &Wanted, id: &str, reason: &str) {
        let slot = self.pending(profile, wanted, None);
        match self.host.call(profile, UNINSTALL, json!({ "id": id })) {
            Ok(_) => {
                self.settle(&slot);
                self.problem(
                    profile,
                    &wanted.name,
                    &format!("{reason}, so it was removed"),
                );
            }
            Err(error) => {
                let retry = Pending {
                    discard: true,
                    expected_id: Some(id.to_owned()),
                    digest: String::new(),
                    version: String::new(),
                    ..slot.clone()
                };
                let kept = self.journal.lock().swap_pending(&slot, retry);
                let again = match kept {
                    Ok(()) => "Ardia will remove it on the next cleanup".to_owned(),
                    Err(problem) => format!("tracking it for cleanup failed too ({problem})"),
                };
                self.problem(
                    profile,
                    &wanted.name,
                    &format!("{reason}, and removing it failed ({error}); {again}"),
                );
            }
        }
    }

    fn expected(&self, wanted: &Wanted) -> Result<Option<String>, String> {
        if wanted.crx {
            crx::id_from_file(&wanted.path).map(Some)
        } else {
            crx::id_from_manifest_key(&wanted.path)
        }
    }

    fn launch(
        &mut self,
        profile: &str,
        wanted: &Wanted,
        expected: Option<String>,
    ) -> Result<(Pending, String, Installed), String> {
        let path = path_text(&wanted.path);
        if self.journal.lock().flying(profile, &path) {
            return Err(STILL_INSTALLING.into());
        }
        let attempt = match wanted.crx {
            true => Some(snapshot_crx(self.owned_root, &wanted.name, &wanted.path)?),
            false => None,
        };
        let mut slot = self.pending(profile, wanted, expected);
        if let Some(attempt) = &attempt {
            slot.digest = super::staging::digest(attempt);
        }
        slot.version = attempt
            .as_deref()
            .and_then(super::crx_manifest::version_from_file)
            .unwrap_or_default();
        if let Err(problem) = self.journal.lock().begin(slot.clone()) {
            if let Some(attempt) = &attempt {
                drop_attempt(attempt);
            }
            return Err(problem);
        }
        let service = if wanted.crx { INSTALL_CRX } else { INSTALL };
        let source = attempt.as_deref().map_or_else(|| path.clone(), path_text);
        match &attempt {
            Some(attempt) => self
                .journal
                .lock()
                .fly_from(profile, &path, attempt.clone()),
            None => self.journal.lock().fly(profile, &path),
        }
        let reply = self
            .host
            .install_at(profile, service, &path, json!({ "path": source }));
        if !matches!(&reply, Err(problem) if timed_out(problem)) {
            let mut journal = self.journal.lock();
            journal.land(profile, &path);
            let held = journal.take_attempt(profile, &path);
            drop(journal);
            if let Some(held) = held {
                drop_attempt(&held);
            }
        }
        match reply.and_then(|reply| installed_id(&reply)) {
            Ok(id) => {
                let proof = match wanted.crx {
                    true => {
                        provenance::proven(self.host.extension_store(profile), &id, &slot.version)
                    }
                    false => Installed::default(),
                };
                Ok((slot, id, proof))
            }
            Err(problem) => {
                if !timed_out(&problem) {
                    self.settle(&slot);
                }
                Err(problem)
            }
        }
    }

    pub fn install(&mut self, profile: &str, wanted: &Wanted, list: &[Listed]) {
        let expected = match self.expected(wanted) {
            Ok(expected) => expected,
            Err(problem) => return self.unsettled(profile, &wanted.name, &problem),
        };
        if let Some(expected) = &expected
            && let Some(item) = list.iter().find(|item| item.id == *expected)
            && (wanted.crx || !under(self.owned_root, &item.path))
        {
            return self.problem(profile, &wanted.name, ALREADY_HAD);
        }
        let (slot, id, proof) = match self.launch(profile, wanted, expected.clone()) {
            Ok(launched) => launched,
            Err(problem) => return self.unsettled(profile, &wanted.name, &problem),
        };
        let preexisting = list.iter().find(|item| item.id == id);
        if wanted.crx && expected.as_deref() != Some(id.as_str()) {
            self.out.unsettled.insert(wanted.name.clone());
            if preexisting.is_some() {
                self.settle(&slot);
                return self.problem(profile, &wanted.name, MISMATCH);
            }
            return self.rollback(profile, wanted, &id, MISMATCH);
        }
        let ours = preexisting.is_none_or(|item| !wanted.crx && under(self.owned_root, &item.path));
        if !ours {
            self.settle(&slot);
            return self.problem(profile, &wanted.name, ALREADY_HAD);
        }
        let owned = Owned {
            plugin: self.plugin.to_owned(),
            name: wanted.name.clone(),
            profile: profile.to_owned(),
            id: id.clone(),
            digest: String::new(),
            crx: wanted.crx,
            version: proof.version,
            manifest: proof.manifest,
        };
        let recorded = self.journal.lock().record(owned.clone());
        match recorded {
            Ok(()) => {
                self.settle(&slot);
                self.out.installed.push(owned.clone());
                self.commits.push(Commit {
                    owned: Owned {
                        digest: wanted.digest.clone(),
                        ..owned
                    },
                    refreshed: false,
                });
            }
            Err(problem) => {
                let _ = self.journal.lock().forget(|known| *known != owned);
                let reason = format!("Ardia couldn't record the install ({problem})");
                self.out.unsettled.insert(wanted.name.clone());
                self.rollback(profile, wanted, &id, &reason);
            }
        }
    }

    fn refresh_crx(
        &mut self,
        profile: &str,
        wanted: &Wanted,
        owned: &Owned,
        list: &[Listed],
    ) -> Option<Installed> {
        match self.expected(wanted) {
            Err(problem) => {
                self.problem(profile, &wanted.name, &problem);
                return None;
            }
            Ok(Some(expected)) if expected == owned.id => {}
            Ok(_) => {
                self.problem(profile, &wanted.name, OTHER_ID);
                return None;
            }
        }
        let (slot, id, proof) = match self.launch(profile, wanted, Some(owned.id.clone())) {
            Ok(launched) => launched,
            Err(problem) => {
                self.problem(profile, &wanted.name, &problem);
                return None;
            }
        };
        if id == owned.id {
            self.settle(&slot);
            self.keep_update(wanted, owned, &proof);
            return Some(proof);
        }
        if list.iter().any(|item| item.id == id) {
            self.settle(&slot);
            self.problem(profile, &wanted.name, MISMATCH);
        } else {
            self.rollback(profile, wanted, &id, MISMATCH);
        }
        None
    }

    fn refresh_unpacked(&mut self, profile: &str, wanted: &Wanted, owned: &Owned) -> bool {
        let reply = match crx::id_from_manifest_key(&wanted.path) {
            Err(problem) => Err(problem),
            Ok(Some(expected)) if expected != owned.id => Err(OTHER_ID.to_owned()),
            Ok(_) => self
                .reload_call(profile, &owned.id, &path_text(&wanted.path))
                .map(|_| ()),
        };
        match reply {
            Ok(()) => true,
            Err(problem) => {
                if timed_out(&problem) {
                    self.unanswered.push(owned.clone());
                }
                self.problem(profile, &wanted.name, &problem);
                false
            }
        }
    }

    pub fn reload_call(&mut self, profile: &str, id: &str, path: &str) -> Result<Value, String> {
        if !self.journal.lock().reload_begin(profile, path, id) {
            return Err(STILL_RELOADING.into());
        }
        let reply = self.host.reload(profile, id, path);
        if !matches!(&reply, Err(problem) if timed_out(problem)) {
            self.journal.lock().reload_end(profile, path);
        }
        reply
    }

    pub fn refresh(&mut self, profile: &str, wanted: &Wanted, owned: Owned, list: &[Listed]) {
        let current = list.iter().find(|item| item.id == owned.id);
        if current.is_some_and(|item| self.taken_over(profile, &Claim::owned(&owned), item)) {
            let _ = self.journal.lock().forget(|known| *known != owned);
            return self.problem(profile, &wanted.name, ALREADY_HAD);
        }
        if owned.crx != wanted.crx {
            self.problem(profile, &wanted.name, FORMAT_CHANGED);
            return self.out.failed.push(wanted.name.clone());
        }
        let refreshed = if wanted.crx {
            self.refresh_crx(profile, wanted, &owned, list)
        } else {
            self.refresh_unpacked(profile, wanted, &owned)
                .then(Installed::default)
        };
        let Some(proof) = refreshed else {
            return self.out.failed.push(wanted.name.clone());
        };
        self.commits.push(Commit {
            owned: Owned {
                digest: wanted.digest.clone(),
                crx: wanted.crx,
                version: proof.version,
                manifest: proof.manifest,
                ..owned
            },
            refreshed: true,
        });
    }

    fn found<'l>(&self, entry: &Pending, list: &'l [Listed]) -> Option<&'l Listed> {
        list.iter().find(|item| match &entry.expected_id {
            Some(id) => item.id == *id,
            None => {
                !entry.crx && !entry.path.is_empty() && trimmed(&item.path) == trimmed(&entry.path)
            }
        })
    }

    fn proven(&self, entry: &Pending, item: &Listed) -> bool {
        !entry.crx
            || entry.discard
            || entry.landed
            || self.journal.lock().owns(&entry.profile, &item.id)
    }

    fn adopt_attempt(
        &mut self,
        entry: &Pending,
        item: &Listed,
        wanted: &[Wanted],
        refreshed: bool,
    ) {
        let current = wanted.iter().any(|item| {
            item.name == entry.name && item.crx == entry.crx && item.digest == entry.digest
        });
        if !entry.landed || entry.digest.is_empty() || !current {
            return;
        }
        self.commits.push(Commit {
            owned: Owned {
                plugin: self.plugin.to_owned(),
                name: entry.name.clone(),
                profile: entry.profile.clone(),
                id: item.id.clone(),
                digest: entry.digest.clone(),
                crx: entry.crx,
                version: pending_claim(entry).version,
                manifest: pending_claim(entry).manifest,
            },
            refreshed,
        });
    }

    pub fn reconcile_pending(
        &mut self,
        profile: &str,
        wanted: &[Wanted],
        keep: &BTreeSet<String>,
        list: &[Listed],
    ) -> bool {
        let mut changed = false;
        let entries: Vec<Pending> = self
            .journal
            .lock()
            .pending_of(self.plugin)
            .into_iter()
            .filter(|entry| entry.profile == profile)
            .collect();
        for entry in entries {
            let declared =
                wanted.iter().any(|known| known.name == entry.name) || keep.contains(&entry.name);
            if !entry.discard && self.journal.lock().flying(profile, &entry.path) {
                self.held.insert((profile.to_owned(), entry.name.clone()));
                if declared {
                    self.unsettled(profile, &entry.name, STILL_INSTALLING);
                }
                self.out.waiting.insert(entry.path.clone());
                continue;
            }
            if !entry.discard && self.journal.lock().flying_anywhere(&entry.path) {
                self.held.insert((profile.to_owned(), entry.name.clone()));
                if declared {
                    self.wait_for(profile, &entry.name, entry.path.clone());
                } else {
                    self.out.waiting.insert(entry.path.clone());
                }
                continue;
            }
            let found = self
                .found(&entry, list)
                .filter(|item| self.proven(&entry, item));
            let Some(item) = found else {
                if entry.stale(self.now_ms) {
                    self.settle(&entry);
                }
                continue;
            };
            let id = item.id.clone();
            let owns = self.journal.lock().owns(profile, &id);
            let foreign_path = if entry.discard && !entry.crx {
                !same_path(&item.path, Path::new(&entry.path))
            } else {
                self.taken_over(profile, &Claim::pending(&entry), item)
            };
            if owns || foreign_path {
                let same = self
                    .journal
                    .lock()
                    .find(self.plugin, &entry.name, profile)
                    .is_some_and(|owned| owned.id == id);
                if same && !entry.discard {
                    self.reprove(&entry);
                    self.adopt_attempt(&entry, item, wanted, true);
                }
                self.settle(&entry);
                continue;
            }
            let wants = !entry.discard
                && declared
                && self
                    .journal
                    .lock()
                    .find(self.plugin, &entry.name, profile)
                    .is_none();
            if wants {
                let owned = Owned {
                    plugin: self.plugin.to_owned(),
                    name: entry.name.clone(),
                    profile: profile.to_owned(),
                    id,
                    digest: String::new(),
                    crx: entry.crx,
                    version: pending_claim(&entry).version,
                    manifest: pending_claim(&entry).manifest,
                };
                changed = true;
                match self.journal.lock().record(owned.clone()) {
                    Ok(()) => self.out.installed.push(owned),
                    Err(problem) => {
                        self.out.problems.push(problem);
                        continue;
                    }
                }
                self.adopt_attempt(&entry, item, wanted, false);
                self.settle(&entry);
                continue;
            }
            changed = true;
            if !entry.discard && !self.may_touch(profile, &Claim::pending(&entry), item) {
                self.settle(&entry);
                continue;
            }
            match self.host.call(profile, UNINSTALL, json!({ "id": id })) {
                Ok(_) => self.settle(&entry),
                Err(problem) if problem.contains(NOT_INSTALLED) => self.settle(&entry),
                Err(problem) => self.problem(profile, &entry.name, &problem),
            }
        }
        changed
    }

    fn committing(&self, profile: &str, item: &Wanted) -> bool {
        self.commits.iter().any(|commit| {
            commit.owned.profile == profile
                && commit.owned.name == item.name
                && commit.owned.digest == item.digest
        })
    }

    pub fn profile(&mut self, profile: &str, wanted: &[Wanted], keep: &BTreeSet<String>) {
        let list = match listed(self.host, profile) {
            Ok(list) => list,
            Err(problem) => {
                self.out
                    .unsettled
                    .extend(wanted.iter().map(|item| item.name.clone()));
                self.out
                    .problems
                    .push(format!("couldn't list extensions in {profile}: {problem}"));
                return;
            }
        };
        let list = if self.reconcile_pending(profile, wanted, keep, &list) {
            listed(self.host, profile).unwrap_or(list)
        } else {
            list
        };
        let due: Vec<&Wanted> = wanted
            .iter()
            .filter(|item| !self.committing(profile, item))
            .filter(|item| !self.held.contains(&(profile.to_owned(), item.name.clone())))
            .collect();
        for item in due {
            let owned = self
                .journal
                .lock()
                .find(self.plugin, &item.name, profile)
                .cloned();
            match owned {
                Some(owned) if list.iter().any(|listed| listed.id == owned.id) => {
                    if owned.crx != item.crx || owned.digest != item.digest {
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
        self.sweep_stale(profile, wanted, keep, &list);
    }
}
