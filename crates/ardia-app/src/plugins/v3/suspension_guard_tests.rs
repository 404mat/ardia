use std::path::Path;

use parking_lot::Mutex;

use super::cleanup_tests::{PLUGIN, owned};
use super::late_tests::{settle_until, slow_manager, start_waiting_install};
use super::pillars_tests::{FakeEngine, fake_id};
use super::safe_mode::SafeModeReason;
use super::staging::{self, Journal, Owned, root};
use super::suspension::{SET_ENABLED, SUSPENDED_FILE, Suspended, Suspensions, resume, suspend};

pub(super) const PROFILE: &str = "Default";
const USERS_COPY: &str = "/Users/me/my-own-copy";

fn bundled(data: &Path, crx: bool) -> (Owned, String) {
    let id = fake_id(if crx { "bundled crx" } else { "bundled" });
    let staged = staging::staged_dir(data, "p", "companion").unwrap();
    let path = if crx {
        format!("/Profile/Extensions/{id}/1.0_0")
    } else {
        staged.display().to_string()
    };
    let record = Owned {
        crx,
        ..owned("p", "companion", PROFILE, &id)
    };
    (record, path)
}

pub(super) fn setup(
    data: &Path,
    crx: bool,
) -> (std::sync::Arc<FakeEngine>, Mutex<Journal>, String) {
    let engine = FakeEngine::with_profiles(&[PROFILE]);
    let (record, path) = bundled(data, crx);
    let id = record.id.clone();
    engine
        .installed
        .lock()
        .insert(PROFILE.into(), vec![(id.clone(), path)]);
    let record = if crx {
        engine.locations.lock().insert(id.clone(), "UNKNOWN".into());
        let laid = engine
            .lay_copy(PROFILE, &id, &serde_json::json!({ "version": "1.0" }))
            .unwrap();
        Owned {
            version: laid.version,
            manifest: laid.manifest,
            ..record
        }
    } else {
        record
    };
    let journal = Mutex::new(Journal::in_memory());
    journal.lock().record(record).unwrap();
    (engine, journal, id)
}

fn replace_with_users_copy(engine: &FakeEngine, id: &str, crx: bool) {
    engine
        .installed
        .lock()
        .insert(PROFILE.into(), vec![(id.to_owned(), USERS_COPY.to_owned())]);
    if crx {
        engine
            .locations
            .lock()
            .insert(id.to_owned(), "UNPACKED".into());
    }
}

#[test]
fn safe_mode_never_pauses_a_users_copy_that_took_over_a_plugins_extension() {
    for crx in [false, true] {
        let data = tempfile::tempdir().unwrap();
        let (engine, journal, id) = setup(data.path(), crx);
        replace_with_users_copy(&engine, &id, crx);
        let book = Mutex::new(Suspensions::in_memory());
        let problems = suspend(engine.as_ref(), &journal, &book, data.path());
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(engine.calls_to(SET_ENABLED), 0, "crx {crx}");
        assert!(engine.enabled(PROFILE, &id));
        assert!(book.lock().held().is_empty());
    }
}

#[test]
fn leaving_safe_mode_never_turns_on_a_users_copy_that_replaced_a_paused_extension() {
    for crx in [false, true] {
        let data = tempfile::tempdir().unwrap();
        let (engine, journal, id) = setup(data.path(), crx);
        let book = Mutex::new(Suspensions::in_memory());
        assert!(suspend(engine.as_ref(), &journal, &book, data.path()).is_empty());
        assert_eq!(engine.calls_to(SET_ENABLED), 1, "ours is paused, crx {crx}");
        assert!(!engine.enabled(PROFILE, &id));
        assert!(book.lock().holds(PROFILE, &id));

        replace_with_users_copy(&engine, &id, crx);
        let problems = resume(engine.as_ref(), &journal, &book, data.path());
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(engine.calls_to(SET_ENABLED), 1, "crx {crx}");
        assert!(
            !engine.enabled(PROFILE, &id),
            "the user's copy keeps its own state"
        );
        assert!(book.lock().held().is_empty(), "the stale record is dropped");
    }
}

#[test]
fn leaving_safe_mode_skips_an_extension_the_journal_no_longer_owns() {
    let data = tempfile::tempdir().unwrap();
    let (engine, journal, id) = setup(data.path(), false);
    let book = Mutex::new(Suspensions::in_memory());
    assert!(suspend(engine.as_ref(), &journal, &book, data.path()).is_empty());
    journal.lock().forget(|_| false).unwrap();

    assert!(resume(engine.as_ref(), &journal, &book, data.path()).is_empty());
    assert_eq!(engine.calls_to(SET_ENABLED), 1);
    assert!(!engine.enabled(PROFILE, &id));
    assert!(book.lock().held().is_empty());
}

#[test]
fn a_failed_save_keeps_memory_unchanged_and_never_pauses_without_a_record() {
    let data = tempfile::tempdir().unwrap();
    let (engine, journal, id) = setup(data.path(), false);
    let file = root(data.path()).join(SUSPENDED_FILE);
    std::fs::create_dir_all(&file).unwrap();
    let book = Mutex::new(Suspensions::load(data.path()));

    for pass in 0..2 {
        let problems = suspend(engine.as_ref(), &journal, &book, data.path());
        assert_eq!(problems.len(), 1, "pass {pass} tries to save: {problems:?}");
        assert!(book.lock().held().is_empty(), "pass {pass}");
        assert_eq!(engine.calls_to(SET_ENABLED), 0, "pass {pass}");
        assert!(engine.enabled(PROFILE, &id));
    }

    std::fs::remove_dir_all(&file).unwrap();
    assert!(suspend(engine.as_ref(), &journal, &book, data.path()).is_empty());
    assert!(!engine.enabled(PROFILE, &id));
    let saved = Suspensions::load(data.path()).held();
    assert!(saved.contains(&Suspended {
        profile: PROFILE.into(),
        id,
    }));
}

#[test]
fn an_install_that_lands_after_safe_mode_began_is_paused_until_safe_mode_ends() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (manager, env) = slow_manager(data.path(), config.path());
    start_waiting_install(data.path(), &manager, &env);
    assert!(manager.enter_safe_mode(SafeModeReason::Chord));
    assert!(manager.settle_extensions(super::late_tests::WAIT));
    assert_eq!(env.engine.calls_to(SET_ENABLED), 0, "nothing landed yet");

    assert_eq!(env.release(), 1);
    let landed = || {
        let journal = Journal::load(data.path());
        journal
            .pending_of(PLUGIN)
            .into_iter()
            .find(|entry| entry.landed)
            .and_then(|entry| Some((entry.profile, entry.expected_id?)))
    };
    settle_until(&manager, "the late install is paused", || {
        landed().is_some_and(|(profile, id)| !env.engine.enabled(&profile, &id))
    });
    let (profile, id) = landed().unwrap();
    assert!(Suspensions::load(data.path()).holds(&profile, &id));
    assert_eq!(env.engine.ids(&profile), vec![id.clone()]);
    assert!(manager.settle_extensions(super::late_tests::WAIT));
    assert!(
        !env.engine.enabled(&profile, &id),
        "it stays off during Safe Mode"
    );

    assert!(manager.exit_safe_mode().is_ok());
    settle_until(&manager, "the late install is resumed and adopted", || {
        env.engine.enabled(&profile, &id)
            && Journal::load(data.path())
                .of(PLUGIN)
                .iter()
                .any(|owned| owned.id == id)
    });
    assert!(!Suspensions::load(data.path()).holds(&profile, &id));
    manager.shutdown();
}
