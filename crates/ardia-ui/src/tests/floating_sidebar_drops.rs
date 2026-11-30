use ardia_state::{Action, TabId};
use gpui::AppContext as _;
use gpui::{
    Bounds, InputEvent as _, Modifiers, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, VisualTestContext, point, px,
};

use super::support::{Browser, row_selector};

fn on_page(browser: &Browser) -> bool {
    crate::sidebar::drag::with_drag(browser.window.as_str(), |s| s.on_page)
}

fn preview(browser: &Browser, cx: &mut TestAppContext) -> Option<Bounds<Pixels>> {
    browser.bounds(cx, "pane-drop-preview")
}

fn zone_shown(browser: &Browser, cx: &mut TestAppContext) -> bool {
    on_page(browser) || preview(browser, cx).is_some()
}

fn ghost_drawn(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .bounds(cx, "drag-ghost-face")
        .is_some_and(|ghost| ghost.size.width > px(40.) && ghost.size.height > px(20.))
}

fn press_and_lift(
    browser: &Browser,
    cx: &mut TestAppContext,
    from: Point<Pixels>,
    to: Point<Pixels>,
) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for step in 1..=8 {
        let t = step as f32 / 8.0;
        move_to(
            browser,
            cx,
            point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t),
        );
    }
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "the moves start the drag"
    );
    assert!(
        crate::sidebar::drag::with_drag(browser.window.as_str(), |s| s.lifted),
        "the row is lifted"
    );
}

fn move_to(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.frame(cx);
}

fn release(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
}

fn slide_peek(browser: &Browser, cx: &mut TestAppContext, to: f32) {
    browser
        .handle
        .update(cx, |view, _, _| view.peek.snap(to))
        .expect("the window is open");
    browser.frame(cx);
}

fn three_tabs(browser: &Browser, cx: &mut TestAppContext) -> (TabId, TabId, TabId) {
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    let third = browser.new_tab(cx, "https://third.test/");
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    (first, other, third)
}

fn set_setting(browser: &Browser, cx: &mut TestAppContext, key: &str, value: serde_json::Value) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set(key, value),
            from_sync: false,
        },
    );
}

fn reorder_then_leave_for_the_page(
    browser: &Browser,
    cx: &mut TestAppContext,
    sidebar_selector: &'static str,
    page_selector: &'static str,
    dragged: &TabId,
) {
    let page = browser.bounds(cx, page_selector).expect("the page");
    let sidebar = browser.bounds(cx, sidebar_selector).expect("the sidebar");
    let row = browser
        .bounds(cx, row_selector("tab-row", dragged))
        .expect("the row");
    let along = point(row.center().x, row.center().y + row.size.height);
    assert!(sidebar.contains(&row.center()) && sidebar.contains(&along));
    assert_eq!(
        page.contains(&along),
        sidebar_selector == "peek-sidebar",
        "only the floating sidebar lies over the page"
    );
    press_and_lift(browser, cx, row.center(), along);
    assert!(
        !zone_shown(browser, cx),
        "a reorder inside the sidebar shows no split zone"
    );
    assert!(
        ghost_drawn(browser, cx),
        "the dragged tab stays drawn inside the sidebar"
    );
    let off = if sidebar.center().x < page.center().x {
        point(page.right() - px(24.), page.center().y)
    } else {
        point(page.origin.x + px(24.), page.center().y)
    };
    assert!(page.contains(&off) && !sidebar.contains(&off));
    move_to(browser, cx, off);
    assert!(
        zone_shown(browser, cx) && preview(browser, cx).is_some(),
        "the split zone shows once the tab leaves the sidebar for the page"
    );
    release(browser, cx, off);
    assert!(browser.state().split_of(dragged.as_str()).is_some());
}

#[gpui::test]
fn a_reorder_in_the_floating_sidebar_shows_no_split_zone_until_the_page(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("floating-sidebar-zone-invariant");
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    browser.reveal_floating_sidebar(cx);
    let _ = sharing.taken();
    reorder_then_leave_for_the_page(&browser, cx, "peek-sidebar", "page", &other);
    assert_eq!(
        sharing.take_one("pane_zone_under_floating_sidebar"),
        0,
        "no split zone showed and no split landed under the floating sidebar"
    );
}

