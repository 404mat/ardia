pub mod fingerprint;
pub mod plan;
pub mod settle;

#[cfg(test)]
mod recover_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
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
pub const EXTENSION_WAIT: Duration = Duration::from_secs(30);
pub const WORKER: &str = "ardia-plugins-v3-hot-reload";
pub const NOT_RUNNING: &str = "it has no page scripts, styles or extensions running";

pub type Scanner = Arc<dyn Fn(&Path) -> Fingerprint + Send + Sync>;

#[derive(Clone, Debug)]
pub struct Tracked {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: Option<ManifestV3>,
}

struct Watched {
    dir: PathBuf,
    shown: String,
    manifest: Option<ManifestV3>,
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
    queue: BTreeSet<String>,
    working: bool,
}

pub struct HotReloader {
    manager: Weak<Manager>,
    watcher: Mutex<Option<Arc<FolderWatcher>>>,
    state: Mutex<State>,
    tracking: Mutex<()>,
    stopped: AtomicBool,
    auto: bool,
    scanner: Scanner,
}

fn shown(dir: &Path) -> String {
    crate::folder_watch::resolved(&dir.to_string_lossy())
}

fn reload_extensions(
    manager: &Arc<Manager>,
    id: &str,
    names: &BTreeSet<String>,
) -> Result<(), String> {
    let Some(pillars) = manager.pillars(id) else {
        return Err(format!("{id}: {NOT_RUNNING}"));
    };
    let (done, finished) = std::sync::mpsc::channel();
    pillars.reload_extensions(
        names.clone(),
        Box::new(move |outcome| {
            let _ = done.send(outcome);
        }),
    );
    finished
        .recv_timeout(EXTENSION_WAIT)
        .unwrap_or_else(|_| Err(format!("{id}: the engine didn't reload its extensions")))
}

fn run_plan(manager: &Arc<Manager>, id: &str, plan: &Plan) -> Result<(), String> {
    if plan.restarts_runtime() {
        return manager.reload(id);
    }
    let Some(pillars) = manager.pillars(id) else {
        return if plan.is_empty() {
            Ok(())
        } else if manager.is_running(id) {
            Err(format!("{id}: {NOT_RUNNING}"))
        } else {
            manager.reload(id)
        };
    };
    let assets = if plan.page_assets {
        pillars.reread_page_assets()
    } else {
        Ok(())
    };
    let extensions = if plan.extensions.is_empty() {
        Ok(())
    } else {
        reload_extensions(manager, id, &plan.extensions)
    };
    assets.and(extensions)
}

