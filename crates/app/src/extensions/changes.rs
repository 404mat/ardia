pub(crate) mod search_engines;

use serde_json::Value;
use state::downloads::engine_profile_of_folder;
use state::{ProfileId, WindowId};
use ui::host_data::ExtensionList;

use crate::coordinator::AppCoordinator;

pub(super) fn same_extensions(before: &ExtensionList, after: &ExtensionList) -> bool {
    let after_ids = after.items.iter().map(|item| &item.id);
    before.profile == after.profile
        && before.loaded == after.loaded
        && before.items.iter().map(|item| &item.id).eq(after_ids)
}

impl AppCoordinator {
    pub(crate) fn close_extension_views(&self, profile: &ProfileId, extension_id: &str) {
        let state = self.store.snapshot();
        let folder = crate::reconcile::canonical_profile_folder(&state, profile);
        self.close_matching_extension_views(|owner, id| {
            id == extension_id
                && crate::reconcile::canonical_profile_folder(&state, owner) == folder
        });
    }

    pub(crate) fn close_profile_extension_views(&self, profile: &ProfileId) {
        if !self.on_main_thread() {
            let profile = profile.clone();
            self.post(move |app| app.close_profile_extension_views(&profile));
            return;
        }
        self.close_matching_extension_views(|owner, _| owner == profile);
    }

    fn close_matching_extension_views(&self, matches: impl Fn(&ProfileId, &str) -> bool) {
        let open = self
            .bridge
            .lock()
            .popups
            .iter()
            .filter(|(_, popup)| matches(&popup.profile, &popup.extension_id))
            .map(|(window, _)| window.clone())
            .collect::<Vec<_>>();
        for window in open {
            self.close_popup(&window);
        }
        let panels: Vec<WindowId> = self
            .bridge
            .lock()
            .side_panels
            .iter()
            .filter(|(_, panel)| matches(&panel.profile, &panel.extension_id))
            .map(|(window, _)| window.clone())
            .collect();
        for window in panels {
            self.shut_side_panel(&window);
        }
    }

    pub(super) fn redraw_side_panels(&self, profile: &ProfileId) {
        let panels = self.bridge.lock().side_panels.clone();
        for (window, panel) in panels {
            if panel.profile == *profile && !panel.hidden {
                self.touch_page(window);
            }
        }
        self.wake();
    }

    pub(crate) fn extensions_changed(&self, profile_filter: Option<&str>) {
        self.refresh_toolbar_extensions(profile_filter);
        self.refresh_extension_settings(profile_filter);
        self.extension_search_engines_changed(profile_filter);
    }

    pub(crate) fn extension_action_needs_list(&self, service: &engine::ServiceEvent) -> bool {
        if service.payload.get("kind").and_then(Value::as_str) == Some("registry") {
            return true;
        }
        let Some(id) = service.payload.get("id").and_then(Value::as_str) else {
            return false;
        };
        if !crate::import_readers::extensions::is_extension_id(id) {
            return false;
        }
        let source = service.profile.as_deref().map(engine_profile_of_folder);
        let state = self.store.snapshot();
        self.bridge
            .lock()
            .extension_lists
            .iter()
            .any(|(profile, items)| {
                source.is_none_or(|source| {
                    source == engine_profile_of_folder(&state.engine_profile(profile))
                }) && !items.iter().any(|(item, _)| item.id == id)
            })
    }

