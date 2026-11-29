use std::sync::Arc;

use ardia_state::model::TabPin;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, TabId};
use gpui::accesskit::{Action as A11yAction, NodeId, Role};
use gpui::{AnyWindowHandle, TestAppContext};

use super::support::Browser;
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::rows::Pane;
use crate::{UiHost, bind_global_keybindings, open_settings_window};

#[derive(Clone, Debug)]
struct Spoken {
    node: NodeId,
    role: Role,
    label: String,
    presses: bool,
    selected: Option<bool>,
}

fn spoken(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<Spoken> {
    window
        .update(cx, |_, window, _| window.activate_a11y_for_tests())
        .expect("the window is open");
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            cx.refresh_windows();
        })
        .expect("the window is open");
    cx.run_until_parked();
    let tree = window
        .update(cx, |_, window, _| window.a11y_tree_for_tests())
        .expect("the window is open")
        .expect("an accessibility tree once assistive technology is active");
    tree.nodes
        .iter()
        .map(|(node, data)| Spoken {
            node: *node,
            role: data.role(),
            label: data.label().unwrap_or_default().to_owned(),
            presses: data.supports_action(A11yAction::Click),
            selected: data.is_selected(),
        })
        .collect()
}

fn missing(tree: &[Spoken], expected: &[(Role, &str)]) -> Vec<String> {
    expected
        .iter()
        .filter(|(role, label)| {
            !tree
                .iter()
                .any(|node| node.role == *role && node.label == *label)
        })
        .map(|(role, label)| format!("{role:?} {label:?}"))
        .collect()
}

fn assert_spoken(tree: &[Spoken], expected: &[(Role, &str)]) {
    let gone = missing(tree, expected);
    assert!(
        gone.is_empty(),
        "missing from the accessibility tree: {gone:#?}\nshown: {:#?}",
        tree.iter()
            .filter(|node| !node.label.is_empty())
            .map(|node| format!("{:?} {:?}", node.role, node.label))
            .collect::<Vec<_>>()
    );
}

fn find<'a>(tree: &'a [Spoken], role: Role, label: &str) -> &'a Spoken {
    tree.iter()
        .find(|node| node.role == role && node.label == label)
        .unwrap_or_else(|| panic!("{role:?} {label:?} is in the accessibility tree"))
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, node: NodeId) {
    window
        .update(cx, |_, window, cx| {
            window.perform_a11y_action_for_tests(node, A11yAction::Click, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
}

fn titled(browser: &Browser, cx: &mut TestAppContext, url: &str, title: &str) -> TabId {
    let tab = browser.new_tab(cx, url);
    browser.act(
        cx,
        Action::RenameTab {
            tab: tab.clone(),
            title: Some(title.to_owned()),
        },
    );
    tab
}

fn settings(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&MockUiHost),
) -> gpui::WindowHandle<SettingsWindowView> {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    prepare(&host);
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    handle
}

fn settings_pane(cx: &mut TestAppContext, pane: Pane) -> Vec<Spoken> {
    settings_pane_with(cx, pane, |_| {})
}

fn settings_pane_with(
    cx: &mut TestAppContext,
    pane: Pane,
    prepare: impl FnOnce(&MockUiHost),
) -> Vec<Spoken> {
    let handle = settings(cx, prepare);
    handle
        .update(cx, |view, _, cx| view.select(pane, cx))
        .expect("open");
    cx.run_until_parked();
    spoken(cx, handle.into())
}

#[gpui::test]
fn the_sidebar_speaks_its_rows_tiles_and_folders(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tile = titled(&browser, cx, "https://tile.example", "Tile Page");
    browser.act(
        cx,
        Action::SetPin {
            tab: tile,
            pin: Some(TabPin::TILE),
        },
    );
    let first = titled(&browser, cx, "https://one.example", "First Page");
    let second = titled(&browser, cx, "https://two.example", "Second Page");
    browser.act(
        cx,
        Action::CreateGroup {
            tabs: vec![first, second],
            name: "Kyrra".into(),
        },
    );
    titled(&browser, cx, "https://three.example", "Third Page");
    browser.redraw(cx);
    let tree = spoken(cx, browser.handle.into());
    assert_spoken(
        &tree,
        &[
            (Role::Button, "Tile Page"),
            (Role::Button, "First Page"),
            (Role::Button, "Second Page"),
            (Role::Button, "Third Page"),
            (Role::Button, "Kyrra"),
        ],
    );
    let third = find(&tree, Role::Button, "Third Page");
    assert_eq!(third.selected, Some(true), "the active row says so");
    assert!(third.presses, "rows answer AXPress");
}

#[gpui::test]
fn pressing_a_row_through_assistive_technology_selects_its_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = titled(&browser, cx, "https://one.example", "First Page");
    titled(&browser, cx, "https://two.example", "Second Page");
    browser.redraw(cx);
    let tree = spoken(cx, browser.handle.into());
    let row = find(&tree, Role::Button, "First Page").node;
    press(cx, browser.handle.into(), row);
    assert_eq!(browser.active(), first);
}

#[gpui::test]
fn the_command_bar_speaks_its_results(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "example");
    browser.redraw(cx);
    let tree = spoken(cx, browser.handle.into());
    assert!(
        tree.iter().any(|node| node.role == Role::ListBox),
        "the results are a list box"
    );
    assert!(
        tree.iter()
            .any(|node| node.role == Role::ListBoxOption && !node.label.is_empty()),
        "each result is a labelled option"
    );
    assert!(
        tree.iter()
            .any(|node| node.role == Role::ListBoxOption && node.selected == Some(true)),
        "the highlighted result is selected"
    );
}

#[gpui::test]
fn general_settings_toggles_carry_their_row_titles(cx: &mut TestAppContext) {
    let tree = settings_pane(cx, Pane::General);
    assert_spoken(
        &tree,
        &[
            (Role::Switch, "Separate folder for each profile"),
            (Role::Switch, "Ask where to save each file"),
            (Role::Switch, crate::settings::data::SHARING_TOGGLE),
        ],
    );
}

#[gpui::test]
fn appearance_settings_speak_like_the_old_app(cx: &mut TestAppContext) {
    let tree = settings_pane_with(cx, Pane::Appearance, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new()
                .set("commandBarPlacement", "centredOnClick"),
            from_sync: false,
        });
    });
    assert_spoken(
        &tree,
        &[
            (Role::Switch, "Higher contrast sidebar text"),
            (
                Role::Switch,
                "Clicking the address opens it in the center too",
            ),
            (Role::Button, "Interface size"),
        ],
    );
}

#[gpui::test]
fn tabs_settings_speak_like_the_old_app(cx: &mut TestAppContext) {
    let tree = settings_pane(cx, Pane::Tabs);
    assert_spoken(&tree, &[(Role::Switch, "Badges")]);
}

#[gpui::test]
fn every_settings_toggle_is_labelled(cx: &mut TestAppContext) {
    for pane in [
        Pane::General,
        Pane::Tabs,
        Pane::Appearance,
        Pane::Profiles,
        Pane::Automations,
        Pane::Advanced,
    ] {
        let tree = settings_pane(cx, pane);
        let unlabelled: Vec<_> = tree
            .iter()
            .filter(|node| node.role == Role::Switch && node.label.is_empty())
            .collect();
        assert!(
            unlabelled.is_empty(),
            "{pane:?} has unlabelled switches: {unlabelled:#?}"
        );
    }
}
