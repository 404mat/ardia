use gpui::{TestAppContext, point, px};
use state::TabId;

use super::support::{Browser, bar_open, id_selector, leak, send_and_park};
use crate::mock::HostCall;
use crate::msg::Msg;
use crate::omnibox::PanelMsg;

fn command_row(browser: &Browser, cx: &mut TestAppContext, query: &str, title: &str) -> usize {
    browser.keys(cx, "cmd-l");
    browser.typed(cx, query);
    browser.redraw(cx);
    browser.view(cx, |view| {
        view.panel
            .result
            .items
            .iter()
            .position(|item| crate::omnibox::labels::suggestion_labels(item).0 == title)
            .unwrap_or_else(|| panic!("the bar offers {title}"))
    })
}

pub(super) fn pick_command(browser: &Browser, cx: &mut TestAppContext, title: &str) {
    let row = command_row(browser, cx, title, title);
    let chosen = browser.view(cx, |view| view.panel.selected);
    for _ in chosen.unwrap_or(0)..row {
        browser.keys(cx, "down");
    }
    browser.keys(cx, "enter");
    browser.redraw(cx);
}

fn split_row(tab: &TabId) -> &'static str {
    id_selector("menu-splitWith", tab.as_str())
}

fn split_of(browser: &Browser, tab: &TabId) -> Vec<TabId> {
    browser
        .state()
        .split_of(tab.as_str())
        .map(|split| split.tab_ids())
        .unwrap_or_default()
}

fn listed(browser: &Browser, cx: &mut TestAppContext, anchor: &TabId) -> Vec<TabId> {
    let mut rows: Vec<(gpui::Pixels, TabId)> = browser
        .state()
        .view_tabs(browser.window.as_str(), None)
        .into_iter()
        .filter(|tab| tab.id != *anchor)
        .map(|tab| (browser.drawn(cx, split_row(&tab.id)).top(), tab.id.clone()))
        .collect();
    rows.sort_by(|a, b| a.0.partial_cmp(&b.0).expect("real positions"));
    rows.into_iter().map(|(_, tab)| tab).collect()
}

fn menu_shown(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.redraw(cx);
    browser.bounds(cx, "context-menu").is_some()
}

fn three_tabs(cx: &mut TestAppContext) -> (Browser, [TabId; 3]) {
    let browser = Browser::open(cx);
    let tabs = ["one", "two", "three"]
        .map(|name| browser.new_tab(cx, &format!("https://{name}.example/")));
    (browser, tabs)
}

#[gpui::test]
fn split_view_with_tab_lists_the_tabs_where_the_bar_was_and_enter_picks_one(
    cx: &mut TestAppContext,
) {
    let (browser, [one, two, three]) = three_tabs(cx);
    browser.keys(cx, "cmd-l");
    browser.redraw(cx);
    let field = browser
        .bounds(cx, "command-field")
        .expect("the bar's field");
    browser.keys(cx, "escape");
    pick_command(&browser, cx, "Split View with Tab…");
    assert!(!bar_open(&browser, cx));
    let menu = browser
        .bounds(cx, "context-menu")
        .expect("the tabs to pick from");
    assert!(menu.top() >= field.bottom() && menu.top() < field.bottom() + px(40.));
    assert!(menu.left() <= field.left());
    assert!(browser.bounds(cx, split_row(&one)).is_some());
    assert!(browser.bounds(cx, split_row(&two)).is_some());
    assert!(browser.bounds(cx, split_row(&three)).is_none());
    let second = listed(&browser, cx, &three)[1].clone();
    browser.keys(cx, "down");
    browser.keys(cx, "down");
    browser.keys(cx, "enter");
    assert_eq!(split_of(&browser, &three), [three, second]);
    assert!(!menu_shown(&browser, cx));
}

#[gpui::test]
fn a_click_picks_the_tab_to_split_with(cx: &mut TestAppContext) {
    let (browser, [one, _, three]) = three_tabs(cx);
    let row = command_row(&browser, cx, "split view with", "Split View with Tab…");
    browser.click(cx, leak(format!("suggestion-{row}")));
    browser.click(cx, split_row(&one));
    assert_eq!(split_of(&browser, &three), [three, one]);
    assert!(!menu_shown(&browser, cx));
}

