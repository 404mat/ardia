use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ardia_state::actions::PageUpdate;
use ardia_state::group_panel::PanelTab;
use ardia_state::model::TabLayout;
use ardia_state::{Action, BrowserState, NewTab, TabId};
use gpui::{
    AnyView, AnyWindowHandle, AppContext, IntoElement, Render, SharedString, TestAppContext,
    WindowAppearance,
};

use super::support::Browser;
use crate::host::UiHost;
use crate::look::Look;
use crate::msg::Emit;
use crate::primitives::favicon::Favicon;
use crate::sidebar::group_list::panel::GroupPanel;
use crate::sidebar::motion_clock;
use crate::sidebar::strip_layout::{
    Measures, NEW_TAB_ROOM, drop_lane, layout_strip, strip_entries, strip_fit, title_needs,
};
use crate::sidebar::tab_switcher;

const WARMUP: usize = 3;
const FRAMES: usize = 15;

struct SteppedClock;

impl SteppedClock {
    fn start() -> Self {
        motion_clock::step_by_hand();
        Self
    }
}

impl Drop for SteppedClock {
    fn drop(&mut self) {
        motion_clock::run_freely();
    }
}

struct PanelHost(AnyView);

impl Render for PanelHost {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

fn selector(prefix: &str, id: &str) -> &'static str {
    Box::leak(format!("{prefix}:{id}").into_boxed_str())
}

fn median_frame(cx: &mut TestAppContext, window: AnyWindowHandle) -> Duration {
    for _ in 0..WARMUP {
        cx.update_window(window, |_, w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .unwrap();
    }
    let mut samples = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        let spent = cx
            .update_window(window, |_, w, cx| {
                w.refresh();
                let at = Instant::now();
                w.draw(cx).clear(cx);
                at.elapsed()
            })
            .unwrap();
        samples.push(spent);
    }
    samples.sort();
    samples[samples.len() / 2]
}

fn settle_strip(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..40 {
        motion_clock::advance(Duration::from_millis(16));
        browser.redraw(cx);
    }
}

fn open_400_tabs(
    cx: &mut TestAppContext,
    top_strip: bool,
    with_groups: bool,
) -> (Browser, Vec<TabId>) {
    let tabs = std::cell::RefCell::new(Vec::new());
    let browser = Browser::open_with(cx, |host| {
        let window = host
            .store()
            .snapshot()
            .windows
            .keys()
            .next()
            .cloned()
            .unwrap();
        if top_strip {
            host.dispatch(Action::SetTabLayout {
                window: Some(window.clone()),
                layout: TabLayout::Top,
            });
        }
        let mut created = Vec::with_capacity(400);
        for i in 0..399 {
            let icon = format!("https://shared{}.example/favicon.ico", i % 50);
            let out = host
                .store()
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(format!("https://tab{i}.example/page")),
                        background: true,
                        ..NewTab::default()
                    },
                })
                .expect("new tab");
            if let Some(tab) = out.tab {
                host.dispatch(Action::UpdatePage {
                    tab: tab.clone(),
                    update: PageUpdate {
                        title: Some(format!("Tab Number {i}")),
                        favicon: Some(Some(icon)),
                        ..PageUpdate::default()
                    },
                });
                created.push(tab);
            }
        }
        if with_groups {
            for g in 0..10 {
                let start = g * 20;
                let end = start + 20;
                host.dispatch(Action::GroupTabs {
                    tabs: created[start..end].to_vec(),
                    name: format!("Group {g}"),
                    pinned: false,
                });
            }
        }
        *tabs.borrow_mut() = created;
    });
    let created = tabs.into_inner();
    browser.redraw(cx);
    (browser, created)
}

