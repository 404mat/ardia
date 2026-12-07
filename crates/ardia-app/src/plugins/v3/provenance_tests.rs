use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::cleanup_tests::owned;
use super::crx;
use super::crx_manifest::zipped;
use super::extensions::{self, ExtensionHost, INSTALL_CRX, UNINSTALL, Wanted};
use super::extensions_round::{now_ms, path_text};
use super::pillars_tests::{FakeEngine, fake_id};
use super::staging::{self, Journal, Owned, Pending};
use super::suspension::{SET_ENABLED, Suspensions, resume, suspend};

const KEY: [u8; 16] = [7; 16];

fn package(manifest: Value) -> Vec<u8> {
    crx::package(&KEY, &zipped(manifest.to_string().as_bytes(), true))
}

fn staged(data: &Path, plugin: &Path, manifest: Value) -> Wanted {
    std::fs::write(plugin.join("tool.crx"), package(manifest)).unwrap();
    let target = staging::staged_dir(data, "p", "tool")
        .unwrap()
        .with_extension("crx");
    staging::stage(plugin, "tool.crx", &target).unwrap();
    Wanted {
        name: "tool".into(),
        digest: staging::digest(&target),
        path: target,
        crx: true,
    }
}

fn synced(host: &dyn ExtensionHost, journal: &Mutex<Journal>, data: &Path, want: &Wanted) {
    let synced = extensions::sync(
        host,
        journal,
        data,
        "p",
        std::slice::from_ref(want),
        &BTreeSet::new(),
    );
    assert!(synced.problems.is_empty(), "{synced:?}");
}

fn first_install(
    data: &Path,
    plugin: &Path,
    profiles: &[&str],
) -> (Arc<FakeEngine>, Mutex<Journal>) {
    let engine = FakeEngine::with_profiles(profiles);
    let journal = Mutex::new(Journal::in_memory());
    let want = staged(
        data,
        plugin,
        json!({ "manifest_version": 3, "name": "T", "version": "1.4", "version_name": "1.4 beta" }),
    );
    synced(engine.as_ref(), &journal, data, &want);
    (engine, journal)
}

fn swap_in(engine: &FakeEngine, profile: &str, id: &str, manifest: Value) {
    engine.lay_copy(profile, id, &manifest).unwrap();
}

fn untouched(engine: &FakeEngine, journal: &Mutex<Journal>, data: &Path, id: &str, case: &str) {
    let book = Mutex::new(Suspensions::in_memory());
    let problems = suspend(engine, journal, &book, data);
    assert!(problems.is_empty(), "{case}: {problems:?}");
    assert_eq!(
        engine.calls_to(SET_ENABLED),
        0,
        "{case}: Safe Mode leaves it on"
    );
    assert!(engine.enabled("Default", id), "{case}");

    let done = extensions::remove_all(engine, journal, data, "p");
    assert!(done.problems.is_empty(), "{case}: {done:?}");
    assert_eq!(
        engine.calls_to(UNINSTALL),
        0,
        "{case}: removal leaves it installed"
    );
    assert_eq!(engine.ids("Default"), vec![id.to_owned()], "{case}");
    assert!(
        journal.lock().of("p").is_empty(),
        "{case}: the stale record is let go"
    );
}

#[test]
fn a_packed_install_records_the_package_version_and_the_installed_manifest_digest() {
    let data = tempfile::tempdir().unwrap();
    let plugin = tempfile::tempdir().unwrap();
    let (engine, journal) = first_install(data.path(), plugin.path(), &["Default"]);
    let recorded = journal.lock().of("p");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].version, "1.4", "never the version_name");
    let laid = engine
        .extension_store("Default")
        .and_then(|store| super::provenance::installed(&store, &recorded[0].id))
        .unwrap();
    assert_eq!(recorded[0].manifest, laid.manifest);

    let book = Mutex::new(Suspensions::in_memory());
    assert!(suspend(engine.as_ref(), &journal, &book, data.path()).is_empty());
    assert_eq!(
        engine.calls_to(SET_ENABLED),
        1,
        "Ardia's own copy is paused"
    );
    assert!(resume(engine.as_ref(), &journal, &book, data.path()).is_empty());
    assert!(engine.enabled("Default", &recorded[0].id));
}

