use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::bridge_shim;
use super::cleanup_tests::{config, owned};
use super::crx;
use super::extensions::{self, ExtensionHost, Wanted};
use super::pillars_tests::{FakeEngine, fake_id};
use super::staging::{self, Journal, Owned};

struct Scripted {
    engine: Arc<FakeEngine>,
    journal_file: Option<PathBuf>,
    break_journal: AtomicBool,
    fail_uninstall: AtomicBool,
    hang_install: AtomicBool,
}

impl Scripted {
    fn new(engine: &Arc<FakeEngine>, journal_file: Option<PathBuf>) -> Scripted {
        Scripted {
            engine: Arc::clone(engine),
            journal_file,
            break_journal: AtomicBool::new(false),
            fail_uninstall: AtomicBool::new(false),
            hang_install: AtomicBool::new(false),
        }
    }
}

impl ExtensionHost for Scripted {
    fn profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        let installing = service == extensions::INSTALL || service == extensions::INSTALL_CRX;
        if installing && self.hang_install.load(Ordering::Acquire) {
            return Err(extensions::no_answer(service));
        }
        if service == extensions::UNINSTALL && self.fail_uninstall.load(Ordering::Acquire) {
            return Err("the engine is busy".into());
        }
        let reply = self.engine.call(profile, service, args)?;
        if installing
            && self.break_journal.load(Ordering::Acquire)
            && let Some(file) = &self.journal_file
        {
            let _ = std::fs::remove_file(file);
            std::fs::create_dir_all(file).unwrap();
        }
        Ok(reply)
    }

    fn extension_store(&self, profile: &str) -> Option<PathBuf> {
        self.engine.extension_store(profile)
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn unpacked(data: &Path, manifest: &str) -> Wanted {
    let target = staging::staged_dir(data, "p", "companion").unwrap();
    write(&target.join("manifest.json"), manifest);
    Wanted {
        name: "companion".into(),
        digest: "new".into(),
        path: target,
        crx: false,
    }
}

fn reloads(engine: &FakeEngine) -> usize {
    engine
        .calls
        .lock()
        .iter()
        .filter(|(_, service)| service == extensions::RELOAD)
        .count()
}

fn uninstalls(engine: &FakeEngine) -> usize {
    engine
        .calls
        .lock()
        .iter()
        .filter(|(_, service)| service == extensions::UNINSTALL)
        .count()
}

#[test]
fn an_unpacked_refresh_whose_manifest_key_names_another_id_never_reloads() {
    let data = tempfile::tempdir().unwrap();
    let wanted = unpacked(
        data.path(),
        r#"{"manifest_version":3,"name":"E","version":"1","key":"AAAA"}"#,
    );
    let ours = fake_id("ours");
    let engine = FakeEngine::with_profiles(&["Default"]);
    engine.installed.lock().insert(
        "Default".into(),
        vec![(ours.clone(), wanted.path.display().to_string())],
    );
    let journal = Mutex::new(Journal::in_memory());
    journal
        .lock()
        .record(owned("p", "companion", "Default", &ours))
        .unwrap();
    let done = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        std::slice::from_ref(&wanted),
        &BTreeSet::new(),
    );
    assert_eq!(reloads(&engine), 0);
    assert!(
        done.problems
            .iter()
            .any(|problem| problem.contains(extensions::OTHER_ID)),
        "{:?}",
        done.problems
    );
    assert_eq!(journal.lock().of("p")[0].digest, "old");
}

#[test]
fn an_unpacked_id_the_user_took_over_is_never_reloaded_or_uninstalled() {
    let data = tempfile::tempdir().unwrap();
    let wanted = unpacked(
        data.path(),
        r#"{"manifest_version":3,"name":"E","version":"1"}"#,
    );
    let id = fake_id("shared id");
    let engine = FakeEngine::with_profiles(&["Default"]);
    engine
        .installed
        .lock()
        .insert("Default".into(), vec![(id.clone(), "/Users/me/ext".into())]);
    let journal = Mutex::new(Journal::in_memory());
    journal
        .lock()
        .record(owned("p", "companion", "Default", &id))
        .unwrap();
    let done = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        std::slice::from_ref(&wanted),
        &BTreeSet::new(),
    );
    assert_eq!(reloads(&engine), 0, "the user's extension isn't reloaded");
    assert!(
        done.problems
            .iter()
            .any(|problem| problem.contains(extensions::ALREADY_HAD))
    );
    assert!(journal.lock().of("p").is_empty(), "the claim is dropped");

    journal
        .lock()
        .record(owned("p", "companion", "Default", &id))
        .unwrap();
    let removed = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &[],
        &BTreeSet::new(),
    );
    assert_eq!(uninstalls(&engine), 0, "the user's extension isn't removed");
    assert!(removed.removed.is_empty());
    assert_eq!(engine.ids("Default"), vec![id]);
    assert!(journal.lock().of("p").is_empty());

    let crx_store = format!("/Users/me/Profile/Extensions/{}/1.0_0", fake_id("crx"));
    assert!(super::extensions_round::in_crx_store(
        &crx_store,
        &fake_id("crx")
    ));
}

