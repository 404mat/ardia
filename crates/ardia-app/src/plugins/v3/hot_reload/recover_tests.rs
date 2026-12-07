use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use ardia_ui::plugins::disclosure::AccessToggle;
use parking_lot::{Condvar, Mutex};
use serde_json::json;

use super::super::cleanup_tests::{PLUGIN, WAIT, manager, plugin};
use super::super::pillars_tests::FakeEngine;
use super::tests::{STYLED, apply, reloads, started, styled_plugin, tracked};
use super::*;

fn approved(manager: &Arc<Manager>, id: &str) {
    manager.discover();
    assert_eq!(manager.set_grant(id, AccessToggle::Enabled, true), Ok(true));
}

fn watched(manager: &Arc<Manager>) -> Arc<HotReloader> {
    let hot = HotReloader::new(manager);
    hot.track(manager.hot_targets());
    assert!(hot.idle(WAIT));
    hot
}

#[test]
fn a_plugin_that_never_started_comes_up_when_the_fix_is_saved() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let dir = data.path().join("Plugins").join(PLUGIN);
    std::fs::write(dir.join("main.ts"), "throw new Error('typo');\n").unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    approved(&manager, PLUGIN);
    assert!(manager.enable(PLUGIN).is_err());
    let hot = watched(&manager);
    assert_eq!(hot.tracked(), vec![PLUGIN.to_owned()]);

    std::fs::write(dir.join("main.ts"), "export const fixed = 1;\n").unwrap();
    let plan = hot.rescan(PLUGIN).expect("the fix is seen");
    assert_eq!(apply(&manager, PLUGIN, &plan).outcome, Ok(()));
    assert!(manager.is_running(PLUGIN));
    assert!(manager.settle_extensions(WAIT));
    manager.shutdown();
}

#[test]
fn a_manifest_that_stops_parsing_stays_watched_until_it_parses_again() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let hot = watched(&manager);
    let dir = manager.running(PLUGIN).unwrap().dir.clone();
    let good = std::fs::read_to_string(dir.join("plugin.json")).unwrap();

    std::fs::write(dir.join("plugin.json"), "{ not json").unwrap();
    let plan = hot.rescan(PLUGIN).expect("the broken save is seen");
    assert!(apply(&manager, PLUGIN, &plan).outcome.is_err());
    assert!(!manager.is_running(PLUGIN));
    hot.track(manager.hot_targets());
    assert!(hot.idle(WAIT));
    assert_eq!(
        hot.tracked(),
        vec![PLUGIN.to_owned()],
        "an enabled plugin with a broken plugin.json is still watched"
    );

    std::fs::write(dir.join("plugin.json"), good).unwrap();
    let plan = hot.rescan(PLUGIN).expect("the fix is seen");
    assert!(plan.restarts_runtime());
    assert_eq!(apply(&manager, PLUGIN, &plan).outcome, Ok(()));
    assert!(manager.is_running(PLUGIN));
    assert!(manager.settle_extensions(WAIT));
    manager.shutdown();
}

#[test]
fn an_invalid_schema_or_a_missing_manifest_keeps_the_watch_and_the_fix_restarts_it() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let hot = HotReloader::new(&manager);
    manager.install_hot(Arc::clone(&hot));
    hot.track(manager.hot_targets());
    assert!(hot.idle(WAIT));
    let dir = manager.running(PLUGIN).unwrap().dir.clone();
    let manifest = dir.join("plugin.json");
    let good = std::fs::read_to_string(&manifest).unwrap();

    std::fs::write(&manifest, "{}").unwrap();
    let plan = hot.rescan(PLUGIN).expect("the empty manifest is seen");
    assert!(apply(&manager, PLUGIN, &plan).outcome.is_err());
    manager.rediscover();
    assert!(hot.idle(WAIT));
    assert!(!manager.is_running(PLUGIN));
    assert_eq!(
        hot.tracked(),
        vec![PLUGIN.to_owned()],
        "{{}} keeps the watch"
    );
    assert_eq!(hot.owner_of(&shown(&dir)).as_deref(), Some(PLUGIN));
    std::fs::write(&manifest, &good).unwrap();
    let plan = hot.rescan(PLUGIN).expect("the fix is seen");
    assert!(plan.restarts_runtime());
    assert_eq!(apply(&manager, PLUGIN, &plan).outcome, Ok(()));
    assert!(manager.is_running(PLUGIN), "saving the fix restarts it");

    std::fs::remove_file(&manifest).unwrap();
    manager
        .reload(PLUGIN)
        .expect_err("there's no manifest to start from");
    manager.rediscover();
    assert!(hot.idle(WAIT));
    assert_eq!(
        hot.tracked(),
        vec![PLUGIN.to_owned()],
        "a briefly missing plugin.json keeps the watch"
    );
    std::fs::write(&manifest, &good).unwrap();
    manager.rediscover();
    assert!(
        manager.is_running(PLUGIN),
        "the folder watcher starts it once plugin.json is back"
    );
    assert!(hot.idle(WAIT));
    assert_eq!(hot.tracked(), vec![PLUGIN.to_owned()]);
    assert!(manager.settle_extensions(WAIT));
    manager.shutdown();
}

