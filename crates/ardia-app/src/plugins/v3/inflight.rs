use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde_json::json;

use super::extensions::{
    ExtensionHost, Listed, NOT_INSTALLED, ROLLBACK_SKIPPED, ROLLED_BACK, STILL_RELOADING,
    UNINSTALL, Wanted, listed, timed_out,
};
use super::extensions_identity::pending_claim;
use super::extensions_round::{Claim, Round, path_text, same_path};
use super::provenance::Installed;
use super::staging::{self, Journal, Owned, Pending};

pub const RESTORED: &str = "the last confirmed copy is back";
pub const UNRESTORED: &str = "the last confirmed copy was gone, so nothing rolled back";
pub const RESTORE_RETRIES: &str =
    "the last confirmed copy couldn't be brought back yet, so Ardia tries again";

pub fn staged_path(owned_root: &Path, name: &str, crx: bool) -> PathBuf {
    let folder = owned_root.join(name);
    if crx {
        folder.with_extension("crx")
    } else {
        folder
    }
}

pub fn reload_settled(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    profile: &str,
    path: &str,
) -> Option<String> {
    journal.lock().reload_end(profile, path);
    finish_rollback(host, journal, path)
}

pub fn finish_rollback(
    host: &dyn ExtensionHost,
    journal: &Mutex<Journal>,
    path: &str,
) -> Option<String> {
    let owed = journal.lock().rollback_owed(path)?;
    match staging::restore(Path::new(path)) {
        Ok(restored) => {
            journal.lock().rollback_done(path);
            if !restored {
                return Some(UNRESTORED.to_owned());
            }
        }
        Err(error) => return Some(format!("{RESTORE_RETRIES} ({error})")),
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
    pub fn keep_update(&mut self, wanted: &Wanted, owned: &Owned, proof: &Installed) {
        let updated = Owned {
            digest: wanted.digest.clone(),
            crx: wanted.crx,
            version: proof.version.clone(),
            manifest: proof.manifest.clone(),
            ..owned.clone()
        };
        if let Err(problem) = self.journal.lock().record(updated) {
            self.out.problems.push(problem);
        }
    }

    pub fn reprove(&mut self, entry: &Pending) {
        let proof = pending_claim(entry);
        if !entry.landed || !proof.is_proven() {
            return;
        }
        let known = self
            .journal
            .lock()
            .find(self.plugin, &entry.name, &entry.profile)
            .cloned();
        if let Some(owned) = known.filter(|owned| owned.crx) {
            let updated = Owned {
                version: proof.version,
                manifest: proof.manifest,
                ..owned
            };
            if let Err(problem) = self.journal.lock().record(updated) {
                self.out.problems.push(problem);
            }
        }
    }

    pub fn remove(&mut self, owned: &Owned, list: &[Listed]) {
        let item = list.iter().find(|item| item.id == owned.id);
        let claim = Claim::owned(owned);
        let foreign = item.is_some_and(|item| {
            self.taken_over(&owned.profile, &claim, item)
                || !self.may_touch(&owned.profile, &claim, item)
        });
        if foreign {
            if let Err(problem) = self.journal.lock().forget(|known| known != owned) {
                self.out.problems.push(problem);
            }
            return;
        }
        if item.is_some()
            && let Err(problem) =
                self.host
                    .call(&owned.profile, UNINSTALL, json!({ "id": owned.id }))
            && !problem.contains(NOT_INSTALLED)
        {
            return self.problem(&owned.profile, &owned.name, &problem);
        }
        let gone = self.journal.lock().forget(|known| known != owned);
        match gone {
            Ok(_) => self.out.removed.push(owned.clone()),
            Err(problem) => self.out.problems.push(problem),
        }
    }

    pub fn wait_for(&mut self, profile: &str, name: &str, path: String) {
        self.problem(profile, name, STILL_RELOADING);
        self.out.waiting.insert(path);
    }

    pub fn hold_busy(&mut self, owned: &Owned, report: bool) -> bool {
        let path = path_text(&staged_path(self.owned_root, &owned.name, owned.crx));
        if !self.journal.lock().flying_anywhere(&path) {
            return false;
        }
        if report {
            self.wait_for(&owned.profile, &owned.name, path);
        } else {
            self.out.waiting.insert(path);
        }
        true
    }

    pub fn owe_rollback(&mut self, path: &str, loaded: &[Owned], why: &str) {
        let owed = loaded
            .iter()
            .map(|owned| (owned.profile.clone(), owned.id.clone()))
            .collect();
        self.journal.lock().owe_rollback(path, owed);
        self.out.waiting.insert(path.to_owned());
        let waits = format!("{ROLLED_BACK}; {why}");
        for owned in loaded {
            self.problem(&owned.profile, &owned.name, &waits);
        }
    }

    pub fn sweep_stale(
        &mut self,
        profile: &str,
        wanted: &[Wanted],
        keep: &BTreeSet<String>,
        list: &[Listed],
    ) {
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
            if !self.hold_busy(&owned, true) {
                self.remove(&owned, list);
            }
        }
    }
}
