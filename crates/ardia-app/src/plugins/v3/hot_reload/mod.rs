pub mod fingerprint;
pub mod plan;
pub mod settle;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::manager::Manager;
use super::manifest::ManifestV3;
use crate::folder_watch::FolderWatcher;
use fingerprint::Fingerprint;
use plan::Plan;
use settle::Settle;

pub const QUIET: Duration = Duration::from_millis(20);
pub const LONGEST_WAIT: Duration = Duration::from_millis(250);
pub const WATCH_LATENCY: Duration = Duration::from_millis(5);
pub const BUDGET: Duration = Duration::from_millis(50);

#[derive(Clone, Debug)]
pub struct Tracked {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: ManifestV3,
}

struct Watched {
    dir: PathBuf,
    shown: String,
    manifest: ManifestV3,
    prints: Fingerprint,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    pub id: String,
    pub plan: Plan,
    pub took: Duration,
    pub outcome: Result<(), String>,
}

struct State {
    watched: BTreeMap<String, Watched>,
    settle: Settle,
    armed: bool,
}

pub struct HotReloader {
    manager: Weak<Manager>,
    watcher: Mutex<Option<Arc<FolderWatcher>>>,
    state: Mutex<State>,
    stopped: std::sync::atomic::AtomicBool,
    auto: bool,
}

fn shown(dir: &std::path::Path) -> String {
    crate::folder_watch::resolved(&dir.to_string_lossy())
}

pub fn apply(manager: &Arc<Manager>, id: &str, plan: &Plan) -> Applied {
    let started = Instant::now();
    let outcome = if plan.restarts_runtime() {
        manager.reload(id)
    } else {
        match manager.pillars(id) {
            Some(pillars) => {
                let assets = if plan.page_assets {
                    pillars.reread_page_assets()
                } else {
                    Ok(())
                };
                if !plan.extensions.is_empty() {
                    pillars.reload();
                }
                assets
            }
            None if plan.is_empty() => Ok(()),
            None => Err(format!(
                "{id} has no page scripts, styles or extensions running"
            )),
        }
    };
    let took = started.elapsed();
    manager.note_reload(id, took);
    ardia_telemetry::counts::count(if outcome.is_ok() {
        "plugins_v3_hot_reloads"
    } else {
        "plugins_v3_hot_reload_failures"
    });
    if took > BUDGET {
        ardia_telemetry::counts::count("plugins_v3_hot_reloads_over_budget");
    }
    Applied {
        id: id.to_owned(),
        plan: plan.clone(),
        took,
        outcome,
    }
}

impl HotReloader {
    pub fn new(manager: &Arc<Manager>) -> Arc<HotReloader> {
        HotReloader::build(manager, false)
    }

    fn build(manager: &Arc<Manager>, auto: bool) -> Arc<HotReloader> {
        Arc::new(HotReloader {
            manager: Arc::downgrade(manager),
            watcher: Mutex::new(None),
            state: Mutex::new(State {
                watched: BTreeMap::new(),
                settle: Settle::new(QUIET, LONGEST_WAIT),
                armed: false,
            }),
            stopped: std::sync::atomic::AtomicBool::new(false),
            auto,
        })
    }

    pub fn start(manager: &Arc<Manager>) -> Arc<HotReloader> {
        let me = HotReloader::build(manager, true);
        let weak = Arc::downgrade(&me);
        let telemetry = ardia_telemetry::scope::Carried::here();
        let watcher = Arc::new(FolderWatcher::with_latency(
            WATCH_LATENCY,
            Box::new(move |roots| {
                if let Some(me) = weak.upgrade() {
                    telemetry.run(|| me.noticed(&roots, Instant::now()));
                }
            }),
        ));
        *me.watcher.lock() = Some(watcher);
        me
    }