#[gpui::test]
fn escape_and_a_press_outside_close_a_command_menu_without_picking(cx: &mut TestAppContext) {
    let (browser, [_, _, three]) = three_tabs(cx);
    for outside in [false, true] {
        pick_command(&browser, cx, "Split View with Tab…");
        assert!(menu_shown(&browser, cx));
        browser.keys(cx, "down");
        if outside {
            browser.click_at(cx, point(px(900.), px(700.)));
        } else {
            browser.keys(cx, "escape");
        }
        assert!(!menu_shown(&browser, cx), "outside press: {outside}");
        assert!(split_of(&browser, &three).is_empty());
        browser.keys(cx, "enter");
        assert!(split_of(&browser, &three).is_empty());
    }
}

#[gpui::test]
fn picking_a_tab_that_closed_meanwhile_splits_with_no_other_tab(cx: &mut TestAppContext) {
    let (browser, [_, _, three]) = three_tabs(cx);
    pick_command(&browser, cx, "Split View with Tab…");
    let first = listed(&browser, cx, &three)[0].clone();
    browser.keys(cx, "down");
    browser.close_tabs(cx, vec![first]);
    assert!(menu_shown(&browser, cx));
    browser.keys(cx, "enter");
    assert!(split_of(&browser, &three).is_empty());
    assert!(!menu_shown(&browser, cx));
}

#[gpui::test]
fn move_tab_to_profile_lists_the_profiles_and_moves_the_tab(cx: &mut TestAppContext) {
    let (browser, [_, _, three]) = three_tabs(cx);
    let home = browser.profile();
    browser.create_profile(cx, "Work", None);
    browser.switch_profile(cx, &home);
    browser.activate_tab(cx, &three);
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|id| **id != home)
        .expect("the new profile")
        .clone();
    pick_command(&browser, cx, "Move Tab to Profile…");
    browser.click(cx, id_selector("menu-moveTo", work.as_str()));
    let moved = browser
        .state()
        .tab(three.as_str())
        .unwrap()
        .profile_id
        .clone();
    assert_eq!(moved, work);
    assert!(!menu_shown(&browser, cx));
}

#[gpui::test]
fn a_host_with_system_menus_shows_the_choices_there_only(cx: &mut TestAppContext) {
    let (browser, [one, _, three]) = three_tabs(cx);
    browser
        .host
        .set_menu_pick(Some(Some(format!("splitWith:{one}"))));
    let before = browser.host.calls().len();
    pick_command(&browser, cx, "Split View with Tab…");
    let shown = browser
        .host
        .calls()
        .into_iter()
        .skip(before)
        .filter(|call| matches!(call, HostCall::ShowMenu(items) if items.iter().all(|item| item.id.starts_with("splitWith:"))))
        .count();
    assert_eq!(shown, 1);
    assert!(!menu_shown(&browser, cx));
    assert_eq!(split_of(&browser, &three), [three, one]);
}

#[gpui::test]
fn the_bars_add_menu_opens_once_whichever_host_draws_it(cx: &mut TestAppContext) {
    let (browser, _) = three_tabs(cx);
    let at = point(px(400.), px(200.));
    for system_menus in [false, true] {
        browser.host.set_menu_pick(system_menus.then_some(None));
        browser.keys(cx, "cmd-l");
        browser.host.take_calls();
        send_and_park(&browser, cx, Msg::Panel(PanelMsg::AddMenu(Some(at))));
        let shown = browser
            .host
            .take_calls()
            .into_iter()
            .filter(|call| matches!(call, HostCall::ShowMenu(_)))
            .count();
        assert_eq!(shown, usize::from(system_menus));
        assert_eq!(
            browser.view(cx, |view| view.panel.add_menu),
            (!system_menus).then_some(at)
        );
        send_and_park(&browser, cx, Msg::Panel(PanelMsg::AddMenu(None)));
        browser.keys(cx, "escape");
    }
}

#[gpui::test]
fn a_command_menu_keeps_its_original_host_across_redraws(cx: &mut TestAppContext) {
    for native_at_open in [false, true] {
        for native_at_redraw in [false, true] {
            let (browser, [one, _, three]) = three_tabs(cx);
            browser.host.set_menu_pick(native_at_open.then_some(None));
            browser.host.take_calls();
            pick_command(&browser, cx, "Split View with Tab…");
            assert_eq!(menu_shown(&browser, cx), !native_at_open);
            browser.host.set_menu_pick(native_at_redraw.then_some(None));
            assert_eq!(menu_shown(&browser, cx), !native_at_open);
            let shown = browser
                .host
                .take_calls()
                .iter()
                .filter(|call| matches!(call, HostCall::ShowMenu(_)))
                .count();
            assert_eq!(shown, usize::from(native_at_open));
            assert!(split_of(&browser, &three).is_empty());
            if !native_at_open {
                browser.click(cx, split_row(&one));
                assert_eq!(split_of(&browser, &three), [three, one]);
            }
        }
    }
}
