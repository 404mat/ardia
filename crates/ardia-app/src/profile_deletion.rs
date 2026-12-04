use ardia_engine::{BrowserEngine, EngineProfileId};
use ardia_state::{Action, ProfileId};
use futures::channel::oneshot;

use crate::coordinator::{AppCoordinator, Intent};

pub(crate) type DeletionResult = Result<bool, String>;
pub(crate) type DeletionWaiters =
    std::collections::HashMap<ProfileId, Vec<oneshot::Sender<DeletionResult>>>;

fn parent_path(path: &str) -> Option<&str> {
    path.rfind(['/', '\\']).map(|at| &path[..at])
}

impl AppCoordinator {
    pub(crate) fn profile_deletion_pending(&self, profile: &ProfileId) -> bool {
        let original = if profile.is_incognito() {
            profile.incognito_original()
        } else {
            profile.clone()
        };
        self.bridge.lock().profile_deletions.contains_key(&original)
    }

    pub(crate) fn profile_deletion_conflicts(&self, action: &Action) -> bool {
        if cfg!(target_os = "macos") {
            return false;
        }
        let pending = self.bridge.lock();
        if pending.profile_deletions.is_empty() {
            return false;
        }
        match action {
            Action::DeleteProfile { profile } => !pending.profile_deletions.contains_key(profile),
            Action::ShareProfileData { .. } => true,
            _ => false,
        }
    }

