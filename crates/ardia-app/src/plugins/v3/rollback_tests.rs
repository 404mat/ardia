use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::cleanup_tests::owned;
use super::crx;
use super::extensions::{self, ExtensionHost, Foreign, Wanted};
use super::extensions_round::{now_ms, path_text};
use super::journal::{TOO_LARGE, encoded};
use super::pillars_tests::{FakeEngine, fake_id};
use super::staging::{self, Journal, Pending};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

struct Faults {
    engine: Arc<FakeEngine>,
    unlisted: Option<&'static str>,
    unreloadable: Option<&'static str>,
}

impl ExtensionHost for Faults {
    fn profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == extensions::LIST && self.unlisted == Some(profile) {
            return Err("the engine is restarting".into());
        }
        if service == extensions::RELOAD && self.unreloadable == Some(profile) {
            return Err("the manifest didn't load".into());
        }
        self.engine.call(profile, service, args)
    }
}

#[test]
fn the_last_tree_waits_until_every_profile_confirms_and_comes_back_otherwise() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    write(
        &plugin.path().join("ext/manifest.json"),
        r#"{"manifest_version":3,"name":"E","version":"1"}"#,
    );
    write(&plugin.path().join("ext/c.js"), "1");
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    let ok = |_: &Path| Ok(());
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    staging::confirm(&target).unwrap();
    let prev = target.with_file_name(format!("companion{}", staging::PREV_SUFFIX));
    let id = fake_id("loaded");
    let keep = BTreeSet::new();
    let faults = [
        (Some("B"), None, "B can't list"),
        (None, Some("B"), "B can't reload"),
        (Some("A"), Some("B"), "neither confirms"),
    ];
    for (round, (unlisted, unreloadable, why)) in faults.into_iter().enumerate() {
        let engine = FakeEngine::with_profiles(&["A", "B"]);
        let journal = Mutex::new(Journal::in_memory());
        for profile in ["A", "B"] {
            engine
                .installed
                .lock()
                .insert(profile.into(), vec![(id.clone(), path_text(&target))]);
            journal
                .lock()
                .record(owned("p", "companion", profile, &id))
                .unwrap();
        }
        write(&plugin.path().join("ext/c.js"), &format!("new {round}"));
        staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
        assert!(prev.is_dir(), "{why}: the last tree waits");
        let wanted = vec![Wanted {
            name: "companion".into(),
            digest: staging::digest(&target),
            path: target.clone(),
            crx: false,
        }];
        let host = Faults {
            engine: Arc::clone(&engine),
            unlisted,
            unreloadable,
        };
        let synced = extensions::sync(&host, &journal, data.path(), "p", &wanted, &keep);
        assert!(
            synced.unsettled.contains("companion") || synced.failed.len() == 1,
            "{why}"
        );
        extensions::finish_staging(&wanted, &synced);
        assert_eq!(
            std::fs::read_to_string(target.join("c.js")).unwrap(),
            "1",
            "{why}: the confirmed tree comes back"
        );
        assert!(!prev.exists(), "{why}");
    }

    let engine = FakeEngine::with_profiles(&["A", "B"]);
    let journal = Mutex::new(Journal::in_memory());
    for profile in ["A", "B"] {
        engine
            .installed
            .lock()
            .insert(profile.into(), vec![(id.clone(), path_text(&target))]);
        journal
            .lock()
            .record(owned("p", "companion", profile, &id))
            .unwrap();
    }
    write(&plugin.path().join("ext/c.js"), "everywhere");
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    let wanted = vec![Wanted {
        name: "companion".into(),
        digest: staging::digest(&target),
        path: target.clone(),
        crx: false,
    }];
    let synced = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &wanted, &keep);
    assert_eq!(synced.reloaded.len(), 2, "{:?}", synced.problems);
    assert!(synced.unsettled.is_empty());
    extensions::finish_staging(&wanted, &synced);
    assert_eq!(
        std::fs::read_to_string(target.join("c.js")).unwrap(),
        "everywhere"
    );
    assert!(!prev.exists());
}

const KEY: &str =
    "-----BEGIN PUBLIC KEY-----\nc2FtcGxlLXB1YmxpYy1rZXktYnl0ZXM=\n-----END PUBLIC KEY-----";