#[gpui::test]
fn a_reorder_in_the_floating_right_sidebar_shows_no_split_zone_until_the_page(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    set_setting(&browser, cx, "sidebarSide", "right".into());
    browser.redraw(cx);
    browser.reveal_floating_sidebar(cx);
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let page = browser.bounds(cx, "page").expect("the page");
    assert!(
        sidebar.center().x > page.center().x,
        "the sidebar is on the right"
    );
    reorder_then_leave_for_the_page(&browser, cx, "peek-sidebar", "page", &other);
}

#[gpui::test]
fn a_reorder_in_the_docked_sidebar_shows_no_split_zone_until_the_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    reorder_then_leave_for_the_page(&browser, cx, "sidebar", "page", &other);
}

#[gpui::test]
fn a_reorder_in_the_floating_sidebar_over_an_open_split_shows_no_split_zone_until_the_page(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let (first, other, third) = three_tabs(&browser, cx);
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first.clone(), other],
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser.reveal_floating_sidebar(cx);
    reorder_then_leave_for_the_page(&browser, cx, "peek-sidebar", "split-view", &third);
    let split = browser
        .state()
        .split_of(first.as_str())
        .cloned()
        .expect("the split");
    assert!(
        split.tab_ids().contains(&third),
        "the tab joins the open split"
    );
}

#[gpui::test]
fn the_split_zone_follows_the_sidebar_sliding_away_under_a_still_pointer(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, other, _) = three_tabs(&browser, cx);
    browser.reveal_floating_sidebar(cx);
    let page = browser.bounds(cx, "page").expect("the page");
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    let still = point(sidebar.center().x, page.center().y);
    assert!(sidebar.contains(&still) && page.contains(&still));
    press_and_lift(&browser, cx, row.center(), still);
    assert!(!zone_shown(&browser, cx) && ghost_drawn(&browser, cx));
    slide_peek(&browser, cx, 0.75);
    assert!(
        browser
            .bounds(cx, "peek-sidebar")
            .is_some_and(|s| s.contains(&still)),
        "the sliding sidebar is still under the pointer"
    );
    assert!(
        !zone_shown(&browser, cx) && ghost_drawn(&browser, cx),
        "the zone waits while the sidebar still covers the pointer"
    );
    slide_peek(&browser, cx, 0.0);
    assert!(browser.bounds(cx, "peek-sidebar").is_none());
    let shown = preview(&browser, cx).expect("the zone shows once the sidebar slides away");
    assert!(shown.center().x < page.center().x, "the Left zone shows");
    assert!(on_page(&browser));
    release(&browser, cx, still);
    let split = browser
        .state()
        .split_of(other.as_str())
        .cloned()
        .expect("the release splits the page");
    assert_eq!(split.tab_ids(), vec![other, first]);
}

fn out_and_back_after_the_sidebar_retracts(
    browser: &Browser,
    cx: &mut TestAppContext,
    other: &TabId,
) -> Point<Pixels> {
    browser.reveal_floating_sidebar(cx);
    let page = browser.bounds(cx, "page").expect("the page");
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let row = browser
        .bounds(cx, row_selector("tab-row", other))
        .expect("the row");
    press_and_lift(
        browser,
        cx,
        row.center(),
        row.center() + point(px(0.), px(12.)),
    );
    move_to(browser, cx, point(page.right() - px(24.), page.center().y));
    slide_peek(browser, cx, 0.0);
    let back = point(page.origin.x + px(30.), page.center().y);
    assert!(sidebar.contains(&back) && back.x >= px(8.) && back.x <= px(189.));
    move_to(browser, cx, back);
    let shown = preview(browser, cx).expect("the zone shows where the sidebar was");
    assert!(shown.center().x < page.center().x, "the Left zone shows");
    back
}

