use ardia_state::actions::{Action, PageUpdate};
use ardia_state::settings::SettingsPatch;
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext};

use super::sharing::on as sharing_on;
use super::support::Browser;
use crate::content::nav_buttons::{HANDOFF, LONG_PRESS, STATE_IN, STATE_OUT};
use crate::window::page_overlays::NavigationStep;

fn with_history(cx: &mut TestAppContext, layout: &[(&str, &str)]) -> Browser {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.stage(|staged| {
        staged.navigation.insert(
            tab.clone(),
            [
                "https://a.example/",
                "https://b.example/",
                "https://c.example/",
            ]
            .iter()
            .enumerate()
            .map(|(index, url)| NavigationStep {
                url: (*url).into(),
                title: format!("Page {index}"),
                current: index == 2,
            })
            .collect(),
        );
    });
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: PageUpdate {
                can_go_back: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    let mut patch = SettingsPatch::new().set("sidebarWidth", 236);
    for (key, value) in layout {
        patch = patch.set(key, *value);
    }
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
    browser.redraw(cx);
    browser
}

fn right_click(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn long_press(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    cx.executor().advance_clock(LONG_PRESS);
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "history-menu").is_some(),
        "{selector}: holding the button opens the history menu"
    );
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

type Layout = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
);

const LAYOUTS: &[Layout] = &[
    ("toolbar", &[], "toolbar-back"),
    (
        "address in the sidebar",
        &[("addressBar", "sidebar")],
        "arc-back",
    ),
];

#[gpui::test]
fn right_clicking_back_opens_its_history_menu_in_every_layout(cx: &mut TestAppContext) {
    for (name, layout, back) in LAYOUTS {
        let browser = with_history(cx, layout);
        assert!(browser.bounds(cx, "history-menu").is_none(), "{name}");
        right_click(&browser, cx, back);
        assert!(
            browser.bounds(cx, "history-menu").is_some(),
            "{name}: right-clicking {back} opens the history menu"
        );
        assert!(
            browser.bounds(cx, "history-item-0").is_some(),
            "{name}: the menu lists the pages behind"
        );
    }
}

#[gpui::test]
fn holding_back_opens_its_history_menu_and_does_not_go_back(cx: &mut TestAppContext) {
    for (name, layout, back) in LAYOUTS {
        let browser = with_history(cx, layout);
        browser.host.take_calls();
        long_press(&browser, cx, back);
        assert!(
            browser.bounds(cx, "history-menu").is_some(),
            "{name}: the menu stays open after the press ends"
        );
        assert!(
            !browser
                .host
                .take_calls()
                .iter()
                .any(|call| matches!(call, crate::mock::HostCall::Back(_))),
            "{name}: a long press doesn't also go back"
        );
    }
}

#[gpui::test]
fn a_short_click_on_back_still_goes_back_in_every_layout(cx: &mut TestAppContext) {
    for (name, layout, back) in LAYOUTS {
        let browser = with_history(cx, layout);
        browser.host.take_calls();
        browser.click(cx, back);
        let backs = browser
            .host
            .take_calls()
            .iter()
            .filter(|call| matches!(call, crate::mock::HostCall::Back(_)))
            .count();
        assert_eq!(backs, 1, "{name}: clicking {back} goes back once");
        cx.executor().advance_clock(LONG_PRESS);
        browser.redraw(cx);
        assert!(
            browser.bounds(cx, "history-menu").is_none(),
            "{name}: a short click doesn't open the menu"
        );
    }
}

#[gpui::test]
fn a_history_click_paints_then_retires_the_handoff_in_both_layouts(cx: &mut TestAppContext) {
    for (name, layout, back) in LAYOUTS {
        let browser = with_history(cx, layout);
        let incoming = "history-handoff-incoming";
        assert!(browser.bounds(cx, incoming).is_none(), "{name}: at rest");
        browser.click(cx, back);
        cx.executor().advance_clock(HANDOFF / 4);
        browser.redraw(cx);
        let in_flight = browser.bounds(cx, incoming).expect("the incoming glyph");
        assert!(
            in_flight.center().x > browser.bounds(cx, back).expect("Back").center().x,
            "{name}: the incoming chevron starts to the right of centre"
        );
        cx.executor().advance_clock(HANDOFF);
        browser.redraw(cx);
        assert!(browser.bounds(cx, incoming).is_none(), "{name}: settled");
    }
}

