use std::time::Duration;

use ardia_state::{Action, TabId};
use gpui::{Bounds, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, creep, release};
use super::usage_sharing::sharing_on;
use crate::primitives::scroll_bar::{FADE, HOLD, THUMB_EDGE, THUMB_WIDTH};
use crate::sidebar::{SCROLLER_CLEARANCE, motion_clock, scroll_edge};

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

struct Scroller {
    key: String,
    thumb: &'static str,
    strip: &'static str,
}

fn long_list(browser: &Browser, cx: &mut TestAppContext) -> (Scroller, TabId) {
    let tabs: Vec<TabId> = (0..40)
        .map(|i| browser.new_tab(cx, &format!("https://long{i}.test/page")))
        .collect();
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[0].clone(),
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser.redraw(cx);
    let profile = browser
        .state()
        .window(browser.window.as_str())
        .expect("the window")
        .profile_id
        .clone();
    let key = format!("{}:{profile}", browser.window.as_str());
    let scroller = Scroller {
        thumb: leak(format!("scroll-bar-thumb:sidebar-scroller:{key}")),
        strip: leak(format!("scroll-bar-strip:sidebar-scroller:{key}")),
        key,
    };
    (scroller, tabs[0].clone())
}

fn scroll_list(browser: &Browser, cx: &mut TestAppContext, by: f32) {
    let list = browser.bounds(cx, "sidebar-list").expect("the list");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-by))),
        ..Default::default()
    });
    visual.run_until_parked();
    browser.redraw(cx);
}

fn offset(key: &str) -> f32 {
    -f32::from(scroll_edge::handle(key).offset().y)
}

fn shown(
    browser: &Browser,
    cx: &mut TestAppContext,
    scroller: &Scroller,
) -> Option<Bounds<Pixels>> {
    browser.bounds(cx, scroller.thumb)
}

