mod common;

use ardia_state::actions::Action;
use ardia_state::settings::SettingsPatch;
use common::World;

fn set(world: &mut World, key: &str, value: impl serde::Serialize) {
    world.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set(key, value),
        from_sync: false,
    });
}

#[test]
fn empty_cards_hide_only_when_new_tab_opens_the_command_bar() {
    let mut world = World::new();
    let window = world.open();
    let page = world.open_tab(&window, "https://a.test/");
    let card = world.open_tab(&window, "");
    let shown = |w: &World| {
        let tab = w.state.tab(card.as_str()).expect("the card").clone();
        (
            w.state.is_empty_card_tab(&tab),
            w.state.hidden_empty_card(&tab),
        )
    };
    set(&mut world, "newTabOpens", "page");
    set(&mut world, "minimalismMode", false);
    assert_eq!(shown(&world), (true, false));
    set(&mut world, "newTabOpens", "commandBar");
    assert_eq!(shown(&world), (true, true));
    set(&mut world, "newTabOpens", "page");
    set(&mut world, "minimalismMode", true);
    assert_eq!(shown(&world), (true, true));
    let tab = world.state.tab(page.as_str()).expect("the page").clone();
    assert!(!world.state.hidden_empty_card(&tab));
}

#[test]
fn closing_never_lands_on_a_hidden_empty_card_and_numbers_skip_it() {
    let mut world = World::new();
    let window = world.open();
    set(&mut world, "newTabOpens", "commandBar");
    set(&mut world, "afterClosingTab", "tabBelow");
    let first = world.open_tab(&window, "https://a.test/");
    let card = world.open_tab(&window, "");
    let last = world.open_tab(&window, "https://c.test/");
    world.act(Action::ActivateTab { tab: first.clone() });
    world.close(&[&first]);
    assert_eq!(world.active(&window), last);
    world.act(Action::SelectTabAt {
        window: window.clone(),
        index: Some(0),
    });
    assert_ne!(world.active(&window), card);
}

fn kept_tab(world: &mut World, window: &ardia_state::WindowId) -> ardia_state::TabId {
    let snapshot = serde_json::from_value(serde_json::json!({
        "url": "", "profileId": world.default_profile(), "keptEmpty": true
    }))
    .expect("snapshot");
    world
        .act(Action::NewTab {
            window: window.clone(),
            tab: ardia_state::NewTab::restoring(snapshot),
        })
        .tab
        .expect("kept tab")
}

fn assert_kept(world: &World, tab: &ardia_state::TabId) {
    let tab = &world.state.tabs[tab];
    assert!(tab.url.is_empty());
    assert!(!world.state.is_empty_card_tab(tab));
    assert!(!world.state.hidden_empty_card(tab));
    assert_eq!(serde_json::to_value(tab).unwrap()["keptEmpty"], true);
}

#[test]
fn kept_empty_tabs_survive_session_duplicate_close_reopen_and_navigation() {
    let mut world = World::new();
    let window = world.open();
    set(&mut world, "newTabOpens", "commandBar");
    let kept = kept_tab(&mut world, &window);
    assert_kept(&world, &kept);
    let mut world = World::from_state(common::reloaded(&world.state, world.now));
    assert_kept(&world, &kept);
    let duplicate = world
        .act(Action::DuplicateTab { tab: kept.clone() })
        .tab
        .unwrap();
    assert_kept(&world, &duplicate);
    world.close(&[&duplicate]);
    let reopened = world
        .act(Action::ReopenClosed {
            window: Some(window.clone()),
        })
        .tab
        .unwrap();
    assert_kept(&world, &reopened);
    world.act(Action::Navigate {
        tab: reopened.clone(),
        input: "https://page.test/".into(),
    });
    assert_eq!(
        serde_json::to_value(&world.state.tabs[&reopened])
            .unwrap()
            .get("keptEmpty"),
        None
    );
}

