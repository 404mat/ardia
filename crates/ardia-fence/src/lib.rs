#![allow(clippy::disallowed_methods)]

pub mod fs;

use std::cell::Cell;
use std::io;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use parking_lot::{Condvar, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writes {
    Open,
    Draining,
    Closed,
}

const OPEN: u8 = 0;
const DRAINING: u8 = 1;
const CLOSED: u8 = 2;

static WRITES: AtomicU8 = AtomicU8::new(OPEN);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static STRICT: AtomicBool = AtomicBool::new(cfg!(debug_assertions));

thread_local! {
    static WRITING_FOR_A_WRITER: Cell<u32> = const { Cell::new(0) };
}

pub fn writes() -> Writes {
    match WRITES.load(Ordering::Acquire) {
        OPEN => Writes::Open,
        DRAINING => Writes::Draining,
        _ => Writes::Closed,
    }
}

pub fn refused() -> u64 {
    REFUSED.load(Ordering::Relaxed)
}

pub fn set_strict(strict: bool) {
    STRICT.store(strict, Ordering::Relaxed);
}

#[derive(Debug)]
pub struct ProfileClosed;

impl std::fmt::Display for ProfileClosed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the profile is closed to writes: the app is giving it up")
    }
}

impl std::error::Error for ProfileClosed {}

pub fn is_refused(problem: &io::Error) -> bool {
    problem
        .get_ref()
        .is_some_and(|inner| inner.is::<ProfileClosed>())
}

fn for_a_writer() -> bool {
    WRITING_FOR_A_WRITER.with(Cell::get) > 0
}

pub fn admit(what: &str) -> io::Result<()> {
    let state = writes();
    if state == Writes::Open || (state == Writes::Draining && for_a_writer()) {
        return Ok(());
    }
    REFUSED.fetch_add(1, Ordering::Relaxed);
    if STRICT.load(Ordering::Relaxed) {
        panic!(
            "{what} reached the disk while the profile's writes are {state:?}: register its subsystem with ardia_fence::register or a Gate"
        );
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        ProfileClosed,
    ))
}

pub struct WriterThread {
    _same_thread: PhantomData<*const ()>,
}

pub fn writer_thread() -> WriterThread {
    WRITING_FOR_A_WRITER.with(|n| n.set(n.get() + 1));
    WriterThread {
        _same_thread: PhantomData,
    }
}

impl Drop for WriterThread {
    fn drop(&mut self) {
        WRITING_FOR_A_WRITER.with(|n| n.set(n.get().saturating_sub(1)));
    }
}

type StopAndJoin = Box<dyn FnOnce(Instant) -> bool + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    Services,
    Stores,
    Telemetry,
}

struct Writer {
    id: u64,
    name: &'static str,
    phase: Phase,
    stop_and_join: StopAndJoin,
}

static WRITERS: Mutex<Vec<Writer>> = Mutex::new(Vec::new());
static NEXT_WRITER: AtomicU64 = AtomicU64::new(1);

#[must_use = "the writer is forgotten when its registration is dropped"]
pub struct Registration {
    id: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        WRITERS.lock().retain(|w| w.id != self.id);
    }
}

pub fn register(
    name: &'static str,
    phase: Phase,
    stop_and_join: impl FnOnce(Instant) -> bool + Send + 'static,
) -> Registration {
    let id = NEXT_WRITER.fetch_add(1, Ordering::Relaxed);
    WRITERS.lock().push(Writer {
        id,
        name,
        phase,
        stop_and_join: Box::new(stop_and_join),
    });
    Registration { id }
}

pub fn registered() -> Vec<&'static str> {
    WRITERS.lock().iter().map(|w| w.name).collect()
}

#[derive(Debug)]
pub struct Gate {
    name: &'static str,
    stopping: AtomicBool,
    inside: Mutex<u32>,
    left: Condvar,
    enlisted: std::sync::Once,
}

pub struct Pass<'a> {
    gate: &'a Gate,
    _writer: WriterThread,
}

impl Gate {
    pub const fn new(name: &'static str) -> Gate {
        Gate {
            name,
            stopping: AtomicBool::new(false),
            inside: Mutex::new(0),
            left: Condvar::new(),
            enlisted: std::sync::Once::new(),
        }
    }

    pub fn enter(&'static self) -> io::Result<Pass<'static>> {
        self.enlisted.call_once(|| {
            std::mem::forget(register(self.name, Phase::Stores, |deadline| {
                self.stop_and_join(deadline)
            }));
        });
        let mut inside = self.inside.lock();
        if self.stopping.load(Ordering::Acquire) || writes() != Writes::Open {
            drop(inside);
            return admit(self.name).and(Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                ProfileClosed,
            )));
        }
        *inside += 1;
        Ok(Pass {
            gate: self,
            _writer: writer_thread(),
        })
    }

    pub fn stop_and_join(&self, deadline: Instant) -> bool {
        self.stopping.store(true, Ordering::Release);
        let mut inside = self.inside.lock();
        while *inside > 0 {
            if self.left.wait_until(&mut inside, deadline).timed_out() {
                return *inside == 0;
            }
        }
        true
    }
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        let mut inside = self.gate.inside.lock();
        *inside = inside.saturating_sub(1);
        if *inside == 0 {
            self.gate.left.notify_all();
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Drained {
    pub missed: Vec<&'static str>,
}

impl Drained {
    pub fn complete(&self) -> bool {
        self.missed.is_empty()
    }
}

fn join_all(writers: Vec<Writer>, deadline: Instant) -> Vec<&'static str> {
    let (done, finished) = mpsc::channel::<(u64, bool)>();
    let mut waiting: Vec<(u64, &'static str)> = Vec::new();
    let mut missed = Vec::new();
    for writer in writers {
        let done = done.clone();
        let (id, name) = (writer.id, writer.name);
        let stop_and_join = writer.stop_and_join;
        let spawned = std::thread::Builder::new()
            .name(format!("ardia-drain-{name}"))
            .spawn(move || {
                let _writer = writer_thread();
                let joined = stop_and_join(deadline);
                let _ = done.send((id, joined));
            });
        match spawned {
            Ok(_) => waiting.push((id, name)),
            Err(_) => missed.push(name),
        }
    }
    drop(done);
    while !waiting.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        match finished.recv_timeout(left) {
            Ok((id, joined)) => {
                if let Some(at) = waiting.iter().position(|(w, _)| *w == id) {
                    let (_, name) = waiting.swap_remove(at);
                    if !joined {
                        missed.push(name);
                    }
                }
            }
            Err(_) => break,
        }
    }
    missed.extend(waiting.into_iter().map(|(_, name)| name));
    missed
}

pub fn drain(deadline: Instant) -> Drained {
    WRITES.store(DRAINING, Ordering::Release);
    let mut writers = std::mem::take(&mut *WRITERS.lock());
    writers.sort_by_key(|w| w.phase);
    let mut missed = Vec::new();
    while !writers.is_empty() {
        let phase = writers[0].phase;
        let later = writers.split_off(writers.iter().take_while(|w| w.phase == phase).count());
        let now = std::mem::replace(&mut writers, later);
        if missed.is_empty() {
            missed = join_all(now, deadline);
        } else {
            missed.extend(now.into_iter().map(|w| w.name));
        }
    }
    WRITES.store(CLOSED, Ordering::Release);
    Drained { missed }
}
