use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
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

#[gpui::test]
fn a_double_click_that_selects_a_strip_tab_does_not_close_it(cx: &mut TestAppContext) {
    let browser = top_strip(cx);
    let first = browser.new_tab(cx, "https://example.org/first");
    let second = browser.new_tab(cx, "https://example.net/second");
    assert_eq!(browser.active(), second);
    let chip = browser
        .bounds(cx, selector("strip-tab", &first))
        .expect("the strip chip");
    hover(&browser, cx, chip.center());
    let (_, close) = title_and_close(&browser, cx, &first);
    let at = close
        .expect("the hovered chip shows its close button")
        .center();
    hover(&browser, cx, point(px(1.), px(400.)));
    assert!(title_and_close(&browser, cx, &first).1.is_none());
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(browser.active(), first, "the first click selects the tab");
    hover(&browser, cx, at);
    let close = title_and_close(&browser, cx, &first)
        .1
        .expect("the close button now sits under the pointer");
    assert!(close.contains(&at));
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
    assert!(
        browser.state().tab(first.as_str()).is_some(),
        "the second click of the double click closed the tab it selected"
    );
    let other = browser
        .bounds(cx, selector("strip-tab", &second))
        .expect("the other chip");
    hover(&browser, cx, other.center());
    let close = title_and_close(&browser, cx, &second)
        .1
        .expect("the other chip's close button");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(close.center(), Modifiers::none());
    visual.run_until_parked();
    assert!(
        browser.state().tab(second.as_str()).is_none(),
        "a close click that follows no selecting press still closes"
    );
}

#[gpui::test]
fn the_selected_strip_tab_meets_its_feet_on_one_device_pixel_at_every_interface_size(
    cx: &mut TestAppContext,
) {
    let browser = top_strip(cx);
    let tabs: Vec<TabId> = (0..6)
        .map(|i| browser.new_tab(cx, &format!("https://seam{i}.example/")))
        .collect();
    for percent in (80..=150).step_by(5) {
        let scale = f64::from(percent) / 100.0;
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set("interfaceScale", serde_json::json!(scale)),
                from_sync: false,
            },
        );
        for tab in &tabs {
            browser.act(cx, Action::ActivateTab { tab: tab.clone() });
            browser.redraw(cx);
            let mut drawn = |name: &'static str| {
                browser
                    .bounds(cx, name)
                    .unwrap_or_else(|| panic!("{name} is drawn at {scale}"))
            };
            let body = drawn("strip-selected-body");
            let left = drawn("strip-selected-foot:left");
            let right = drawn("strip-selected-foot:right");
            assert_eq!(
                (left.right(), body.right(), left.bottom(), right.bottom()),
                (body.left(), right.left(), body.bottom(), body.bottom()),
                "the feet meet the body at {scale} with the chip at {:?}",
                body.left()
            );
        }
    }
}
