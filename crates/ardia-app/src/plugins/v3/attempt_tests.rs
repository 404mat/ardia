use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use super::cleanup_tests::owned;
use super::crx;
use super::extensions::{self, ExtensionHost, Wanted};
use super::extensions_round::{now_ms, path_text};
use super::pillars_tests::{FakeEngine, fake_id};
use super::staging::{self, Journal, Owned, Pending};

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn ok(_: &Path) -> Result<(), String> {
    Ok(())
}

fn wanted(name: &str, target: &Path, crx: bool) -> Vec<Wanted> {
    vec![Wanted {
        name: name.into(),
        digest: staging::digest(target),
        path: target.to_path_buf(),
        crx,
    }]
}

struct CrxHangs {
    engine: Arc<FakeEngine>,
    opened: Mutex<Vec<PathBuf>>,
}

impl ExtensionHost for CrxHangs {
    fn profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == extensions::INSTALL_CRX {
            let path = args.get("path").and_then(Value::as_str).unwrap();
            self.opened.lock().push(PathBuf::from(path));
            return Err(extensions::no_answer(service));
        }
        self.engine.call(profile, service, args)
    }
}

#[test]
fn a_timed_out_crx_reads_its_own_attempt_file_and_the_late_reply_commits_what_loaded() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let raw = [9u8; crx::ID_BYTES];
    let id = crx::encode_id(&raw);
    let target = staging::staged_dir(data.path(), "p", "tool")
        .unwrap()
        .with_extension("crx");
    let first = crx::package(&raw, b"v1");
    let candidate = crx::package(&raw, b"v2");
    write(&plugin.path().join("tool.crx"), &first);
    staging::stage_prepared(plugin.path(), "tool.crx", &target, ok).unwrap();
    staging::confirm(&target).unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let store = format!("/profile/Extensions/{id}/1.0_0");
    engine
        .installed
        .lock()
        .insert("Default".into(), vec![(id.clone(), store)]);
    let journal = Mutex::new(Journal::in_memory());
    journal
        .lock()
        .record(Owned {
            crx: true,
            ..owned("p", "tool", "Default", &id)
        })
        .unwrap();
    write(&plugin.path().join("tool.crx"), &candidate);
    staging::stage_prepared(plugin.path(), "tool.crx", &target, ok).unwrap();
    let wants = wanted("tool", &target, true);
    let keep = BTreeSet::new();
    let hangs = CrxHangs {
        engine: Arc::clone(&engine),
        opened: Mutex::new(Vec::new()),
    };
    let timed_out = extensions::sync(&hangs, &journal, data.path(), "p", &wants, &keep);
    assert_eq!(timed_out.failed, vec!["tool".to_owned()]);
    assert_eq!(
        std::fs::read(&target).unwrap(),
        first,
        "the last copy came back"
    );
    let opened = hangs.opened.lock()[0].clone();
    assert_ne!(opened, target, "the engine never opens the restorable path");
    assert_eq!(
        std::fs::read(&opened).unwrap(),
        candidate,
        "the attempt file keeps the candidate bytes"
    );
    let slot = path_text(&target);
    assert!(journal.lock().flying("Default", &slot));
    assert_eq!(journal.lock().pending()[0].digest, staging::digest(&opened));

    let waiting = extensions::sync(
        &hangs,
        &journal,
        data.path(),
        "p",
        &wanted("tool", &target, true),
        &keep,
    );
    assert!(waiting.reloaded.is_empty());
    assert_eq!(hangs.opened.lock().len(), 1, "no second install starts");
    assert_eq!(
        std::fs::read(&opened).unwrap(),
        candidate,
        "a sync while the engine reads never touches the attempt"
    );

    let loaded = staging::digest(&opened);
    extensions::settle_late(&journal, "Default", &slot, Some(&id), &Default::default()).unwrap();
    assert!(!opened.exists(), "a settled attempt is removed");
    staging::stage_prepared(plugin.path(), "tool.crx", &target, ok).unwrap();
    let adopted = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &wanted("tool", &target, true),
        &keep,
    );
    assert_eq!(adopted.reloaded.len(), 1, "{:?}", adopted.problems);
    assert_eq!(journal.lock().of("p")[0].digest, loaded);
    assert!(journal.lock().pending().is_empty());
}

#[test]
fn stale_attempt_files_are_swept_when_nothing_is_in_flight() {
    let data = tempfile::tempdir().unwrap();
    let root = staging::plugin_dir(data.path(), "p").unwrap();
    let stale = root.join(extensions::ATTEMPTS).join("tool-ab-1-0.crx");
    write(&stale, b"left by a crash");
    let engine = FakeEngine::with_profiles(&["Default"]);
    let journal = Mutex::new(Journal::in_memory());
    let held = root.join(extensions::ATTEMPTS).join("tool-cd-2-1.crx");
    write(&held, b"in flight");
    journal.lock().fly_from("Default", "/slot", held.clone());
    extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &[],
        &BTreeSet::new(),
    );
    assert!(!stale.exists());
    assert!(held.exists(), "an attempt the engine still reads stays");
}

