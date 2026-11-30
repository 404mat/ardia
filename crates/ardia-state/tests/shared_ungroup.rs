mod common;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ardia_state::actions::{Action, GroupPatch, NewTab, PageUpdate};
use ardia_state::model::{Orientation, PageKind, TabPage, TabPin};
use ardia_state::pin_share::holder_of_page;
use ardia_state::settings::SettingsPatch;
use ardia_state::tabs::Tab;
use ardia_state::windows::WindowKind;
use ardia_state::{GroupId, ProfileId, TabId, WindowId};
use common::{World, check_invariants};

struct Folder {
    all: Vec<WindowId>,
    one: TabId,
    two: TabId,
    group: GroupId,
}

fn site(name: &str) -> String {
    format!("https://{name}.example/")
}

fn share(w: &mut World, on: bool) {
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("shareTabsAcrossWindows", on),
        from_sync: false,
    });
}

fn row_of(w: &World, win: &WindowId, url: &str) -> TabId {
    w.order(win)
        .into_iter()
        .find(|id| w.state.tabs[id].url == url)
        .unwrap_or_else(|| panic!("{url} listed in {win}"))
}

fn shared_folder_with(w: &mut World, count: usize, shared: bool) -> Folder {
    let a = w.open();
    let one = w.open_tab(&a, &site("one"));
    let mut all = vec![a];
    for n in 1..count {
        let b = w.open();
        if n == 1 {
            w.open_tab(&b, &site("two"));
        }
        all.push(b);
    }
    share(w, shared);
    let b = all[1].clone();
    if !shared {
        w.open_tab(&b, &site("one"));
    }
    let two = row_of(w, &b, &site("two"));
    let members = vec![row_of(w, &b, &site("one")), two.clone()];
    let group = w
        .act(Action::GroupTabs {
            tabs: members,
            name: "Reading".into(),
            pinned: true,
        })
        .group
        .expect("a group");
    Folder {
        all,
        one,
        two,
        group,
    }
}

fn shared_folder(w: &mut World, count: usize) -> Folder {
    shared_folder_with(w, count, true)
}

fn key_of(w: &World, group: &GroupId) -> String {
    w.state.groups[group].pin_key().to_owned()
}

fn group_in(w: &World, win: &WindowId, key: &str) -> Option<GroupId> {
    w.state
        .groups
        .values()
        .find(|g| &g.window_id == win && g.pin_key() == key)
        .map(|g| g.id.clone())
}

fn rows_of(w: &World, win: &WindowId, key: &str) -> Vec<TabId> {
    w.order(win)
        .into_iter()
        .filter(|id| w.state.tabs[id].pin_key() == key)
        .collect()
}

fn pages(w: &World, ids: &[&TabId]) -> Vec<Option<String>> {
    ids.iter()
        .map(|id| w.state.tabs.get(*id).and_then(|t| t.page.nav.clone()))
        .collect()
}

fn kept_pages(w: &World, ids: &[&TabId], before: &[Option<String>]) {
    assert_eq!(pages(w, ids), before, "the existing pages survive");
    for id in ids {
        let live = w
            .state
            .tabs
            .values()
            .filter(|t| t.pin_key() == id.as_str() && t.page.has_page())
            .count();
        assert_eq!(live, 1, "one loaded page per family");
    }
}

fn set_page(w: &mut World, id: &TabId, page: TabPage) {
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(id).expect("the tab")).page = page;
}

fn set_url(w: &mut World, id: &TabId, url: &str) {
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(id).expect("the tab")).url = url.to_owned();
}

fn move_to(w: &mut World, id: &TabId, url: &str) {
    w.act(Action::UpdatePage {
        tab: id.clone(),
        update: PageUpdate {
            url: Some(url.to_owned()),
            ..PageUpdate::default()
        },
    });
}

fn set_pin_key(w: &mut World, id: &TabId, key: &str) {
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(id).expect("the tab")).pin_key = Some(key.to_owned());
}

fn asleep_with(token: &str) -> TabPage {
    TabPage {
        wake: Some(token.to_owned()),
        ..TabPage::ASLEEP
    }
}

fn loaded_at(url: &str) -> TabPage {
    TabPage::loaded_at(url)
}

fn adopted(token: &str, url: &str) -> TabPage {
    TabPage {
        wake: Some(token.to_owned()),
        nav: Some(url.to_owned()),
        ..TabPage::ADOPTED
    }
}

fn unpin(w: &mut World, group: GroupId) -> ardia_state::actions::Outcome {
    w.act(Action::UpdateGroup {
        group,
        patch: GroupPatch {
            pinned: Some(false),
            ..GroupPatch::default()
        },
    })
}

fn splits_in(w: &World, win: &WindowId) -> Vec<Vec<TabId>> {
    w.state
        .splits
        .values()
        .filter(|v| &v.window_id == win)
        .map(|v| v.tab_ids())
        .collect()
}