#[gpui::test]
fn the_left_zone_is_reachable_once_the_sidebar_retracts(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (first, other, _) = three_tabs(&browser, cx);
    let back = out_and_back_after_the_sidebar_retracts(&browser, cx, &other);
    release(&browser, cx, back);
    let split = browser
        .state()
        .split_of(other.as_str())
        .cloned()
        .expect("the release splits the page");
    assert_eq!(split.tab_ids(), vec![other, first]);
}

#[gpui::test]
fn the_split_zone_steps_back_when_the_sidebar_slides_over_a_still_pointer(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    let back = out_and_back_after_the_sidebar_retracts(&browser, cx, &other);
    slide_peek(&browser, cx, 0.5);
    slide_peek(&browser, cx, 1.0);
    assert!(
        browser
            .bounds(cx, "peek-sidebar")
            .is_some_and(|s| s.contains(&back)),
        "the sidebar slid back over the pointer"
    );
    assert!(!on_page(&browser), "the zone steps back under the sidebar");
    assert!(ghost_drawn(&browser, cx), "the dragged tab is drawn again");
    release(&browser, cx, back);
    assert!(
        browser.state().split_of(other.as_str()).is_none(),
        "a release on the sidebar does not split the page under it"
    );
}

#[gpui::test]
fn a_whole_split_dragged_over_the_page_under_the_sidebar_shows_no_split_zone(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let (first, other, _) = three_tabs(&browser, cx);
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first.clone(), other],
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    browser.settle_rows(cx);
    let split = browser
        .state()
        .split_of(first.as_str())
        .expect("the split")
        .id
        .clone();
    browser.reveal_floating_sidebar(cx);
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let page = browser.bounds(cx, "split-view").expect("the split");
    let row = browser
        .bounds(
            cx,
            Box::leak(format!("split-row:{}", split.as_str()).into_boxed_str()),
        )
        .expect("the split row");
    let still = point(sidebar.center().x, page.center().y);
    assert!(sidebar.contains(&still) && page.contains(&still));
    press_and_lift(&browser, cx, row.center(), still);
    move_to(&browser, cx, still + point(px(0.), px(8.)));
    assert!(
        !zone_shown(&browser, cx),
        "a whole split never splits the page"
    );
    release(&browser, cx, still + point(px(0.), px(8.)));
    assert!(browser.state().split_of(first.as_str()).is_some());
}

