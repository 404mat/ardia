use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use serde_json::json;

use super::super::cleanup_tests::{PLUGIN, WAIT, manager, plugin};
use super::super::extensions;
use super::super::manager::SHUTDOWN_BUDGET;
use super::super::pillars_tests::FakeEngine;
use super::recover_tests::Gate;
use super::tests::{STYLED, apply, started, styled_plugin, tracked};
use super::*;

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < deadline, "never saw {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn css(manager: &Arc<Manager>) -> String {
    manager
        .pillars(STYLED)
        .map(|pillars| pillars.scripts.lock().styles[0].css.clone())
        .unwrap_or_default()
}

#[test]
fn tracking_never_scans_on_the_caller_and_stopping_never_waits_for_a_baseline() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    styled_plugin(data.path());
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let (entered, inside) = channel();
    let gate = Arc::new(Gate {
        closed: Mutex::new(true),
        opened: Condvar::new(),
        blocking: Mutex::new(true),
        entered: Mutex::new(Some(entered)),
    });
    let hot = HotReloader::build(&manager, true, gate.scanner());
    manager.install_hot(Arc::clone(&hot));
    let dir = manager.running(PLUGIN).unwrap().dir.clone();

    hot.track(vec![tracked(&manager, PLUGIN)]);
    let thread = inside.recv_timeout(WAIT).expect("the baseline scan starts");
    assert_eq!(thread, WORKER, "the caller never scans");
    assert_eq!(hot.tracked(), vec![PLUGIN.to_owned()]);
    assert_eq!(
        hot.owner_of(&shown(&dir)).as_deref(),
        Some(PLUGIN),
        "the watch is registered before its baseline scan starts"
    );

    let (enabled, enabling) = channel();
    let starting = Arc::clone(&manager);
    std::thread::spawn(move || {
        started(&starting, STYLED);
        let _ = enabled.send(());
    });
    enabling
        .recv_timeout(WAIT)
        .expect("enabling a plugin never waits on a blocked baseline scan");
    assert!(manager.is_running(STYLED));
    let disabling = Instant::now();
    assert!(manager.disable(STYLED));
    assert!(disabling.elapsed() < Duration::from_secs(2));

    let stopping = Instant::now();
    hot.stop();
    manager.shutdown();
    assert!(
        stopping.elapsed() < SHUTDOWN_BUDGET,
        "stop and shutdown took {:?} while a baseline scan was blocked",
        stopping.elapsed()
    );
    gate.open();
    assert!(hot.idle(WAIT), "the worker lets go once its scan ends");
    assert!(hot.tracked().is_empty());
    while let Ok(thread) = inside.try_recv() {
        assert_eq!(thread, WORKER, "every scan ran on the worker");
    }
}

#[test]
fn an_extension_reload_in_flight_never_holds_up_another_plugins_edit() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let styled = styled_plugin(data.path());
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    started(&manager, STYLED);
    let hot = HotReloader::build(
        &manager,
        true,
        Arc::new(|dir: &Path| Fingerprint::scan(dir)),
    );
    manager.install_hot(Arc::clone(&hot));
    hot.track(manager.hot_targets());
    assert!(hot.idle(WAIT));
    let dir = manager.running(PLUGIN).unwrap().dir.clone();
    let (busy, release) = engine.hold(extensions::RELOAD);

    std::fs::write(dir.join("ext/bg.js"), "2").unwrap();
    hot.noticed(&[shown(&dir)], Instant::now());
    busy.recv_timeout(WAIT)
        .expect("the engine starts reloading the extension");
    assert_eq!(manager.last_reload_ms(PLUGIN), None, "it isn't done yet");

    std::fs::write(styled.join("styles/page.css"), "body { color: teal; }").unwrap();
    hot.noticed(&[shown(&styled)], Instant::now());
    until("the style edit applied", || {
        css(&manager) == "body { color: teal; }" && manager.last_reload_ms(STYLED).is_some()
    });
    assert_eq!(
        manager.last_reload_ms(PLUGIN),
        None,
        "the extension reload is still with the engine"
    );

    let held = Duration::from_millis(80);
    std::thread::sleep(held);
    release.send(()).unwrap();
    until("the extension reload timed", || {
        manager.last_reload_ms(PLUGIN).is_some()
    });
    let recorded = manager.last_reload_ms(PLUGIN).unwrap();
    assert!(
        recorded >= held.as_secs_f64() * 1000.0,
        "the reload is timed when the engine finishes, not when it was queued: {recorded} ms"
    );
    let companion = manager.pillars(PLUGIN).unwrap().owned()[0].id.clone();
    assert_eq!(
        engine
            .reloaded
            .lock()
            .iter()
            .filter(|id| **id == companion)
            .count(),
        1,
        "the edited extension reloads once"
    );
    manager.shutdown();
}

