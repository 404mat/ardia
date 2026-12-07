use std::path::Path;
use std::sync::Arc;

use ardia_ui::plugins::disclosure::AccessToggle;
use serde_json::json;

use super::cleanup_tests::{PLUGIN, WAIT, manager, plugin};
use super::extensions;
use super::manager::Manager;
use super::pillars_tests::FakeEngine;
use super::staging::Journal;

const BROKEN: [&str; 2] = ["{ not json", "{}"];

fn running(data: &Path, config: &Path, engine: &Arc<FakeEngine>) -> (Arc<Manager>, String) {
    plugin(data, json!({}));
    let manager = manager(data, config, engine, true);
    manager.discover();
    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, true),
        Ok(true)
    );
    manager.enable(PLUGIN).expect("it starts");
    assert!(manager.settle_extensions(WAIT));
    let ids = engine.ids("Default");
    assert_eq!(ids.len(), 1);
    (manager, ids[0].clone())
}

fn kept(data: &Path, engine: &FakeEngine, id: &str, broken: &str) {
    assert_eq!(engine.calls_to(extensions::UNINSTALL), 0, "{broken}");
    assert_eq!(engine.ids("Default"), vec![id.to_owned()], "{broken}");
    let owned = Journal::load(data).of(PLUGIN);
    assert_eq!(owned.len(), 1, "{broken}");
    assert_eq!(owned[0].id, id, "the extension stays the plugin's own");
}

fn fixed(manager: &Arc<Manager>, data: &Path, engine: &FakeEngine, id: &str, good: &str) {
    let installs = engine.calls_to(extensions::INSTALL);
    std::fs::write(data.join("Plugins").join(PLUGIN).join("plugin.json"), good).unwrap();
    manager
        .reload(PLUGIN)
        .expect("the fixed plugin.json starts it again");
    assert!(manager.is_running(PLUGIN));
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(engine.calls_to(extensions::UNINSTALL), 0);
    assert_eq!(
        engine.calls_to(extensions::INSTALL),
        installs,
        "the same copy keeps running, so its storage is kept"
    );
    assert_eq!(engine.ids("Default"), vec![id.to_owned()]);
}

#[test]
fn a_plugin_json_that_breaks_while_running_parks_the_plugin_and_keeps_its_extension() {
    for broken in BROKEN {
        let data = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let engine = FakeEngine::with_profiles(&["Default"]);
        let (manager, id) = running(data.path(), config.path(), &engine);
        let file = data.path().join("Plugins").join(PLUGIN).join("plugin.json");
        let good = std::fs::read_to_string(&file).unwrap();

        std::fs::write(&file, broken).unwrap();
        manager.discover();
        assert!(!manager.is_running(PLUGIN), "{broken}");
        assert!(manager.settle_extensions(WAIT));
        kept(data.path(), &engine, &id, broken);

        fixed(&manager, data.path(), &engine, &id, &good);
        manager.shutdown();
    }
}

#[test]
fn a_hot_reload_of_a_broken_plugin_json_parks_the_plugin_and_keeps_its_extension() {
    for broken in BROKEN {
        let data = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let engine = FakeEngine::with_profiles(&["Default"]);
        let (manager, id) = running(data.path(), config.path(), &engine);
        let file = data.path().join("Plugins").join(PLUGIN).join("plugin.json");
        let good = std::fs::read_to_string(&file).unwrap();

        std::fs::write(&file, broken).unwrap();
        assert!(manager.reload(PLUGIN).is_err(), "{broken}");
        assert!(!manager.is_running(PLUGIN));
        assert!(manager.settle_extensions(WAIT));
        kept(data.path(), &engine, &id, broken);
        assert!(
            manager.reload(PLUGIN).is_err(),
            "a second save is still broken"
        );
        assert!(manager.settle_extensions(WAIT));
        kept(data.path(), &engine, &id, broken);

        fixed(&manager, data.path(), &engine, &id, &good);
        manager.shutdown();
    }
}

#[test]
fn turning_off_a_parked_plugin_still_removes_its_extension() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let (manager, _) = running(data.path(), config.path(), &engine);
    let file = data.path().join("Plugins").join(PLUGIN).join("plugin.json");
    std::fs::write(&file, "{}").unwrap();
    manager.discover();
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(engine.total(), 1);

    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, false),
        Ok(true)
    );
    assert!(manager.reconcile(PLUGIN).is_ok());
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(
        engine.total(),
        0,
        "turning it off removes what it installed"
    );
    assert!(Journal::load(data.path()).of(PLUGIN).is_empty());
    manager.shutdown();
}
