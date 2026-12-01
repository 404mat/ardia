use ardia_state::model::Orientation;
use ardia_state::{Action, PageUpdate, TabId};
use gpui::TestAppContext;

use super::support::Browser;

fn page_full_screen(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, on: bool) {
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                fullscreen: Some(on),
                ..PageUpdate::default()
            },
        },
    );
    for _ in 0..3 {
        browser.redraw(cx);
        cx.executor()
            .advance_clock(crate::window::page_full_screen::DRAW_WAIT);
    }
    cx.run_until_parked();
    browser.redraw(cx);
}

#[gpui::test]
fn only_the_full_screen_pages_own_cover_keeps_its_shape(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.example");
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first.clone(), second.clone()],
            orientation: Orientation::Horizontal,
        },
    );
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    page_full_screen(&browser, cx, &first, true);
    assert_eq!(
        browser.host.take_cover_asks(),
        vec![(first.clone(), true)],
        "the page going full screen is pictured keeping its shape"
    );
    page_full_screen(&browser, cx, &first, false);
    let mut asks = browser.host.take_cover_asks();
    asks.sort();
    let mut expected = vec![(first, true), (second, false)];
    expected.sort();
    assert_eq!(
        asks, expected,
        "on the way out the page keeps its shape and its split sibling fills its pane"
    );
}
