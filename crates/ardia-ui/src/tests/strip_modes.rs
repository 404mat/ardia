use ardia_state::actions::{NewTab, PageUpdate};
use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::Browser;
use crate::UiHost;
use crate::sidebar::strip_modes::{EVEN_CHIP_MAX, EVEN_CHIP_MIN};

fn selector(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{}", tab.as_str()).into_boxed_str())
}

fn strip(cx: &mut TestAppContext, mode: &str, extra: usize) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout: TabLayout::Top,
        },
    );
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("tabStripMode", mode),
            from_sync: false,
        },
    );
    let first = browser.active();
    let mut tabs = vec![first];
    for i in 0..extra {
        let out = browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: browser.window.clone(),
                tab: NewTab {
                    url: Some(format!("https://site{i}.example/page")),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("a tab");
        tabs.push(out.tab.expect("a tab id"));
    }
    cx.run_until_parked();
    browser.redraw(cx);
    (browser, tabs)
}

fn chips(
    browser: &Browser,
    cx: &mut TestAppContext,
    tabs: &[TabId],
) -> Vec<(TabId, Bounds<Pixels>)> {
    tabs.iter()
        .filter_map(|t| {
            browser
                .bounds(cx, selector("strip-tab", t))
                .map(|b| (t.clone(), b))
        })
        .collect()
}

fn settle(browser: &Browser, cx: &mut TestAppContext, tabs: &[TabId]) {
    let frame = std::time::Duration::from_millis(16);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut last = chips(browser, cx, tabs);
    let mut still = 0;
    while still < 3 {
        assert!(
            std::time::Instant::now() < deadline,
            "the strip never came to rest"
        );
        if crate::sidebar::motion_clock::stepped() {
            crate::sidebar::motion_clock::advance(frame);
        } else {
            std::thread::sleep(frame);
        }
        browser.redraw(cx);
        let now = chips(browser, cx, tabs);
        still = if now == last { still + 1 } else { 0 };
        last = now;
    }
}

fn width(b: &Bounds<Pixels>) -> f32 {
    f32::from(b.size.width)
}

fn hidden(browser: &Browser) -> (usize, usize) {
    crate::sidebar::strip_modes::with(&browser.window, |s| s.hidden)
}

#[gpui::test]
fn simple_gives_every_tab_one_width_and_counts_the_tabs_out_of_view(cx: &mut TestAppContext) {
    let (browser, tabs) = strip(cx, "simple", 40);
    let shown = chips(&browser, cx, &tabs);
    assert!(shown.len() > 3, "{} chips drawn", shown.len());
    let first = width(&shown[0].1);
    for (tab, b) in &shown {
        assert!(
            (width(b) - first).abs() < 0.6,
            "{tab} is {} wide, not {first}",
            width(b)
        );
    }
    assert!(
        (EVEN_CHIP_MIN - 0.5..=EVEN_CHIP_MAX + 0.5).contains(&first),
        "{first}"
    );
    assert!(browser.bounds(cx, "strip-tab-count").is_some());
    let (left, right) = hidden(&browser);
    assert_eq!(left, 0, "the strip starts at its first tab");
    assert!(right > 0 && right < tabs.len(), "{right} out of view");
}

#[gpui::test]
fn simple_moves_nothing_when_another_tab_is_selected(cx: &mut TestAppContext) {
    let (browser, tabs) = strip(cx, "simple", 6);
    let before = chips(&browser, cx, &tabs);
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[4].clone(),
        },
    );
    browser.redraw(cx);
    let after = chips(&browser, cx, &tabs);
    assert_eq!(before.len(), after.len());
    for ((tab, was), (_, now)) in before.iter().zip(after.iter()) {
        assert_eq!(was, now, "{tab} moved when another tab was selected");
    }
    assert!(
        browser.bounds(cx, "strip-tab-count").is_none(),
        "nothing to count"
    );
}

#[gpui::test]
fn classic_keeps_the_selected_tab_wider_under_pressure(cx: &mut TestAppContext) {
    let (browser, tabs) = strip(cx, "classic", 12);
    let shown = chips(&browser, cx, &tabs);
    let active = browser.active();
    let selected = shown
        .iter()
        .find(|(t, _)| *t == active)
        .map(|(_, b)| width(b));
    let other = shown
        .iter()
        .find(|(t, _)| *t != active)
        .map(|(_, b)| width(b));
    assert!(selected > other, "{selected:?} against {other:?}");
    assert!(browser.bounds(cx, "strip-tab-count").is_none());
}

#[gpui::test]
fn genius_folds_sleeping_tabs_to_their_icon_on_the_next_open(cx: &mut TestAppContext) {
    let (browser, mut tabs) = strip(cx, "genius", 40);
    let asleep: Vec<TabId> = tabs[1..4].to_vec();
    browser.act(
        cx,
        Action::SleepTabs {
            tabs: asleep.clone(),
        },
    );
    settle(&browser, cx, &tabs);
    for (tab, b) in chips(&browser, cx, &tabs) {
        assert!(
            width(&b) >= EVEN_CHIP_MIN - 0.5,
            "{tab} moved before you did anything"
        );
    }
    tabs.push(browser.new_tab(cx, "https://late.example/"));
    browser.act(
        cx,
        Action::ActivateTab {
            tab: tabs[0].clone(),
        },
    );
    settle(&browser, cx, &tabs);
    let shown = chips(&browser, cx, &tabs);
    for (tab, b) in &shown {
        if asleep.contains(tab) {
            assert!(
                (width(b) - 32.0).abs() < 0.6,
                "{tab} asleep is {}",
                width(b)
            );
        } else {
            assert!(
                width(b) >= EVEN_CHIP_MIN - 0.5,
                "{tab} awake is {}",
                width(b)
            );
        }
    }
    assert!(shown.iter().any(|(t, _)| asleep.contains(t)));
}

#[gpui::test]
fn genius_puts_an_off_screen_playing_tab_on_the_edge(cx: &mut TestAppContext) {
    let (browser, tabs) = strip(cx, "genius", 40);
    let far = tabs.last().expect("a tab").clone();
    browser.act(
        cx,
        Action::UpdatePage {
            tab: far.clone(),
            update: PageUpdate {
                audible: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
    let edges = crate::sidebar::strip_modes::with(&browser.window, |s| s.edges.clone());
    assert_eq!(edges, (None, Some(far)));
    assert!(browser.bounds(cx, "strip-edge-playing").is_some());
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("tabStripMode", "classic"),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "strip-edge-playing").is_none());
    assert!(browser.bounds(cx, "strip-tab-count").is_none());
}

#[gpui::test]
fn the_count_opens_search_tabs(cx: &mut TestAppContext) {
    let (browser, _) = strip(cx, "simple", 40);
    browser.click(cx, "strip-tab-count");
    assert!(crate::sidebar::search_tabs::is_open(
        browser.window.as_str()
    ));
}

#[gpui::test]
fn closing_a_window_forgets_its_strip_state(cx: &mut TestAppContext) {
    let (browser, _) = strip(cx, "simple", 40);
    assert!(crate::sidebar::strip_modes::tracks(&browser.window));
    browser
        .handle
        .update(cx, |_, window, _| window.remove_window())
        .expect("open");
    cx.run_until_parked();
    assert!(
        !crate::sidebar::strip_modes::tracks(&browser.window),
        "a later window with this id would start from the closed one's strip"
    );
}
