use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::host::PluginCtx;
use super::super::hot_reload::Tracked;
use super::super::manifest::ManifestV3;
use super::super::safe_mode::SafeModeReason;
use super::super::ui::UiOp;
use super::Manager;

pub struct Inspected {
    pub id: String,
    pub manifest: Option<ManifestV3>,
    pub problems: Vec<String>,
    pub ctx: Option<Arc<PluginCtx>>,
}

fn counted(reason: SafeModeReason) -> &'static str {
    match reason {
        SafeModeReason::Flag => "plugins_v3_safe_mode_flag",
        SafeModeReason::ShiftAtLaunch => "plugins_v3_safe_mode_shift",
        SafeModeReason::CrashGuard => "plugins_v3_safe_mode_crash_guard",
        SafeModeReason::Chord => "plugins_v3_safe_mode_chord",
        SafeModeReason::Inspector => "plugins_v3_safe_mode_inspector",
    }
}

impl Manager {
    pub fn safe_mode(&self) -> Option<SafeModeReason> {
        *self.safe_mode.lock()
    }

    pub(super) fn refuses_in_safe_mode(&self) -> bool {
        self.safe_mode.lock().is_some()
    }

    pub fn enter_safe_mode(self: &Arc<Self>, reason: SafeModeReason) -> bool {
        let seq = self.safe_mode_requests.latest();
        self.enter_safe_mode_as(reason, seq)
    }

    fn enter_safe_mode_as(self: &Arc<Self>, reason: SafeModeReason, seq: u64) -> bool {
        let _serial = self.lifecycle.lock();
        {
            let mut on = self.safe_mode.lock();
            if on.is_some() {
                return false;
            }
            *on = Some(reason);
        }
        self.ui.send(UiOp::SafeMode { on: true, seq });
        let paused = self
            .ids()
            .iter()
            .filter(|id| self.stop_locked(id, false))
            .count();
        self.pillar_shared.set_safe(true);
        self.refresh_hot();
        ardia_telemetry::counts::count(counted(reason));
        ardia_telemetry::counts::add("plugins_v3_safe_mode_paused", paused as u64);
        log::warn!(target: "ardia_app::plugins::v3", "Safe Mode is on ({}): paused {paused} plugin(s)", reason.as_str());
        self.env.toast("Plugins are paused", reason.banner());
        self.env.changed();
        true
    }

    pub fn exit_safe_mode(self: &Arc<Self>) -> Result<usize, String> {
        let seq = self.safe_mode_requests.latest();
        self.exit_safe_mode_as(seq)
    }

    fn exit_safe_mode_as(self: &Arc<Self>, seq: u64) -> Result<usize, String> {
        let _serial = self.lifecycle.lock();
        if self.safe_mode.lock().take().is_none() {
            return Ok(0);
        }
        self.ui.send(UiOp::SafeMode { on: false, seq });
        self.pillar_shared.set_safe(false);
        let mut started = 0;
        let mut problems = Vec::new();
        for id in self.ids() {
            if !self
                .effective(&id)
                .is_some_and(|effective| effective.enabled)
            {
                continue;
            }
            match self.start_or_retire(&id) {
                Ok(()) => started += 1,
                Err(problem) => problems.push(format!("{id}: {problem}")),
            }
        }
        self.refresh_hot();
        ardia_telemetry::counts::count("plugins_v3_safe_mode_exited");
        self.env.changed();
        if problems.is_empty() {
            Ok(started)
        } else {
            Err(problems.join("; "))
        }
    }

    pub fn safe_mode_unpaused(&self) -> Vec<String> {
        if self.refuses_in_safe_mode() {
            self.pillar_shared.unpaused()
        } else {
            Vec::new()
        }
    }

    pub fn retry_safe_pause(&self) -> Result<(), String> {
        if !self.refuses_in_safe_mode() {
            return Err("Safe Mode is off, so there's nothing to pause".into());
        }
        self.pillar_shared.retry_suspension();
        Ok(())
    }

    pub fn safe_mode_stamp(&self) -> u64 {
        self.safe_mode_requests.stamp()
    }