#[gpui::test]
fn top_strip_400_tabs_culls_with_merged_spacers_and_matches_exact_layout(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = open_400_tabs(cx, true, false);
    settle_strip(&browser, cx);

    let state = browser.state();
    let window_id = browser.window.as_str();
    let entries = strip_entries(&state, window_id);
    let active = browser.active();

    let needs_vec = title_needs(&state, window_id);
    let needs_set: HashSet<&TabId> = needs_vec.iter().collect();
    let chip = |_: &ardia_state::GroupId| 64.0;
    let folder = |_: &ardia_state::GroupId| 64.0;
    let needs_linear = |t: &TabId| needs_vec.contains(t);
    let needs_hash = |t: &TabId| needs_set.contains(t);
    let measures_linear = Measures {
        group_chip: &chip,
        folder_chip: &folder,
        needs_title: &needs_linear,
        new_tab_room: NEW_TAB_ROOM,
    };
    let measures_hash = Measures {
        group_chip: &chip,
        folder_chip: &folder,
        needs_title: &needs_hash,
        new_tab_room: NEW_TAB_ROOM,
    };
    let at_linear = Instant::now();
    let fit_linear = strip_fit(&entries, &active, 1400.0, &measures_linear);
    let layout_linear = layout_strip(
        &entries,
        &active,
        1400.0,
        &measures_linear,
        fit_linear,
        None,
    );
    let linear_us = at_linear.elapsed().as_secs_f64() * 1e6;

    let at_hash = Instant::now();
    let fit_hash = strip_fit(&entries, &active, 1400.0, &measures_hash);
    let layout_hash = layout_strip(&entries, &active, 1400.0, &measures_hash, fit_hash, None);
    let hash_us = at_hash.elapsed().as_secs_f64() * 1e6;

    assert_eq!(fit_linear, fit_hash);
    assert_eq!(layout_linear.widths, layout_hash.widths);
    assert_eq!(layout_linear.tabs_end, layout_hash.tabs_end);
    assert_eq!(layout_linear.slots.len(), layout_hash.slots.len());
    for (a, b) in layout_linear.slots.iter().zip(layout_hash.slots.iter()) {
        assert_eq!(a.left, b.left);
        assert_eq!(a.width, b.width);
    }

    let mid_tab = tabs[200].clone();
    browser.act(
        cx,
        Action::ActivateTab {
            tab: mid_tab.clone(),
        },
    );
    settle_strip(&browser, cx);

    let drawn_tabs = tabs
        .iter()
        .filter(|id| {
            browser
                .bounds(cx, selector("strip-tab", id.as_str()))
                .is_some()
        })
        .count();
    assert!(
        drawn_tabs < 80,
        "expected culled 400-tab strip to draw only visible+overscan tabs, drew {drawn_tabs}"
    );
    assert!(
        browser.bounds(cx, "strip-culled-spacer").is_some(),
        "expected merged culled spacer in 400-tab strip"
    );
    let mid_bounds = browser
        .bounds(cx, selector("strip-tab", mid_tab.as_str()))
        .expect("active middle tab is rendered");
    let next_bounds = browser
        .bounds(cx, selector("strip-tab", tabs[201].as_str()))
        .expect("neighbour tab is rendered");
    let gap = f32::from(next_bounds.origin.x)
        - (f32::from(mid_bounds.origin.x) + f32::from(mid_bounds.size.width));
    assert!(
        (gap - crate::sidebar::strip_layout::GAP).abs() < 0.75,
        "merged spacer kept exact tab spacing: gap={gap}"
    );

    let flat_frame = median_frame(cx, browser.handle.into());

    let (grouped_browser, grouped_tabs) = open_400_tabs(cx, true, true);
    settle_strip(&grouped_browser, cx);
    let grouped_state = grouped_browser.state();
    let grouped_window = grouped_browser.window.as_str();
    let at_drop = Instant::now();
    for tab in &grouped_tabs[..200] {
        assert!(drop_lane(&grouped_state, grouped_window, tab).is_some());
    }
    let drop_200 = at_drop.elapsed();
    let grouped_frame = median_frame(cx, grouped_browser.handle.into());

    println!(
        "SCALE\ttop_strip_flat_400\t{:.1}us\ttop_strip_grouped_400\t{:.1}us\tstrip_fit_linear\t{:.1}us\tstrip_fit_hash\t{:.1}us\tdrop_lane_200\t{:.1}us\tdrawn_tabs\t{drawn_tabs}",
        flat_frame.as_secs_f64() * 1e6,
        grouped_frame.as_secs_f64() * 1e6,
        linear_us,
        hash_us,
        drop_200.as_secs_f64() * 1e6
    );
}

