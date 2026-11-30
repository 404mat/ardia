mod common;

use std::sync::Arc;

use ardia_state::actions::Action;
use ardia_state::model::TabPin;
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::profiles::Profile;
use ardia_state::{BrowserState, ProfileId, WindowId};
use common::{World, check_invariants};
use serde_json::Value;

const T1: i64 = 1_800_000_000_000;

fn tiles(state: &BrowserState, window: &WindowId) -> Vec<String> {
    state.windows[window]
        .tab_ids
        .iter()
        .map(|id| &state.tabs[id])
        .filter(|t| t.pin.as_ref().is_some_and(TabPin::is_tile))
        .map(|t| t.pinned_url.clone().unwrap_or_else(|| t.url.clone()))
        .collect()
}

fn profile_tiles(state: &BrowserState, window: &WindowId, profile: &ProfileId) -> Vec<String> {
    state.windows[window]
        .tab_ids
        .iter()
        .map(|id| &state.tabs[id])
        .filter(|t| &t.profile_id == profile && t.pin.as_ref().is_some_and(TabPin::is_tile))
        .map(|t| t.pinned_url.clone().unwrap_or_else(|| t.url.clone()))
        .collect()
}

fn pin_tile(w: &mut World, window: &WindowId, url: &str) {
    let tab = w.open_tab(window, url);
    w.act(Action::SetPin {
        tab,
        pin: Some(TabPin::TILE),
    });
}

fn without_tiles_in(state: &BrowserState, window: &WindowId) -> BrowserState {
    let Value::Object(mut doc) = state.to_session_value() else {
        panic!("session is not an object");
    };
    let mut dropped: Vec<String> = Vec::new();
    if let Some(Value::Array(tabs)) = doc.get_mut("tabs") {
        tabs.retain(|t| {
            let here = t.get("windowId").and_then(Value::as_str) == Some(window.as_str());
            let tile = t
                .get("pin")
                .and_then(|p| p.get("as"))
                .and_then(Value::as_str)
                == Some("tile");
            if here && tile {
                dropped.extend(t.get("id").and_then(Value::as_str).map(str::to_owned));
            }
            !(here && tile)
        });
    }
    if let Some(Value::Array(windows)) = doc.get_mut("windows") {
        for w in windows.iter_mut() {
            if let Some(Value::Array(ids)) = w.get_mut("tabIds") {
                ids.retain(|id| {
                    !id.as_str()
                        .is_some_and(|id| dropped.iter().any(|d| d == id))
                });
            }
        }
    }
    assert!(!dropped.is_empty(), "the second window had tiles to drop");
    let (data, _) = session_from_doc(doc, LoadOptions::default());
    BrowserState::from_session(data, T1)
}

#[test]
fn a_window_saved_without_the_profiles_top_apps_gets_them_at_load() {
    let mut w = World::new();
    let a = w.open();
    let b = w.open();
    pin_tile(&mut w, &a, "https://mail.example/");
    assert_eq!(tiles(&w.state, &b), tiles(&w.state, &a));
    let source = w.state.windows[&a]
        .tab_ids
        .iter()
        .find(|id| w.state.tabs[*id].pin.is_some())
        .cloned()
        .expect("the tile");
    w.act(Action::UpdatePage {
        tab: source,
        update: ardia_state::actions::PageUpdate {
            favicon: Some(Some("https://mail.example/favicon.ico".into())),
            ..Default::default()
        },
    });
    let loaded = without_tiles_in(&w.state, &b);
    let copy = loaded.windows[&b]
        .tab_ids
        .iter()
        .map(|id| &loaded.tabs[id])
        .find(|t| t.pin.is_some())
        .expect("the copied tile");
    assert_eq!(
        copy.favicon.as_deref(),
        Some("https://mail.example/favicon.ico"),
        "the copy keeps the tile's icon"
    );
    assert_eq!(tiles(&loaded, &b), ["https://mail.example/"]);
    assert_eq!(tiles(&loaded, &a), ["https://mail.example/"]);
    check_invariants(&loaded);
}

fn with_work_profile() -> (World, ProfileId) {
    let w = World::new();
    let work = ProfileId::new("work");
    let mut s = w.state;
    let mut p = Profile::new(work.clone(), "Work", ardia_theme::ProfileColor::Plum, 0);
    p.share_top_apps = true;
    p.data_id = Some(ProfileId::default_profile().to_string());
    Arc::make_mut(&mut s.profiles).insert(work.clone(), Arc::new(p));
    Arc::make_mut(&mut s.profile_order).push(work.clone());
    (World::from_state(s), work)
}

