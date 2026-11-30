use std::time::Duration;

use ardia_state::model::Orientation;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use ardia_state::{Action, TabId};
use ardia_theme::layout::panel::POPOVER_MARGIN;
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::Browser;
use super::usage_sharing::sharing_on;
use crate::mock::HostCall;
use crate::msg::Msg;
use crate::site::model::{BlockedPopupItem, PageSelection, PermissionAsk, SelectionRect};
use crate::site::{SiteMsg, SitePage};
use crate::window::layout::{PANEL_MARGIN, Rect};
use crate::window::page_overlays::{HistoryDirection, NavigationStep, PaneOverlayMsg};

const NEAR: f32 = 0.5;

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn setting(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

fn pt(value: Pixels) -> f32 {
    f32::from(value)
}

fn set(browser: &Browser, cx: &mut TestAppContext, key: &str, value: &str) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set(key, value),
            from_sync: false,
        },
    );
    browser.redraw(cx);
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    browser.redraw(cx);
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    browser.redraw(cx);
}

fn send(browser: &Browser, cx: &mut TestAppContext, msg: Msg) {
    browser
        .handle
        .update(cx, |view, window, cx| view.handle(msg, window, cx))
        .expect("open");
    cx.run_until_parked();
}

fn float_out(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(false), window, cx);
            view.handle(Msg::EdgeHover(true), window, cx);
            view.peek.snap(1.0);
        })
        .expect("open");
    settle(browser, cx);
}

fn hidden_sidebar(cx: &mut TestAppContext, side: Side) -> Browser {
    let browser = Browser::open(cx);
    set(&browser, cx, "addressBar", "sidebar");
    set(&browser, cx, "addressBarButtons", "always");
    set(&browser, cx, "sidebarSide", side.setting());
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.dock.snap(0.0))
        .expect("open");
    settle(&browser, cx);
    assert!(browser.bounds(cx, "peek-sidebar").is_none());
    browser
}

fn floating(cx: &mut TestAppContext, side: Side) -> Browser {
    let browser = hidden_sidebar(cx, side);
    float_out(&browser, cx);
    browser
}

fn active_pane(browser: &Browser, cx: &mut TestAppContext) -> Rect {
    let tab = browser.active();
    browser.view(cx, |view| {
        let layout = view.layout.expect("laid out");
        view.active_pane(layout.page(), &tab)
    })
}

fn peek(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    browser
        .bounds(cx, "peek-sidebar")
        .expect("the sidebar floats out")
}

fn open_panel(
    browser: &Browser,
    cx: &mut TestAppContext,
    popover: Popover,
    selector: &'static str,
) -> Bounds<Pixels> {
    send(browser, cx, Msg::TogglePopover(popover));
    settle(browser, cx);
    browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} opened"))
}

fn close_panel(browser: &Browser, cx: &mut TestAppContext) {
    browser.act(
        cx,
        Action::SetPopover {
            window: browser.window.clone(),
            popover: None,
        },
    );
    settle(browser, cx);
}

fn dock(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| {
            view.dock.snap(1.0);
            view.peek.snap(0.0);
        })
        .expect("open");
    settle(browser, cx);
}

fn assert_beside(what: &str, panel: Bounds<Pixels>, peek: Bounds<Pixels>, pane: Rect, side: Side) {
    match side {
        Side::Left => {
            let want = pane.x.max(pt(peek.right())) + PANEL_MARGIN;
            assert!(
                (pt(panel.left()) - want).abs() <= NEAR,
                "{what} {panel:?} should start at {want}, beside the floating sidebar {peek:?} in the pane {pane:?}"
            );
        }
        Side::Right => {
            let want = pane.right().min(pt(peek.left())) - PANEL_MARGIN;
            assert!(
                (pt(panel.right()) - want).abs() <= NEAR,
                "{what} {panel:?} should end at {want}, beside the floating sidebar {peek:?} in the pane {pane:?}"
            );
        }
    }
    let top = pane.y + POPOVER_MARGIN;
    assert!(
        (pt(panel.top()) - top).abs() <= NEAR,
        "{what} {panel:?} should hang from {top}, the top of the pane {pane:?}"
    );
}