    fn stopped(&self) -> bool {
        self.stopped.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn track(&self, running: Vec<Tracked>) {
        if self.stopped() {
            return;
        }
        let paths = {
            let mut state = self.state.lock();
            let mut next = BTreeMap::new();
            for tracked in running {
                let kept = state
                    .watched
                    .remove(&tracked.id)
                    .filter(|known| known.dir == tracked.dir);
                let prints = match kept {
                    Some(known) if known.manifest == tracked.manifest => known.prints,
                    _ => Fingerprint::scan(&tracked.dir),
                };
                next.insert(
                    tracked.id,
                    Watched {
                        shown: shown(&tracked.dir),
                        dir: tracked.dir,
                        manifest: tracked.manifest,
                        prints,
                    },
                );
            }
            let State {
                watched, settle, ..
            } = &mut *state;
            for gone in watched.keys() {
                settle.forget(gone);
            }
            state.watched = next;
            state
                .watched
                .values()
                .map(|watched| watched.shown.clone())
                .collect::<Vec<_>>()
        };
        if let Some(watcher) = self.watcher.lock().clone() {
            watcher.watch(paths);
        }
    }

    pub fn tracked(&self) -> Vec<String> {
        self.state.lock().watched.keys().cloned().collect()
    }

    pub fn owner_of(&self, root: &str) -> Option<String> {
        self.state
            .lock()
            .watched
            .iter()
            .find(|(_, watched)| crate::folder_watch::touches(root, &watched.shown))
            .map(|(id, _)| id.clone())
    }

    pub fn noticed(self: &Arc<Self>, roots: &[String], now: Instant) {
        if self.stopped() {
            return;
        }
        let wait = {
            let mut state = self.state.lock();
            let ids: Vec<String> = state
                .watched
                .iter()
                .filter(|(_, watched)| {
                    roots
                        .iter()
                        .any(|root| crate::folder_watch::touches(root, &watched.shown))
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in &ids {
                state.settle.note(id, now);
            }
            if ids.is_empty() || state.armed || !self.auto {
                return;
            }
            state.armed = true;
            state.settle.next_check(now).unwrap_or(QUIET)
        };
        self.arm(wait);
    }

    fn arm(self: &Arc<Self>, wait: Duration) {
        let me = Arc::clone(self);
        let armed =
            crate::counted::schedule_under("ardia-plugins-v3-hot-reload", wait, move || {
                me.settle(Instant::now());
            });
        if !armed {
            self.state.lock().armed = false;
        }
    }

    pub fn rescan(&self, id: &str) -> Option<Plan> {
        let mut state = self.state.lock();
        let watched = state.watched.get_mut(id)?;
        let fresh = Fingerprint::scan(&watched.dir);
        let changed = fresh.changed_since(&watched.prints);
        watched.prints = fresh;
        let plan = plan::plan(&watched.manifest, &changed);
        (!plan.is_empty()).then_some(plan)
    }

    pub fn settle(self: &Arc<Self>, now: Instant) -> Vec<(String, Plan)> {
        if self.stopped() {
            return Vec::new();
        }
        let (due, again) = {
            let mut state = self.state.lock();
            let due = state.settle.due(now);
            let again = state.settle.next_check(now).filter(|_| self.auto);
            state.armed = again.is_some();
            (due, again)
        };
        if let Some(wait) = again {
            self.arm(wait);
        }
        let plans: Vec<(String, Plan)> = due
            .into_iter()
            .filter_map(|id| self.rescan(&id).map(|plan| (id, plan)))
            .collect();
        if self.stopped() || !self.auto {
            return plans;
        }
        for (id, plan) in &plans {
            self.dispatch(id.clone(), plan.clone());
        }
        plans
    }

    fn dispatch(&self, id: String, plan: Plan) {
        let Some(manager) = self.manager.upgrade() else {
            return;
        };
        let spawned = crate::counted::thread_under(
            "ardia-plugins-v3-hot-reload",
            crate::counted::token(),
            move || {
                let applied = apply(&manager, &id, &plan);
                match &applied.outcome {
                    Ok(()) => {
                        log::info!(target: "ardia_app::plugins::v3", "{id} hot-reloaded {} file(s) in {:.1} ms", plan.files.len(), applied.took.as_secs_f64() * 1000.0)
                    }
                    Err(problem) => {
                        log::warn!(target: "ardia_app::plugins::v3", "{id} didn't hot-reload: {problem}")
                    }
                }
            },
        );
        if spawned.is_err() {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't start a hot reload");
        }
    }

    pub fn stop(&self) {
        self.stopped
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(watcher) = self.watcher.lock().take() {
            watcher.stop();
        }
        let mut state = self.state.lock();
        state.watched.clear();
        state.settle = Settle::new(QUIET, LONGEST_WAIT);
        state.armed = false;
    }
}