    pub(crate) fn refresh_toolbar_extensions(&self, profile_filter: Option<&str>) {
        let state = self.store.snapshot();
        let source = profile_filter.map(engine_profile_of_folder);
        let profiles = {
            let mut bridge = self.bridge.lock();
            let profiles: std::collections::HashSet<_> = bridge
                .extension_loads
                .keys()
                .chain(bridge.extension_lists.keys())
                .filter(|profile| {
                    source.is_none_or(|source| {
                        source == engine_profile_of_folder(&state.engine_profile(profile))
                    })
                })
                .cloned()
                .collect();
            if profiles.is_empty() {
                return;
            }
            if source.is_none() {
                bridge.clear_action_states();
                bridge
                    .action_refresh
                    .mark_refreshed(std::time::Instant::now());
            } else {
                for profile in &profiles {
                    bridge.clear_profile_action_states(&state, profile);
                }
            }
            let before = bridge.extension_lists.len();
            bridge
                .extension_lists
                .retain(|profile, _| !profiles.contains(profile));
            if before != bridge.extension_lists.len() {
                bridge.extension_lists_revision = bridge.extension_lists_revision.wrapping_add(1);
            }
            profiles
        };
        for profile in profiles {
            self.reload_extensions(&profile);
        }
        self.refresh_snapshots();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use state::ids::IdGen;
    use state::persistence::session::{LoadOptions, SessionData};
    use state::{Action, BrowserState, BrowserStore, ProfileId};

    use super::*;

    #[test]
    fn an_early_action_matches_a_prefixed_profile_data_id() {
        let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        let profile = ProfileId::default_profile();
        let saved = Arc::make_mut(&mut state.profiles)
            .get_mut(&profile)
            .unwrap();
        Arc::make_mut(saved).data_id = Some("Profile work".into());
        let app = AppCoordinator::new(
            Arc::new(BrowserStore::in_memory(
                state,
                IdGen::with_launch("extensions"),
            )),
            Arc::new(engine::MockBrowserEngine::started()),
            crate::CoordinatorConfig::default(),
        );
        app.bridge
            .lock()
            .extension_lists
            .insert(profile, Vec::new());
        let needs_list = |source: &str| {
            app.extension_action_needs_list(&engine::ServiceEvent {
                topic: "extensions.action".into(),
                profile: Some(source.into()),
                off_the_record: false,
                payload: serde_json::json!({"id": "b".repeat(32), "kind": "action"}),
            })
        };
        assert!(needs_list("/data/Chromium/Profile work"));
        assert!(needs_list("work"));
        assert!(!needs_list("other"));
    }

    #[test]
    fn a_changed_button_or_panel_wakes_its_window_and_a_changed_list_wakes_all() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = crate::tab_lifecycle::tests::World::new(0);
        let (app, engine) = (&world.app, &world.engine);
        app.dispatch_quietly(Action::OpenWindow {
            kind: state::windows::WindowKind::Incognito,
            profile: None,
            url: Some("https://private.example/".into()),
            frame: None,
        });
        let windows = app.store().snapshot().window_order.clone();
        let reload = |ids: &str| {
            let row = |id| serde_json::json!({"id": id, "enabled": true, "hasAction": true, "incognito": true});
            let rows: Value = ids.chars().map(row).collect();
            engine.set_service_handler("ac_extensions_list", move |_, _| Ok(rows.clone()));
            engine.gate().hold_services(&["ac_extensions_list"]);
            app.refresh_toolbar_extensions(None);
            windows.iter().for_each(|id| app.schedule_snapshot(id));
            world.pump();
            let signals = app.signal.revision();
            engine.gate().release_all();
            app.poll_parked();
            (app.pump().page, app.signal.revision() - signals)
        };
        assert_eq!(["ba", "bac", "abc", "ab"].map(|ids| reload(ids).1), [2; 4]);
        app.open_side_panel(&windows[1], app.shown_tab(&windows[1]), "a");
        assert_eq!(reload("ab"), (vec![windows[1].clone()], 0));
        for window in windows.iter() {
            let tab = app.shown_tab(window).expect("a page");
            let before = (app.reconcile_runs(), app.signal.revision());
            app.bridge.lock().runtime_mut(&tab).action_states = Some(Arc::default());
            app.refresh_snapshots();
            assert_eq!(app.pump().page, std::slice::from_ref(window));
            assert_eq!(app.extension_list(window).items[0].action_title, "");
            assert_eq!((app.reconcile_runs(), app.signal.revision()), before);
        }
    }
}
