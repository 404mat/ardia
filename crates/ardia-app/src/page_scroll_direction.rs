use ardia_engine::EngineTabId;

use crate::coordinator::AppCoordinator;

pub const HANDLER: &str = "scrollDirection";

pub fn payload(on: bool) -> &'static str {
    if on { "true" } else { "false" }
}

pub fn tells_every_page(told: Option<bool>, wanted: bool) -> bool {
    told.unwrap_or(false) != wanted
}

impl AppCoordinator {
    pub(crate) fn tell_page_scroll_direction(&self, tab: EngineTabId) {
        if !self
            .store()
            .snapshot()
            .settings
            .hide_toolbar_while_scrolling
        {
            return;
        }
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.call_page(tab, HANDLER, payload(true))
        {
            log::debug!("{tab} didn't take the scroll direction switch: {problem}");
        }
    }

    pub(crate) fn sync_page_scroll_direction(&self) {
        let wanted = self
            .store()
            .snapshot()
            .settings
            .hide_toolbar_while_scrolling;
        let tabs: Vec<EngineTabId> = {
            let mut bridge = self.bridge.lock();
            let told = bridge.page_scroll_direction.replace(wanted);
            if !tells_every_page(told, wanted) {
                return;
            }
            bridge.tabs.iter().map(|(_, tab)| *tab).collect()
        };
        let Some(engine) = self.engine() else {
            return;
        };
        for tab in tabs {
            if let Err(problem) = engine.call_page(tab, HANDLER, payload(wanted)) {
                log::debug!("{tab} didn't take the scroll direction switch: {problem}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ardia_engine::{EngineEvent, PageMessage};
    use ardia_state::actions::Action;
    use ardia_state::settings::SettingsPatch;

    use super::*;
    use crate::tab_lifecycle::tests::World;

    fn switches(world: &World, tab: EngineTabId) -> Vec<String> {
        world
            .engine
            .page_calls(tab)
            .into_iter()
            .filter(|(kind, _, _)| kind == HANDLER)
            .map(|(_, _, json)| json)
            .collect()
    }

    fn hello(world: &World, tab: EngineTabId, main_frame: bool) {
        world.engine.emit(EngineEvent::PageMessage {
            tab,
            message: PageMessage {
                kind: "hello".into(),
                json: "{\"top\":true}".into(),
                frame_id: if main_frame {
                    String::new()
                } else {
                    "child".into()
                },
                main_frame,
                origin: None,
            },
        });
        world.pump();
    }

    fn hide_toolbar(world: &World, on: bool) {
        world.app.dispatch_quietly(Action::UpdateSettings {
            patch: SettingsPatch::new().set("hideToolbarWhileScrolling", on),
            from_sync: false,
        });
        world.pump();
    }

    #[test]
    fn pages_track_scroll_direction_only_while_the_toolbar_hides_on_scroll() {
        let world = World::new(2);
        let front = world.engine_tab(&world.front);
        let hidden = world.engine_tab(&world.hidden[0]);
        hello(&world, front, true);
        assert!(switches(&world, front).is_empty());

        hide_toolbar(&world, true);
        assert_eq!(switches(&world, front), ["true"]);
        assert_eq!(switches(&world, hidden), ["true"]);

        hello(&world, front, true);
        hello(&world, front, false);
        assert_eq!(switches(&world, front), ["true", "true"]);

        hide_toolbar(&world, false);
        assert_eq!(switches(&world, front), ["true", "true", "false"]);
        assert_eq!(switches(&world, hidden), ["true", "false"]);

        hello(&world, hidden, true);
        world.app.sync_page_scroll_direction();
        assert_eq!(switches(&world, hidden), ["true", "false"]);
    }

    #[test]
    fn only_a_change_from_what_the_pages_were_told_reaches_every_page() {
        assert!(!tells_every_page(None, false));
        assert!(tells_every_page(None, true));
        assert!(!tells_every_page(Some(true), true));
        assert!(tells_every_page(Some(true), false));
        assert!(!tells_every_page(Some(false), false));
        assert_eq!(payload(true), "true");
        assert_eq!(payload(false), "false");
    }
}
