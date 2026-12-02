use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::{BrowserEngine, EngineEvent, MockBrowserEngine, ServiceEvent};
use ardia_state::actions::Action;
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::{CommandBarPlacementState, CommandBarState, WindowKind};
use ardia_state::{BrowserState, BrowserStore, NewTab, TabId, WindowId};
use ardia_ui::UiHost;
use parking_lot::Mutex;
use serde_json::{Value, json};

const CADRAN: &str = "aeblfdkhhhdcdjpifhhbdiojplfjncoa";
const SPEED_DIAL: &str = "imfeikbeimbfpmgfkkmjekabdehiiajc";

struct Harness {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    listed: Arc<Mutex<Option<Value>>>,
    _folders: tempfile::TempDir,
    dial: String,
    cadran: String,
}

fn manifest(folder: &Path, page: Option<&str>) {
    std::fs::create_dir_all(folder).expect("folder");
    let overrides = page.map_or(json!({}), |page| json!({ "newtab": page }));
    std::fs::write(
        folder.join("manifest.json"),
        json!({ "name": "x", "version": "1", "chrome_url_overrides": overrides }).to_string(),
    )
    .expect("manifest");
}

impl Harness {
    fn new() -> Harness {
        let folders = tempfile::tempdir().expect("folders");
        let dial = folders.path().join("dial");
        let cadran = folders.path().join("cadran");
        manifest(&dial, Some("dial.html"));
        manifest(&cadran, None);
        let listed: Arc<Mutex<Option<Value>>> = Arc::default();
        let engine = Arc::new(MockBrowserEngine::started());
        let answer = Arc::clone(&listed);
        engine.set_service_handler("ac_extensions_list", move |_, _| {
            answer
                .lock()
                .clone()
                .ok_or_else(|| ardia_engine::EngineError::Failed("not yet".into()))
        });
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("newtabext"),
        ));
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
        app.start();
        app.pump();
        Harness {
            app,
            engine,
            listed,
            dial: dial.to_string_lossy().into_owned(),
            cadran: cadran.to_string_lossy().into_owned(),
            _folders: folders,
        }
    }

    fn list(&self, dial_enabled: bool, cadran_enabled: bool) {
        *self.listed.lock() = Some(json!({"extensions": [
            {"id": SPEED_DIAL, "name": "Speed Dial", "enabled": dial_enabled, "path": self.dial},
            {"id": CADRAN, "name": "Cadran", "enabled": cadran_enabled, "path": self.cadran},
        ]}));
    }

    fn arrive(&self, dial_enabled: bool, cadran_enabled: bool) {
        self.list(dial_enabled, cadran_enabled);
        self.engine.emit(EngineEvent::Service(ServiceEvent {
            topic: "extensions.changed".into(),
            profile: None,
            off_the_record: false,
            payload: json!({}),
        }));
    }

    fn window(&self) -> WindowId {
        self.app.focused_window().expect("a window")
    }

    fn active(&self, window: &WindowId) -> TabId {
        self.app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|tab| tab.id.clone())
            .expect("an active tab")
    }

    fn url(&self, tab: &TabId) -> String {
        self.app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|tab| tab.url.clone())
            .unwrap_or_default()
    }

    fn settle(&self) {
        let until = Instant::now() + Duration::from_millis(400);
        while Instant::now() < until {
            self.app.pump();
            self.app.poll_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn pump_until(&self, done: impl Fn(&Harness) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting");
            self.app.pump();
            self.app.poll_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn listed_now(&self) {
        let window = self.window();
        self.pump_until(|h| !h.app.new_tab_home(&window).waits);
    }

    fn settings(&self, patch: SettingsPatch) {
        self.app
            .dispatch_action(Action::UpdateSettings {
                patch,
                from_sync: false,
            })
            .expect("settings");
    }

    fn command_new_tab(&self, window: &WindowId) -> TabId {
        let home = self.app.new_tab_home(window);
        let tab = self
            .app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: home.url,
                    ..NewTab::default()
                },
            })
            .expect("new tab")
            .tab
            .expect("a tab");
        if home.waits {
            self.app.settle_new_tab_home(window, &tab);
        }
        tab
    }

    fn home_window(&self) -> TabId {
        let before = self.app.store().snapshot().window_order.len();
        self.app.open_home_window(None);
        let state = self.app.store().snapshot();
        assert_eq!(state.window_order.len(), before + 1, "a window opened");
        let window = state.window_order.last().expect("a window").clone();
        self.active(&window)
    }
}