#[gpui::test]
fn the_tab_list_shows_a_draggable_scroll_bar_while_it_scrolls(cx: &mut TestAppContext) {
    let sharing = sharing_on("sidebar-scroller");
    let browser = Browser::open(cx);
    let (scroller, active) = long_list(&browser, cx);
    let list = browser.bounds(cx, "sidebar-list").expect("the list");
    let strip = browser
        .bounds(cx, scroller.strip)
        .expect("a list taller than the sidebar has a scroll strip");
    assert!(
        f32::from(list.right() - strip.right()) >= SCROLLER_CLEARANCE - 0.5,
        "the strip keeps clear of the resize grip: {list:?} {strip:?}"
    );
    scroll_list(&browser, cx, 120.0);
    let thumb = shown(&browser, cx, &scroller).expect("the bar shows while the list scrolls");
    assert!((f32::from(thumb.size.width) - THUMB_WIDTH).abs() < 0.5);
    assert!((f32::from(strip.right() - thumb.right()) - THUMB_EDGE).abs() < 0.5);
    assert!(thumb.size.height < list.size.height);
    let _ = sharing.taken();

    let before = offset(&scroller.key);
    let grab = thumb.center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(grab, None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_down(grab, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let to = point(grab.x, grab.y + px(60.0));
    creep(&mut visual, grab, to);
    release(&mut visual, to);
    browser.redraw(cx);
    let after = offset(&scroller.key);
    assert!(
        after > before + 60.0,
        "dragging the handle down scrolls further than the pointer moved: {before} -> {after}"
    );
    assert_eq!(browser.active(), active, "the press never picked a row");
    assert_eq!(sharing.take_one("sidebar_scroller_drags"), 1);

    let thumb = shown(&browser, cx, &scroller).expect("still shown after the drag");
    let below = point(thumb.center().x, strip.bottom() - px(4.0));
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(below, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    release(&mut visual, below);
    browser.redraw(cx);
    let jumped = offset(&scroller.key);
    let room = f32::from(scroll_edge::handle(&scroller.key).max_offset().y);
    assert!(
        (jumped - room / crate::scale::current()).abs() < 1.0,
        "a press at the bottom of the track jumps to the end: {jumped} of {room}"
    );
    assert_eq!(browser.active(), active);
    assert_eq!(sharing.take_one("sidebar_scroller_drags"), 1);
}

#[gpui::test]
fn the_scroll_bar_only_fades_when_the_system_auto_hides_bars(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (scroller, _) = long_list(&browser, cx);
    motion_clock::step_by_hand();
    scroll_list(&browser, cx, 80.0);
    assert!(shown(&browser, cx, &scroller).is_some());
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(point(px(900.0), px(400.0)), None, Modifiers::none());
    visual.run_until_parked();
    let wait = HOLD + FADE + Duration::from_millis(20);
    motion_clock::advance(wait);
    cx.executor().advance_clock(wait);
    cx.run_until_parked();
    browser.redraw(cx);
    let gone = shown(&browser, cx, &scroller).is_none();
    motion_clock::run_freely();
    assert_eq!(
        gone,
        cx.update(|cx| cx.should_auto_hide_scrollbars()),
        "the bar only fades away if the system auto-hides scroll bars"
    );
}

#[gpui::test]
fn the_systems_persistent_bar_can_be_dragged_without_a_scroll_gesture(cx: &mut TestAppContext) {
    assert!(!cx.update(|cx| cx.should_auto_hide_scrollbars()));
    let browser = Browser::open(cx);
    let (scroller, active) = long_list(&browser, cx);
    let thumb = shown(&browser, cx, &scroller)
        .expect("the system's persistent bar shows before any pointer or scroll event");
    let grab = thumb.center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(grab, None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_down(grab, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let to = point(grab.x, grab.y + px(60.0));
    creep(&mut visual, grab, to);
    release(&mut visual, to);
    browser.redraw(cx);
    assert!(offset(&scroller.key) > 60.0);
    assert_eq!(browser.active(), active);
}

#[gpui::test]
fn a_list_that_fits_has_no_scroll_bar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://short.test/");
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser.redraw(cx);
    let profile = browser
        .state()
        .window(browser.window.as_str())
        .expect("the window")
        .profile_id
        .clone();
    let strip = leak(format!(
        "scroll-bar-strip:sidebar-scroller:{}:{profile}",
        browser.window.as_str()
    ));
    assert!(browser.bounds(cx, strip).is_none());
}

#[gpui::test]
fn a_folder_panel_follows_the_live_window_after_its_native_frame_changes(cx: &mut TestAppContext) {
    use crate::sidebar::folders;
    use ardia_state::model::{TabPin, TileFolder};

    let browser = Browser::open(cx);
    let active = browser.active();
    let tabs = (0..30)
        .map(|i| browser.new_tab(cx, &format!("https://folder{i}.test/")))
        .collect();
    browser.act(
        cx,
        Action::PinTabs {
            tabs,
            pin: Some(TabPin::Tile {
                folder: Some(TileFolder {
                    id: "resize-folder".into(),
                    name: "Resize folder".into(),
                    renamed_at: None,
                }),
            }),
        },
    );
    browser.act(
        cx,
        Action::ActivateTab {
            tab: active.clone(),
        },
    );
    cx.simulate_window_resize(browser.handle.into(), gpui::size(px(1000.0), px(600.0)));
    cx.run_until_parked();
    folders::toggle_folder_panel(
        browser.window.clone(),
        "resize-folder".into(),
        Some(active.clone()),
    );
    browser.redraw(cx);
    let before = browser
        .bounds(cx, "folder-panel-members")
        .expect("the folder list");
    let handle = scroll_edge::handle(&folders::panel_scroll_key(&browser.window));
    let room_before = f32::from(handle.max_offset().y);
    browser
        .handle
        .update(cx, |_, window, _| {
            window.resize(gpui::size(px(1000.0), px(460.0)));
            assert_eq!(window.bounds().size.height, px(460.0));
            assert_eq!(window.viewport_size().height, px(600.0));
        })
        .expect("the native frame changed before the drawable viewport");
    browser.redraw(cx);
    assert_eq!(
        browser.view(cx, |view| view.layout.expect("the saved layout").height),
        600.0
    );
    for reopened in [false, true] {
        if reopened {
            folders::close_folder_panel();
            browser.redraw(cx);
            folders::toggle_folder_panel(
                browser.window.clone(),
                "resize-folder".into(),
                Some(active.clone()),
            );
            browser.redraw(cx);
        }
        let list = browser
            .bounds(cx, "folder-panel-members")
            .expect("the resized folder list");
        assert!(
            f32::from(list.bottom()) <= 460.0 - folders::PANEL_GAP,
            "the folder list stays inside the live window (reopened={reopened}): {list:?}"
        );
        assert!(list.size.height < before.size.height);
        assert!(f32::from(handle.max_offset().y) > room_before);
    }
    browser
        .handle
        .update(cx, |_, window, _| {
            window.resize(gpui::size(px(1000.0), px(600.0)));
        })
        .expect("the native window expands again");
    browser.redraw(cx);
    let expanded = browser
        .bounds(cx, "folder-panel-members")
        .expect("the expanded folder list");
    assert!((f32::from(expanded.size.height - before.size.height)).abs() < 0.5);
    folders::close_folder_panel();
}