fn pinned_left(w: &World, key: &str) -> bool {
    w.state
        .groups
        .values()
        .any(|g| g.pinned && g.pin_key() == key)
}

fn pinned_rows_of(w: &World, win: &WindowId, key: &str) -> Vec<TabId> {
    rows_of(w, win, key)
        .into_iter()
        .filter(|id| w.state.in_pinned_container(id.as_str()))
        .collect()
}

#[test]
fn clicking_a_pinned_copy_never_hands_its_slot_to_an_unpinned_tab_with_the_same_key() {
    let mut w = World::new();
    let folder = shared_folder(&mut w, 3);
    let (b, c) = (folder.all[1].clone(), folder.all[2].clone());
    let key = w.state.tabs[&folder.two].pin_key().to_owned();
    for win in &folder.all {
        for id in pinned_rows_of(&w, win, &key) {
            set_page(&mut w, &id, asleep_with(&format!("restore:{id}")));
        }
    }
    let loose = w.open_tab(&b, &site("loose"));
    set_pin_key(&mut w, &loose, &key);
    set_url(&mut w, &loose, &site("two"));
    set_page(&mut w, &loose, loaded_at(&site("two")));
    check_invariants(&w.state);
    assert!(
        !w.state.in_pinned_container(loose.as_str()),
        "the loose tab is a regular shared tab"
    );
    let clicked = pinned_rows_of(&w, &c, &key)
        .into_iter()
        .next()
        .expect("the pinned copy in the third window");
    w.act(Action::ActivateTab { tab: clicked });
    check_invariants(&w.state);
    for win in &folder.all {
        assert_eq!(
            pinned_rows_of(&w, win, &key).len(),
            1,
            "the pin stays in {win} after its copy is clicked"
        );
    }
    assert!(
        w.state.tabs.contains_key(&loose) && !w.state.in_pinned_container(loose.as_str()),
        "the loose tab stays a regular tab"
    );
}

#[test]
fn shared_ungroup_from_either_window_keeps_its_tabs_in_every_window() {
    for from_mirror in [false, true] {
        let mut w = World::new();
        let f = shared_folder(&mut w, 3);
        let before = pages(&w, &[&f.one, &f.two]);
        let closed = w.state.closed.clone();
        let key = key_of(&w, &f.group);
        let origin = if from_mirror { &f.all[0] } else { &f.all[1] };
        let target = group_in(&w, origin, &key).expect("the folder in that window");
        let out = w.act(Action::Ungroup { group: target });
        assert_eq!(out.counts, [("shared_groups_ungrouped", 1)]);
        kept_pages(&w, &[&f.one, &f.two], &before);
        for win in &f.all {
            assert_eq!(group_in(&w, win, &key), None, "the folder is gone in {win}");
            for id in [&f.one, &f.two] {
                let copies = rows_of(&w, win, id.as_str());
                assert_eq!(copies.len(), 1, "each tab listed once in {win}");
                assert!(!w.state.in_pinned_container(copies[0].as_str()));
            }
        }
        assert_eq!(w.state.closed, closed, "nothing is closed");
        check_invariants(&w.state);
    }
}

#[test]
fn shared_unpin_from_either_window_keeps_its_tabs_in_every_window_as_a_regular_folder() {
    for from_mirror in [false, true] {
        let mut w = World::new();
        let f = shared_folder(&mut w, 3);
        let before = pages(&w, &[&f.one, &f.two]);
        let closed = w.state.closed.clone();
        let key = key_of(&w, &f.group);
        let origin = if from_mirror { &f.all[0] } else { &f.all[1] };
        let target = group_in(&w, origin, &key).expect("the folder in that window");
        let out = unpin(&mut w, target);
        assert_eq!(out.counts, [("shared_groups_unpinned", 1)]);
        kept_pages(&w, &[&f.one, &f.two], &before);
        for win in &f.all {
            let g = w
                .state
                .groups
                .values()
                .find(|g| &g.window_id == win && g.name == "Reading")
                .unwrap_or_else(|| panic!("a folder in {win}"));
            assert!(!g.pinned, "a regular folder in {win}");
            let urls: Vec<&str> = g
                .tab_ids
                .iter()
                .map(|id| w.state.tabs[id].url.as_str())
                .collect();
            assert_eq!(urls, [site("one"), site("two")]);
            for id in [&f.one, &f.two] {
                assert_eq!(
                    rows_of(&w, win, id.as_str()).len(),
                    1,
                    "listed once in {win}"
                );
            }
        }
        assert_eq!(w.state.closed, closed, "nothing is closed");
        check_invariants(&w.state);
    }
}