fn dial_page() -> String {
    format!("chrome-extension://{SPEED_DIAL}/dial.html")
}

#[test]
fn an_enabled_extensions_new_tab_page_opens_on_command_t_and_in_new_windows() {
    let h = Harness::new();
    h.list(true, true);
    h.listed_now();
    let window = h.window();
    let tab = h.command_new_tab(&window);
    assert_eq!(h.url(&tab), dial_page(), "⌘T");
    let first = h.home_window();
    assert_eq!(h.url(&first), dial_page(), "a new window");
}

#[test]
fn a_disabled_extension_a_command_bar_setting_and_a_private_window_keep_the_new_tab_page() {
    let h = Harness::new();
    h.list(false, true);
    h.listed_now();
    let window = h.window();
    let tab = h.command_new_tab(&window);
    assert_eq!(h.url(&tab), "", "a disabled extension");
    let h = Harness::new();
    h.list(true, true);
    h.listed_now();
    let main = h.window();
    let private = h
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("private window")
        .window
        .expect("a window");
    let choice = h.app.new_tab_home(&private);
    assert_eq!(
        (choice.url, choice.waits),
        (None, false),
        "a private window"
    );
    assert_eq!(
        h.app.new_tab_home(&main).url.as_deref(),
        Some(dial_page().as_str())
    );
    h.settings(SettingsPatch::new().set("newTabOpens", "commandBar"));
    assert_eq!(h.app.new_tab_home(&main).url, None, "Command Bar mode");
}

#[test]
fn a_custom_extension_address_opens_only_while_that_extension_is_enabled() {
    let url = format!("chrome-extension://{CADRAN}/app/app.html");
    let h = Harness::new();
    h.list(true, true);
    h.settings(SettingsPatch::new().set("newTabUrl", url.as_str()));
    h.listed_now();
    assert_eq!(
        h.app.new_tab_home(&h.window()).url.as_deref(),
        Some(url.as_str())
    );
    let h = Harness::new();
    h.list(true, false);
    h.settings(SettingsPatch::new().set("newTabUrl", url.as_str()));
    h.listed_now();
    assert_eq!(
        h.app.new_tab_home(&h.window()).url,
        None,
        "a disabled extension's address falls back to the New Tab page, not another extension's page"
    );
    h.settings(SettingsPatch::new().set("newTabUrl", "https://home.example/"));
    assert_eq!(
        h.app.new_tab_home(&h.window()).url.as_deref(),
        Some("https://home.example/"),
        "a web address wins"
    );
}

#[test]
fn a_first_window_opened_before_the_list_loads_moves_to_the_extension_page_when_it_arrives() {
    let h = Harness::new();
    let first = h.home_window();
    let typed = h.home_window();
    let drafting = h.command_new_tab(&h.window());
    let untouched = h.command_new_tab(&h.window());
    let barred = h.home_window();
    assert_eq!(h.url(&first), "", "no list yet: the New Tab page");
    h.app.cancel_late_new_tab_home(&drafting);
    h.app
        .dispatch_action(Action::Navigate {
            tab: typed.clone(),
            input: "https://typed.example/".into(),
        })
        .expect("typed");
    let barred_window = h
        .app
        .store()
        .snapshot()
        .tab(barred.as_str())
        .map(|t| t.window_id.clone())
        .expect("window");
    h.app
        .dispatch_action(Action::SetCommandBar {
            window: barred_window,
            state: CommandBarState {
                open: true,
                initial_text: String::new(),
                new_tab: None,
                placement: CommandBarPlacementState::Centred,
            },
        })
        .expect("bar");
    h.settle();
    h.arrive(true, true);
    h.pump_until(|h| h.url(&first) == dial_page());
    h.settle();
    assert_eq!(
        h.url(&typed),
        "https://typed.example/",
        "a typed address stays"
    );
    assert_eq!(
        h.url(&drafting),
        "",
        "a draft in the New Tab field cancels it"
    );
    assert_eq!(h.url(&barred), "", "the open command bar keeps its tab");
    assert_eq!(
        h.url(&untouched),
        dial_page(),
        "another waiting ⌘T tab gets the page"
    );
}

