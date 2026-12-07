use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::json;

use super::cleanup_tests::{EngineEnv, PLUGIN, WAIT, owned};
use super::contributions::SCRIPTS_NAME;
use super::defer_tests::{
    HeldReloads, prev_of, put_script, settle_until, start, time_out_a_reload, tree_text,
};
use super::extensions::{self, Wanted};
use super::extensions_round::{FORMAT_CHANGED, now_ms, path_text};
use super::pillars::Shared;
use super::pillars_tests::{FakeEngine, fake_id};
use super::staging::{self, Journal, Owned, Pending};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn ok(_: &Path) -> Result<(), String> {
    Ok(())
}

fn calls(engine: &FakeEngine, profile: &str, service: &str) -> usize {
    engine
        .calls
        .lock()
        .iter()
        .filter(|(at, called)| at == profile && called == service)
        .count()
}

struct Staged {
    plugin: tempfile::TempDir,
    data: tempfile::TempDir,
    target: PathBuf,
    slot: String,
    id: String,
}

impl Staged {
    fn new() -> Staged {
        let plugin = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        write(
            &plugin.path().join("ext/manifest.json"),
            r#"{"manifest_version":3,"name":"E","version":"1"}"#,
        );
        write(&plugin.path().join("ext/c.js"), "old");
        let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
        staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
        staging::confirm(&target).unwrap();
        write(&plugin.path().join("ext/c.js"), "new");
        staging::stage_prepared(plugin.path(), "ext", &target, ok).unwrap();
        let slot = path_text(&target);
        Staged {
            plugin,
            data,
            target,
            slot,
            id: fake_id("loaded"),
        }
    }

    fn wanted(&self) -> Vec<Wanted> {
        vec![Wanted {
            name: "companion".into(),
            digest: staging::digest(&self.target),
            path: self.target.clone(),
            crx: false,
        }]
    }

    fn held_in_a(&self, engine: &FakeEngine, journal: &Mutex<Journal>) {
        engine
            .installed
            .lock()
            .insert("A".into(), vec![(self.id.clone(), self.slot.clone())]);
        let mut journal = journal.lock();
        journal
            .record(owned("p", "companion", "A", &self.id))
            .unwrap();
        assert!(journal.reload_begin("A", &self.slot, &self.id));
        journal.owe_rollback(&self.slot, vec![("A".to_owned(), self.id.clone())]);
    }

    fn in_b(&self, landed: bool) -> Pending {
        Pending {
            plugin: "p".into(),
            name: "companion".into(),
            profile: "B".into(),
            expected_id: None,
            path: self.slot.clone(),
            crx: false,
            since_ms: now_ms(),
            digest: staging::digest(&self.target),
            landed,
            ..Default::default()
        }
    }

    fn landed_in_b(&self, engine: &FakeEngine, journal: &Mutex<Journal>) {
        journal.lock().begin(self.in_b(true)).unwrap();
        self.loaded_in_b(engine);
    }

    fn loaded_in_b(&self, engine: &FakeEngine) {
        engine
            .installed
            .lock()
            .insert("B".into(), vec![(self.id.clone(), self.slot.clone())]);
    }

    fn on_disk(&self) -> (String, String) {
        (
            read(&self.target.join("c.js")),
            read(&prev_of(&self.target).join("c.js")),
        )
    }
}