#[test]
fn shared_unpin_by_dragging_into_a_regular_folder_unpins_it_in_every_window() {
    let mut w = World::new();
    let f = shared_folder(&mut w, 2);
    let a = f.all[0].clone();
    let other = w.open_tab(&a, &site("other"));
    let regular = w
        .act(Action::GroupTabs {
            tabs: vec![other],
            name: "Regular".into(),
            pinned: false,
        })
        .group
        .expect("a regular folder");
    let before = pages(&w, &[&f.one, &f.two]);
    let key = key_of(&w, &f.group);
    let moving = group_in(&w, &a, &key).expect("a's copy");
    let out = w.act(Action::MoveGroup {
        group: moving,
        before: None,
        pinned: false,
        parent: Some(regular.clone()),
    });
    assert_eq!(out.counts, [("shared_groups_unpinned", 1)]);
    kept_pages(&w, &[&f.one, &f.two], &before);
    assert!(!pinned_left(&w, &key), "no window keeps it pinned");
    let regular_key = key_of(&w, &regular);
    for win in &f.all {
        let folder = group_in(&w, win, &key).unwrap_or_else(|| panic!("the folder in {win}"));
        let parent = w.state.groups[&folder].parent_id.clone();
        let parent_key = parent.map(|p| key_of(&w, &p));
        assert_eq!(
            parent_key.as_deref(),
            Some(regular_key.as_str()),
            "inside the regular folder in {win}"
        );
        for id in [&f.one, &f.two] {
            assert_eq!(
                rows_of(&w, win, id.as_str()).len(),
                1,
                "listed once in {win}"
            );
        }
    }
    check_invariants(&w.state);
}

#[test]
fn shared_ungroup_of_a_pinned_root_keeps_the_nested_folder_rooted_in_every_window() {
    let mut w = World::new();
    let f = shared_folder(&mut w, 2);
    let b = f.all[1].clone();
    let two_here = row_of(&w, &b, &site("two"));
    let inner = w
        .act(Action::GroupTabs {
            tabs: vec![two_here],
            name: "Nested".into(),
            pinned: false,
        })
        .group
        .expect("a nested folder");
    assert_eq!(w.state.groups[&inner].parent_id.as_ref(), Some(&f.group));
    let outer_key = key_of(&w, &f.group);
    let inner_key = key_of(&w, &inner);
    let before = pages(&w, &[&f.one, &f.two]);
    w.act(Action::Ungroup {
        group: group_in(&w, &b, &outer_key).unwrap(),
    });
    for win in &f.all {
        assert_eq!(group_in(&w, win, &outer_key), None);
        let child = group_in(&w, win, &inner_key).unwrap_or_else(|| panic!("nested in {win}"));
        let child = &w.state.groups[&child];
        assert_eq!(child.parent_id, None);
        assert!(child.pinned);
        let keys: Vec<&str> = child
            .tab_ids
            .iter()
            .map(|id| w.state.tabs[id].pin_key())
            .collect();
        assert_eq!(keys, [f.two.as_str()]);
        assert_eq!(rows_of(&w, win, f.one.as_str()).len(), 1);
    }
    kept_pages(&w, &[&f.one, &f.two], &before);
    check_invariants(&w.state);
}

#[test]
fn shared_ungroup_of_a_nested_folder_keeps_its_tabs_inside_the_parent() {
    let mut w = World::new();
    let f = shared_folder(&mut w, 2);
    let b = f.all[1].clone();
    let two_here = row_of(&w, &b, &site("two"));
    let inner = w
        .act(Action::GroupTabs {
            tabs: vec![two_here],
            name: "Nested".into(),
            pinned: false,
        })
        .group
        .expect("a nested folder");
    let outer_key = key_of(&w, &f.group);
    let inner_key = key_of(&w, &inner);
    let before = pages(&w, &[&f.one, &f.two]);
    w.act(Action::Ungroup {
        group: group_in(&w, &b, &inner_key).unwrap(),
    });
    for win in &f.all {
        assert_eq!(group_in(&w, win, &inner_key), None);
        let parent = &w.state.groups[&group_in(&w, win, &outer_key).unwrap()];
        assert!(parent.pinned);
        let keys: Vec<&str> = parent
            .tab_ids
            .iter()
            .map(|id| w.state.tabs[id].pin_key())
            .collect();
        assert_eq!(keys, [f.one.as_str(), f.two.as_str()]);
    }
    kept_pages(&w, &[&f.one, &f.two], &before);
    check_invariants(&w.state);
}

fn split_folder(w: &mut World, from_mirror: bool) -> (Folder, WindowId) {
    let f = shared_folder(w, 3);
    let b = f.all[1].clone();
    w.act(Action::FocusWindow { window: b.clone() });
    let tabs = w.state.groups[&f.group].tab_ids.clone();
    w.act(Action::SplitTabs {
        tabs,
        orientation: Orientation::Horizontal,
    });
    assert_eq!(
        w.state.splits.len(),
        f.all.len(),
        "a pinned split is mirrored in every window"
    );
    let to = if from_mirror { f.all[0].clone() } else { b };
    w.act(Action::FocusWindow { window: to.clone() });
    (f, to)
}

