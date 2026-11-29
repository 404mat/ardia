use ardia_state::air_traffic::{LinkSource, OpenAs};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, GroupId, ProfileId, WindowId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkPlan {
    NewTab {
        window: WindowId,
        profile: ProfileId,
        group: Option<GroupId>,
    },
    NewWindow {
        kind: WindowKind,
        profile: ProfileId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Batch {
    pub index: usize,
    pub len: usize,
}

impl Batch {
    pub const SINGLE: Batch = Batch { index: 0, len: 1 };
}

pub fn plan_link(state: &BrowserState, url: &str, source: &LinkSource, batch: Batch) -> LinkPlan {
    let mut decision = state.route_link(url, source);
    if decision.by.is_none()
        && decision.open == OpenAs::LittleArdia
        && (batch.len != 1 || !ardia_state::engines::is_web_page_url(url))
    {
        decision.open = OpenAs::Tab;
    }
    match decision.by {
        Some(ardia_state::air_traffic::RoutedBy::Rule(_)) => {
            ardia_telemetry::counts::count("air_traffic_rule_links")
        }
        Some(ardia_state::air_traffic::RoutedBy::Fallback) => {
            ardia_telemetry::counts::count("air_traffic_fallback_links")
        }
        None => {}
    }
    let setting_on = state.settings.open_links_in_little_ardia;
    ardia_telemetry::counts::count(match (decision.open == OpenAs::LittleArdia, setting_on) {
        (true, true) => "external_links_little_setting_on",
        (true, false) => "external_links_little_setting_off",
        (false, true) => "external_links_tab_setting_on",
        (false, false) => "external_links_tab_setting_off",
    });
    let profile = decision.profile_id;
    match decision.open {
        OpenAs::Window => LinkPlan::NewWindow {
            kind: WindowKind::Main,
            profile,
        },
        OpenAs::LittleArdia => LinkPlan::NewWindow {
            kind: WindowKind::LittleArdia,
            profile,
        },
        OpenAs::Tab => {
            let group = decision.group_key.as_deref().and_then(|key| {
                state
                    .groups
                    .values()
                    .find(|group| group.profile_id == profile && group.pin_key() == key)
                    .filter(|group| {
                        state
                            .windows
                            .get(&group.window_id)
                            .is_some_and(|window| window.kind == WindowKind::Main)
                    })
            });
            if let Some(group) = group {
                return LinkPlan::NewTab {
                    window: group.window_id.clone(),
                    profile,
                    group: Some(group.id.clone()),
                };
            }
            match state.main_window_for(Some(&profile)) {
                Some(window) => LinkPlan::NewTab {
                    window: window.clone(),
                    profile,
                    group: None,
                },
                None => LinkPlan::NewWindow {
                    kind: WindowKind::Main,
                    profile,
                },
            }
        }
    }
}

pub fn runs_javascript(url: &str) -> bool {
    let trimmed = url.trim_start_matches(|c: char| c.is_whitespace() || c.is_control());
    let scheme: String = trimmed
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .take(11)
        .collect();
    scheme.eq_ignore_ascii_case("javascript:")
}

pub fn app_link_index(
    state: &BrowserState,
    window: &WindowId,
    profile: &ProfileId,
    batch_index: usize,
) -> Option<usize> {
    if !state.settings.app_links_first {
        return None;
    }
    let w = state.window(window.as_str())?;
    let first = w
        .tab_ids
        .iter()
        .position(|id| {
            state
                .tab(id.as_str())
                .is_some_and(|t| t.profile_id == *profile)
                && !state.in_pinned_container(id.as_str())
        })
        .unwrap_or(w.tab_ids.len());
    Some((first + batch_index).min(w.tab_ids.len()))
}

pub fn is_openable(url: &str) -> bool {
    let url = url.trim();
    !url.is_empty() && url.len() <= 32 * 1024 && !url.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::actions::Action;
    use ardia_state::air_traffic::AirTrafficConfig;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use serde_json::json;

    fn state() -> BrowserState {
        BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1)
    }

    fn links_in_main_window(state: &mut BrowserState) {
        act(
            state,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("openLinksInLittleArdia", false),
                from_sync: false,
            },
        );
    }

    fn act(state: &mut BrowserState, action: Action) -> ardia_state::Outcome {
        state
            .apply(action, 2, &IdGen::with_launch("links"))
            .unwrap()
    }

    #[test]
    fn links_land_in_the_last_main_window_or_a_new_one() {
        let mut s = state();
        assert!(
            matches!(
                plan_link(
                    &s,
                    "https://a.example",
                    &LinkSource::default(),
                    Batch::SINGLE
                ),
                LinkPlan::NewWindow {
                    kind: WindowKind::LittleArdia,
                    ..
                }
            ),
            "links from other apps open in Little Ardia by default"
        );
        links_in_main_window(&mut s);
        assert_eq!(
            plan_link(
                &s,
                "https://a.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewWindow {
                kind: WindowKind::Main,
                profile: ProfileId::default_profile()
            }
        );
        let window = act(
            &mut s,
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            },
        )
        .window
        .unwrap();
        assert_eq!(
            plan_link(
                &s,
                "https://a.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewTab {
                window,
                profile: ProfileId::default_profile(),
                group: None
            }
        );
    }

    #[test]
    fn air_traffic_rules_send_sites_to_little_ardia() {
        let mut s = state();
        let config = AirTrafficConfig::from_value(&json!({
            "version": 2,
            "rules": [{
                "id": "r1",
                "enabled": true,
                "from": null,
                "when": {"kind": "site", "host": "news.example"},
                "open": "littleArdia",
                "profileId": null
            }]
        }));
        assert_eq!(config.rules.len(), 1);
        act(&mut s, Action::SetAirTraffic { config });
        assert!(matches!(
            plan_link(
                &s,
                "https://news.example/today",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewWindow {
                kind: WindowKind::LittleArdia,
                ..
            }
        ));
        links_in_main_window(&mut s);
        assert!(
            matches!(
                plan_link(
                    &s,
                    "https://news.example/today",
                    &LinkSource::default(),
                    Batch::SINGLE
                ),
                LinkPlan::NewWindow {
                    kind: WindowKind::LittleArdia,
                    ..
                }
            ),
            "a rule beats the setting"
        );
        assert!(matches!(
            plan_link(
                &s,
                "https://other.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewWindow {
                kind: WindowKind::Main,
                ..
            }
        ));
        assert!(
            is_openable(" https://x\n") && !is_openable(" ") && !is_openable("https://x\u{7}y")
        );
    }

    #[test]
    fn javascript_links_are_spotted_through_case_and_spaces() {
        assert!(runs_javascript("javascript:alert(1)"));
        assert!(runs_javascript("  JavaScript:void 0"));
        assert!(!runs_javascript("https://javascript.info"));
        assert!(!runs_javascript("java"));
        assert!(runs_javascript("java\tscript:alert(1)"));
        assert!(runs_javascript("\u{1}j\na\rvascript:alert(1)"));
        assert!(!runs_javascript("java script:alert(1)"));
    }

    #[test]
    fn app_links_land_first_among_regular_tabs_when_asked() {
        let mut s = state();
        let window = act(
            &mut s,
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example".into()),
                frame: None,
            },
        )
        .window
        .unwrap();
        let profile = ProfileId::default_profile();
        assert_eq!(app_link_index(&s, &window, &profile, 0), None);
        act(
            &mut s,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("appLinksFirst", true),
                from_sync: false,
            },
        );
        let first = s
            .window(window.as_str())
            .unwrap()
            .tab_ids
            .iter()
            .position(|t| !s.in_pinned_container(t.as_str()))
            .unwrap();
        assert_eq!(app_link_index(&s, &window, &profile, 0), Some(first));
        assert_eq!(app_link_index(&s, &window, &profile, 1), Some(first + 1));
    }

    mod incoming {
        use crate::coordinator::{AppCoordinator, CoordinatorConfig};
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::BrowserStore;
        use ardia_state::actions::Action;
        use ardia_state::settings::SettingsPatch;
        use ardia_state::windows::WindowKind;
        use std::sync::Arc;

        fn app(patch: SettingsPatch) -> Arc<AppCoordinator> {
            let store = Arc::new(BrowserStore::in_memory(
                ardia_state::BrowserState::from_session(
                    ardia_state::persistence::session::SessionData::fresh(
                        ardia_state::persistence::session::LoadOptions::default(),
                    ),
                    1_795_000_000_000,
                ),
                ardia_state::ids::IdGen::with_launch("incoming"),
            ));
            let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
            let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
            app.start();
            settle(&app);
            app.dispatch_action(Action::UpdateSettings {
                patch,
                from_sync: false,
            })
            .unwrap();
            settle(&app);
            app.take_effects();
            app
        }

        fn settle(app: &AppCoordinator) {
            for _ in 0..12 {
                app.poll_parked();
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        }

        fn urls(app: &AppCoordinator) -> Vec<String> {
            let state = app.store().snapshot();
            state
                .window_order
                .iter()
                .filter(|w| state.windows[*w].kind == WindowKind::Main)
                .flat_map(|w| state.windows[w].tab_ids.clone())
                .map(|t| state.tabs[&t].url.clone())
                .collect()
        }

        fn little_windows(app: &AppCoordinator) -> usize {
            app.store()
                .snapshot()
                .windows
                .values()
                .filter(|w| w.kind == WindowKind::LittleArdia)
                .count()
        }

        fn tabs_in_main_windows() -> SettingsPatch {
            SettingsPatch::new().set("openLinksInLittleArdia", false)
        }

        #[test]
        fn a_queued_batch_keeps_its_order_when_app_links_go_first() {
            let app = app(tabs_in_main_windows().set("appLinksFirst", true));
            app.queue_urls(["https://first.test/".to_owned()]);
            settle(&app);
            app.queue_urls(
                ["https://a.test/", "https://b.test/", "https://c.test/"].map(str::to_owned),
            );
            settle(&app);
            let all = urls(&app);
            let at = all.iter().position(|u| u == "https://a.test/").unwrap();
            assert_eq!(
                all[at..at + 3],
                ["https://a.test/", "https://b.test/", "https://c.test/"],
                "{all:?}"
            );
        }

        #[test]
        fn little_ardia_takes_only_a_single_web_link() {
            let app = app(SettingsPatch::new().set("openLinksInLittleArdia", true));
            app.queue_urls(["https://one.test/", "https://two.test/"].map(str::to_owned));
            settle(&app);
            assert_eq!(little_windows(&app), 0, "a batch of two opens as tabs");
            let all = urls(&app);
            let at = all.iter().position(|u| u == "https://one.test/").unwrap();
            assert_eq!(all[at + 1], "https://two.test/");
            app.open_url("ardia://history");
            settle(&app);
            assert_eq!(little_windows(&app), 0, "an app page opens as a tab");
            app.open_url("https://single.test/");
            settle(&app);
            assert_eq!(little_windows(&app), 1);
        }
    }
}