struct ReloadRace {
    engine: Arc<FakeEngine>,
    tree: PathBuf,
    hang: Mutex<Option<&'static str>>,
    seen: Mutex<Vec<(String, String)>>,
}

impl ExtensionHost for ReloadRace {
    fn profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == extensions::RELOAD {
            let disk = std::fs::read_to_string(self.tree.join("c.js")).unwrap();
            self.seen.lock().push((profile.to_owned(), disk));
            let mut hang = self.hang.lock();
            if *hang == Some(profile) {
                hang.take();
                return Err(extensions::no_answer(service));
            }
        }
        self.engine.call(profile, service, args)
    }
}

#[test]
fn a_rollback_reload_waits_for_the_timed_out_reload_so_the_last_copy_wins() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    write(
        &plugin.path().join("ext/manifest.json"),
        br#"{"manifest_version":3,"name":"E","version":"1"}"#,
    );
    write(&plugin.path().join("ext/c.js"), b"last");
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    staging::confirm(&target).unwrap();
    let id = fake_id("loaded");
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
    write(&plugin.path().join("ext/c.js"), b"candidate");
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    let race = ReloadRace {
        engine: Arc::clone(&engine),
        tree: target.clone(),
        hang: Mutex::new(Some("B")),
        seen: Mutex::new(Vec::new()),
    };
    let keep = BTreeSet::new();
    let synced = extensions::sync(
        &race,
        &journal,
        data.path(),
        "p",
        &wanted("companion", &target, false),
        &keep,
    );
    assert_eq!(synced.failed, vec!["companion".to_owned()]);
    let seen = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
        rows.iter()
            .map(|(profile, disk)| ((*profile).to_owned(), (*disk).to_owned()))
            .collect()
    };
    assert_eq!(
        *race.seen.lock(),
        seen(&[("A", "candidate"), ("B", "candidate")]),
        "the rollback waits while B's first reload is unanswered"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("c.js")).unwrap(),
        "candidate"
    );
    assert!(
        synced
            .problems
            .iter()
            .any(|problem| problem.contains(extensions::ROLLBACK_WAITS)),
        "{:?}",
        synced.problems
    );
    let slot = path_text(&target);
    assert!(journal.lock().flying("B", &slot));
    assert!(!journal.lock().flying("A", &slot));

    let again = extensions::sync(
        &race,
        &journal,
        data.path(),
        "p",
        &wanted("companion", &target, false),
        &keep,
    );
    assert!(again.reloaded.is_empty() && again.removed.is_empty());
    for profile in ["A", "B"] {
        assert_eq!(engine.ids(profile), vec![id.clone()], "{profile} keeps it");
    }
    let reloads_of_b = || {
        race.seen
            .lock()
            .iter()
            .filter(|(who, _)| who == "B")
            .count()
    };
    assert_eq!(race.seen.lock().len(), 2, "nothing reloads meanwhile");

    let rolled = extensions::reload_settled(&race, &journal, "B", &slot).unwrap();
    assert_eq!(
        rolled.matches(extensions::ROLLED_BACK).count(),
        2,
        "{rolled}"
    );
    assert_eq!(
        race.seen.lock()[2..].to_vec(),
        seen(&[("A", "last"), ("B", "last")]),
        "the rollback runs after the timed-out reload and loads the last copy"
    );
    assert_eq!(reloads_of_b(), 2);
    assert!(!journal.lock().flying("B", &slot));
    assert!(extensions::reload_settled(&race, &journal, "B", &slot).is_none());
    assert_eq!(journal.lock().of("p")[0].digest, "old");
}

#[cfg(unix)]
#[test]
fn digests_stay_put_when_the_last_copy_cannot_be_cleared() {
    use std::os::unix::fs::PermissionsExt as _;
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    write(
        &plugin.path().join("ext/manifest.json"),
        br#"{"manifest_version":3,"name":"E","version":"1"}"#,
    );
    write(&plugin.path().join("ext/c.js"), b"last");
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    staging::confirm(&target).unwrap();
    let id = fake_id("loaded");
    let engine = FakeEngine::with_profiles(&["A"]);
    engine
        .installed
        .lock()
        .insert("A".into(), vec![(id.clone(), path_text(&target))]);
    let journal = Mutex::new(Journal::in_memory());
    journal
        .lock()
        .record(owned("p", "companion", "A", &id))
        .unwrap();
    write(&plugin.path().join("ext/c.js"), b"candidate");
    staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
    let locked = target.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let synced = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &wanted("companion", &target, false),
        &BTreeSet::new(),
    );
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(synced.reloaded.is_empty());
    assert_eq!(synced.failed, vec!["companion".to_owned()]);
    assert!(
        synced
            .problems
            .iter()
            .any(|problem| problem.contains(staging::CONFIRM_FAILED)),
        "{:?}",
        synced.problems
    );
    assert_eq!(journal.lock().of("p")[0].digest, "old");
    let prev = target.with_file_name(format!("companion{}", staging::PREV_SUFFIX));
    assert_eq!(std::fs::read_to_string(prev.join("c.js")).unwrap(), "last");
}

