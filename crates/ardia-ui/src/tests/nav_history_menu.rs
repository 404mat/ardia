use ardia_state::actions::{Action, PageUpdate};
use ardia_state::settings::SettingsPatch;
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext};

use super::support::Browser;
use crate::content::nav_buttons::LONG_PRESS;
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
    let mut patch = SettingsPatch::new();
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
        assert!(
            browser.bounds(cx, "history-menu").is_none(),
            "{name}: a short click doesn't open the menu"
        );
    }
}