#[gpui::test]
fn reload_and_stop_cross_fade_in_both_layouts(cx: &mut TestAppContext) {
    for (name, layout, _) in LAYOUTS {
        let browser = with_history(cx, layout);
        let reload = "nav-reload-glyph";
        let stop = "nav-stop-glyph";
        let set_loading = |cx: &mut TestAppContext, loading| {
            browser.act(
                cx,
                Action::UpdatePage {
                    tab: browser.active(),
                    update: PageUpdate {
                        loading: Some(loading),
                        ..PageUpdate::default()
                    },
                },
            );
            browser.redraw(cx);
        };
        assert!(
            browser.bounds(cx, reload).is_some(),
            "{name}: Reload at rest"
        );
        assert!(
            browser.bounds(cx, stop).is_none(),
            "{name}: no Stop at rest"
        );
        for (loading, duration, settled, hidden) in [
            (true, STATE_IN, stop, reload),
            (false, STATE_OUT, reload, stop),
        ] {
            set_loading(cx, loading);
            cx.executor().advance_clock(duration / 2);
            browser.redraw(cx);
            assert!(browser.bounds(cx, reload).is_some(), "{name}: Reload fades");
            assert!(browser.bounds(cx, stop).is_some(), "{name}: Stop fades");
            cx.executor().advance_clock(duration);
            browser.redraw(cx);
            assert!(
                browser.bounds(cx, settled).is_some(),
                "{name}: glyph settles"
            );
            assert!(
                browser.bounds(cx, hidden).is_none(),
                "{name}: other glyph leaves"
            );
        }
    }
}

#[gpui::test]
fn disabled_sidebar_history_buttons_do_not_open_the_header_menu(cx: &mut TestAppContext) {
    for button in ["arc-back", "arc-forward"] {
        let browser = with_history(cx, &[("addressBar", "sidebar")]);
        browser.act(
            cx,
            Action::UpdatePage {
                tab: browser.active(),
                update: PageUpdate {
                    can_go_back: Some(false),
                    can_go_forward: Some(false),
                    ..PageUpdate::default()
                },
            },
        );
        browser.redraw(cx);
        right_click(&browser, cx, button);
        assert!(
            browser.bounds(cx, "context-menu").is_none(),
            "{button}: the sidebar header menu must stay closed"
        );
        assert!(browser.bounds(cx, "history-menu").is_none());
    }
}

fn click_sequence_zooms(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: &'static str,
    counts: &[usize],
) -> usize {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    cx.executor().advance_clock(super::support::CLICK_REACH);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let before = visual.titlebar_double_clicks();
    for &click_count in counts {
        visual.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        visual.simulate_event(gpui::MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
        });
        visual.run_until_parked();
    }
    let zooms = visual.titlebar_double_clicks() - before;
    browser.redraw(cx);
    zooms
}

fn double_click_zooms(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> usize {
    click_sequence_zooms(browser, cx, selector, &[1, 2])
}

fn triple_click_zooms(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> usize {
    click_sequence_zooms(browser, cx, selector, &[1, 2, 3])
}

fn single_click_zooms(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) -> usize {
    click_sequence_zooms(browser, cx, selector, &[1])
}

type NavButtonSet = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
    &'static str,
    &'static str,
);

const NAV_BUTTON_SETS: &[NavButtonSet] = &[
    (
        "toolbar",
        &[],
        "toolbar-back",
        "toolbar-forward",
        "toolbar-reload",
    ),
    (
        "address in the sidebar",
        &[("addressBar", "sidebar")],
        "arc-back",
        "arc-forward",
        "arc-reload",
    ),
];

#[gpui::test]
fn double_clicking_disabled_nav_buttons_zooms_once_without_dragging(cx: &mut TestAppContext) {
    let sharing = sharing_on("disabled-nav-buttons-zoom");
    for (name, layout, back, forward, reload) in NAV_BUTTON_SETS {
        let browser = with_history(cx, layout);
        browser.act(
            cx,
            Action::UpdatePage {
                tab: browser.active(),
                update: PageUpdate {
                    url: Some(String::new()),
                    can_go_back: Some(false),
                    can_go_forward: Some(false),
                    ..PageUpdate::default()
                },
            },
        );
        browser.redraw(cx);
        browser.host.take_calls();
        let _ = sharing.taken("window_drags_native");
        for button in [*back, *forward, *reload] {
            assert_eq!(
                single_click_zooms(&browser, cx, button),
                0,
                "{name}: a single click on disabled {button} does not zoom"
            );
            assert_eq!(
                sharing.taken("window_drags_native"),
                0,
                "{name}: a single click on disabled {button} does not start a window drag"
            );
            assert_eq!(
                double_click_zooms(&browser, cx, button),
                1,
                "{name}: double-clicking disabled {button} zooms the window like the titlebar"
            );
            assert_eq!(
                triple_click_zooms(&browser, cx, button),
                1,
                "{name}: triple-clicking disabled {button} zooms once without toggling back"
            );
        }
        assert!(
            !browser.host.take_calls().iter().any(|call| matches!(
                call,
                crate::mock::HostCall::Back(_)
                    | crate::mock::HostCall::Forward(_)
                    | crate::mock::HostCall::Reload { .. }
            )),
            "{name}: disabled buttons never navigate or reload"
        );
        assert!(browser.bounds(cx, "history-menu").is_none(), "{name}");
    }
}

#[gpui::test]
fn double_clicking_an_enabled_back_button_navigates_without_zooming(cx: &mut TestAppContext) {
    for (name, layout, back, forward, _) in NAV_BUTTON_SETS {
        let browser = with_history(cx, layout);
        browser.host.take_calls();
        assert_eq!(
            double_click_zooms(&browser, cx, back),
            0,
            "{name}: enabled {back} keeps its double-click"
        );
        let backs = browser
            .host
            .take_calls()
            .iter()
            .filter(|call| matches!(call, crate::mock::HostCall::Back(_)))
            .count();
        assert!(
            backs >= 1,
            "{name}: double-clicking enabled {back} goes back"
        );
        assert_eq!(
            double_click_zooms(&browser, cx, forward),
            1,
            "{name}: Forward beside an enabled Back still zooms while disabled"
        );
    }
}

#[gpui::test]
fn rapid_second_click_after_back_disables_itself_does_not_zoom(cx: &mut TestAppContext) {
    for (name, layout, back, _, _) in NAV_BUTTON_SETS {
        let browser = with_history(cx, layout);
        browser.host.take_calls();
        assert_eq!(
            click_sequence_zooms(&browser, cx, back, &[1]),
            0,
            "{name}: first click on enabled {back} does not zoom"
        );
        browser.act(
            cx,
            Action::UpdatePage {
                tab: browser.active(),
                update: PageUpdate {
                    can_go_back: Some(false),
                    ..PageUpdate::default()
                },
            },
        );
        browser.redraw(cx);
        assert_eq!(
            click_sequence_zooms(&browser, cx, back, &[2]),
            0,
            "{name}: second click of an enabled-to-disabled Back sequence never zooms"
        );
        assert_eq!(
            double_click_zooms(&browser, cx, back),
            1,
            "{name}: a fresh double-click once Back is disabled still zooms"
        );
    }
}

fn with_history_both_ways(cx: &mut TestAppContext, layout: &[(&str, &str)]) -> Browser {
    let browser = with_history(cx, layout);
    let tab = browser.active();
    browser.host.stage(|staged| {
        staged.navigation.insert(
            tab.clone(),
            [
                "https://a.example/",
                "https://b.example/",
                "https://c.example/",
            ]
            .iter()
            .enumerate()
            .map(|(index, url)| NavigationStep {
                url: (*url).into(),
                title: format!("Page {index}"),
                current: index == 1,
            })
            .collect(),
        );
    });
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: PageUpdate {
                can_go_back: Some(true),
                can_go_forward: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
    browser
}

fn float_the_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.dock.snap(0.0);
            view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
            view.peek.snap(1.0);
        })
        .expect("open");
    browser.redraw(cx);
}