#[test]
fn an_install_the_journal_cannot_record_is_rolled_back() {
    let data = tempfile::tempdir().unwrap();
    let wanted = unpacked(
        data.path(),
        r#"{"manifest_version":3,"name":"E","version":"1"}"#,
    );
    let engine = FakeEngine::with_profiles(&["Default"]);
    let file = staging::root(data.path()).join(staging::JOURNAL_FILE);
    let host = Scripted::new(&engine, Some(file));
    host.break_journal.store(true, Ordering::Release);
    let journal = Mutex::new(Journal::load(data.path()));
    let done = extensions::sync(
        &host,
        &journal,
        data.path(),
        "p",
        std::slice::from_ref(&wanted),
        &BTreeSet::new(),
    );
    assert_eq!(engine.total(), 0, "the unrecorded install is removed");
    assert!(
        done.problems
            .iter()
            .any(|problem| problem.contains("so it was removed")),
        "{:?}",
        done.problems
    );
    assert!(journal.lock().of("p").is_empty());
    assert!(done.installed.is_empty());
}

#[test]
fn a_rollback_that_fails_is_reported_and_cleaned_up_later() {
    let data = tempfile::tempdir().unwrap();
    let wanted = unpacked(
        data.path(),
        r#"{"manifest_version":3,"name":"E","version":"1"}"#,
    );
    let engine = FakeEngine::with_profiles(&["Default"]);
    let file = staging::root(data.path()).join(staging::JOURNAL_FILE);
    let host = Scripted::new(&engine, Some(file.clone()));
    host.break_journal.store(true, Ordering::Release);
    host.fail_uninstall.store(true, Ordering::Release);
    let journal = Mutex::new(Journal::load(data.path()));
    let done = extensions::sync(
        &host,
        &journal,
        data.path(),
        "p",
        std::slice::from_ref(&wanted),
        &BTreeSet::new(),
    );
    assert_eq!(engine.total(), 1);
    assert!(
        done.problems
            .iter()
            .any(|problem| problem.contains("removing it failed")
                && !problem.contains("so it was removed")),
        "{:?}",
        done.problems
    );
    let left = journal.lock().pending_of("p");
    assert_eq!(left.len(), 1);
    assert!(left[0].discard && left[0].expected_id.as_deref() == Some(&*engine.ids("Default")[0]));

    std::fs::remove_dir_all(&file).unwrap();
    host.break_journal.store(false, Ordering::Release);
    host.fail_uninstall.store(false, Ordering::Release);
    let later = extensions::remove_all(&host, &journal, data.path(), "p");
    assert!(later.problems.is_empty(), "{:?}", later.problems);
    assert_eq!(engine.total(), 0, "the retried cleanup removes it");
    assert!(journal.lock().pending().is_empty());
}

fn crx_wanted(data: &Path) -> (Wanted, String) {
    let raw = [7u8; 16];
    let target = staging::staged_dir(data, "p", "tool")
        .unwrap()
        .with_extension("crx");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(
        &target,
        crx::package(&raw, &super::fake_engine::packed_body("1.0")),
    )
    .unwrap();
    let wanted = Wanted {
        name: "tool".into(),
        digest: staging::digest(&target),
        path: target,
        crx: true,
    };
    (wanted, crx::encode_id(&raw))
}

fn finish_late(engine: &FakeEngine, journal: &Mutex<Journal>, id: &str, wanted: &Wanted) {
    let path = wanted.path.display().to_string();
    engine
        .installed
        .lock()
        .entry("Default".into())
        .or_default()
        .push((id.to_owned(), path.clone()));
    let landed = engine.land_packed("Default", id, "1.0");
    journal
        .lock()
        .landed_late("Default", &path, Some(id), &landed)
        .unwrap();
}