#[gpui::test]
fn a_drag_in_one_window_shows_no_split_zone_in_another(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    let second_id = browser
        .host
        .open_window(
            ardia_state::windows::WindowKind::Main,
            Some("https://two.example"),
        )
        .expect("a window");
    let shared: std::sync::Arc<dyn crate::UiHost> = browser.host.clone();
    let second = cx
        .update(|cx| {
            crate::open_browser_window(
                shared,
                crate::OpenWindowTarget {
                    window_id: second_id.clone(),
                    ..crate::OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the window opens")
        .downcast::<crate::BrowserWindowView>()
        .expect("a browser window");
    cx.run_until_parked();
    let second_browser = Browser {
        host: browser.host.clone(),
        window: second_id,
        handle: second,
    };
    second_browser.new_tab(cx, "https://two-b.example");
    let second_page = second_browser.bounds(cx, "page").expect("the second page");
    let mut far = VisualTestContext::from_window(second.into(), cx);
    far.simulate_mouse_move(
        point(second_page.origin.x + px(24.), second_page.center().y),
        None,
        Modifiers::none(),
    );
    far.run_until_parked();
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    press_and_lift(
        &browser,
        cx,
        row.center(),
        row.center() + point(px(0.), px(40.)),
    );
    second_browser.frame(cx);
    assert!(
        second_browser.bounds(cx, "pane-drop-preview").is_none(),
        "the other window shows no split zone"
    );
    release(&browser, cx, row.center() + point(px(0.), px(40.)));
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Left,
    Right,
}

fn floating_at_frame_zero(browser: &Browser, cx: &mut TestAppContext, side: Side) {
    set_setting(browser, cx, "pageFrame", 0.into());
    if side == Side::Right {
        set_setting(browser, cx, "sidebarSide", "right".into());
    }
    let tabs = browser
        .state()
        .window(browser.window.as_str())
        .expect("the window")
        .tab_ids
        .clone();
    let base = std::ptr::NonNull::<u64>::dangling().as_ptr() as usize;
    for (index, tab) in tabs.into_iter().enumerate() {
        let raw = base + index * 8;
        browser.host.set_native_views(
            tab,
            Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
            None,
        );
    }
    browser.redraw(cx);
    browser.reveal_floating_sidebar(cx);
}

struct Edges {
    column: Point<Pixels>,
    top: Point<Pixels>,
    bottom: Point<Pixels>,
}

fn edges_beside_the_sidebar(browser: &Browser, cx: &mut TestAppContext, side: Side) -> Edges {
    let page = browser.bounds(cx, "page").expect("the page");
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let column = match side {
        Side::Left => point(px(0.5), page.center().y),
        Side::Right => point(page.right() - px(0.5), page.center().y),
    };
    let edges = Edges {
        column,
        top: point(sidebar.center().x, px(0.5)),
        bottom: point(sidebar.center().x, page.bottom() - px(0.5)),
    };
    for at in [edges.column, edges.top, edges.bottom] {
        assert!(
            at.y < page.bottom() && !sidebar.contains(&at),
            "{side:?}: {at:?} lies beside the sidebar, not on it"
        );
    }
    assert!(page.contains(&edges.column) && page.contains(&edges.bottom));
    edges
}

fn page_takes_the_press(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) -> bool {
    cx.hit_test_native_view(browser.handle.into(), at).is_some()
}

fn the_edges_beside_the_floating_sidebar_are_not_the_page(cx: &mut TestAppContext, side: Side) {
    let sharing = super::usage_sharing::sharing_on(&format!("floating-edges-{side:?}"));
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    floating_at_frame_zero(&browser, cx, side);
    let edges = edges_beside_the_sidebar(&browser, cx, side);
    for at in [edges.column, edges.bottom] {
        assert!(
            page_takes_the_press(&browser, cx, at),
            "{side:?}: with no drag, a press at {at:?} goes to the page"
        );
    }
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    let _ = sharing.taken();
    press_and_lift(
        &browser,
        cx,
        row.center(),
        row.center() + point(px(0.), px(12.)),
    );
    for at in [edges.column, edges.top, edges.bottom] {
        move_to(&browser, cx, at);
        assert!(
            !zone_shown(&browser, cx),
            "{side:?}: {at:?} beside the sidebar shows no split zone"
        );
    }
    release(&browser, cx, edges.bottom);
    assert!(browser.state().split_of(other.as_str()).is_none());
    assert_eq!(sharing.take_one("pane_zone_under_floating_sidebar"), 0);
}

#[gpui::test]
fn the_edges_beside_the_floating_left_sidebar_are_not_the_page(cx: &mut TestAppContext) {
    the_edges_beside_the_floating_sidebar_are_not_the_page(cx, Side::Left);
}

#[gpui::test]
fn the_edges_beside_the_floating_right_sidebar_are_not_the_page(cx: &mut TestAppContext) {
    the_edges_beside_the_floating_sidebar_are_not_the_page(cx, Side::Right);
}

fn click_beside_the_sidebar_after_a_drag(cx: &mut TestAppContext, side: Side, cancel: bool) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    floating_at_frame_zero(&browser, cx, side);
    let beside = edges_beside_the_sidebar(&browser, cx, side).column;
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    let along = row.center() + point(px(0.), px(12.));
    press_and_lift(&browser, cx, row.center(), along);
    assert!(
        !page_takes_the_press(&browser, cx, beside),
        "{side:?}: the gutter covers the edge while the tab is dragged"
    );
    if cancel {
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        assert!(crate::sidebar::drag::live_drag(browser.window.as_str()).is_none());
        assert!(!cx.update(|cx| cx.has_active_drag()));
        assert!(
            browser.bounds(cx, "peek-sidebar-gutter").is_none(),
            "{side:?}: the gutter is gone as soon as Escape ends the drag"
        );
        assert!(
            page_takes_the_press(&browser, cx, beside),
            "{side:?}: before the button is even let go, a press beside the sidebar reaches the page"
        );
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_mouse_up(along, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    } else {
        release(&browser, cx, along);
        browser.frame(cx);
        assert!(!cx.update(|cx| cx.has_active_drag()));
        assert!(
            browser.bounds(cx, "peek-sidebar-gutter").is_none(),
            "{side:?}: the gutter is gone once the drag ends"
        );
    }
    assert!(
        page_takes_the_press(&browser, cx, beside),
        "{side:?}: once the drag ends, a press beside the sidebar goes to the page again"
    );
}

#[gpui::test]
fn a_click_beside_the_floating_sidebar_reaches_the_page_after_a_released_drag(
    cx: &mut TestAppContext,
) {
    click_beside_the_sidebar_after_a_drag(cx, Side::Left, false);
}

#[gpui::test]
fn a_click_beside_the_floating_sidebar_reaches_the_page_after_an_escaped_drag(
    cx: &mut TestAppContext,
) {
    click_beside_the_sidebar_after_a_drag(cx, Side::Left, true);
}

#[gpui::test]
fn a_click_beside_the_floating_right_sidebar_reaches_the_page_after_a_released_drag(
    cx: &mut TestAppContext,
) {
    click_beside_the_sidebar_after_a_drag(cx, Side::Right, false);
}

#[gpui::test]
fn a_click_beside_the_floating_right_sidebar_reaches_the_page_after_an_escaped_drag(
    cx: &mut TestAppContext,
) {
    click_beside_the_sidebar_after_a_drag(cx, Side::Right, true);
}

fn release_before_any_drag_frame(
    browser: &Browser,
    cx: &mut TestAppContext,
    from: Point<Pixels>,
    at: Point<Pixels>,
) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: at,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        assert!(cx.has_active_drag(), "the move starts the drag");
        window.dispatch_event(
            MouseUpEvent {
                position: at,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        assert!(!cx.has_active_drag(), "the release ends the drag");
    })
    .expect("the window is open");
    cx.run_until_parked();
}

#[gpui::test]
fn a_release_beside_the_floating_sidebar_before_any_drag_frame_does_not_split(
    cx: &mut TestAppContext,
) {
    let sharing = super::usage_sharing::sharing_on("floating-early-release");
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    floating_at_frame_zero(&browser, cx, Side::Left);
    let edges = edges_beside_the_sidebar(&browser, cx, Side::Left);
    let _ = sharing.taken();
    for at in [edges.column, edges.bottom] {
        let row = browser
            .bounds(cx, row_selector("tab-row", &other))
            .expect("the row");
        release_before_any_drag_frame(&browser, cx, row.center(), at);
        assert!(
            browser.state().split_of(other.as_str()).is_none(),
            "a release at {at:?} beside the sidebar does not split the page"
        );
        browser.redraw(cx);
    }
    assert_eq!(sharing.take_one("pane_zone_under_floating_sidebar"), 0);
}

#[gpui::test]
fn a_first_drag_move_beside_the_floating_sidebar_shows_no_split_zone(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("floating-first-move");
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    floating_at_frame_zero(&browser, cx, Side::Left);
    let edges = edges_beside_the_sidebar(&browser, cx, Side::Left);
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    let _ = sharing.taken();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(edges.column, MouseButton::Left, Modifiers::none());
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "the move starts the drag"
    );
    assert!(
        !on_page(&browser),
        "the first move into the edge beside the sidebar is not on the page"
    );
    browser.frame(cx);
    assert!(!zone_shown(&browser, cx));
    release(&browser, cx, edges.column);
    assert!(browser.state().split_of(other.as_str()).is_none());
    assert_eq!(sharing.take_one("pane_zone_under_floating_sidebar"), 0);
}

#[gpui::test]
fn the_zone_invariant_counts_once_per_drag_under_the_band() {
    let band = Some(crate::window::layout::Rect::new(0.0, 0.0, 200.0, 900.0));
    let counts = crate::content::split_view::counts_zone_under_band;
    assert!(
        !counts(band, (260.0, 400.0), Some(1), None),
        "outside the band"
    );
    assert!(
        !counts(None, (100.0, 400.0), Some(1), None),
        "no floating sidebar"
    );
    assert!(
        counts(band, (100.0, 400.0), Some(1), None),
        "first observation"
    );
    assert!(
        !counts(band, (120.0, 410.0), Some(1), Some(1)),
        "the same drag's second observation"
    );
    assert!(
        !counts(band, (120.0, 410.0), Some(1), Some(1)),
        "the same drag's release"
    );
    assert!(
        counts(band, (100.0, 400.0), Some(2), Some(1)),
        "a second drag"
    );
    assert!(
        counts(band, (100.0, 400.0), None, None),
        "a drag with no serial counts each time"
    );
}

fn drag_out_of_the_sidebar(browser: &Browser, cx: &mut TestAppContext, floating: bool) {
    let (_, other, _) = three_tabs(browser, cx);
    if floating {
        browser.reveal_floating_sidebar(cx);
    }
    let page = browser.bounds(cx, "page").expect("the page");
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    press_and_lift(
        browser,
        cx,
        row.center(),
        row.center() + point(px(0.), px(12.)),
    );
    assert!(
        crate::sidebar::drag::with_drag(browser.window.as_str(), |s| s.gap.is_some()),
        "the rows open a gap inside the sidebar"
    );
    move_to(browser, cx, point(page.right() - px(40.), page.center().y));
    let (gap, spot) = crate::sidebar::drag::with_drag(browser.window.as_str(), |s| {
        (s.gap.clone(), s.spot.clone())
    });
    assert!(
        gap.is_none() && spot.is_none(),
        "over the page the sidebar's gap closes: gap {gap:?}, spot {spot:?}"
    );
    release(browser, cx, point(page.right() - px(40.), page.center().y));
}

#[gpui::test]
fn the_floating_sidebar_closes_its_gap_when_the_tab_leaves_for_the_page(cx: &mut TestAppContext) {
    drag_out_of_the_sidebar(&Browser::open(cx), cx, true);
}

#[gpui::test]
fn the_docked_sidebar_closes_its_gap_when_the_tab_leaves_for_the_page(cx: &mut TestAppContext) {
    drag_out_of_the_sidebar(&Browser::open(cx), cx, false);
}

fn a_missed_release_in_the_sidebar_settles(cx: &mut TestAppContext, floating: bool) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    if floating {
        browser.reveal_floating_sidebar(cx);
    }
    let sidebar = browser
        .bounds(cx, if floating { "peek-sidebar" } else { "sidebar" })
        .expect("the sidebar");
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    let inside = row.center() + point(px(0.), px(40.));
    assert!(sidebar.contains(&inside));
    press_and_lift(&browser, cx, row.center(), inside);
    let window = browser.window.as_str().to_owned();
    browser
        .handle
        .update(cx, |_, window, cx| cx.stop_active_drag(window))
        .expect("the window is open");
    cx.run_until_parked();
    assert!(crate::sidebar::drag::live_drag(&window).is_none());
    assert!(
        crate::sidebar::drag_motion::busy(&window),
        "a drag that ends inside the sidebar with no drop settles the row back"
    );
}

#[gpui::test]
fn a_missed_release_in_the_floating_sidebar_settles(cx: &mut TestAppContext) {
    a_missed_release_in_the_sidebar_settles(cx, true);
}

#[gpui::test]
fn a_missed_release_in_the_docked_sidebar_settles(cx: &mut TestAppContext) {
    a_missed_release_in_the_sidebar_settles(cx, false);
}
