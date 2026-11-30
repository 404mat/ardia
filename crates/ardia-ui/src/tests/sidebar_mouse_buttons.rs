use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, ProfileId};
use gpui::{Modifiers, MouseButton, NavigationDirection, TestAppContext, VisualTestContext, point};

use super::page_chrome_counts::{sharing_on, taken};
use super::support::Browser;
use crate::sidebar::mouse_buttons::STEP_COUNT;

const BACK: MouseButton = MouseButton::Navigate(NavigationDirection::Back);
const FORWARD: MouseButton = MouseButton::Navigate(NavigationDirection::Forward);

fn profile_of(browser: &Browser) -> ProfileId {
    browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone()
}

fn three_profiles(cx: &mut TestAppContext) -> (Browser, Vec<ProfileId>) {
    let browser = Browser::open(cx);
    let first = profile_of(&browser);
    for name in ["Work", "Play"] {
        browser.act(
            cx,
            Action::CreateProfile {
                name: name.into(),
                color: Some(ardia_theme::ProfileColor::Green),
                icon: None,
            },
        );
    }
    browser.act(
        cx,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: first,
        },
    );
    browser.redraw(cx);
    let order = browser.state().profile_order.clone();
    assert_eq!(order.len(), 3);
    assert_eq!(profile_of(&browser), order[0]);
    (browser, order.to_vec())
}

fn press_over(
    browser: &Browser,
    cx: &mut TestAppContext,
    button: MouseButton,
    x_past_sidebar: f32,
) {
    let sidebar = browser.bounds(cx, "sidebar").expect("the sidebar");
    let center = sidebar.center();
    let at = point(center.x + gpui::px(x_past_sidebar), center.y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_mouse_down(at, button, Modifiers::none());
    visual.simulate_mouse_up(at, button, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn press(browser: &Browser, cx: &mut TestAppContext, button: MouseButton) {
    press_over(browser, cx, button, 0.0);
}

#[gpui::test]
fn the_side_buttons_over_the_sidebar_page_through_profiles_without_wrapping(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("mouse-button-profiles");
    let (browser, order) = three_profiles(cx);
    let _ = taken(&sharing);
    press(&browser, cx, FORWARD);
    assert_eq!(
        profile_of(&browser),
        order[1],
        "forward goes to the next profile"
    );
    press(&browser, cx, FORWARD);
    assert_eq!(profile_of(&browser), order[2]);
    press(&browser, cx, FORWARD);
    assert_eq!(
        profile_of(&browser),
        order[2],
        "the last profile doesn't wrap to the first"
    );
    press(&browser, cx, BACK);
    assert_eq!(
        profile_of(&browser),
        order[1],
        "back goes to the previous profile"
    );
    press(&browser, cx, BACK);
    press(&browser, cx, BACK);
    assert_eq!(
        profile_of(&browser),
        order[0],
        "the first profile doesn't wrap to the last"
    );
    assert_eq!(
        taken(&sharing)(STEP_COUNT),
        4,
        "only the presses that moved count"
    );
}

#[gpui::test]
fn the_side_buttons_slide_the_pages_like_a_swipe(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let window = browser.window.as_str().to_owned();
    let sidebar = browser.bounds(cx, "sidebar").expect("the sidebar");
    let at = sidebar.center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_mouse_down(at, FORWARD, Modifiers::none());
    let moving = crate::sidebar::pager::with_pager(&window, |pager| pager.animating());
    assert!(moving, "the pages slide to the next profile");
    visual.simulate_mouse_up(at, FORWARD, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(profile_of(&browser), order[1]);
}

#[gpui::test]
fn presses_away_from_the_sidebar_or_with_the_setting_off_leave_the_profile_alone(
    cx: &mut TestAppContext,
) {
    let (browser, order) = three_profiles(cx);
    let sidebar = browser.bounds(cx, "sidebar").expect("the sidebar");
    press_over(&browser, cx, FORWARD, f32::from(sidebar.size.width) + 120.0);
    assert_eq!(
        profile_of(&browser),
        order[0],
        "over the page the buttons stay the page's"
    );
    for button in [MouseButton::Middle, MouseButton::Right] {
        press(&browser, cx, button);
        assert_eq!(profile_of(&browser), order[0], "{button:?}");
    }
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("mouseButtonsSwitchProfiles", false),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    press(&browser, cx, FORWARD);
    assert_eq!(profile_of(&browser), order[0], "the setting turns it off");
}