#[test]
fn saving_a_missing_style_starts_a_plugin_that_failed_on_it() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let dir = styled_plugin(data.path());
    std::fs::remove_file(dir.join("styles/page.css")).unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    approved(&manager, STYLED);
    assert!(manager.enable(STYLED).is_err());
    let hot = watched(&manager);
    assert_eq!(hot.tracked(), vec![STYLED.to_owned()]);

    std::fs::write(dir.join("styles/page.css"), "body { color: teal; }").unwrap();
    let plan = hot.rescan(STYLED).expect("the new file is seen");
    assert!(plan.page_assets && !plan.restarts_runtime());
    assert_eq!(apply(&manager, STYLED, &plan).outcome, Ok(()));
    assert!(manager.is_running(STYLED), "a style fix restarts it");
    let css = manager.pillars(STYLED).unwrap().scripts.lock().styles[0]
        .css
        .clone();
    assert_eq!(css, "body { color: teal; }");
    assert!(manager.settle_extensions(WAIT));
    manager.shutdown();
}

fn two_extensions(data: &Path) {
    plugin(data, json!({}));
    let dir = data.join("Plugins").join(PLUGIN);
    let manifest = json!({
        "manifest": 3, "id": PLUGIN, "name": "Ext Only", "main": "main.ts",
        "capabilities": { "extensions": true },
        "contributes": { "extensions": [
            { "name": "companion", "path": "ext" },
            { "name": "helper", "path": "ext2" },
        ] },
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::create_dir_all(dir.join("ext2")).unwrap();
    std::fs::write(
        dir.join("ext2/manifest.json"),
        r#"{"manifest_version":3,"name":"H","version":"1","background":{"service_worker":"bg.js"}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("ext2/bg.js"), "1").unwrap();
}

#[test]
fn an_extension_edit_reloads_only_that_extension_and_times_the_finished_reload() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    two_extensions(data.path());
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    assert_eq!(engine.total(), 2);
    let hot = HotReloader::new(&manager);
    hot.track(vec![tracked(&manager, PLUGIN)]);
    assert!(hot.idle(WAIT));
    let owned = manager.pillars(PLUGIN).unwrap().owned();
    let id_of = |name: &str| {
        owned
            .iter()
            .find(|owned| owned.name == name)
            .map(|owned| owned.id.clone())
            .unwrap()
    };
    engine.reloaded.lock().clear();
    let before = reloads(&engine);

    let dir = manager.running(PLUGIN).unwrap().dir.clone();
    std::fs::write(dir.join("ext/bg.js"), "2").unwrap();
    let plan = hot.rescan(PLUGIN).expect("the edit is seen");
    let applied = apply(&manager, PLUGIN, &plan);
    assert_eq!(applied.outcome, Ok(()));
    assert_eq!(reloads(&engine), before + 1, "done before apply returns");
    assert_eq!(*engine.reloaded.lock(), vec![id_of("companion")]);
    assert!(!engine.reloaded.lock().contains(&id_of("helper")));
    let recorded = manager.last_reload_ms(PLUGIN).unwrap();
    assert!((recorded - applied.took.as_secs_f64() * 1000.0).abs() < 1e-6);
    manager.shutdown();
}

pub(super) struct Gate {
    pub closed: Mutex<bool>,
    pub opened: Condvar,
    pub blocking: Mutex<bool>,
    pub entered: Mutex<Option<Sender<String>>>,
}

impl Gate {
    pub(super) fn scanner(self: &Arc<Self>) -> Scanner {
        let gate = Arc::clone(self);
        Arc::new(move |dir: &Path| {
            if *gate.blocking.lock() {
                if let Some(entered) = gate.entered.lock().as_ref() {
                    let name = std::thread::current().name().unwrap_or("").to_owned();
                    let _ = entered.send(name);
                }
                let mut closed = gate.closed.lock();
                while *closed {
                    gate.opened.wait(&mut closed);
                }
            }
            Fingerprint::scan(dir)
        })
    }

    pub(super) fn open(&self) {
        *self.closed.lock() = false;
        self.opened.notify_all();
    }
}

#[test]
fn scans_run_on_the_worker_and_stopping_never_waits_for_one() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager, PLUGIN);
    let (entered, inside) = channel();
    let gate = Arc::new(Gate {
        closed: Mutex::new(true),
        opened: Condvar::new(),
        blocking: Mutex::new(false),
        entered: Mutex::new(Some(entered)),
    });
    let hot = HotReloader::build(&manager, true, gate.scanner());
    hot.track(vec![tracked(&manager, PLUGIN)]);
    assert!(hot.idle(WAIT));
    manager.install_hot(Arc::clone(&hot));
    *gate.blocking.lock() = true;
    let dir = manager.running(PLUGIN).unwrap().dir.clone();
    std::fs::write(dir.join("main.ts"), "export const v = 3;\n").unwrap();
    hot.noticed(&[shown(&dir)], Instant::now());

    let thread = inside.recv_timeout(WAIT).expect("the rescan starts");
    assert_eq!(thread, WORKER, "the timer thread never scans");
    assert!(hot.working());
    let stopping = Instant::now();
    hot.stop();
    assert!(
        hot.settle(Instant::now() + Duration::from_secs(1))
            .is_empty()
    );
    hot.track(vec![tracked(&manager, PLUGIN)]);
    let closing = Instant::now();
    manager.shutdown();
    assert!(
        stopping.elapsed() < Duration::from_secs(2),
        "stop and shutdown took {:?} while a scan was busy",
        stopping.elapsed()
    );
    assert!(closing.elapsed() < super::super::manager::SHUTDOWN_BUDGET);

    gate.open();
    let deadline = Instant::now() + WAIT;
    while hot.working() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!hot.working(), "the worker lets go once its scan ends");
    assert!(hot.tracked().is_empty());
}