    pub(crate) fn request_profile_deletion(
        &self,
        profile: &ProfileId,
    ) -> oneshot::Receiver<DeletionResult> {
        let (answer, reply) = oneshot::channel();
        if cfg!(target_os = "macos") {
            let removed = self
                .dispatch_action(Action::DeleteProfile {
                    profile: profile.clone(),
                })
                .is_ok()
                && !self.store.snapshot().profiles.contains_key(profile);
            let _ = answer.send(Ok(removed));
            return reply;
        }
        {
            let mut bridge = self.bridge.lock();
            if let Some(waiters) = bridge.profile_deletions.get_mut(profile) {
                waiters.push(answer);
                return reply;
            }
            if !bridge.profile_deletions.is_empty() {
                self.refuse_profile_deletion(
                    answer,
                    "Another profile is being deleted. Try again when it finishes.",
                );
                return reply;
            }
        }
        let state = self.store.snapshot();
        let action = Action::DeleteProfile {
            profile: profile.clone(),
        };
        let folder_safe = crate::reconcile::canonical_profile_folder(&state, profile);
        if folder_safe.contains(['/', '\\', '\0']) || matches!(folder_safe.as_str(), "." | "..") {
            self.refuse_profile_deletion(
                answer,
                "The selected profile could not be verified. It has been kept.",
            );
            return reply;
        }

        if state
            .reduce(
                action.clone(),
                ardia_state::store::now_ms(),
                self.store.ids(),
            )
            .is_err()
        {
            let _ = answer.send(Ok(false));
            return reply;
        }
        let intent = Intent::of(&action, self);
        let Intent::DeleteProfile {
            folder,
            engine_profile,
            shared_engine,
            ..
        } = &intent
        else {
            let _ = answer.send(Ok(false));
            return reply;
        };
        if shared_engine.is_some()
            || !crate::idle_profiles::unloadable(folder)
            || state.profiles.keys().any(|other| {
                other != profile
                    && crate::idle_profiles::same_profile_folder(
                        &state,
                        other,
                        folder,
                        self.engine().as_deref(),
                    )
            })
        {
            let removed = self.commit_profile_deletion(intent);
            let _ = answer.send(Ok(removed));
            return reply;
        }
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            self.refuse_profile_deletion(answer, "Ardia is still starting. Try again shortly.");
            return reply;
        };
        let original = profile.clone();
        let folder = folder.clone();
        let known = *engine_profile;
        let mut closing = Vec::new();
        let mut bindings = Vec::new();
        {
            let mut bridge = self.bridge.lock();
            if bridge
                .profile_waits
                .keys()
                .any(|id| id == profile || id.incognito_original() == *profile)
            {
                self.refuse_profile_deletion(
                    answer,
                    "The profile is still loading. Try again after it opens.",
                );
                return reply;
            }
            bridge
                .profile_deletions
                .insert(profile.clone(), vec![answer]);
            let tabs: Vec<_> = state
                .tabs
                .values()
                .filter(|tab| {
                    tab.profile_id == *profile
                        || (tab.profile_id.is_incognito()
                            && tab.profile_id.incognito_original() == *profile)
                })
                .map(|tab| tab.id.clone())
                .collect();
            for tab in tabs {
                bridge.pending_restores.remove(&tab);
                if let Some(id) = bridge.tabs.by_left(&tab).copied() {
                    bindings.push((tab, id));
                    if bridge.closing_tabs.insert(id) {
                        closing.push(id);
                    }
                }
            }
        }
        let me = self.weak();
        self.spawn(async move {
            let engine_profile = match known {
                Some(id) => Ok(id),
                None => engine.load_profile(&folder).await,
            };
            let Some(app) = me.upgrade() else {
                return;
            };
            let (id, pending) = match engine_profile {
                Ok(id) if Self::deletion_profile_matches(engine.as_ref(), id, &folder) => {
                    app.close_blocker_for_profile(id);
                    (Some(id), engine.delete_profile(id))
                }
                Ok(_) => (
                    None,
                    ardia_engine::Reply::err(ardia_engine::EngineError::failed(
                        "the engine profile does not match the deletion target",
                    )),
                ),
                Err(error) => (None, ardia_engine::Reply::err(error)),
            };
            drop(app);
            let result = pending.await;
            let Some(app) = me.upgrade() else {
                return;
            };
            if matches!(result, Ok(true))
                && let Some(id) = id
            {
                app.release_hidden_of_profile(id);
            }
            let removed = matches!(result, Ok(true)) && app.commit_profile_deletion(intent);
            if !removed {
                for (tab, id) in bindings {
                    let retired = match engine.tab_info(id) {
                        Ok(info) => info.closed,
                        Err(ardia_engine::EngineError::UnknownTab(missing)) => missing == id,
                        Err(_) => false,
                    };
                    if retired && app.engine_tab(&tab) == Some(id) {
                        app.unbind_tab(&tab);
                    }
                }
            }
            ardia_telemetry::counts::count(if removed {
                "profile_data_removed"
            } else {
                "profile_data_left"
            });
            let result = if removed {
                Ok(true)
            } else {
                let problem = match result {
                    Err(problem) => problem.to_string(),
                    Ok(_) => "The profile is still in use. Close its active pages and try again."
                        .to_owned(),
                };
                log::warn!("the profile was kept because deletion failed: {problem}");
                app.profile_deletion_message(&problem);
                Err(problem)
            };
            for id in closing {
                app.bridge.lock().closing_tabs.remove(&id);
            }
            let waiters = app
                .bridge
                .lock()
                .profile_deletions
                .remove(&original)
                .unwrap_or_default();
            app.mark_dirty();
            for answer in waiters {
                let _ = answer.send(result.clone());
            }
        });
        reply
    }

    fn refuse_profile_deletion(&self, answer: oneshot::Sender<DeletionResult>, message: &str) {
        self.profile_deletion_message(message);
        let _ = answer.send(Err(message.to_owned()));
    }

    pub(crate) fn profile_deletion_message(&self, message: &str) {
        self.effect(crate::coordinator::ShellEffect::Message {
            window: Some(ardia_state::WindowId::new(
                ardia_ui::host::SETTINGS_WINDOW_ID,
            )),
            title: "Couldn't delete profile".into(),
            message: format!("Your profile is still available. {message}"),
        });
    }

    fn deletion_profile_matches(
        engine: &dyn BrowserEngine,
        profile: EngineProfileId,
        folder: &str,
    ) -> bool {
        if engine.default_profile().ok() == Some(profile) {
            return false;
        }
        let Ok(info) = engine.profile_info(profile) else {
            return false;
        };
        if info.destroyed || info.off_the_record || info.path.is_empty() {
            return false;
        }
        let Some(actual) = info.path.rsplit(['/', '\\']).find(|part| !part.is_empty()) else {
            return false;
        };
        let native_folder = crate::reconcile::native_profile_folder(engine.backend(), folder);
        if !crate::idle_profiles::same_folder(actual, &native_folder, Some(engine)) {
            return false;
        }
        let Ok(default) = engine
            .default_profile()
            .and_then(|id| engine.profile_info(id))
        else {
            return false;
        };
        match (parent_path(&default.path), parent_path(&info.path)) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a == b
                    || (engine.backend() == ardia_engine::EngineBackend::Windows
                        && a.replace('\\', "/")
                            .eq_ignore_ascii_case(&b.replace('\\', "/")))
            }
            _ => false,
        }
    }

    fn commit_profile_deletion(&self, mut intent: Intent) -> bool {
        let Intent::DeleteProfile {
            profile,
            engine_profile,
            folder,
            ..
        } = &mut intent
        else {
            return false;
        };
        *engine_profile = None;
        let state = self.store.snapshot();
        if !state.profiles.contains_key(profile) {
            return true;
        }
        if crate::reconcile::canonical_profile_folder(&state, profile) != *folder {
            return false;
        }
        let bookmark_engine = state.engine_profile(profile);
        let action = Action::DeleteProfile {
            profile: profile.clone(),
        };
        let Ok(outcome) = self.store.dispatch(action) else {
            return false;
        };
        self.follow_through(intent, &outcome);
        self.forget_deleted_bookmark_engine(&bookmark_engine);
        self.mark_dirty();
        true
    }
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::*;
    use ardia_engine::EngineError;
    use ardia_state::actions::NewTab;
    use ardia_state::windows::WindowKind;

    #[test]
    fn windows_deletion_matches_the_native_directory_for_an_escaped_profile() {
        let engine = ardia_engine::MockBrowserEngine::started()
            .reporting(ardia_engine::EngineBackend::Windows);
        engine.set_profile_root(r"C:\Test\Chromium");
        let work = engine.load_profile("Ardia _57ork").block().unwrap();
        let default = engine.default_profile().unwrap();
        assert!(AppCoordinator::deletion_profile_matches(
            &engine,
            work,
            "Profile Work"
        ));
        assert!(!AppCoordinator::deletion_profile_matches(
            &engine,
            work,
            "Profile other"
        ));
        assert!(!AppCoordinator::deletion_profile_matches(
            &engine, default, "Default"
        ));
    }

    #[test]
    fn partial_retirement_on_refusal_reopens_the_same_rows_before_retry() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = crate::tab_lifecycle::tests::World::new(1);
        let app = &world.app;
        let personal = world.engine_tab(&world.front);
        let window = app.store.snapshot().window_order[0].clone();
        let work = app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let mut work_tabs = Vec::new();
        for name in ["parked", "live"] {
            let tab = app
                .dispatch_action(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        profile: Some(work.clone()),
                        url: Some(format!("https://{name}.synthetic-work.example/")),
                        ..NewTab::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            world.pump();
            work_tabs.push(tab);
        }
        let parked = &work_tabs[0];
        let live = &work_tabs[1];
        let parked_native = world.engine_tab(parked);
        let live_native = world.engine_tab(live);
        let private_window = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: Some(work.clone()),
                url: Some("https://private.synthetic-work.example/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        world.pump();
        let private = app.store.snapshot().windows[&private_window]
            .active_tab()
            .unwrap()
            .clone();
        let private_native = world.engine_tab(&private);
        let before = app.store.snapshot();
        let profile = app.engine_profile(&work).unwrap();
        world.engine.answer_profile_deletion(
            profile,
            Some(Err(EngineError::failed("another owner refused to close"))),
        );
        world.engine.gate().hold(|kind| {
            matches!(
                kind,
                ardia_engine::mock_gate::HeldKind::DeleteProfile { .. }
            )
        });
        let mut refused = app.request_profile_deletion(&work);
        assert_eq!(refused.try_recv().unwrap(), None);
        world.engine.remove_tab_losing_its_events(parked_native);
        app.begin_restore(parked);
        world.engine.close(private_native).unwrap();
        world.pump();
        assert_eq!(app.engine_tab(&private), None);
        assert!(app.store.snapshot().tabs.contains_key(&private));
        assert_eq!(app.engine_tab(parked), Some(parked_native));
        world.engine.gate().stop_holding();
        assert_eq!(world.engine.gate().release_all(), 1);
        app.poll_parked();
        assert!(refused.try_recv().unwrap().unwrap().is_err());
        assert_eq!(app.engine_tab(parked), None);
        assert_eq!(app.engine_tab(live), Some(live_native));
        for tab in [parked, &private] {
            let after = app.store.snapshot();
            assert_eq!(after.tabs[tab].url, before.tabs[tab].url);
            assert_eq!(after.tabs[tab].page, before.tabs[tab].page);
            assert!(!app.bridge.lock().pending_restores.contains_key(tab));
        }
        assert!(!app.bridge.lock().closing_tabs.contains(&parked_native));
        assert!(!app.bridge.lock().closing_tabs.contains(&live_native));
        assert_eq!(app.resolve_profile(&work), Some(profile));
        app.dispatch_action(Action::ActivateTab {
            tab: parked.clone(),
        })
        .unwrap();
        world.pump();
        let reopened = world.engine_tab(parked);
        assert_ne!(reopened, parked_native);
        assert_ne!(world.engine_tab(&private), private_native);
        assert_eq!(app.engine_tab(live), Some(live_native));
        assert_eq!(
            world.engine.tab_info(reopened).unwrap().url,
            before.tabs[parked].url
        );
        world.engine.answer_profile_deletion(profile, None);
        let mut retry = app.request_profile_deletion(&work);
        world.pump();
        assert_eq!(retry.try_recv().unwrap(), Some(Ok(true)));
        assert!(!app.store.snapshot().profiles.contains_key(&work));
        assert!(app.store.snapshot().tabs.contains_key(&world.front));
        assert!(!world.engine.tab_info(personal).unwrap().closed);
    }

    #[test]
    fn profile_deletion_keeps_retryable_state_until_ack_and_preserves_other_profiles() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let world = crate::tab_lifecycle::tests::World::new(1);
        let app = &world.app;
        let personal = world.engine_tab(&world.front);
        let default_engine = world.engine.default_profile().unwrap();
        let window = app.store.snapshot().window_order[0].clone();
        let work = app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let office = app
            .dispatch_action(Action::CreateProfile {
                name: "Office".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let work_tab = app
            .dispatch_action(Action::NewTab {
                window,
                tab: NewTab {
                    profile: Some(work.clone()),
                    url: Some("https://synthetic-work.example/".into()),
                    ..NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        world.pump();
        let native = app.engine_profile(&work).unwrap();
        assert_ne!(native, default_engine);
        let private_window = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: Some(work.clone()),
                url: Some("https://private-work.example/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        world.pump();
        let private = app.store.snapshot().windows[&private_window]
            .profile_id
            .clone();
        let private_engine = app.engine_profile(&private).unwrap();

        world.engine.answer_profile_deletion(
            native,
            Some(Err(EngineError::failed("a foreign owner is busy"))),
        );
        let mut failed = app.request_profile_deletion(&work);
        assert!(failed.try_recv().unwrap().unwrap().is_err());
        assert!(app.store.snapshot().profiles.contains_key(&work));
        assert_eq!(app.resolve_profile(&work), Some(native));
        assert!(app.engine_tab(&work_tab).is_some());
        assert!(app.take_effects().iter().any(|effect| matches!(effect, crate::coordinator::ShellEffect::Message { title, .. } if title == "Couldn't delete profile")));
        assert!(!world.engine.profile_info(native).unwrap().destroyed);

        world.engine.answer_profile_deletion(native, None);
        world.engine.gate().hold(|kind| {
            matches!(
                kind,
                ardia_engine::mock_gate::HeldKind::DeleteProfile { .. }
            )
        });
        let mut first = app.request_profile_deletion(&work);
        let mut duplicate = app.request_profile_deletion(&work);
        assert_eq!(world.engine.gate().held().len(), 1);
        assert_eq!(first.try_recv().unwrap(), None);
        assert!(app.store.snapshot().profiles.contains_key(&work));
        assert_eq!(app.resolve_profile(&work), None);
        assert_eq!(app.resolve_profile(&private), None);
        let mut other = app.request_profile_deletion(&office);
        assert!(other.try_recv().unwrap().unwrap().is_err());
        assert!(app.store.snapshot().profiles.contains_key(&office));
        assert!(
            app.dispatch_action(Action::ShareProfileData {
                profile: office.clone(),
                with: work.clone()
            })
            .is_err()
        );
        world.pump();
        assert!(app.store.snapshot().profiles.contains_key(&work));
        assert!(app.store.snapshot().tabs.contains_key(&work_tab));
        assert!(!world.engine.tab_info(personal).unwrap().closed);
        assert!(world.engine.profile_info(private_engine).is_err());

        world.engine.gate().stop_holding();
        assert_eq!(world.engine.gate().release_all(), 1);
        app.poll_parked();
        world.pump();
        assert_eq!(first.try_recv().unwrap(), Some(Ok(true)));
        assert_eq!(duplicate.try_recv().unwrap(), Some(Ok(true)));
        assert!(!app.store.snapshot().profiles.contains_key(&work));
        assert!(app.store.snapshot().profiles.contains_key(&office));
        assert!(!world.engine.tab_info(personal).unwrap().closed);
        assert!(!world.engine.profile_info(default_engine).unwrap().destroyed);
    }
}
