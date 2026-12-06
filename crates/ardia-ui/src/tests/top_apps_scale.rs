use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use ardia_theme::layout::{SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, sidebar};
use gpui::{Bounds, Pixels, TestAppContext, px, size};

use super::support::Browser;
use crate::msg::Msg;
use crate::sidebar::pinned_grid::pin_grid;

struct ScaleReset;

impl Drop for ScaleReset {
    fn drop(&mut self) {
        crate::scale::set(1.0);
    }
}

fn selector(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{}", tab.as_str()).into_boxed_str())
}

fn top_apps_at(cx: &mut TestAppContext, scale: f64, count: usize) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    cx.simulate_window_resize(browser.handle.into(), size(px(1600.0), px(1000.0)));
    cx.run_until_parked();
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("interfaceScale", serde_json::json!(scale))
                .set("addressBar", "sidebar"),
            from_sync: false,
        },
    );
    let tiles: Vec<TabId> = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://top-app-{i}.test/")))
        .collect();
    for tab in &tiles {
        browser.act(
            cx,
            Action::SetPin {
                tab: tab.clone(),
                pin: Some(TabPin::Tile { folder: None }),
            },
        );
    }
    browser.settle_rows(cx);
    (browser, tiles)
}

fn resize_sidebar(browser: &Browser, cx: &mut TestAppContext, width: f32) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::SidebarWidth(width), window, cx);
            view.handle(Msg::SidebarResized, window, cx)
        })
        .expect("open");
    cx.run_until_parked();
}

fn misplaced_widths(
    browser: &Browser,
    cx: &mut TestAppContext,
    tiles: &[TabId],
    widths: impl Iterator<Item = f32>,
) -> Vec<String> {
    let mut misplaced = Vec::new();
    for width in widths {
        resize_sidebar(browser, cx, width);
        let settings = &browser.state().settings;
        assert_eq!(
            settings.sidebar_width as f32, width,
            "the sidebar takes {width}pt"
        );
        let inner = width - 2.0 * sidebar::INSET;
        let (columns, _) = pin_grid(tiles.len(), inner, settings.balanced_top_apps);
        let grid = browser
            .bounds(cx, "pinned-grid")
            .expect("the Top Apps grid");
        let bounds: Vec<Bounds<Pixels>> = tiles
            .iter()
            .map(|tab| browser.bounds(cx, selector("tile", tab)).expect("a tile"))
            .collect();
        let rows_match = bounds.iter().enumerate().all(|(i, a)| {
            bounds
                .iter()
                .enumerate()
                .all(|(j, b)| (i / columns == j / columns) == (a.origin.y == b.origin.y))
        });
        let inside = bounds
            .iter()
            .all(|b| b.left() >= grid.left() && b.right() <= grid.right() + px(0.01));
        if !(rows_match && inside) {
            misplaced.push(format!(
                "{width}pt, {columns} columns: grid {grid:?}, tiles {:?}",
                bounds
                    .iter()
                    .map(|b| (b.origin.x, b.origin.y, b.size.width))
                    .collect::<Vec<_>>()
            ));
        }
    }
    misplaced
}

fn every_sidebar_width(step: usize) -> impl Iterator<Item = f32> {
    (SIDEBAR_MIN_WIDTH as usize..=SIDEBAR_MAX_WIDTH as usize)
        .step_by(step)
        .map(|w| w as f32)
}

#[gpui::test]
fn three_top_apps_keep_their_columns_at_105_percent_for_every_sidebar_width(
    cx: &mut TestAppContext,
) {
    let _reset = ScaleReset;
    let (browser, tiles) = top_apps_at(cx, 1.05, 3);
    let misplaced = misplaced_widths(&browser, cx, &tiles, every_sidebar_width(1));
    assert!(
        misplaced.is_empty(),
        "at 105% three Top Apps wrap or overflow at {} sidebar widths:\n{}",
        misplaced.len(),
        misplaced.join("\n")
    );
}

#[gpui::test]
fn top_apps_keep_their_columns_at_every_fractional_scale(cx: &mut TestAppContext) {
    let _reset = ScaleReset;
    let mut misplaced = Vec::new();
    for percent in (80..=150).step_by(5).filter(|p| *p != 100 && *p != 105) {
        for count in [3, 5] {
            let (browser, tiles) = top_apps_at(cx, f64::from(percent) / 100.0, count);
            for row in misplaced_widths(&browser, cx, &tiles, every_sidebar_width(3)) {
                misplaced.push(format!("{percent}% with {count}: {row}"));
            }
        }
    }
    assert!(
        misplaced.is_empty(),
        "Top Apps wrap or overflow at {} scale and width pairs:\n{}",
        misplaced.len(),
        misplaced.join("\n")
    );
}
