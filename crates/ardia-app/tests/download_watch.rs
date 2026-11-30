#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::{BrowserState, BrowserStore};
use serde_json::json;

fn coordinator(engine: Arc<MockBrowserEngine>, dir: &std::path::Path) -> Arc<AppCoordinator> {
    let shared: Arc<dyn BrowserEngine> = engine;
    let store = Arc::new(BrowserStore::in_memory(
        BrowserState::from_session(
            SessionData::fresh(LoadOptions::default()),
            1_795_000_000_000,
        ),
        IdGen::with_launch("downloads"),
    ));
    let config = CoordinatorConfig {
        data_dir: Some(dir.to_path_buf()),
        ..CoordinatorConfig::default()
    };
    let app = AppCoordinator::new(store, shared, config);
    app.set_waker(|| {});
    app.start();
    app
}

fn list_calls(engine: &MockBrowserEngine) -> usize {
    engine
        .calls()
        .iter()
        .filter(
            |call| matches!(call, MockCall::Service { name, .. } if name == "ac_downloads_list"),
        )
        .count()
}

#[test]
fn a_profile_that_loads_lists_its_engine_downloads_once_so_they_reach_the_store() {
    let dir = tempfile::tempdir().expect("dir");
    let engine = Arc::new(MockBrowserEngine::started());
    engine.set_service_handler("ac_downloads_list", |_, _| {
        Ok(json!({ "downloads": [{
            "id": "d1",
            "url": "https://files.example/report.pdf",
            "filename": "report.pdf",
            "path": "/tmp/report.pdf",
            "state": "complete",
            "received": 2048.0,
            "total": 2048.0,
        }] }))
    });
    let app = coordinator(engine.clone(), dir.path());
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.store().snapshot().downloads.get("d1").is_none() {
        app.pump();
        assert!(
            Instant::now() < deadline,
            "the listed download never reached the store"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let listed = list_calls(&engine);
    assert!(listed >= 1);
    for _ in 0..20 {
        app.pump();
    }
    assert_eq!(list_calls(&engine), listed, "each profile is listed once");
    let state = app.store().snapshot();
    let download = state.downloads.get("d1").expect("download");
    assert_eq!(download.filename, "report.pdf");
    assert_eq!(download.path, "/tmp/report.pdf");
}
