use ardia_state::actions::Action;
use ardia_state::model::TabPin;
use gpui::TestAppContext;

use super::support::Browser;

fn send(browser: &Browser, cx: &mut TestAppContext, msg: crate::msg::Msg) {
    browser
        .handle
        .update(cx, |view, window, cx| view.handle(msg, window, cx))
        .expect("open");
    cx.run_until_parked();
}

fn toasts(browser: &Browser) -> Vec<ardia_state::windows::Toast> {
    browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .chrome
        .toasts
        .iter()
        .cloned()
        .collect()
}

#[gpui::test]
fn closing_a_closed_pinned_row_removes_it_with_an_undo_toast(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let keep = browser.active();
    let row = browser.new_tab(cx, "https://row.example/");
    browser.act(
        cx,
        Action::SetPin {
            tab: row.clone(),
            pin: Some(TabPin::Row),
        },
    );
    browser.act(cx, Action::ActivateTab { tab: keep });
    send(&browser, cx, crate::msg::Msg::PressTabClose(row.clone()));
    assert!(
        browser.state().tab(row.as_str()).is_some(),
        "the first press unloads it"
    );
    assert!(toasts(&browser).is_empty());
    send(&browser, cx, crate::msg::Msg::PressTabClose(row.clone()));
    assert!(browser.state().tab(row.as_str()).is_none());
    let shown = toasts(&browser);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].message, "Removed Pinned Tab");
    assert_eq!(shown[0].icon.as_deref(), Some("pin.slash"));
    send(
        &browser,
        cx,
        crate::msg::Msg::ToastAction {
            id: shown[0].id,
            command: "undoClearTabs".into(),
        },
    );
    let state = browser.state();
    assert!(
        state
            .tabs
            .values()
            .any(|t| t.url == "https://row.example/" && t.pin == Some(TabPin::Row))
    );
}

#[gpui::test]
fn collapsing_pinned_rows_keeps_only_the_selected_one(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let keep = browser.active();
    let first = browser.new_tab(cx, "https://first.example/");
    let second = browser.new_tab(cx, "https://second.example/");
    for tab in [&first, &second] {
        browser.act(
            cx,
            Action::SetPin {
                tab: tab.clone(),
                pin: Some(TabPin::Row),
            },
        );
    }
    browser.act(cx, Action::ActivateTab { tab: keep });
    browser.redraw(cx);
    let row = |tab: &ardia_state::TabId| -> &'static str {
        Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str())
    };
    assert!(browser.bounds(cx, row(&first)).is_some());
    let profile = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    browser.act(
        cx,
        Action::UpdateProfile {
            profile,
            patch: ardia_state::ProfilePatch {
                pinned_collapsed: Some(true),
                ..ardia_state::ProfilePatch::default()
            },
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, row(&first)).is_none());
    assert!(browser.bounds(cx, row(&second)).is_none());
    assert!(browser.bounds(cx, "clear-divider").is_some());
    browser.act(
        cx,
        Action::ActivateTab {
            tab: second.clone(),
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, row(&first)).is_none());
    assert!(browser.bounds(cx, row(&second)).is_some());
}