#[gpui::test]
fn tab_switcher_400_tabs_virtualizes_cards_and_rows_and_commits_scrolled_pick(
    cx: &mut TestAppContext,
) {
    let (browser, _) = open_400_tabs(cx, false, false);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("tabSwitcherOrder", "inOrder")
                .set("tabSwitcherView", "thumbnails"),
            from_sync: false,
        },
    );
    browser.keys(cx, "ctrl-tab");
    std::thread::sleep(tab_switcher::SHOW_AFTER + Duration::from_millis(20));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-switcher").is_some());
    let open = tab_switcher::peek(browser.window.as_str()).expect("switcher open");
    assert_eq!(open.ids.len(), 400);

    let drawn_cards = open
        .ids
        .iter()
        .filter(|id| {
            browser
                .bounds(cx, selector("switcher-card", id.as_str()))
                .is_some()
        })
        .count();
    assert!(
        drawn_cards <= tab_switcher::MAX_CARDS + 2 * tab_switcher::PICTURE_LOOK_AHEAD + 2,
        "expected virtualized cards, drew {drawn_cards}"
    );
    assert!(
        browser
            .bounds(cx, selector("switcher-card", open.ids[200].as_str()))
            .is_none(),
        "far off-screen card should not be mounted"
    );
    let thumbs_frame = median_frame(cx, browser.handle.into());

    for _ in 0..199 {
        tab_switcher::move_focus(browser.window.as_str(), 1);
    }
    browser.redraw(cx);
    let moved = tab_switcher::peek(browser.window.as_str()).expect("switcher still open");
    assert_eq!(moved.index, 200);
    let target_id = moved.ids[200].clone();
    let target_bounds = browser
        .bounds(cx, selector("switcher-card", target_id.as_str()))
        .expect("scrolled target card is mounted");
    let prev_bounds = browser
        .bounds(cx, selector("switcher-card", moved.ids[199].as_str()))
        .expect("previous card is mounted");
    let stride = f32::from(target_bounds.origin.x) - f32::from(prev_bounds.origin.x);
    assert!(
        (stride - (tab_switcher::CARD + tab_switcher::GAP)).abs() < 0.5,
        "card stride preserved with leading spacer: {stride}"
    );
    assert!(
        browser
            .bounds(cx, selector("switcher-card", moved.ids[0].as_str()))
            .is_none(),
        "initial card unmounted after scrolling to index 200"
    );
    browser.click(cx, selector("switcher-card", target_id.as_str()));
    assert!(!tab_switcher::is_open(browser.window.as_str()));
    assert_eq!(
        browser.active(),
        target_id,
        "clicking virtualized card at index 200 activates the exact tab"
    );

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("tabSwitcherOrder", "inOrder")
                .set("tabSwitcherView", "compactList"),
            from_sync: false,
        },
    );
    browser.keys(cx, "ctrl-tab");
    std::thread::sleep(tab_switcher::SHOW_AFTER + Duration::from_millis(20));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-switcher").is_some());
    let list_open = tab_switcher::peek(browser.window.as_str()).expect("list switcher open");
    let drawn_rows = list_open
        .ids
        .iter()
        .filter(|id| {
            browser
                .bounds(cx, selector("switcher-row", id.as_str()))
                .is_some()
        })
        .count();
    assert!(
        drawn_rows <= tab_switcher::LIST_MAX_ROWS + 2 * tab_switcher::PICTURE_LOOK_AHEAD + 2,
        "expected virtualized list rows, drew {drawn_rows}"
    );
    let list_frame = median_frame(cx, browser.handle.into());
    let list_target = list_open.ids[list_open.index].clone();
    let _row_bounds = browser
        .bounds(cx, selector("switcher-row", list_target.as_str()))
        .expect("focused row is mounted");
    browser.click(cx, selector("switcher-row", list_target.as_str()));
    assert!(!tab_switcher::is_open(browser.window.as_str()));
    assert_eq!(browser.active(), list_target);

    println!(
        "SCALE\tswitcher_thumbs_400\t{:.1}us\tswitcher_list_400\t{:.1}us\tdrawn_cards\t{drawn_cards}\tdrawn_rows\t{drawn_rows}",
        thumbs_frame.as_secs_f64() * 1e6,
        list_frame.as_secs_f64() * 1e6
    );
}

#[gpui::test]
fn group_panel_400_tabs_uses_constant_time_favicon_lookup(cx: &mut TestAppContext) {
    let rows: Vec<PanelTab> = (0..400)
        .map(|i| PanelTab {
            id: TabId::new(format!("gp-tab-{i}")),
            title: format!("Group Tab {i}"),
            url: format!("https://group{i}.example/"),
            used_at: 1_000_000 - i as i64 * 1_000,
        })
        .collect();
    let favicon_vec: Vec<(TabId, Favicon)> = rows
        .iter()
        .map(|r| (r.id.clone(), Favicon::Emoji(SharedString::new_static("G"))))
        .collect();
    let favicon_map: HashMap<TabId, Favicon> = favicon_vec.iter().cloned().collect();

    let at_vec = Instant::now();
    let mut found_vec = 0usize;
    for _ in 0..20 {
        for r in &rows {
            if favicon_vec.iter().find(|(id, _)| id == &r.id).is_some() {
                found_vec += 1;
            }
        }
    }
    let vec_us = at_vec.elapsed().as_secs_f64() * 1e6;

    let at_map = Instant::now();
    let mut found_map = 0usize;
    for _ in 0..20 {
        for r in &rows {
            if favicon_map.contains_key(&r.id) {
                found_map += 1;
            }
        }
    }
    let map_us = at_map.elapsed().as_secs_f64() * 1e6;
    assert_eq!(found_vec, 400 * 20);
    assert_eq!(found_map, 400 * 20);

    let look = Look::new(&BrowserState::default(), "", WindowAppearance::Light);
    let palette = look.p;
    let emit = Emit::inert();
    let rows_for_check = rows.clone();
    let panel_entity = std::cell::RefCell::new(None);
    let handle = cx.add_window(|window, cx| {
        let view = GroupPanel::build(
            rows,
            favicon_map,
            emit,
            (palette, None),
            ("bench-win".to_owned(), TabId::new("gp-key")),
            window,
            cx,
        );
        let entity = view
            .clone()
            .downcast::<GroupPanel>()
            .expect("group panel entity");
        *panel_entity.borrow_mut() = Some(entity);
        PanelHost(view)
    });
    let entity = panel_entity.into_inner().expect("entity");
    cx.read(|cx| {
        let panel = entity.read(cx);
        for row in &rows_for_check {
            assert!(panel.favicon_of(&row.id).is_some());
        }
        assert!(panel.favicon_of(&TabId::new("missing")).is_none());
    });
    let frame = median_frame(cx, handle.into());
    println!(
        "SCALE\tgroup_panel_400\t{:.1}us\tfavicon_vec_400x20\t{:.1}us\tfavicon_map_400x20\t{:.1}us",
        frame.as_secs_f64() * 1e6,
        vec_us,
        map_us
    );
}