fn site_controls_from_the_floating_field(cx: &mut TestAppContext, side: Side) {
    let browser = floating(cx, side);
    let button = browser.bounds(cx, "field-site").expect("the field button");
    assert!(peek(&browser, cx).contains(&button.center()));
    browser.click(cx, "field-site");
    settle(&browser, cx);
    let panel = browser
        .bounds(cx, "site-controls")
        .expect("Site Controls opened");
    let pane = active_pane(&browser, cx);
    let peek = peek(&browser, cx);
    assert_beside("Site Controls", panel, peek, pane, side);
}

#[gpui::test]
fn site_controls_open_beside_the_floating_sidebar(cx: &mut TestAppContext) {
    site_controls_from_the_floating_field(cx, Side::Left);
}

#[gpui::test]
fn site_controls_open_beside_a_floating_sidebar_on_the_right(cx: &mut TestAppContext) {
    site_controls_from_the_floating_field(cx, Side::Right);
}

fn every_site_panel_beside(cx: &mut TestAppContext, side: Side) {
    let browser = floating(cx, side);
    let tab = browser.active();
    browser.host.set_site_page(
        tab.clone(),
        Some(SitePage {
            popups: vec![BlockedPopupItem {
                id: "pop-1".into(),
                url: "https://ads.example/x".into(),
                origin: "https://example.com".into(),
            }],
            ..SitePage::default()
        }),
    );
    let panels = [
        (Popover::Zoom, "site-zoom-panel"),
        (
            Popover::Custom(crate::site::render::HIDDEN_ELEMENTS_POPOVER.into()),
            "site-hidden-elements",
        ),
        (Popover::BlockedPopups, "site-blocked-popups"),
    ];
    for (popover, selector) in panels {
        let panel = open_panel(&browser, cx, popover, selector);
        let pane = active_pane(&browser, cx);
        let peek = peek(&browser, cx);
        assert_beside(selector, panel, peek, pane, side);
        close_panel(&browser, cx);
        float_out(&browser, cx);
    }
    browser.host.set_navigation_steps(
        tab.clone(),
        vec![
            NavigationStep {
                url: "https://example.com/first".into(),
                title: "First".into(),
                current: false,
            },
            NavigationStep {
                url: "https://example.com/docs/start".into(),
                title: "Start".into(),
                current: true,
            },
        ],
    );
    send(
        &browser,
        cx,
        Msg::PaneOverlay(PaneOverlayMsg::ToggleHistory {
            tab,
            direction: HistoryDirection::Back,
        }),
    );
    settle(&browser, cx);
    let menu = browser
        .bounds(cx, "history-menu")
        .expect("the history menu opened");
    let pane = active_pane(&browser, cx);
    let peek = peek(&browser, cx);
    assert_beside("the history menu", menu, peek, pane, side);
}

#[gpui::test]
fn zoom_hidden_elements_popups_and_history_open_beside_the_floating_sidebar(
    cx: &mut TestAppContext,
) {
    every_site_panel_beside(cx, Side::Left);
}

#[gpui::test]
fn zoom_hidden_elements_popups_and_history_open_beside_a_floating_sidebar_on_the_right(
    cx: &mut TestAppContext,
) {
    every_site_panel_beside(cx, Side::Right);
}

fn split_with(browser: &Browser, cx: &mut TestAppContext, orientation: Orientation) -> TabId {
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.example/");
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first.clone(), second.clone()],
            orientation,
        },
    );
    settle(browser, cx);
    if browser.active() == first {
        second
    } else {
        first
    }
}

fn site_controls_in_a_pane(
    cx: &mut TestAppContext,
    side: Side,
    orientation: Orientation,
    later: bool,
) -> Rect {
    let browser = hidden_sidebar(cx, side);
    let other = split_with(&browser, cx, orientation);
    let tabs = browser
        .state()
        .split_of(other.as_str())
        .expect("a split")
        .tab_ids();
    let focused = if later {
        tabs[tabs.len() - 1].clone()
    } else {
        tabs[0].clone()
    };
    browser.act(cx, Action::ActivateTab { tab: focused });
    float_out(&browser, cx);
    let pane = active_pane(&browser, cx);
    let page = browser.view(cx, |view| view.layout.expect("laid out").page());
    assert_ne!(pane, page, "the split leaves the focused tab one pane");
    let panel = open_panel(&browser, cx, Popover::SiteControls, "site-controls");
    let peek = peek(&browser, cx);
    assert_beside("Site Controls", panel, peek, pane, side);
    pane
}

