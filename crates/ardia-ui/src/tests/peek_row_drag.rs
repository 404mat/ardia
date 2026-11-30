use ardia_state::TabId;
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

use super::support::Browser;
use crate::msg::Msg;
use crate::sidebar::drag;

fn selector(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{}", tab.as_str()).into_boxed_str())
}

fn order(browser: &Browser) -> Vec<TabId> {
    browser
        .state()
        .window(browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default()
}

fn hide_and_reveal_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.dock.snap(0.0))
        .expect("open");
    browser.redraw(cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(true), window, cx);
            view.handle(Msg::EdgeHover(false), window, cx);
            view.handle(Msg::EdgeHover(true), window, cx);
            view.peek.snap(1.0);
        })
        .expect("open");
    browser.redraw(cx);
    assert!(
        browser
            .state()
            .window(browser.window.as_str())
            .expect("window")
            .chrome
            .sidebar_peeking,
        "the hidden sidebar is out"
    );
}

fn drag_first_below_third(browser: &Browser, cx: &mut TestAppContext) {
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
    for step in 1..=12 {
        let t = step as f32 / 12.0;
        let at = point(from.x + px(2.), from.y + (to.y - from.y) * t);
        visual.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let (lifted, on_page) = drag::with_drag(&window, |s| (s.lifted, s.on_page));
        assert!(
            !on_page,
            "step {step}: a drag over the sidebar counts as over the page"
        );
        if lifted {
            let ghost = visual
                .debug_bounds("drag-ghost-face")
                .unwrap_or_else(|| panic!("step {step}: the dragged row's ghost isn't drawn"));
            assert!(
                ghost.size.width > px(40.) && ghost.size.height > px(20.),
                "step {step}: the ghost is {ghost:?}"
            );
        }
    }
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let order = order(browser);
    let at = |t: &TabId| order.iter().position(|x| x == t).expect("listed");
    assert!(at(b) < at(a), "{order:?}");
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
    hide_and_reveal_sidebar(&browser, cx);
    browser.settle_rows(cx);
    drag_first_below_third(&browser, cx);
}

#[gpui::test]
fn a_row_dragged_in_the_docked_sidebar_stays_drawn_and_lands(cx: &mut TestAppContext) {
    let browser = with_three_tabs(cx);
    browser.settle_rows(cx);
    drag_first_below_third(&browser, cx);
}