fn share_top_apps(w: &mut World) {
    w.act(Action::UpdateProfile {
        profile: ProfileId::default_profile(),
        patch: ardia_state::actions::ProfilePatch {
            share_top_apps: Some(true),
            ..Default::default()
        },
    });
}

#[test]
fn profiles_sharing_top_apps_copy_tiles_to_each_other() {
    let (mut w, work_profile) = with_work_profile();
    let home = w.open();
    let work = w.open();
    w.act(Action::SwitchProfile {
        window: work.clone(),
        profile: work_profile.clone(),
    });
    pin_tile(&mut w, &home, "https://mail.example/");
    assert!(profile_tiles(&w.state, &work, &work_profile).is_empty());
    share_top_apps(&mut w);
    assert_eq!(w.state.persisted.top_apps_merged, "default,work");
    assert_eq!(
        profile_tiles(&w.state, &work, &work_profile),
        ["https://mail.example/"],
        "turning sharing on copies the tiles"
    );
    w.act(Action::SwitchProfile {
        window: work.clone(),
        profile: work_profile,
    });
    let news = w.open_tab(&work, "https://news.example/");
    w.act(Action::SetPin {
        tab: news,
        pin: Some(TabPin::TILE),
    });
    assert_eq!(
        profile_tiles(&w.state, &home, &ProfileId::default_profile()),
        ["https://mail.example/", "https://news.example/"],
        "a tile pinned in one profile reaches the other"
    );
    check_invariants(&w.state);
}

#[test]
fn sync_writes_leave_joined_circles_alone_and_mirrors_are_counted() {
    let (mut w, work_profile) = with_work_profile();
    let home = w.open();
    let work = w.open();
    w.act(Action::SwitchProfile {
        window: work.clone(),
        profile: work_profile.clone(),
    });
    share_top_apps(&mut w);
    let mirrored = ardia_state::telemetry_hooks::held_top_apps_sharing();
    let news = w.open_tab(&home, "https://news.example/");
    ardia_state::sync_writes::from_sync(|| {
        w.act(Action::SetPin {
            tab: news,
            pin: Some(TabPin::TILE),
        });
    });
    assert!(
        profile_tiles(&w.state, &work, &work_profile).is_empty(),
        "a tile synced into one profile is not copied again"
    );
    let mail = w.open_tab(&home, "https://mail.example/");
    w.act(Action::SetPin {
        tab: mail,
        pin: Some(TabPin::TILE),
    });
    assert!(
        profile_tiles(&w.state, &work, &work_profile).contains(&"https://mail.example/".to_owned()),
        "a tile pinned here still reaches the other profile"
    );
    let after = ardia_state::telemetry_hooks::held_top_apps_sharing();
    assert!(
        after.len() > mirrored.len() || after.len() == ardia_state::telemetry_hooks::MAX_HELD,
        "the copy is counted"
    );
    let last = after
        .iter()
        .rev()
        .find(|(event, _)| *event == "top_apps_mirrored")
        .expect("a mirror record");
    assert_eq!(last.1["from_sync"], Value::Bool(false));
    check_invariants(&w.state);
}

#[test]
fn a_synced_emptied_park_stays_as_an_empty_park() {
    let (mut w, work_profile) = with_work_profile();
    let home = w.open();
    share_top_apps(&mut w);
    pin_tile(&mut w, &home, "https://mail.example/");
    assert!(
        w.state.persisted.parked_pins.contains_key(&work_profile),
        "the unshown profile keeps its tiles parked"
    );
    let prev = w.state.clone();
    let mut next = prev.clone();
    Arc::make_mut(&mut next.persisted)
        .parked_pins
        .shift_remove(&work_profile);
    let ids = ardia_state::ids::IdGen::with_launch("park");
    let synced = ardia_state::sync_writes::from_sync(|| next.settled_after(&prev, T1, &ids));
    let park = synced
        .persisted
        .parked_pins
        .get(&work_profile)
        .expect("the emptied park is kept");
    assert!(park.tabs.is_empty() && park.groups.is_empty());
}
