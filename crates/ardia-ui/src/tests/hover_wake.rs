use std::time::Duration;

use ardia_state::TabId;
use gpui::{Modifiers, TestAppContext, VisualTestContext};

use super::support::Browser;
use crate::mock::HostCall;
use crate::sidebar::hover_wake::HOVER_WAKE_MS;

fn selector(tab: &TabId) -> &'static str {
    Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str())
}

fn wakes(browser: &Browser) -> Vec<TabId> {
    browser
        .host
        .take_calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::WakeOnHover(tab) => Some(tab),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn a_row_wakes_its_tab_only_once_the_pointer_rests_on_it_and_leaving_first_cancels_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let first = browser.new_tab(cx, "https://example.org/");
    let second = browser.new_tab(cx, "https://example.net/");
    browser.settle_rows(cx);
    let row = browser.bounds(cx, selector(&first)).expect("the row");
    let other = browser.bounds(cx, selector(&second)).expect("the row");
    let below = other.bottom_left() + gpui::point(gpui::px(0.), gpui::px(400.));
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    browser.host.take_calls();
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS - 10));
    visual.run_until_parked();
    visual.simulate_mouse_move(other.center(), None, Modifiers::none());
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS - 10));
    visual.run_until_parked();
    visual.simulate_mouse_move(below, None, Modifiers::none());
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS * 4));
    visual.run_until_parked();
    assert_eq!(
        wakes(&browser),
        Vec::<TabId>::new(),
        "passing over rows wakes nothing"
    );
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        row.center() + gpui::point(gpui::px(2.), gpui::px(0.)),
        None,
        Modifiers::none(),
    );
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS));
    visual.run_until_parked();
    assert_eq!(
        wakes(&browser),
        vec![first.clone()],
        "resting on it wakes it once"
    );
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS * 4));
    visual.run_until_parked();
    assert_eq!(wakes(&browser), Vec::<TabId>::new());
}

fn row_hovered(browser: &Browser, tab: &TabId) -> bool {
    crate::sidebar::row_look::is_hovered(browser.window.as_str(), tab.as_str())
}

#[gpui::test]
fn a_quick_pass_while_the_rows_are_still_arriving_wakes_nothing(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..6)
        .map(|index| browser.new_tab(cx, &format!("https://row-{index}.example/")))
        .collect();
    browser.host.take_calls();
    let step = Duration::from_millis(20);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    for tab in tabs.iter().rev() {
        let Some(row) = visual.debug_bounds(selector(tab)) else {
            continue;
        };
        visual.simulate_mouse_move(row.center(), None, Modifiers::none());
        crate::sidebar::motion_clock::advance(step);
        visual.executor().advance_clock(step);
        visual.run_until_parked();
    }
    let content = visual
        .debug_bounds("content-card")
        .expect("the page")
        .center();
    visual.simulate_mouse_move(content, None, Modifiers::none());
    for _ in 0..40 {
        crate::sidebar::motion_clock::advance(step);
        visual.executor().advance_clock(step);
        visual.run_until_parked();
    }
    crate::sidebar::motion_clock::run_freely();
    assert_eq!(
        wakes(&browser),
        Vec::<TabId>::new(),
        "a quick pass wakes nothing"
    );
    assert!(
        tabs.iter().all(|tab| !row_hovered(&browser, tab)),
        "no row keeps its hover after the pointer left"
    );
}

#[gpui::test]
fn a_row_folded_away_under_a_resting_pointer_never_wakes_its_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://example.org/");
    let other = browser.new_tab(cx, "https://example.net/");
    browser.act(
        cx,
        ardia_state::actions::Action::CreateGroup {
            tabs: vec![tab.clone(), other],
            name: "Fold".into(),
        },
    );
    browser.settle_rows(cx);
    let group = browser
        .state()
        .groups
        .values()
        .find(|group| group.tab_ids.contains(&tab))
        .map(|group| group.id.clone())
        .expect("the group");
    let row = browser.bounds(cx, selector(&tab)).expect("the row");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    browser.host.take_calls();
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS / 3));
    visual.run_until_parked();
    crate::UiHost::dispatch(
        browser.host.as_ref(),
        ardia_state::actions::Action::UpdateGroup {
            group,
            patch: ardia_state::actions::GroupPatch {
                collapsed: Some(true),
                ..Default::default()
            },
        },
    );
    visual.run_until_parked();
    browser.settle_rows(&mut visual);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS * 4));
    visual.run_until_parked();
    assert!(
        visual.debug_bounds(selector(&tab)).is_none(),
        "the row is folded away"
    );
    assert!(
        !wakes(&browser).contains(&tab),
        "a row no longer drawn under the pointer isn't resting there"
    );
    assert!(!row_hovered(&browser, &tab), "nor does it keep its hover");
}

#[gpui::test]
fn a_rest_timer_that_comes_due_before_the_pointer_moves_are_delivered_wakes_nothing(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let first = browser.new_tab(cx, "https://example.org/");
    let second = browser.new_tab(cx, "https://example.net/");
    browser.settle_rows(cx);
    let row = browser.bounds(cx, selector(&first)).expect("the row");
    let other = browser.bounds(cx, selector(&second)).expect("the row");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    browser.host.take_calls();
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    browser.host.set_live_pointer(Some(other.center()));
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS * 2));
    visual.run_until_parked();
    assert_eq!(
        wakes(&browser),
        Vec::<TabId>::new(),
        "the pointer had already moved on while its moves were still queued"
    );
    visual.simulate_mouse_move(other.center(), None, Modifiers::none());
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS));
    visual.run_until_parked();
    assert_eq!(
        wakes(&browser),
        vec![second.clone()],
        "the row it really rests on wakes"
    );
    browser.host.set_live_pointer(None);
}

#[gpui::test]
fn a_row_that_slides_under_a_still_pointer_wakes_only_once_the_pointer_moves(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..3)
        .map(|index| browser.new_tab(cx, &format!("https://slide-{index}.example/")))
        .collect();
    browser.settle_rows(cx);
    let resting = tabs[1].clone();
    let row = browser.bounds(cx, selector(&resting)).expect("the row");
    let pointer = row.center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(pointer, None, Modifiers::none());
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS * 2));
    visual.run_until_parked();
    browser.host.take_calls();
    crate::UiHost::dispatch(
        browser.host.as_ref(),
        ardia_state::actions::Action::CloseTabs {
            tabs: vec![resting.clone()],
            last_closes_window: false,
        },
    );
    visual.run_until_parked();
    browser.settle_rows(&mut visual);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS * 4));
    visual.run_until_parked();
    let arrived = tabs
        .iter()
        .filter(|tab| **tab != resting)
        .find(|tab| {
            visual
                .debug_bounds(selector(tab))
                .is_some_and(|bounds| bounds.contains(&pointer))
        })
        .cloned()
        .expect("another row slid under the pointer");
    assert_eq!(
        wakes(&browser),
        Vec::<TabId>::new(),
        "a row that slides under a pointer that never moved isn't being pointed at"
    );
    visual.simulate_mouse_move(
        pointer + gpui::point(gpui::px(2.), gpui::px(0.)),
        None,
        Modifiers::none(),
    );
    visual
        .executor()
        .advance_clock(Duration::from_millis(HOVER_WAKE_MS));
    visual.run_until_parked();
    assert_eq!(
        wakes(&browser),
        vec![arrived],
        "moving onto it and resting there wakes it"
    );
}