struct LocatedHost {
    engine: Arc<FakeEngine>,
    location: &'static str,
}

impl ExtensionHost for LocatedHost {
    fn profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        let mut reply = self.engine.call(profile, service, args)?;
        if service == extensions::LIST
            && let Some(items) = reply.get_mut("extensions").and_then(Value::as_array_mut)
        {
            for item in items.iter_mut().filter_map(Value::as_object_mut) {
                item.insert("location".into(), Value::String(self.location.into()));
            }
        }
        Ok(reply)
    }
}

#[test]
fn user_unpacked_copy_replacing_recorded_crx_is_never_uninstalled() {
    for (location, path) in [
        ("", "/Users/alice/my-unpacked-ext"),
        ("UNPACKED", ""),
        ("UNPACKED", "/Users/alice/my-unpacked-ext"),
    ] {
        let plugin = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        write(
            &plugin.path().join("ext/manifest.json"),
            br#"{"manifest_version":3,"name":"E","version":"2"}"#,
        );
        let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
        staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
        let id = crx::unpacked_id(&target, &target).unwrap();
        let engine = FakeEngine::with_profiles(&["A"]);
        engine
            .installed
            .lock()
            .insert("A".into(), vec![(id.clone(), path.into())]);
        let host = LocatedHost {
            engine: Arc::clone(&engine),
            location,
        };
        let journal = Mutex::new(Journal::in_memory());
        let record_crx = || {
            journal
                .lock()
                .record(Owned {
                    crx: true,
                    ..owned("p", "companion", "A", &id)
                })
                .unwrap();
        };

        record_crx();
        let synced = extensions::sync(
            &host,
            &journal,
            data.path(),
            "p",
            &wanted("companion", &target, false),
            &BTreeSet::new(),
        );
        assert!(
            synced
                .problems
                .iter()
                .any(|problem| problem.contains(extensions::ALREADY_HAD)),
            "{synced:?}"
        );
        assert!(journal.lock().of("p").is_empty());
        assert_eq!(engine.ids("A"), vec![id.clone()]);

        record_crx();
        let removed = extensions::remove_all(&host, &journal, data.path(), "p");
        assert!(removed.problems.is_empty(), "{removed:?}");
        assert!(journal.lock().of("p").is_empty());
        assert_eq!(engine.ids("A"), vec![id.clone()]);
        assert!(
            !engine
                .calls
                .lock()
                .iter()
                .any(|(_, svc)| svc == extensions::UNINSTALL),
            "user copy must never be uninstalled ({location:?}, {path:?})"
        );
    }
}

#[test]
fn late_first_install_survives_when_replacement_staging_fails() {
    let data = tempfile::tempdir().unwrap();
    let crx_slot = path_text(
        &staging::staged_dir(data.path(), "p", "companion")
            .unwrap()
            .with_extension("crx"),
    );
    let crx_id = fake_id("late crx");
    let engine = FakeEngine::with_profiles(&["A"]);
    let journal = Mutex::new(Journal::in_memory());
    journal
        .lock()
        .begin(Pending {
            plugin: "p".into(),
            name: "companion".into(),
            profile: "A".into(),
            expected_id: Some(crx_id.clone()),
            path: crx_slot.clone(),
            crx: true,
            since_ms: now_ms(),
            digest: "crx-v1".into(),
            ..Default::default()
        })
        .unwrap();
    journal.lock().fly("A", &crx_slot);
    engine.installed.lock().insert(
        "A".into(),
        vec![(
            crx_id.clone(),
            format!("/profiles/A/Extensions/{crx_id}/1.0"),
        )],
    );
    extensions::settle_late(&journal, "A", &crx_slot, Some(&crx_id), &Default::default()).unwrap();

    let keep = BTreeSet::from(["companion".to_owned()]);
    let synced = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &[], &keep);
    assert!(synced.problems.is_empty(), "{synced:?}");
    assert!(
        !engine
            .calls
            .lock()
            .iter()
            .any(|(_, svc)| svc == extensions::UNINSTALL)
    );
    assert_eq!(engine.ids("A"), vec![crx_id.clone()]);
    let owned_now = journal.lock().of("p");
    assert!(owned_now.len() == 1 && owned_now[0].crx && owned_now[0].id == crx_id);
    assert!(journal.lock().pending_of("p").is_empty());
}
