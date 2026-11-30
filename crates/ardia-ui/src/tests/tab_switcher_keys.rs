use gpui::{TestAppContext, VisualTestContext, point, px};

use crate::tests::support::Browser;

fn browser_with_tabs(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("tabSwitcherOrder", "inOrder"),
            from_sync: false,
        },
    );
    for i in 0..3 {
        browser.new_tab(cx, &format!("https://site{i}.example/"));
    }
    browser
}

fn open(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "ctrl-tab");
    std::thread::sleep(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_some(),
        "the switcher shows"
    );
}

fn picked_after(cx: &mut TestAppContext, keys: &str) -> ardia_state::TabId {
    let browser = browser_with_tabs(cx);
    open(&browser, cx);
    if !keys.is_empty() {
        browser.keys(cx, keys);
    }
    browser.keys(cx, "enter");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "Return picks and closes"
    );
    browser.active()
}

#[gpui::test]
fn the_arrow_keys_move_the_open_switchers_pick(cx: &mut TestAppContext) {
    let first = picked_after(cx, "");
    let moved = picked_after(cx, "right");
    assert_ne!(first, moved, "→ moves the pick before Return takes it");
    let back = picked_after(cx, "right left");
    assert_eq!(first, back, "← moves it back");
}

#[gpui::test]
fn escape_or_a_click_outside_closes_the_switcher_without_switching(cx: &mut TestAppContext) {
    let browser = browser_with_tabs(cx);
    let before = browser.active();
    open(&browser, cx);
    browser.keys(cx, "escape");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-switcher").is_none());
    assert_eq!(browser.active(), before);

    open(&browser, cx);
    let panel = browser.bounds(cx, "tab-switcher").expect("the switcher");
    let outside = point(panel.origin.x, panel.origin.y - px(40.));
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(outside, gpui::Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "a click outside the panel closes it"
    );
    assert_eq!(browser.active(), before);
}

#[gpui::test]
fn releasing_control_takes_the_pick_wherever_the_keyboard_is(cx: &mut TestAppContext) {
    let browser = browser_with_tabs(cx);
    let before = browser.active();
    open(&browser, cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_modifiers_change(gpui::Modifiers {
        control: true,
        ..gpui::Modifiers::none()
    });
    visual.run_until_parked();
    assert!(
        browser.bounds(cx, "tab-switcher").is_some(),
        "the switcher stays while ⌃ is held"
    );
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_modifiers_change(gpui::Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "releasing ⌃ takes the pick and closes the switcher"
    );
    assert_ne!(browser.active(), before, "the picked tab is shown");
}
