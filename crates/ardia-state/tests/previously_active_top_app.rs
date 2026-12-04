mod common;

use ardia_state::actions::{Action, NewTab};
use ardia_state::model::{PageKind, TabPin};
use ardia_state::settings::{AfterClosingTab, SettingsPatch};
use common::World;
use std::sync::Arc;

#[test]
fn closing_a_new_tab_returns_to_the_previously_active_asleep_top_app() {
    let mut w = World::new();
    let window = w.open();
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("afterClosingTab", AfterClosingTab::PreviouslyActive),
        from_sync: false,
    });
    let top_app = w.open_tab(&window, "https://top-app.test/");
    w.act(Action::SetPin {
        tab: top_app.clone(),
        pin: Some(TabPin::TILE),
    });
    w.open_tab(&window, "https://regular.test/");
    w.act(Action::ActivateTab {
        tab: top_app.clone(),
    });
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(&top_app).expect("top app"))
        .page
        .kind = PageKind::Asleep;
    let new_tab = w
        .act(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                close_return_to: Some(top_app.clone()),
                ..NewTab::default()
            },
        })
        .tab
        .expect("new tab");
    assert_eq!(w.order(&window).last(), Some(&new_tab));
    assert_eq!(
        w.state.tabs[&new_tab].close_return_to,
        Some(top_app.clone())
    );
    w.close(&[&new_tab]);
    assert_eq!(w.active(&window), top_app);
}

#[test]
fn closing_a_new_tab_without_a_top_app_return_marker_uses_the_regular_tab() {
    let mut w = World::new();
    let window = w.open();
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("afterClosingTab", AfterClosingTab::PreviouslyActive),
        from_sync: false,
    });
    let top_app = w.open_tab(&window, "https://top-app.test/");
    w.act(Action::SetPin {
        tab: top_app.clone(),
        pin: Some(TabPin::TILE),
    });
    let regular = w.open_tab(&window, "https://regular.test/");
    w.act(Action::ActivateTab {
        tab: top_app.clone(),
    });
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(&top_app).expect("top app"))
        .page
        .kind = PageKind::Asleep;
    let new_tab = w
        .act(Action::NewTab {
            window: window.clone(),
            tab: NewTab::default(),
        })
        .tab
        .expect("new tab");
    assert_eq!(w.state.tabs[&new_tab].close_return_to, None);
    w.close(&[&new_tab]);
    assert_eq!(w.active(&window), regular);
}
