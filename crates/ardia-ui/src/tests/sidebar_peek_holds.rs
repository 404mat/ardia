use std::time::Duration;

use ardia_state::windows::Popover;
use ardia_state::{Action, NewTab};
use gpui::TestAppContext;

use super::support::Browser;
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

fn downloads_popover(browser: &Browser) -> bool {
    matches!(
        browser
            .state()
            .window(browser.window.as_str())
            .expect("window")
            .chrome
            .popover,
        Some(Popover::Downloads)
    )
}

fn a_finished_download() -> ardia_state::downloads::Download {
    ardia_state::downloads::Download {
        id: ardia_state::DownloadId::new("peek-d1"),
        url: "https://files.example/report.pdf".into(),
        filename: "report.pdf".into(),
        path: "/nowhere/report.pdf".into(),
        state: ardia_state::downloads::DownloadState::Finished,
        paused: false,
        dangerous: None,
        received: 10.0,
        total: 10.0,
        speed: 0.0,
        mime_type: String::new(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Default::default(),
    }
}

fn peeking_sidebar_downloads(browser: &Browser, cx: &mut TestAppContext, address: &str) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("addressBar", address),
            from_sync: false,
        },
    );
    browser.act(
        cx,
        Action::UpsertDownload {
            download: Box::new(a_finished_download()),
        },
    );
    hide_sidebar(browser, cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(false), window, cx);
            view.handle(Msg::EdgeHover(true), window, cx);
        })
        .expect("open");
    settles(browser, cx);
    assert!(peeking(browser));
}

#[gpui::test]
fn a_second_press_on_a_peeking_footer_downloads_button_closes_the_panel_beside_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    peeking_sidebar_downloads(&browser, cx, "sidebar");
    browser.click(cx, "downloads-button");
    assert!(
        downloads_popover(&browser),
        "the first press opens the panel"
    );
    let button = browser.bounds(cx, "downloads-button").expect("the button");
    let panel = browser.bounds(cx, "downloads-popover").expect("the panel");
    assert!(
        panel.bottom() <= button.top() && button.top() - panel.bottom() < gpui::px(24.0),
        "the panel hangs right above its footer button: {panel:?} {button:?}"
    );
    browser.click(cx, "downloads-button");
    assert!(
        !downloads_popover(&browser),
        "the second press closes the panel"
    );
}

#[gpui::test]
fn a_second_press_on_a_peeking_header_downloads_button_closes_the_panel(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    peeking_sidebar_downloads(&browser, cx, "toolbar");
    browser.click(cx, "downloads-button");
    assert!(
        downloads_popover(&browser),
        "the first press opens the panel"
    );
    browser.click(cx, "downloads-button");
    assert!(
        !downloads_popover(&browser),
        "the second press closes the panel"
    );
}