#[test]
fn a_replacement_with_the_same_version_name_or_version_is_never_treated_as_ours() {
    let replacements = [
        (
            "another package version, same version_name",
            json!({ "manifest_version": 3, "name": "T", "version": "1.5", "version_name": "1.4 beta" }),
        ),
        (
            "same version, another manifest",
            json!({ "manifest_version": 3, "name": "Theirs", "version": "1.4", "version_name": "1.4 beta" }),
        ),
    ];
    for (case, theirs) in replacements {
        let data = tempfile::tempdir().unwrap();
        let plugin = tempfile::tempdir().unwrap();
        let (engine, journal) = first_install(data.path(), plugin.path(), &["Default"]);
        let id = journal.lock().of("p")[0].id.clone();
        swap_in(&engine, "Default", &id, theirs);
        assert_eq!(
            engine.versions.lock().get(&id).map(String::as_str),
            Some("1.4 beta"),
            "{case}: Chromium shows the same version either way"
        );
        untouched(&engine, &journal, data.path(), &id, case);
    }
}

fn unproven(data: &Path, engine: &FakeEngine, id: &str, pending: bool) -> Mutex<Journal> {
    let journal = Mutex::new(Journal::in_memory());
    std::fs::create_dir_all(staging::plugin_dir(data, "p").unwrap()).unwrap();
    engine
        .installed
        .lock()
        .insert("Default".into(), vec![(id.to_owned(), String::new())]);
    engine
        .locations
        .lock()
        .insert(id.to_owned(), "UNKNOWN".into());
    swap_in(engine, "Default", id, json!({ "version": "1.4" }));
    if pending {
        journal
            .lock()
            .begin(Pending {
                plugin: "p".into(),
                name: "tool".into(),
                profile: "Default".into(),
                expected_id: Some(id.to_owned()),
                path: "/staged/tool.crx".into(),
                crx: true,
                landed: true,
                since_ms: now_ms(),
                ..Default::default()
            })
            .unwrap();
    } else {
        journal
            .lock()
            .record(Owned {
                crx: true,
                ..owned("p", "tool", "Default", id)
            })
            .unwrap();
    }
    journal
}

#[test]
fn a_legacy_or_pending_record_without_a_version_is_never_a_wildcard() {
    for pending in [false, true] {
        let data = tempfile::tempdir().unwrap();
        let engine = FakeEngine::with_profiles(&["Default"]);
        let id = fake_id("legacy packed");
        let journal = unproven(data.path(), &engine, &id, pending);
        let book = Mutex::new(Suspensions::in_memory());
        assert!(suspend(engine.as_ref(), &journal, &book, data.path()).is_empty());
        assert_eq!(engine.calls_to(SET_ENABLED), 0, "pending {pending}");
        assert!(engine.enabled("Default", &id));
        assert!(book.lock().held().is_empty());

        extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
        assert_eq!(engine.calls_to(UNINSTALL), 0, "pending {pending}");
        assert_eq!(engine.ids("Default"), vec![id]);
    }
}

struct RefusesIn {
    engine: Arc<FakeEngine>,
    profile: &'static str,
}

impl ExtensionHost for RefusesIn {
    fn profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == INSTALL_CRX && profile == self.profile {
            return Err("Attempted to downgrade the extension".into());
        }
        self.engine.answer(profile, service, &args)
    }

    fn extension_store(&self, profile: &str) -> Option<PathBuf> {
        self.engine.extension_store(profile)
    }
}