#[test]
fn a_list_that_arrives_after_three_seconds_leaves_the_first_tab_alone() {
    let h = Harness::new();
    let first = h.home_window();
    std::thread::sleep(Duration::from_millis(3100));
    h.arrive(true, true);
    h.listed_now();
    h.settle();
    assert_eq!(h.url(&first), "");
}

#[test]
fn extension_new_tab_pages_are_counted_hourly() {
    let _scope = ardia_telemetry::scope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path().join("telemetry.json"),
        json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "lastVersion": "9.9.9", "lastBuild": "gpui"}).to_string(),
    )
    .expect("doc");
    let _session = ardia_telemetry::start(ardia_telemetry::Config {
        data_dir: dir.path().to_path_buf(),
        info: ardia_telemetry::AppInfo {
            isolated: true,
            ..ardia_telemetry::AppInfo::default()
        },
        url: None,
        poster: None,
        continuing: false,
        launch_props: serde_json::Map::new(),
    });
    let consent = ardia_telemetry::consent_now();
    assert!(consent.is_some());
    let h = Harness::new();
    let first = h.home_window();
    h.settle();
    h.arrive(true, true);
    h.pump_until(|h| h.url(&first) == dial_page());
    let window = h.window();
    h.command_new_tab(&window);
    let url = format!("chrome-extension://{CADRAN}/app/app.html");
    h.settings(SettingsPatch::new().set("newTabUrl", url.as_str()));
    h.command_new_tab(&window);
    let fields = ardia_telemetry::counts::take(consent.as_ref());
    assert_eq!(
        fields.get("new_tab_extension_overrides"),
        Some(&json!(3)),
        "{fields:?}"
    );
    assert_eq!(
        fields.get("new_tab_extension_addresses"),
        Some(&json!(1)),
        "{fields:?}"
    );
    ardia_telemetry::client::stop();
}

#[test]
fn the_launch_window_and_a_fresh_dock_window_follow_the_extension_page() {
    let h = Harness::new();
    let launch = h.window();
    let first = h.active(&launch);
    assert_eq!(h.url(&first), "", "no list yet at launch: the New Tab page");
    h.settle();
    h.arrive(true, true);
    h.pump_until(|h| h.url(&first) == dial_page());
    h.app
        .dispatch_action(Action::CloseWindow { window: launch })
        .expect("close");
    h.app
        .dispatch_action(Action::ClearRecentlyClosed { window: None })
        .expect("forget the closed window");
    h.settle();
    h.engine.emit(EngineEvent::DockReopen {
        has_visible_windows: false,
    });
    h.pump_until(|h| !h.app.store().snapshot().window_order.is_empty());
    let reopened = h
        .app
        .store()
        .snapshot()
        .window_order
        .last()
        .cloned()
        .expect("a window");
    assert_eq!(
        h.url(&h.active(&reopened)),
        dial_page(),
        "a fresh window from the Dock opens the extension's page"
    );
}

#[test]
fn a_kept_empty_tab_uses_ardias_page_even_with_custom_and_extension_new_tabs() {
    let h = Harness::new();
    h.list(true, true);
    h.listed_now();
    h.settings(
        SettingsPatch::new()
            .set("newTabOpens", "commandBar")
            .set("newTabUrl", "https://custom.example/"),
    );
    let window = h.window();
    let tab = h
        .app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                kept_empty: true,
                ..NewTab::default()
            },
        })
        .expect("kept tab")
        .tab
        .expect("tab");
    h.arrive(true, true);
    h.settle();
    assert_eq!(h.url(&tab), "");
    let state = h.app.store().snapshot();
    let listed = &state.tabs[&tab];
    assert!(listed.kept_empty);
    assert!(!state.hidden_empty_card(listed));
    assert!(ardia_app::tab_lifecycle::new_tab_prewarms(
        &state,
        WindowKind::Main,
        &tab
    ));
    assert_eq!(h.active(&window), tab);
    assert!(!state.windows[&window].chrome.command_bar.open);
}
