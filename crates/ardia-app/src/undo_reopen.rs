use ardia_state::actions::{Action, Reopened};
use ardia_state::tabs::is_new_tab_url;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, EntryId, WindowId};
use ardia_ui::primitives::text_editing::{FieldEditState, focused_field};

use crate::coordinator::AppCoordinator;

pub fn front_window_edits_text(state: &BrowserState, field_is_idle: bool) -> bool {
    let Some(front) = state
        .focus_order
        .first()
        .and_then(|id| state.window(id.as_str()))
    else {
        return false;
    };
    if !front.kind.has_tabs() {
        return true;
    }
    let tab = state.active_tab(front.id.as_str());
    let idle_new_tab_box = field_is_idle && tab.is_some_and(|t| is_new_tab_url(&t.url));
    tab.is_some_and(|t| t.live.find.open) || (front.chrome.command_bar.open && !idle_new_tab_box)
}

fn focused_field_is_idle(has_step: fn(&FieldEditState) -> bool) -> bool {
    focused_field().is_some_and(|field| !field.has_text && !has_step(&field))
}

pub fn history_key_acts_on_tabs(
    state: &BrowserState,
    page_edits_text: bool,
    field_is_idle: bool,
    has_step: bool,
) -> bool {
    state.settings.undo_reopens_closed_tab
        && has_step
        && !page_edits_text
        && !front_window_edits_text(state, field_is_idle)
        && crate::menu_bridge::focused_window(state).is_some()
}

pub struct UndoneClose {
    reopened: Reopened,
    window: Option<WindowId>,
    newest_closed: Option<EntryId>,
    closing: bool,
}

fn newest_closed_id(state: &BrowserState, window: Option<&WindowId>) -> Option<EntryId> {
    state.newest_closed(window).map(|entry| entry.id().clone())
}

fn close_again(state: &BrowserState, reopened: &Reopened) -> Option<Action> {
    match reopened {
        Reopened::Tab(tab) => {
            let window = &state.tabs.get(tab)?.window_id;
            if state.window(window.as_str())?.kind == WindowKind::LittleArdia {
                return Some(Action::CloseWindow {
                    window: window.clone(),
                });
            }
            Some(Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: !crate::close_warnings::leaves_empty_window(state, tab),
            })
        }
        Reopened::Window(window) => {
            state.window(window.as_str())?;
            Some(Action::CloseWindow {
                window: window.clone(),
            })
        }
        Reopened::Group(group) => {
            state.groups.get(group)?;
            Some(Action::CloseGroup {
                group: group.clone(),
            })
        }
    }
}

fn next_redo(state: &BrowserState, undone: &[UndoneClose]) -> Option<Action> {
    let last = undone.last()?;
    if newest_closed_id(state, last.window.as_ref()) != last.newest_closed {
        return None;
    }
    close_again(state, &last.reopened)
}

fn settle_closed(state: &BrowserState, undone: &mut Vec<UndoneClose>) -> bool {
    let landed = undone
        .last()
        .is_some_and(|last| last.closing && close_again(state, &last.reopened).is_none());
    if landed {
        undone.pop();
        if let Some(next) = undone.last_mut() {
            next.newest_closed = newest_closed_id(state, next.window.as_ref());
        }
    }
    landed
}

#[cfg(target_os = "macos")]
pub fn key_responder_edits_text() -> bool {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send, sel};

    unsafe {
        let app: Option<Retained<AnyObject>> = msg_send![class!(NSApplication), sharedApplication];
        let Some(app) = app else {
            return false;
        };
        let window: Option<Retained<AnyObject>> = msg_send![&*app, keyWindow];
        let Some(window) = window else {
            return false;
        };
        let responder: Option<Retained<AnyObject>> = msg_send![&*window, firstResponder];
        let Some(responder) = responder else {
            return false;
        };
        let is_text: Bool = msg_send![&*responder, isKindOfClass: class!(NSText)];
        if is_text.as_bool() {
            return true;
        }
        let answers: Bool = msg_send![&*responder, respondsToSelector: sel!(textInputType)];
        if !answers.as_bool() {
            return false;
        }
        let kind: i32 = msg_send![&*responder, textInputType];
        kind != 0
    }
}

#[cfg(not(target_os = "macos"))]
pub fn key_responder_edits_text() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn send_to_responder(action: objc2::runtime::Sel) {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    unsafe {
        let app: Option<Retained<AnyObject>> = msg_send![class!(NSApplication), sharedApplication];
        if let Some(app) = app {
            let nothing: *const AnyObject = std::ptr::null();
            let _: Bool = msg_send![&*app, sendAction: action, to: nothing, from: nothing];
        }
    }
}

