#![cfg(target_os = "macos")]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ardia_app::control_ops::offscreen::CLOSE_AFTER;
use ardia_app::control_scope::{ControlScope, Entered};
use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::mock::MockCall;
use ardia_engine::{
    BrowserEngine, EngineError, EngineEvent, EventBus, MockBrowserEngine, ServiceEvent,
};
use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, BrowserStore, TabId, WindowId};
use serde_json::{Value, json};

struct Running {
    engine: Arc<MockBrowserEngine>,
    app: Arc<AppCoordinator>,
    path: std::path::PathBuf,
    paused: Pause,
    server: Option<ardia_app::ipc::socket::ControlServer>,
    _dir: tempfile::TempDir,
    _scope: Entered,
}

#[derive(Clone, Default)]
struct Pause {
    asked: Arc<AtomicBool>,
    holding: Arc<AtomicBool>,
}

impl Pause {
    fn during<R>(&self, run: impl FnOnce() -> R) -> R {
        self.asked.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.holding.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the pump never paused");
            std::thread::yield_now();
        }
        let out = run();
        self.asked.store(false, Ordering::SeqCst);
        while self.holding.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the pump never resumed");
            std::thread::yield_now();
        }
        out
    }
}

fn pump(app: &AppCoordinator) {
    for _ in 0..12 {
        if app.pump().rounds == 0 {
            break;
        }
    }
}

fn running() -> Running {
    running_on(MockBrowserEngine::started())
}

fn running_on(engine: MockBrowserEngine) -> Running {
    let scope = ControlScope::isolated();
    let store = Arc::new(BrowserStore::in_memory(
        BrowserState::from_session(
            SessionData::fresh(LoadOptions::default()),
            1_795_000_000_000,
        ),
        IdGen::with_launch("sm"),
    ));
    let engine = Arc::new(engine);
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
    app.start();
    pump(&app);
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("cliControl", true),
        from_sync: false,
    })
    .unwrap();
    pump(&app);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ArdiaControl.sock");
    let server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &app).unwrap();
    Running {
        engine,
        app,
        path,
        paused: Pause::default(),
        server: Some(server),
        _dir: dir,
        _scope: scope,
    }
}

impl Running {
    fn main_window(&self) -> WindowId {
        let state = self.app.store().snapshot();
        state
            .window_order
            .iter()
            .find(|id| {
                state
                    .window(id.as_str())
                    .is_some_and(|w| w.kind == WindowKind::Main)
            })
            .cloned()
            .expect("a main window")
    }

    fn open(&self, window: &WindowId, url: &str) -> TabId {
        let outcome = self
            .app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            })
            .unwrap();
        pump(&self.app);
        outcome.tab.unwrap()
    }

    fn talk<R: Send + 'static>(&self, script: impl FnOnce(&mut Client) -> R + Send + 'static) -> R {
        let path = self.path.clone();
        let client = std::thread::spawn(move || script(&mut Client::connect(&path)));
        let deadline = Instant::now() + Duration::from_secs(30);
        while !client.is_finished() && Instant::now() < deadline {
            let hold = self.paused.asked.load(Ordering::SeqCst);
            self.paused.holding.store(hold, Ordering::SeqCst);
            if hold {
                std::thread::yield_now();
                continue;
            }
            pump(&self.app);
            self.app.poll_parked();
            std::thread::sleep(Duration::from_millis(2));
        }
        client.join().unwrap()
    }
}

struct Client {
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    id: u64,
    events: Vec<Value>,
}

