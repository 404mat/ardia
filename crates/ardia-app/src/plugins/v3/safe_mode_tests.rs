use std::sync::Arc;

use ardia_ui::plugins::disclosure::AccessToggle;
use parking_lot::Mutex;
use serde_json::json;

use super::cleanup_tests::{EngineEnv, PLUGIN, WAIT, manager, plugin};
use super::manager::{Manager, ManagerConfig};
use super::pillars_tests::FakeEngine;
use super::safe_mode::SafeModeReason;
use super::ui::{UiOp, UiSink};

#[derive(Default)]
struct Acks(Mutex<Vec<(bool, u64)>>);

impl UiSink for Acks {
    fn send(&self, op: UiOp) {
        if let UiOp::SafeMode { on, seq } = op {
            self.0.lock().push((on, seq));
        }
    }
}

fn started(manager: &Arc<Manager>) {
    manager.discover();
    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, true),
        Ok(true)
    );
    manager.enable(PLUGIN).expect("it starts");
    assert!(manager.settle_extensions(WAIT));
}

#[test]
fn safe_mode_uninstalls_plugin_extensions_and_exit_puts_them_back() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let manager = manager(data.path(), config.path(), &engine, false);
    started(&manager);
    assert_eq!(engine.total(), 1);

    assert!(manager.enter_safe_mode(SafeModeReason::Chord));
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(
        engine.total(),
        0,
        "no plugin extension keeps running in Safe Mode"
    );

    assert_eq!(manager.exit_safe_mode(), Ok(1));
    assert!(manager.is_running(PLUGIN), "its approval survived");
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(engine.total(), 1, "the extension is installed again");
    manager.shutdown();
}

#[test]
fn booting_into_safe_mode_removes_extensions_left_from_the_last_run() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let first = manager(data.path(), config.path(), &engine, true);
    started(&first);
    first.shutdown();
    assert_eq!(engine.total(), 1, "a clean quit leaves the extension");

    let next = manager(data.path(), config.path(), &engine, true);
    assert!(next.enter_safe_mode(SafeModeReason::Flag));
    next.start();
    assert!(next.settle_extensions(WAIT));
    assert!(!next.is_running(PLUGIN));
    assert_eq!(
        engine.total(),
        0,
        "Safe Mode boots with no plugin extension"
    );

    assert_eq!(next.exit_safe_mode(), Ok(1));
    assert!(next.settle_extensions(WAIT));
    assert!(next.is_running(PLUGIN));
    assert_eq!(engine.total(), 1);
    next.shutdown();
}

#[test]
fn every_safe_mode_acknowledgement_carries_the_request_it_answers() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    plugin(data.path(), json!({}));
    let engine = FakeEngine::with_profiles(&["Default"]);
    let acks = Arc::new(Acks::default());
    let manager = Manager::new(
        ManagerConfig {
            data_dir: data.path().to_path_buf(),
            config_dir: config.path().to_path_buf(),
            isolated: true,
            persist_grants: false,
        },
        Arc::new(EngineEnv {
            engine: Arc::clone(&engine),
        }),
        Arc::clone(&acks) as Arc<dyn UiSink>,
    );
    started(&manager);
    let enter = manager.safe_mode_stamp();
    assert!(manager.answer_safe_mode(enter, Some(SafeModeReason::Chord)));
    let exit = manager.safe_mode_stamp();
    assert!(manager.answer_safe_mode(exit, None));
    assert_eq!(*acks.0.lock(), vec![(true, enter), (false, exit)]);
    assert!(enter < exit);

    assert!(manager.enter_safe_mode(SafeModeReason::Inspector));
    assert_eq!(
        acks.0.lock().last(),
        Some(&(true, exit)),
        "a direct change is stamped with the newest request"
    );
    manager.shutdown();
}
