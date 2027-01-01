use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyWindowHandle, Bounds, Context, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    Pixels, Render, Styled, TestAppContext, VisualTestContext, Window, px, size,
};
use state::model::TabLayout;
use state::platform::Platform;
use state::profiles::ColorChoice;
use state::settings::SettingsPatch;
use state::windows::WindowKind;
use state::{Action, BrowserState};
use theme::ProfileColor;

use super::support::{Browser, DrawnPlatform, OpenWindow, bounds, settings_window};
use crate::host_data::ImportBrowser;
use crate::look::{Look, Palette};
use crate::mock::MockUiHost;
use crate::primitives::controls::{PushButton, RovingRadios};
use crate::settings::panes::text_value;
use crate::settings::rows;
use crate::{UiHost, bind_global_keybindings, open_import_window};

const TAB_LIMIT: usize = 80;

fn ring(v: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    v.run_until_parked();
    v.update(|window, _| window.debug_bounds("focus-ring"))
}

fn on_option(v: &mut VisualTestContext, option: &str) -> bool {
    let Some(ring) = ring(v) else {
        return false;
    };
    let option = bounds(v, option);
    let (left, right) = (option.left() - ring.left(), ring.right() - option.right());
    let top = option.top() - ring.top();
    [left, right, top]
        .into_iter()
        .all(|gap| (gap - px(crate::primitives::controls::FOCUS_RING_WIDTH)).abs() < px(0.75))
}

fn tab_to(v: &mut VisualTestContext, keys: &str, option: &str) {
    for _ in 0..TAB_LIMIT {
        v.simulate_keystrokes(keys);
        if on_option(v, option) {
            return;
        }
    }
    panic!("{keys} reaches {option}");
}

fn walks(
    v: &mut VisualTestContext,
    prefix: &str,
    options: &[&str],
    start: usize,
    chosen: &mut dyn FnMut(&mut VisualTestContext) -> String,
) {
    let last = options.len() - 1;
    let at = |index: usize| format!("{prefix}{}", options[index]);
    tab_to(v, "tab", &at(start));
    assert_eq!(chosen(v), options[start], "Tab alone never picks");
    let mut now = start;
    for key in [
        "right", "down", "left", "up", "end", "right", "left", "home", "up", "home",
    ] {
        now = match key {
            "right" | "down" => (now + 1) % options.len(),
            "left" | "up" => now.checked_sub(1).unwrap_or(last),
            "home" => 0,
            _ => last,
        };
        v.simulate_keystrokes(key);
        assert!(
            on_option(v, &at(now)),
            "{key} moves the ring to {}",
            at(now)
        );
        assert_eq!(chosen(v), options[now], "{key} picks the option");
    }
    v.simulate_keystrokes("shift-right");
    assert_eq!(chosen(v), options[now], "a modified arrow is left alone");
    v.simulate_keystrokes("tab");
    for index in 0..options.len() {
        assert!(!on_option(v, &at(index)), "the group is one Tab stop");
    }
    v.simulate_keystrokes("shift-tab");
    assert!(
        on_option(v, &at(now)),
        "Shift-Tab returns to the picked one"
    );
    let other = (now + 1) % options.len();
    let target = bounds(v, &at(other)).center();
    v.simulate_click(target, Modifiers::none());
    assert_eq!(chosen(v), options[other]);
    assert!(
        ring(v).is_none() || on_option(v, &at(other)),
        "a click leaves no ring on the option it left"
    );
}

struct Probe {
    p: Palette,
    picked: Option<usize>,
    calls: Rc<RefCell<Vec<usize>>>,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let group = RovingRadios::new("probe", self.picked, &self.p);
        (0..3).fold(group, |group, index| {
            let calls = self.calls.clone();
            let face = PushButton::choice(("option", index), "Option", self.picked == Some(index))
                .size(px(20.));
            group.option(face, move |_, _| calls.borrow_mut().push(index))
        })
    }
}

#[gpui::test]
fn space_and_enter_press_the_focused_option_once(cx: &mut TestAppContext) {
    for (picked, pressed, homed) in [(Some(1), 1, 0), (None, 0, 0)] {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let shared = calls.clone();
        let p = Look::new(
            &crate::mock::fresh_state(),
            "w",
            gpui::WindowAppearance::Light,
        )
        .p;
        let window = cx.add_window(move |_, _| Probe {
            p,
            picked,
            calls: shared,
        });
        let mut v = VisualTestContext::from_window(window.into(), cx);
        v.run_until_parked();
        v.update(|window, cx| window.focus_next(cx));
        assert!(ring(&mut v).is_some(), "{picked:?} leaves a Tab stop");
        for (key, presses) in [
            ("space", 1),
            ("enter", 1),
            ("shift-space", 0),
            ("shift-enter", 0),
            ("alt-enter", 0),
        ] {
            let keystroke = Keystroke::parse(key).expect("a key");
            v.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            v.simulate_event(KeyUpEvent { keystroke });
            v.run_until_parked();
            assert_eq!(calls.take(), vec![pressed; presses], "{key} on {picked:?}");
        }
        v.simulate_keystrokes("home");
        assert_eq!(calls.take(), [homed], "Home on {picked:?}");
    }
}

fn host() -> Arc<MockUiHost> {
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    host
}

