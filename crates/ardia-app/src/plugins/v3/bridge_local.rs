use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use serde_json::Value;

use super::{Bridge, BridgeEvent, Client, LocalSink, Outlet, incoming};

impl Bridge {
    pub fn attach_local(&self, label: &str, sink: LocalSink) -> Result<u64, String> {
        if self.is_closed() {
            return Err("the bridge is closed".into());
        }
        let id = self.shared.next.fetch_add(1, Ordering::AcqRel);
        self.shared.clients.lock().insert(
            id,
            Client {
                extension: label.to_owned(),
                outlet: Outlet::Local(sink),
                authed: true,
            },
        );
        (self.shared.events)(BridgeEvent::Connected {
            client: id,
            extension: label.to_owned(),
        });
        Ok(id)
    }

    pub fn local_incoming(&self, client: u64, frame: &Value) -> bool {
        let local = self
            .shared
            .clients
            .lock()
            .get(&client)
            .is_some_and(|known| matches!(known.outlet, Outlet::Local(_)));
        let event = local
            .then(|| incoming(client, &frame.to_string()))
            .flatten();
        match event {
            Some(event) if !self.is_closed() => {
                (self.shared.events)(event);
                true
            }
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct Live {
    pub count: Mutex<usize>,
    pub idle: Condvar,
}

pub struct LiveGuard(Arc<Live>);

impl LiveGuard {
    pub fn take(live: &Arc<Live>) -> LiveGuard {
        *live.count.lock() += 1;
        LiveGuard(Arc::clone(live))
    }
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        let mut count = self.0.count.lock();
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.0.idle.notify_all();
        }
    }
}

#[derive(Default)]
pub struct Gate {
    busy: Arc<(Mutex<usize>, Condvar)>,
    peak: AtomicUsize,
}

pub struct GateSlot(Arc<(Mutex<usize>, Condvar)>);

impl Gate {
    pub fn admit(
        &self,
        most: usize,
        within: Duration,
        crowd_out: impl Fn(),
        closed: impl Fn() -> bool,
    ) -> Option<GateSlot> {
        let deadline = Instant::now() + within;
        let (busy, freed) = &*self.busy;
        let mut count = busy.lock();
        while *count >= most {
            if closed() {
                return None;
            }
            crowd_out();
            if freed.wait_until(&mut count, deadline).timed_out() && *count >= most {
                return None;
            }
        }
        *count += 1;
        self.peak.fetch_max(*count, Ordering::AcqRel);
        Some(GateSlot(Arc::clone(&self.busy)))
    }

    #[cfg(test)]
    pub fn busy(&self) -> usize {
        *self.busy.0.lock()
    }

    pub fn peak(&self) -> usize {
        self.peak.load(Ordering::Acquire)
    }

    pub fn wake(&self) {
        self.busy.1.notify_all();
    }
}

impl Drop for GateSlot {
    fn drop(&mut self) {
        let (busy, freed) = &*self.0;
        let mut count = busy.lock();
        *count = count.saturating_sub(1);
        freed.notify_all();
    }
}
