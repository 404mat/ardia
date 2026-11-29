use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::persistence::PersistError;
use ardia_state::persistence::session::LoadOptions;
use ardia_state::{BrowserStore, DataDir};

#[test]
fn after_the_drain_no_writer_reaches_the_profile() {
    ardia_fence::set_strict(false);
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let store = Arc::new(store);
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(store.clone(), engine, CoordinatorConfig::default());
    app.start();
    let _writers = ardia_app::boot::register_profile_writers(&app);
    let session = dir.path().join("session.json");
    let started = Instant::now();
    assert!(
        ardia_app::boot::drain_profile_writers(&app),
        "an idle app drains in time"
    );
    assert!(started.elapsed() < ardia_app::boot::QUIT_DRAIN.total);
    assert_eq!(ardia_fence::writes(), ardia_fence::Writes::Closed);
    assert!(ardia_app::updater::retries_stopped());
    let listed = || {
        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    };
    let files_at_the_drain = listed();
    let before = std::fs::read(&session).ok();
    let saves = store.saves();
    app.queue_urls(vec!["https://after-the-drain.example/".into()]);
    app.pump();
    let _ = store.flush(Duration::from_millis(500));
    ardia_app::onboarding_doc::write(
        dir.path(),
        &ardia_ui::OnboardingRecord {
            completed: true,
            ..Default::default()
        },
    );
    let data = DataDir::new(dir.path());
    assert!(matches!(
        data.write_atomic("late.json", b"{}"),
        Err(PersistError::Fenced)
    ));
    let telemetry = ardia_telemetry::store::append(&dir.path().join("telemetry.jsonl"), b"{}\n");
    assert!(telemetry.is_err_and(|e| ardia_fence::is_refused(&e)));
    let plugins = ardia_app::plugins::official::Store::new(dir.path().join("plugins"));
    assert!(plugins.make_scratch("cli", ".stage-").is_none());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(store.saves(), saves, "a save ran after the drain");
    assert_eq!(
        std::fs::read(&session).ok(),
        before,
        "the session file changed after the drain"
    );
    assert_eq!(
        listed(),
        files_at_the_drain,
        "a file appeared after the drain"
    );
    assert!(ardia_fence::refused() >= 4);
}

#[test]
fn a_drain_that_misses_its_deadline_ends_the_app_while_the_engine_still_holds_the_profile() {
    let mut ended = None;
    ardia_app::boot::end_if_undrained(false, |code| ended = Some(code));
    assert_eq!(ended, Some(ardia_app::boot::DRAIN_TIMEOUT_EXIT));
    let mut kept_running = None;
    ardia_app::boot::end_if_undrained(true, |code| kept_running = Some(code));
    assert_eq!(kept_running, None);
}

#[test]
fn both_drains_leave_chromium_most_of_its_shutdown_time() {
    use ardia_app::boot::{QUIT_DRAIN, SESSION_END_DRAIN, TELEMETRY_SNAPSHOT_WAIT};
    assert!(QUIT_DRAIN.total <= Duration::from_secs(3));
    assert!(
        SESSION_END_DRAIN.total * 5 <= Duration::from_secs(10),
        "SessionEnding's EndSession needs the rest of its 10 s: {:?}",
        SESSION_END_DRAIN.total
    );
    assert!(TELEMETRY_SNAPSHOT_WAIT * 4 <= SESSION_END_DRAIN.total);
    assert_ne!(
        SESSION_END_DRAIN.started_counter,
        QUIT_DRAIN.started_counter
    );
    assert_ne!(
        SESSION_END_DRAIN.finished_counter,
        QUIT_DRAIN.finished_counter
    );
}
