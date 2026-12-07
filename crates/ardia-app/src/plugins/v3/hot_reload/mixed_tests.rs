use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::json;

use super::super::cleanup_tests::{PLUGIN, WAIT, manager, plugin};
use super::super::extensions;
use super::super::pillars_tests::FakeEngine;
use super::tests::{started, tracked};
use super::*;

fn mixed_edit(
    manager: &Arc<Manager>,
    hot: &Arc<HotReloader>,
    extension_file: (&str, &str),
) -> Receiver<Applied> {
    let dir = manager.running(PLUGIN).unwrap().dir.clone();
    std::fs::write(dir.join("main.ts"), "export const mixed = 1;\n").unwrap();
    std::fs::write(dir.join(extension_file.0), extension_file.1).unwrap();
    let plan = hot.rescan(PLUGIN).expect("the mixed save is seen");
    assert!(plan.restarts_runtime(), "{plan:?}");
    assert!(plan.extensions.contains("companion"), "{plan:?}");
    let (done, finished) = channel();
    apply_then(
        manager,
        PLUGIN,
        &plan,
        Box::new(move |applied| {
            let _ = done.send(applied);
        }),
    );
    finished
}

fn watching(manager: &Arc<Manager>) -> Arc<HotReloader> {
    let hot = HotReloader::new(manager);
    hot.track(vec![tracked(manager, PLUGIN)]);
    assert!(hot.idle(WAIT));
    hot
}

#[test]
fn a_mixed_code_and_extension_save_finishes_when_the_engine_finishes_the_extension() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let before = manager.running(PLUGIN).unwrap();
    let hot = watching(&manager);
    let (busy, release) = engine.hold(extensions::RELOAD);

    let finished = mixed_edit(&manager, &hot, ("ext/bg.js", "2"));
    busy.recv_timeout(WAIT)
        .expect("the new runtime's sync reloads the extension");
    assert!(!Arc::ptr_eq(&before, &manager.running(PLUGIN).unwrap()));
    assert!(
        finished.try_recv().is_err(),
        "the reload isn't done while the engine still reloads the extension"
    );
    assert_eq!(manager.last_reload_ms(PLUGIN), None);

    let held = Duration::from_millis(80);
    std::thread::sleep(held);
    release.send(()).unwrap();
    let applied = finished.recv_timeout(WAIT).expect("the reload finishes");
    assert_eq!(applied.outcome, Ok(()));
    assert!(applied.took >= held, "{:?}", applied.took);
    let recorded = manager.last_reload_ms(PLUGIN).unwrap();
    assert!(recorded >= held.as_secs_f64() * 1000.0, "{recorded} ms");
    assert!(manager.settle_extensions(WAIT));
    manager.shutdown();
}

#[test]
fn a_mixed_save_whose_extension_fails_to_sync_reports_the_failure() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let hot = watching(&manager);

    let finished = mixed_edit(&manager, &hot, ("ext/manifest.json", "{ not json"));
    let applied = finished.recv_timeout(WAIT).expect("the reload finishes");
    assert!(manager.is_running(PLUGIN), "the code restarted");
    let problem = applied.outcome.expect_err("the extension didn't sync");
    assert!(problem.contains("companion"), "{problem}");
    assert!(manager.settle_extensions(WAIT));
    manager.shutdown();
}

#[test]
fn a_mixed_save_reloads_its_extension_once_even_when_the_new_runtime_syncs_first() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let hot = watching(&manager);
    let reloads = engine.calls_to(extensions::RELOAD);
    let (busy, release) = engine.hold(extensions::LIST);

    let finished = mixed_edit(&manager, &hot, ("ext/bg.js", "3"));
    busy.recv_timeout(WAIT)
        .expect("the new runtime's own sync starts");
    std::thread::sleep(Duration::from_millis(20));
    release.send(()).unwrap();
    let applied = finished.recv_timeout(WAIT).expect("the reload finishes");
    assert_eq!(applied.outcome, Ok(()));
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(
        engine.calls_to(extensions::RELOAD),
        reloads + 1,
        "one save reloads the extension once"
    );
    manager.shutdown();
}