#[test]
fn shared_ungroup_keeps_the_split_once_in_the_window_it_was_ungrouped_from() {
    for from_mirror in [false, true] {
        let mut w = World::new();
        let (f, to) = split_folder(&mut w, from_mirror);
        let key = key_of(&w, &f.group);
        let before = pages(&w, &[&f.one, &f.two]);
        w.act(Action::Ungroup {
            group: group_in(&w, &to, &key).unwrap(),
        });
        let kept: Vec<_> = w.state.splits.values().collect();
        assert_eq!(kept.len(), 1, "a regular split lives in one window");
        assert_eq!(kept[0].window_id, to);
        let keys: Vec<&str> = kept[0]
            .tab_ids()
            .iter()
            .map(|id| w.state.tabs[id].pin_key())
            .collect::<Vec<_>>()
            .into_iter()
            .collect();
        assert_eq!(keys, [f.one.as_str(), f.two.as_str()]);
        for win in &f.all {
            for id in [&f.one, &f.two] {
                let want = usize::from(*win == to);
                assert_eq!(
                    rows_of(&w, win, id.as_str()).len(),
                    want,
                    "the split's tabs live in its window only, in {win}"
                );
            }
        }
        assert_eq!(pages(&w, &[&f.one, &f.two]), before, "with their pages");
        assert!(w.state.groups.values().all(|g| !g.pinned));
        check_invariants(&w.state);
    }
}

fn split_only_folder(w: &mut World, extra: Option<&str>) -> (WindowId, WindowId, GroupId) {
    let a = w
        .act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some(site("one")),
            frame: None,
        })
        .window
        .unwrap();
    share(w, true);
    let b = w
        .act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some(site("two")),
            frame: None,
        })
        .window
        .unwrap();
    if let Some(extra) = extra {
        w.act(Action::NewTab {
            window: b.clone(),
            tab: NewTab {
                url: Some(site(extra)),
                background: true,
                ..NewTab::default()
            },
        });
    }
    let tabs = vec![row_of(w, &b, &site("one")), row_of(w, &b, &site("two"))];
    let group = w
        .act(Action::GroupTabs {
            tabs,
            name: String::new(),
            pinned: true,
        })
        .group
        .unwrap();
    w.act(Action::FocusWindow { window: b.clone() });
    let tabs = w.state.groups[&group].tab_ids.clone();
    w.act(Action::SplitTabs {
        tabs,
        orientation: Orientation::Horizontal,
    });
    assert_eq!(splits_in(w, &a).len(), 1, "the pinned split is mirrored");
    (a, b, group)
}

fn once_per_window_and_one_page(w: &World, windows: &[&WindowId]) {
    for win in windows {
        let keys: Vec<&str> = w
            .order(win)
            .iter()
            .map(|id| &w.state.tabs[id])
            .filter(|t| t.profile_id == w.default_profile())
            .map(|t| t.pin_key())
            .collect::<Vec<_>>()
            .into_iter()
            .collect();
        let unique: HashSet<&str> = keys.iter().copied().collect();
        assert_eq!(unique.len(), keys.len(), "each tab is listed once in {win}");
    }
    let live: Vec<&str> = w
        .state
        .tabs
        .values()
        .filter(|t| t.page.has_page())
        .map(|t| t.pin_key())
        .collect();
    let unique: HashSet<&str> = live.iter().copied().collect();
    assert_eq!(unique.len(), live.len(), "one live page per tab");
}

#[test]
fn shared_ungroup_of_a_split_folder_keeps_open_a_window_that_held_only_its_mirrored_panes() {
    let mut w = World::new();
    let (a, b, group) = split_only_folder(&mut w, None);
    let key = key_of(&w, &group);
    w.act(Action::Ungroup {
        group: group_in(&w, &b, &key).unwrap(),
    });
    assert!(
        w.state.windows.contains_key(&a),
        "the other window stays open"
    );
    assert!(splits_in(&w, &a).is_empty());
    let urls = w.urls(&a);
    assert!(!urls.is_empty());
    assert!(urls.iter().all(|u| *u != site("one") && *u != site("two")));
    assert_eq!(splits_in(&w, &b).len(), 1);
    once_per_window_and_one_page(&w, &[&a, &b]);
    check_invariants(&w.state);
}

