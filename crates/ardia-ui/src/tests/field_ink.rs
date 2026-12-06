use gpui::{Entity, Hsla, TestAppContext, VisualTestContext, WindowAppearance};

use ardia_state::Action;
use ardia_state::settings::SettingsPatch;

use super::support::Browser;
use crate::msg::{FindMsg, Msg, RenameTarget};
use crate::primitives::text_input::TextInput;
use crate::window::browser_window::BrowserWindowView;

type Field = fn(&BrowserWindowView) -> (&Entity<TextInput>, Hsla);

fn ink(browser: &Browser, cx: &mut TestAppContext, field: Field) -> (bool, Hsla, Hsla) {
    browser
        .handle
        .read_with(cx, |view, cx| {
            let (input, theme_ink) = field(view);
            (view.look().dark, input.read(cx).style().text, theme_ink)
        })
        .expect("the window is open")
}

fn send(browser: &Browser, cx: &mut TestAppContext, msg: Msg) {
    browser
        .handle
        .update(cx, |view, window, cx| view.handle(msg, window, cx))
        .expect("the window is open");
    cx.run_until_parked();
}

type TurnDark = fn(&Browser, &mut TestAppContext);

fn turn_system_dark(browser: &Browser, cx: &mut TestAppContext) {
    let visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_appearance_change(WindowAppearance::Dark);
    visual.run_until_parked();
}

fn choose_dark_appearance(browser: &Browser, cx: &mut TestAppContext) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", "dark"),
            from_sync: false,
        },
    );
    browser.redraw(cx);
}

fn assert_follows_dark(browser: &Browser, cx: &mut TestAppContext, name: &str, field: Field) {
    assert_follows(browser, cx, name, field, turn_system_dark);
}

fn assert_follows(
    browser: &Browser,
    cx: &mut TestAppContext,
    name: &str,
    field: Field,
    turn_dark: TurnDark,
) {
    let (dark, light_text, light_ink) = ink(browser, cx, field);
    assert!(
        !dark,
        "{name}: the window opens under a light system appearance"
    );
    assert_eq!(
        light_text, light_ink,
        "{name}: the light field uses the light ink"
    );
    turn_dark(browser, cx);
    let (dark, text, theme_ink) = ink(browser, cx, field);
    assert!(dark, "{name}: the look follows the system into dark");
    assert_ne!(
        theme_ink, light_ink,
        "{name}: dark ink differs from light ink"
    );
    assert_eq!(
        text, theme_ink,
        "{name}: the typed text follows the theme into dark"
    );
}

#[gpui::test]
fn new_tab_bar_text_follows_a_late_dark_appearance(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.panel().is_hero()));
    browser.typed(cx, "test");
    assert_follows_dark(&browser, cx, "new tab bar", |view| {
        (&view.panel().input, view.look().p.text)
    });
}

#[gpui::test]
fn new_tab_bar_text_follows_a_dark_appearance_setting(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.panel().is_hero()));
    browser.typed(cx, "test");
    assert_follows(
        &browser,
        cx,
        "new tab bar after choosing Dark",
        |view| (&view.panel().input, view.look().p.text),
        choose_dark_appearance,
    );
}

#[gpui::test]
fn find_bar_text_follows_a_late_dark_appearance(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    send(&browser, cx, Msg::Find(FindMsg::Open));
    browser.typed(cx, "test");
    assert_follows_dark(&browser, cx, "find bar", |view| {
        (&view.find_input, view.look().p.command_text)
    });
}

#[gpui::test]
fn rename_text_follows_a_late_dark_appearance(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    send(&browser, cx, Msg::Rename(Some(RenameTarget::Tab(tab))));
    assert_follows_dark(&browser, cx, "tab rename", |view| {
        (&view.rename_input, view.look().ink().p.text)
    });
}
