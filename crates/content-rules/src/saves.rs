use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::turns::Turn;

pub type Write = Box<dyn Fn() -> io::Result<()> + Send>;
type Job = Box<dyn FnOnce() + Send>;

type Refused = BTreeMap<&'static str, (u64, Turn, Write)>;

#[derive(Default)]
pub struct Saves {
    progress: Mutex<Progress>,
    changed: Condvar,
}

#[derive(Default)]
struct Progress {
    running: usize,
    refused: Refused,
    generation: BTreeMap<&'static str, u64>,
}

pub struct Saving(Arc<Saves>);

struct Retry {
    refused: Refused,
    saving: Saving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Saved,
    Refused,
    StillSaving,
}

impl Saves {
    pub fn begin(self: &Arc<Self>) -> Saving {
        self.progress().running += 1;
        Saving(self.clone())
    }

    pub fn settle_by(
        self: &Arc<Self>,
        deadline: Instant,
        start: impl FnOnce(Job) -> io::Result<()>,
    ) -> Ended {
        let Some(mut progress) = self.idle_by(deadline) else {
            return Ended::StillSaving;
        };
        if progress.refused.is_empty() {
            return Ended::Saved;
        }
        let refused = std::mem::take(&mut progress.refused);
        progress.running += 1;
        drop(progress);
        let retry = Retry {
            refused,
            saving: Saving(self.clone()),
        };
        if start(Box::new(move || retry.run())).is_err() {
            return Ended::Refused;
        }
        match self.idle_by(deadline) {
            None => Ended::StillSaving,
            Some(progress) if progress.refused.is_empty() => Ended::Saved,
            Some(_) => Ended::Refused,
        }
    }

    fn restore(&self, refused: Refused) {
        if refused.is_empty() {
            return;
        }
        let mut progress = self.progress();
        for (file, (generation, turn, write)) in refused {
            if progress.generation.get(file).copied() == Some(generation) {
                progress
                    .refused
                    .entry(file)
                    .or_insert((generation, turn, write));
            }
        }
    }

    fn progress(&self) -> MutexGuard<'_, Progress> {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn idle_by(&self, deadline: Instant) -> Option<MutexGuard<'_, Progress>> {
        let left = deadline.saturating_duration_since(Instant::now());
        let (progress, _) = self
            .changed
            .wait_timeout_while(self.progress(), left, |progress| progress.running > 0)
            .unwrap_or_else(PoisonError::into_inner);
        (progress.running == 0).then_some(progress)
    }
}

impl Progress {
    fn bump(&mut self, file: &'static str) -> u64 {
        let generation = self.generation.entry(file).or_default();
        *generation += 1;
        *generation
    }
}

impl Retry {
    fn run(mut self) {
        while let Some((file, (_, turn, write))) = self.refused.pop_first() {
            self.saving.write(file, turn, write);
        }
    }
}

impl Drop for Retry {
    fn drop(&mut self) {
        self.saving.0.restore(std::mem::take(&mut self.refused));
    }
}

impl Saving {
    pub fn run(self, file: &'static str, turn: Turn, write: Write) {
        self.write(file, turn, write);
    }

    pub fn run_once(self, file: &'static str, turn: Turn, write: Write) {
        turn.run(|| {
            let mut progress = self.0.progress();
            progress.bump(file);
            progress.refused.remove(file);
            drop(progress);
            let _ = write();
        });
    }

    fn write(&self, file: &'static str, turn: Turn, write: Write) {
        let same = turn.clone();
        turn.run(|| {
            let made = write();
            let mut progress = self.0.progress();
            let generation = progress.bump(file);
            progress.refused.remove(file);
            if made.is_err() {
                progress.refused.insert(file, (generation, same, write));
            }
        });
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        self.0.progress().running -= 1;
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
#[path = "saves/tests.rs"]
mod tests;
