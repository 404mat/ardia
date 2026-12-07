use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::cleanup_tests::owned;
use super::crx;
use super::crx_manifest::zipped;
use super::extensions::{self, ExtensionHost, NOT_INSTALLED, Wanted};
use super::pillars_tests::{FakeEngine, fake_id};
use super::staging::{self, Journal, Owned, root};
use super::suspension::{
    MAX_SUSPENDED, MAX_SUSPENDED_BYTES, SET_ENABLED, SUSPENDED_FILE, Suspensions, TOO_LARGE,
    TOO_MANY, resume, suspend,
};
use super::suspension_guard_tests::{PROFILE, setup};

struct AnsweredLate {
    engine: Arc<FakeEngine>,
    reply: fn() -> String,
    applies: bool,
}

impl ExtensionHost for AnsweredLate {
    fn profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        let pausing = service == SET_ENABLED && args["enabled"] == json!(false);
        if !pausing {
            return self.engine.answer(profile, service, &args);
        }
        if self.applies {
            self.engine.answer(profile, service, &args)?;
        }
        Err((self.reply)())
    }
}

fn timed_out() -> String {
    extensions::no_answer(SET_ENABLED)
}

fn refused() -> String {
    NOT_INSTALLED.to_owned()
}

#[test]
fn a_pause_that_times_out_but_lands_late_keeps_its_record_and_leaving_safe_mode_turns_it_on() {
    let data = tempfile::tempdir().unwrap();
    let (engine, journal, id) = setup(data.path(), false);
    let late = AnsweredLate {
        engine: Arc::clone(&engine),
        reply: timed_out,
        applies: true,
    };
    let book = Mutex::new(Suspensions::load(data.path()));

    let problems = suspend(&late, &journal, &book, data.path());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(!engine.enabled(PROFILE, &id), "Chromium paused it late");
    assert!(book.lock().holds(PROFILE, &id));
    assert!(
        Suspensions::load(data.path()).holds(PROFILE, &id),
        "the restore record survives a restart"
    );

    assert!(suspend(&late, &journal, &book, data.path()).is_empty());
    assert_eq!(
        engine.calls_to(SET_ENABLED),
        1,
        "a paused copy isn't paused twice"
    );

    let restarted = Mutex::new(Suspensions::load(data.path()));
    let problems = resume(engine.as_ref(), &journal, &restarted, data.path());
    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        engine.enabled(PROFILE, &id),
        "leaving Safe Mode turns it back on"
    );
    assert!(restarted.lock().held().is_empty());
    assert!(Suspensions::load(data.path()).held().is_empty());
}

#[test]
fn a_pause_the_engine_refused_for_a_missing_extension_drops_its_record() {
    let data = tempfile::tempdir().unwrap();
    let (engine, journal, id) = setup(data.path(), false);
    let refusing = AnsweredLate {
        engine: Arc::clone(&engine),
        reply: refused,
        applies: false,
    };
    let book = Mutex::new(Suspensions::load(data.path()));
    assert_eq!(suspend(&refusing, &journal, &book, data.path()).len(), 1);
    assert!(engine.enabled(PROFILE, &id));
    assert!(book.lock().held().is_empty());
    assert!(Suspensions::load(data.path()).held().is_empty());
}

#[test]
fn a_resume_for_a_copy_that_is_already_on_or_gone_only_drops_the_record() {
    let data = tempfile::tempdir().unwrap();
    let (engine, journal, id) = setup(data.path(), false);
    let book = Mutex::new(Suspensions::load(data.path()));
    assert!(suspend(engine.as_ref(), &journal, &book, data.path()).is_empty());
    engine.disabled.lock().clear();
    assert!(resume(engine.as_ref(), &journal, &book, data.path()).is_empty());
    assert_eq!(engine.calls_to(SET_ENABLED), 1, "it was already on");
    assert!(book.lock().held().is_empty());
    assert!(engine.enabled(PROFILE, &id));
}