#[test]
fn shared_ungroup_of_a_split_folder_keeps_another_page_a_pane_in_the_other_window_has_open() {
    let mut w = World::new();
    let (a, b, group) = split_only_folder(&mut w, Some("keep"));
    let pane_at = |w: &World, win: &WindowId| {
        splits_in(w, win)[0]
            .iter()
            .find(|id| w.state.tabs[*id].url == site("one"))
            .cloned()
            .unwrap()
    };
    let away = pane_at(&w, &a);
    let home = pane_at(&w, &b);
    let later = format!("{}later", site("one"));
    set_page(&mut w, &home, loaded_at(&site("one")));
    set_url(&mut w, &away, &later);
    set_page(&mut w, &away, loaded_at(&later));
    let closed = w.state.closed.clone();
    let key = key_of(&w, &group);
    w.act(Action::Ungroup {
        group: group_in(&w, &b, &key).unwrap(),
    });
    assert!(
        w.state.tabs[&home].page.has_page(),
        "the pane keeps its page"
    );
    let away_now = w
        .state
        .tabs
        .get(&away)
        .expect("the other window's page stays open");
    assert!(away_now.page.has_page());
    assert_eq!(away_now.url, later, "at its own address");
    assert_ne!(
        away_now.pin_key(),
        w.state.tabs[&home].pin_key(),
        "as a tab of its own"
    );
    assert_eq!(w.state.closed, closed, "nothing goes to Recently Closed");
    assert!(splits_in(&w, &a).is_empty());
    assert_eq!(splits_in(&w, &b).len(), 1);
    check_invariants(&w.state);
}

fn folder_beside_a_top_app(w: &mut World, extra: usize) -> (Vec<WindowId>, GroupId) {
    let a = window_at(w, &site("one"), None);
    w.open_child_background(&a, &site("two"));
    w.open_child_background(&a, &site("app"));
    share(w, true);
    let mut all = vec![a];
    for n in 0..extra {
        all.push(window_at(w, &site(&format!("w{n}")), None));
    }
    let b = all[1].clone();
    w.act(Action::PinTabs {
        tabs: vec![row_of(w, &b, &site("app"))],
        pin: Some(TabPin::TILE),
    });
    let group = w
        .act(Action::GroupTabs {
            tabs: vec![row_of(w, &b, &site("one")), row_of(w, &b, &site("two"))],
            name: String::new(),
            pinned: true,
        })
        .group
        .unwrap();
    (all, group)
}

fn split_app_and_one(w: &mut World, win: &WindowId, orientation: Orientation) {
    w.act(Action::FocusWindow {
        window: win.clone(),
    });
    let app = row_of(w, win, &site("app"));
    let one = row_of(w, win, &site("one"));
    w.act(Action::SplitTabs {
        tabs: vec![app, one],
        orientation,
    });
}

fn one_page_per_tab_once_per_window(w: &World, windows: &[WindowId]) {
    once_per_window_and_one_page(w, &windows.iter().collect::<Vec<_>>());
}

#[test]
fn shared_ungroup_from_another_window_keeps_a_split_with_a_top_app_where_it_is() {
    for unpinning in [false, true] {
        let mut w = World::new();
        let (all, group) = folder_beside_a_top_app(&mut w, 1);
        let (a, b) = (all[0].clone(), all[1].clone());
        split_app_and_one(&mut w, &b, Orientation::Horizontal);
        assert!(
            splits_in(&w, &a).is_empty(),
            "the split is only in the window that made it"
        );
        let closed = w.state.closed.clone();
        let key = key_of(&w, &group);
        w.act(Action::FocusWindow { window: a.clone() });
        let from = group_in(&w, &a, &key).unwrap();
        if unpinning {
            unpin(&mut w, from);
        } else {
            w.act(Action::Ungroup { group: from });
        }
        one_page_per_tab_once_per_window(&w, &all);
        let kept = splits_in(&w, &b);
        assert_eq!(kept.len(), 1, "the split stays in its window");
        assert!(
            kept[0]
                .iter()
                .any(|id| w.state.tabs[id].url == site("one") && w.state.tabs[id].page.has_page()),
            "with the tab's live page"
        );
        assert!(splits_in(&w, &a).is_empty());
        assert_eq!(w.state.closed, closed);
        check_invariants(&w.state);
    }
}

#[test]
fn shared_ungroup_keeps_two_splits_with_a_top_app_made_separately_in_two_other_windows() {
    for unpinning in [false, true] {
        let mut w = World::new();
        let (all, group) = folder_beside_a_top_app(&mut w, 2);
        let (a, b, c) = (all[0].clone(), all[1].clone(), all[2].clone());
        split_app_and_one(&mut w, &b, Orientation::Horizontal);
        split_app_and_one(&mut w, &c, Orientation::Vertical);
        assert_eq!(w.state.splits.len(), 2, "each window makes its own split");
        let closed = w.state.closed.clone();
        let key = key_of(&w, &group);
        w.act(Action::FocusWindow { window: a.clone() });
        let from = group_in(&w, &a, &key).unwrap();
        if unpinning {
            unpin(&mut w, from);
        } else {
            w.act(Action::Ungroup { group: from });
        }
        for (win, orientation) in [(&b, Orientation::Horizontal), (&c, Orientation::Vertical)] {
            let kept: Vec<_> = w
                .state
                .splits
                .values()
                .filter(|v| v.window_id == *win)
                .collect();
            assert_eq!(kept.len(), 1, "both splits survive");
            assert!(
                kept[0]
                    .tab_ids()
                    .iter()
                    .any(|id| w.state.tabs[id].url == site("one")),
                "each with its pane of the folder's tab"
            );
            assert_eq!(kept[0].orientation, orientation);
        }
        one_page_per_tab_once_per_window(&w, &all);
        assert_eq!(w.state.closed, closed);
        check_invariants(&w.state);
    }
}

