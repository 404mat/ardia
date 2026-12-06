use std::time::Duration;

use ardia_state::windows::Popover;
use ardia_state::{Action, NewTab};
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

use super::support::Browser;
use super::usage_sharing::sharing_on;
use crate::UiHost;
use crate::msg::Msg;

fn peeking(browser: &Browser) -> bool {
    browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .chrome
        .sidebar_peeking
}

fn hide_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.dock.snap(0.0))
        .expect("open");
    browser.redraw(cx);
}

fn peek_then_leave(
    browser: &Browser,
    cx: &mut TestAppContext,
    while_out: impl FnOnce(&Browser, &mut TestAppContext),
) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(false), window, cx);
            view.handle(Msg::EdgeHover(true), window, cx);
        })
        .expect("open");
    cx.run_until_parked();
    assert!(peeking(browser));
    while_out(browser, cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(false), window, cx);
        })
        .expect("open");
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    browser.redraw(cx);
}

fn settles(browser: &Browser, cx: &mut TestAppContext) {
    browser.redraw(cx);
    cx.executor().advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    browser.redraw(cx);
}

fn peek_out(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(false), window, cx);
            view.handle(Msg::EdgeHover(true), window, cx);
            view.peek.snap(1.0);
        })
        .expect("open");
    browser.redraw(cx);
    assert!(peeking(browser));
}

fn put_sidebar_on(browser: &Browser, cx: &mut TestAppContext, side: &str) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("sidebarSide", side),
            from_sync: false,
        },
    );
}

fn drag_the_edge_of(
    browser: &Browser,
    cx: &mut TestAppContext,
    panel: &'static str,
    trailing: bool,
    press_outside: bool,
    by: f32,
) {
    let bounds = browser.bounds(cx, panel).expect("the sidebar");
    let handle = browser
        .bounds(cx, "sidebar-resize")
        .expect("the sidebar has a resize edge");
    let edge = if trailing {
        bounds.origin.x
    } else {
        bounds.origin.x + bounds.size.width
    };
    assert!(
        handle.origin.x < edge && handle.origin.x + handle.size.width > edge,
        "the resize edge straddles the sidebar's edge"
    );
    let before = browser.state().settings.sidebar_width;
    let inward = if trailing { 2.0 } else { -2.0 };
    let offset = if press_outside { -inward } else { inward };
    let from = point(edge + px(offset), handle.center().y);
    let to = point(from.x + px(by), from.y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(from, None, Modifiers::none());
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        point(from.x + px(by / 2.0), from.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    let after = browser.state().settings.sidebar_width;
    let grew = if trailing { -by } else { by };
    assert!(
        (after - before - f64::from(grew)).abs() < 1.0,
        "dragging the edge by {by} took the width from {before} to {after}"
    );
    let resized = browser.bounds(cx, panel).expect("the sidebar");
    assert!((f32::from(resized.size.width) - after as f32).abs() < 1.0);
}

fn drag_the_floating_edge(
    browser: &Browser,
    cx: &mut TestAppContext,
    tag: &str,
    side: &str,
    frame: u32,
    by: f32,
) {
    let sharing = sharing_on(tag);
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(
            0x4200_0200 as *mut std::ffi::c_void,
        )),
        None,
    );
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("pageFrame", frame),
            from_sync: false,
        },
    );
    put_sidebar_on(browser, cx, side);
    hide_sidebar(browser, cx);
    peek_out(browser, cx);
    let trailing = side == "right";
    let panel = browser
        .bounds(cx, "peek-sidebar")
        .expect("the floating sidebar");
    let (edge, outward) = if trailing {
        (panel.origin.x, -1.0)
    } else {
        (panel.origin.x + panel.size.width, 1.0)
    };
    let y = panel.center().y;
    assert_eq!(
        cx.hit_test_native_view(browser.handle.into(), point(edge + px(2.0 * outward), y)),
        None,
        "the page doesn't take the pointer on the edge's page-side half, so the resize cursor shows"
    );
    assert!(
        cx.hit_test_native_view(browser.handle.into(), point(edge + px(10.0 * outward), y))
            .is_some(),
        "the page takes the pointer past the edge"
    );
    drag_the_edge_of(browser, cx, "peek-sidebar", trailing, false, by);
    assert!(peeking(browser), "the floating sidebar stayed out");
    drag_the_edge_of(browser, cx, "peek-sidebar", trailing, true, by / 3.0);
    assert!(peeking(browser), "the floating sidebar stayed out");
    assert_eq!(sharing.take_one("sidebar_peek_resizes"), 2);
}