fn ours_at(data: &Path, version: &str) -> (Arc<FakeEngine>, Mutex<Journal>, String) {
    let engine = FakeEngine::with_profiles(&[PROFILE]);
    let id = fake_id("packed companion");
    std::fs::create_dir_all(staging::plugin_dir(data, "p").unwrap()).unwrap();
    replace(&engine, &id, "UNKNOWN", version);
    let laid = engine
        .lay_copy(PROFILE, &id, &json!({ "version": version }))
        .unwrap();
    let record = Owned {
        crx: true,
        version: laid.version,
        manifest: laid.manifest,
        ..owned("p", "companion", PROFILE, &id)
    };
    let journal = Mutex::new(Journal::in_memory());
    journal.lock().record(record).unwrap();
    (engine, journal, id)
}

pub(super) fn replace(engine: &FakeEngine, id: &str, location: &str, version: &str) {
    let path = format!("/Profile/Extensions/{id}/{version}_0");
    engine
        .installed
        .lock()
        .insert(PROFILE.into(), vec![(id.to_owned(), path)]);
    engine
        .locations
        .lock()
        .insert(id.to_owned(), location.to_owned());
    let kept = engine
        .extension_store(PROFILE)
        .and_then(|store| super::provenance::installed(&store, id))
        .is_some_and(|found| found.version == version);
    if !kept {
        engine.lay_copy(
            PROFILE,
            id,
            &json!({ "version": version, "name": "theirs" }),
        );
    }
    engine
        .versions
        .lock()
        .insert(id.to_owned(), version.to_owned());
}

const USERS_PACKED_COPIES: [(&str, &str); 3] = [
    ("FROM_STORE", "1.0"),
    ("THIRD_PARTY", "1.0"),
    ("UNKNOWN", "9.9"),
];

#[test]
fn safe_mode_never_pauses_a_users_packed_copy_from_the_store_or_another_version() {
    for (location, version) in USERS_PACKED_COPIES {
        let data = tempfile::tempdir().unwrap();
        let (engine, journal, id) = ours_at(data.path(), "1.0");
        replace(&engine, &id, location, version);
        let book = Mutex::new(Suspensions::in_memory());
        let problems = suspend(engine.as_ref(), &journal, &book, data.path());
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(engine.calls_to(SET_ENABLED), 0, "{location} {version}");
        assert!(engine.enabled(PROFILE, &id));
        assert!(book.lock().held().is_empty());
    }
}

#[test]
fn leaving_safe_mode_never_turns_on_a_users_packed_copy_that_replaced_ours() {
    for (location, version) in USERS_PACKED_COPIES {
        let data = tempfile::tempdir().unwrap();
        let (engine, journal, id) = ours_at(data.path(), "1.0");
        let book = Mutex::new(Suspensions::in_memory());
        assert!(suspend(engine.as_ref(), &journal, &book, data.path()).is_empty());
        assert_eq!(engine.calls_to(SET_ENABLED), 1, "our own copy is paused");
        assert!(book.lock().holds(PROFILE, &id));

        replace(&engine, &id, location, version);
        let problems = resume(engine.as_ref(), &journal, &book, data.path());
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(engine.calls_to(SET_ENABLED), 1, "{location} {version}");
        assert!(
            !engine.enabled(PROFILE, &id),
            "the user's copy keeps its state"
        );
        assert!(book.lock().held().is_empty(), "the stale record is dropped");
    }
}

