mod common;

use ardia_state::actions::Action;
use ardia_state::windows::Popover;
use ardia_state::{ProfileId, WindowId};
use common::{World, check_invariants};

fn work_profile(w: &mut World) -> ProfileId {
    w.act(Action::CreateProfile {
        name: "Work".into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

fn switch(w: &mut World, window: &WindowId, profile: &ProfileId) {
    w.act(Action::SwitchProfile {
        window: window.clone(),
        profile: profile.clone(),
    });
}

#[test]
fn switching_profile_drops_the_old_profiles_selection_and_popover() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    let work = work_profile(&mut w);
    w.act(Action::SelectTabs {
        window: win.clone(),
        tabs: vec![a.clone(), b.clone()],
    });
    w.act(Action::SetPopover {
        window: win.clone(),
        popover: Some(Popover::SiteControls),
    });
    switch(&mut w, &win, &work);
    let chrome = &w.state.windows[&win].chrome;
    assert!(
        chrome.selection.is_empty(),
        "⌘W after a switch must not close the other profile's selected tabs"
    );
    assert_eq!(chrome.selection_anchor, None);
    assert_eq!(chrome.popover, None);
    let shown = w.active(&win);
    w.close(&[&shown]);
    assert!(w.state.tabs.contains_key(&a) && w.state.tabs.contains_key(&b));
    check_invariants(&w.state);
}

#[test]
fn switching_profile_hides_and_ends_the_old_profiles_peek() {
    let mut w = World::new();
    let win = w.open();
    let home = w.default_profile();
    w.open_tab(&win, "https://a.test/");
    let work = work_profile(&mut w);
    let peek = w
        .act(Action::OpenPeek {
            window: win.clone(),
            url: "https://peek.test/".into(),
            source: None,
        })
        .tab
        .expect("a peek");
    assert!(w.state.shown_peek(win.as_str()).is_some());
    switch(&mut w, &win, &work);
    assert!(
        w.state.shown_peek(win.as_str()).is_none(),
        "the old profile's peek is hidden after a switch"
    );
    assert!(
        w.state.windows[&win].chrome.peek.is_none(),
        "the old profile's peek ends with the switch"
    );
    assert!(!w.state.tabs.contains_key(&peek));
    switch(&mut w, &win, &home);
    assert!(w.state.shown_peek(win.as_str()).is_none());
    check_invariants(&w.state);
}

#[test]
fn a_peek_from_another_profile_is_never_shown() {
    let mut w = World::new();
    let win = w.open();
    w.open_tab(&win, "https://a.test/");
    let work = work_profile(&mut w);
    let peek = w
        .act(Action::OpenPeek {
            window: win.clone(),
            url: "https://peek.test/".into(),
            source: None,
        })
        .tab
        .expect("a peek");
    let mut state = w.state.clone();
    {
        let windows = std::sync::Arc::make_mut(&mut state.windows);
        let window = std::sync::Arc::make_mut(windows.get_mut(&win).expect("window"));
        window.chrome.peek.as_mut().expect("peek").source_tab_id = None;
        window.profile_id = work;
    }
    assert!(state.tabs.contains_key(&peek));
    assert!(
        state.shown_peek(win.as_str()).is_none(),
        "a peek whose tab belongs to another profile than the window's isn't shown"
    );
}