#[gpui::test]
fn dragging_the_floating_left_sidebar_edge_resizes_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    drag_the_floating_edge(&browser, cx, "floating-resize-left", "left", 9, 60.0);
}

#[gpui::test]
fn dragging_the_floating_right_sidebar_edge_resizes_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    drag_the_floating_edge(&browser, cx, "floating-resize-right", "right", 9, -60.0);
}

#[gpui::test]
fn dragging_the_floating_right_sidebar_edge_resizes_it_without_a_page_frame(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    drag_the_floating_edge(
        &browser,
        cx,
        "floating-resize-right-frameless",
        "right",
        0,
        -60.0,
    );
}

#[gpui::test]
fn dragging_the_docked_sidebar_edge_still_resizes_it_on_either_side(cx: &mut TestAppContext) {
    for (side, by) in [("left", -20.0), ("right", 20.0)] {
        let browser = Browser::open(cx);
        put_sidebar_on(&browser, cx, side);
        browser.redraw(cx);
        drag_the_edge_of(&browser, cx, "sidebar", side == "right", false, by);
    }
}

#[gpui::test]
fn double_clicking_the_floating_sidebar_edge_resets_its_width(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    drag_the_floating_edge(&browser, cx, "floating-resize-reset", "left", 9, 60.0);
    assert!(browser.state().settings.sidebar_width > 240.0);
    let handle = browser
        .bounds(cx, "sidebar-resize")
        .expect("the floating sidebar has a resize edge");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: handle.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    visual.simulate_event(gpui::MouseUpEvent {
        button: MouseButton::Left,
        position: handle.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    visual.run_until_parked();
    assert_eq!(
        browser.state().settings.sidebar_width,
        f64::from(ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH)
    );
}

#[gpui::test]
fn resizing_the_floating_sidebar_past_its_edge_keeps_it_out(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    hide_sidebar(&browser, cx);
    peek_then_leave(&browser, cx, |browser, cx| {
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.handle(Msg::SidebarWidth(420.0), window, cx);
            })
            .expect("open");
        cx.run_until_parked();
    });
    assert!(peeking(&browser), "the peek closed mid-resize");
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::SidebarResized, window, cx);
        })
        .expect("open");
    settles(&browser, cx);
    assert!(!peeking(&browser));
}

#[gpui::test]
fn the_downloads_popover_keeps_the_floating_sidebar_out(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    hide_sidebar(&browser, cx);
    peek_then_leave(&browser, cx, |browser, cx| {
        browser.act(
            cx,
            Action::SetPopover {
                window: browser.window.clone(),
                popover: Some(Popover::Downloads),
            },
        );
    });
    assert!(peeking(&browser), "the peek closed under Downloads");
    browser.act(
        cx,
        Action::SetPopover {
            window: browser.window.clone(),
            popover: None,
        },
    );
    settles(&browser, cx);
    assert!(!peeking(&browser));
}

#[gpui::test]
fn site_controls_hold_the_peek_only_with_the_address_field_in_the_sidebar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetPopover {
            window: browser.window.clone(),
            popover: Some(Popover::SiteControls),
        },
    );
    assert!(!browser.view(cx, |view| view.peek_holders().popover));
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    assert!(browser.view(cx, |view| view.peek_holders().popover));
}

