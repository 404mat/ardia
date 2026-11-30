use ardia_state::{Action, TabId};
use gpui::{
    Bounds, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px,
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
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    browser.reveal_floating_sidebar(cx);
    reorder_then_leave_for_the_page(&browser, cx, "peek-sidebar", "page", &other);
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
fn the_window_edge_beside_the_floating_sidebar_is_not_the_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    set_setting(&browser, cx, "pageFrame", 0.into());
    browser.redraw(cx);
    browser.reveal_floating_sidebar(cx);
    let page = browser.bounds(cx, "page").expect("the page");
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let edge = point(px(0.5), page.center().y);
    assert!(
        page.contains(&edge) && !sidebar.contains(&edge),
        "the page reaches the window edge beside the sidebar"
    );
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    press_and_lift(
        &browser,
        cx,
        row.center(),
        row.center() + point(px(0.), px(12.)),
    );
    move_to(&browser, cx, edge);
    assert!(
        !zone_shown(&browser, cx),
        "the edge column beside the floating sidebar shows no split zone"
    );
    release(&browser, cx, edge);
    assert!(browser.state().split_of(other.as_str()).is_none());
}

#[gpui::test]
fn a_drag_held_back_by_the_floating_sidebar_is_counted_once(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("floating-sidebar-drop-cover");
    let browser = Browser::open(cx);
    let (_, other, third) = three_tabs(&browser, cx);
    browser.reveal_floating_sidebar(cx);
    let _ = sharing.taken();
    for tab in [&other, &third] {
        let row = browser
            .bounds(cx, row_selector("tab-row", tab))
            .expect("the row");
        let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
        let still = point(sidebar.center().x, row.center().y + px(40.));
        press_and_lift(&browser, cx, row.center(), still);
        move_to(&browser, cx, still + point(px(0.), px(4.)));
        move_to(&browser, cx, still + point(px(0.), px(8.)));
        release(&browser, cx, still + point(px(0.), px(8.)));
        assert_eq!(
            sharing.take_one("pane_drops_held_by_cover"),
            1,
            "one drag counts once"
        );
        browser.redraw(cx);
    }
}

