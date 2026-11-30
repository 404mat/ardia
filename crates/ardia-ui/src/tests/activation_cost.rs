use std::time::Duration;

use ardia_state::{Action, TabId};
use gpui::{AppContext as _, TestAppContext};

use super::support::Browser;
use crate::window::browser_window::PAGE_FOCUS_RESTORE_WINDOW;

const FRAME: Duration = Duration::from_micros(16_667);
const AFTER_FRAMES: usize = 30;
const MAX_REBUILDING_FRAMES: usize = 2;

fn opened(cx: &mut TestAppContext, count: usize) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://cost{i}.test/page")))
        .collect();
    browser.redraw(cx);
    browser.settle_rows(cx);
    std::thread::sleep(PAGE_FOCUS_RESTORE_WINDOW + Duration::from_millis(50));
    rebuilds_per_frame(&browser, cx, 6);
    (browser, tabs)
}

fn rebuilds_per_frame(browser: &Browser, cx: &mut TestAppContext, frames: usize) -> Vec<u64> {
    (0..frames)
        .map(|_| {
            let before = crate::sidebar::tab_row::rows_built();
            std::thread::sleep(FRAME);
            cx.executor().advance_clock(FRAME);
            cx.update_window(browser.handle.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
            })
            .expect("the window is open");
            cx.run_until_parked();
            crate::sidebar::tab_row::rows_built() - before
        })
        .collect()
}

#[gpui::test]
fn activating_a_tab_rebuilds_the_list_only_for_the_change_itself(cx: &mut TestAppContext) {
    let (browser, tabs) = opened(cx, 8);
    let before = crate::sidebar::tab_row::rows_built();
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[2].clone(),
        },
    );
    let on_change = crate::sidebar::tab_row::rows_built() - before;
    let after = rebuilds_per_frame(&browser, cx, AFTER_FRAMES);
    let rebuilding = after.iter().filter(|built| **built > 0).count();
    eprintln!("rows built: {on_change} for the activation, then per frame {after:?}");
    assert!(
        rebuilding <= MAX_REBUILDING_FRAMES,
        "{rebuilding} of {AFTER_FRAMES} frames after an activation rebuilt rows ({after:?}); only the activation itself should"
    );
}