#[gpui::test]
fn an_empty_window_floats_the_hidden_sidebar_out_and_holds_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    hide_sidebar(&browser, cx);
    assert!(!peeking(&browser));
    let blank = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab::default(),
        })
        .expect("a new tab")
        .tab
        .expect("a tab id");
    let first = browser
        .state()
        .view_tabs(browser.window.as_str(), None)
        .iter()
        .find(|t| t.id != blank)
        .map(|t| t.id.clone())
        .expect("the first tab");
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![first],
            last_closes_window: false,
        },
    );
    settles(&browser, cx);
    assert!(
        peeking(&browser),
        "an empty window did not show the sidebar"
    );
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(true), window, cx);
            view.handle(Msg::EdgeHover(false), window, cx);
        })
        .expect("open");
    settles(&browser, cx);
    assert!(peeking(&browser), "the empty window's peek closed");
    browser.act(
        cx,
        Action::Navigate {
            tab: blank,
            input: "https://example.com/next".into(),
        },
    );
    settles(&browser, cx);
    assert!(
        !peeking(&browser),
        "the peek stayed after the window got a page"
    );
}

#[gpui::test]
fn the_revealed_sidebar_sits_above_an_open_peek(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let other = browser.active();
    let front = browser.new_tab(cx, "https://under-peek.test/");
    browser.act(cx, Action::ActivateTab { tab: front });
    hide_sidebar(&browser, cx);
    browser.act(
        cx,
        Action::OpenPeek {
            window: browser.window.clone(),
            url: "https://peek-under-sidebar.test".into(),
            source: None,
        },
    );
    browser.open_peek_fully(cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(false), window, cx);
            view.handle(Msg::EdgeHover(true), window, cx);
            view.peek.snap(1.0);
        })
        .expect("open");
    browser.redraw(cx);
    assert!(peeking(&browser));
    let row_selector: &'static str = format!("tab-row:{}", other.as_str()).leak();
    let row = browser
        .bounds(cx, row_selector)
        .expect("the other tab's row in the revealed sidebar");
    let overlay = browser.bounds(cx, "peek-overlay").expect("the Peek");
    let inside = gpui::point(row.right() - crate::scale::px(12.), row.center().y);
    assert!(
        overlay.contains(&inside),
        "the row lies over the Peek there: {row:?} {overlay:?}"
    );
    cx.executor().advance_clock(super::support::CLICK_REACH);
    browser.redraw(cx);
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(inside, gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        browser
            .state()
            .active_tab(browser.window.as_str())
            .map(|t| t.id.clone()),
        Some(other),
        "a click on the revealed sidebar's row reaches the row, not the Peek under it"
    );
}

fn peek_hovered(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |view, _, _| view.ui.peek_hover)
        .expect("open")
}

fn move_to(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
}

#[gpui::test]
fn leaving_the_window_from_the_floating_sidebar_lets_it_close(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let page = browser.bounds(cx, "page").expect("the page").center();
    hide_sidebar(&browser, cx);
    assert!(browser.bounds(cx, "sidebar").is_none());
    move_to(&browser, cx, page);
    move_to(&browser, cx, point(px(1.), page.y));
    assert!(
        peeking(&browser),
        "moving to the edge floats the sidebar out"
    );
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.peek.snap(1.0);
            window.refresh();
            cx.notify();
        })
        .expect("open");
    browser.redraw(cx);
    let inside = browser
        .bounds(cx, "peek-sidebar")
        .expect("the floating sidebar")
        .center();
    move_to(&browser, cx, inside);
    browser.redraw(cx);
    assert!(
        peek_hovered(&browser, cx),
        "the pointer rests on the sidebar"
    );

    crate::sidebar::motion_clock::step_by_hand();
    VisualTestContext::from_window(browser.handle.into(), cx).simulate_event(
        gpui::MouseExitEvent {
            position: inside,
            ..Default::default()
        },
    );
    let mut rehovered = false;
    let step = Duration::from_millis(20);
    for _ in 0..60 {
        crate::sidebar::motion_clock::advance(step);
        cx.executor().advance_clock(step);
        browser.redraw(cx);
        rehovered |= peek_hovered(&browser, cx);
    }
    let closed = !peeking(&browser) && browser.bounds(cx, "peek-sidebar").is_none();
    crate::sidebar::motion_clock::run_freely();
    assert!(
        !rehovered,
        "a repaint after the pointer left the window hovered the floating sidebar again"
    );
    assert!(
        closed,
        "the floating sidebar closes once the pointer leaves the window"
    );
}