fn assert_menu_hangs_under(
    browser: &Browser,
    cx: &mut TestAppContext,
    name: &str,
    button: &'static str,
) {
    let anchor = browser
        .bounds(cx, button)
        .unwrap_or_else(|| panic!("{name}: {button} is on screen"));
    let menu = browser
        .bounds(cx, "history-menu")
        .unwrap_or_else(|| panic!("{name}: {button} opens the history menu"));
    let under = anchor.origin.y + anchor.size.height;
    assert!(
        menu.origin.y >= under && menu.origin.y <= under + gpui::px(24.0),
        "{name}: the menu opened by {button} starts just below it, button {anchor:?}, menu {menu:?}"
    );
    let center = anchor.center().x;
    assert!(
        menu.origin.x <= center && center <= menu.origin.x + menu.size.width,
        "{name}: the menu opened by {button} sits under it, button {anchor:?}, menu {menu:?}"
    );
}

type AnchorLayout = (
    &'static str,
    &'static [(&'static str, &'static str)],
    bool,
    [&'static str; 2],
);

const ANCHOR_LAYOUTS: &[AnchorLayout] = &[
    ("toolbar", &[], false, ["toolbar-back", "toolbar-forward"]),
    (
        "address in a docked left sidebar",
        &[("addressBar", "sidebar")],
        false,
        ["arc-back", "arc-forward"],
    ),
    (
        "address in a docked right sidebar",
        &[("addressBar", "sidebar"), ("sidebarSide", "right")],
        false,
        ["arc-back", "arc-forward"],
    ),
    (
        "address in a floating sidebar",
        &[("addressBar", "sidebar")],
        true,
        ["arc-back", "arc-forward"],
    ),
];

#[gpui::test]
fn the_history_menu_hangs_under_the_button_that_opened_it_in_every_layout(cx: &mut TestAppContext) {
    for (name, layout, floating, buttons) in ANCHOR_LAYOUTS {
        for &button in buttons {
            let browser = with_history_both_ways(cx, layout);
            if *floating {
                float_the_sidebar(&browser, cx);
            }
            right_click(&browser, cx, button);
            assert_menu_hangs_under(&browser, cx, name, button);
        }
    }
}

#[gpui::test]
fn holding_a_sidebar_history_button_opens_the_menu_under_it(cx: &mut TestAppContext) {
    for button in ["arc-back", "arc-forward"] {
        let browser = with_history_both_ways(cx, &[("addressBar", "sidebar")]);
        long_press(&browser, cx, button);
        assert_menu_hangs_under(&browser, cx, "hold", button);
    }
}
