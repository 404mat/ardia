use std::sync::Arc;

use super::super::pillars;
use super::Manager;

impl Manager {
    pub(super) fn parks(&self, id: &str) -> bool {
        let broken = self
            .plugins
            .lock()
            .get(id)
            .is_some_and(|entry| entry.found.manifest.is_err());
        broken
            && self
                .book
                .lock()
                .get(id)
                .is_some_and(|grants| grants.enabled)
    }

    pub(super) fn stop_stale(&self, id: &str) {
        if self.parks(id) {
            if self.stop_locked(id, false) {
                log::warn!(target: "ardia_app::plugins::v3", "{id} paused: its plugin.json doesn't parse, so it waits for a fix");
            }
        } else if self.disable_locked(id) {
            log::warn!(target: "ardia_app::plugins::v3", "{id} stopped: its plugin.json changed, so it needs a fresh review");
        }
    }

    pub(super) fn disable_locked(&self, id: &str) -> bool {
        let stopped = self.stop_locked(id, true);
        if !stopped {
            self.retire_leftovers(id);
        }
        stopped
    }

    pub(super) fn retire_leftovers(&self, id: &str) {
        if self.pillar_shared.holds(id) {
            self.pillar_shared
                .retire_plugin(id, pillars::latest_generation());
        }
    }

    pub(super) fn start_or_retire(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let started = self.enable_locked(id);
        if (started.is_err() || !self.is_running(id)) && !self.parks(id) {
            self.retire_leftovers(id);
        }
        started
    }

    pub fn reconcile(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let _serial = self.lifecycle.lock();
        self.reconcile_locked(id)
    }

    fn reconcile_locked(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let wanted = self
            .manifest(id)
            .and_then(|manifest| Some((self.effective(id)?, manifest)))
            .filter(|(effective, _)| effective.enabled);
        match (wanted, self.running(id)) {
            (Some((effective, manifest)), Some(ctx)) => {
                if ctx.effective == effective && ctx.manifest == manifest {
                    return Ok(());
                }
                self.stop_locked(id, false);
                self.start_or_retire(id)
            }
            (Some(_), None) => self.enable_locked(id),
            (None, Some(_)) => {
                if self.parks(id) {
                    self.stop_locked(id, false);
                } else {
                    self.disable_locked(id);
                }
                Ok(())
            }
            (None, None) => {
                if !self.parks(id) {
                    self.retire_leftovers(id);
                }
                Ok(())
            }
        }
    }
}
