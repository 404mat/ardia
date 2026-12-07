use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::Mutex;

use super::env::{Guard, V3Env};
use super::extensions::{self, ExtensionHost as _};
use super::lane::{EnvHost, Lane, LateInstall};
use super::pillars::{PROFILE_RETRY, Pillars};
use super::provenance::Installed;
use super::staging::Journal;
use super::suspension::{self, Suspensions};
use super::themes::Themes;
use super::webkit_bridge::WebKitPlan;

static GENERATIONS: AtomicU64 = AtomicU64::new(0);

pub const MAX_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

pub fn retry_delay(attempt: u32) -> std::time::Duration {
    PROFILE_RETRY
        .saturating_mul(1 << attempt.min(5))
        .min(MAX_RETRY)
}

pub fn next_generation() -> u64 {
    GENERATIONS.fetch_add(1, Ordering::AcqRel) + 1
}

pub fn latest_generation() -> u64 {
    GENERATIONS.load(Ordering::Acquire)
}

pub struct Shared {
    pub data_dir: PathBuf,
    pub env: Arc<dyn V3Env>,
    pub themes: Arc<Themes>,
    pub journal: Arc<Mutex<Journal>>,
    pub lane: Arc<Lane>,
    pub suspensions: Arc<Mutex<Suspensions>>,
    safe: AtomicBool,
    pending: Mutex<BTreeSet<String>>,
    live: Mutex<BTreeSet<String>>,
    kept: Mutex<BTreeSet<String>>,
    active: Mutex<BTreeMap<String, Weak<Pillars>>>,
    deferred: Mutex<BTreeMap<String, String>>,
    retrying: Mutex<BTreeSet<String>>,
    unpaused: Mutex<Vec<String>>,
    watch: Mutex<Option<Guard>>,
    profiles_seen: Mutex<Option<String>>,
    cleanups: AtomicU64,
}