#[test]
fn a_late_install_in_another_profile_survives_a_sync_during_a_held_reload() {
    for still_wanted in [true, false] {
        let staged = Staged::new();
        let engine = FakeEngine::with_profiles(&["A", "B"]);
        let journal = Mutex::new(Journal::in_memory());
        staged.held_in_a(&engine, &journal);
        staged.landed_in_b(&engine, &journal);
        let wanted = if still_wanted {
            staged.wanted()
        } else {
            Vec::new()
        };
        let keep = BTreeSet::new();
        let data = staged.data.path();

        let synced = extensions::sync(engine.as_ref(), &journal, data, "p", &wanted, &keep);
        assert_eq!(
            engine.ids("B"),
            std::slice::from_ref(&staged.id),
            "{still_wanted}"
        );
        assert_eq!(
            engine.ids("A"),
            std::slice::from_ref(&staged.id),
            "{still_wanted}"
        );
        assert_eq!(calls(&engine, "A", extensions::UNINSTALL), 0);
        assert_eq!(calls(&engine, "B", extensions::UNINSTALL), 0);
        assert_eq!(journal.lock().pending_of("p").len(), 1, "B's install waits");
        assert!(synced.waiting.contains(&staged.slot), "{:?}", synced);
        assert_eq!(staged.on_disk(), ("new".into(), "old".into()));

        let said = extensions::reload_settled(engine.as_ref(), &journal, "A", &staged.slot);
        assert_eq!(said.as_deref(), Some(extensions::ROLLED_BACK));
        assert_eq!(staged.on_disk(), ("old".into(), String::new()));

        if still_wanted {
            staging::stage_prepared(staged.plugin.path(), "ext", &staged.target, ok).unwrap();
            let wanted = staged.wanted();
            let synced = extensions::sync(engine.as_ref(), &journal, data, "p", &wanted, &keep);
            assert!(synced.unsettled.is_empty(), "{:?}", synced.problems);
            assert_eq!(engine.ids("B"), std::slice::from_ref(&staged.id));
            assert!(journal.lock().owns("B", &staged.id), "B's copy is adopted");
            assert!(journal.lock().pending_of("p").is_empty());
        } else {
            let synced = extensions::sync(engine.as_ref(), &journal, data, "p", &[], &keep);
            assert!(synced.waiting.is_empty(), "{:?}", synced.problems);
            assert_eq!(engine.total(), 0, "both copies go once the reload settles");
            assert!(journal.lock().of("p").is_empty());
            assert!(journal.lock().pending_of("p").is_empty());
        }
    }
}

#[test]
fn a_failed_restore_keeps_the_rollback_owed_and_a_retry_finishes_it() {
    let staged = Staged::new();
    let engine = FakeEngine::with_profiles(&["A"]);
    let journal = Mutex::new(Journal::in_memory());
    staged.held_in_a(&engine, &journal);
    let gone = staged.data.path().join("nothing-here");
    assert_eq!(staging::restore(&gone), Ok(false));

    let blocked = Blocked::new(&staged.target);
    assert!(staging::restore(&staged.target).is_err());

    let said = extensions::reload_settled(engine.as_ref(), &journal, "A", &staged.slot);
    assert!(
        said.as_deref()
            .is_some_and(|said| said.starts_with(extensions::RESTORE_RETRIES)),
        "{said:?}"
    );
    assert!(
        journal.lock().owes_rollback(&staged.slot),
        "the record stays"
    );
    assert!(journal.lock().rollback_stuck(&staged.slot));
    assert_eq!(calls(&engine, "A", extensions::RELOAD), 0);
    let wanted = staged.wanted();
    let keep = BTreeSet::new();
    let data = staged.data.path();
    let synced = extensions::sync(engine.as_ref(), &journal, data, "p", &wanted, &keep);
    assert!(synced.unsettled.contains("companion"));
    assert!(journal.lock().owes_rollback(&staged.slot), "still owed");

    blocked.release();
    let synced = extensions::sync(engine.as_ref(), &journal, data, "p", &wanted, &keep);
    assert!(
        synced
            .problems
            .iter()
            .any(|problem| problem.contains(extensions::ROLLED_BACK)),
        "{:?}",
        synced.problems
    );
    assert!(!journal.lock().owes_rollback(&staged.slot));
    assert_eq!(staged.on_disk(), ("old".into(), String::new()));
    assert_eq!(calls(&engine, "A", extensions::RELOAD), 1, "A goes back");
    assert!(
        extensions::finish_rollback(engine.as_ref(), &journal, &staged.slot).is_none(),
        "nothing is owed twice"
    );
}