impl Client {
    fn connect(path: &std::path::Path) -> Self {
        let stream = UnixStream::connect(path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let writer = stream.try_clone().unwrap();
        Client {
            writer,
            reader: BufReader::new(stream),
            id: 0,
            events: Vec::new(),
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let line = json!({ "id": self.id, "method": method, "params": params }).to_string();
        writeln!(self.writer, "{line}").unwrap();
        loop {
            let mut reply = String::new();
            self.reader.read_line(&mut reply).unwrap();
            let parsed: Value = serde_json::from_str(&reply).unwrap();
            if parsed.get("event").is_some() {
                self.events.push(parsed);
                continue;
            }
            assert_eq!(parsed["id"], self.id, "{parsed}");
            return parsed;
        }
    }

    fn send(&mut self, method: &str, params: Value) -> u64 {
        self.id += 1;
        let line = json!({ "id": self.id, "method": method, "params": params }).to_string();
        writeln!(self.writer, "{line}").unwrap();
        self.id
    }

    fn reply_to(&mut self, id: u64) -> Value {
        loop {
            let mut reply = String::new();
            self.reader.read_line(&mut reply).unwrap();
            let parsed: Value = serde_json::from_str(&reply).unwrap();
            if parsed.get("event").is_some() {
                self.events.push(parsed);
                continue;
            }
            assert_eq!(parsed["id"], id, "{parsed}");
            return parsed;
        }
    }

    fn next_event(&mut self) -> Value {
        if !self.events.is_empty() {
            return self.events.remove(0);
        }
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
}

fn error(reply: &Value) -> (String, String) {
    (
        reply["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        reply["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    )
}

#[test]
fn windows_methods_answer_like_the_old_socket() {
    let r = running();
    let first = r.main_window();
    let tab = r.open(&first, "https://one.example");
    let first_id = first.to_string();
    let replies = r.talk(move |c| {
        let mut out = Vec::new();
        out.push(c.call("windows.get", json!({ "window": first_id })));
        out.push(c.call(
            "windows.create",
            json!({ "layout": "top", "url": "https://two.example" }),
        ));
        let made = out[1]["result"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        out.push(c.call(
            "windows.setLayout",
            json!({ "window": made, "tabsShown": false }),
        ));
        out.push(c.call("windows.setLayout", json!({ "window": made })));
        out.push(c.call("windows.get", json!({ "window": "nope" })));
        out.push(c.call("windows.get", json!({ "window": 5 })));
        out.push(c.call("windows.get", json!({ "window": first_id, "extra": true })));
        out.push(c.call("windows.create", json!({ "url": "javascript:alert(1)" })));
        out.push(c.call("windows.merge", json!({ "window": first_id })));
        out.push(c.call("windows.focus", json!({ "window": first_id })));
        out.push(c.call(
            "windows.switchProfile",
            json!({ "window": first_id, "profile": "nobody" }),
        ));
        out.push(c.call("littleArdia.toMain", json!({ "window": first_id })));
        out.push(c.call("windows.geometry", json!({ "window": first_id })));
        out.push(c.call("methods", json!({})));
        out
    });
    let row = &replies[0]["result"];
    assert_eq!(row["id"], json!(first.as_str()), "{}", replies[0]);
    assert_eq!(row["kind"], "normal");
    assert_eq!(row["layout"], "sidebar");
    assert_eq!(row["tabsShown"], true);
    assert!(row["tabs"].as_u64().unwrap() >= 1);
    let made = &replies[1]["result"];
    assert_eq!(made["layout"], "top", "{}", replies[1]);
    assert_eq!(made["kind"], "normal");
    assert_eq!(replies[2]["result"]["tabsShown"], false, "{}", replies[2]);
    assert_eq!(
        error(&replies[3]),
        (
            "bad_request".into(),
            "windows.setLayout needs layout or tabsShown.".into()
        )
    );
    assert_eq!(
        error(&replies[4]),
        (
            "no_window".into(),
            "There's no window nope the ardia command can use.".into()
        )
    );
    assert_eq!(
        error(&replies[5]),
        (
            "bad_request".into(),
            "windows.get: window must be a string.".into()
        )
    );
    assert_eq!(
        error(&replies[6]),
        (
            "bad_request".into(),
            "windows.get: This method takes no extra (it takes window).".into()
        )
    );
    assert_eq!(error(&replies[7]).0, "refused", "{}", replies[7]);
    let merged = &replies[8]["result"];
    assert_eq!(merged["id"], json!(first.as_str()));
    let state = r.app.store().snapshot();
    assert_eq!(
        state
            .window_order
            .iter()
            .filter(|w| state
                .window(w.as_str())
                .is_some_and(|w| w.kind == WindowKind::Main && !w.tab_ids.is_empty()))
            .count(),
        1,
        "merge moves every other window's tabs in"
    );
    assert!(
        state
            .tab(tab.as_str())
            .is_some_and(|t| t.window_id == first)
    );
    assert_eq!(replies[9]["result"]["ok"], true);
    assert_eq!(
        error(&replies[10]),
        ("no_window".into(), "There's no profile nobody.".into())
    );
    assert_eq!(
        error(&replies[11]).0,
        "no_window",
        "a main window isn't Little Ardia"
    );
    assert_eq!(
        error(&replies[12]),
        (
            "no_window".into(),
            format!("Window {first} isn't on screen.")
        ),
        "the mock has no native window"
    );
    let listed = replies[13]["result"].as_array().unwrap();
    for name in [
        "windows.get",
        "windows.close",
        "tabs.snapshot",
        "devtools.attach",
        "permissions.prompts",
    ] {
        assert!(
            listed.iter().any(|m| m["name"] == name),
            "methods lists {name}"
        );
    }
}

#[test]
fn a_window_closes_through_the_socket_and_little_ardia_opens_and_moves() {
    let r = running();
    let first = r.main_window();
    let replies = r.talk(move |c| {
        let made = c.call("windows.create", json!({}));
        let id = made["result"]["id"].as_str().unwrap_or_default().to_owned();
        let closed = c.call("windows.close", json!({ "window": id }));
        let little = c.call(
            "littleArdia.open",
            json!({ "url": "https://little.example" }),
        );
        let little_id = little["result"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let moved = c.call("littleArdia.toMain", json!({ "window": little_id }));
        let refused = c.call("littleArdia.close", json!({ "window": id }));
        vec![made, closed, little, moved, refused]
    });
    let made = replies[0]["result"]["id"].as_str().unwrap().to_owned();
    assert_eq!(replies[1]["result"]["ok"], true, "{}", replies[1]);
    assert!(r.app.store().snapshot().window(&made).is_none());
    assert_eq!(replies[2]["result"]["kind"], "little", "{}", replies[2]);
    let moved = &replies[3]["result"];
    assert!(moved["tab"].is_string(), "{}", replies[3]);
    let state = r.app.store().snapshot();
    let landed = moved["window"].as_str().unwrap();
    assert_eq!(state.window(landed).map(|w| w.kind), Some(WindowKind::Main));
    assert_eq!(error(&replies[4]).0, "no_window");
    let _ = first;
}

#[test]
fn tab_engine_methods_forward_to_the_engine_with_the_old_arguments() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://page.example");
    r.engine.set_service_handler("ac_cli_snapshot", |_, args| {
        Ok(json!({ "generation": 1, "refs": [], "echo": args }))
    });
    r.engine.set_service_handler("ac_cli_click", |_, _| {
        Ok(json!({ "clicked": true, "point": [1, 2] }))
    });
    r.engine.set_service_handler("ac_tab_diagnostics", |_, _| {
        Ok(json!({
            "nextSeq": 4,
            "clearedBefore": 1,
            "capacity": { "console": 500, "network": 500 },
            "console": [
                { "seq": 1, "time": 5, "level": "error", "message": "Uncaught TypeError: x", "source": "https://page.example/a.js?k=1", "line": 3, "frame": "main" },
                { "seq": 2, "time": 6, "level": "info", "message": "password=hunter2", "source": "", "line": 0, "frame": "sub" }
            ],
            "network": [
                { "seq": 3, "time": 7, "method": "GET", "url": "https://u:p@api.example/v1?token=abc", "status": 500, "type": "fetch", "frame": "main", "failed": true }
            ]
        }))
    });
    r.engine.set_service_handler("ac_tab_input", |_, args| {
        if args.get("prime") == Some(&Value::Bool(true)) {
            Ok(json!({ "painted": true, "token": 9 }))
        } else {
            Ok(json!({ "acked": true, "viewport": { "width": 800, "height": 600 }, "echo": args }))
        }
    });
    let tab_id = tab.to_string();
    let replies = r.talk(move |c| {
        vec![
            c.call("tabs.snapshot", json!({ "tab": tab_id, "maxRefs": 10, "interactiveOnly": true })),
            c.call("tabs.snapshot", json!({ "tab": tab_id, "maxRefs": 0 })),
            c.call("tabs.click", json!({ "tab": tab_id, "ref": "e1", "x": 1 })),
            c.call("tabs.click", json!({ "tab": tab_id, "x": 1 })),
            c.call("tabs.click", json!({ "tab": tab_id, "ref": "e12", "button": "left" })),
            c.call("tabs.diagnostics", json!({ "tab": tab_id })),
            c.call("tabs.diagnostics", json!({ "tab": tab_id, "onlyErrors": true, "kind": "console" })),
            c.call("tabs.input", json!({ "tab": tab_id, "action": "click", "x": 3, "y": 4, "button": "right" })),
            c.call("tabs.input", json!({ "tab": tab_id, "action": "key", "key": "Enter", "x": 1 })),
            c.call("tabs.input", json!({ "tab": tab_id, "action": "click", "x": 3, "y": 4, "modifiers": ["meta", "shift"] })),
            c.call("tabs.snapshot", json!({ "tab": "missing" })),
            c.call("tabs.screenshot", json!({ "tab": tab_id, "clip": { "x": 0, "y": 0, "width": 0, "height": 5 } })),
        ]
    });
    let shot = &replies[0]["result"];
    assert_eq!(shot["tab"], json!(tab.as_str()), "{}", replies[0]);
    assert_eq!(shot["echo"]["maxRefs"], 10);
    assert_eq!(shot["echo"]["interactiveOnly"], true);
    assert!(
        shot["echo"]["tab"].is_number(),
        "the engine gets its own tab id"
    );
    assert!(shot["echo"]["owner"].as_str().unwrap().starts_with('s'));
    assert_eq!(
        error(&replies[1]),
        (
            "bad_request".into(),
            "tabs.snapshot: maxRefs must be at least 1.".into()
        )
    );
    assert_eq!(
        error(&replies[2]),
        (
            "bad_request".into(),
            "Give a ref, or a point as x and y, not both.".into()
        )
    );
    assert_eq!(error(&replies[3]).0, "bad_request");
    assert_eq!(replies[4]["result"]["clicked"], true, "{}", replies[4]);
    let read = &replies[5]["result"];
    assert_eq!(read["nextSeq"], 4, "{}", replies[5]);
    assert_eq!(read["console"][0]["kind"], "exception");
    assert_eq!(read["console"][0]["source"], "https://page.example/a.js");
    assert_eq!(read["console"][1]["message"], "password=[redacted]");
    assert_eq!(read["network"][0]["url"], "https://api.example/v1");
    assert_eq!(read["network"][0]["failed"], true);
    assert_eq!(read["dropped"], 0);
    let errors = &replies[6]["result"];
    assert_eq!(errors["console"].as_array().unwrap().len(), 1);
    assert_eq!(errors["network"].as_array().unwrap().len(), 0);
    assert_eq!(
        error(&replies[7]),
        (
            "bad_request".into(),
            "tabs.input: button must be one of: left, middle.".into()
        )
    );
    assert_eq!(
        error(&replies[8]),
        (
            "bad_request".into(),
            "key takes key, code, modifiers, not x.".into()
        )
    );
    let typed = &replies[9]["result"];
    assert_eq!(typed["acked"], true, "{}", replies[9]);
    assert_eq!(typed["viewport"]["width"], 800);
    let input_calls: Vec<Value> = r
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Service { name, args, .. } if name == "ac_tab_input" => Some(args),
            _ => None,
        })
        .collect();
    assert_eq!(input_calls.len(), 2, "primed once, then sent");
    assert_eq!(input_calls[1]["token"], 9);
    assert_eq!(input_calls[1]["modifiers"], json!(["shift", "meta"]));
    assert_eq!(
        error(&replies[10]),
        (
            "no_window".into(),
            "There's no tab missing the ardia command can use.".into()
        )
    );
    assert_eq!(
        error(&replies[11]),
        (
            "bad_request".into(),
            "tabs.screenshot: clip.width must be at least 1.".into()
        )
    );
}

#[test]
fn devtools_sessions_belong_to_their_connection_and_carry_events() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    r.engine
        .set_service_handler("ac_cli_devtools_open", |_, _| {
            Ok(json!({ "session": 31, "targetId": "TARGET" }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            Ok(json!({ "result": { "echo": args["method"] } }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    r.engine
        .set_service_handler("ac_cli_cancel", |_, _| Ok(json!({})));
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let replies = r.talk(move |c| {
        let attached = c.call("devtools.attach", json!({ "tab": tab_id }));
        let listed = c.call("devtools.sessions", json!({}));
        let sent = c.call("devtools.send", json!({ "session": 31, "method": "Runtime.evaluate", "params": { "expression": "1" } }));
        let bad = c.call("devtools.send", json!({ "session": 31, "method": "not a method" }));
        let batch = c.call("devtools.batch", json!({ "session": 31, "commands": [{ "method": "Page.enable" }, { "method": "DOM.enable", "params": {} }] }));
        let other = c.call("devtools.send", json!({ "session": 99, "method": "Page.enable" }));
        engine.emit(EngineEvent::Service(ServiceEvent {
            topic: "cliDevTools".into(),
            profile: None,
            off_the_record: false,
            payload: json!({ "session": 31, "method": "Page.loadEventFired", "params": { "timestamp": 1 } }),
        }));
        let event = c.next_event();
        let detached = c.call("devtools.detach", json!({ "session": 31 }));
        let after = c.call("devtools.sessions", json!({}));
        vec![attached, listed, sent, bad, batch, other, event, detached, after]
    });
    assert_eq!(
        replies[0]["result"],
        json!({ "session": 31, "targetId": "TARGET", "tab": tab.as_str() }),
        "{}",
        replies[0]
    );
    assert_eq!(
        replies[1]["result"],
        json!([{ "session": 31, "tab": tab.as_str(), "targetId": "TARGET" }])
    );
    assert_eq!(replies[2]["result"]["result"]["echo"], "Runtime.evaluate");
    assert_eq!(
        error(&replies[3]),
        (
            "bad_request".into(),
            "method must be a DevTools method name like Page.navigate.".into()
        )
    );
    assert_eq!(replies[4]["result"]["completed"], 2, "{}", replies[4]);
    assert_eq!(replies[4]["result"]["stopped"], false);
    assert_eq!(
        error(&replies[5]),
        (
            "no_window".into(),
            "There's no DevTools session 99 on this connection.".into()
        )
    );
    assert_eq!(replies[6]["event"], "devtools.event", "{}", replies[6]);
    assert_eq!(replies[6]["data"]["method"], "Page.loadEventFired");
    assert_eq!(replies[6]["data"]["session"], 31);
    assert_eq!(replies[7]["result"]["closed"], true);
    assert_eq!(replies[8]["result"], json!([]));
}

fn small_queue() -> MockBrowserEngine {
    let engine = MockBrowserEngine::with_bus(EventBus::with_capacity(32));
    engine.run_with_args(&[]).expect("the mock starts");
    engine
}

fn service(topic: &str, payload: Value) -> EngineEvent {
    EngineEvent::Service(ServiceEvent {
        topic: topic.into(),
        profile: None,
        off_the_record: false,
        payload,
    })
}

fn engine_said(problem: &str) -> EngineError {
    EngineError::Service {
        service: "ac_cli_devtools_send".into(),
        message: problem.into(),
    }
}

fn bury_behind_a_hard_overflow(engine: &MockBrowserEngine, page: ardia_engine::EngineTabId) {
    for _ in 0..160 {
        engine.emit(EngineEvent::Unresponsive { tab: page });
    }
    for n in 0..320 {
        engine.emit(EngineEvent::PageMessage {
            tab: page,
            message: ardia_engine::PageMessage {
                kind: "notification".into(),
                json: json!({ "id": format!("n{n}") }).to_string(),
                frame_id: "1:1".into(),
                main_frame: true,
                origin: Some("https://inspect.example".into()),
            },
        });
    }
}

fn numbered_sessions(engine: &MockBrowserEngine, first: i64) {
    let next = Arc::new(std::sync::atomic::AtomicI64::new(first));
    engine.set_service_handler("ac_cli_devtools_open", move |_, _| {
        Ok(json!({ "session": next.fetch_add(1, Ordering::SeqCst), "targetId": "TARGET" }))
    });
    engine.set_service_handler("ac_cli_cancel", |_, _| Ok(json!({})));
}

#[test]
fn a_devtools_session_the_engine_closes_while_its_event_queue_is_full_still_ends() {
    let r = running_on(small_queue());
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    numbered_sessions(&r.engine, 31);
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let paused = r.paused.clone();
    let (attached, detached, listed) = r.talk(move |c| {
        let attached = c.call("devtools.attach", json!({ "tab": tab_id }));
        paused.during(|| {
            for n in 0..64 {
                engine.emit(service("page.noise", json!({ "n": n })));
            }
            engine.emit(service(
                "cliDevTools",
                json!({ "session": 31, "closed": "tab-closed" }),
            ));
        });
        let detached = c.next_event();
        (attached, detached, c.call("devtools.sessions", json!({})))
    });
    assert_eq!(attached["result"]["session"], 31, "{attached}");
    assert_eq!(detached["event"], "devtools.detached", "{detached}");
    assert_eq!(
        detached["data"],
        json!({ "session": 31, "reason": "tab-closed" })
    );
    assert_eq!(listed["result"], json!([]), "{listed}");
}

#[test]
fn a_devtools_session_whose_close_was_lost_ends_once_the_engine_says_it_is_gone() {
    let r = running_on(small_queue());
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    let page = r.app.engine_tab(&tab).expect("a page");
    numbered_sessions(&r.engine, 41);
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            match (args["session"].as_i64(), args["method"].as_str()) {
                (Some(41), _) => Err(engine_said("no such DevTools session")),
                (_, Some("")) => Err(engine_said("bad method")),
                _ => Ok(json!({ "result": {} })),
            }
        });
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let paused = r.paused.clone();
    let (detached, listed, sent) = r.talk(move |c| {
        c.call("devtools.attach", json!({ "tab": tab_id }));
        c.call("devtools.attach", json!({ "tab": tab_id }));
        paused.during(|| {
            engine.emit(service(
                "cliDevTools",
                json!({ "session": 41, "closed": "tab-closed" }),
            ));
            bury_behind_a_hard_overflow(&engine, page);
        });
        let detached = c.next_event();
        let listed = c.call("devtools.sessions", json!({}));
        let sent = c.call(
            "devtools.send",
            json!({ "session": 42, "method": "Page.enable" }),
        );
        (detached, listed, sent)
    });
    assert_eq!(detached["event"], "devtools.detached", "{detached}");
    assert_eq!(detached["data"], json!({ "session": 41, "reason": "lost" }));
    assert_eq!(
        listed["result"],
        json!([{ "session": 42, "tab": tab.as_str(), "targetId": "TARGET" }]),
        "a session the engine still has stays: {listed}"
    );
    assert!(sent.get("error").is_none(), "{sent}");
}

#[test]
fn a_control_server_ending_elsewhere_leaves_this_ones_devtools_owner_alone() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    numbered_sessions(&r.engine, 31);
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, _| Ok(json!({ "result": {} })));
    let tab_id = tab.to_string();
    let (attached, sent) = r.talk(move |c| {
        let attached = c.call("devtools.attach", json!({ "tab": tab_id }));
        std::thread::spawn(|| drop(running())).join().unwrap();
        let sent = c.call(
            "devtools.send",
            json!({ "session": 31, "method": "Page.enable" }),
        );
        (attached, sent)
    });
    assert_eq!(attached["result"]["session"], 31, "{attached}");
    assert!(sent.get("error").is_none(), "{sent}");
    let owners: Vec<Value> = r
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Service { name, args, .. }
                if name == "ac_cli_devtools_open" || name == "ac_cli_devtools_send" =>
            {
                Some(args["owner"].clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(owners.len(), 2, "{owners:?}");
    assert_eq!(
        owners[0], owners[1],
        "another server's teardown changed the owner this connection's session was opened under"
    );
}

fn wait_for_call(engine: &MockBrowserEngine, wanted: impl Fn(&str, &Value) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !engine
        .calls()
        .iter()
        .any(|call| matches!(call, MockCall::Service { name, args, .. } if wanted(name, args)))
    {
        assert!(Instant::now() < deadline, "the engine never got the call");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn service_args(engine: &MockBrowserEngine, wanted: &str) -> Vec<Value> {
    engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Service { name, args, .. } if name == wanted => Some(args),
            _ => None,
        })
        .collect()
}

#[test]
fn a_devtools_session_the_engine_closes_before_its_attach_answers_is_never_listed() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    numbered_sessions(&r.engine, 51);
    r.engine.gate().hold_services(&["ac_cli_devtools_open"]);
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let path = r.path.clone();
    let (attached, listed) = r.talk(move |c| {
        let attaching = c.send("devtools.attach", json!({ "tab": tab_id }));
        let deadline = Instant::now() + Duration::from_secs(10);
        while engine.gate().held().is_empty() {
            assert!(
                Instant::now() < deadline,
                "the open never reached the engine"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        engine.emit(service(
            "cliDevTools",
            json!({ "session": 51, "closed": "tab-closed" }),
        ));
        Client::connect(&path).call("devtools.sessions", json!({}));
        engine.gate().stop_holding();
        engine.gate().release_all();
        let attached = c.reply_to(attaching);
        (attached, c.call("devtools.sessions", json!({})))
    });
    assert_eq!(
        error(&attached),
        (
            "failed".into(),
            format!("The DevTools session on tab {tab} ended as it opened.")
        ),
        "{attached}"
    );
    assert_eq!(listed["result"], json!([]), "{listed}");
}

#[test]
fn a_control_server_stopping_cancels_its_sessions_under_the_owner_they_were_opened_with() {
    let mut r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    numbered_sessions(&r.engine, 61);
    let path = r.path.clone();
    let tab_id = tab.to_string();
    let (opened, attached) = std::sync::mpsc::channel();
    let client = std::thread::spawn(move || {
        let mut client = Client::connect(&path);
        opened
            .send(client.call("devtools.attach", json!({ "tab": tab_id })))
            .unwrap();
        let mut rest = String::new();
        while client.reader.read_line(&mut rest).is_ok_and(|n| n > 0) {
            rest.clear();
        }
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let reply = loop {
        pump(&r.app);
        r.app.poll_parked();
        if let Ok(reply) = attached.try_recv() {
            break reply;
        }
        assert!(Instant::now() < deadline, "the attach never answered");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(reply["result"]["session"], 61, "{reply}");
    drop(r.server.take());
    client.join().unwrap();
    assert!(
        wait_pumping(
            &r,
            || !service_args(&r.engine, "ac_cli_cancel").is_empty(),
            Duration::from_secs(10)
        ),
        "the closed connection cancels its engine work"
    );
    let opened_as = service_args(&r.engine, "ac_cli_devtools_open")[0]["owner"].clone();
    let cancelled_as = service_args(&r.engine, "ac_cli_cancel")[0]["owner"].clone();
    assert_eq!(
        cancelled_as, opened_as,
        "the engine is told to end the sessions of the owner that opened them"
    );
}

#[test]
fn the_control_pill_catches_up_when_the_engine_dropped_its_last_status() {
    let engine = small_queue();
    engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let r = running_on(engine);
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    let page = r.app.engine_tab(&tab).expect("a page");
    let host: &dyn ardia_ui::UiHost = r.app.as_ref();
    control_status(&r, 1);
    assert_eq!(
        host.program_control_note().as_deref(),
        Some("Connected now: 1 session.")
    );
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 0 }),
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    assert!(
        wait_pumping(
            &r,
            || host.program_control_note().as_deref() == Some("On. Nothing is connected."),
            Duration::from_secs(5)
        ),
        "the pill still says {:?}",
        host.program_control_note()
    );
}

fn held_service(engine: &MockBrowserEngine, name: &str) -> Option<u64> {
    engine
        .gate()
        .held()
        .into_iter()
        .find(|held| held.kind.service_name() == Some(name))
        .map(|held| held.id)
}

#[test]
fn an_attach_that_outlives_its_control_server_never_lists_its_session() {
    let mut r = running_on(small_queue());
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    let page = r.app.engine_tab(&tab).expect("a page");
    numbered_sessions(&r.engine, 71);
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, _| {
            Err(engine_said("bad method"))
        });
    r.engine
        .gate()
        .hold_services(&["ac_cli_devtools_open", "ac_cli_devtools_send"]);
    let path = r.path.clone();
    let tab_id = tab.to_string();
    let client = std::thread::spawn(move || {
        let mut client = Client::connect(&path);
        client.send("devtools.attach", json!({ "tab": tab_id }));
        let mut rest = String::new();
        while client.reader.read_line(&mut rest).is_ok_and(|n| n > 0) {
            rest.clear();
        }
    });
    assert!(wait_pumping(
        &r,
        || held_service(&r.engine, "ac_cli_devtools_open").is_some(),
        Duration::from_secs(10)
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    pump(&r.app);
    pump(&r.app);
    let open = held_service(&r.engine, "ac_cli_devtools_open").expect("the open is held");
    r.engine.gate().release(open);
    assert!(
        wait_pumping(
            &r,
            || held_service(&r.engine, "ac_cli_devtools_send").is_some(),
            Duration::from_secs(10)
        ),
        "an attach that spans a lost batch asks the engine whether its session still exists"
    );
    drop(r.server.take());
    client.join().unwrap();
    r.engine.gate().stop_holding();
    r.engine.gate().release_all();
    assert!(wait_pumping(
        &r,
        || !service_args(&r.engine, "ac_cli_devtools_close").is_empty(),
        Duration::from_secs(10)
    ));
    assert_eq!(
        ardia_app::control_ops::devtools::live_sessions(),
        0,
        "a session that answered after its server stopped is closed, not listed"
    );
}

#[test]
fn an_inspection_session_whose_close_was_lost_is_opened_again_for_the_next_logpoint() {
    let r = running_on(small_queue());
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    let page = r.app.engine_tab(&tab).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    numbered_sessions(&r.engine, 77);
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            match (args["session"].as_i64(), args["method"].as_str()) {
                (Some(77), Some("")) => Err(engine_said("no such DevTools session")),
                (_, Some("")) => Err(engine_said("bad method")),
                (_, Some("Debugger.setBreakpointByUrl")) => {
                    Ok(json!({ "result": { "breakpointId": "bp" } }))
                }
                _ => Ok(json!({ "result": {} })),
            }
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let paused = r.paused.clone();
    let (first, second) = r.talk(move |c| {
        let logpoint = json!({ "tab": tab_id, "url": "https://inspect.example/app.js", "line": 1, "expression": "1" });
        let first = c.call("devtools.logpoint", logpoint.clone());
        paused.during(|| {
            engine.emit(service(
                "cliDevTools",
                json!({ "session": 77, "closed": "tab-closed" }),
            ));
            bury_behind_a_hard_overflow(&engine, page);
        });
        wait_for_call(&engine, |name, args| {
            name == "ac_cli_devtools_send" && args["session"] == 77 && args["method"] == ""
        });
        (first, c.call("devtools.logpoint", logpoint))
    });
    assert!(first.get("error").is_none(), "{first}");
    assert!(second.get("error").is_none(), "{second}");
    assert_eq!(
        service_args(&r.engine, "ac_cli_devtools_open").len(),
        2,
        "the logpoint opened a new inspection session instead of reusing the one the engine ended"
    );
}

#[test]
fn prompt_methods_list_nothing_and_refuse_unknown_prompts() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://prompt.example");
    let tab_id = tab.to_string();
    let replies = r.talk(move |c| {
        vec![
            c.call("permissions.prompts", json!({})),
            c.call("passwords.prompts", json!({})),
            c.call("autofill.prompts", json!({})),
            c.call(
                "permissions.respond",
                json!({ "id": "p1", "decision": "allow" }),
            ),
            c.call(
                "permissions.respond",
                json!({ "id": "p1", "decision": "maybe" }),
            ),
            c.call(
                "passwords.respond",
                json!({ "tab": tab_id, "id": "pw1", "decision": "save" }),
            ),
            c.call(
                "autofill.respond",
                json!({ "tab": tab_id, "id": 3, "decision": "accept" }),
            ),
            c.call(
                "autofill.respond",
                json!({ "tab": tab_id, "id": 0, "decision": "accept" }),
            ),
        ]
    });
    for reply in &replies[..3] {
        assert_eq!(reply["result"], json!([]), "{reply}");
    }
    assert_eq!(
        error(&replies[3]),
        (
            "no_window".into(),
            "There's no permission prompt p1 on screen; permissions.prompts lists them.".into()
        )
    );
    assert_eq!(
        error(&replies[4]),
        (
            "bad_request".into(),
            "permissions.respond: decision must be one of: allow, allowOnce, block, dismiss."
                .into()
        )
    );
    let closed =
        "The prompt closed or changed before Ardia could answer it; list the prompts again.";
    assert_eq!(error(&replies[5]), ("no_window".into(), closed.into()));
    assert_eq!(error(&replies[6]), ("no_window".into(), closed.into()));
    assert_eq!(
        error(&replies[7]),
        (
            "bad_request".into(),
            "autofill.respond: id must be at least 1.".into()
        )
    );
}

#[test]
fn hostile_params_never_reach_a_handler_unchecked() {
    let r = running();
    let names: Vec<&'static str> = vec![
        "windows.get",
        "windows.create",
        "windows.close",
        "windows.focus",
        "windows.setLayout",
        "windows.switchProfile",
        "windows.merge",
        "littleArdia.open",
        "littleArdia.close",
        "littleArdia.toMain",
        "windows.geometry",
        "windows.setFrame",
        "windows.setMaximized",
        "windows.setFullScreen",
        "tabs.snapshot",
        "tabs.waitSettled",
        "tabs.hitTest",
        "tabs.click",
        "tabs.screenshot",
        "tabs.diagnostics",
        "tabs.input",
        "devtools.attach",
        "devtools.send",
        "devtools.batch",
        "devtools.detach",
        "devtools.sessions",
        "permissions.prompts",
        "permissions.respond",
        "passwords.prompts",
        "passwords.respond",
        "autofill.prompts",
        "autofill.respond",
        "devtools.issues",
        "devtools.stackTrace",
        "devtools.causeChainFunction",
        "devtools.styles",
        "devtools.logpoint",
        "devtools.logpoints",
        "devtools.clearLogpoint",
        "devtools.perfTrace",
        "devtools.perfInsight",
        "offscreen",
    ];
    let hostile = vec![
        json!({ "window": { "toString": 1 } }),
        json!({ "tab": ["a"], "window": null }),
        json!({ "__proto__": { "x": 1 } }),
        json!({ "frame": [1e308, -1e308, 0, 0], "window": "w" }),
        json!({ "tab": "x".repeat(5000) }),
        json!({ "session": -1, "method": "A.b" }),
        json!({ "commands": [[], {}, null], "session": 1 }),
        json!({ "action": "text", "text": "\u{0}", "tab": "t" }),
        json!({ "url": "file:///etc/passwd\u{0}" }),
    ];
    let answers = r.talk(move |c| {
        let mut out = Vec::new();
        for name in &names {
            for params in &hostile {
                out.push((name.to_string(), c.call(name, params.clone())));
            }
        }
        out
    });
    for (name, reply) in answers {
        let code = reply["error"]["code"].as_str().unwrap_or("ok");
        assert!(
            ["bad_request", "no_window", "refused", "failed", "ok"].contains(&code),
            "{name}: {reply}"
        );
        assert_ne!(code, "unknown_method", "{name}");
    }
}

#[test]
fn devtools_inspect_methods_answer_through_the_socket() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": false, "shown": true }))
    });
    r.engine
        .set_service_handler("ac_cli_devtools_open", |_, _| {
            Ok(json!({ "session": 77, "targetId": "T" }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            Ok(match args["method"].as_str() {
                Some("DOM.getDocument") => json!({ "result": { "root": { "nodeId": 1 } } }),
                Some("DOM.querySelector") => json!({ "result": { "nodeId": 0 } }),
                _ => json!({ "result": {} }),
            })
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    let tab_id = tab.to_string();
    let replies = r.talk(move |c| {
        vec![
            c.call("devtools.stackTrace", json!({ "error": { "name": "TypeError", "message": "x", "stack": "TypeError: x\n    at f (https://a.test/app.js:1:2)" } })),
            c.call("devtools.stackTrace", json!({ "error": {} })),
            c.call("devtools.causeChainFunction", json!({})),
            c.call("devtools.issues", json!({ "issues": [{ "code": "QuirksModeIssue" }] })),
            c.call("devtools.issues", json!({ "tab": tab_id, "issues": [] })),
            c.call("devtools.issues", json!({ "tab": tab_id, "waitMs": 0 })),
            c.call("devtools.styles", json!({ "tab": tab_id, "selector": "  " })),
            c.call("devtools.styles", json!({ "tab": tab_id, "selector": "#missing" })),
            c.call("devtools.logpoint", json!({ "tab": tab_id, "url": "https://a.test/app.js", "line": 1, "expression": "1" })),
            c.call("devtools.logpoints", json!({})),
            c.call("devtools.clearLogpoint", json!({ "id": "lp999" })),
            c.call("devtools.perfInsight", json!({ "trace": [] })),
            c.call("devtools.perfInsight", json!({ "trace": [{ "name": "RunTask", "ph": "X", "ts": 1, "dur": 90000, "pid": 1, "tid": 1 }] })),
        ]
    });
    let chain = &replies[0]["result"]["chain"][0];
    assert_eq!(chain["name"], "TypeError", "{}", replies[0]);
    assert_eq!(chain["frames"][0]["line"], 1);
    assert_eq!(
        replies[0]["result"]["sourceMaps"]["failed"][0]["reason"],
        "no-map"
    );
    assert_eq!(error(&replies[1]).0, "bad_request");
    assert!(
        replies[2]["result"]["functionDeclaration"]
            .as_str()
            .unwrap()
            .starts_with("function(){")
    );
    assert_eq!(
        replies[3]["result"]["issues"][0]["kind"], "quirks-mode",
        "{}",
        replies[3]
    );
    assert_eq!(replies[3]["result"]["tab"], Value::Null);
    assert_eq!(
        error(&replies[4]),
        ("bad_request".into(), "Give tab or issues, not both.".into())
    );
    assert_eq!(replies[5]["result"]["issues"], json!([]), "{}", replies[5]);
    assert_eq!(replies[5]["result"]["tab"], json!(tab.as_str()));
    assert_eq!(
        error(&replies[6]),
        (
            "bad_request".into(),
            "selector must be a CSS selector of at most 1024 characters.".into()
        )
    );
    assert_eq!(
        error(&replies[7]),
        (
            "failed".into(),
            "Nothing on the page matches #missing.".into()
        ),
        "{}",
        replies[7]
    );
    assert_eq!(
        error(&replies[8]),
        (
            "refused".into(),
            "Logpoints go only on a tab the ardia command opened.".into()
        )
    );
    assert_eq!(replies[9]["result"], json!([]));
    assert_eq!(
        error(&replies[10]),
        (
            "bad_request".into(),
            "There's no logpoint lp999 on this connection.".into()
        )
    );
    assert_eq!(error(&replies[11]).0, "bad_request");
    let analysed = &replies[12]["result"];
    assert_eq!(analysed["counts"]["longTasks"], 1, "{}", replies[12]);
    assert!(analysed["rating"].is_string());
    let disabled = r
        .engine
        .calls()
        .into_iter()
        .filter(|call| matches!(call, MockCall::Service { name, args, .. } if name == "ac_cli_devtools_send" && args["method"] == "CSS.disable"))
        .count();
    assert!(disabled >= 1, "the styles session turns CSS back off");
}

fn open_background(r: &Running, window: &WindowId, url: &str) -> TabId {
    let outcome = r
        .app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.into()),
                background: true,
                ..NewTab::default()
            },
        })
        .unwrap();
    pump(&r.app);
    outcome.tab.unwrap()
}

fn closes_of(engine: &MockBrowserEngine, tab: ardia_engine::EngineTabId) -> usize {
    engine
        .calls()
        .into_iter()
        .filter(|call| {
            matches!(call, MockCall::Tab(closed, ardia_engine::TabCommand::Close | ardia_engine::TabCommand::CloseNow) if *closed == tab)
        })
        .count()
}

#[test]
fn offscreen_takes_a_hidden_tab_the_command_opened_out_of_the_window_without_closing_its_page() {
    let r = running();
    let window = r.main_window();
    let shown = r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r
        .app
        .engine_tab(&hidden)
        .expect("the hidden tab has a page");
    let closed_before = r.app.store().snapshot().closed.tabs.len();
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"], json!({ "ok": true }), "{reply}");
    let state = r.app.store().snapshot();
    assert!(state.tab(hidden.as_str()).is_none());
    assert!(
        state
            .window(window.as_str())
            .is_some_and(|w| !w.tab_ids.contains(&hidden))
    );
    assert_eq!(
        state.closed.tabs.len(),
        closed_before,
        "no recently-closed entry"
    );
    assert_eq!(
        state.active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(shown)
    );
    assert!(
        r.app.engine_tab(&hidden).is_none(),
        "the app let go of the page"
    );
    assert!(
        r.engine.live_tabs().contains(&page),
        "the page stays open off-screen"
    );
    assert_eq!(closes_of(&r.engine, page), 0);
    let marked: Vec<_> = r
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Window(w, ardia_engine::WindowCommand::SetInternal { on: true }) => Some(w),
            MockCall::Window(w, ardia_engine::WindowCommand::SetAutomation { on: true }) => Some(w),
            _ => None,
        })
        .collect();
    assert_eq!(
        marked.len(),
        2,
        "the off-screen window is internal and for automation"
    );
    assert_eq!(marked[0], marked[1]);
}

#[test]
fn offscreen_refuses_like_the_old_app() {
    let r = running();
    let window = r.main_window();
    let shown = r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let owned = std::sync::Arc::new(std::sync::Mutex::new(
        json!({ "owned": true, "shown": false }),
    ));
    let answer = owned.clone();
    r.engine
        .set_service_handler("ac_cli_owns_tab", move |_, _| {
            Ok(answer.lock().unwrap().clone())
        });
    let (shown_id, hidden_id) = (shown.to_string(), hidden.to_string());
    let replies = r.talk(move |c| {
        let mut out = vec![c.call("offscreen", json!({ "tab": shown_id }))];
        *owned.lock().unwrap() = json!({ "owned": false, "shown": false });
        out.push(c.call("offscreen", json!({ "tab": hidden_id })));
        *owned.lock().unwrap() = json!({ "owned": true, "shown": true });
        out.push(c.call("offscreen", json!({ "tab": hidden_id })));
        out.push(c.call("offscreen", json!({ "tab": "tab-nope" })));
        out.push(c.call("offscreen", json!({ "tab": hidden_id, "window": "w" })));
        out
    });
    assert_eq!(
        error(&replies[0]),
        (
            "refused".into(),
            "That tab is shown in a window, so it can't go off-screen.".into()
        )
    );
    assert_eq!(
        error(&replies[1]),
        (
            "refused".into(),
            "The ardia command didn't open that tab.".into()
        )
    );
    assert_eq!(
        error(&replies[2]),
        (
            "refused".into(),
            "That tab has been shown in a window, so it can't go off-screen.".into()
        )
    );
    assert_eq!(
        error(&replies[3]),
        (
            "no_window".into(),
            "There's no such tab the ardia command can use.".into()
        )
    );
    assert_eq!(
        error(&replies[4]),
        (
            "bad_request".into(),
            "offscreen: This method takes no window (it takes tab).".into()
        )
    );
    assert!(r.app.store().snapshot().tab(hidden.as_str()).is_some());
}

fn control_status(r: &Running, connections: u64) {
    r.engine.emit(EngineEvent::Service(ServiceEvent {
        topic: "cliControl".into(),
        profile: None,
        off_the_record: false,
        payload: json!({ "state": "on", "connections": connections }),
    }));
    pump(&r.app);
}

fn wait_pumping(r: &Running, done: impl Fn() -> bool, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        pump(&r.app);
        r.app.poll_parked();
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

#[test]
fn off_screen_tabs_close_5_s_after_the_last_devtools_connection_unless_one_comes_back() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    let live = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let status = live.clone();
    r.engine.set_service_handler("ac_cli_control", move |_, _| {
        Ok(json!({ "state": "on", "connections": status.load(std::sync::atomic::Ordering::SeqCst) }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    control_status(&r, 1);
    control_status(&r, 0);
    live.store(1, std::sync::atomic::Ordering::SeqCst);
    let early = wait_pumping(
        &r,
        || closes_of(&r.engine, page) > 0,
        Duration::from_millis(6500),
    );
    assert!(
        !early,
        "a connection the engine still counts keeps the off-screen tab"
    );
    live.store(0, std::sync::atomic::Ordering::SeqCst);
    control_status(&r, 1);
    control_status(&r, 0);
    assert!(
        !wait_pumping(
            &r,
            || closes_of(&r.engine, page) > 0,
            Duration::from_millis(3000)
        ),
        "nothing closes before 5 s"
    );
    assert!(
        wait_pumping(
            &r,
            || closes_of(&r.engine, page) > 0,
            Duration::from_millis(4500)
        ),
        "with no connection left, the off-screen tab closes"
    );
}

#[test]
fn off_screen_tabs_still_close_when_the_last_disconnect_was_lost() {
    let r = running_on(small_queue());
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    r.engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    control_status(&r, 1);
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 0 }),
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    assert!(
        wait_pumping(
            &r,
            || closes_of(&r.engine, page) > 0,
            CLOSE_AFTER + Duration::from_secs(4)
        ),
        "the off-screen tab closes although the engine's last disconnect never reached the app"
    );
}

#[test]
fn off_screen_tabs_close_when_a_whole_connection_was_lost() {
    let engine = small_queue();
    engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let r = running_on(engine);
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 1 }),
    ));
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 0 }),
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    assert!(
        wait_pumping(
            &r,
            || closes_of(&r.engine, page) > 0,
            CLOSE_AFTER + Duration::from_secs(4)
        ),
        "the engine's status looks unchanged, yet the off-screen tab outlived a connection and closes"
    );
}

