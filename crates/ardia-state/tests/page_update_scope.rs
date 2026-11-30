mod common;

use ardia_state::actions::{Action, PageUpdate};
use ardia_state::{TabId, Topics};
use common::World;

fn update(w: &mut World, tab: &TabId, update: PageUpdate) -> ardia_state::ChangeSet {
    w.act(Action::UpdatePage {
        tab: tab.clone(),
        update,
    })
    .changes
}

#[test]
fn a_progress_tick_is_marked_progress_only_and_a_title_as_page_details() {
    let mut w = World::new();
    let win = w.open();
    let tab = w.open_tab(&win, "https://a.test/");
    let tick = update(
        &mut w,
        &tab,
        PageUpdate {
            progress: Some(0.4),
            ..PageUpdate::default()
        },
    );
    assert!(tick.progress_only && tick.page_details_only);
    assert_eq!(tick.tabs, vec![tab.clone()]);
    assert!(Topics::LIVE.contains(tick.topics));
    let title = update(
        &mut w,
        &tab,
        PageUpdate {
            title: Some("A".into()),
            progress: Some(0.6),
            ..PageUpdate::default()
        },
    );
    assert!(!title.progress_only, "a title is more than progress");
    assert!(
        title.page_details_only,
        "a title alone needs no engine reconcile"
    );
    let loading = update(
        &mut w,
        &tab,
        PageUpdate {
            loading: Some(true),
            progress: Some(0.1),
            ..PageUpdate::default()
        },
    );
    assert!(!loading.progress_only, "the loading spinner changes rows");
    let moved = update(
        &mut w,
        &tab,
        PageUpdate {
            url: Some("https://b.test/".into()),
            ..PageUpdate::default()
        },
    );
    assert!(!moved.progress_only && !moved.page_details_only);
    let other = w.act(Action::ActivateTab { tab: tab.clone() }).changes;
    assert!(!other.progress_only && !other.page_details_only);
}