#[test]
fn a_redirected_page_moved_into_the_kept_split_navigates_at_its_committed_address() {
    let mut w = World::new();
    let f = shared_folder(&mut w, 2);
    let (a, b) = (f.all[0].clone(), f.all[1].clone());
    let key = key_of(&w, &f.group);
    let redirected = format!("{}landed", site("one"));
    move_to(&mut w, &f.one, &redirected);
    assert_eq!(w.state.tabs[&f.one].window_id, a);
    assert!(w.state.tabs[&f.one].page.has_page());
    assert_ne!(
        w.state.tabs[&f.one].page.navigation(),
        Some(redirected.as_str()),
        "a redirect keeps the navigation it was asked for"
    );
    w.act(Action::FocusWindow { window: b.clone() });
    let tabs = w.state.groups[&group_in(&w, &b, &key).unwrap()]
        .tab_ids
        .clone();
    w.act(Action::SplitTabs {
        tabs,
        orientation: Orientation::Horizontal,
    });
    w.act(Action::Ungroup {
        group: group_in(&w, &b, &key).unwrap(),
    });
    let pane = splits_in(&w, &b)[0]
        .iter()
        .find(|id| w.state.tabs[*id].pin_key() == f.one.as_str())
        .cloned()
        .expect("the split keeps the tab");
    let moved = &w.state.tabs[&pane];
    assert!(moved.page.has_page(), "the live page moved into the split");
    assert_eq!(moved.url, redirected);
    assert_eq!(
        moved.page.navigation(),
        Some(redirected.as_str()),
        "the engine opens the committed address"
    );
    check_invariants(&w.state);
}

#[test]
fn shared_ungroup_across_three_windows_keeps_each_pending_restore_at_its_own_address() {
    let mut w = World::new();
    let f = shared_folder(&mut w, 3);
    let (a, b, c) = (f.all[0].clone(), f.all[1].clone(), f.all[2].clone());
    let key = key_of(&w, &f.group);
    let copy_in = |w: &World, win: &WindowId| {
        w.state.groups[&group_in(w, win, &key).unwrap()]
            .tab_ids
            .iter()
            .find(|id| w.state.tabs[*id].pin_key() == f.one.as_str())
            .cloned()
            .unwrap()
    };
    let (in_a, in_c) = (copy_in(&w, &a), copy_in(&w, &c));
    move_to(&mut w, &in_a, &site("elsewhere"));
    set_page(&mut w, &in_a, asleep_with("restore:old-a"));
    set_page(&mut w, &in_c, asleep_with("restore:old-c"));
    w.act(Action::Ungroup {
        group: group_in(&w, &b, &key).unwrap(),
    });
    let holding = |token: &str| {
        w.state
            .tabs
            .values()
            .find(|t| t.page.wake.as_deref() == Some(token))
            .cloned()
            .unwrap_or_else(|| panic!("{token} is kept"))
    };
    assert_eq!(holding("restore:old-a").url, site("elsewhere"));
    assert_eq!(holding("restore:old-c").url, site("one"));
    assert_ne!(
        holding("restore:old-a").pin_key(),
        holding("restore:old-c").pin_key()
    );
    check_invariants(&w.state);
}

#[test]
fn shared_ungroup_keeps_a_regular_tab_of_a_folder_tabs_family_waiting_on_a_restore() {
    let mut w = World::new();
    let a = w
        .act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some(site("one")),
            frame: None,
        })
        .window
        .unwrap();
    let two = w.open_child_background(&a, &site("two"));
    share(&mut w, true);
    let b = w
        .act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some(site("b")),
            frame: None,
        })
        .window
        .unwrap();
    let first = row_of(&w, &a, &site("one"));
    let group = w
        .act(Action::GroupTabs {
            tabs: vec![first, two],
            name: String::new(),
            pinned: true,
        })
        .group
        .unwrap();
    let member = w.state.groups[&group].tab_ids[0].clone();
    let extra = w.open_child_background(&b, &site("one"));
    let member_key = w.state.tabs[&member].pin_key().to_owned();
    set_pin_key(&mut w, &extra, &member_key);
    set_page(&mut w, &extra, asleep_with("restore:old-b"));
    let key = key_of(&w, &group);
    w.act(Action::Ungroup {
        group: group_in(&w, &b, &key).unwrap(),
    });
    assert!(
        w.state
            .tabs
            .values()
            .any(|t| t.page.wake.as_deref() == Some("restore:old-b")),
        "the tab waiting on restore:old-b is still there"
    );
    assert!(w.state.groups.values().all(|g| !g.pinned));
    check_invariants(&w.state);
}

