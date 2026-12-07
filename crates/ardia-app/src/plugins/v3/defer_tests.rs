use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_state::{Action, TabId};
use ardia_ui::plugins::disclosure::AccessToggle;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::cleanup_tests::{PLUGIN, Quiet, WAIT, owned, plugin};
use super::contributions::SCRIPTS_NAME;
use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::extensions::{self, ExtensionHost};
use super::extensions_round::path_text;
use super::manager::{Manager, ManagerConfig};
use super::pillars::Pillars;
use super::pillars_tests::{FakeEngine, fake_id};
use super::scripts::parse_script;
use super::staging::{self, Journal};

type Held = (String, String, Value, Done);

struct HeldReloads {
    engine: Arc<FakeEngine>,
    hold: AtomicBool,
    held: Mutex<Vec<Held>>,
}

impl HeldReloads {
    fn release(&self) -> usize {
        self.hold.store(false, Ordering::Release);
        let held: Vec<Held> = std::mem::take(&mut *self.held.lock());
        let released = held.len();
        for (profile, service, args, done) in held {
            done(self.engine.answer(&profile, &service, &args));
        }
        released
    }
}

impl V3Env for HeldReloads {
    fn state(&self) -> Option<Arc<ardia_state::BrowserState>> {
        None
    }

    fn watch(&self, _changed: Watcher) -> Option<Guard> {
        None
    }

    fn dispatch(&self, _action: Action) -> Result<Option<TabId>, String> {
        Err("no browser in tests".into())
    }

    fn control(&self, method: &str, _params: Value, done: Done) {
        done(Err(format!("{method} isn't served in tests")));
    }

    fn devtools(&self, _op: DevtoolsOp, done: Done) {
        done(Err("no DevTools in tests".into()));
    }

    fn changed(&self) {}

    fn toast(&self, _title: &str, _message: &str) {}

    fn engine_call(&self, profile: &str, service: &str, args: Value, done: Done) {
        if service == extensions::RELOAD && self.hold.load(Ordering::Acquire) {
            self.held
                .lock()
                .push((profile.to_owned(), service.to_owned(), args, done));
            return;
        }
        done(self.engine.answer(profile, service, &args));
    }

    fn extension_profiles(&self) -> Vec<String> {
        self.engine.profiles.lock().clone()
    }

    fn engine_wait(&self) -> Duration {
        Duration::from_millis(150)
    }
}

fn start(data: &Path, config: &Path, extra: Value) -> (Arc<Manager>, Arc<HeldReloads>) {
    let env = Arc::new(HeldReloads {
        engine: FakeEngine::with_profiles(&["Default"]),
        hold: AtomicBool::new(false),
        held: Mutex::default(),
    });
    let manager = Manager::new(
        ManagerConfig {
            data_dir: data.to_path_buf(),
            config_dir: config.to_path_buf(),
            isolated: true,
            persist_grants: true,
        },
        Arc::clone(&env) as Arc<dyn V3Env>,
        Arc::new(Quiet),
    );
    plugin(data, extra);
    manager.discover();
    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, true),
        Ok(true)
    );
    manager.enable(PLUGIN).expect("it starts");
    assert!(manager.settle_extensions(WAIT));
    (manager, env)
}

fn settle_until(manager: &Manager, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(manager.settle_extensions(WAIT));
        if done() {
            return;
        }
        assert!(Instant::now() < deadline, "{what} never happened");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn tree_text(root: &Path) -> String {
    let mut out = String::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push_str(&std::fs::read_to_string(&path).unwrap_or_default());
            }
        }
    }
    out
}

fn recorded(data: &Path, name: &str) -> Option<String> {
    Journal::load(data)
        .of(PLUGIN)
        .into_iter()
        .find(|owned| owned.name == name)
        .map(|owned| owned.digest)
}

fn reloads(env: &HeldReloads) -> usize {
    env.engine
        .calls
        .lock()
        .iter()
        .filter(|(_, service)| service == extensions::RELOAD)
        .count()
}

fn time_out_a_reload(manager: &Manager, env: &HeldReloads, change: impl Fn()) {
    env.hold.store(true, Ordering::Release);
    change();
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(env.held.lock().len(), 1, "the reload is still in flight");
}

#[test]
fn an_update_asked_for_while_a_reload_is_in_flight_lands_once_it_settles() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (manager, env) = start(data.path(), config.path(), json!({}));
    let pillars = manager.pillars(PLUGIN).expect("pillars run");
    let source = data.path().join("Plugins").join(PLUGIN).join("ext/bg.js");
    let target = staging::staged_dir(data.path(), PLUGIN, "companion").unwrap();
    let edit = |text: &str| {
        std::fs::write(&source, text).unwrap();
        pillars.schedule_sync();
    };
    time_out_a_reload(&manager, &env, || edit("2"));
    edit("3");
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(
        std::fs::read_to_string(target.join("bg.js")).unwrap(),
        "1",
        "the busy folder isn't restaged"
    );
    let before = reloads(&env);

    assert_eq!(env.release(), 1);
    settle_until(&manager, "the deferred update", || {
        std::fs::read_to_string(target.join("bg.js"))
            .ok()
            .as_deref()
            == Some("3")
            && recorded(data.path(), "companion") == Some(staging::digest(&target))
    });
    assert!(reloads(&env) > before, "the update reloads once it lands");
    manager.shutdown();
}