pub fn apply(manager: &Arc<Manager>, id: &str, plan: &Plan) -> Applied {
    let started = Instant::now();
    let outcome = run_plan(manager, id, plan);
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
        HotReloader::build(
            manager,
            false,
            Arc::new(|dir: &Path| Fingerprint::scan(dir)),
        )
    }

    pub fn build(manager: &Arc<Manager>, auto: bool, scanner: Scanner) -> Arc<HotReloader> {
        Arc::new(HotReloader {
            manager: Arc::downgrade(manager),
            watcher: Mutex::new(None),
            state: Mutex::new(State {
                watched: BTreeMap::new(),
                settle: Settle::new(QUIET, LONGEST_WAIT),
                armed: false,
                queue: BTreeSet::new(),
                working: false,
            }),
            tracking: Mutex::new(()),
            stopped: AtomicBool::new(false),
            auto,
            scanner,
        })
    }

    pub fn start(manager: &Arc<Manager>) -> Arc<HotReloader> {
        let me = HotReloader::build(manager, true, Arc::new(|dir: &Path| Fingerprint::scan(dir)));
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
        self.stopped.load(Ordering::Acquire)
    }

    pub fn track(&self, running: Vec<Tracked>) {
        if self.stopped() {
            return;
        }
        let _one_at_a_time = self.tracking.lock();
        let wanted: Vec<(Tracked, bool)> = {
            let state = self.state.lock();
            running
                .into_iter()
                .map(|tracked| {
                    let reusable = state.watched.get(&tracked.id).is_some_and(|known| {
                        known.dir == tracked.dir && known.manifest == tracked.manifest
                    });
                    (tracked, !reusable)
                })
                .collect()
        };
        let fresh: Vec<(Tracked, Option<Fingerprint>)> = wanted
            .into_iter()
            .map(|(tracked, scan)| {
                let prints = scan.then(|| (self.scanner)(tracked.dir.as_path()));
                (tracked, prints)
            })
            .collect();
        if self.stopped() {
            return;
        }
        let paths = {
            let mut state = self.state.lock();
            let mut next = BTreeMap::new();
            for (tracked, scanned) in fresh {
                let known = state
                    .watched
                    .remove(&tracked.id)
                    .filter(|known| known.dir == tracked.dir);
                let prints = match (scanned, known) {
                    (Some(prints), _) => prints,
                    (None, Some(known)) => known.prints,
                    (None, None) => continue,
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
                watched,
                settle,
                queue,
                ..
            } = &mut *state;
            for gone in watched.keys() {
                settle.forget(gone);
                queue.remove(gone);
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
        let armed = crate::counted::schedule_under(WORKER, wait, move || {
            me.settle(Instant::now());
        });
        if !armed {
            self.state.lock().armed = false;
        }
    }

    pub fn rescan(&self, id: &str) -> Option<Plan> {
        let dir = self.state.lock().watched.get(id)?.dir.clone();
        let fresh = (self.scanner)(dir.as_path());
        if self.stopped() {
            return None;
        }
        let mut state = self.state.lock();
        let watched = state
            .watched
            .get_mut(id)
            .filter(|watched| watched.dir == dir)?;
        let changed = fresh.changed_since(&watched.prints);
        watched.prints = fresh;
        let plan = match &watched.manifest {
            Some(manifest) => plan::plan(manifest, &changed),
            None => plan::unparsed(&changed),
        };
        (!plan.is_empty()).then_some(plan)
    }

    pub fn settle(self: &Arc<Self>, now: Instant) -> Vec<(String, Plan)> {
        if self.stopped() {
            return Vec::new();
        }
        let (due, again, work) = {
            let mut state = self.state.lock();
            let due = state.settle.due(now);
            let again = state.settle.next_check(now).filter(|_| self.auto);
            state.armed = again.is_some();
            let mut work = false;
            if self.auto && !due.is_empty() {
                state.queue.extend(due.iter().cloned());
                work = !std::mem::replace(&mut state.working, true);
            }
            (due, again, work)
        };
        if let Some(wait) = again {
            self.arm(wait);
        }
        if self.auto {
            if work {
                self.spawn_worker();
            }
            return Vec::new();
        }
        due.into_iter()
            .filter_map(|id| self.rescan(&id).map(|plan| (id, plan)))
            .collect()
    }

    fn spawn_worker(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let spawned = crate::counted::thread_under(WORKER, crate::counted::token(), move || {
            me.drain();
        });
        if spawned.is_err() {
            self.state.lock().working = false;
            log::warn!(target: "ardia_app::plugins::v3", "couldn't start a hot reload");
        }
    }

    fn next_due(&self) -> Option<String> {
        let mut state = self.state.lock();
        let next = state.queue.pop_first().filter(|_| !self.stopped());
        if next.is_none() {
            state.working = false;
        }
        next
    }

    fn drain(&self) {
        while let Some(id) = self.next_due() {
            if let Some(plan) = self.rescan(&id) {
                self.dispatch(&id, &plan);
            }
        }
    }

    fn dispatch(&self, id: &str, plan: &Plan) {
        let Some(manager) = self.manager.upgrade().filter(|_| !self.stopped()) else {
            return;
        };
        let applied = apply(&manager, id, plan);
        match &applied.outcome {
            Ok(()) => {
                log::info!(target: "ardia_app::plugins::v3", "{id} hot-reloaded {} file(s) in {:.1} ms", plan.files.len(), applied.took.as_secs_f64() * 1000.0)
            }
            Err(problem) => {
                log::warn!(target: "ardia_app::plugins::v3", "{id} didn't hot-reload: {problem}")
            }
        }
    }

    pub fn working(&self) -> bool {
        self.state.lock().working
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(watcher) = self.watcher.lock().take() {
            watcher.stop();
        }
        let mut state = self.state.lock();
        state.watched.clear();
        state.queue.clear();
        state.settle = Settle::new(QUIET, LONGEST_WAIT);
        state.armed = false;
    }
}
