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
    description: String,
    presses: bool,
    selected: Option<bool>,
    disabled: bool,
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
            description: data.description().unwrap_or_default().to_owned(),
            presses: data.supports_action(A11yAction::Click),
            selected: data.is_selected(),
            disabled: data.is_disabled(),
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

#[gpui::test]
fn fallback_confirmation_wraps_and_exposes_the_actual_safe_and_replace_choices(
    cx: &mut TestAppContext,
) {
    const MESSAGE: &str = "Import this data as a new profile to avoid data loss. If you replace a profile, your passwords, cookies, and payment info will be replaced, while your bookmarks and history will be combined.";
    cx.update(|cx| cx.set_prompt_builder(gpui::fallback_prompt_renderer));
    let dimensions = gpui::size(gpui::px(640.), gpui::px(600.));
    let handle: AnyWindowHandle = cx.open_window(dimensions, |_, _| gpui::Empty).into();
    let mut answer = handle
        .update(cx, |_, window, cx| {
            assert_eq!(window.viewport_size(), dimensions);
            window.prompt(
                gpui::PromptLevel::Warning,
                "Import as new profile?",
                Some(MESSAGE),
                &[
                    gpui::PromptButton::cancel("Import as new profile"),
                    gpui::PromptButton::new("Replace this profile"),
                ],
                cx,
            )
        })
        .unwrap();
    let tree = spoken(cx, handle);
    assert_spoken(
        &tree,
        &[
            (Role::Dialog, "Import as new profile?"),
            (Role::Label, MESSAGE),
            (Role::Button, "Import as new profile"),
            (Role::Button, "Replace this profile"),
        ],
    );
    assert_eq!(
        find(&tree, Role::Dialog, "Import as new profile?").description,
        MESSAGE
    );
    handle
        .update(cx, |_, window, _| {
            let card = window.debug_bounds("fallback-prompt").unwrap();
            let detail = window.debug_bounds("fallback-prompt-detail").unwrap();
            assert!(detail.size.height > gpui::px(32.));
            assert!(card.contains(&detail.origin));
            assert!(card.contains(&detail.bottom_right()));
            for index in 0..2 {
                let button = window
                    .debug_bounds(&format!("prompt-action-{index}"))
                    .unwrap();
                assert!(card.contains(&button.origin));
                assert!(card.contains(&button.bottom_right()));
            }
        })
        .unwrap();
    let replace = find(&tree, Role::Button, "Replace this profile");
    assert!(replace.presses);
    press(cx, handle, replace.node);
    assert_eq!(answer.try_recv().unwrap(), Some(1));
    for (navigation, key, expected) in [
        ("", "space", 0),
        ("tab", "enter", 1),
        ("shift-tab", "space", 1),
        ("tab", "escape", 0),
    ] {
        let mut answer = handle
            .update(cx, |_, window, cx| {
                let answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    "Import as new profile?",
                    Some(MESSAGE),
                    &[
                        gpui::PromptButton::cancel("Import as new profile"),
                        gpui::PromptButton::new("Replace this profile"),
                    ],
                    cx,
                );
                window.draw(cx).clear(cx);
                answer
            })
            .unwrap();
        if !navigation.is_empty() {
            cx.simulate_keystrokes(handle, navigation);
            handle
                .update(cx, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
        cx.simulate_keystrokes(handle, key);
        handle
            .update(cx, |_, window, cx| {
                use gpui::InputEvent as _;
                let keystroke = gpui::Keystroke::parse_with_os(key, cx.platform_info().os).unwrap();
                window.dispatch_event(gpui::KeyUpEvent { keystroke }.to_platform_input(), cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            answer.try_recv().unwrap(),
            Some(expected),
            "{navigation} {key}"
        );
    }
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

#[gpui::test]
fn text_fields_say_what_they_are_for(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    let tree = spoken(cx, browser.handle.into());
    assert!(
        tree.iter().any(
            |node| matches!(node.role, Role::TextInput | Role::SearchInput)
                && node.label == "Search or enter address"
        ),
        "the command bar field is labelled: {:#?}",
        tree.iter()
            .filter(|node| matches!(node.role, Role::TextInput | Role::SearchInput))
            .collect::<Vec<_>>()
    );
}

#[gpui::test]
fn controls_the_ui_disables_say_they_are_disabled(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.redraw(cx);
    let tree = spoken(cx, browser.handle.into());
    let back = tree
        .iter()
        .find(|node| node.role == Role::Button && node.label.starts_with("Go Back"))
        .expect("the Back button is in the accessibility tree");
    assert!(
        back.disabled,
        "a tab with no history has a disabled Back button"
    );
    let tab = find(&tree, Role::Button, "New Tab");
    assert!(
        !tab.disabled,
        "an enabled control never says it is disabled"
    );
}

fn unspoken(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    spoken(cx, window);
    window
        .update(cx, |_, window, _| {
            window.a11y_unspoken_clickables_for_tests()
        })
        .expect("the window is open")
}

#[gpui::test]
fn nothing_clickable_is_hidden_from_assistive_technology(cx: &mut TestAppContext) {
    let mut hidden = Vec::new();
    let browser = Browser::open(cx);
    titled(&browser, cx, "https://one.example", "First Page");
    browser.redraw(cx);
    hidden.extend(unspoken(cx, browser.handle.into()));
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "example");
    hidden.extend(unspoken(cx, browser.handle.into()));
    for pane in [
        Pane::General,
        Pane::Tabs,
        Pane::Appearance,
        Pane::Profiles,
        Pane::Automations,
        Pane::Shortcuts,
        Pane::Plugins,
        Pane::Advanced,
    ] {
        let handle = settings(cx, |_| {});
        handle
            .update(cx, |view, _, cx| view.select(pane, cx))
            .expect("open");
        cx.run_until_parked();
        hidden.extend(unspoken(cx, handle.into()));
    }
    assert!(
        hidden.is_empty(),
        "clickable elements with no role or label: {hidden:#?}"
    );
}

fn onboarding_at(
    cx: &mut TestAppContext,
    step: crate::onboarding::Step,
    sub: usize,
) -> Vec<Spoken> {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| crate::open_onboarding_window(shared, cx))
        .expect("onboarding opens")
        .downcast::<crate::onboarding::OnboardingWindowView>()
        .expect("an onboarding window");
    cx.run_until_parked();
    handle
        .update(cx, |view, _, cx| {
            view.flow.go_to(step, sub);
            cx.notify();
        })
        .expect("open");
    cx.run_until_parked();
    spoken(cx, handle.into())
}

#[gpui::test]
fn onboarding_speaks_like_the_old_app(cx: &mut TestAppContext) {
    use crate::onboarding::Step;
    let intro = onboarding_at(cx, Step::Intro, 0);
    assert_spoken(&intro, &[(Role::Group, crate::onboarding::intro::WORDMARK)]);
    let layout = onboarding_at(cx, Step::Layout, 0);
    assert_spoken(
        &layout,
        &[(Role::Button, "Continue"), (Role::Button, "Back")],
    );
    assert!(
        layout
            .iter()
            .any(|node| node.role == Role::RadioButton && !node.label.is_empty()),
        "the layout choices are labelled radios"
    );
    let search = onboarding_at(cx, Step::SearchPrivacy, 0);
    assert_spoken(&search, &[(Role::RadioGroup, "Search engine")]);
}
