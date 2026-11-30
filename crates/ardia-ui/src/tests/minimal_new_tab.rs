use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, NewTab, TabId};
use gpui::TestAppContext;

use super::support::Browser;
use crate::host::UiHost as _;

#[derive(Clone, Copy, Debug)]
enum Layout {
    Vertical,
    Horizontal,
}

fn browser(cx: &mut TestAppContext, layout: Layout, minimal: bool) -> Browser {
    let browser = Browser::open(cx);
    if matches!(layout, Layout::Horizontal) {
        browser.act(
            cx,
            Action::SetTabLayout {
                window: Some(browser.window.clone()),
                layout: TabLayout::Top,
            },
        );
    }
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("minimalismMode", minimal),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    browser
}

fn blank_tab(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let outcome = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab::default(),
        })
        .expect("a blank tab");
    cx.run_until_parked();
    let tab = outcome.tab.expect("a tab id");
    browser.act(cx, Action::ActivateTab { tab: tab.clone() });
    browser.redraw(cx);
    tab
}

fn boxes(browser: &Browser, cx: &mut TestAppContext) -> (bool, bool) {
    browser.redraw(cx);
    (
        browser.bounds(cx, "ntp-bar").is_some(),
        browser.bounds(cx, "command-panel").is_some(),
    )
}

#[gpui::test]
fn minimalism_never_shows_the_new_tab_hero_over_an_empty_card(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        let empty = blank_tab(&browser, cx);
        assert!(
            browser
                .state()
                .tab(empty.as_str())
                .is_some_and(|t| browser.state().hidden_empty_card(t)),
            "{layout:?}: the blank tab is an empty card while minimalism is on"
        );
        let (hero, _) = boxes(&browser, cx);
        assert!(
            !hero,
            "{layout:?}: an empty card shows no search box of its own, as in the old app's EmptyCard"
        );
        assert_eq!(
            crate::omnibox::hero::hero_shown(&browser.state(), browser.window.as_str()),
            None,
            "{layout:?}: no hero is armed behind an empty card"
        );
    }
}

#[gpui::test]
fn minimalism_command_t_shows_one_search_box(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        blank_tab(&browser, cx);
        browser.keys(cx, "escape");
        browser.keys(cx, "cmd-t");
        let (hero, bar) = boxes(&browser, cx);
        assert!(
            bar,
            "{layout:?}: ⌘T opens the command bar while minimalism is on"
        );
        assert!(
            !hero,
            "{layout:?}: ⌘T shows one search box, never the command bar over a hero box"
        );
        assert_eq!(
            crate::omnibox::hero::hero_shown(&browser.state(), browser.window.as_str()),
            None,
            "{layout:?}: no hero waits behind the bar to come back"
        );
        let state = browser.state();
        let target = browser.view(cx, |view| view.panel.new_tab.clone());
        assert_eq!(
            target,
            Some(ardia_state::windows::NewTabTarget::Into(browser.active())),
            "{layout:?}: the bar opens into the empty card, as the old app's barTarget does"
        );
        assert!(
            state
                .active_tab(browser.window.as_str())
                .is_some_and(|t| state.hidden_empty_card(t)),
            "{layout:?}: no new tab until a result is picked"
        );
    }
}

#[gpui::test]
fn minimalism_command_t_over_a_page_opens_only_the_bar(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        let count = browser.tab_count();
        browser.keys(cx, "cmd-t");
        let (hero, bar) = boxes(&browser, cx);
        assert!(bar && !hero, "{layout:?}: one search box over the page");
        assert_eq!(browser.tab_count(), count, "{layout:?}: no tab opens yet");
    }
}

#[gpui::test]
fn without_minimalism_command_t_opens_the_new_tab_page_and_focuses_its_box(
    cx: &mut TestAppContext,
) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, false);
        let count = browser.tab_count();
        browser.keys(cx, "cmd-t");
        let (hero, _) = boxes(&browser, cx);
        assert_eq!(browser.tab_count(), count + 1, "{layout:?}: ⌘T opens a tab");
        assert!(hero, "{layout:?}: the new tab page shows its own box");
        assert!(
            browser.view(cx, |v| v.panel.is_open() && v.panel.is_hero()),
            "{layout:?}: ⌘T focuses that box instead of opening the bar over it"
        );
    }
}

#[gpui::test]
fn minimalism_keeps_a_new_tab_blank_after_the_engine_reports_its_page(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        let blank = blank_tab(&browser, cx);
        browser.act(
            cx,
            Action::UpdatePage {
                tab: blank.clone(),
                update: ardia_state::PageUpdate {
                    url: Some(String::new()),
                    ..ardia_state::PageUpdate::default()
                },
            },
        );
        assert!(
            browser
                .state()
                .tab(blank.as_str())
                .is_some_and(|t| t.page.has_page()),
            "{layout:?}: the engine has a page for the blank tab"
        );
        browser.keys(cx, "escape");
        let (hero, _) = boxes(&browser, cx);
        assert!(
            !hero,
            "{layout:?}: a tab with no address stays a blank card, as the old TabPane's emptyCard"
        );
        browser.keys(cx, "cmd-t");
        let (hero, bar) = boxes(&browser, cx);
        assert!(bar && !hero, "{layout:?}: ⌘T shows the bar alone");
    }
}

#[gpui::test]
fn minimalism_command_l_on_a_new_tab_page_opens_the_full_centred_bar(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        let blank = blank_tab(&browser, cx);
        browser.act(
            cx,
            Action::UpdatePage {
                tab: blank,
                update: ardia_state::PageUpdate {
                    url: Some(String::new()),
                    ..ardia_state::PageUpdate::default()
                },
            },
        );
        browser.keys(cx, "escape");
        for key in ["cmd-l", "cmd-t"] {
            browser.keys(cx, key);
            browser.redraw(cx);
            let (open, hero, variant, placement) = browser.view(cx, |v| {
                (
                    v.panel.is_open(),
                    v.panel.is_hero(),
                    v.panel.variant,
                    v.panel.placement.clone(),
                )
            });
            assert!(
                open && !hero,
                "{layout:?} {key}: the command bar, not the new tab page's box"
            );
            assert_eq!(
                placement,
                ardia_state::windows::CommandBarPlacementState::Centred,
                "{layout:?} {key}: centred near the top, as the old app's centredNoField"
            );
            assert_ne!(
                variant,
                crate::omnibox::frame::Variant::Hero,
                "{layout:?} {key}"
            );
            assert!(
                browser.bounds(cx, "ntp-bar").is_none(),
                "{layout:?} {key}: no hero box under it"
            );
            browser.keys(cx, "escape");
        }
    }
}
