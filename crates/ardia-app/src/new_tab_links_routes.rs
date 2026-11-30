use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ardia_engine::{BrowserEngine, EngineEvent, EngineTabId, MockBrowserEngine};
use ardia_state::actions::Action;
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, TabId, WindowId};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::control_events::{Writer, closed, connected};
use crate::coordinator::{AppCoordinator, CoordinatorConfig};

static NEXT: AtomicU64 = AtomicU64::new(7_400_000);

const HOOKS: &str = r#"{"hooks": [
    {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
]}"#;

const ASKED: &str = "https://ask.test/go";
const REWRITTEN: &str = "https://example.com/rewritten";

struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Fixture {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    data: PathBuf,
    buffer: Arc<Mutex<Vec<u8>>>,
    connection: u64,
    hooks: Value,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let hooks: Value = serde_json::from_str(HOOKS).expect("hooks");
        let data = std::env::temp_dir().join(format!(
            "feng3-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(data.join("config")).expect("config dir");
        std::fs::write(data.join("config/hooks.json"), hooks.to_string()).expect("hooks");
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::write(
            data.join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .expect("approvals");
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("feng3"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let dyn_engine: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store,
            dyn_engine,
            CoordinatorConfig {
                data_dir: Some(data.clone()),
                scratch: true,
                ..CoordinatorConfig::default()
            },
        );
        app.set_waker(|| {});
        app.start();
        let fixture = Self {
            app,
            engine,
            data,
            buffer: Arc::new(Mutex::new(Vec::new())),
            connection: NEXT.fetch_add(1, Ordering::Relaxed),
            hooks,
        };
        fixture.pump();
        let writer: Writer = Arc::new(Mutex::new(Box::new(Lines(fixture.buffer.clone()))));
        connected(fixture.connection, writer);
        fixture
            .app
            .control_subscribe(
                fixture.connection,
                &json!({"events": ["tab.navigated"], "hooks": fixture.hooks["hooks"]}),
            )
            .expect("subscribed");
        fixture.pump();
        fixture
    }

    fn pump(&self) {
        for _ in 0..12 {
            if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn decides(&self) -> Vec<Value> {
        String::from_utf8_lossy(&self.buffer.lock())
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|l| l.get("decide").is_some() && l.get("event").is_some())
            .collect()
    }

    fn until(&self, within: Duration, done: impl Fn() -> bool) -> bool {
        let until = Instant::now() + within;
        loop {
            self.pump();
            if done() {
                return true;
            }
            if Instant::now() > until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn answer_each(&self, answer: impl Fn(&Value) -> Value, within: Duration) {
        let until = Instant::now() + within;
        let mut answered = 0;
        while Instant::now() < until {
            self.pump();
            let decides = self.decides();
            for asked in decides.iter().skip(answered) {
                let _ = crate::control_decide::answer(
                    self.connection,
                    &json!({"decide": asked["decide"], "answer": answer(asked)}),
                );
            }
            answered = decides.len();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn window_of(&self, kind: WindowKind) -> WindowId {
        let state = self.app.store().snapshot();
        state
            .window_order
            .iter()
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind == kind))
            .cloned()
            .expect("a window of that kind")
    }

    fn active_in(&self, window: &WindowId) -> TabId {
        let state = self.app.store().snapshot();
        state.active_tab(window.as_str()).expect("a tab").id.clone()
    }

    fn url_of(&self, tab: &TabId) -> String {
        self.app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|t| t.url.clone())
            .unwrap_or_default()
    }

    fn click_link_from(&self, opener: &TabId) -> EngineTabId {
        let state = self.app.store().snapshot();
        let window = state.tab(opener.as_str()).expect("tab").window_id.clone();
        let engine_window = self.app.engine_window(&window).expect("engine window");
        let engine_opener = self.app.engine_tab(opener).expect("engine tab");
        crate::peek_links::note_mouse_up(0, Instant::now());
        let link = self
            .engine
            .simulate_link_tab(engine_window, engine_opener, "foreground_tab")
            .expect("link tab");
        self.engine.set_page(link, ASKED, false).expect("page");
        self.engine.emit(EngineEvent::UrlChanged {
            tab: link,
            url: ASKED.into(),
        });
        link
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        closed(self.connection);
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

fn rewrite_links_only(asked: &Value) -> Value {
    if asked["data"]["via"] == "link" {
        json!({ "url": REWRITTEN })
    } else {
        Value::Null
    }
}

#[test]
fn little_ardia_keeps_a_rewritten_link_it_opens_in_place() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::new("in-place");
    let opens_in_place = |on: bool| {
        f.app
            .dispatch_action(Action::UpdateSettings {
                patch: SettingsPatch::new().set("littleArdiaOpensNewTabLinks", on),
                from_sync: false,
            })
            .expect("settings");
    };
    opens_in_place(false);
    f.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://a.example/page".into()),
            frame: None,
        })
        .expect("little ardia");
    f.pump();
    let little = f.window_of(WindowKind::LittleArdia);
    let opener = f.active_in(&little);
    assert!(f.until(Duration::from_secs(2), || {
        f.app.engine_tab(&opener).is_some()
    }));
    let link = f.click_link_from(&opener);
    assert!(f.until(Duration::from_secs(2), || !f.decides().is_empty()));
    opens_in_place(true);
    crate::peek_links::note_mouse_up(0, Instant::now());
    f.answer_each(rewrite_links_only, Duration::from_millis(800));
    assert!(
        f.until(Duration::from_secs(2), || f.url_of(&opener) == REWRITTEN),
        "the page went to {} after asking {:?}",
        f.url_of(&opener),
        f.decides()
            .iter()
            .map(|d| d["data"]["via"].clone())
            .collect::<Vec<_>>()
    );
    assert!(f.app.state_tab(link).is_none());
}

#[test]
fn a_rewritten_link_that_opens_little_ardia_loads_the_rewrite_there() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let f = Fixture::new("stray");
    f.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("newTabLinksOpenIn", "littleArdia"),
            from_sync: false,
        })
        .expect("settings");
    let main = f.window_of(WindowKind::Main);
    let opener = f.active_in(&main);
    f.app
        .dispatch_action(Action::Navigate {
            tab: opener.clone(),
            input: "https://a.example/page".into(),
        })
        .expect("navigate");
    assert!(f.until(Duration::from_secs(2), || {
        f.app.engine_tab(&opener).is_some()
    }));
    let link = f.click_link_from(&opener);
    f.answer_each(rewrite_links_only, Duration::from_millis(800));
    let shown = || {
        f.app.state_tab(link).is_some_and(|tab| {
            f.url_of(&tab) == REWRITTEN
                && f.engine
                    .tab_info(link)
                    .is_ok_and(|info| info.url == REWRITTEN)
        })
    };
    assert!(
        f.until(Duration::from_secs(2), shown),
        "Little Ardia shows {:?} and loads {:?}",
        f.app.state_tab(link).map(|tab| f.url_of(&tab)),
        f.engine.tab_info(link).map(|info| info.url)
    );
    let little = f.window_of(WindowKind::LittleArdia);
    assert_eq!(f.app.state_tab(link).as_ref(), Some(&f.active_in(&little)));
}
