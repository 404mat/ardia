use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::super::manager::{Manager, PillarsHook};
use super::super::pillars::{Pillars, SyncDone};
use super::plan::Plan;
use super::{BUDGET, NOT_RUNNING};

#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    pub id: String,
    pub plan: Plan,
    pub took: Duration,
    pub outcome: Result<(), String>,
}

pub type AppliedDone = Box<dyn FnOnce(Applied) + Send>;

enum Step {
    Done(Result<(), String>),
    Extensions {
        pillars: Arc<Pillars>,
        names: BTreeSet<String>,
        assets: Result<(), String>,
    },
}

fn begin(manager: &Arc<Manager>, id: &str, plan: &Plan) -> Step {
    if plan.restarts_runtime() {
        return Step::Done(manager.reload(id));
    }
    let Some(pillars) = manager.pillars(id) else {
        return Step::Done(if plan.is_empty() {
            Ok(())
        } else if manager.is_running(id) {
            Err(format!("{id}: {NOT_RUNNING}"))
        } else {
            manager.reload(id)
        });
    };
    let assets = if plan.page_assets {
        pillars.reread_page_assets()
    } else {
        Ok(())
    };
    if plan.extensions.is_empty() {
        return Step::Done(assets);
    }
    Step::Extensions {
        pillars,
        names: plan.extensions.clone(),
        assets,
    }
}

fn record(manager: &Manager, id: &str, took: Duration, outcome: &Result<(), String>) {
    manager.note_reload(id, took);
    ardia_telemetry::counts::count(if outcome.is_ok() {
        "plugins_v3_hot_reloads"
    } else {
        "plugins_v3_hot_reload_failures"
    });
    if took > BUDGET {
        ardia_telemetry::counts::count("plugins_v3_hot_reloads_over_budget");
    }
}

pub fn apply_then(manager: &Arc<Manager>, id: &str, plan: &Plan, done: AppliedDone) {
    let started = Instant::now();
    let weak = Arc::downgrade(manager);
    let owned_id = id.to_owned();
    let owned_plan = plan.clone();
    let finish = move |outcome: Result<(), String>| {
        let took = started.elapsed();
        if let Some(manager) = weak.upgrade() {
            record(&manager, &owned_id, took, &outcome);
        }
        done(Applied {
            id: owned_id,
            plan: owned_plan,
            took,
            outcome,
        });
    };
    if plan.restarts_runtime() && !plan.extensions.is_empty() {
        return restart_then(manager, id, plan.extensions.clone(), Box::new(finish));
    }
    match begin(manager, id, plan) {
        Step::Done(outcome) => finish(outcome),
        Step::Extensions {
            pillars,
            names,
            assets,
        } => pillars.reload_extensions(
            names,
            Box::new(move |reloaded| finish(assets.and(reloaded))),
        ),
    }
}

fn restart_then(manager: &Arc<Manager>, id: &str, names: BTreeSet<String>, finish: SyncDone) {
    let slot = Arc::new(Mutex::new(Some(finish)));
    let hooked = Arc::new(AtomicBool::new(false));
    let (synced, flag) = (Arc::clone(&slot), Arc::clone(&hooked));
    let hook: PillarsHook = Box::new(move |pillars: &Arc<Pillars>| {
        flag.store(true, Ordering::Release);
        pillars.expect_reload(
            names,
            Box::new(move |outcome| {
                if let Some(finish) = synced.lock().take() {
                    finish(outcome);
                }
            }),
        );
    });
    let reloaded = manager.reload_with(id, Some(hook));
    if (reloaded.is_err() || !hooked.load(Ordering::Acquire))
        && let Some(finish) = slot.lock().take()
    {
        finish(reloaded);
    }
}