#[test]
fn dropping_the_manifest_key_is_caught_by_the_path_derived_id() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let keyed = json!({ "manifest_version": 3, "name": "E", "version": "1", "key": KEY });
    write(&plugin.path().join("ext/manifest.json"), &keyed.to_string());
    let keyed_id = crx::id_from_manifest_key(&plugin.path().join("ext"))
        .unwrap()
        .unwrap();
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    let journaled = BTreeSet::from([keyed_id.clone()]);
    let none = Foreign::new();
    let vet = |next: &Path| extensions::vet(next, &target, false, &journaled, &none);
    staging::stage_prepared(plugin.path(), "ext", &target, vet).unwrap();
    staging::confirm(&target).unwrap();

    let unkeyed = json!({ "manifest_version": 3, "name": "E", "version": "2" });
    write(
        &plugin.path().join("ext/manifest.json"),
        &unkeyed.to_string(),
    );
    let derived = crx::id_for_path(&target).unwrap();
    assert_ne!(derived, keyed_id);
    let refused = staging::stage_prepared(plugin.path(), "ext", &target, vet);
    assert_eq!(refused, Err(extensions::OTHER_ID.to_owned()));
    let kept = std::fs::read_to_string(target.join("manifest.json")).unwrap();
    assert!(kept.contains("\"key\""), "the keyed tree stays");

    let real = std::fs::canonicalize(&target).unwrap();
    #[cfg(unix)]
    {
        use sha2::Digest as _;
        use std::os::unix::ffi::OsStrExt as _;
        let digest = sha2::Sha256::digest(real.as_os_str().as_bytes());
        assert_eq!(derived, crx::encode_id(&digest[..crx::ID_BYTES]));
        let linked = tempfile::tempdir().unwrap();
        let alias = linked.path().join("alias");
        std::os::unix::fs::symlink(target.parent().unwrap(), &alias).unwrap();
        assert_eq!(
            crx::id_for_path(&alias.join("companion")).unwrap(),
            derived,
            "Chromium resolves links before it derives the id"
        );
    }
    assert!(real.is_absolute());
}

#[test]
fn a_user_copy_in_one_profile_never_blocks_a_clean_profile() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let keyed = json!({ "manifest_version": 3, "name": "E", "version": "1", "key": KEY });
    write(&plugin.path().join("ext/manifest.json"), &keyed.to_string());
    let id = crx::id_from_manifest_key(&plugin.path().join("ext"))
        .unwrap()
        .unwrap();
    let user_path = path_text(elsewhere.path());
    let engine = FakeEngine::with_profiles(&["A", "B"]);
    engine
        .installed
        .lock()
        .insert("A".into(), vec![(id.clone(), user_path.clone())]);
    let journal = Mutex::new(Journal::in_memory());
    let root = staging::plugin_dir(data.path(), "p").unwrap();
    let foreign = extensions::foreign_ids(engine.as_ref(), &journal, &root);
    assert_eq!(foreign["A"], BTreeSet::from([id.clone()]));
    assert!(foreign["B"].is_empty());
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    let journaled = BTreeSet::new();
    let vet = |next: &Path| extensions::vet(next, &target, false, &journaled, &foreign);
    staging::stage_prepared(plugin.path(), "ext", &target, vet).expect("B is clean");
    let wanted = vec![Wanted {
        name: "companion".into(),
        digest: staging::digest(&target),
        path: target.clone(),
        crx: false,
    }];
    let synced = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &wanted,
        &BTreeSet::new(),
    );
    assert_eq!(synced.installed.len(), 1, "{:?}", synced.problems);
    assert_eq!(synced.installed[0].profile, "B");
    assert!(
        synced
            .problems
            .iter()
            .any(|problem| problem.contains(extensions::ALREADY_HAD))
    );
    assert!(synced.unsettled.is_empty(), "A was never ours to update");
    assert_eq!(
        engine.installed.lock()["A"],
        vec![(id.clone(), user_path)],
        "A's own copy is untouched"
    );
    assert_eq!(engine.ids("B"), vec![id.clone()]);
    assert!(journal.lock().owns("B", &id) && !journal.lock().owns("A", &id));

    let everywhere = Foreign::from([
        ("A".to_owned(), BTreeSet::from([id.clone()])),
        ("B".to_owned(), BTreeSet::from([id])),
    ]);
    let next = target.clone();
    assert_eq!(
        extensions::vet(&next, &target, false, &BTreeSet::new(), &everywhere),
        Err(extensions::ALREADY_HAD.to_owned())
    );
}