#[test]
fn a_rollback_waits_for_an_install_still_in_flight_in_another_profile() {
    let staged = Staged::new();
    let engine = FakeEngine::with_profiles(&["A", "B"]);
    let env = Arc::new(EngineEnv {
        engine: Arc::clone(&engine),
    });
    let shared = Shared::new(staged.data.path(), env, false);
    shared.claim("p");
    staged.held_in_a(&engine, &shared.journal);
    shared.journal.lock().begin(staged.in_b(false)).unwrap();
    shared.journal.lock().fly("B", &staged.slot);

    shared.late_reload("A", &staged.slot);
    assert!(shared.lane.settle(WAIT));
    assert_eq!(
        staged.on_disk(),
        ("new".into(), "old".into()),
        "B's install still reads the folder"
    );
    assert!(shared.journal.lock().owes_rollback(&staged.slot));
    assert!(!shared.journal.lock().rollback_stuck(&staged.slot));
    assert!(extensions::finish_rollback(engine.as_ref(), &shared.journal, &staged.slot).is_none());
    assert_eq!(calls(&engine, "A", extensions::RELOAD), 0);

    staged.loaded_in_b(&engine);
    shared.late_install("B", &staged.slot, Ok(json!({ "id": staged.id })));
    assert!(shared.lane.settle(WAIT));
    assert_eq!(staged.on_disk(), ("old".into(), String::new()));
    assert!(!shared.journal.lock().owes_rollback(&staged.slot));
    assert_eq!(calls(&engine, "A", extensions::RELOAD), 1, "A goes back");
    let pending = shared.journal.lock().pending_of("p");
    assert!(
        pending.len() == 1 && pending[0].landed,
        "B's copy waits to reconcile"
    );
    shared.stop();
}

#[test]
fn a_late_install_waits_while_another_profile_reloads_the_still_wanted_folder() {
    let staged = Staged::new();
    staging::confirm(&staged.target).unwrap();
    let engine = FakeEngine::with_profiles(&["A", "B"]);
    let journal = Mutex::new(Journal::in_memory());
    let wanted = staged.wanted();
    engine
        .installed
        .lock()
        .insert("A".into(), vec![(staged.id.clone(), staged.slot.clone())]);
    journal
        .lock()
        .record(Owned {
            digest: wanted[0].digest.clone(),
            ..owned("p", "companion", "A", &staged.id)
        })
        .unwrap();
    assert!(journal.lock().reload_begin("A", &staged.slot, &staged.id));
    staged.landed_in_b(&engine, &journal);
    let (keep, data) = (BTreeSet::new(), staged.data.path());

    let synced = extensions::sync(engine.as_ref(), &journal, data, "p", &wanted, &keep);
    assert!(!journal.lock().owes_rollback(&staged.slot));
    assert!(!journal.lock().owns("B", &staged.id), "B isn't adopted yet");
    assert_eq!(journal.lock().pending_of("p").len(), 1, "B's install waits");
    assert!(synced.waiting.contains(&staged.slot), "{synced:?}");
    for service in [extensions::INSTALL, extensions::UNINSTALL] {
        assert_eq!(calls(&engine, "B", service), 0, "{service}");
    }

    assert!(extensions::reload_settled(engine.as_ref(), &journal, "A", &staged.slot).is_none());
    let synced = extensions::sync(engine.as_ref(), &journal, data, "p", &wanted, &keep);
    assert!(synced.unsettled.is_empty(), "{:?}", synced.problems);
    assert!(journal.lock().owns("B", &staged.id), "B's copy is adopted");
    assert!(journal.lock().pending_of("p").is_empty());
    assert_eq!(engine.ids("B"), std::slice::from_ref(&staged.id));
    assert_eq!(calls(&engine, "B", extensions::INSTALL), 0);
}

#[cfg(unix)]
struct Blocked {
    root: PathBuf,
    aside: PathBuf,
    name: std::ffi::OsString,
}

#[cfg(unix)]
impl Blocked {
    fn new(target: &Path) -> Blocked {
        let root = target.parent().unwrap().to_path_buf();
        let aside = root.with_extension("aside");
        std::fs::rename(&root, &aside).unwrap();
        std::fs::write(&root, "not a folder").unwrap();
        let name = target.file_name().unwrap().to_owned();
        Blocked { root, aside, name }
    }

    fn last_copy(&self) -> PathBuf {
        prev_of(&self.aside.join(&self.name))
    }

    fn release(self) {
        std::fs::remove_file(&self.root).unwrap();
        std::fs::rename(&self.aside, &self.root).unwrap();
    }
}

#[cfg(windows)]
struct Blocked {
    prev: PathBuf,
    held: std::fs::File,
}

#[cfg(windows)]
impl Blocked {
    fn new(target: &Path) -> Blocked {
        use std::os::windows::fs::OpenOptionsExt;
        let prev = prev_of(target);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(prev.join("manifest.json"))
            .unwrap();
        Blocked { prev, held }
    }

