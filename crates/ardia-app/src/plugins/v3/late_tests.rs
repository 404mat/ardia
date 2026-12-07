use std::collections::{BTreeSet, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_state::{Action, TabId};
use ardia_ui::plugins::disclosure::AccessToggle;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tungstenite::Message;
use tungstenite::client::IntoClientRequest as _;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};

use super::bridge::{Bridge, MAX_CLIENTS, MAX_WAITING, READ_WAIT, handshake, handshake_refusal};
use super::cleanup_tests::{PLUGIN, Quiet, owned, plugin};
use super::defer_tests::put_script;
use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::extensions::{self, ExtensionHost, Wanted};
use super::manager::{Manager, ManagerConfig};
use super::pillars_tests::{FakeEngine, fake_id};
use super::staging::{self, Journal};

pub const WAIT: Duration = Duration::from_secs(20);

struct Unlisted {
    engine: Arc<FakeEngine>,
    fail_list: AtomicBool,
}

impl ExtensionHost for Unlisted {
    fn profiles(&self) -> Vec<String> {
        self.engine.profiles()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        if service == extensions::LIST && self.fail_list.load(Ordering::Acquire) {
            return Err("the engine is restarting".into());
        }
        self.engine.call(profile, service, args)
    }
}

fn count(engine: &FakeEngine, wanted: &str) -> usize {
    engine
        .calls
        .lock()
        .iter()
        .filter(|(_, service)| service == wanted)
        .count()
}

#[test]
fn cleanup_that_cannot_list_keeps_the_record_and_never_uninstalls_blind() {
    let data = tempfile::tempdir().unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let id = fake_id("listed later");
    let staged = staging::staged_dir(data.path(), "p", "companion").unwrap();
    engine.installed.lock().insert(
        "Default".into(),
        vec![(id.clone(), staged.display().to_string())],
    );
    let journal = Mutex::new(Journal::in_memory());
    journal
        .lock()
        .record(owned("p", "companion", "Default", &id))
        .unwrap();
    let host = Unlisted {
        engine: Arc::clone(&engine),
        fail_list: AtomicBool::new(true),
    };
    let blind = extensions::remove_all(&host, &journal, data.path(), "p");
    assert_eq!(count(&engine, extensions::UNINSTALL), 0);
    assert!(
        blind
            .problems
            .iter()
            .any(|problem| problem.contains(extensions::UNLISTED)),
        "{:?}",
        blind.problems
    );
    assert_eq!(
        journal.lock().of("p").len(),
        1,
        "the record waits for a list"
    );

    host.fail_list.store(false, Ordering::Release);
    let listed = extensions::remove_all(&host, &journal, data.path(), "p");
    assert!(listed.problems.is_empty(), "{:?}", listed.problems);
    assert_eq!(listed.removed.len(), 1);
    assert!(engine.ids("Default").is_empty());
    assert!(!journal.lock().holds("p"));
}

#[test]
fn a_packed_replacement_without_a_path_is_never_reloaded_or_uninstalled() {
    let data = tempfile::tempdir().unwrap();
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(
        target.join("manifest.json"),
        r#"{"manifest_version":3,"name":"E","version":"1"}"#,
    )
    .unwrap();
    let wanted = Wanted {
        name: "companion".into(),
        digest: "new".into(),
        path: target,
        crx: false,
    };
    let id = fake_id("now packed");
    let engine = FakeEngine::with_profiles(&["Default"]);
    engine
        .installed
        .lock()
        .insert("Default".into(), vec![(id.clone(), String::new())]);
    let journal = Mutex::new(Journal::in_memory());
    let claim = || {
        journal
            .lock()
            .record(owned("p", "companion", "Default", &id))
            .unwrap()
    };
    claim();
    let keep = BTreeSet::new();
    let refreshed = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        std::slice::from_ref(&wanted),
        &keep,
    );
    assert_eq!(count(&engine, extensions::RELOAD), 0);
    assert!(
        refreshed
            .problems
            .iter()
            .any(|problem| problem.contains(extensions::ALREADY_HAD))
    );
    assert!(journal.lock().of("p").is_empty(), "the claim is dropped");

    claim();
    let dropped = extensions::sync(engine.as_ref(), &journal, data.path(), "p", &[], &keep);
    assert!(dropped.removed.is_empty());
    claim();
    extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
    assert_eq!(count(&engine, extensions::UNINSTALL), 0);
    assert_eq!(engine.ids("Default"), vec![id]);
    assert!(journal.lock().of("p").is_empty());
}

