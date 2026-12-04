mod common;

use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::{ProfileId, TabId, WindowId};
use ardia_state::windows::WindowKind;
use common::{World, check_invariants};

fn profile(w: &mut World, name: &str) -> ProfileId {
    w.act(Action::CreateProfile {
        name: name.into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

fn switch(w: &mut World, window: &WindowId, to: &ProfileId) {
    w.act(Action::SwitchProfile {
        window: window.clone(),
        profile: to.clone(),
    });
}

fn shown_tabs(w: &World, window: &WindowId) -> Vec<TabId> {
    w.state
        .view_tabs(window.as_str(), None)
        .iter()
        .map(|t| t.id.clone())
        .collect()
}

fn close_last(w: &mut World, tabs: Vec<TabId>) {
    w.act(Action::CloseTabs {
        tabs,
        last_closes_window: true,
    });
}

#[test]
fn closing_a_profiles_last_tab_keeps_the_window_and_the_other_profiles_tabs() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    let kept: Vec<TabId> = ["https://a.test/", "https://b.test/", "https://c.test/"]
        .iter()
        .map(|url| w.open_tab(&win, url))
        .collect();
    let personal_active = w.active(&win);
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://video.test/");
    let work_tabs = shown_tabs(&w, &win);
    assert!(!work_tabs.is_empty());

    close_last(&mut w, work_tabs.clone());

    assert!(
        w.state.windows.contains_key(&win),
        "the window stays open while another profile still has tabs in it"
    );
    assert_eq!(w.state.windows[&win].profile_id, personal);
    assert_eq!(w.active(&win), personal_active);
    for tab in &kept {
        assert!(
            w.state.tabs.contains_key(tab),
            "{tab} belongs to another profile and stays open"
        );
    }
    assert!(w.state.closed.windows.is_empty());
    for tab in &work_tabs {
        assert!(!w.state.tabs.contains_key(tab));
    }
    assert!(
        w.state
            .closed
            .tabs
            .iter()
            .any(|c| c.tab.url == "https://video.test/"),
        "the closed tab can be reopened"
    );
    check_invariants(&w.state);
}

#[test]
fn the_window_shows_the_profile_used_last_among_those_left() {
    let mut w = World::new();
    let win = w.open();
    w.open_tab(&win, "https://personal.test/");
    let school = profile(&mut w, "School");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &school);
    let school_tab = w.open_tab(&win, "https://school.test/");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    let work_tabs = shown_tabs(&w, &win);

    close_last(&mut w, work_tabs);

    assert_eq!(w.state.windows[&win].profile_id, school);
    assert_eq!(w.active(&win), school_tab);
    check_invariants(&w.state);
}

#[test]
fn a_window_with_only_one_profile_still_closes_with_its_last_tab() {
    let mut w = World::new();
    let win = w.open();
    let other = w.open();
    w.open_tab(&other, "https://keep.test/");
    let only = shown_tabs(&w, &win);
    close_last(&mut w, only);
    assert!(!w.state.windows.contains_key(&win));
    assert!(
        w.state
            .windows
            .values()
            .any(|x| x.id == other && x.kind == WindowKind::Main)
    );
}

#[test]
fn reopen_closed_tab_undoes_the_close_that_switched_the_profile() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    let older = w.open_tab(&win, "https://older-personal.test/");
    w.open_tab(&win, "https://personal.test/");
    w.close(&[&older]);
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://video.test/");
    let work_tabs = shown_tabs(&w, &win);
    close_last(&mut w, work_tabs);
    assert_eq!(w.state.windows[&win].profile_id, personal);

    w.act(Action::ReopenClosed {
        window: Some(win.clone()),
    });

    assert_eq!(
        w.state.windows[&win].profile_id, work,
        "the first Reopen Closed Tab goes back to the profile the close left"
    );
    assert_eq!(w.active_url(&win), "https://video.test/");
    assert!(
        w.state
            .closed
            .tabs
            .iter()
            .any(|c| c.tab.url == "https://older-personal.test/"),
        "the older close is still waiting its turn"
    );
    check_invariants(&w.state);
}

#[test]
fn a_tab_opened_in_the_background_does_not_make_its_profile_the_next_one_shown() {
    let mut w = World::new();
    let win = w.open();
    let personal = w.default_profile();
    w.open_tab(&win, "https://personal.test/");
    let school = profile(&mut w, "School");
    let work = profile(&mut w, "Work");
    switch(&mut w, &win, &school);
    let school_tab = w.open_tab(&win, "https://school.test/");
    switch(&mut w, &win, &work);
    w.open_tab(&win, "https://work.test/");
    w.act(Action::NewTab {
        window: win.clone(),
        tab: NewTab {
            url: Some("https://background.test/".into()),
            profile: Some(personal.clone()),
            background: true,
            ..NewTab::default()
        },
    });
    assert_eq!(w.state.windows[&win].profile_id, work);
    let work_tabs = shown_tabs(&w, &win);

    close_last(&mut w, work_tabs);

    assert_eq!(w.state.windows[&win].profile_id, school);
    assert_eq!(w.active(&win), school_tab);
    check_invariants(&w.state);
}
