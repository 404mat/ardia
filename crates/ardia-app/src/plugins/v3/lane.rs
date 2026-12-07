use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use serde_json::{Value, json};

use super::env::V3Env;
use super::extensions::ExtensionHost;

pub const ENGINE_WAIT: Duration = Duration::from_secs(30);

pub type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Pending {
    count: Mutex<usize>,
    idle: Condvar,
}

impl Pending {
    fn finish(&self) {
        let mut count = self.count.lock();
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.idle.notify_all();
        }
    }
}

#[derive(Default)]
pub struct Lane {
    sender: Mutex<Option<Sender<Job>>>,
    pending: Arc<Pending>,
    stopped: AtomicBool,
}

fn run(jobs: &Receiver<Job>, pending: &Pending) {
    for job in jobs.iter() {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
            ardia_telemetry::plugins_v3::failed(ardia_telemetry::plugins_v3::Failure::Teardown);
        }
        pending.finish();
    }
}

impl Lane {
    pub fn new() -> Arc<Lane> {
        Arc::default()
    }

    pub fn push(&self, job: Job) -> bool {
        if self.stopped.load(Ordering::Acquire) {
            return false;
        }
        let mut sender = self.sender.lock();
        if sender.is_none() {
            let (send, jobs) = std::sync::mpsc::channel::<Job>();
            let pending = Arc::clone(&self.pending);
            let started = crate::counted::thread_under(
                "ardia-plugins-v3-extensions",
                crate::counted::token(),
                move || run(&jobs, &pending),
            );
            if started.is_err() {
                return false;
            }
            *sender = Some(send);
        }
        *self.pending.count.lock() += 1;
        let sent = sender.as_ref().is_some_and(|send| send.send(job).is_ok());
        if !sent {
            self.pending.finish();
        }
        sent
    }

    pub fn settle(&self, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        let mut count = self.pending.count.lock();
        while *count > 0 {
            if self
                .pending
                .idle
                .wait_until(&mut count, deadline)
                .timed_out()
            {
                return false;
            }
        }
        true
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.sender.lock().take();
    }
}

pub type LateInstall = Arc<dyn Fn(&str, &str, Result<Value, String>) + Send + Sync>;

pub const DROPPED: &str = "the engine dropped the request";

pub type Late = Box<dyn FnOnce(Result<Value, String>) + Send>;

pub enum ReplyState {
    Pending,
    Delivered(Result<Value, String>),
    TimedOut(Option<Late>),
    Finished,
}

#[derive(Clone)]
pub struct ReplySlot(Arc<(Mutex<ReplyState>, Condvar)>);

impl Default for ReplySlot {
    fn default() -> ReplySlot {
        ReplySlot(Arc::new((Mutex::new(ReplyState::Pending), Condvar::new())))
    }
}

impl ReplySlot {
    pub fn give(&self, reply: Result<Value, String>) {
        let (state, ready) = &*self.0;
        let mut state = state.lock();
        match std::mem::replace(&mut *state, ReplyState::Finished) {
            ReplyState::Pending => {
                *state = ReplyState::Delivered(reply);
                ready.notify_all();
            }
            ReplyState::TimedOut(late) => {
                drop(state);
                if let Some(late) = late {
                    late(reply);
                }
            }
            kept @ ReplyState::Delivered(_) => *state = kept,
            ReplyState::Finished => {}
        }
    }

    pub fn wait(&self, within: Duration, late: Option<Late>) -> Option<Result<Value, String>> {
        let (state, ready) = &*self.0;
        let deadline = Instant::now() + within;
        let mut state = state.lock();
        while matches!(*state, ReplyState::Pending) {
            if ready.wait_until(&mut state, deadline).timed_out() {
                break;
            }
        }
        match std::mem::replace(&mut *state, ReplyState::Finished) {
            ReplyState::Delivered(reply) => Some(reply),
            ReplyState::Pending => {
                *state = ReplyState::TimedOut(late);
                None
            }
            other => {
                *state = other;
                None
            }
        }
    }
}

struct Reply(ReplySlot);

impl Drop for Reply {
    fn drop(&mut self) {
        self.0.give(Err(DROPPED.into()));
    }
}

pub struct EnvHost {
    pub env: Arc<dyn V3Env>,
    pub late: Option<LateInstall>,
    pub reloaded: Option<LateInstall>,
}

fn sink(sink: Option<&LateInstall>, profile: &str, path: &str) -> Option<Late> {
    sink.cloned().map(|sink| {
        let profile = profile.to_owned();
        let path = path.to_owned();
        Box::new(move |outcome: Result<Value, String>| sink(&profile, &path, outcome)) as Late
    })
}

impl EnvHost {
    pub fn new(env: Arc<dyn V3Env>) -> EnvHost {
        EnvHost {
            env,
            late: None,
            reloaded: None,
        }
    }

    fn ask(
        &self,
        profile: &str,
        service: &str,
        args: Value,
        late: Option<Late>,
    ) -> Result<Value, String> {
        let slot = ReplySlot::default();
        let reply = Reply(slot.clone());
        self.env.engine_call(
            profile,
            service,
            args,
            Box::new(move |outcome| reply.0.give(outcome)),
        );
        slot.wait(self.env.engine_wait(), late)
            .unwrap_or_else(|| Err(super::extensions::no_answer(service)))
    }
}

impl ExtensionHost for EnvHost {
    fn profiles(&self) -> Vec<String> {
        self.env.extension_profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        self.ask(profile, service, args, None)
    }

    fn install(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        let path = args
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        self.install_at(profile, service, &path, args)
    }

    fn install_at(
        &self,
        profile: &str,
        service: &str,
        slot: &str,
        args: Value,
    ) -> Result<Value, String> {
        let late = sink(self.late.as_ref(), profile, slot);
        self.ask(profile, service, args, late)
    }

    fn reload(&self, profile: &str, id: &str, path: &str) -> Result<Value, String> {
        let late = sink(self.reloaded.as_ref(), profile, path);
        let args = super::extensions::reload_args(id, path);
        self.ask(profile, super::extensions::RELOAD, args, late)
    }

    fn extension_store(&self, profile: &str) -> Option<std::path::PathBuf> {
        if !super::staging::clean_profile(profile) {
            return None;
        }
        self.env
            .profile_dir(profile)
            .map(|dir| super::provenance::store_of(&dir))
    }
}

pub fn owned_json(owned: &[super::staging::Owned]) -> Value {
    Value::Array(
        owned
            .iter()
            .map(|owned| json!({ "name": owned.name, "profile": owned.profile, "id": owned.id }))
            .collect(),
    )
}