#[test]
fn a_style_edit_that_spends_the_read_budget_never_restarts_unchanged_code() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let dir = styled_plugin(data.path());
    std::fs::write(dir.join("worker.ts"), "t".repeat(100)).unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, STYLED);
    let budget = Fingerprint::scan(&dir).read_bytes() + 10;
    let hot = HotReloader::build(
        &manager,
        false,
        Arc::new(move |dir: &Path| Fingerprint::scan_within(dir, budget)),
    );
    hot.track(vec![tracked(&manager, STYLED)]);
    assert!(hot.idle(WAIT));
    let before = manager.running(STYLED).unwrap();

    std::fs::write(dir.join("styles/page.css"), "b".repeat(200)).unwrap();
    let plan = hot.rescan(STYLED).expect("the style edit is seen");
    assert_eq!(plan.files, vec!["styles/page.css"]);
    assert!(plan.page_assets && !plan.restarts_runtime(), "{plan:?}");
    assert_eq!(apply(&manager, STYLED, &plan).outcome, Ok(()));
    assert!(
        Arc::ptr_eq(&before, &manager.running(STYLED).unwrap()),
        "the runtime kept running"
    );
    assert!(manager.settle_extensions(WAIT));
    manager.shutdown();
}

fn saved_during_the_baseline(auto: bool, before_read: bool) {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let before = manager.running(PLUGIN).unwrap();
    let (scanned, read) = channel();
    let (resume, resumed) = channel::<()>();
    let resumed = Mutex::new(resumed);
    let first = Mutex::new(true);
    let hot = HotReloader::build(
        &manager,
        auto,
        Arc::new(move |dir: &Path| {
            let early = (!before_read).then(|| Fingerprint::scan(dir));
            if std::mem::take(&mut *first.lock()) {
                let _ = scanned.send(());
                let _ = resumed.lock().recv_timeout(WAIT);
            }
            early.unwrap_or_else(|| Fingerprint::scan(dir))
        }),
    );
    manager.install_hot(Arc::clone(&hot));
    let dir = before.dir.clone();

    hot.track(vec![tracked(&manager, PLUGIN)]);
    read.recv_timeout(WAIT).expect("the baseline scan started");
    std::fs::write(dir.join("main.ts"), "export const saved = 1;\n").unwrap();
    hot.noticed(&[shown(&dir)], Instant::now());
    resume.send(()).unwrap();

    until("the save made during the baseline scan reloaded", || {
        manager
            .running(PLUGIN)
            .is_some_and(|now| !Arc::ptr_eq(&now, &before))
            && manager.last_reload_ms(PLUGIN).is_some()
    });
    assert!(hot.idle(WAIT));
    hot.stop();
    manager.shutdown();
}

#[test]
fn an_edit_saved_while_the_baseline_is_scanned_is_reloaded_once_the_scan_ends() {
    saved_during_the_baseline(true, false);
}

#[test]
fn an_edit_the_baseline_scan_already_read_still_reloads_the_old_runtime() {
    saved_during_the_baseline(true, true);
    saved_during_the_baseline(false, true);
}

#[test]
fn a_baseline_that_saw_an_edit_land_mid_scan_rescans_without_waiting_for_another_save() {
    saved_during_the_baseline(false, false);
}
