use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_fence::{Gate, Phase, Writes, fs};

static STORE: Gate = Gate::new("test store");

#[test]
fn a_drain_lets_registered_writers_finish_refuses_everyone_else_and_then_closes() {
    ardia_fence::set_strict(false);
    let dir = tempfile::tempdir().unwrap();
    let last_ran_after = Arc::new(AtomicBool::new(false));
    let first_done = Arc::new(AtomicBool::new(false));
    let session = dir.path().join("session.json");
    let _store = {
        let session = session.clone();
        let first_done = first_done.clone();
        ardia_fence::register("session", Phase::Stores, move |_| {
            std::thread::sleep(Duration::from_millis(50));
            let saved = fs::write(&session, "final").is_ok();
            first_done.store(true, Ordering::SeqCst);
            saved
        })
    };
    let _telemetry = {
        let path = dir.path().join("telemetry.json");
        let last_ran_after = last_ran_after.clone();
        ardia_fence::register("telemetry", Phase::Telemetry, move |_| {
            last_ran_after.store(first_done.load(Ordering::SeqCst), Ordering::SeqCst);
            fs::write(path, "counts").is_ok()
        })
    };
    let (entered, inside) = std::sync::mpsc::channel();
    let in_store = {
        let path = dir.path().join("plugin");
        std::thread::spawn(move || {
            let _pass = STORE.enter().unwrap();
            entered.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(150));
            fs::write(path, "published").is_ok()
        })
    };
    inside.recv().unwrap();
    let straggler = {
        let path = dir.path().join("straggler");
        std::thread::spawn(move || {
            while ardia_fence::writes() == Writes::Open {
                std::thread::yield_now();
            }
            fs::write(path, "late")
        })
    };
    let started = Instant::now();
    let drained = ardia_fence::drain(started + Duration::from_secs(2));
    assert!(drained.complete(), "{drained:?}");
    assert!(
        started.elapsed() >= Duration::from_millis(150),
        "the drain waited for the pass"
    );
    assert!(
        in_store.join().unwrap(),
        "a writer holding a pass keeps writing while the drain waits for it"
    );
    assert_eq!(std::fs::read_to_string(&session).unwrap(), "final");
    assert!(
        last_ran_after.load(Ordering::SeqCst),
        "a last writer runs after the others joined"
    );
    let late = straggler.join().unwrap();
    assert!(
        late.as_ref().is_err_and(ardia_fence::is_refused),
        "{late:?}"
    );
    assert!(!dir.path().join("straggler").exists());
    assert_eq!(ardia_fence::writes(), Writes::Closed);
    assert!(STORE.enter().is_err());
    let after = {
        let _writer = ardia_fence::writer_thread();
        fs::write(dir.path().join("after"), "x")
    };
    assert!(
        after.is_err_and(|e| ardia_fence::is_refused(&e)),
        "nothing writes once the drain is done"
    );
    assert!(ardia_fence::refused() >= 3);
}
