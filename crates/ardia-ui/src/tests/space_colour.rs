use std::time::Duration;

use ardia_state::{Action, ProfileId};
use gpui::{Modifiers, TestAppContext, VisualTestContext};

use super::support::Browser;
use crate::sidebar::motion_clock;

struct Trace {
    from: gpui::Rgba,
    to: gpui::Rgba,
    seen: Vec<gpui::Rgba>,
}

fn top(browser: &Browser, cx: &mut TestAppContext) -> gpui::Rgba {
    browser.view(cx, |view| {
        view.backdrop
            .shown()
            .map(|spec| spec.top)
            .expect("a backdrop")
    })
}

fn three_profiles(cx: &mut TestAppContext) -> (Browser, Vec<ProfileId>) {
    let browser = Browser::open(cx);
    for (name, color) in [
        ("Work", ardia_theme::ProfileColor::Green),
        ("School", ardia_theme::ProfileColor::Orange),
    ] {
        browser.act(
            cx,
            Action::CreateProfile {
                name: name.into(),
                color: Some(color),
                icon: None,
            },
        );
    }
    let order = browser.state().profile_order.to_vec();
    motion_clock::step_by_hand();
    browser.redraw(cx);
    settle(&browser, cx);
    (browser, order)
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..90 {
        motion_clock::advance(Duration::from_millis(16));
        browser.redraw(cx);
    }
}

fn film(
    browser: &Browser,
    cx: &mut TestAppContext,
    switch: impl FnOnce(&Browser, &mut TestAppContext),
) -> Trace {
    let from = top(browser, cx);
    switch(browser, cx);
    let mut seen = Vec::new();
    for _ in 0..40 {
        browser.redraw(cx);
        seen.push(top(browser, cx));
        motion_clock::advance(Duration::from_millis(16));
    }
    settle(browser, cx);
    Trace {
        from,
        to: top(browser, cx),
        seen,
    }
}

fn distance(a: gpui::Rgba, b: gpui::Rgba) -> f32 {
    (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() + (a.a - b.a).abs()
}

fn assert_cross_fades(trace: &Trace, how: &str) {
    let span = distance(trace.from, trace.to);
    assert!(
        span > 0.02,
        "{how}: the two profiles have different colours"
    );
    let biggest_step = trace
        .seen
        .windows(2)
        .map(|pair| distance(pair[0], pair[1]))
        .chain(trace.seen.first().map(|first| distance(trace.from, *first)))
        .fold(0.0, f32::max);
    let between = trace
        .seen
        .iter()
        .filter(|c| distance(**c, trace.from) > span * 0.1 && distance(**c, trace.to) > span * 0.1)
        .count();
    assert!(
        between >= 4 && biggest_step < span * 0.5,
        "{how}: the window colour cross-fades over several frames instead of jumping \
         (frames in between {between}, biggest step {biggest_step:.3} of {span:.3})"
    );
}

#[gpui::test]
fn a_profile_shortcut_cross_fades_the_window_colour(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let next = order[1].clone();
    let trace = film(&browser, cx, |browser, cx| {
        browser.act(
            cx,
            Action::SwitchProfile {
                window: browser.window.clone(),
                profile: next,
            },
        );
    });
    motion_clock::run_freely();
    assert_cross_fades(&trace, "shortcut");
}

#[gpui::test]
fn clicking_a_far_profile_dot_cross_fades_without_passing_through_the_middle_profile(
    cx: &mut TestAppContext,
) {
    let (browser, order) = three_profiles(cx);
    let far = order[2].clone();
    let selector: &'static str = Box::leak(format!("profile-dot:{far}").into_boxed_str());
    let dot = browser.bounds(cx, selector).expect("the far profile's dot");
    let trace = film(&browser, cx, |browser, cx| {
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_click(dot.center(), Modifiers::none());
    });
    motion_clock::run_freely();
    assert_eq!(
        browser
            .state()
            .window(browser.window.as_str())
            .map(|w| w.profile_id.clone()),
        Some(far)
    );
    assert_cross_fades(&trace, "dot click");
}