#[gpui::test]
fn site_controls_follow_the_focused_right_pane_beside_the_floating_sidebar(
    cx: &mut TestAppContext,
) {
    let pane = site_controls_in_a_pane(cx, Side::Left, Orientation::Horizontal, true);
    assert!(pane.x > 300.0, "the right pane {pane:?}");
}

#[gpui::test]
fn site_controls_stay_beside_the_floating_sidebar_in_the_left_pane(cx: &mut TestAppContext) {
    site_controls_in_a_pane(cx, Side::Left, Orientation::Horizontal, false);
}

#[gpui::test]
fn site_controls_hang_from_a_focused_bottom_pane(cx: &mut TestAppContext) {
    let pane = site_controls_in_a_pane(cx, Side::Left, Orientation::Vertical, true);
    assert!(pane.y > 100.0, "the bottom pane {pane:?}");
}

#[gpui::test]
fn site_controls_stay_left_of_a_floating_sidebar_on_the_right_from_the_left_pane(
    cx: &mut TestAppContext,
) {
    site_controls_in_a_pane(cx, Side::Right, Orientation::Horizontal, false);
}

#[gpui::test]
fn docking_the_sidebar_moves_open_site_controls_beside_the_docked_sidebar(cx: &mut TestAppContext) {
    let browser = floating(cx, Side::Left);
    open_panel(&browser, cx, Popover::SiteControls, "site-controls");
    dock(&browser, cx);
    let layout = browser.view(cx, |view| view.layout.expect("laid out"));
    let sidebar = layout.sidebar.expect("the sidebar docked");
    assert!(layout.peek.is_none());
    let panel = browser
        .bounds(cx, "site-controls")
        .expect("Site Controls stay open as the sidebar docks");
    let want = layout.page().x + PANEL_MARGIN;
    assert!(
        (pt(panel.left()) - want).abs() <= NEAR && pt(panel.left()) >= sidebar.right(),
        "Site Controls {panel:?} should sit at {want}, beside the docked sidebar {sidebar:?}"
    );
}

fn refreshes(browser: &Browser) -> usize {
    browser
        .host
        .calls()
        .into_iter()
        .filter(|call| matches!(call, HostCall::RefreshSitePanel(_)))
        .count()
}

fn fade_frames(browser: &Browser, cx: &mut TestAppContext, leaving: Option<&'static str>) {
    let mut drawn = 0;
    for _ in 0..12 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        browser.redraw(cx);
        drawn +=
            usize::from(leaving.is_some_and(|selector| browser.bounds(cx, selector).is_some()));
    }
    if leaving.is_some() {
        assert!(
            (1..12).contains(&drawn),
            "the leaving panel fades over several frames, then goes ({drawn} of 12 drawn)"
        );
    }
    settle(browser, cx);
}

#[gpui::test]
fn site_controls_beside_the_floating_sidebar_count_once_per_open(cx: &mut TestAppContext) {
    let sharing = sharing_on("site-controls-beside-peek");
    let browser = floating(cx, Side::Left);
    sharing.taken();
    let before = refreshes(&browser);
    browser.click(cx, "field-site");
    for _ in 0..5 {
        browser.redraw(cx);
    }
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    fade_frames(&browser, cx, Some("site-controls"));
    float_out(&browser, cx);
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    fade_frames(&browser, cx, None);
    send(&browser, cx, Msg::TogglePopover(Popover::Zoom));
    fade_frames(&browser, cx, Some("site-controls"));
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    fade_frames(&browser, cx, None);
    assert_eq!(sharing.take_one("site_controls_opens_beside_peek"), 3);
    assert_eq!(
        refreshes(&browser) - before,
        3,
        "one refresh per open, none on fade frames"
    );
    close_panel(&browser, cx);
    dock(&browser, cx);
    send(&browser, cx, Msg::TogglePopover(Popover::SiteControls));
    settle(&browser, cx);
    assert_eq!(
        sharing.take_one("site_controls_opens_beside_peek"),
        0,
        "a docked sidebar isn't counted"
    );
}

fn focus_pane(
    browser: &Browser,
    cx: &mut TestAppContext,
    orientation: Orientation,
    later: bool,
) -> TabId {
    let other = split_with(browser, cx, orientation);
    let tabs = browser
        .state()
        .split_of(other.as_str())
        .expect("a split")
        .tab_ids();
    let focused = if later {
        tabs[tabs.len() - 1].clone()
    } else {
        tabs[0].clone()
    };
    browser.act(
        cx,
        Action::ActivateTab {
            tab: focused.clone(),
        },
    );
    settle(browser, cx);
    focused
}