#[test]
fn a_packed_update_that_lands_in_one_profile_keeps_that_profile_owned() {
    let data = tempfile::tempdir().unwrap();
    let plugin = tempfile::tempdir().unwrap();
    let (engine, journal) = first_install(data.path(), plugin.path(), &["A", "B"]);
    let id = journal.lock().of("p")[0].id.clone();
    let update = staged(
        data.path(),
        plugin.path(),
        json!({ "manifest_version": 3, "name": "T", "version": "2.0" }),
    );
    let host = RefusesIn {
        engine: Arc::clone(&engine),
        profile: "B",
    };
    let synced = extensions::sync(
        &host,
        &journal,
        data.path(),
        "p",
        std::slice::from_ref(&update),
        &BTreeSet::new(),
    );
    assert!(!synced.problems.is_empty(), "B refused the update");

    let a = journal.lock().find("p", "tool", "A").cloned().unwrap();
    let in_a = engine
        .extension_store("A")
        .and_then(|store| super::provenance::installed(&store, &id))
        .unwrap();
    assert_eq!(in_a.version, "2.0", "Chromium runs the update in A");
    assert_eq!(
        (a.version.as_str(), a.manifest.as_str()),
        ("2.0", in_a.manifest.as_str())
    );
    assert_eq!(
        journal.lock().find("p", "tool", "B").unwrap().version,
        "1.4"
    );

    let book = Mutex::new(Suspensions::in_memory());
    assert!(suspend(engine.as_ref(), &journal, &book, data.path()).is_empty());
    assert!(
        !engine.enabled("A", &id),
        "A's updated copy is still paused"
    );
    assert!(!engine.enabled("B", &id));
    assert!(resume(engine.as_ref(), &journal, &book, data.path()).is_empty());
    assert!(engine.enabled("A", &id) && engine.enabled("B", &id));

    let done = extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
    assert!(done.problems.is_empty(), "{done:?}");
    assert_eq!(engine.calls_to(UNINSTALL), 2, "both copies are removed");
    assert_eq!(engine.total(), 0);
}

#[test]
fn remove_all_defers_silently_while_an_owned_crx_refresh_is_in_flight() {
    let data = tempfile::tempdir().unwrap();
    let target = staging::staged_dir(data.path(), "p", "companion")
        .unwrap()
        .with_extension("crx");
    let crx_slot = path_text(&target);
    let id = fake_id("owned crx");
    let engine = FakeEngine::with_profiles(&["A"]);
    engine.installed.lock().insert(
        "A".into(),
        vec![(id.clone(), format!("/profiles/A/Extensions/{id}/1.0"))],
    );
    let journal = Mutex::new(Journal::load(data.path()));
    let mut prior = owned("p", "companion", "A", &id);
    prior.digest = "crx-v1".into();
    prior.crx = true;
    let first = engine.land_packed("A", &id, "1.0");
    (prior.version, prior.manifest) = (first.version, first.manifest);
    journal.lock().record(prior).unwrap();
    journal
        .lock()
        .begin(Pending {
            plugin: "p".into(),
            name: "companion".into(),
            profile: "A".into(),
            expected_id: Some(id.clone()),
            path: crx_slot.clone(),
            crx: true,
            since_ms: now_ms(),
            digest: "crx-v2".into(),
            version: "2.0".into(),
            ..Default::default()
        })
        .unwrap();
    journal.lock().fly("A", &crx_slot);

    let early = extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
    assert!(early.problems.is_empty(), "{:?}", early.problems);
    assert!(early.waiting.contains(&crx_slot), "{early:?}");
    assert_eq!(engine.ids("A"), vec![id.clone()]);
    assert!(journal.lock().holds("p"));

    let updated = engine.land_packed("A", &id, "2.0");
    extensions::settle_late(&journal, "A", &crx_slot, Some(&id), &updated).unwrap();
    let done = extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
    assert!(done.problems.is_empty(), "{:?}", done.problems);
    assert!(engine.ids("A").is_empty());
    assert!(!journal.lock().holds("p"));
}
