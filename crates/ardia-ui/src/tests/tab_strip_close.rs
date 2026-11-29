use ardia_state::model::TabLayout;
use ardia_state::{Action, TabId};
use gpui::{Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, point, px};

use super::support::Browser;

fn selector(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{}", tab.as_str()).into_boxed_str())
}

fn top_strip(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout: TabLayout::Top,
        },
    );
    browser
}

fn hover(browser: &Browser, cx: &mut TestAppContext, at: gpui::Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn title_and_close(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
) -> (Bounds<Pixels>, Option<Bounds<Pixels>>) {
    let title = browser
        .bounds(cx, selector("strip-title", tab))
        .expect("the chip's title");
    (title, browser.bounds(cx, selector("strip-close", tab)))
}

#[gpui::test]
fn a_hovered_strip_tab_clips_its_title_before_the_close_button(cx: &mut TestAppContext) {
    let browser = top_strip(cx);
    let tab = browser.new_tab(
        cx,
        "https://example.org/a-page-with-a-title-long-enough-to-clip",
    );
    let other = browser.new_tab(cx, "https://example.net/");
    for shown in [tab, other] {
        let chip = browser
            .bounds(cx, selector("strip-tab", &shown))
            .expect("the strip chip");
        let (resting, resting_close) = title_and_close(&browser, cx, &shown);
        hover(&browser, cx, chip.center());
        let (title, close) = title_and_close(&browser, cx, &shown);
        let close = close.expect("the hovered chip shows its close button");
        assert!(
            title.right() <= close.left(),
            "the title's clip edge {:?} runs under the close button at {:?}",
            title.right(),
            close.left()
        );
        assert_eq!(
            resting.right() - title.right(),
            close.size.width,
            "hovering gives the close button its own room"
        );
        assert!(
            resting_close.is_none(),
            "the close button waits for the pointer"
        );
        hover(&browser, cx, point(px(1.), px(400.)));
        let (back, close) = title_and_close(&browser, cx, &shown);
        assert!(close.is_none(), "leaving hides the close button");
        assert_eq!(back, resting, "leaving gives the title its room back");
    }
}