#[test]
fn a_packed_install_records_its_version_so_a_later_replacement_is_told_apart() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let raw = [9u8; 16];
    let body = zipped(
        br#"{"manifest_version":3,"name":"T","version":"1.4"}"#,
        true,
    );
    std::fs::write(plugin.path().join("tool.crx"), crx::package(&raw, &body)).unwrap();
    let target = staging::staged_dir(data.path(), "p", "tool")
        .unwrap()
        .with_extension("crx");
    staging::stage(plugin.path(), "tool.crx", &target).unwrap();
    let engine = FakeEngine::with_profiles(&[PROFILE]);
    let journal = Mutex::new(Journal::in_memory());
    let want = vec![Wanted {
        name: "tool".into(),
        digest: staging::digest(&target),
        path: target,
        crx: true,
    }];
    let synced = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &want,
        &BTreeSet::new(),
    );
    assert!(synced.problems.is_empty(), "{synced:?}");
    let recorded = journal.lock().of("p");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].version, "1.4");
    let id = recorded[0].id.clone();

    replace(&engine, &id, "UNKNOWN", "1.4");
    let book = Mutex::new(Suspensions::in_memory());
    assert!(suspend(engine.as_ref(), &journal, &book, data.path()).is_empty());
    assert_eq!(
        engine.calls_to(SET_ENABLED),
        1,
        "the copy Ardia installed is paused"
    );
    assert!(book.lock().holds(PROFILE, &id));

    replace(&engine, &id, "UNKNOWN", "2.0");
    assert!(resume(engine.as_ref(), &journal, &book, data.path()).is_empty());
    assert_eq!(
        engine.calls_to(SET_ENABLED),
        1,
        "a different version isn't Ardia's"
    );
    assert!(!engine.enabled(PROFILE, &id));
    assert!(book.lock().held().is_empty());
}

fn write_held(data: &Path, entries: Vec<Value>) -> u64 {
    let file = root(data).join(SUSPENDED_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let bytes = serde_json::to_vec(&json!({ "version": 1, "suspended": entries })).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    bytes.len() as u64
}

fn entry(profile: &str, seed: usize) -> Value {
    json!({ "profile": profile, "id": fake_id(&format!("held {seed}")) })
}

fn assert_refused(data: &Path, held: usize, problem: &str) {
    let (engine, journal, id) = setup(data, false);
    let book = Mutex::new(Suspensions::load(data));
    assert_eq!(book.lock().held().len(), held);
    let problems = suspend(engine.as_ref(), &journal, &book, data);
    assert!(problems.iter().any(|seen| seen == problem), "{problems:?}");
    assert_eq!(
        engine.calls_to(SET_ENABLED),
        0,
        "nothing is paused without a record"
    );
    assert!(engine.enabled(PROFILE, &id));
    assert_eq!(book.lock().held().len(), held, "memory is unchanged");
    let reloaded = Suspensions::load(data).held();
    assert_eq!(reloaded.len(), held, "the file on disk still loads");
    assert!(!reloaded.iter().any(|known| known.id == id));
}

#[test]
fn a_record_past_the_entry_limit_is_refused_before_anything_is_written_or_paused() {
    let data = tempfile::tempdir().unwrap();
    let entries: Vec<Value> = (0..MAX_SUSPENDED).map(|seed| entry("O", seed)).collect();
    let size = write_held(data.path(), entries);
    assert!(
        size + 128 < MAX_SUSPENDED_BYTES,
        "the entry limit binds before the size limit here"
    );
    assert_refused(data.path(), MAX_SUSPENDED, TOO_MANY);
}

#[test]
fn a_record_past_the_size_limit_is_refused_before_anything_is_written_or_paused() {
    let data = tempfile::tempdir().unwrap();
    let wide = "w".repeat(400);
    let mut entries = Vec::new();
    while write_held(data.path(), entries.clone()) + 520 < MAX_SUSPENDED_BYTES {
        entries.push(entry(&wide, entries.len()));
    }
    let size = loop {
        let size = write_held(data.path(), entries.clone());
        if size + 100 < MAX_SUSPENDED_BYTES {
            break size;
        }
        entries.pop();
    };
    let room = usize::try_from(MAX_SUSPENDED_BYTES - size).unwrap();
    entries.push(entry(&"f".repeat(room - 60), entries.len()));
    let size = write_held(data.path(), entries.clone());
    assert!(
        size <= MAX_SUSPENDED_BYTES && size + 70 > MAX_SUSPENDED_BYTES,
        "{size}"
    );
    assert!(entries.len() < MAX_SUSPENDED);
    assert_refused(data.path(), entries.len(), TOO_LARGE);
}
