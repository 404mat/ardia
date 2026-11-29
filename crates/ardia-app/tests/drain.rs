use std::sync::Arc;
use std::time::Duration;

use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::persistence::session::LoadOptions;
use ardia_state::{BrowserStore, DataDir};

#[test]
fn nothing_reaches_the_profile_after_the_drain() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let store = Arc::new(store);
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(store.clone(), engine, CoordinatorConfig::default());
    app.start();
    let session = dir.path().join("session.json");
    assert!(
        ardia_app::boot::drain_profile_writers(&app),
        "an idle store drains in time"
    );
    assert!(store.saves_abandoned());
    assert!(ardia_app::updater::retries_stopped());
    let before = std::fs::read(&session).ok();
    let saves = store.saves();
    app.queue_urls(vec!["https://after-the-drain.example/".into()]);
    app.pump();
    let _ = store.flush(Duration::from_millis(500));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(store.saves(), saves, "a save ran after the drain");
    assert_eq!(
        std::fs::read(&session).ok(),
        before,
        "the session file changed after the drain"
    );
}
