use std::time::Duration;

use ardia_state::{Action, GroupId, TabId};
use gpui::{AppContext as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

use super::support::Browser;
use crate::window::browser_window::PAGE_FOCUS_RESTORE_WINDOW;

const FRAME: Duration = Duration::from_micros(16_667);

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

fn pointer_on_the_page(browser: &Browser, cx: &mut TestAppContext) {
    let page = browser.bounds(cx, "sidebar").expect("the sidebar");
    let away = point(page.right() + px(300.), page.center().y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(away, None, Modifiers::none());
    visual.run_until_parked();
}

fn bottom_group(cx: &mut TestAppContext) -> (Browser, Vec<TabId>, GroupId) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..8)
        .map(|i| browser.new_tab(cx, &format!("https://anim{i}.test/page")))
        .collect();
    browser.act(
        cx,
        Action::CreateGroup {
            tabs: tabs[5..8].to_vec(),
            name: "Below".into(),
        },
    );
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[1].clone(),
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let group = browser
        .state()
        .group_of(tabs[5].as_str())
        .map(|g| g.id.clone())
        .expect("the group");
    std::thread::sleep(PAGE_FOCUS_RESTORE_WINDOW + Duration::from_millis(50));
    rebuilds_per_frame(&browser, cx, 30);
    (browser, tabs, group)
}

fn report(name: &str, frames: &[u64]) -> usize {
    let busiest = frames.iter().copied().max().unwrap_or(0) as usize;
    eprintln!("{name}: rows rebuilt per frame {frames:?}");
    busiest
}

const STATIC_ROWS_ABOVE: usize = 6;

#[gpui::test]
fn a_fold_away_from_the_pointer_rebuilds_only_the_rows_it_moves(cx: &mut TestAppContext) {
    let (browser, _, group) = bottom_group(cx);
    pointer_on_the_page(&browser, cx);
    rebuilds_per_frame(&browser, cx, 4);
    browser.act(
        cx,
        Action::UpdateGroup {
            group,
            patch: ardia_state::actions::GroupPatch {
                collapsed: Some(true),
                ..Default::default()
            },
        },
    );
    let frames = rebuilds_per_frame(&browser, cx, 12);
    let busiest = report("fold away from the pointer", &frames[1..]);
    assert!(
        busiest < STATIC_ROWS_ABOVE,
        "a fold frame rebuilt {busiest} rows; the {STATIC_ROWS_ABOVE} rows above the group never move"
    );
}

#[gpui::test]
fn a_clicked_fold_rebuilds_only_the_rows_it_moves(cx: &mut TestAppContext) {
    let (browser, _, _) = bottom_group(cx);
    let header = browser.bounds(cx, "group-header").expect("the header");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(header.center(), None, Modifiers::none());
    visual.run_until_parked();
    rebuilds_per_frame(&browser, cx, 4);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(header.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(header.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let frames = rebuilds_per_frame(&browser, cx, 12);
    let busiest = report("clicked fold", &frames[1..]);
    assert!(
        busiest < STATIC_ROWS_ABOVE,
        "a fold frame rebuilt {busiest} rows; the {STATIC_ROWS_ABOVE} rows above the group never move"
    );
}

fn long_list_with_the_active_row_out_of_view(cx: &mut TestAppContext) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..40)
        .map(|i| browser.new_tab(cx, &format!("https://long{i}.test/page")))
        .collect();
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[39].clone(),
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let list = browser.bounds(cx, "sidebar-list").expect("the list");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    for _ in 0..4 {
        visual.simulate_event(gpui::ScrollEvent {
            position: list.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(1500.))),
            ..Default::default()
        });
        visual.run_until_parked();
    }
    std::thread::sleep(Duration::from_millis(
        crate::sidebar::selected_pill::SETTLE_MS + 50,
    ));
    rebuilds_per_frame(&browser, cx, 20);
    pointer_on_the_page(&browser, cx);
    std::thread::sleep(PAGE_FOCUS_RESTORE_WINDOW);
    rebuilds_per_frame(&browser, cx, 20);
    (browser, tabs)
}

#[gpui::test]
fn the_selected_pill_leaving_rebuilds_no_rows(cx: &mut TestAppContext) {
    let (browser, tabs) = long_list_with_the_active_row_out_of_view(cx);
    assert!(
        browser.bounds(cx, "selected-row-pill").is_some(),
        "the pill points at the selected row below"
    );
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[1].clone(),
        },
    );
    let frames = rebuilds_per_frame(&browser, cx, 12);
    let busiest = report("pill leaving", &frames[1..]);
    assert!(
        browser.bounds(cx, "selected-row-pill").is_none(),
        "the pill has gone"
    );
    assert_eq!(
        busiest, 0,
        "the pill's exit redraws only itself, never the rows"
    );
}
