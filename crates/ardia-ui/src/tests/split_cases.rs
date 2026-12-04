use ardia_state::model::TabPin;
use ardia_state::{Action, NewTab, TabId};
use gpui::{Modifiers, MouseButton, Point, TestAppContext, VisualTestContext, point, px};

use super::support::Browser;
use crate::UiHost;

fn selector(prefix: &str, id: &str) -> &'static str {
    Box::leak(format!("{prefix}:{id}").into_boxed_str())
}

fn order(browser: &Browser) -> Vec<TabId> {
    browser
        .state()
        .window(browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default()
}

fn blank_tab(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let outcome = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                background: true,
                ..NewTab::default()
            },
        })
        .expect("a blank tab");
    cx.run_until_parked();
    outcome.tab.expect("a tab id")
}

fn tabs(browser: &Browser, cx: &mut TestAppContext, count: usize) -> Vec<TabId> {
    let tabs = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://t{i}.test/")))
        .collect();
    browser.settle_rows(cx);
    tabs
}

fn split(browser: &Browser, cx: &mut TestAppContext, panes: &[TabId]) {
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: panes.to_vec(),
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
}

fn pin_rows(browser: &Browser, cx: &mut TestAppContext, tabs: &[TabId]) {
    browser.act(
        cx,
        Action::PinTabs {
            tabs: tabs.to_vec(),
            pin: Some(TabPin::Row),
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
}

fn panes_of(browser: &Browser, tab: &TabId) -> Option<Vec<TabId>> {
    browser.state().split_of(tab.as_str()).map(|s| s.tab_ids())
}

fn row(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> gpui::Bounds<gpui::Pixels> {
    browser
        .bounds(cx, selector("tab-row", tab.as_str()))
        .unwrap_or_else(|| panic!("row {tab:?} is on screen"))
}

fn chip(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> gpui::Bounds<gpui::Pixels> {
    browser
        .bounds(cx, selector("split-pane", tab.as_str()))
        .unwrap_or_else(|| panic!("pane chip {tab:?} is on screen"))
}

fn hover(browser: &Browser, cx: &mut TestAppContext, at: Point<gpui::Pixels>) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn lift(visual: &mut VisualTestContext, from: Point<gpui::Pixels>, by: Point<gpui::Pixels>) {
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(from + by, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn glide(visual: &mut VisualTestContext, to: Point<gpui::Pixels>) {
    for _ in 0..2 {
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
}

fn release(visual: &mut VisualTestContext, at: Point<gpui::Pixels>) {
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn down(by: f32) -> Point<gpui::Pixels> {
    point(px(0.), px(by))
}

fn owner_split(browser: &Browser, cx: &mut TestAppContext) -> (TabId, TabId, Vec<TabId>) {
    let list = tabs(browser, cx, 4);
    let first = blank_tab(browser, cx);
    let second = blank_tab(browser, cx);
    split(browser, cx, &[first.clone(), second.clone()]);
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    browser.settle_rows(cx);
    (first, second, list)
}

fn close_pane(browser: &Browser, cx: &mut TestAppContext, pane: &TabId) {
    let at = chip(browser, cx, pane);
    hover(browser, cx, at.center());
    browser.click(cx, selector("split-pane-close", pane.as_str()));
    browser.redraw(cx);
}

fn hero(browser: &Browser) -> Option<TabId> {
    crate::omnibox::hero::hero_shown(&browser.state(), browser.window.as_str())
}

#[gpui::test]
fn an_empty_pinned_pane_closes_from_its_close_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    close_pane(&browser, cx, &second);
    let state = browser.state();
    assert!(
        state.tab(second.as_str()).is_none(),
        "the empty pane closed"
    );
    assert!(
        state.split_of(first.as_str()).is_none(),
        "a lone pane is no split"
    );
    assert_eq!(browser.active(), first, "the other pane stays shown");
    assert!(
        state
            .tab(first.as_str())
            .is_some_and(|t| t.pin.as_ref().is_some_and(TabPin::is_row)),
        "the other pane stays pinned"
    );
}

#[gpui::test]
fn an_empty_list_pane_closes_from_its_close_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    close_pane(&browser, cx, &second);
    let state = browser.state();
    assert!(state.tab(second.as_str()).is_none());
    assert!(state.split_of(first.as_str()).is_none());
    assert_eq!(browser.active(), first);
}

#[gpui::test]
fn the_shown_empty_pane_closes_from_its_close_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    browser.act(
        cx,
        Action::ActivateTab {
            tab: second.clone(),
        },
    );
    browser.redraw(cx);
    close_pane(&browser, cx, &second);
    let state = browser.state();
    assert!(state.tab(second.as_str()).is_none());
    assert_eq!(browser.active(), first, "the pane beside it comes forward");
    assert!(hero(&browser).is_none() || state.split_of(first.as_str()).is_none());
}

#[gpui::test]
fn pressing_a_pane_close_does_not_show_that_pane(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    let at = chip(&browser, cx, &second);
    hover(&browser, cx, at.center());
    let close = browser
        .bounds(cx, selector("split-pane-close", second.as_str()))
        .expect("the close button shows on hover");
    cx.executor().advance_clock(super::support::CLICK_REACH);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(close.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(browser.active(), first, "the press alone switches nothing");
    release(&mut visual, close.center());
}

#[gpui::test]
fn a_dragged_split_row_ghost_shows_its_panes_not_a_count(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let t = tabs(&browser, cx, 4);
    split(&browser, cx, &[t[1].clone(), t[2].clone()]);
    let id = browser
        .state()
        .split_of(t[1].as_str())
        .map(|s| s.id.clone())
        .expect("a split");
    let r = browser
        .bounds(cx, selector("split-row", id.as_str()))
        .expect("the split row");
    let onto = row(&browser, cx, &t[3]);
    let edge = point(r.center().x, r.bottom() - px(1.));
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    lift(&mut visual, edge, down(14.));
    glide(&mut visual, onto.center());
    let panes = crate::sidebar::drag::with_drag(browser.window.as_str(), |s| {
        s.ghost.as_ref().map(|g| {
            matches!(
                &g.art,
                Some(crate::sidebar::drag::GhostArt::Panes(p)) if p.panes.len() == 2
            )
        })
    });
    assert_eq!(
        panes,
        Some(true),
        "the ghost is the split row with both panes"
    );
    assert!(
        visual.debug_bounds("drag-ghost-count").is_none(),
        "no count badge on a split ghost"
    );
    release(&mut visual, onto.center());
    assert_eq!(
        panes_of(&browser, &t[1]),
        Some(vec![t[1].clone(), t[2].clone()])
    );
}

#[gpui::test]
fn joining_a_grouped_tab_keeps_the_group_in_place_and_orders_tabs_as_panes(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let t = tabs(&browser, cx, 4);
    browser.act(
        cx,
        Action::CreateGroup {
            tabs: vec![t[1].clone(), t[2].clone()],
            name: "Work".into(),
        },
    );
    let before: Vec<TabId> = order(&browser);
    browser.act(
        cx,
        Action::DropIntoSplit {
            tab: t[3].clone(),
            anchor: t[2].clone(),
            side: ardia_state::splits::SplitSide::Left,
        },
    );
    let after = order(&browser);
    let at = |o: &[TabId], tab: &TabId| o.iter().position(|x| x == tab).expect("listed");
    assert_eq!(
        panes_of(&browser, &t[2]),
        Some(vec![t[3].clone(), t[2].clone()])
    );
    assert_eq!(
        at(&after, &t[1]),
        at(&before, &t[1]),
        "the group stays put: {after:?}"
    );
    assert_eq!(
        at(&after, &t[3]) + 1,
        at(&after, &t[2]),
        "tab order follows the panes: {after:?}"
    );
    assert_eq!(
        browser
            .state()
            .group_of(t[3].as_str())
            .map(|g| g.tab_ids.clone()),
        Some(vec![t[1].clone(), t[3].clone(), t[2].clone()])
    );
}

#[gpui::test]
fn an_empty_pane_dragged_out_of_a_pinned_split_lands_in_the_list(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, list) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    let pane = chip(&browser, cx, &second);
    let onto = row(&browser, cx, &list[1]);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    lift(&mut visual, pane.center(), down(14.));
    let target = onto.center() + down(8.);
    glide(&mut visual, target);
    release(&mut visual, target);
    let state = browser.state();
    assert!(state.split_of(second.as_str()).is_none());
    assert!(state.tab(second.as_str()).is_some_and(|t| t.pin.is_none()));
    assert!(state.tab(first.as_str()).is_some_and(|t| t.pin.is_some()));
}

#[gpui::test]
fn escape_closes_an_empty_pinned_pane(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, second, _) = owner_split(&browser, cx);
    pin_rows(&browser, cx, &[first.clone(), second.clone()]);
    browser.act(
        cx,
        Action::ActivateTab {
            tab: second.clone(),
        },
    );
    browser.redraw(cx);
    browser.keys(cx, "escape");
    let state = browser.state();
    assert!(
        state.tab(second.as_str()).is_none(),
        "Escape closed the empty pane"
    );
    assert!(state.split_of(first.as_str()).is_none());
    assert_eq!(browser.active(), first);
}