#[test]
fn without_shared_tabs_ungroup_changes_only_the_invoking_window_and_counts_nothing() {
    let mut w = World::new();
    let f = shared_folder_with(&mut w, 2, false);
    let b = f.all[1].clone();
    let key = key_of(&w, &f.group);
    let out = w.act(Action::Ungroup {
        group: group_in(&w, &b, &key).unwrap(),
    });
    assert!(out.counts.is_empty());
    for url in [site("one"), site("two")] {
        let copies: Vec<TabId> = w
            .order(&b)
            .into_iter()
            .filter(|id| w.state.tabs[id].url == url)
            .collect();
        assert_eq!(copies.len(), 1);
        assert!(!w.state.in_pinned_container(copies[0].as_str()));
    }
    check_invariants(&w.state);
}

#[test]
fn a_shared_folder_in_one_window_counts_no_mirrored_ungroup() {
    let mut w = World::new();
    let a = w.open();
    share(&mut w, true);
    let one = w.open_tab(&a, &site("one"));
    let two = w.open_tab(&a, &site("two"));
    let group = w
        .act(Action::GroupTabs {
            tabs: vec![one, two],
            name: String::new(),
            pinned: true,
        })
        .group
        .unwrap();
    let out = w.act(Action::Ungroup { group });
    assert!(out.counts.is_empty());
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let seed = self.0;
        let mut t = (seed ^ (seed >> 15)).wrapping_mul(1 | seed);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize
    }

    fn pick<T: Clone>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())].clone()
    }
}

trait Background {
    fn open_child_background(&mut self, window: &WindowId, url: &str) -> TabId;
}

impl Background for World {
    fn open_child_background(&mut self, window: &WindowId, url: &str) -> TabId {
        self.act(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.to_owned()),
                background: true,
                ..NewTab::default()
            },
        })
        .tab
        .expect("a tab")
    }
}

struct Layout {
    world: World,
    from: GroupId,
    key: String,
    split: Option<WindowId>,
}

fn window_at(w: &mut World, url: &str, profile: Option<ProfileId>) -> WindowId {
    w.act(Action::OpenWindow {
        kind: WindowKind::Main,
        profile,
        url: Some(url.to_owned()),
        frame: None,
    })
    .window
    .unwrap()
}