    fn last_copy(&self) -> PathBuf {
        self.prev.clone()
    }

    fn release(self) {
        drop(self.held);
    }
}

fn installed_ids(env: &HeldReloads) -> Vec<String> {
    env.engine.ids("Default")
}

fn uninstalls(env: &HeldReloads) -> usize {
    calls(&env.engine, "Default", extensions::UNINSTALL)
}

fn record_of(data: &Path, name: &str) -> Option<String> {
    Journal::load(data)
        .of(PLUGIN)
        .into_iter()
        .find(|owned| owned.name == name)
        .map(|owned| owned.id)
}

#[test]
fn unregistering_the_last_script_waits_for_its_held_reload_before_uninstalling() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let extra = json!({ "scripts": ["https://example.com/*"] });
    let (manager, env) = start(data.path(), config.path(), extra);
    let pillars = manager.pillars(PLUGIN).expect("pillars run");
    let target = staging::staged_dir(data.path(), PLUGIN, SCRIPTS_NAME).unwrap();
    put_script(&pillars, "first()");
    settle_until(&manager, "the page scripts install", || {
        record_of(data.path(), SCRIPTS_NAME).is_some()
    });
    let id = record_of(data.path(), SCRIPTS_NAME).unwrap();

    time_out_a_reload(&manager, &env, || put_script(&pillars, "second()"));
    let on_disk = || (tree_text(&target), tree_text(&prev_of(&target)));
    let held = on_disk();
    assert!(held.0.contains("second()") && held.1.contains("first()"));
    assert!(pillars.scripts.lock().remove_script("page"));
    pillars.scripts_changed();
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(uninstalls(&env), 0, "nothing is uninstalled mid-reload");
    assert!(installed_ids(&env).contains(&id));
    assert_eq!(record_of(data.path(), SCRIPTS_NAME), Some(id.clone()));
    assert_eq!(on_disk(), held, "the candidate and the last copy stay put");

    assert_eq!(env.release(), 1);
    settle_until(&manager, "the deferred uninstall", || {
        !installed_ids(&env).contains(&id) && record_of(data.path(), SCRIPTS_NAME).is_none()
    });
    assert_eq!(uninstalls(&env), 1);
    assert!(!prev_of(&target).exists());
    assert!(record_of(data.path(), "companion").is_some());
    manager.shutdown();
}

#[test]
fn disabling_the_plugin_during_a_held_reload_removes_everything_once_it_settles() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (manager, env) = start(data.path(), config.path(), json!({}));
    let pillars = manager.pillars(PLUGIN).expect("pillars run");
    let source = data.path().join("Plugins").join(PLUGIN).join("ext/bg.js");
    let target = staging::staged_dir(data.path(), PLUGIN, "companion").unwrap();
    let owned_root = staging::plugin_dir(data.path(), PLUGIN).unwrap();
    let id = record_of(data.path(), "companion").unwrap();
    time_out_a_reload(&manager, &env, || {
        std::fs::write(&source, "2").unwrap();
        pillars.schedule_sync();
    });
    drop(pillars);

    assert!(manager.disable(PLUGIN));
    assert!(manager.settle_extensions(WAIT));
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(read(&target.join("bg.js")), "2", "the candidate stays");
    assert_eq!(
        read(&prev_of(&target).join("bg.js")),
        "1",
        "and the last copy"
    );
    assert_eq!(uninstalls(&env), 0);
    assert!(installed_ids(&env).contains(&id));

    assert_eq!(env.release(), 1);
    settle_until(&manager, "the deferred removal", || {
        env.engine.total() == 0 && !owned_root.exists()
    });
    assert_eq!(uninstalls(&env), 1);
    assert!(record_of(data.path(), "companion").is_none());
    manager.shutdown();
}