#[cfg(target_os = "macos")]
pub fn forward_undo() {
    send_to_responder(objc2::sel!(undo:));
}

#[cfg(target_os = "macos")]
pub fn forward_redo() {
    send_to_responder(objc2::sel!(redo:));
}

#[cfg(not(target_os = "macos"))]
pub fn forward_undo() {}

#[cfg(not(target_os = "macos"))]
pub fn forward_redo() {}

impl AppCoordinator {
    pub(crate) fn settle_undone_closes(&self) {
        let mut undone = self.undone_closes.lock();
        if undone.last().is_some_and(|last| last.closing)
            && settle_closed(&self.store().snapshot(), &mut undone)
        {
            ardia_telemetry::counts::count("redo_key_recloses");
        }
    }

    pub fn undo_or_reopen_closed_tab(&self) {
        let state = self.store().snapshot();
        let can_reopen = self.command_enabled("reopenClosedTab", None);
        let idle = focused_field_is_idle(|field| field.can_undo);
        if !history_key_acts_on_tabs(&state, key_responder_edits_text(), idle, can_reopen) {
            forward_undo();
            return;
        }
        let window = crate::menu_bridge::focused_window(&state);
        let redo_still_valid = next_redo(&state, &self.undone_closes.lock()).is_some();
        match self.dispatch_action(Action::ReopenClosed {
            window: window.clone(),
        }) {
            Ok(outcome) => {
                let Some(reopened) = outcome.reopened else {
                    return;
                };
                let newest_closed = newest_closed_id(&self.store().snapshot(), window.as_ref());
                let mut undone = self.undone_closes.lock();
                if !redo_still_valid {
                    undone.clear();
                }
                undone.push(UndoneClose {
                    reopened,
                    window,
                    newest_closed,
                    closing: false,
                });
                ardia_telemetry::counts::count("undo_key_reopens");
            }
            Err(problem) => log::debug!("undo found no closed tab to reopen: {problem}"),
        }
    }

    pub fn redo_or_close_reopened_tab(&self) {
        let state = self.store().snapshot();
        let redo = next_redo(&state, &self.undone_closes.lock());
        let idle = focused_field_is_idle(|field| field.can_redo);
        let acts =
            history_key_acts_on_tabs(&state, key_responder_edits_text(), idle, redo.is_some());
        let Some(redo) = redo.filter(|_| acts) else {
            forward_redo();
            return;
        };
        self.mark_redo_closing(true);
        match self.dispatch_action(redo) {
            Ok(_) => self.settle_undone_closes(),
            Err(problem) => {
                self.mark_redo_closing(false);
                log::debug!("redo couldn't close the reopened tab: {problem}");
            }
        }
    }

    fn mark_redo_closing(&self, closing: bool) {
        if let Some(last) = self.undone_closes.lock().last_mut() {
            last.closing = closing;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::actions::NewTab;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::settings::SettingsPatch;

    fn act(state: &mut BrowserState, ids: &IdGen, action: Action) {
        state.apply(action, 2, ids).expect("action");
    }

    fn browser() -> (BrowserState, IdGen) {
        let ids = IdGen::with_launch("undo");
        let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1);
        act(
            &mut state,
            &ids,
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example".into()),
                frame: None,
            },
        );
        (state, ids)
    }