#[gpui::test]
fn a_tab_dragged_in_the_floating_sidebar_past_the_bookmarks_bar_leaves_the_bar_alone(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    let profile = browser
        .state()
        .tab(first.as_str())
        .expect("the tab")
        .profile_id
        .clone();
    crate::pages::bookmarks::edits::add_url_to_bar(
        crate::UiHost::store(&*browser.host),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .expect("a bookmark");
    set_setting(&browser, cx, "bookmarksBar", "always".into());
    browser.reveal_floating_sidebar(cx);
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let bar = browser.bounds(cx, "bookmarks-bar").expect("the bar");
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    let across = point(sidebar.center().x, bar.center().y);
    assert!(sidebar.contains(&across) && bar.contains(&across));
    press_and_lift(
        &browser,
        cx,
        row.center(),
        row.center() - point(px(0.), px(12.)),
    );
    move_to(&browser, cx, across);
    let held = browser
        .handle
        .update(cx, |view, _, cx| {
            let ctx = crate::bookmarks_bar::BarCtx::for_window(
                &view.host,
                &view.emit,
                &view.window_id,
                &view.look.p,
                false,
                cx,
            )
            .expect("the bar");
            crate::bookmarks_bar::holds_tab_drop(&ctx, cx)
        })
        .expect("the window is open");
    release(&browser, cx, across);
    assert!(
        !held,
        "the bookmarks bar under the floating sidebar took the tab's drop spot"
    );
}

fn bar_with_one_bookmark(browser: &Browser, cx: &mut TestAppContext) -> ardia_state::ProfileId {
    let profile = browser
        .state()
        .tab(browser.active().as_str())
        .expect("the tab")
        .profile_id
        .clone();
    crate::pages::bookmarks::edits::add_url_to_bar(
        crate::UiHost::store(&*browser.host),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .expect("a bookmark");
    set_setting(browser, cx, "bookmarksBar", "always".into());
    profile
}

fn bar_holds_the_tab(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .handle
        .update(cx, |view, _, cx| {
            let ctx = crate::bookmarks_bar::BarCtx::for_window(
                &view.host,
                &view.emit,
                &view.window_id,
                &view.look.p,
                false,
                cx,
            )
            .expect("the bar");
            crate::bookmarks_bar::holds_tab_drop(&ctx, cx)
        })
        .expect("the window is open")
}

fn bar_size(browser: &Browser, profile: &ardia_state::ProfileId) -> usize {
    let state = browser.state();
    let tree = state.bookmarks_of(profile).expect("the bookmarks");
    tree.children(tree.bar().as_str()).len()
}

#[gpui::test]
fn the_bookmarks_bar_takes_the_tab_once_the_sidebar_slides_off_a_still_pointer(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    let profile = bar_with_one_bookmark(&browser, cx);
    browser.reveal_floating_sidebar(cx);
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let bar = browser.bounds(cx, "bookmarks-bar").expect("the bar");
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    let across = point(sidebar.center().x, bar.center().y);
    press_and_lift(
        &browser,
        cx,
        row.center(),
        row.center() - point(px(0.), px(12.)),
    );
    move_to(&browser, cx, across);
    assert!(
        !bar_holds_the_tab(&browser, cx),
        "the sidebar covers the bar"
    );
    slide_peek(&browser, cx, 0.0);
    assert!(
        bar_holds_the_tab(&browser, cx),
        "the bar takes the drop once the sidebar slides off the still pointer"
    );
    release(&browser, cx, across);
    assert_eq!(bar_size(&browser, &profile), 2, "the tab is bookmarked");
    assert!(browser.state().split_of(other.as_str()).is_none());
}

#[gpui::test]
fn the_bookmarks_bar_lets_go_when_the_sidebar_slides_over_a_still_pointer(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    let profile = bar_with_one_bookmark(&browser, cx);
    browser.reveal_floating_sidebar(cx);
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let bar = browser.bounds(cx, "bookmarks-bar").expect("the bar");
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    let across = point(sidebar.center().x, bar.center().y);
    press_and_lift(
        &browser,
        cx,
        row.center(),
        row.center() - point(px(0.), px(12.)),
    );
    slide_peek(&browser, cx, 0.0);
    move_to(&browser, cx, across);
    assert!(bar_holds_the_tab(&browser, cx));
    slide_peek(&browser, cx, 1.0);
    assert!(
        !bar_holds_the_tab(&browser, cx),
        "the bar lets go once the sidebar covers the still pointer"
    );
    release(&browser, cx, across);
    assert_eq!(bar_size(&browser, &profile), 1, "nothing is bookmarked");
}

fn frame_zero_with_a_live_page(browser: &Browser, cx: &mut TestAppContext) {
    set_setting(browser, cx, "pageFrame", 0.into());
    let raw = std::ptr::NonNull::<u16>::dangling().as_ptr() as usize;
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
        None,
    );
    browser.redraw(cx);
    browser.reveal_floating_sidebar(cx);
}

#[gpui::test]
fn a_click_beside_the_floating_sidebar_still_reaches_the_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    three_tabs(&browser, cx);
    frame_zero_with_a_live_page(&browser, cx);
    let page = browser.bounds(cx, "page").expect("the page");
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    for beside in [
        point(px(0.5), page.center().y),
        point(sidebar.center().x, page.bottom() - px(0.5)),
    ] {
        assert!(page.contains(&beside) && !sidebar.contains(&beside));
        assert!(
            cx.hit_test_native_view(browser.handle.into(), beside)
                .is_some(),
            "a press at {beside:?} with no drag goes to the page"
        );
    }
}

#[gpui::test]
fn the_gaps_above_and_below_the_floating_sidebar_are_not_the_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    set_setting(&browser, cx, "pageFrame", 0.into());
    browser.redraw(cx);
    browser.reveal_floating_sidebar(cx);
    let page = browser.bounds(cx, "page").expect("the page");
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    press_and_lift(
        &browser,
        cx,
        row.center(),
        row.center() + point(px(0.), px(12.)),
    );
    for gap in [
        point(sidebar.center().x, px(0.5)),
        point(sidebar.center().x, page.bottom() - px(0.5)),
    ] {
        assert!(
            gap.y < page.bottom() && !sidebar.contains(&gap),
            "{gap:?} lies in a gap beside the sidebar"
        );
        move_to(&browser, cx, gap);
        assert!(
            !zone_shown(&browser, cx),
            "the gap at {gap:?} shows no split zone"
        );
    }
    release(
        &browser,
        cx,
        point(sidebar.center().x, page.bottom() - px(0.5)),
    );
    assert!(browser.state().split_of(other.as_str()).is_none());
}