#[test]
fn off_screen_tabs_close_after_a_lost_connect_and_the_real_disconnect() {
    let engine = small_queue();
    let live = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let status = live.clone();
    engine.set_service_handler("ac_cli_control", move |_, _| {
        Ok(json!({ "state": "on", "connections": status.load(Ordering::SeqCst) }))
    });
    let r = running_on(engine);
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    live.store(1, Ordering::SeqCst);
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 2 }),
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    let host: &dyn ardia_ui::UiHost = r.app.as_ref();
    assert!(
        wait_pumping(
            &r,
            || host.program_control_note().as_deref() == Some("Connected now: 1 session."),
            Duration::from_secs(5)
        ),
        "the app takes the count the engine reports after the loss, not the lost 2: {:?}",
        host.program_control_note()
    );
    assert_eq!(closes_of(&r.engine, page), 0);
    live.store(0, Ordering::SeqCst);
    control_status(&r, 0);
    assert!(
        wait_pumping(
            &r,
            || closes_of(&r.engine, page) > 0,
            CLOSE_AFTER + Duration::from_secs(4)
        ),
        "the disconnect after a recovered connect still closes the off-screen tab"
    );
}

#[test]
fn a_cleanup_armed_before_a_reconnect_never_cancels_the_one_armed_after_it() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    r.engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    control_status(&r, 1);
    control_status(&r, 0);
    assert!(!wait_pumping(
        &r,
        || closes_of(&r.engine, page) > 0,
        Duration::from_millis(2500)
    ));
    control_status(&r, 1);
    control_status(&r, 0);
    assert!(
        !wait_pumping(
            &r,
            || closes_of(&r.engine, page) > 0,
            Duration::from_millis(3500)
        ),
        "the first timer, armed before the reconnect, closes nothing"
    );
    assert!(
        wait_pumping(
            &r,
            || closes_of(&r.engine, page) > 0,
            Duration::from_millis(3500)
        ),
        "the cleanup armed after the reconnect still closes the off-screen tab 5 s after it"
    );
}