#[test]
fn a_rollback_whose_restore_fails_retries_until_the_last_copy_is_back() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (manager, env) = start(data.path(), config.path(), json!({}));
    let pillars = manager.pillars(PLUGIN).expect("pillars run");
    let source = data.path().join("Plugins").join(PLUGIN).join("ext/bg.js");
    let target = staging::staged_dir(data.path(), PLUGIN, "companion").unwrap();
    time_out_a_reload(&manager, &env, || {
        std::fs::write(&source, "2").unwrap();
        pillars.schedule_sync();
    });
    let (candidate, last) = (tree_text(&target), tree_text(&prev_of(&target)));
    assert_ne!(candidate, last);
    let blocked = Blocked::new(&target);
    let before = env.seen.lock().len();
    assert_eq!(env.release(), 1);
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(
        read(&blocked.last_copy().join("bg.js")),
        "1",
        "the last copy waits"
    );
    let loaded = || -> Vec<char> {
        env.seen.lock()[before..]
            .iter()
            .map(|(_, text)| match text {
                text if *text == candidate => 'n',
                text if *text == last => 'o',
                _ => '-',
            })
            .collect()
    };
    assert_eq!(
        loaded().len(),
        1,
        "only the late reply lands while the restore is blocked"
    );

    blocked.release();
    settle_until(
        &manager,
        "the retried rollback and the deferred update",
        || loaded().len() >= 3 && !prev_of(&target).exists(),
    );
    assert_eq!(
        loaded()[1..3],
        ['o', 'n'],
        "the last copy comes back and reloads, then the update lands again"
    );
    assert_eq!(read(&target.join("bg.js")), "2");
    manager.shutdown();
}

#[test]
fn switching_from_crx_to_unpacked_waits_for_same_profile_crx_install() {
    let staged = Staged::new();
    let engine = FakeEngine::with_profiles(&["A"]);
    let journal = Mutex::new(Journal::load(staged.data.path()));
    let crx_slot = path_text(&staged.target.with_extension("crx"));
    let crx_id = fake_id("crx");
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
            digest: "crx-digest".into(),
            ..Default::default()
        })
        .unwrap();
    journal.lock().fly("A", &crx_slot);
    let sync = || {
        extensions::sync(
            engine.as_ref(),
            &journal,
            staged.data.path(),
            "p",
            &staged.wanted(),
            &BTreeSet::new(),
        )
    };

    let synced = sync();
    assert_eq!(calls(&engine, "A", extensions::INSTALL), 0);
    assert!(synced.waiting.contains(&crx_slot), "{synced:?}");
    let pending = journal.lock().pending_of("p");
    assert_eq!(pending.len(), 1);
    assert!(pending[0].crx && pending[0].path == crx_slot);
    assert_eq!(pending[0].expected_id.as_deref(), Some(crx_id.as_str()));

    let loaded_at = format!("/profiles/A/Extensions/{crx_id}/1.0");
    engine
        .installed
        .lock()
        .insert("A".into(), vec![(crx_id.clone(), loaded_at)]);
    extensions::settle_late(&journal, "A", &crx_slot, Some(&crx_id), &Default::default()).unwrap();
    let after = sync();
    assert!(after.problems.iter().any(|p| p.contains(FORMAT_CHANGED)));
    assert_eq!(after.failed, vec!["companion".to_owned()]);
    assert_eq!(calls(&engine, "A", extensions::UNINSTALL), 0);
    assert_eq!(calls(&engine, "A", extensions::INSTALL), 0);
    assert_eq!(engine.ids("A"), vec![crx_id.clone()]);
    let owned = journal.lock().of("p");
    assert!(owned.len() == 1 && owned[0].crx && owned[0].id == crx_id);
    assert!(journal.lock().pending_of("p").is_empty());
}

#[test]
fn timed_out_reload_without_prev_resumes_sync_and_records_digest() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (manager, env) = start(data.path(), config.path(), json!({}));
    let pillars = manager.pillars(PLUGIN).expect("pillars run");
    let source = data.path().join("Plugins").join(PLUGIN).join("ext/bg.js");
    let target = staging::staged_dir(data.path(), PLUGIN, "companion").unwrap();
    std::fs::remove_dir_all(&target).unwrap();
    time_out_a_reload(&manager, &env, || {
        std::fs::write(&source, "2").unwrap();
        pillars.schedule_sync();
    });
    assert!(!prev_of(&target).exists());
    let expected = staging::digest(&target);
    assert_eq!(env.release(), 1);
    settle_until(
        &manager,
        "recreated folder digest commits after late reload",
        || {
            Journal::load(data.path())
                .find(PLUGIN, "companion", "Default")
                .is_some_and(|owned| owned.digest == expected)
        },
    );
    manager.shutdown();
}
