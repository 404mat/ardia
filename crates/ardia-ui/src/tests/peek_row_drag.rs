use ardia_state::TabId;
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, row_selector as selector};
use crate::sidebar::drag;

fn order(browser: &Browser) -> Vec<TabId> {
    browser
        .state()
        .window(browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default()
}

fn drag_first_between_second_and_third(browser: &Browser, cx: &mut TestAppContext) {
    let tabs = order(browser);
    let (a, b, c) = (&tabs[1], &tabs[2], &tabs[3]);
    let row_a = browser
        .bounds(cx, selector("tab-row", a))
        .expect("row a on screen");
    let row_c = browser
        .bounds(cx, selector("tab-row", c))
        .expect("row c on screen");
    let window = browser.window.as_str().to_owned();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let from = row_a.center();
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let to = point(from.x, row_c.center().y + px(4.));
    let mut ever_lifted = false;
    for step in 1..=12 {
        let t = step as f32 / 12.0;
        let at = point(from.x + px(2.), from.y + (to.y - from.y) * t);
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
        browser.frame(cx);
        let (lifted, on_page) = drag::with_drag(&window, |s| (s.lifted, s.on_page));
        assert!(
            !on_page,
            "step {step}: a drag over the sidebar counts as over the page"
        );
        ever_lifted |= lifted;
        if lifted {
            let ghost = browser
                .bounds(cx, "drag-ghost-face")
                .unwrap_or_else(|| panic!("step {step}: the dragged row's ghost isn't drawn"));
            assert!(
                ghost.size.width > px(40.) && ghost.size.height > px(20.),
                "step {step}: the ghost is {ghost:?}"
            );
        }
    }
    assert!(
        ever_lifted,
        "the row never lifted, so the ghost was never checked"
    );
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        order(browser),
        vec![tabs[0].clone(), b.clone(), a.clone(), c.clone()],
        "the row lands between the second and the third"
    );
    assert!(
        browser.state().split_of(a.as_str()).is_none(),
        "the drop made a split"
    );
}

fn with_three_tabs(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://a.test/");
    browser.new_tab(cx, "https://b.test/");
    browser.new_tab(cx, "https://c.test/");
    browser
}

#[gpui::test]
fn a_row_dragged_in_the_revealed_hidden_sidebar_stays_drawn_and_lands(cx: &mut TestAppContext) {
    let browser = with_three_tabs(cx);
    browser.reveal_floating_sidebar(cx);
    browser.settle_rows(cx);
    drag_first_between_second_and_third(&browser, cx);
}

#[gpui::test]
fn a_row_dragged_in_the_docked_sidebar_stays_drawn_and_lands(cx: &mut TestAppContext) {
    let browser = with_three_tabs(cx);
    browser.settle_rows(cx);
    drag_first_between_second_and_third(&browser, cx);
}
