mod common;

use ardia_state::actions::Action;
use common::{World, check_invariants};

fn named(w: &World, name: &str) -> ardia_state::GroupId {
    w.state
        .groups
        .values()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .expect("the group")
}

fn group(w: &mut World, tabs: &[&ardia_state::TabId], name: &str) -> ardia_state::GroupId {
    w.act(Action::GroupTabs {
        tabs: tabs.iter().map(|t| (*t).clone()).collect(),
        name: name.into(),
        pinned: false,
    });
    named(w, name)
}

#[test]
fn grouping_a_child_groups_tab_with_its_parents_tab_nests_in_the_parent() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let outer = group(&mut w, &[&a, &b, &c], "Outer");
    let inner = group(&mut w, &[&a], "Inner");
    assert_eq!(w.state.groups[&inner].parent_id.as_ref(), Some(&outer));
    let made = group(&mut w, &[&a, &c], "Made");
    let g = &w.state.groups[&made];
    assert_eq!(
        g.parent_id.as_ref(),
        Some(&outer),
        "the shared parent holds it"
    );
    assert_eq!(w.state.groups[&outer].tab_ids.len(), 3);
    assert!(w.state.groups[&outer].tab_ids.contains(&b));
    assert!(
        !w.state.groups.contains_key(&inner),
        "the emptied child closes"
    );
    check_invariants(&w.state);
}

#[test]
fn grouping_across_a_sibling_child_takes_the_tab_out_of_that_child() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let outer = group(&mut w, &[&a, &b, &c], "Outer");
    let inner = group(&mut w, &[&a, &b], "Inner");
    let made = group(&mut w, &[&b, &c], "Made");
    assert_eq!(
        w.state.groups[&made].parent_id.as_ref(),
        Some(&outer),
        "nests in the deepest group holding both"
    );
    assert_eq!(w.state.groups[&made].tab_ids, vec![b.clone(), c.clone()]);
    assert_eq!(w.state.groups[&inner].tab_ids, vec![a.clone()]);
    assert_eq!(w.state.groups[&outer].tab_ids, vec![a, b, c]);
    check_invariants(&w.state);
}

#[test]
fn grouping_inside_a_pinned_group_nests_and_stays_pinned() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    w.act(Action::GroupTabs {
        tabs: vec![a.clone(), b.clone()],
        name: "Outer".into(),
        pinned: true,
    });
    let outer = named(&w, "Outer");
    let inner = group(&mut w, &[&a], "Inner");
    let made = group(&mut w, &[&a, &b], "Made");
    let g = &w.state.groups[&made];
    assert_eq!(g.parent_id.as_ref(), Some(&outer));
    assert!(g.pinned, "a nested group takes its parent's pin");
    assert!(!w.state.groups.contains_key(&inner));
    check_invariants(&w.state);
}

#[test]
fn a_link_opened_from_a_nested_groups_tab_sits_next_to_its_opener() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let c = w.open_tab(&win, "c.com");
    let outer = group(&mut w, &[&a, &b, &c], "Outer");
    let inner = group(&mut w, &[&a, &b], "Inner");
    let child = w
        .act(Action::NewTab {
            window: win.clone(),
            tab: ardia_state::actions::NewTab {
                url: Some("d.com".into()),
                opener: Some(a.clone()),
                ..Default::default()
            },
        })
        .tab
        .expect("a tab");
    let order = w.order(&win);
    let at = |t: &ardia_state::TabId| order.iter().position(|id| id == t).unwrap();
    assert_eq!(at(&child), at(&a) + 1, "right after its opener");
    assert_eq!(
        w.state.groups[&inner].tab_ids,
        vec![a.clone(), child.clone(), b.clone()]
    );
    assert_eq!(w.state.groups[&outer].tab_ids, vec![a, child, b, c]);
    check_invariants(&w.state);
}

#[test]
fn grouping_a_tab_inside_a_collapsed_group_keeps_it_tucked_away() {
    let mut w = World::new();
    let win = w.open();
    let a = w.open_tab(&win, "a.com");
    let outer = group(&mut w, &[&a], "Outer");
    let b = w.open_tab(&win, "b.com");
    w.act(Action::UpdateGroup {
        group: outer.clone(),
        patch: ardia_state::GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    });
    assert_eq!(w.active(&win), b);
    let inner = group(&mut w, &[&a], "Inner");
    assert_eq!(w.state.groups[&inner].parent_id.as_ref(), Some(&outer));
    assert_eq!(
        w.state.groups[&outer].shown_tab_ids, None,
        "a new child group doesn't open a row under its collapsed parent"
    );
    check_invariants(&w.state);
}