fn queue_control_status(r: &Running, connections: u64) {
    r.engine.emit(EngineEvent::Service(ServiceEvent {
        topic: "cliControl".into(),
        profile: None,
        off_the_record: false,
        payload: json!({ "state": "on", "connections": connections }),
    }));
}

fn wait_without_draining(r: &Running, done: impl Fn() -> bool, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        r.app.poll_parked();
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

#[test]
fn an_old_timer_firing_before_a_queued_reconnect_is_drained_waits_out_5_s_of_real_idle() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    r.engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    control_status(&r, 1);
    control_status(&r, 0);
    let armed = Instant::now();
    assert!(!wait_pumping(
        &r,
        || closes_of(&r.engine, page) > 0,
        Duration::from_millis(3000)
    ));
    queue_control_status(&r, 1);
    queue_control_status(&r, 0);
    let idle_from = Instant::now();
    let old_timer_done = armed + CLOSE_AFTER + Duration::from_millis(800);
    assert!(
        !wait_without_draining(
            &r,
            || closes_of(&r.engine, page) > 0,
            old_timer_done.saturating_duration_since(Instant::now())
        ),
        "the timer armed before the reconnect closes nothing while the reconnect is still queued"
    );
    assert_eq!(closes_of(&r.engine, page), 0);
    let quiet_until = idle_from + CLOSE_AFTER - Duration::from_millis(300);
    assert!(
        !wait_pumping(
            &r,
            || closes_of(&r.engine, page) > 0,
            quiet_until.saturating_duration_since(Instant::now())
        ),
        "nothing closes before 5 s of continuous idle"
    );
    assert!(
        wait_pumping(
            &r,
            || closes_of(&r.engine, page) > 0,
            Duration::from_millis(6500)
        ),
        "the off-screen tab still closes once the connection count has stayed at zero for 5 s"
    );
}