#[test]
fn clearing_and_undoing_kept_empty_tabs_restores_them() {
    let mut world = World::new();
    let window = world.open();
    let placeholder = world.active(&window);
    set(&mut world, "newTabOpens", "commandBar");
    let kept = kept_tab(&mut world, &window);
    world.close(&[&placeholder]);
    world.act(Action::ClearUnpinned {
        window: window.clone(),
    });
    assert!(!world.state.tabs.contains_key(&kept));
    world.act(Action::UndoClear {
        window: window.clone(),
    });
    let restored = world.active(&window);
    assert_kept(&world, &restored);
}

#[test]
fn a_closed_window_with_a_kept_empty_tab_can_be_reopened() {
    let mut world = World::new();
    let window = world.open();
    set(&mut world, "newTabOpens", "commandBar");
    kept_tab(&mut world, &window);
    world.act(Action::CloseWindow { window });
    assert!(!world.state.closed.windows.is_empty());
    let reopened = world.act(Action::OpenLastWindowOrNew).window.unwrap();
    assert_kept(&world, &world.active(&reopened));
}

#[test]
fn kept_empty_pin_copies_keep_their_tab_state_in_another_window() {
    let mut world = World::new();
    let window = world.open();
    set(&mut world, "newTabOpens", "commandBar");
    let other = world.open();
    let kept = kept_tab(&mut world, &window);
    world.act(Action::SetPin {
        tab: kept.clone(),
        pin: Some(ardia_state::model::TabPin::Row),
    });
    let source = &world.state.tabs[&kept];
    let copy = world
        .state
        .view_tabs(other.as_str(), None)
        .into_iter()
        .find(|tab| tab.pin_key() == source.pin_key())
        .expect("pin copy")
        .id
        .clone();
    assert_kept(&world, &copy);
}

#[test]
fn old_sessions_without_kept_empty_still_load() {
    let mut world = World::new();
    let window = world.open();
    let blank = world.open_tab(&window, "");
    let state = common::reloaded(&world.state, world.now);
    assert!(state.is_empty_card_tab(&state.tabs[&blank]));
}

#[test]
fn kept_empty_tabs_remain_after_switching_away_and_page_updates_clear_the_flag() {
    let mut world = World::new();
    let window = world.open();
    set(&mut world, "newTabOpens", "commandBar");
    let kept = kept_tab(&mut world, &window);
    let other = world.open_tab(&window, "https://other.test/");
    world.act(Action::ActivateTab { tab: other });
    assert_kept(&world, &kept);
    world.act(Action::UpdatePage {
        tab: kept.clone(),
        update: ardia_state::actions::PageUpdate {
            url: Some("https://page.test/".into()),
            ..ardia_state::actions::PageUpdate::default()
        },
    });
    assert!(!world.state.tabs[&kept].kept_empty);
    let page = world
        .act(Action::NewTab {
            window,
            tab: ardia_state::NewTab {
                url: Some("https://page.test/".into()),
                kept_empty: true,
                ..ardia_state::NewTab::default()
            },
        })
        .tab
        .unwrap();
    assert!(!world.state.tabs[&page].kept_empty);
}

#[test]
fn returning_a_kept_empty_pin_to_its_address_drops_the_flag() {
    let mut world = World::new();
    let window = world.open();
    set(&mut world, "newTabOpens", "commandBar");
    let kept = kept_tab(&mut world, &window);
    world.act(Action::SetPin {
        tab: kept.clone(),
        pin: Some(ardia_state::model::TabPin::Row),
    });
    world.act(Action::SetPinnedUrl {
        tab: kept.clone(),
        url: Some("https://pinned.test/".into()),
    });
    world.act(Action::ReturnToPinnedUrl { tab: kept.clone() });
    assert_eq!(world.state.tabs[&kept].url, "https://pinned.test/");
    assert!(!world.state.tabs[&kept].kept_empty);
}