#[test]
fn a_timed_out_crx_install_that_finishes_later_is_adopted_while_wanted() {
    let data = tempfile::tempdir().unwrap();
    let (wanted, id) = crx_wanted(data.path());
    let engine = FakeEngine::with_profiles(&["Default"]);
    let host = Scripted::new(&engine, None);
    host.hang_install.store(true, Ordering::Release);
    let journal = Mutex::new(Journal::load(data.path()));
    let first = extensions::sync(
        &host,
        &journal,
        data.path(),
        "p",
        std::slice::from_ref(&wanted),
        &BTreeSet::new(),
    );
    assert!(
        first
            .problems
            .iter()
            .any(|problem| problem.contains(extensions::NO_ANSWER))
    );
    assert_eq!(journal.lock().pending_of("p").len(), 1, "it stays tracked");
    assert_eq!(
        Journal::load(data.path()).pending_of("p").len(),
        1,
        "and the record survives a restart"
    );

    finish_late(&engine, &journal, &id, &wanted);
    host.hang_install.store(false, Ordering::Release);
    let second = extensions::sync(
        &host,
        &journal,
        data.path(),
        "p",
        std::slice::from_ref(&wanted),
        &BTreeSet::new(),
    );
    assert!(second.problems.is_empty(), "{:?}", second.problems);
    let owned: Vec<Owned> = journal.lock().of("p");
    assert_eq!(owned.len(), 1);
    assert_eq!(owned[0].id, id);
    assert!(owned[0].crx);
    assert!(journal.lock().pending().is_empty());
    assert_eq!(engine.ids("Default"), vec![id]);
}

#[test]
fn a_timed_out_crx_install_that_finishes_after_the_plugin_left_is_removed() {
    let data = tempfile::tempdir().unwrap();
    let (wanted, id) = crx_wanted(data.path());
    let engine = FakeEngine::with_profiles(&["Default"]);
    let host = Scripted::new(&engine, None);
    host.hang_install.store(true, Ordering::Release);
    let journal = Mutex::new(Journal::in_memory());
    extensions::sync(
        &host,
        &journal,
        data.path(),
        "p",
        std::slice::from_ref(&wanted),
        &BTreeSet::new(),
    );
    assert!(journal.lock().holds("p"));
    let early = extensions::remove_all(&host, &journal, data.path(), "p");
    assert!(early.problems.is_empty());
    assert!(journal.lock().holds("p"), "a prompt may still be open");

    finish_late(&engine, &journal, &id, &wanted);
    let orphans = extensions::reconcile_orphans(&host, &journal, data.path(), &BTreeSet::new());
    assert!(orphans.problems.is_empty(), "{:?}", orphans.problems);
    assert!(
        engine.ids("Default").is_empty(),
        "the late install is removed"
    );
    assert!(!journal.lock().holds("p"));
}

#[test]
fn a_restage_that_fails_keeps_the_last_working_tree() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let good = r#"{"manifest_version":3,"name":"X","version":"1","content_scripts":[{"matches":["https://example.com/*"],"js":["c.js"]}]}"#;
    write(&plugin.path().join("ext/manifest.json"), good);
    write(&plugin.path().join("ext/c.js"), "1");
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    let inject = |next: &Path| bridge_shim::inject(next, &config(), "companion");
    staging::stage_prepared(plugin.path(), "ext", &target, inject).expect("the first stage works");
    let working = std::fs::read_to_string(target.join("manifest.json")).unwrap();
    assert!(target.join(bridge_shim::BACKGROUND_FILE).is_file());

    for broken in [
        "{ not json".to_owned(),
        r#"{"manifest_version":3,"web_accessible_resources":[{"resources":["%5f%5fardia/*"],"matches":["<all_urls>"]}]}"#.to_owned(),
        r#"{"manifest_version":2}"#.to_owned(),
    ] {
        write(&plugin.path().join("ext/manifest.json"), &broken);
        write(&plugin.path().join("ext/c.js"), "2");
        assert!(staging::stage_prepared(plugin.path(), "ext", &target, inject).is_err());
        assert_eq!(
            std::fs::read_to_string(target.join("manifest.json")).unwrap(),
            working,
            "the previous tree stays in place"
        );
        assert_eq!(std::fs::read_to_string(target.join("c.js")).unwrap(), "1");
        assert!(target.join(bridge_shim::BACKGROUND_FILE).is_file());
        let parent = target.parent().unwrap();
        let leftovers: Vec<String> = std::fs::read_dir(parent)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "companion")
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    write(&plugin.path().join("ext/manifest.json"), good);
    staging::stage_prepared(plugin.path(), "ext", &target, inject).unwrap();
    assert_eq!(std::fs::read_to_string(target.join("c.js")).unwrap(), "2");
}

#[test]
fn journals_written_before_install_tracking_still_load() {
    let data = tempfile::tempdir().unwrap();
    write(
        &staging::root(data.path()).join(staging::JOURNAL_FILE),
        &json!({ "version": 1, "owned": [{ "plugin": "p", "name": "companion", "profile": "Default", "id": fake_id("x") }] }).to_string(),
    );
    let journal = Journal::load(data.path());
    assert_eq!(journal.of("p").len(), 1);
    assert!(!journal.of("p")[0].crx);
    assert!(journal.pending().is_empty());
}