#[gpui::test]
fn a_drag_with_no_split_target_under_the_sidebar_is_not_counted(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("floating-sidebar-no-target");
    let browser = Browser::open(cx);
    three_tabs(&browser, cx);
    let lowest = (0..4)
        .map(|n| browser.new_tab(cx, &format!("https://more-{n}.test/")))
        .last()
        .expect("a tab");
    browser.act(
        cx,
        Action::ActivateTab {
            tab: browser
                .state()
                .window(browser.window.as_str())
                .expect("the window")
                .tab_ids[0]
                .clone(),
        },
    );
    set_setting(&browser, cx, "sidebarWidth", 420.into());
    browser.redraw(cx);
    browser.reveal_floating_sidebar(cx);
    let page = browser.bounds(cx, "page").expect("the page");
    let sidebar = browser.bounds(cx, "peek-sidebar").expect("the sidebar");
    let row = browser
        .bounds(cx, row_selector("tab-row", &lowest))
        .expect("the row");
    let band = px(180.);
    let clear_of_bands = |at: Point<Pixels>| {
        at.x - page.origin.x > band
            && at.y - page.origin.y > band
            && page.bottom() - at.y > band
            && sidebar.contains(&at)
    };
    let deep = row.center() + point(px(60.), px(30.));
    assert!(
        clear_of_bands(row.center()) && clear_of_bands(deep),
        "the drag stays under the sidebar and clear of every split band: {row:?} {deep:?} {page:?}"
    );
    let _ = sharing.taken();
    press_and_lift(&browser, cx, row.center(), deep);
    assert!(!zone_shown(&browser, cx));
    release(&browser, cx, deep);
    assert_eq!(
        sharing.take_one("pane_drops_held_by_cover"),
        0,
        "no split was possible there, so none was held back"
    );
}

#[gpui::test]
fn a_whole_split_dragged_over_the_page_under_the_sidebar_is_not_counted(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("floating-sidebar-whole-split");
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
    let _ = sharing.taken();
    press_and_lift(&browser, cx, row.center(), still);
    move_to(&browser, cx, still + point(px(0.), px(8.)));
    assert!(
        !zone_shown(&browser, cx),
        "a whole split never splits the page"
    );
    release(&browser, cx, still + point(px(0.), px(8.)));
    assert_eq!(
        sharing.take_one("pane_drops_held_by_cover"),
        0,
        "a whole split could never drop there, so nothing was held back"
    );
}

#[gpui::test]
fn a_drag_in_the_docked_sidebar_is_not_counted(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("docked-sidebar-drop-cover");
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    let row = browser
        .bounds(cx, row_selector("tab-row", &other))
        .expect("the row");
    let _ = sharing.taken();
    press_and_lift(
        &browser,
        cx,
        row.center(),
        row.center() + point(px(0.), px(40.)),
    );
    release(&browser, cx, row.center() + point(px(0.), px(40.)));
    assert_eq!(sharing.take_one("pane_drops_held_by_cover"), 0);
}

#[gpui::test]
fn a_strip_drag_over_an_overlay_is_not_counted(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("strip-drop-cover");
    let browser = Browser::open(cx);
    let (_, other, _) = three_tabs(&browser, cx);
    browser.keys(cx, "shift-cmd-s");
    let over = super::pane_drop_release::release_on_toast(&browser, cx);
    let tab = browser
        .bounds(cx, row_selector("strip-tab", &other))
        .expect("the strip tab");
    let _ = sharing.taken();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(tab.center(), MouseButton::Left, Modifiers::none());
    for at in [tab.center() + point(px(0.), px(12.)), over] {
        move_to(&browser, cx, at);
    }
    assert!(cx.update(|cx| cx.has_active_drag()));
    assert!(!zone_shown(&browser, cx), "the overlay covers the page");
    release(&browser, cx, over);
    assert_eq!(sharing.take_one("pane_drops_held_by_cover"), 0);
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
