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

pub struct EnvHost(pub Arc<dyn V3Env>);

impl ExtensionHost for EnvHost {
    fn profiles(&self) -> Vec<String> {
        self.0.extension_profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        let (answer, answered) = std::sync::mpsc::channel();
        self.0.engine_call(
            profile,
            service,
            args,
            Box::new(move |reply| {
                let _ = answer.send(reply);
            }),
        );
        answered
            .recv_timeout(ENGINE_WAIT)
            .unwrap_or_else(|_| Err(format!("the engine didn't answer {service} in time")))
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