    #[test]
    fn undo_reopens_a_tab_only_when_asked_and_nothing_edits_text() {
        let (mut state, ids) = browser();
        assert!(!history_key_acts_on_tabs(&state, false, false, true));
        act(
            &mut state,
            &ids,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set("undoReopensClosedTab", true),
                from_sync: false,
            },
        );
        assert!(history_key_acts_on_tabs(&state, false, false, true));
        assert!(!history_key_acts_on_tabs(&state, true, false, true));
        assert!(!history_key_acts_on_tabs(&state, false, false, false));
        let window = state.window_order[0].clone();
        act(
            &mut state,
            &ids,
            Action::SetCommandBar {
                window,
                state: ardia_state::windows::CommandBarState {
                    open: true,
                    ..Default::default()
                },
            },
        );
        assert!(!history_key_acts_on_tabs(&state, false, false, true));
        assert!(!history_key_acts_on_tabs(&state, false, true, true));
        let window = state.window_order[0].clone();
        act(
            &mut state,
            &ids,
            Action::NewTab {
                window: window.clone(),
                tab: NewTab::default(),
            },
        );
        act(
            &mut state,
            &ids,
            Action::SetCommandBar {
                window,
                state: ardia_state::windows::CommandBarState {
                    open: true,
                    ..Default::default()
                },
            },
        );
        assert!(history_key_acts_on_tabs(&state, false, true, true));
        assert!(!history_key_acts_on_tabs(&state, false, false, true));
    }

    #[test]
    fn redo_closes_what_undo_reopened_until_something_else_is_closed() {
        let (mut state, ids) = browser();
        let window = state.window_order[0].clone();
        let open = |state: &mut BrowserState, url: &str| {
            state
                .apply(
                    Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some(url.into()),
                            ..NewTab::default()
                        },
                    },
                    2,
                    &ids,
                )
                .expect("tab")
                .tab
                .expect("id")
        };
        let close = |state: &mut BrowserState, tab| {
            act(
                state,
                &ids,
                Action::CloseTabs {
                    tabs: vec![tab],
                    last_closes_window: false,
                },
            );
        };
        let first = open(&mut state, "https://b.example");
        let second = open(&mut state, "https://c.example");
        close(&mut state, first);
        let reopened = state
            .apply(
                Action::ReopenClosed {
                    window: Some(window.clone()),
                },
                2,
                &ids,
            )
            .expect("reopen")
            .reopened
            .expect("what came back");
        let Reopened::Tab(back) = reopened.clone() else {
            panic!("reopened {reopened:?}");
        };
        let undone = [UndoneClose {
            reopened,
            window: Some(window.clone()),
            newest_closed: newest_closed_id(&state, Some(&window)),
            closing: false,
        }];
        assert!(matches!(
            next_redo(&state, &undone),
            Some(Action::CloseTabs { tabs, .. }) if tabs == [back]
        ));
        close(&mut state, second);
        assert!(next_redo(&state, &undone).is_none());
    }

    #[test]
    fn a_redo_is_spent_only_once_its_close_lands() {
        let (mut state, ids) = browser();
        let window = state.window_order[0].clone();
        for url in ["https://b.example", "https://c.example"] {
            let tab = state
                .apply(
                    Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some(url.into()),
                            ..NewTab::default()
                        },
                    },
                    2,
                    &ids,
                )
                .expect("tab")
                .tab
                .expect("id");
            act(
                &mut state,
                &ids,
                Action::CloseTabs {
                    tabs: vec![tab],
                    last_closes_window: false,
                },
            );
        }
        let mut undone = Vec::new();
        for _ in 0..2 {
            let reopened = state
                .apply(
                    Action::ReopenClosed {
                        window: Some(window.clone()),
                    },
                    2,
                    &ids,
                )
                .expect("reopen")
                .reopened
                .expect("what came back");
            undone.push(UndoneClose {
                reopened,
                window: Some(window.clone()),
                newest_closed: newest_closed_id(&state, Some(&window)),
                closing: false,
            });
        }
        let close = next_redo(&state, &undone).expect("redo");
        undone[1].closing = true;
        assert!(!settle_closed(&state, &mut undone));
        assert!(next_redo(&state, &undone).is_some());
        act(&mut state, &ids, close);
        assert!(settle_closed(&state, &mut undone));
        assert_eq!(undone.len(), 1);
        assert!(next_redo(&state, &undone).is_some());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_undo_item_runs_through_ardia_when_it_reopens_tabs() {
        use ardia_engine::macos::menu::{MenuContext, MenuItem};
        fn find(items: &[MenuItem]) -> Option<&MenuItem> {
            items.iter().find_map(|item| match item {
                MenuItem::Command(c) if c.command == "undo" => Some(item),
                MenuItem::Standard(s) if s.action == "undo:" => Some(item),
                MenuItem::Submenu(menu) => find(&menu.items),
                _ => None,
            })
        }
        let mut bar = crate::menu_bridge::native::menu_bar(&MenuContext {
            app_name: "Ardia".into(),
            ..MenuContext::default()
        });
        let undo = |bar: &ardia_engine::macos::menu::MenuBar| {
            bar.menus.iter().find_map(|m| find(&m.items)).cloned()
        };
        assert!(matches!(undo(&bar), Some(MenuItem::Standard(_))));
        crate::menu_bridge::native::route_undo(&mut bar);
        match undo(&bar) {
            Some(MenuItem::Command(command)) => {
                assert_eq!(command.title, "Undo");
                assert!(command.shortcut.is_some());
            }
            other => panic!("undo stayed {other:?}"),
        }
        fn redo(items: &[MenuItem]) -> bool {
            items.iter().any(|item| match item {
                MenuItem::Command(c) => c.command == "redo" && c.shortcut.is_some(),
                MenuItem::Submenu(menu) => redo(&menu.items),
                _ => false,
            })
        }
        assert!(bar.menus.iter().any(|m| redo(&m.items)));
    }
}