fn page_of(browser: &Browser, cx: &mut TestAppContext) -> Rect {
    browser.view(cx, |view| view.layout.expect("laid out").page())
}

fn ask_permission(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Bounds<Pixels> {
    browser.host.set_site_page(
        tab.clone(),
        Some(SitePage {
            permission: Some(PermissionAsk {
                id: "req-1".into(),
                origin: "https://example.com".into(),
                permissions: vec!["camera".into()],
            }),
            ..SitePage::default()
        }),
    );
    settle(browser, cx);
    browser
        .bounds(cx, "site-permission-prompt")
        .expect("the permission prompt")
}

fn assert_hangs_from(what: &str, panel: Bounds<Pixels>, top: f32) {
    assert!(
        (pt(panel.top()) - top).abs() <= NEAR,
        "{what} {panel:?} should hang from {top}"
    );
}

fn page_full_screen(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::PageUpdate {
                fullscreen: Some(true),
                ..ardia_state::PageUpdate::default()
            },
        },
    );
    for _ in 0..3 {
        browser.redraw(cx);
        cx.executor()
            .advance_clock(crate::window::page_full_screen::DRAW_WAIT);
    }
    settle(browser, cx);
}

#[gpui::test]
fn a_full_screen_bottom_pane_hangs_its_panels_and_prompts_from_the_page_top(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let bottom = focus_pane(&browser, cx, Orientation::Vertical, true);
    assert!(active_pane(&browser, cx).y > page_of(&browser, cx).y + 100.0);
    page_full_screen(&browser, cx, &bottom);
    let page = page_of(&browser, cx);
    assert_eq!(
        active_pane(&browser, cx),
        page,
        "the full-screen page fills the page, split or not"
    );
    let panel = open_panel(&browser, cx, Popover::SiteControls, "site-controls");
    assert_hangs_from("Site Controls", panel, page.y + POPOVER_MARGIN);
    close_panel(&browser, cx);
    let prompt = ask_permission(&browser, cx, &bottom);
    assert_hangs_from("the permission prompt", prompt, page.y + POPOVER_MARGIN);
}

#[gpui::test]
fn in_the_toolbar_layout_a_lower_pane_hangs_its_panels_below_its_own_bar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let bottom = focus_pane(&browser, cx, Orientation::Vertical, true);
    let pane = active_pane(&browser, cx);
    assert!(
        pane.y > page_of(&browser, cx).y + 100.0,
        "the bottom pane {pane:?}"
    );
    let bar = ardia_theme::layout::toolbar::row(false).height;
    let below_bar = pane.y + bar + POPOVER_MARGIN;
    let panel = open_panel(&browser, cx, Popover::SiteControls, "site-controls");
    assert_hangs_from("Site Controls", panel, below_bar);
    close_panel(&browser, cx);
    let prompt = ask_permission(&browser, cx, &bottom);
    assert_hangs_from("the permission prompt", prompt, below_bar);
}

#[gpui::test]
fn in_the_toolbar_layout_a_side_pane_hangs_its_panels_under_the_toolbar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let right = focus_pane(&browser, cx, Orientation::Horizontal, true);
    let pane = active_pane(&browser, cx);
    let page = page_of(&browser, cx);
    assert!(
        pane.x > page.x + 100.0 && pane.y == page.y,
        "the right pane {pane:?}"
    );
    let panel = open_panel(&browser, cx, Popover::SiteControls, "site-controls");
    assert_hangs_from("Site Controls", panel, page.y + POPOVER_MARGIN);
    assert!(
        (pt(panel.right()) - (pane.right() - PANEL_MARGIN)).abs() <= NEAR,
        "Site Controls {panel:?} should end at the right of the focused pane {pane:?}"
    );
    close_panel(&browser, cx);
    let prompt = ask_permission(&browser, cx, &right);
    assert_hangs_from("the permission prompt", prompt, page.y + POPOVER_MARGIN);
    assert!(
        pt(prompt.left()) >= pane.x,
        "the prompt {prompt:?} sits over the focused pane {pane:?}"
    );
}

