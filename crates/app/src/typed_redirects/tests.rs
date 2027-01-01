use super::*;
use crate::coordinator::tests::unstarted_app_with;

const SOURCE: &str = "https://typed.example/";
const TARGET: &str = "https://landing.example/#/one";
const OTHER: &str = "https://landing.example/#/two";
const ICON: &str = "https://landing.example/icon.png";

#[derive(Clone, Copy, Debug)]
enum Step {
    DeleteSource,
    DeleteTarget,
    Clear,
    Redirect,
    Title,
    Icon,
}

fn walk(change: Step) {
    let _scope = crate::control_scope::ControlScope::isolated();
    let (app, _engine) = unstarted_app_with("redirect", Default::default());
    let profile = ProfileId::default_profile();
    let tab = TabId::new("watching");
    let visit = |profile: &ProfileId, target: &str| Action::RecordTypedRedirect {
        profile: profile.clone(),
        url: SOURCE.into(),
        target_url: target.into(),
        title: String::new(),
        favicon: None,
        counts_visit: true,
    };
    let clear = || Action::ClearHistory {
        profile: profile.clone(),
        since: None,
        until: Millis::MAX,
    };
    let dispatch = |action| app.store().dispatch_at(action, 10).unwrap();
    let work = ProfileId::new("work");
    dispatch(visit(&work, TARGET));
    let before = app.store().snapshot();
    let steps = [change, Step::Title, Step::Icon];
    for mut pick in 0..steps.len().pow(4) {
        let trace: [_; 4] = std::array::from_fn(|_| {
            let step = steps[pick % steps.len()];
            pick /= steps.len();
            step
        });
        dispatch(clear());
        dispatch(visit(&profile, TARGET));
        app.bridge.lock().typed_redirects.landings.insert(
            tab.clone(),
            Landing {
                url: SOURCE.into(),
                target_url: TARGET.into(),
                profile: profile.clone(),
                until: Millis::MAX,
            },
        );
        let mut target = Some(TARGET);
        let mut title = "";
        let mut icon = None;
        for step in trace {
            match step {
                Step::DeleteSource | Step::DeleteTarget => {
                    let url = if matches!(step, Step::DeleteSource) {
                        SOURCE
                    } else {
                        TARGET
                    };
                    dispatch(Action::RemoveHistory {
                        profile: profile.clone(),
                        url: url.into(),
                    });
                    target = None;
                }
                Step::Clear => {
                    dispatch(clear());
                    target = None;
                }
                Step::Redirect => {
                    dispatch(visit(&profile, OTHER));
                    target = Some(OTHER);
                    title = "";
                    icon = None;
                }
                Step::Title => {
                    app.typed_landing_seen(&tab, "Inbox", None);
                    if target == Some(TARGET) {
                        title = "Inbox";
                    }
                }
                Step::Icon => {
                    app.typed_landing_seen(&tab, "", Some(ICON));
                    if target == Some(TARGET) {
                        icon = Some(ICON);
                    }
                }
            }
            let state = app.store().snapshot();
            assert_eq!(
                state.suggestion_redirects(&work),
                before.suggestion_redirects(&work),
                "{trace:?}"
            );
            let rows = state.suggestion_redirects(&profile);
            assert_eq!(rows.len(), usize::from(target.is_some()), "{trace:?}");
            if let Some(row) = rows.first() {
                assert_eq!(Some(row.target_url.as_str()), target, "{trace:?}");
                assert_eq!(
                    (row.title.as_str(), row.favicon.as_deref()),
                    (title, icon),
                    "{trace:?}"
                );
                assert_eq!(row.last_visit, 10, "{trace:?}");
            }
        }
    }
}

#[test]
fn landing_metadata_cannot_restore_a_deleted_redirect() {
    for change in [Step::DeleteSource, Step::DeleteTarget, Step::Clear] {
        walk(change);
    }
}

#[test]
fn landing_metadata_cannot_replace_a_newer_redirect() {
    walk(Step::Redirect);
}