pub type Held = (String, String, Value, Done);

pub struct SlowEngine {
    pub engine: Arc<FakeEngine>,
    pub held: Mutex<Vec<Held>>,
}

impl SlowEngine {
    pub fn release(&self) -> usize {
        let held: Vec<Held> = std::mem::take(&mut *self.held.lock());
        let released = held.len();
        for (profile, service, args, done) in held {
            done(self.engine.answer(&profile, &service, &args));
        }
        released
    }
}

impl V3Env for SlowEngine {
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
        if service == extensions::INSTALL || service == extensions::INSTALL_CRX {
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

pub fn slow_manager(data: &Path, config: &Path) -> (Arc<Manager>, Arc<SlowEngine>) {
    let env = Arc::new(SlowEngine {
        engine: FakeEngine::with_profiles(&["Default"]),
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
    (manager, env)
}

pub fn start_waiting_install(data: &Path, manager: &Arc<Manager>, env: &SlowEngine) {
    plugin(data, json!({}));
    manager.discover();
    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, true),
        Ok(true)
    );
    manager.enable(PLUGIN).expect("it starts");
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(env.held.lock().len(), 1, "the engine is still installing");
    assert_eq!(env.engine.total(), 0);
    let journal = Journal::load(data);
    assert_eq!(
        journal.pending_of(PLUGIN).len(),
        1,
        "the attempt stays tracked"
    );
    assert!(journal.of(PLUGIN).is_empty());
}

pub fn settle_until(manager: &Manager, what: &str, done: impl Fn() -> bool) {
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

#[test]
fn an_install_that_answers_after_the_wait_is_adopted_while_the_plugin_runs() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (manager, env) = slow_manager(data.path(), config.path());
    start_waiting_install(data.path(), &manager, &env);
    assert_eq!(env.release(), 1);
    settle_until(&manager, "the late install is adopted", || {
        let journal = Journal::load(data.path());
        journal.of(PLUGIN).len() == 1 && journal.pending_of(PLUGIN).is_empty()
    });
    let journal = Journal::load(data.path());
    assert_eq!(
        env.engine.ids("Default"),
        vec![journal.of(PLUGIN)[0].id.clone()]
    );
    assert_eq!(count(&env.engine, extensions::UNINSTALL), 0);
    manager.shutdown();
}

#[test]
fn a_late_install_after_the_last_script_went_is_uninstalled_by_the_running_plugin() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (manager, env) = slow_manager(data.path(), config.path());
    let dir = data.path().join("Plugins").join(PLUGIN);
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = json!({
        "manifest": 3, "id": PLUGIN, "name": "Scripts Only", "main": "main.ts",
        "capabilities": { "scripts": ["https://example.com/*"] },
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("main.ts"), "export {};\n").unwrap();
    manager.discover();
    assert_eq!(
        manager.set_grant(PLUGIN, AccessToggle::Enabled, true),
        Ok(true)
    );
    manager.enable(PLUGIN).expect("it starts");
    let pillars = manager.pillars(PLUGIN).expect("pillars run");
    put_script(&pillars, "first()");
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(env.held.lock().len(), 1, "the engine is still installing");
    assert_eq!(Journal::load(data.path()).pending_of(PLUGIN).len(), 1);

    assert!(pillars.scripts.lock().remove_script("page"));
    pillars.scripts_changed();
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(env.release(), 1);
    settle_until(&manager, "the orphaned install is removed", || {
        env.engine.total() == 0 && !Journal::load(data.path()).holds(PLUGIN)
    });
    assert_eq!(count(&env.engine, extensions::INSTALL), 1);
    assert_eq!(count(&env.engine, extensions::UNINSTALL), 1);
    assert!(
        manager.pillars(PLUGIN).is_some(),
        "the plugin keeps running"
    );
    manager.shutdown();
}

#[test]
fn an_install_that_answers_after_the_plugin_stopped_is_removed_at_once() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let (manager, env) = slow_manager(data.path(), config.path());
    start_waiting_install(data.path(), &manager, &env);
    assert!(manager.disable(PLUGIN));
    assert!(manager.settle_extensions(WAIT));
    assert!(
        Journal::load(data.path()).holds(PLUGIN),
        "the record outlives the stop while the engine still works"
    );

    assert_eq!(env.release(), 1);
    settle_until(&manager, "the late install is removed", || {
        env.engine.total() == 0 && !Journal::load(data.path()).holds(PLUGIN)
    });
    assert_eq!(count(&env.engine, extensions::INSTALL), 1);
    assert_eq!(count(&env.engine, extensions::UNINSTALL), 1);
    manager.shutdown();
}

struct Trickle {
    chunks: VecDeque<std::io::Result<Vec<u8>>>,
    written: Vec<u8>,
}

impl Read for Trickle {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.chunks.pop_front() {
            Some(Ok(bytes)) => {
                buf[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
            Some(Err(error)) => Err(error),
            None => Err(ErrorKind::TimedOut.into()),
        }
    }
}

impl Write for Trickle {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.written.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

const UPGRADE: &str = "GET / HTTP/1.1\r\nHost: 127.0.0.1:4242\r\nOrigin: chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";

#[test]
#[allow(clippy::result_large_err)]
fn a_handshake_read_that_times_out_waits_instead_of_failing() {
    let (head, tail) = UPGRADE.split_at(UPGRADE.len() / 2);
    let stream = Trickle {
        chunks: VecDeque::from([
            Ok(head.as_bytes().to_vec()),
            Err(ErrorKind::TimedOut.into()),
            Err(ErrorKind::TimedOut.into()),
            Ok(tail.as_bytes().to_vec()),
        ]),
        written: Vec::new(),
    };
    let check = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        assert_eq!(handshake_refusal(request, 4242), None);
        Ok(response)
    };
    let socket = handshake(stream, check, || true).expect("a slow handshake still completes");
    let written = String::from_utf8_lossy(&socket.get_ref().0.written).into_owned();
    assert!(written.starts_with("HTTP/1.1 101"), "{written}");
}

fn dial(port: u16) -> tungstenite::WebSocket<TcpStream> {
    let mut request = format!("ws://127.0.0.1:{port}/")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "origin",
        format!("chrome-extension://{}", "a".repeat(32))
            .parse()
            .unwrap(),
    );
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    tungstenite::client::client_with_config(request, stream, None)
        .map(|(socket, _)| socket)
        .unwrap()
}

fn ready(socket: &mut tungstenite::WebSocket<TcpStream>, token: &str) -> bool {
    let auth = json!({ "type": "auth", "token": token, "pluginId": "p" });
    if socket.send(Message::text(auth.to_string())).is_err() {
        return false;
    }
    loop {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let frame: Value = serde_json::from_str(text.as_str()).unwrap_or_default();
                return frame["type"] == "ready";
            }
            Ok(Message::Close(_)) | Err(_) => return false,
            Ok(_) => {}
        }
    }
}

