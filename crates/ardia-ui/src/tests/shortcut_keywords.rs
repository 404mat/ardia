use std::sync::Arc;
use std::time::Duration;

use ardia_state::omnibox::bar_keywords::command_bar_keywords;
use ardia_state::windows::WindowKind;
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};

use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::panes::{ShortcutHit, shortcut_hit};
use crate::{UiHost, bind_global_keybindings, open_settings_window};

fn auto_hide_tabs(query: &str) -> Option<ShortcutHit> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let named = ["Auto-Hide Tabs", "View", "⌘S", ""]
        .join("\n")
        .to_lowercase();
    let keywords = command_bar_keywords("toggleSidebar")
        .join("\n")
        .to_lowercase();
    shortcut_hit(&words, &named, &keywords)
}

#[test]
fn keyboard_shortcuts_finds_auto_hide_tabs_by_the_words_the_command_bar_knows_it_by() {
    for query in [
        "sidebar",
        "toggle sidebar",
        "hide sidebar",
        "show sidebar",
        "Hide Sidebar",
        "focus mode",
    ] {
        assert_eq!(auto_hide_tabs(query), Some(ShortcutHit::Keyword), "{query}");
    }
}

#[test]
fn a_commands_own_title_menu_and_keys_still_match_first_and_unrelated_words_dont() {
    assert_eq!(auto_hide_tabs("auto-hide"), Some(ShortcutHit::Named));
    assert_eq!(auto_hide_tabs("view tabs"), Some(ShortcutHit::Named));
    assert_eq!(auto_hide_tabs("⌘S"), Some(ShortcutHit::Named));
    assert_eq!(auto_hide_tabs("view sidebar"), Some(ShortcutHit::Keyword));
    assert_eq!(auto_hide_tabs("bookmarks"), None);
    let print = ["Print…", "File", "⌘P"].join("\n").to_lowercase();
    let print_words = command_bar_keywords("print").join("\n");
    assert_eq!(shortcut_hit(&["sidebar"], &print, &print_words), None);
}

fn settings(cx: &mut TestAppContext) -> WindowHandle<SettingsWindowView> {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    handle
}

fn on_screen(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    selector: &'static str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    visual.debug_bounds(selector)
}

fn click(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    selector: &'static str,
) {
    let at = on_screen(cx, handle, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
}

fn search(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>, text: &str) {
    handle
        .update(cx, |view, _, cx| {
            view.shortcut_search
                .update(cx, |input, cx| input.set_text("", false, cx))
        })
        .expect("open");
    cx.simulate_input(handle.into(), text);
    cx.run_until_parked();
}

#[gpui::test]
fn searching_sidebar_lists_auto_hide_tabs_and_counts_one_keyword_find_once_settled(
    cx: &mut TestAppContext,
) {
    let sharing = crate::tests::sharing::on("shortcut-keywords");
    let handle = settings(cx);
    click(cx, handle, "settings-pane:Shortcuts");
    click(cx, handle, "shortcuts-search");
    search(cx, handle, "sidebar");
    assert!(on_screen(cx, handle, "shortcut:toggleSidebar").is_some());
    assert!(on_screen(cx, handle, "shortcut:newTab").is_none());
    let _ = sharing.taken("shortcuts_keyword_finds");
    cx.executor().advance_clock(Duration::from_millis(
        crate::settings::KEYWORD_SETTLE_MS - 100,
    ));
    cx.run_until_parked();
    assert_eq!(
        sharing.taken("shortcuts_keyword_finds"),
        0,
        "not settled yet"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(sharing.taken("shortcuts_keyword_finds"), 1);

    search(cx, handle, "auto-hide");
    cx.executor().advance_clock(Duration::from_millis(
        crate::settings::KEYWORD_SETTLE_MS + 100,
    ));
    cx.run_until_parked();
    assert!(on_screen(cx, handle, "shortcut:toggleSidebar").is_some());
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    let field = |name: &str| {
        counts
            .get(name)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    assert_eq!(
        field("shortcuts_keyword_finds"),
        0,
        "a title match is no keyword find"
    );
    assert_eq!(
        field("shortcuts_key_searches_typed"),
        0,
        "words are no key search"
    );
}

#[gpui::test]
fn a_keyword_search_cancelled_before_it_settles_counts_nothing(cx: &mut TestAppContext) {
    let sharing = crate::tests::sharing::on("shortcut-keyword-cancel");
    let handle = settings(cx);
    click(cx, handle, "settings-pane:Shortcuts");
    click(cx, handle, "shortcuts-search");
    search(cx, handle, "sidebar");
    let _ = sharing.taken("shortcuts_keyword_finds");
    cx.simulate_keystrokes(handle.into(), "escape");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(
        crate::settings::KEYWORD_SETTLE_MS + 100,
    ));
    cx.run_until_parked();
    assert_eq!(sharing.taken("shortcuts_keyword_finds"), 0);
}

#[gpui::test]
fn a_search_in_another_settings_window_does_not_cancel_this_ones_settled_keyword_find(
    cx_a: &mut TestAppContext,
    cx_b: &mut TestAppContext,
) {
    let sharing = crate::tests::sharing::on("shortcut-keywords-two-windows");
    let first = settings(cx_a);
    let second = settings(cx_b);
    click(cx_a, first, "settings-pane:Shortcuts");
    click(cx_a, first, "shortcuts-search");
    click(cx_b, second, "settings-pane:Shortcuts");
    click(cx_b, second, "shortcuts-search");
    let _ = sharing.taken("shortcuts_keyword_finds");
    search(cx_a, first, "sidebar");
    search(cx_b, second, "sidebar");
    for cx in [&mut *cx_a, &mut *cx_b] {
        cx.executor().advance_clock(Duration::from_millis(
            crate::settings::KEYWORD_SETTLE_MS + 100,
        ));
        cx.run_until_parked();
    }
    assert_eq!(
        sharing.taken("shortcuts_keyword_finds"),
        2,
        "each window counts its own settled keyword find"
    );
}