pub fn profiles_key(state: &ardia_state::BrowserState) -> String {
    state
        .profile_order
        .iter()
        .filter(|id| !id.is_incognito())
        .map(|id| id.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

impl Shared {
    pub fn new(data_dir: &Path, env: Arc<dyn V3Env>, persist: bool) -> Arc<Shared> {
        let sink_env = Arc::clone(&env);
        let (journal, suspensions) = if persist {
            (Journal::load(data_dir), Suspensions::load(data_dir))
        } else {
            (Journal::in_memory(), Suspensions::in_memory())
        };
        Arc::new(Shared {
            data_dir: data_dir.to_path_buf(),
            themes: Themes::new(Arc::new(
                move |overlay: Option<ardia_theme::plugin_overlay::Overlay>| {
                    sink_env.theme_overlay(overlay)
                },
            )),
            env,
            journal: Arc::new(Mutex::new(journal)),
            lane: Lane::new(),
            suspensions: Arc::new(Mutex::new(suspensions)),
            safe: AtomicBool::new(false),
            pending: Mutex::default(),
            live: Mutex::default(),
            kept: Mutex::default(),
            active: Mutex::default(),
            deferred: Mutex::default(),
            retrying: Mutex::default(),
            unpaused: Mutex::default(),
            watch: Mutex::new(None),
            profiles_seen: Mutex::new(None),
            cleanups: AtomicU64::new(0),
        })
    }

    pub fn reconcile_orphans(self: &Arc<Self>, keep: BTreeSet<String>) {
        let live = self.live.lock().clone();
        let orphans: Vec<String> = self
            .journal
            .lock()
            .plugins()
            .into_iter()
            .filter(|plugin| !keep.contains(plugin) && !live.contains(plugin))
            .collect();
        self.pending.lock().extend(orphans);
        self.kept.lock().extend(keep);
        self.watch_profiles();
        self.schedule_cleanup();
    }

    pub fn host(self: &Arc<Self>) -> EnvHost {
        let weak = Arc::downgrade(self);
        let late: LateInstall = Arc::new(move |profile: &str, path: &str, reply| {
            if let Some(shared) = weak.upgrade() {
                shared.late_install(profile, path, reply);
            }
        });
        let weak = Arc::downgrade(self);
        let reloaded: LateInstall = Arc::new(move |profile: &str, path: &str, _| {
            if let Some(shared) = weak.upgrade() {
                shared.late_reload(profile, path);
            }
        });
        EnvHost {
            env: Arc::clone(&self.env),
            late: Some(late),
            reloaded: Some(reloaded),
        }
    }

    pub fn late_reload(self: &Arc<Self>, profile: &str, path: &str) {
        let me = Arc::clone(self);
        let (who, slot) = (profile.to_owned(), path.to_owned());
        let pushed = self.lane.push(Box::new(move || {
            let host = me.host();
            if let Some(problem) = extensions::reload_settled(&host, &me.journal, &who, &slot) {
                log::warn!(target: "ardia_app::plugins::v3", "{who}: {problem}");
            }
            me.after_rollback(&slot);
        }));
        if !pushed {
            self.journal.lock().reload_end(profile, path);
        }
    }

    fn after_rollback(self: &Arc<Self>, path: &str) {
        if self.journal.lock().rollback_stuck(path) {
            return self.retry_rollback(path);
        }
        self.resume_deferred(path);
        if !self.pending.lock().is_empty() {
            self.schedule_cleanup();
        }
    }

    pub fn wait_on(self: &Arc<Self>, plugin: &str, path: &str) -> bool {
        if self.journal.lock().rollback_stuck(path) {
            self.retry_rollback(path);
        }
        self.busy(plugin, Path::new(path))
    }

    fn retry_rollback(self: &Arc<Self>, path: &str) {
        if self.retrying.lock().insert(path.to_owned()) {
            self.rollback_round(path.to_owned(), 0);
        }
    }

    fn rollback_round(self: &Arc<Self>, path: String, attempt: u32) {
        let weak = Arc::downgrade(self);
        let gone = path.clone();
        let started = crate::counted::schedule_under(
            "ardia-plugins-v3-rollback",
            retry_delay(attempt),
            move || {
                let Some(me) = weak.upgrade() else {
                    return;
                };
                let again = Arc::clone(&me);
                let slot = path.clone();
                let pushed = me.lane.push(Box::new(move || {
                    let host = again.host();
                    if let Some(said) = extensions::finish_rollback(&host, &again.journal, &slot) {
                        log::warn!(target: "ardia_app::plugins::v3", "{slot}: {said}");
                    }
                    if again.journal.lock().rollback_stuck(&slot) {
                        return again.rollback_round(slot, attempt.saturating_add(1));
                    }
                    again.retrying.lock().remove(&slot);
                    again.after_rollback(&slot);
                }));
                if !pushed {
                    me.retrying.lock().remove(&path);
                }
            },
        );
        if !started {
            self.retrying.lock().remove(&gone);
        }
    }

    pub fn busy(&self, plugin: &str, target: &Path) -> bool {
        let path = target.to_string_lossy().into_owned();
        let busy = self.journal.lock().flying_anywhere(&path);
        if busy {
            self.deferred.lock().insert(path, plugin.to_owned());
        }
        busy
    }

    pub fn resume_deferred(&self, path: &str) {
        if self.journal.lock().flying_anywhere(path) {
            return;
        }
        let Some(plugin) = self.deferred.lock().remove(path) else {
            return;
        };
        let running = self
            .active
            .lock()
            .get(&plugin)
            .and_then(Weak::upgrade)
            .filter(|pillars| !pillars.is_retired());
        if let Some(pillars) = running {
            pillars.schedule_sync();
        }
    }

    pub fn late_install(
        self: &Arc<Self>,
        profile: &str,
        path: &str,
        reply: Result<serde_json::Value, String>,
    ) {
        let id = reply.ok().and_then(|reply| {
            let canceled = reply.get("canceled").and_then(serde_json::Value::as_bool) == Some(true);
            reply
                .get("id")
                .and_then(serde_json::Value::as_str)
                .filter(|id| !canceled && super::staging::valid_extension_id(id))
                .map(str::to_owned)
        });
        let me = Arc::clone(self);
        let (who, slot) = (profile.to_owned(), path.to_owned());
        let id_lane = id.clone();
        let pushed = self.lane.push(Box::new(move || {
            me.finish_late_install(&who, &slot, id_lane.as_deref());
        }));
        if !pushed
            && let Err(problem) = extensions::settle_late(
                &self.journal,
                profile,
                path,
                id.as_deref(),
                &Installed::default(),
            )
        {
            log::warn!(target: "ardia_app::plugins::v3", "a late extension install: {problem}");
        }
    }

    fn finish_late_install(self: &Arc<Self>, profile: &str, path: &str, id: Option<&str>) {
        let plugin = self
            .journal
            .lock()
            .pending()
            .iter()
            .find(|entry| !entry.discard && entry.profile == profile && entry.path == path)
            .map(|entry| entry.plugin.clone());
        let proof = id
            .and_then(|id| {
                let store = self.host().extension_store(profile)?;
                super::provenance::installed(&store, id)
            })
            .unwrap_or_default();
        if let Err(problem) = extensions::settle_late(&self.journal, profile, path, id, &proof) {
            log::warn!(target: "ardia_app::plugins::v3", "a late extension install: {problem}");
        }
        if self.journal.lock().owes_rollback(path) {
            let host = self.host();
            if let Some(problem) = extensions::finish_rollback(&host, &self.journal, path) {
                log::warn!(target: "ardia_app::plugins::v3", "{path}: {problem}");
            }
            self.after_rollback(path);
        } else {
            self.resume_deferred(path);
        }
        if self.is_safe() {
            self.reconcile_suspension();
        }
        let Some(plugin) = plugin else {
            return;
        };
        let running = self
            .active
            .lock()
            .get(&plugin)
            .and_then(Weak::upgrade)
            .filter(|pillars| !pillars.is_retired());
        match running {
            Some(pillars) => pillars.schedule_sync(),
            None => {
                if !self.live.lock().contains(&plugin) {
                    self.pending.lock().insert(plugin);
                }
                self.schedule_cleanup();
            }
        }
    }

    pub fn claim(&self, plugin: &str) {
        self.live.lock().insert(plugin.to_owned());
        self.pending.lock().remove(plugin);
    }

    pub fn holds(&self, plugin: &str) -> bool {
        self.live.lock().contains(plugin) || self.journal.lock().holds(plugin)
    }

    pub fn activate(&self, pillars: &Arc<Pillars>) {
        self.active
            .lock()
            .insert(pillars.id.clone(), Arc::downgrade(pillars));
    }

    pub fn deactivate(&self, pillars: &Pillars) {
        let mut active = self.active.lock();
        let current = active
            .get(&pillars.id)
            .is_some_and(|known| std::ptr::eq(known.as_ptr(), pillars));
        if current {
            active.remove(&pillars.id);
        }
    }

    pub fn pending(&self) -> BTreeSet<String> {
        self.pending.lock().clone()
    }

    pub fn retire_plugin(self: &Arc<Self>, plugin: &str, generation: u64) {
        self.live.lock().remove(plugin);
        self.kept.lock().remove(plugin);
        self.pending.lock().insert(plugin.to_owned());
        self.themes.clear(plugin);
        self.env.webkit_scripts(
            &super::host::owner_of(plugin),
            WebKitPlan::cleared(generation),
        );
        self.watch_profiles();
        self.schedule_cleanup();
    }

    pub fn set_safe(self: &Arc<Self>, on: bool) {
        self.safe.store(on, Ordering::Release);
        self.watch_profiles();
        self.schedule_suspension();
    }

    pub fn is_safe(&self) -> bool {
        self.safe.load(Ordering::Acquire)
    }

    fn schedule_suspension(self: &Arc<Self>) {
        let shared = Arc::clone(self);
        self.lane
            .push(Box::new(move || shared.reconcile_suspension()));
    }

    pub fn reconcile_suspension(self: &Arc<Self>) {
        let host = self.host();
        let safe = self.is_safe();
        let problems = if safe {
            suspension::suspend(&host, &self.journal, &self.suspensions, &self.data_dir)
        } else {
            suspension::resume(&host, &self.journal, &self.suspensions, &self.data_dir)
        };
        for problem in &problems {
            log::warn!(target: "ardia_app::plugins::v3", "Safe Mode extensions: {problem}");
        }
        let unpaused = if safe { problems } else { Vec::new() };
        let changed = *self.unpaused.lock() != unpaused;
        *self.unpaused.lock() = unpaused;
        if changed {
            self.env.changed();
        }
    }

    pub fn unpaused(&self) -> Vec<String> {
        self.unpaused.lock().clone()
    }

    pub fn retry_suspension(self: &Arc<Self>) {
        self.schedule_suspension();
    }

    pub fn profiles_changed(self: &Arc<Self>) {
        self.schedule_suspension();
        let active: Vec<Arc<Pillars>> = {
            let mut active = self.active.lock();
            active.retain(|_, known| known.strong_count() > 0);
            active.values().filter_map(Weak::upgrade).collect()
        };
        for pillars in active {
            pillars.rearm();
        }
        if !self.pending.lock().is_empty() {
            self.schedule_cleanup();
        }
    }

    fn watch_profiles(self: &Arc<Self>) {
        let mut slot = self.watch.lock();
        if slot.is_some() {
            return;
        }
        if let Some(state) = self.env.state() {
            *self.profiles_seen.lock() = Some(profiles_key(&state));
        }
        let weak = Arc::downgrade(self);
        *slot = self.env.watch(Box::new(move |state| {
            if let Some(shared) = weak.upgrade() {
                let seen = profiles_key(&state);
                let changed = shared.profiles_seen.lock().replace(seen.clone()) != Some(seen);
                if changed {
                    shared.profiles_changed();
                }
            }
        }));
    }

    fn schedule_cleanup(self: &Arc<Self>) {
        let epoch = self.cleanups.fetch_add(1, Ordering::AcqRel) + 1;
        self.cleanup_round(epoch, 0);
    }

    fn cleanup_round(self: &Arc<Self>, epoch: u64, attempt: u32) {
        let shared = Arc::clone(self);
        self.lane.push(Box::new(move || {
            if shared.cleanups.load(Ordering::Acquire) != epoch || !shared.cleanup_now() {
                return;
            }
            let again = Arc::downgrade(&shared);
            crate::counted::schedule_under(
                "ardia-plugins-v3-orphans",
                retry_delay(attempt),
                move || {
                    if let Some(again) = again.upgrade() {
                        again.cleanup_round(epoch, attempt.saturating_add(1));
                    }
                },
            );
        }));
    }

    pub fn cleanup_now(self: &Arc<Self>) -> bool {
        let host = self.host();
        if host.profiles().is_empty() {
            return true;
        }
        let live = self.live.lock().clone();
        let pending: BTreeSet<String> = self
            .pending
            .lock()
            .iter()
            .filter(|plugin| !live.contains(*plugin))
            .cloned()
            .collect();
        let mut keep: BTreeSet<String> = self.journal.lock().plugins();
        keep.extend(live.iter().cloned());
        keep.extend(self.kept.lock().iter().cloned());
        keep.retain(|plugin| !pending.contains(plugin));
        let done = extensions::reconcile_orphans(&host, &self.journal, &self.data_dir, &keep);
        for path in &done.waiting {
            if self.journal.lock().rollback_stuck(path) {
                self.retry_rollback(path);
            }
        }
        for problem in done.problems {
            if problem.contains(extensions::PROFILE_NOT_LOADED) {
                log::debug!(target: "ardia_app::plugins::v3", "plugin extension cleanup: {problem}");
            } else {
                log::warn!(target: "ardia_app::plugins::v3", "plugin extension cleanup: {problem}");
            }
        }
        let journal = self.journal.lock();
        let mut pending = self.pending.lock();
        pending.retain(|plugin| !live.contains(plugin) && journal.holds(plugin));
        !pending.is_empty()
    }

    pub fn stop(&self) {
        self.watch.lock().take();
        self.lane.stop();
    }
}