#[test]
fn a_handshake_split_past_the_read_wait_still_connects() {
    let bridge = Bridge::start("p", Arc::new(|_| {})).unwrap();
    let config = bridge.config();
    let mut stream = TcpStream::connect(("127.0.0.1", config.port)).unwrap();
    let upgrade = UPGRADE.replace("4242", &config.port.to_string());
    let (head, tail) = upgrade.split_at(upgrade.len() / 2);
    stream.write_all(head.as_bytes()).unwrap();
    std::thread::sleep(READ_WAIT * 3);
    stream.write_all(tail.as_bytes()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut answer = [0u8; 12];
    stream.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"HTTP/1.1 101");
    assert!(bridge.close());
}

#[test]
fn silent_connections_never_keep_a_secret_holder_out() {
    let bridge = Bridge::start("p", Arc::new(|_| {})).unwrap();
    let config = bridge.config();
    let mut silent: Vec<TcpStream> = (0..MAX_WAITING + 4)
        .map(|_| TcpStream::connect(("127.0.0.1", config.port)).unwrap())
        .collect();
    let mut handshaken: Vec<_> = (0..MAX_CLIENTS * 2).map(|_| dial(config.port)).collect();
    let mut trusted = dial(config.port);
    assert!(
        ready(&mut trusted, &config.token),
        "the real extension connects"
    );
    let mut more: Vec<_> = (1..MAX_CLIENTS).map(|_| dial(config.port)).collect();
    assert!(more.iter_mut().all(|socket| ready(socket, &config.token)));
    let mut extra = dial(config.port);
    assert!(
        !ready(&mut extra, &config.token),
        "authenticated clients still stop at the cap"
    );
    assert_eq!(bridge.clients().len(), MAX_CLIENTS);
    silent.clear();
    handshaken.clear();
    assert!(bridge.close());
    assert_eq!(bridge.live_threads(), 0);
}
