use ardia_state::model::TabPin;
use ardia_state::{Action, PageUpdate, TabId};
use gpui::{TestAppContext, VisualTestContext};

use super::support::Browser;
use crate::mock::HostCall;

fn pin(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, pin: TabPin) {
    browser.act(
        cx,
        Action::SetPin {
            tab: tab.clone(),
            pin: Some(pin),
        },
    );
}

fn browse(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, url: &str) {
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some(url.to_owned()),
                loading: Some(false),
                ..PageUpdate::default()
            },
        },
    );
}

fn url_of(browser: &Browser, tab: &TabId) -> String {
    browser
        .state()
        .tab(tab.as_str())
        .map(|t| t.url.clone())
        .expect("the tab")
}

fn reloads(browser: &Browser, tab: &TabId) -> usize {
    browser
        .host
        .calls()
        .iter()
        .filter(|call| matches!(call, HostCall::Reload { tab: t, hard: false } if t == tab))
        .count()
}

fn press(cx: &mut VisualTestContext, keys: &'static str, held: bool) {
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(keys).expect("a key"),
        is_held: held,
        prefer_character_input: false,
    });
    cx.run_until_parked();
}

fn pinned_tile(browser: &Browser, cx: &mut TestAppContext, home: &str) -> TabId {
    let tile = browser.new_tab(cx, home);
    pin(browser, cx, &tile, TabPin::TILE);
    assert_eq!(
        browser
            .state()
            .tab(tile.as_str())
            .and_then(|t| t.pinned_url.clone())
            .as_deref(),
        Some(home)
    );
    tile
}

#[gpui::test]
fn pressing_the_shown_tiles_number_again_takes_it_home_then_reloads_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let start = browser.active();
    let tile = pinned_tile(&browser, cx, "https://mail.example/inbox");
    browser.act(cx, Action::ActivateTab { tab: start });
    browser.keys(cx, "cmd-1");
    assert_eq!(browser.active(), tile);
    assert_eq!(reloads(&browser, &tile), 0);
    browse(&browser, cx, &tile, "https://mail.example/thread/42");
    browser.keys(cx, "cmd-1");
    assert_eq!(url_of(&browser, &tile), "https://mail.example/inbox");
    assert_eq!(reloads(&browser, &tile), 0);
    browser.keys(cx, "cmd-1");
    assert_eq!(url_of(&browser, &tile), "https://mail.example/inbox");
    assert_eq!(reloads(&browser, &tile), 1);
}

#[gpui::test]
fn a_held_number_key_resets_the_shown_tile_once(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let start = browser.active();
    let tile = pinned_tile(&browser, cx, "https://mail.example/inbox");
    browser.act(cx, Action::ActivateTab { tab: start });
    browser.keys(cx, "cmd-1");
    browse(&browser, cx, &tile, "https://mail.example/thread/42");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    press(&mut visual, "cmd-1", false);
    assert_eq!(url_of(&browser, &tile), "https://mail.example/inbox");
    browse(&browser, cx, &tile, "https://mail.example/thread/43");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    for _ in 0..3 {
        press(&mut visual, "cmd-1", true);
    }
    assert_eq!(url_of(&browser, &tile), "https://mail.example/thread/43");
    assert_eq!(reloads(&browser, &tile), 0);
}

#[gpui::test]
fn a_number_key_on_another_tab_only_switches_to_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = pinned_tile(&browser, cx, "https://mail.example/inbox");
    let second = pinned_tile(&browser, cx, "https://cal.example/week");
    browse(&browser, cx, &second, "https://cal.example/day/3");
    browser.keys(cx, "cmd-1");
    assert_eq!(browser.active(), first);
    browser.keys(cx, "cmd-2");
    assert_eq!(browser.active(), second);
    assert_eq!(url_of(&browser, &second), "https://cal.example/day/3");
    assert_eq!(reloads(&browser, &second), 0);
    browser.keys(cx, "cmd-2");
    assert_eq!(url_of(&browser, &second), "https://cal.example/week");
}

#[gpui::test]
fn the_last_tab_key_resets_the_shown_pinned_row_too(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let start = browser.active();
    pinned_tile(&browser, cx, "https://mail.example/inbox");
    pin(&browser, cx, &start, TabPin::Row);
    browser.act(cx, Action::ActivateTab { tab: start.clone() });
    let home = url_of(&browser, &start);
    browse(&browser, cx, &start, "https://example.com/docs/elsewhere");
    browser.keys(cx, "cmd-9");
    assert_eq!(browser.active(), start);
    assert_eq!(url_of(&browser, &start), home);
}

#[gpui::test]
fn a_number_key_on_the_shown_unpinned_tab_does_nothing(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let start = browser.active();
    browser.keys(cx, "cmd-1");
    browser.keys(cx, "cmd-1");
    assert_eq!(browser.active(), start);
    assert_eq!(url_of(&browser, &start), "https://example.com/docs/start");
    assert_eq!(reloads(&browser, &start), 0);
}

#[gpui::test]
fn a_number_key_back_to_a_tile_under_the_command_bar_only_switches_to_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let start = browser.active();
    let tile = pinned_tile(&browser, cx, "https://mail.example/inbox");
    browser.act(cx, Action::ActivateTab { tab: start });
    browser.keys(cx, "cmd-1");
    assert_eq!(browser.active(), tile);
    assert_eq!(reloads(&browser, &tile), 0);
    browse(&browser, cx, &tile, "https://mail.example/thread/42");
    for opens_the_bar in ["cmd-t", "cmd-l"] {
        browser.keys(cx, opens_the_bar);
        assert!(
            browser.view(cx, |v| v.panel.is_open()),
            "{opens_the_bar} opens the bar over the tile"
        );
        browser.keys(cx, "cmd-1");
        assert_eq!(browser.active(), tile);
        assert!(
            !browser.view(cx, |v| v.panel.is_open()),
            "{opens_the_bar} then cmd-1 closes the bar"
        );
        assert_eq!(url_of(&browser, &tile), "https://mail.example/thread/42");
        assert_eq!(reloads(&browser, &tile), 0);
    }
    browser.keys(cx, "cmd-1");
    assert_eq!(url_of(&browser, &tile), "https://mail.example/inbox");
}
