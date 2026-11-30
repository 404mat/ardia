mod common;

use ardia_state::actions::{Action, PageUpdate};
use ardia_state::model::{Orientation, TabPin};
use ardia_state::{TabId, WindowId};
use common::{World, check_invariants};

fn folder(w: &mut World, tabs: &[&TabId], name: &str) -> ardia_state::GroupId {
    let group = w
        .act(Action::GroupTabs {
            tabs: tabs.iter().map(|t| (*t).clone()).collect(),
            name: name.into(),
            pinned: true,
        })
        .group
        .expect("a group");
    assert!(w.state.groups[&group].pinned);
    group
}

fn hosts(w: &World, tabs: &[TabId]) -> Vec<String> {
    tabs.iter()
        .map(|t| {
            let url = &w.state.tabs[t].url;
            url.trim_start_matches("https://")
                .trim_end_matches('/')
                .to_owned()
        })
        .collect()
}

fn group_named(
    w: &World,
    win: &WindowId,
    name: &str,
) -> std::sync::Arc<ardia_state::groups::TabGroup> {
    w.state
        .groups
        .values()
        .find(|g| g.window_id == *win && g.name == name)
        .cloned()
        .unwrap_or_else(|| panic!("no group {name}"))
}

fn commit(w: &mut World, tab: &TabId, url: &str, title: &str) {
    w.act(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            url: Some(url.into()),
            title: Some(title.into()),
            loading: Some(false),
            ..PageUpdate::default()
        },
    });
}

#[test]
fn a_pinned_folder_alone_is_parked_with_the_last_window_and_comes_back() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "https://a.com/");
    let b = w.open_tab(&win, "https://b.com/");
    folder(&mut w, &[&a, &b], "Work");
    w.act(Action::CloseWindow {
        window: win.clone(),
    });
    let profile = w.default_profile();
    let park = &w.state.persisted.parked_pins[&profile];
    assert_eq!(park.groups.len(), 1, "the folder is parked");
    assert_eq!(park.tabs.len(), 2);
    let next = w.open();
    let work = group_named(&w, &next, "Work");
    assert!(work.pinned);
    assert_eq!(hosts(&w, &work.tab_ids), ["a.com", "b.com"]);
    assert!(w.state.persisted.parked_pins.is_empty());
    check_invariants(&w.state);
}

#[test]
fn a_parked_pin_comes_back_at_its_home_not_where_it_wandered() {
    let mut w = World::new();
    let win = w.open();
    let pin = w.open_tab(&win, "https://home.com/");
    commit(&mut w, &pin, "https://home.com/", "Home Page");
    w.act(Action::SetPin {
        tab: pin.clone(),
        pin: Some(TabPin::Row),
    });
    w.act(Action::RecordVisit {
        profile: w.default_profile(),
        url: "https://home.com/".into(),
        title: "Home Page".into(),
        favicon: None,
    });
    commit(&mut w, &pin, "https://home.com/away", "Away");
    w.act(Action::CloseWindow {
        window: win.clone(),
    });
    let profile = w.default_profile();
    let parked = &w.state.persisted.parked_pins[&profile].tabs[0];
    assert_eq!(parked.snapshot.url, "https://home.com/");
    assert_eq!(parked.snapshot.title, "Home Page");
    assert_eq!(
        parked.restore_from, None,
        "the page it was on isn't restored"
    );
    let next = w.open();
    let back = w
        .order(&next)
        .into_iter()
        .find(|t| w.state.tabs[t].is_pinned())
        .unwrap();
    assert_eq!(w.state.tabs[&back].url, "https://home.com/");
    check_invariants(&w.state);
}