#[test]
fn a_late_discard_never_uninstalls_an_unpacked_copy_from_another_folder() {
    let data = tempfile::tempdir().unwrap();
    let staged = staging::staged_dir(data.path(), "p", "companion").unwrap();
    for (listed, removed) in [
        ("/Users/me/dev/ext".to_owned(), false),
        (path_text(&staged), true),
    ] {
        let stray = fake_id("stray");
        let engine = FakeEngine::with_profiles(&["Default"]);
        engine
            .installed
            .lock()
            .insert("Default".into(), vec![(stray.clone(), listed.clone())]);
        let journal = Mutex::new(Journal::in_memory());
        journal
            .lock()
            .begin(Pending {
                plugin: "p".into(),
                name: "companion".into(),
                profile: "Default".into(),
                expected_id: None,
                path: path_text(&staged),
                crx: false,
                discard: false,
                since_ms: now_ms(),
                digest: String::new(),
                landed: false,
            })
            .unwrap();
        journal
            .lock()
            .landed_late("Default", &path_text(&staged), Some(&fake_id("first")))
            .unwrap();
        journal
            .lock()
            .landed_late("Default", &path_text(&staged), Some(&stray))
            .unwrap();
        let discard = journal
            .lock()
            .pending()
            .iter()
            .find(|entry| entry.discard)
            .cloned()
            .expect("the mismatched reply is tracked for cleanup");
        assert_eq!(discard.path, path_text(&staged), "it keeps the staged path");
        extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
        let uninstalls = engine
            .calls
            .lock()
            .iter()
            .filter(|(_, service)| service == extensions::UNINSTALL)
            .count();
        assert_eq!(uninstalls, usize::from(removed), "{listed}");
        assert_eq!(engine.ids("Default").is_empty(), removed, "{listed}");
        assert!(!journal.lock().pending().iter().any(|entry| entry.discard));
    }
}

fn filler(index: usize, path: usize) -> Pending {
    Pending {
        plugin: "filler".into(),
        name: format!("n{index}"),
        profile: "Default".into(),
        expected_id: None,
        path: "x".repeat(path),
        crx: false,
        discard: false,
        since_ms: 0,
        digest: String::new(),
        landed: false,
    }
}

fn size(journal: &Journal, extra: &[Pending]) -> usize {
    let mut pending = journal.pending().to_vec();
    pending.extend_from_slice(extra);
    encoded(journal.all(), &pending).map_or(usize::MAX, |bytes| bytes.len())
}

fn fill(journal: &mut Journal, leave: usize) {
    let cap = staging::MAX_JOURNAL_BYTES as usize;
    let mut index = 0;
    loop {
        let room = cap - size(journal, &[]) - leave;
        if room == 0 {
            return;
        }
        let overhead = size(journal, &[filler(index, 0)]) - size(journal, &[]);
        let spare = room - overhead;
        let path = if spare > staging::MAX_PENDING_PATH + overhead {
            staging::MAX_PENDING_PATH
        } else if spare <= staging::MAX_PENDING_PATH {
            spare
        } else {
            spare - overhead - 100
        };
        journal.begin(filler(index, path)).unwrap();
        index += 1;
    }
}

#[test]
fn a_cleanup_record_that_cannot_fit_keeps_the_original_entry() {
    let mut journal = Journal::in_memory();
    let entry = Pending {
        plugin: "p".into(),
        name: "companion".into(),
        profile: "Default".into(),
        expected_id: None,
        path: "/data/PluginExtensions/p/companion".into(),
        crx: false,
        discard: false,
        since_ms: now_ms(),
        digest: String::new(),
        landed: false,
    };
    journal.begin(entry.clone()).unwrap();
    fill(&mut journal, 8);
    let before = journal.pending().to_vec();
    let discard = Pending {
        discard: true,
        expected_id: Some(fake_id("stray")),
        ..entry.clone()
    };
    assert_eq!(
        journal.swap_pending(&entry, discard),
        Err(TOO_LARGE.to_owned())
    );
    assert_eq!(journal.pending(), before.as_slice(), "nothing is erased");
}

struct StrayCrx(Arc<FakeEngine>, String);

impl ExtensionHost for StrayCrx {
    fn profiles(&self) -> Vec<String> {
        self.0.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        match service {
            extensions::INSTALL_CRX => Ok(json!({ "id": self.1 })),
            extensions::UNINSTALL => Err("the engine is busy".into()),
            _ => self.0.call(profile, service, args),
        }
    }
}