fn put_script(pillars: &Arc<Pillars>, code: &str) {
    let declared = vec!["https://example.com/*".to_owned()];
    let spec = json!({ "id": "page", "matches": ["https://example.com/*"], "code": code });
    let script = parse_script(&spec, Some(declared.as_slice()), "page".into()).unwrap();
    pillars.scripts.lock().put_script(script).unwrap();
    pillars.scripts_changed();
}

#[test]
fn generated_page_scripts_wait_for_an_in_flight_reload_before_restaging() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let extra = json!({ "scripts": ["https://example.com/*"] });
    let (manager, env) = start(data.path(), config.path(), extra);
    let pillars = manager.pillars(PLUGIN).expect("pillars run");
    let target: PathBuf = staging::staged_dir(data.path(), PLUGIN, SCRIPTS_NAME).unwrap();
    put_script(&pillars, "first()");
    settle_until(&manager, "the page scripts install", || {
        recorded(data.path(), SCRIPTS_NAME).is_some()
    });
    assert!(tree_text(&target).contains("first()"));

    time_out_a_reload(&manager, &env, || put_script(&pillars, "second()"));
    put_script(&pillars, "third()");
    assert!(manager.settle_extensions(WAIT));
    let staged = tree_text(&target);
    assert!(
        !staged.contains("third()"),
        "nothing rewrites the folder Chromium is still reading"
    );
    assert_eq!(env.held.lock().len(), 1);

    assert_eq!(env.release(), 1);
    settle_until(&manager, "the deferred page scripts", || {
        tree_text(&target).contains("third()")
            && recorded(data.path(), SCRIPTS_NAME) == Some(staging::digest(&target))
    });
    manager.shutdown();
}

struct ListFails(Arc<FakeEngine>);

impl ExtensionHost for ListFails {
    fn profiles(&self) -> Vec<String> {
        self.0.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == extensions::LIST {
            return Err("the engine is restarting".into());
        }
        self.0.call(profile, service, args)
    }
}

#[test]
fn a_deferred_rollback_never_reloads_an_extension_the_user_now_loads_elsewhere() {
    let data = tempfile::tempdir().unwrap();
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    let slot = path_text(&target);
    let id = fake_id("same id");
    let reloads_of = |engine: &FakeEngine| {
        engine
            .calls
            .lock()
            .iter()
            .filter(|(_, service)| service == extensions::RELOAD)
            .count()
    };
    let waiting = |journal: &Mutex<Journal>| {
        let mut journal = journal.lock();
        journal.record(owned("p", "companion", "B", &id)).unwrap();
        assert!(journal.reload_begin("B", &slot, &id));
        assert!(journal.reload_defer("B", &slot));
    };
    let engine = FakeEngine::with_profiles(&["B"]);
    let mut loaded = engine
        .installed
        .lock()
        .entry("B".into())
        .or_default()
        .clone();
    loaded.push((id.clone(), "/Users/me/my-extension".into()));
    engine.installed.lock().insert("B".into(), loaded);
    let journal = Mutex::new(Journal::in_memory());
    waiting(&journal);
    let skipped = extensions::reload_settled(engine.as_ref(), &journal, "B", &slot);
    assert_eq!(skipped.as_deref(), Some(extensions::ROLLBACK_SKIPPED));
    assert_eq!(reloads_of(&engine), 0, "the user's copy isn't reloaded");
    assert!(!journal.lock().flying("B", &slot));

    let journal = Mutex::new(Journal::in_memory());
    waiting(&journal);
    let unlisted = ListFails(Arc::clone(&engine));
    let blind = extensions::reload_settled(&unlisted, &journal, "B", &slot);
    assert_eq!(blind.as_deref(), Some(extensions::ROLLBACK_SKIPPED));
    assert_eq!(reloads_of(&engine), 0, "no list, no reload");

    engine
        .installed
        .lock()
        .insert("B".into(), vec![(id.clone(), slot.clone())]);
    let journal = Mutex::new(Journal::in_memory());
    waiting(&journal);
    journal.lock().forget(|known| known.id != id).unwrap();
    let disowned = extensions::reload_settled(engine.as_ref(), &journal, "B", &slot);
    assert_eq!(disowned.as_deref(), Some(extensions::ROLLBACK_SKIPPED));
    assert_eq!(reloads_of(&engine), 0, "a forgotten id isn't reloaded");

    let journal = Mutex::new(Journal::in_memory());
    waiting(&journal);
    let ours = extensions::reload_settled(engine.as_ref(), &journal, "B", &slot);
    assert_eq!(ours.as_deref(), Some(extensions::ROLLED_BACK));
    assert_eq!(reloads_of(&engine), 1, "the plugin's own copy rolls back");
}

#[cfg(unix)]
#[test]
fn confirm_clears_a_missing_last_copy_but_reports_any_other_failure() {
    let data = tempfile::tempdir().unwrap();
    let target = data.path().join("companion");
    std::fs::create_dir_all(&target).unwrap();
    assert!(staging::confirm(&target).is_ok(), "no last copy to clear");
    std::fs::write(data.path().join("plain-file"), b"x").unwrap();
    let unreadable = data.path().join("plain-file").join("companion");
    let problem = staging::confirm(&unreadable).expect_err("ENOTDIR isn't NotFound");
    assert!(problem.contains(staging::CONFIRM_FAILED), "{problem}");
}