fn owns_from_shown_slots(r: &Running) {
    let engine = r.engine.clone();
    r.engine
        .set_service_handler("ac_cli_owns_tab", move |_, args| {
            let chrome = args.get("tab").and_then(Value::as_i64);
            let shown = engine.calls().into_iter().any(|call| match call {
                MockCall::Tab(tab, ardia_engine::TabCommand::NoteInShownSlot) => {
                    engine.tab_info(tab).ok().map(|info| i64::from(info.tab_id)) == chrome
                }
                _ => false,
            });
            Ok(json!({ "owned": true, "shown": shown }))
        });
}

#[test]
fn a_tab_the_user_has_seen_is_refused_off_screen_after_they_switch_away() {
    let r = running();
    let window = r.main_window();
    let seen = r.open(&window, "https://seen.example");
    r.open(&window, "https://now.example");
    assert_ne!(
        r.app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|t| t.id.clone()),
        Some(seen.clone())
    );
    owns_from_shown_slots(&r);
    let seen_id = seen.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": seen_id })));
    assert_eq!(
        error(&reply),
        (
            "refused".into(),
            "That tab has been shown in a window, so it can't go off-screen.".into()
        ),
        "{reply}"
    );
    assert!(r.app.store().snapshot().tab(seen.as_str()).is_some());
}

#[test]
fn a_declined_quit_leaves_the_off_screen_window_and_its_tabs_alone() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    owns_from_shown_slots(&r);
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    let offscreen = r
        .engine
        .calls()
        .into_iter()
        .find_map(|call| match call {
            MockCall::Window(w, ardia_engine::WindowCommand::SetInternal { on: true }) => Some(w),
            _ => None,
        })
        .expect("an off-screen window");
    r.engine
        .emit(EngineEvent::WindowCloseCancelled { window: offscreen });
    pump(&r.app);
    assert_eq!(
        closes_of(&r.engine, page),
        0,
        "the off-screen page stays open"
    );
    let window_closed = r.engine.calls().into_iter().any(|call| {
        matches!(call, MockCall::Window(w, ardia_engine::WindowCommand::Close) if w == offscreen)
    });
    assert!(!window_closed, "the off-screen window stays");
}