#[test]
fn a_rollback_near_the_journal_cap_still_leaves_a_cleanup_record() {
    let data = tempfile::tempdir().unwrap();
    let raw = [9u8; crx::ID_BYTES];
    let target = staging::staged_dir(data.path(), "p", "tool")
        .unwrap()
        .with_extension("crx");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, crx::package(&raw, b"zip")).unwrap();
    let stray = fake_id("stray crx");
    let host = StrayCrx(FakeEngine::with_profiles(&["Default"]), stray.clone());
    let slot = Pending {
        plugin: "p".into(),
        name: "tool".into(),
        profile: "Default".into(),
        expected_id: Some(crx::encode_id(&raw)),
        path: path_text(&target),
        crx: true,
        discard: false,
        since_ms: now_ms(),
        digest: String::new(),
        landed: false,
    };
    let mut filled = Journal::in_memory();
    let slot_bytes = size(&filled, std::slice::from_ref(&slot)) - size(&filled, &[]);
    fill(&mut filled, slot_bytes + slot_bytes / 2);
    let fillers = filled.pending().len();
    let journal = Mutex::new(filled);
    let wanted = vec![Wanted {
        name: "tool".into(),
        digest: "d".into(),
        path: target,
        crx: true,
    }];
    let synced = extensions::sync(&host, &journal, data.path(), "p", &wanted, &BTreeSet::new());
    assert!(synced.unsettled.contains("tool"));
    let journal = journal.lock();
    let kept: Vec<&Pending> = journal
        .pending()
        .iter()
        .filter(|entry| entry.plugin == "p")
        .collect();
    assert_eq!(kept.len(), 1, "{:?}", synced.problems);
    assert!(kept[0].discard && kept[0].expected_id.as_deref() == Some(stray.as_str()));
    assert_eq!(journal.pending().len(), fillers + 1);
}

#[test]
fn late_same_id_crx_refresh_rejects_format_switch_without_uninstalling() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    write(
        &plugin.path().join("ext/manifest.json"),
        r#"{"manifest_version":3,"name":"E","version":"2"}"#,
    );
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    staging::stage_prepared(plugin.path(), "ext", &target, |_| Ok(())).unwrap();
    let same_id = crx::unpacked_id(&target, &target).unwrap();
    let crx_slot = path_text(&target.with_extension("crx"));
    let engine = FakeEngine::with_profiles(&["A"]);
    let crx_store = format!("/profiles/A/Extensions/{same_id}/1.0");
    engine
        .installed
        .lock()
        .insert("A".into(), vec![(same_id.clone(), crx_store.clone())]);
    let journal = Mutex::new(Journal::load(data.path()));
    let mut prior = owned("p", "companion", "A", &same_id);
    prior.digest = "crx-v1".into();
    prior.crx = true;
    journal.lock().record(prior).unwrap();
    journal
        .lock()
        .begin(Pending {
            plugin: "p".into(),
            name: "companion".into(),
            profile: "A".into(),
            expected_id: Some(same_id.clone()),
            path: crx_slot.clone(),
            crx: true,
            discard: false,
            since_ms: now_ms(),
            digest: "crx-v2".into(),
            landed: false,
        })
        .unwrap();
    journal.lock().fly("A", &crx_slot);
    let wanted = vec![Wanted {
        name: "companion".into(),
        digest: staging::digest(&target),
        path: target.clone(),
        crx: false,
    }];

    let deferred = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &wanted,
        &BTreeSet::new(),
    );
    assert!(deferred.waiting.contains(&crx_slot), "{deferred:?}");
    assert!(
        engine
            .calls
            .lock()
            .iter()
            .all(|(_, svc)| svc == extensions::LIST)
    );

    extensions::settle_late(&journal, "A", &crx_slot, Some(&same_id)).unwrap();
    let after = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &wanted,
        &BTreeSet::new(),
    );
    assert!(
        after
            .problems
            .iter()
            .any(|problem| problem.contains(super::extensions_round::FORMAT_CHANGED)),
        "{after:?}"
    );
    assert_eq!(after.failed, vec!["companion".to_owned()]);
    assert!(
        !engine
            .calls
            .lock()
            .iter()
            .any(|(_, svc)| svc == extensions::UNINSTALL || svc == extensions::INSTALL)
    );
    assert_eq!(
        engine.installed.lock().get("A"),
        Some(&vec![(same_id.clone(), crx_store)])
    );
    let owned_now = journal.lock().of("p");
    assert_eq!(owned_now.len(), 1);
    assert_eq!(owned_now[0].id, same_id);
    assert!(owned_now[0].crx);
    assert!(journal.lock().pending_of("p").is_empty());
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
            discard: false,
            since_ms: now_ms(),
            digest: "crx-v2".into(),
            landed: false,
        })
        .unwrap();
    journal.lock().fly("A", &crx_slot);

    let early = extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
    assert!(early.problems.is_empty(), "{:?}", early.problems);
    assert!(early.waiting.contains(&crx_slot), "{early:?}");
    assert_eq!(engine.ids("A"), vec![id.clone()]);
    assert!(journal.lock().holds("p"));

    extensions::settle_late(&journal, "A", &crx_slot, Some(&id)).unwrap();
    let done = extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
    assert!(done.problems.is_empty(), "{:?}", done.problems);
    assert!(engine.ids("A").is_empty());
    assert!(!journal.lock().holds("p"));
}