#[gpui::test]
fn the_selection_search_bar_follows_the_focused_pane(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let right = focus_pane(&browser, cx, Orientation::Horizontal, true);
    let pane = active_pane(&browser, cx);
    browser.host.set_page_selection(
        right,
        Some(PageSelection {
            text: "rust gpui".into(),
            rect: SelectionRect {
                x: 120.0,
                y: 200.0,
                width: 80.0,
                height: 16.0,
            },
        }),
    );
    send(&browser, cx, Msg::Site(SiteMsg::SelectionChanged));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    browser.redraw(cx);
    let bar = browser
        .bounds(cx, "selection-bar")
        .expect("the selection bar");
    assert!(
        pt(bar.left()) >= pane.x && pt(bar.right()) <= pane.right(),
        "the selection bar {bar:?} sits over the focused pane {pane:?}"
    );
}

fn back_history(browser: &Browser, cx: &mut TestAppContext, tab: TabId) -> Bounds<Pixels> {
    browser.host.set_navigation_steps(
        tab.clone(),
        vec![
            NavigationStep {
                url: "https://example.com/first".into(),
                title: "First".into(),
                current: false,
            },
            NavigationStep {
                url: "https://example.com/now".into(),
                title: "Now".into(),
                current: true,
            },
        ],
    );
    send(
        browser,
        cx,
        Msg::PaneOverlay(PaneOverlayMsg::ToggleHistory {
            tab,
            direction: HistoryDirection::Back,
        }),
    );
    settle(browser, cx);
    browser
        .bounds(cx, "history-menu")
        .expect("the history menu opened")
}

#[gpui::test]
fn the_history_menu_opens_beside_the_floating_sidebar_over_the_focused_pane(
    cx: &mut TestAppContext,
) {
    let browser = hidden_sidebar(cx, Side::Left);
    let right = focus_pane(&browser, cx, Orientation::Horizontal, true);
    float_out(&browser, cx);
    let pane = active_pane(&browser, cx);
    assert!(pane.x > 300.0, "the right pane {pane:?}");
    let menu = back_history(&browser, cx, right);
    let peek = peek(&browser, cx);
    assert_beside("the history menu", menu, peek, pane, Side::Left);
}

fn peeking(browser: &Browser) -> bool {
    browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .chrome
        .sidebar_peeking
}

#[gpui::test]
fn the_history_menu_keeps_the_floating_sidebar_out_once_the_pointer_leaves_it(
    cx: &mut TestAppContext,
) {
    let browser = floating(cx, Side::Left);
    let menu = back_history(&browser, cx, browser.active());
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(menu.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(false), window, cx)
        })
        .expect("open");
    for _ in 0..4 {
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        browser.redraw(cx);
    }
    assert!(
        peeking(&browser),
        "the floating sidebar slid away under the open history menu"
    );
    assert_eq!(
        browser.bounds(cx, "history-menu"),
        Some(menu),
        "the history menu moved under the pointer"
    );
}

#[gpui::test]
fn the_hover_card_sits_beside_the_resting_floating_sidebar(cx: &mut TestAppContext) {
    let browser = floating(cx, Side::Left);
    let tab = browser.active();
    let selector: &'static str = Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str());
    let row = browser
        .bounds(cx, selector)
        .expect("the row in the floating sidebar");
    let peek = peek(&browser, cx);
    assert!(peek.contains(&row.center()));
    std::thread::sleep(Duration::from_millis(
        crate::window::hover_hold::PEEK_ARRIVAL_MS + 50,
    ));
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        row.center() + gpui::point(gpui::px(2.), gpui::px(0.)),
        None,
        gpui::Modifiers::none(),
    );
    let mut waited = 0;
    let card = loop {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        if let Some(card) = visual.debug_bounds("tab-hover-card") {
            break card;
        }
        assert!(waited < 2000, "the card shows once the pointer rests");
    };
    let want = pt(peek.right()) + crate::sidebar::hover_card::GAP;
    assert!(
        (pt(card.left()) - want).abs() <= 1.0,
        "the hover card {card:?} should start at {want}, beside the floating sidebar {peek:?}"
    );
    browser
        .handle
        .update(cx, |view, _, _| view.peek.snap(0.6))
        .expect("open");
    browser.redraw(cx);
    if let Some(sliding) = browser.bounds(cx, "tab-hover-card") {
        assert_eq!(
            sliding.left(),
            card.left(),
            "the hover card rode the sidebar's slide"
        );
    }
}
