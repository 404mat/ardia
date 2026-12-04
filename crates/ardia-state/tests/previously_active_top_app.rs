mod common;

use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::{TabId, WindowId};
use ardia_state::model::{PageKind, TabPin};
use ardia_state::settings::{AfterClosingTab, SettingsPatch};
use common::{World, check_invariants};
use std::sync::Arc;

struct Setup {
    w: World,
    window: WindowId,
    top_app: TabId,
    regular: TabId,
}

fn top_app_in_front(keep_top_apps_running: bool) -> Setup {
    let mut w = World::new();
    let window = w.open();
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new()
            .set("afterClosingTab", AfterClosingTab::PreviouslyActive)
            .set("keepTopAppsRunning", keep_top_apps_running),
        from_sync: false,
    });
    let top_app = w.open_tab(&window, "https://top-app.test/");
    w.act(Action::SetPin {
        tab: top_app.clone(),
        pin: Some(TabPin::TILE),
    });
    let regular = w.open_tab(&window, "https://regular.test/");
    w.act(Action::ActivateTab {
        tab: top_app.clone(),
    });
    Setup {
        w,
        window,
        top_app,
        regular,
    }
}

fn new_tab(w: &mut World, window: &WindowId, url: Option<&str>) -> TabId {
    w.act(Action::NewTab {
        window: window.clone(),
        tab: NewTab {
            url: url.map(str::to_owned),
            ..NewTab::default()
        },
    })
    .tab
    .expect("a new tab")
}

fn activate(w: &mut World, tab: &TabId) {
    w.act(Action::ActivateTab { tab: tab.clone() });
}

#[test]
fn closing_a_new_tab_opened_over_a_top_app_goes_back_to_the_top_app() {
    for keep in [false, true] {
        for url in [None, Some("https://typed.test/")] {
            let Setup {
                mut w,
                window,
                top_app,
                ..
            } = top_app_in_front(keep);
            let opened = new_tab(&mut w, &window, url);
            w.close(&[&opened]);
            assert_eq!(w.active(&window), top_app, "keep={keep} url={url:?}");
            check_invariants(&w.state);
        }
    }
}

fn put_to_sleep(w: &mut World, tab: &TabId, discarded: bool) {
    let tabs = Arc::make_mut(&mut w.state.tabs);
    let tab = Arc::make_mut(tabs.get_mut(tab).expect("the tab"));
    tab.page.kind = PageKind::Asleep;
    tab.live.discarded = discarded;
}

#[test]
fn closing_a_new_tab_goes_back_to_a_top_app_discarded_behind_it() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front(false);
    let opened = new_tab(&mut w, &window, None);
    put_to_sleep(&mut w, &top_app, true);
    w.close(&[&opened]);
    assert_eq!(w.active(&window), top_app);
}

#[test]
fn closing_a_new_tab_never_wakes_an_unloaded_top_app_behind_it() {
    let Setup {
        mut w,
        window,
        top_app,
        regular,
    } = top_app_in_front(true);
    let opened = new_tab(&mut w, &window, None);
    put_to_sleep(&mut w, &top_app, false);
    w.close(&[&opened]);
    assert_eq!(w.active(&window), regular);
}

#[test]
fn closing_a_link_opened_from_a_kept_top_app_goes_back_to_it() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front(true);
    let opened = w.open_child(&window, &top_app, "https://link.test/", false);
    w.close(&[&opened]);
    assert_eq!(w.active(&window), top_app);
}

#[test]
fn closing_new_tabs_in_turn_walks_back_to_the_top_app() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front(true);
    let first = new_tab(&mut w, &window, None);
    let second = new_tab(&mut w, &window, Some("https://second.test/"));
    w.close(&[&second]);
    assert_eq!(w.active(&window), first);
    w.close(&[&first]);
    assert_eq!(w.active(&window), top_app);
}

#[test]
fn a_tab_used_after_the_new_tab_was_opened_comes_back_instead() {
    let Setup {
        mut w,
        window,
        regular,
        ..
    } = top_app_in_front(true);
    let opened = new_tab(&mut w, &window, None);
    activate(&mut w, &regular);
    activate(&mut w, &opened);
    w.close(&[&opened]);
    assert_eq!(w.active(&window), regular);
}

#[test]
fn a_background_tab_opened_over_a_top_app_keeps_no_way_back() {
    let Setup {
        mut w,
        window,
        top_app,
        ..
    } = top_app_in_front(true);
    let background = w.open_child(&window, &top_app, "https://later.test/", true);
    assert_eq!(w.state.tabs[&background].close_return_to, None);
}

#[test]
fn a_new_tab_opened_over_a_regular_tab_keeps_no_way_back() {
    let Setup {
        mut w,
        window,
        regular,
        ..
    } = top_app_in_front(true);
    activate(&mut w, &regular);
    let opened = new_tab(&mut w, &window, None);
    assert_eq!(w.state.tabs[&opened].close_return_to, None);
}

#[test]
fn other_closing_rules_ignore_the_top_app_behind_a_new_tab() {
    for after in [AfterClosingTab::TabAbove, AfterClosingTab::TabBelow] {
        let Setup {
            mut w,
            window,
            regular,
            ..
        } = top_app_in_front(true);
        w.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("afterClosingTab", after),
            from_sync: false,
        });
        let opened = new_tab(&mut w, &window, None);
        w.close(&[&opened]);
        assert_eq!(w.active(&window), regular, "{after:?}");
    }
}

#[test]
fn a_closed_top_app_is_not_reopened_by_closing_an_older_tab_opened_over_it() {
    let Setup {
        mut w,
        window,
        top_app,
        regular,
    } = top_app_in_front(true);
    let older = new_tab(&mut w, &window, Some("https://older.test/"));
    activate(&mut w, &top_app);
    let newer = new_tab(&mut w, &window, None);
    w.close(&[&newer]);
    assert_eq!(w.active(&window), top_app);
    w.close(&[&top_app]);
    let landed = w.active(&window);
    assert_ne!(landed, top_app);
    w.close(&[&landed]);
    assert_ne!(w.active(&window), top_app);
    assert!([older, regular].contains(&landed));
    check_invariants(&w.state);
}