fn generated_layout(seed: u32) -> Layout {
    let mut r = Rng(seed);
    let mut w = World::new();
    let n = 2 + r.below(2);
    let all: Vec<WindowId> = (0..n)
        .map(|i| window_at(&mut w, &site(&format!("w{i}")), None))
        .collect();
    for i in 0..3 {
        w.open_child_background(&all[0], &site(&format!("t{i}")));
    }
    if r.next() < 0.3 {
        let other = w
            .act(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .profile
            .unwrap();
        let win = window_at(&mut w, &site("p0"), Some(other.clone()));
        w.open_child_background(&win, &site("p1"));
        if r.next() < 0.5 {
            let window = r.pick(&all);
            w.act(Action::SwitchProfile {
                window,
                profile: other,
            });
        }
    }
    share(&mut w, true);
    let here = r.pick(&all);
    let take = 2 + r.below(2);
    let members: Vec<TabId> = w
        .state
        .view_tabs(here.as_str(), None)
        .iter()
        .filter(|t| !w.state.in_pinned_container(t.id.as_str()))
        .map(|t| t.id.clone())
        .take(take)
        .collect();
    w.act(Action::FocusWindow { window: here });
    let group = w
        .act(Action::GroupTabs {
            tabs: members,
            name: String::new(),
            pinned: true,
        })
        .group
        .unwrap();
    let key = key_of(&w, &group);
    let mut split = None;
    if r.next() < 0.6 {
        let target = r.pick(&all);
        w.act(Action::FocusWindow {
            window: target.clone(),
        });
        let copy = group_in(&w, &target, &key)
            .filter(|g| w.state.groups[g].pinned)
            .unwrap_or_else(|| group.clone());
        let tabs: Vec<TabId> = w.state.groups[&copy]
            .tab_ids
            .iter()
            .take(2)
            .cloned()
            .collect();
        let window = w.state.tabs[&tabs[0]].window_id.clone();
        w.act(Action::SplitTabs {
            tabs,
            orientation: Orientation::Horizontal,
        });
        split = Some(window);
    }
    let copies = |w: &World| -> Vec<GroupId> {
        w.state
            .groups
            .values()
            .filter(|g| g.pinned && g.pin_key() == key)
            .map(|g| g.id.clone())
            .collect()
    };
    for g in copies(&w) {
        for id in w.state.groups[&g].tab_ids.clone() {
            let roll = r.next();
            let url = w.state.tabs[&id].url.clone();
            let token = format!("restore:old-{id}");
            if roll < 0.25 {
                set_page(&mut w, &id, loaded_at(&url));
            } else if roll < 0.4 {
                set_page(&mut w, &id, asleep_with(&token));
            } else if roll < 0.5 {
                set_page(&mut w, &id, adopted(&token, &url));
            }
            if r.next() < 0.15 {
                let to = site(&format!("moved{}", r.below(9)));
                if w.state.tabs.contains_key(&id) {
                    move_to(&mut w, &id, &to);
                }
            }
        }
    }
    if r.next() < 0.35 {
        let pool = copies(&w);
        let g = r.pick(&pool);
        let member = r.pick(&w.state.groups[&g].tab_ids.clone());
        let member = w.state.tabs[&member].clone();
        let window = r.pick(&all);
        let extra = w.open_child_background(&window, &member.url);
        set_pin_key(&mut w, &extra, member.pin_key());
        if r.next() < 0.5 {
            set_page(&mut w, &extra, asleep_with(&format!("restore:old-{extra}")));
        }
    }
    if r.next() < 0.5 {
        let window = r.pick(&all);
        w.act(Action::FocusWindow { window });
    }
    let pool = copies(&w);
    let from = r.pick(&pool);
    Layout {
        world: w,
        from,
        key,
        split,
    }
}

fn owns(t: &Tab) -> bool {
    t.page.has_page() || t.page.wake.is_some()
}

fn family(t: &Tab) -> String {
    format!("{} {}", t.profile_id, t.pin_key())
}

fn owners_kept(w: &World, owners: &[Arc<Tab>], family_of: &HashMap<TabId, String>, at: &str) {
    let held: HashSet<&str> = w
        .state
        .tabs
        .values()
        .filter_map(|t| t.page.wake.as_deref())
        .collect();
    for o in owners {
        let t = w.state.tabs.get(&o.id);
        let kept = match o.page.wake.as_deref() {
            Some(token) => held.contains(token),
            None => t.is_some_and(|t| {
                let holder = holder_of_page(Some(t)).and_then(|h| w.state.tabs.get(h));
                let shares = holder.is_some_and(|h| {
                    h.id != t.id
                        && family_of.get(&h.id) == Some(&family(o))
                        && h.url == t.url
                        && owns(h)
                });
                t.page.has_page() || shares
            }),
        };
        assert!(kept, "{at}: {} keeps its own page or restore", o.id);
    }
}

fn generated_layouts_keep_every_owner(unpinning: bool) {
    for seed in 1..=200 {
        let Layout {
            world: mut w,
            from,
            key,
            split,
        } = generated_layout(seed);
        let before = w.state.clone();
        let owners: Vec<Arc<Tab>> = before.tabs.values().filter(|t| owns(t)).cloned().collect();
        let mut families: HashMap<String, HashSet<String>> = HashMap::new();
        for t in before.tabs.values() {
            families.entry(family(t)).or_default().insert(t.url.clone());
        }
        let family_of: HashMap<TabId, String> = before
            .tabs
            .values()
            .map(|t| (t.id.clone(), family(t)))
            .collect();
        let from_window = w.state.groups[&from].window_id.clone();
        if unpinning {
            unpin(&mut w, from);
        } else {
            w.act(Action::Ungroup { group: from });
        }
        let at = format!("seed {seed}");
        assert_eq!(
            w.state.closed, before.closed,
            "{at}: nothing goes to Recently Closed"
        );
        owners_kept(&w, &owners, &family_of, &at);
        for t in w.state.tabs.values() {
            if let Some(f) = family_of.get(&t.id) {
                assert!(
                    families[f].contains(&t.url),
                    "{at}: {} keeps an address of its own tab",
                    t.id
                );
            }
            if let Some(was) = before.tabs.get(&t.id)
                && (was.page.has_page()
                    || matches!(was.page.kind, PageKind::Frozen { .. })
                    || was.page.wake.is_some())
            {
                assert_eq!(t.url, was.url, "{at}: {} keeps its own address", t.id);
            }
        }
        assert!(!pinned_left(&w, &key), "{at}: no folder is left pinned");
        if split.is_some() {
            assert!(
                w.state.splits.values().any(|v| v.window_id == from_window),
                "{at}: the split stays in the window it was taken out of"
            );
            assert!(
                w.state.splits.values().all(|v| v.window_id == from_window),
                "{at}: the split stays in one window"
            );
        }
        let splits: Vec<_> = w.state.splits.keys().cloned().collect();
        for split in splits {
            w.act(Action::Unsplit { split });
        }
        owners_kept(
            &w,
            &owners,
            &family_of,
            &format!("{at}, once the split is separated"),
        );
        check_invariants(&w.state);
    }
}

#[test]
fn across_200_generated_layouts_shared_ungroup_never_drops_a_tab_that_owns_a_page() {
    generated_layouts_keep_every_owner(false);
}

#[test]
fn across_200_generated_layouts_shared_unpin_never_drops_a_tab_that_owns_a_page() {
    generated_layouts_keep_every_owner(true);
}
