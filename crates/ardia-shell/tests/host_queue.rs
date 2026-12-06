mod common;

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ardia_shell::{Emitted, HostModule, MAX_QUEUED_EMIT_BYTES, ShellRuntime, Signature};
use common::{TIMEOUT, config, spawn};
use serde_json::json;

const PROBE: &str = r#"
import { tick, holding, hold, probe } from "ardia/probe";
holding.on(() => hold());
tick.on(() => probe());
"#;

thread_local! {
    static SCOPE: RefCell<Option<Arc<str>>> = const { RefCell::new(None) };
}

struct Gate {
    entered: Receiver<()>,
    release: Sender<()>,
}

fn probe_module(seen: Arc<Mutex<Vec<Option<String>>>>) -> (HostModule, Gate) {
    let (entered_tx, entered) = channel();
    let (release, release_rx) = channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    let module = HostModule::new("ardia/probe")
        .event("tick", "number")
        .event("holding", "null")
        .event("chunk", "string")
        .sync_fn("hold", Signature::new(), move |_| {
            let _ = entered_tx.lock().unwrap().send(());
            let _ = release_rx.lock().unwrap().recv_timeout(TIMEOUT);
            Ok(json!(null))
        })
        .sync_fn("probe", Signature::new(), move |_| {
            let scope = SCOPE.with(|scope| scope.borrow().as_deref().map(str::to_owned));
            seen.lock().unwrap().push(scope);
            Ok(json!(null))
        });
    (module, Gate { entered, release })
}

fn held_runtime(
    now: Arc<Mutex<Option<Arc<str>>>>,
) -> (ShellRuntime, Gate, Arc<Mutex<Vec<Option<String>>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (module, gate) = probe_module(Arc::clone(&seen));
    let stamp_now = Arc::clone(&now);
    let runtime = spawn(config(&[("probe.js", PROBE)]).host_module(module).carry(
        move || stamp_now.lock().unwrap().clone(),
        |stamp, run| {
            SCOPE.with(|scope| *scope.borrow_mut() = stamp.clone());
            run();
            SCOPE.with(|scope| *scope.borrow_mut() = None);
        },
    ));
    runtime
        .load_blocking("probe.js", TIMEOUT)
        .expect("the probe module loads");
    (runtime, gate, seen)
}

fn hold_the_worker(runtime: &ShellRuntime, gate: &Gate) {
    let holding = runtime.emitter("ardia/probe", "holding").unwrap();
    assert!(holding.emit(&json!(null)));
    gate.entered
        .recv_timeout(TIMEOUT)
        .expect("the worker is held inside a host call");
}

#[test]
fn queued_work_runs_under_the_scope_it_was_queued_with() {
    let now: Arc<Mutex<Option<Arc<str>>>> = Arc::new(Mutex::new(Some(Arc::from("loading"))));
    let (runtime, gate, seen) = held_runtime(Arc::clone(&now));
    *now.lock().unwrap() = Some(Arc::from("busy"));
    hold_the_worker(&runtime, &gate);
    *now.lock().unwrap() = Some(Arc::from("before opt-in"));
    let tick = runtime.emitter("ardia/probe", "tick").unwrap();
    assert!(tick.emit(&json!(1)));
    *now.lock().unwrap() = Some(Arc::from("after opt-in"));
    gate.release.send(()).unwrap();
    assert!(runtime.barrier(TIMEOUT));
    assert_eq!(
        *seen.lock().unwrap(),
        vec![Some("before opt-in".to_owned())],
        "work queued before opt-in never counts under the later consent"
    );
    *now.lock().unwrap() = None;
    assert!(tick.emit(&json!(2)));
    assert!(runtime.barrier(TIMEOUT));
    assert_eq!(seen.lock().unwrap().last(), Some(&None));
    assert!(runtime.shutdown(TIMEOUT));
}

#[test]
fn queued_host_events_stay_inside_their_byte_budget_and_wait_for_room() {
    let now = Arc::new(Mutex::new(None));
    let (runtime, gate, _) = held_runtime(now);
    hold_the_worker(&runtime, &gate);
    let chunk = runtime.emitter("ardia/probe", "chunk").unwrap();
    let payload = json!("x".repeat(1024 * 1024));
    let mut accepted = 0;
    while chunk.emit(&payload) {
        accepted += 1;
        assert!(accepted <= 64, "the queue never filled");
    }
    assert!(accepted >= 1);
    assert!(
        runtime.queued_emit_bytes() <= MAX_QUEUED_EMIT_BYTES,
        "{} bytes queued",
        runtime.queued_emit_bytes()
    );
    let started = Instant::now();
    assert_eq!(
        chunk.emit_waiting(
            &payload,
            Instant::now() + Duration::from_millis(100),
            &|| true
        ),
        Emitted::Full
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(
        chunk.emit_waiting(&payload, Instant::now() + TIMEOUT, &|| false),
        Emitted::Gone,
        "a producer whose plugin stopped gives up at once"
    );
    let waiting = {
        let chunk = chunk.clone();
        let payload = payload.clone();
        std::thread::spawn(move || chunk.emit_waiting(&payload, Instant::now() + TIMEOUT, &|| true))
    };
    std::thread::sleep(Duration::from_millis(50));
    gate.release.send(()).unwrap();
    assert_eq!(waiting.join().unwrap(), Emitted::Sent);
    assert!(runtime.barrier(TIMEOUT));
    assert_eq!(
        runtime.queued_emit_bytes(),
        0,
        "handled events give their bytes back"
    );
    assert!(runtime.shutdown(TIMEOUT));
    assert_eq!(
        chunk.emit_waiting(&payload, Instant::now() + TIMEOUT, &|| true),
        Emitted::Gone
    );
    assert!(!chunk.emit(&payload));
}