    pub fn answer_safe_mode(self: &Arc<Self>, stamp: u64, wish: Option<SafeModeReason>) -> bool {
        self.safe_mode_requests
            .run_if_latest(stamp, || match wish {
                Some(reason) => {
                    self.enter_safe_mode_as(reason, stamp);
                }
                None => {
                    if let Err(problem) = self.exit_safe_mode_as(stamp) {
                        log::warn!(target: "ardia_app::plugins::v3", "plugins didn't all resume: {problem}");
                    }
                }
            })
            .is_some()
    }

    pub fn request_safe_mode(self: &Arc<Self>, wish: Option<SafeModeReason>) -> u64 {
        let stamp = self.safe_mode_stamp();
        let manager = Arc::clone(self);
        let spawned = crate::counted::thread_under(
            "ardia-plugins-v3-safe-mode",
            crate::counted::token(),
            move || {
                manager.answer_safe_mode(stamp, wish);
            },
        );
        if spawned.is_err() {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't change Safe Mode");
        }
        stamp
    }

    pub fn reload_timed(self: &Arc<Self>, id: &str) -> Result<Duration, String> {
        let started = Instant::now();
        let outcome = self.reload(id);
        let took = started.elapsed();
        self.note_reload(id, took);
        outcome.map(|()| took)
    }

    pub fn note_reload(&self, id: &str, took: Duration) {
        self.reload_times
            .lock()
            .insert(id.to_owned(), took.as_secs_f64() * 1000.0);
    }

    pub fn start_hot_reload(self: &Arc<Self>) {
        if self.closing() {
            return;
        }
        let hot = super::super::hot_reload::HotReloader::start(self);
        if let Some(previous) = self.hot.lock().replace(hot) {
            previous.stop();
        }
        self.refresh_hot();
    }

    pub(super) fn refresh_hot(&self) {
        let Some(hot) = self.hot.lock().clone() else {
            return;
        };
        hot.track(self.hot_targets());
    }

    pub fn hot_targets(&self) -> Vec<Tracked> {
        if self.closing() || self.refuses_in_safe_mode() {
            return Vec::new();
        }
        let book = self.book.lock();
        self.plugins
            .lock()
            .iter()
            .filter_map(|(id, entry)| match &entry.running {
                Some(running) => Some(Tracked {
                    id: id.clone(),
                    dir: running.dir.clone(),
                    manifest: Some(running.ctx.manifest.clone()),
                }),
                None => {
                    let grants = book.get(id)?;
                    let enabled = match &entry.found.manifest {
                        Ok(manifest) => super::super::grants::effective(manifest, grants).enabled,
                        Err(_) => grants.enabled,
                    };
                    enabled.then(|| Tracked {
                        id: id.clone(),
                        dir: entry.found.dir.clone(),
                        manifest: entry.found.manifest.as_ref().ok().cloned(),
                    })
                }
            })
            .collect()
    }

    #[cfg(test)]
    pub fn install_hot(&self, hot: Arc<super::super::hot_reload::HotReloader>) {
        if let Some(previous) = self.hot.lock().replace(hot) {
            previous.stop();
        }
    }

    pub(super) fn stop_hot_reload(&self) {
        if let Some(hot) = self.hot.lock().take() {
            hot.stop();
        }
    }

    pub fn last_reload_ms(&self, id: &str) -> Option<f64> {
        self.reload_times.lock().get(id).copied()
    }

    pub fn plugins_would_run(&self) -> bool {
        let found = super::super::discovery::discover(&self.roots());
        let book = self.book.lock();
        found.iter().any(|found| {
            found.manifest.as_ref().is_ok_and(|manifest| {
                book.get(&found.id)
                    .is_some_and(|grants| super::super::grants::effective(manifest, grants).enabled)
            })
        })
    }

    pub fn inspected(&self) -> Vec<Inspected> {
        self.plugins
            .lock()
            .iter()
            .map(|(id, entry)| Inspected {
                id: id.clone(),
                manifest: entry.found.manifest.as_ref().ok().cloned(),
                problems: entry.problems.clone(),
                ctx: entry
                    .running
                    .as_ref()
                    .map(|running| Arc::clone(&running.ctx)),
            })
            .collect()
    }
}
