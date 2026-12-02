use std::time::Duration;

use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId};
use gpui::{
    InputEvent, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, NavigationDirection, Pixels,
    Point, TestAppContext, VisualTestContext,
};

use super::page_chrome_counts::{sharing_on, taken};
use super::support::Browser;
use crate::UiHost;
use crate::mock::MockUiHost;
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

fn add_profiles(host: &MockUiHost) {
    for name in ["Work", "Play"] {
        host.dispatch(Action::CreateProfile {
            name: name.into(),
            color: Some(ardia_theme::ProfileColor::Green),
            icon: None,
        });
    }
}

fn three_profiles(cx: &mut TestAppContext) -> (Browser, Vec<ProfileId>) {
    let browser = Browser::open_with(cx, add_profiles);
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
    at: Point<Pixels>,
    modifiers: Modifiers,
) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, modifiers);
    visual.simulate_mouse_down(at, button, modifiers);
    visual.simulate_mouse_up(at, button, modifiers);
    visual.run_until_parked();
    browser.redraw(cx);
}

fn press(browser: &Browser, cx: &mut TestAppContext, button: MouseButton) {
    let at = browser.bounds(cx, "sidebar").expect("the sidebar").center();
    press_over(browser, cx, button, at, Modifiers::none());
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
    browser.act(
        cx,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: order[1].clone(),
        },
    );
    browser.redraw(cx);
    browser.new_tab(cx, "https://example.com/other-space");
    browser.redraw(cx);
    let page = browser.bounds(cx, "page").expect("the page").center();
    for button in [BACK, FORWARD] {
        press_over(&browser, cx, button, page, Modifiers::none());
        assert_eq!(profile_of(&browser), order[1], "over the page: {button:?}");
    }
    for button in [MouseButton::Middle, MouseButton::Right] {
        press(&browser, cx, button);
        assert_eq!(profile_of(&browser), order[1], "{button:?}");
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
    assert_eq!(profile_of(&browser), order[1], "the setting turns it off");
}

#[gpui::test]
fn presses_faster_than_a_frame_each_take_one_step(cx: &mut TestAppContext) {
    let sharing = sharing_on("mouse-button-burst");
    let (browser, order) = three_profiles(cx);
    let _ = taken(&sharing);
    let at = browser.bounds(cx, "sidebar").expect("the sidebar").center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    let down = MouseDownEvent {
        button: FORWARD,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    };
    let up = MouseUpEvent {
        button: FORWARD,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 1,
    };
    visual.update(|window, cx| {
        for _ in 0..3 {
            window.dispatch_event(down.clone().to_platform_input(), cx);
            window.dispatch_event(up.clone().to_platform_input(), cx);
        }
    });
    visual.run_until_parked();
    assert_eq!(
        profile_of(&browser),
        order[2],
        "two steps, then the last profile holds"
    );
    assert_eq!(taken(&sharing)(STEP_COUNT), 2);
}

#[gpui::test]
fn a_button_bound_to_a_mouse_shortcut_is_left_to_the_shortcut(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    browser.act(
        cx,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: order[1].clone(),
        },
    );
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set(
                "mouseShortcuts",
                serde_json::json!({ "newTab": ["mouse:5"], "closeTab": ["mouse:4"] }),
            ),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    for button in [BACK, FORWARD] {
        press(&browser, cx, button);
        assert_eq!(profile_of(&browser), order[1], "{button:?} is bound");
    }
}

#[gpui::test]
fn modified_side_buttons_do_not_page_the_sidebar(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let at = browser.bounds(cx, "sidebar").expect("the sidebar").center();
    for modifiers in [
        Modifiers::shift(),
        Modifiers {
            control: true,
            ..Modifiers::none()
        },
        Modifiers {
            alt: true,
            ..Modifiers::none()
        },
        Modifiers {
            platform: true,
            ..Modifiers::none()
        },
    ] {
        press_over(&browser, cx, FORWARD, at, modifiers);
        assert_eq!(profile_of(&browser), order[0], "{modifiers:?}");
    }
    press(&browser, cx, FORWARD);
    assert_eq!(profile_of(&browser), order[1], "plain forward still pages");
}

#[gpui::test]
fn side_buttons_page_a_hovered_floating_sidebar_without_closing_it(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let page = browser.bounds(cx, "page").expect("the page").center();
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.dock.snap(0.0))
        .expect("the browser window");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "sidebar").is_none());
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(page, None, Modifiers::none());
    visual.simulate_mouse_move(gpui::point(gpui::px(1.), page.y), None, Modifiers::none());
    visual.run_until_parked();
    let peeking = || {
        browser
            .state()
            .window(browser.window.as_str())
            .expect("the window")
            .chrome
            .sidebar_peeking
    };
    assert!(peeking(), "moving to the edge opened the sidebar");
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.peek.snap(1.0);
            window.refresh();
            cx.notify();
        })
        .expect("the browser window");
    browser.redraw(cx);
    let at = browser
        .bounds(cx, "peek-sidebar")
        .expect("the floating sidebar")
        .center();
    for (button, expected) in [(FORWARD, &order[1]), (BACK, &order[0])] {
        press_over(&browser, cx, button, at, Modifiers::none());
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        assert_eq!(&profile_of(&browser), expected);
        assert!(peeking(), "{button:?} left the sidebar open");
        assert!(browser.bounds(cx, "peek-sidebar").is_some());
    }
}

#[gpui::test]
fn a_private_window_and_a_single_profile_window_do_not_page(cx: &mut TestAppContext) {
    let sharing = sharing_on("mouse-button-one-profile");
    let single = Browser::open(cx);
    assert_eq!(single.state().profile_order.len(), 1);
    let private = Browser::open_kind(cx, WindowKind::Incognito, add_profiles);
    assert!(private.state().profile_order.len() > 1);
    let _ = taken(&sharing);
    for browser in [&single, &private] {
        let profile = profile_of(browser);
        for button in [BACK, FORWARD] {
            press(browser, cx, button);
            assert_eq!(profile_of(browser), profile);
        }
    }
    assert_eq!(taken(&sharing)(STEP_COUNT), 0);
}

#[gpui::test]
fn the_horizontal_tab_strip_leaves_side_buttons_alone(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout: TabLayout::Top,
        },
    );
    browser.redraw(cx);
    let at = browser
        .bounds(cx, "tab-strip")
        .expect("the top tabs")
        .center();
    press_over(&browser, cx, FORWARD, at, Modifiers::none());
    assert_eq!(profile_of(&browser), order[0]);
}