#[test]
fn a_pinned_split_is_parked_with_its_window_and_comes_back_a_split() {
    let mut w = World::new();
    let win = w.open();
    let _a = w.open_tab(&win, "https://a.com/");
    let b = w.open_tab(&win, "https://b.com/");
    let c = w.open_tab(&win, "https://c.com/");
    w.act(Action::SplitTabs {
        tabs: vec![b.clone(), c.clone()],
        orientation: Orientation::Vertical,
    });
    for t in [&b, &c] {
        if !w.state.tabs[t].is_pinned() {
            w.act(Action::SetPin {
                tab: t.clone(),
                pin: Some(TabPin::Row),
            });
        }
    }
    assert!(w.state.split_of(b.as_str()).is_some());
    w.act(Action::CloseWindow {
        window: win.clone(),
    });
    let profile = w.default_profile();
    let park = &w.state.persisted.parked_pins[&profile];
    assert_eq!(park.splits.as_ref().map(Vec::len), Some(1));
    let next = w.open();
    let split = w
        .state
        .splits
        .values()
        .find(|s| s.window_id == next)
        .expect("the split came back");
    assert_eq!(split.orientation, Orientation::Vertical);
    let panes = split.tab_ids();
    assert_eq!(hosts(&w, &panes), ["b.com", "c.com"]);
    let order = w.order(&next);
    let at = |t: &TabId| order.iter().position(|x| x == t).unwrap();
    assert_eq!(
        at(&panes[0]).abs_diff(at(&panes[1])),
        1,
        "its panes sit together"
    );
    check_invariants(&w.state);
}

#[test]
fn closing_the_last_window_parks_the_pinned_tree_and_the_next_window_takes_it_back_nested() {
    let mut w = World::new();
    let win = w.open();
    let o1 = w.open_tab(&win, "https://o1.com/");
    let i1 = w.open_tab(&win, "https://i1.com/");
    let i2 = w.open_tab(&win, "https://i2.com/");
    let o2 = w.open_tab(&win, "https://o2.com/");
    let outer = folder(&mut w, &[&o1, &i1, &i2, &o2], "Outer");
    let inner = folder(&mut w, &[&i1, &i2], "Inner");
    w.act(Action::MoveGroup {
        group: inner.clone(),
        before: Some(o2.clone()),
        pinned: true,
        parent: Some(outer.clone()),
    });
    assert_eq!(w.state.groups[&inner].parent_id.as_ref(), Some(&outer));
    w.act(Action::CloseWindow {
        window: win.clone(),
    });
    let profile = w.default_profile();
    let park = &w.state.persisted.parked_pins[&profile];
    let by_name = |n: &str| park.groups.iter().find(|g| g.name == n).unwrap();
    assert_eq!(
        by_name("Inner").parent_id.as_deref(),
        Some(by_name("Outer").id.as_str())
    );
    assert_eq!(by_name("Outer").parent_id, None);
    let next = w.open();
    let outer = group_named(&w, &next, "Outer");
    let inner = group_named(&w, &next, "Inner");
    assert_eq!(inner.parent_id.as_ref(), Some(&outer.id));
    assert_eq!(hosts(&w, &inner.tab_ids), ["i1.com", "i2.com"]);
    assert_eq!(
        hosts(&w, &outer.tab_ids),
        ["o1.com", "i1.com", "i2.com", "o2.com"]
    );
    assert!(w.state.persisted.parked_pins.is_empty(), "the park empties");
    check_invariants(&w.state);
}

#[test]
fn a_parked_split_naming_one_pin_twice_does_not_come_back() {
    let mut w = World::new();
    let profile = w.default_profile();
    let park: ardia_state::closed::ParkedPins = serde_json::from_value(serde_json::json!({
        "tabs": [
            {"id": "p1", "url": "https://a.com/", "profileId": profile.as_str(), "pin": {"as": "row"}, "groupId": null},
            {"id": "p2", "url": "https://b.com/", "profileId": profile.as_str(), "pin": {"as": "row"}, "groupId": null}
        ],
        "groups": [],
        "splits": [{"orientation": "horizontal", "slots": [{"size": 0.5, "tabId": "p1"}, {"size": 0.5, "tabId": "p1"}]}]
    }))
    .unwrap();
    std::sync::Arc::make_mut(&mut w.state.persisted)
        .parked_pins
        .insert(profile, park);
    let next = w.open();
    assert!(
        w.state.splits.values().all(|s| s.window_id != next),
        "a split needs distinct panes"
    );
    check_invariants(&w.state);
}
