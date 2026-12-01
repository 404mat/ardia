use ardia_state::model::{Orientation, TabLayout, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{AppContext, TestAppContext};

use super::support::Browser;
use crate::sidebar::row_look::row_marks;

fn key(prefix: &str, id: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{}", id.as_str()).into_boxed_str())
}

fn thin_bars_in(
    browser: &Browser,
    cx: &mut TestAppContext,
    region: gpui::Bounds<gpui::Pixels>,
) -> Vec<(f32, f32, f32, f32)> {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene().flatten_groups();
        let left = f32::from(region.origin.x);
        let right = left + f32::from(region.size.width);
        let top = f32::from(region.origin.y) + 2.0;
        let bottom = f32::from(region.origin.y) + f32::from(region.size.height) - 2.0;
        scene
            .quads
            .iter()
            .filter(|quad| {
                quad.background
                    .as_solid()
                    .is_some_and(|color| color.a > 0.0)
            })
            .map(|quad| {
                let b = quad.bounds;
                (
                    b.origin.x.0 / scale,
                    b.origin.y.0 / scale,
                    b.size.width.0 / scale,
                    b.size.height.0 / scale,
                )
            })
            .filter(|(x, y, w, h)| {
                *h <= 1.5
                    && *w >= 12.0
                    && *x >= left
                    && *x + *w <= right + 1.0
                    && *y >= top
                    && *y + *h <= bottom
            })
            .collect()
    })
    .expect("the window is open")
}

fn setup_browser(cx: &mut TestAppContext, layout: TabLayout, appearance: &str) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout,
        },
    );
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("strikeSleepingTabs", true)
                .set("fadeUnloadedTabs", true)
                .set("appearance", appearance),
            from_sync: false,
        },
    );
    browser
}

#[gpui::test]
fn a_sleeping_tabs_title_is_dimmed_without_a_line_through_it(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = setup_browser(cx, TabLayout::Sidebar, appearance);
        let asleep = browser.new_tab(cx, "https://clamav.example/");
        let awake_inactive = browser.new_tab(cx, "https://awake-bg.example/");
        let _active = browser.new_tab(cx, "https://active.example/");
        browser.act(
            cx,
            Action::SleepTabs {
                tabs: vec![asleep.clone()],
            },
        );
        browser.redraw(cx);
        let state = browser.state();
        let sleeping_marks = row_marks(&state, state.tab(asleep.as_str()).expect("sleeping tab"));
        let awake_marks = row_marks(
            &state,
            state.tab(awake_inactive.as_str()).expect("awake tab"),
        );
        assert!(sleeping_marks.dim_title && sleeping_marks.faded);
        assert!(!awake_marks.dim_title && !awake_marks.faded);
        let asleep_row = browser
            .bounds(cx, key("tab-row", &asleep))
            .unwrap_or_else(|| panic!("{appearance}: the sleeping tab's row is drawn"));
        let bars = thin_bars_in(&browser, cx, asleep_row);
        assert!(
            bars.is_empty(),
            "{appearance}: a thin bar runs through the sleeping tab's title: {bars:?}"
        );
    }
}

#[gpui::test]
fn a_sleeping_pinned_away_row_and_split_pane_have_no_strike_bar(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = setup_browser(cx, TabLayout::Sidebar, appearance);
        let pinned = browser.new_tab(cx, "https://docs.example/home");
        browser.act(
            cx,
            Action::PinTabs {
                tabs: vec![pinned.clone()],
                pin: Some(TabPin::Row),
            },
        );
        browser.act(
            cx,
            Action::Navigate {
                tab: pinned.clone(),
                input: "https://docs.example/other".into(),
            },
        );
        let split_left = browser.new_tab(cx, "https://left.example/");
        let split_right = browser.new_tab(cx, "https://right.example/");
        browser.act(
            cx,
            Action::SplitTabs {
                tabs: vec![split_left.clone(), split_right.clone()],
                orientation: Orientation::Horizontal,
            },
        );
        let _active = browser.new_tab(cx, "https://active.example/");
        browser.act(
            cx,
            Action::SleepTabs {
                tabs: vec![pinned.clone(), split_left.clone(), split_right.clone()],
            },
        );
        browser.settle_rows(cx);
        browser.redraw(cx);

        let state = browser.state();
        assert!(row_marks(&state, state.tab(pinned.as_str()).expect("pinned")).dim_title);
        assert!(row_marks(&state, state.tab(split_left.as_str()).expect("split left")).dim_title);
        assert!(
            row_marks(
                &state,
                state.tab(split_right.as_str()).expect("split right")
            )
            .dim_title
        );

        let pinned_row = browser
            .bounds(cx, key("tab-row", &pinned))
            .unwrap_or_else(|| panic!("{appearance}: pinned away row is drawn"));
        let pinned_bars = thin_bars_in(&browser, cx, pinned_row);
        assert!(
            pinned_bars.is_empty(),
            "{appearance}: a thin bar runs through the pinned away row: {pinned_bars:?}"
        );

        for pane in [&split_left, &split_right] {
            let pane_bounds = browser
                .bounds(cx, key("split-pane", pane))
                .unwrap_or_else(|| panic!("{appearance}: split pane {pane} is drawn"));
            let pane_bars = thin_bars_in(&browser, cx, pane_bounds);
            assert!(
                pane_bars.is_empty(),
                "{appearance}: a thin bar runs through split pane {pane}: {pane_bars:?}"
            );
        }
    }
}

#[gpui::test]
fn a_sleeping_tab_on_the_top_strip_has_no_line_through_its_title(cx: &mut TestAppContext) {
    for appearance in ["light", "dark"] {
        let browser = setup_browser(cx, TabLayout::Top, appearance);
        let asleep = browser.new_tab(cx, "https://clamav.example/");
        let _active = browser.new_tab(cx, "https://awake.example/");
        browser.act(
            cx,
            Action::SleepTabs {
                tabs: vec![asleep.clone()],
            },
        );
        browser.redraw(cx);
        let chip = browser
            .bounds(cx, key("strip-tab", &asleep))
            .unwrap_or_else(|| panic!("{appearance}: the sleeping tab's chip is drawn"));
        let bars = thin_bars_in(&browser, cx, chip);
        assert!(
            bars.is_empty(),
            "{appearance}: a thin bar runs through the sleeping tab's chip: {bars:?}"
        );
    }
}

#[test]
fn sleeping_look_picker_labels_dim_title() {
    assert!(
        crate::settings::rows::SLEEPING_LOOKS
            .iter()
            .any(|&(value, label)| value == "strike" && label == "Dim title")
    );
}