fn settings_cards(
    cx: &mut TestAppContext,
    row: &'static str,
    options: &[&str],
    read: fn(&BrowserState) -> String,
) {
    cx.update(bind_global_keybindings);
    let host = host();
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = settings_window(cx, shared);
    let pane = rows::find(row).expect("the row").pane;
    handle.with_view(cx, |view, _, cx| view.go_to(pane, cx));
    cx.run_until_parked();
    let start = read(&host.store().snapshot());
    let start = options
        .iter()
        .position(|option| *option == start)
        .expect("a picked card");
    let mut v = VisualTestContext::from_window(handle.into(), cx);
    v.simulate_resize(size(px(1000.), px(3000.)));
    let cards: Vec<String> = options.iter().map(|o| format!("{o}:picture")).collect();
    let cards: Vec<&str> = cards.iter().map(String::as_str).collect();
    walks(&mut v, &format!("card:{row}:"), &cards, start, &mut |_| {
        format!("{}:picture", read(&host.store().snapshot()))
    });
}

#[gpui::test]
fn settings_picture_cards_follow_the_arrow_keys(cx: &mut TestAppContext) {
    settings_cards(
        cx,
        "appearance.theme",
        &["auto", "light", "dark"],
        |state| text_value(&state.settings, "appearance"),
    );
}

#[gpui::test]
fn settings_container_indicator_cards_follow_the_arrow_keys(cx: &mut TestAppContext) {
    settings_cards(
        cx,
        "profiles.containerIndicator",
        &["tint", "lines", "glossy"],
        |state| text_value(&state.settings, "containerIndicator"),
    );
}

#[gpui::test]
fn container_colors_follow_the_arrow_keys(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let shared: Arc<dyn UiHost> = host();
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    handle.with_view(cx, |view, window, cx| {
        view.run_container_command("settings:containerAdd", window, cx)
    });
    cx.run_until_parked();
    let keys: Vec<&str> = ProfileColor::ALL.iter().map(|color| color.key()).collect();
    let picked = move |v: &mut VisualTestContext| {
        handle
            .update(v, |view, _, _| {
                match &view.container_sheet.as_ref().expect("the sheet").color {
                    ColorChoice::Preset(color) => color.key().to_owned(),
                    other @ ColorChoice::Other(_) => panic!("a preset, not {other:?}"),
                }
            })
            .expect("settings is open")
    };
    let mut v = VisualTestContext::from_window(handle.into(), cx);
    let start = picked(&mut v);
    let start = keys.iter().position(|key| *key == start).expect("a color");
    walks(
        &mut v,
        "container-color:",
        &keys,
        start,
        &mut picked.clone(),
    );
}

#[gpui::test]
fn import_sources_follow_the_arrow_keys(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let host = host();
    let browsers = ["chrome", "arc", "zen"].map(|id| ImportBrowser {
        id: id.into(),
        name: id.to_uppercase(),
        kinds: vec!["bookmarks".into()],
        ..Default::default()
    });
    host.set_import_browsers(Some(browsers.to_vec()));
    let shared: Arc<dyn UiHost> = host;
    let window: AnyWindowHandle = cx
        .update(|cx| open_import_window(shared, cx))
        .expect("import opens");
    let handle = window
        .downcast::<crate::import::ImportWindowView>()
        .expect("an import window");
    let mut v = VisualTestContext::from_window(window, cx);
    v.run_until_parked();
    walks(
        &mut v,
        "import-source:",
        &["chrome", "arc", "zen"],
        0,
        &mut |v| {
            handle
                .update(v, |view, _, _| view.chosen().map(|found| found.id.clone()))
                .expect("import is open")
                .expect("a source")
        },
    );
}

#[gpui::test]
fn tab_goes_on_after_an_import_step_replaces_the_focused_button(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let host = host();
    host.set_import_browsers(Some(vec![ImportBrowser {
        id: "safari".into(),
        name: "Safari".into(),
        kinds: vec!["bookmarks".into()],
        ..Default::default()
    }]));
    let shared: Arc<dyn UiHost> = host;
    let window = cx
        .update(|cx| open_import_window(shared, cx))
        .expect("import opens");
    let mut v = VisualTestContext::from_window(window, cx);
    v.run_until_parked();
    tab_to(&mut v, "tab", "import-start");
    for (key, next) in [("enter", "import-back"), ("space", "import-start")] {
        let keystroke = Keystroke::parse(key).expect("a key");
        v.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        v.simulate_event(KeyUpEvent { keystroke });
        v.run_until_parked();
        assert!(ring(&mut v).is_none(), "{key} leaves the old step");
        tab_to(&mut v, "tab", next);
    }
}

#[gpui::test]
fn personalize_layouts_follow_the_arrow_keys(cx: &mut TestAppContext) {
    let _platform = DrawnPlatform::on(cx, Platform::Linux);
    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("tabLayout", TabLayout::Sidebar),
            from_sync: false,
        });
    });
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    let mut v = browser.visual(cx);
    let button = bounds(&mut v, "ntp-customize").center();
    v.simulate_click(button, Modifiers::none());
    v.run_until_parked();
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    tab_to(&mut v, "shift-tab", "personalize-layout-sidebar");
    v.simulate_keystrokes("shift-tab");
    let host = browser.host.clone();
    walks(
        &mut v,
        "personalize-layout-",
        &["sidebar", "top"],
        0,
        &mut |_| match host.store().snapshot().settings.tab_layout {
            TabLayout::Sidebar => "sidebar".to_owned(),
            TabLayout::Top => "top".to_owned(),
        },
    );
}
