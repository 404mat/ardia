use std::sync::Arc;

use ardia_state::windows::WindowKind;
use gpui::{TestAppContext, VisualTestContext, WindowHandle};

use crate::host_data::{ImportBrowser, ImportBrowserProfile};
use crate::import::{ImportWindowView, Stage};
use crate::mock::{HostCall, MockUiHost};
use crate::{UiHost, bind_global_keybindings, open_import_window};

fn open(
    cx: &mut TestAppContext,
    browser: ImportBrowser,
) -> (Arc<MockUiHost>, WindowHandle<ImportWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"));
    host.set_import_browsers(Some(vec![browser]));
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_import_window(shared, cx))
        .expect("import opens")
        .downcast::<ImportWindowView>()
        .expect("an import window");
    cx.run_until_parked();
    (host, handle)
}

fn click(cx: &mut TestAppContext, handle: WindowHandle<ImportWindowView>, selector: &'static str) {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is shown"));
    visual.simulate_click(at.center(), gpui::Modifiers::none());
    visual.run_until_parked();
}

fn stage(cx: &mut TestAppContext, handle: WindowHandle<ImportWindowView>) -> Stage {
    handle
        .read_with(cx, |view, _| view.stage().clone())
        .expect("open")
}

fn chrome() -> ImportBrowser {
    ImportBrowser {
        id: "chrome".into(),
        name: "Chrome".into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Personal".into(),
            path: "/browsers/chrome".into(),
            email: None,
            is_default: true,
            ..Default::default()
        }],
        kinds: vec!["bookmarks".into(), "passwords".into(), "cookies".into()],
        needs_keychain: true,
        ..Default::default()
    }
}

#[gpui::test]
fn encrypted_data_asks_to_unlock_and_skipping_leaves_it_out(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, chrome());
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Unlock { error: None });
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-unlock").is_some());
    click(cx, handle, "import-skip-encrypted");
    let plan = host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::RunImport(plan) => Some(plan),
            _ => None,
        })
        .expect("an import ran");
    assert_eq!(plan.kinds, vec!["bookmarks".to_owned()]);
}

#[gpui::test]
fn unlocking_imports_the_encrypted_kinds_too(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, chrome());
    click(cx, handle, "import-start");
    click(cx, handle, "import-unlock");
    let plan = host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::RunImport(plan) => Some(plan),
            _ => None,
        })
        .expect("an import ran");
    assert!(
        plan.kinds.contains(&"passwords".to_owned()) && plan.kinds.contains(&"cookies".to_owned())
    );
}

#[gpui::test]
fn safari_asks_for_full_disk_access_and_offers_the_export_file(cx: &mut TestAppContext) {
    let (_host, handle) = open(
        cx,
        ImportBrowser {
            id: "safari".into(),
            name: "Safari".into(),
            profiles: Vec::new(),
            kinds: vec!["bookmarks".into(), "history".into()],
            ..Default::default()
        },
    );
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Safari { error: None });
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-safari-access").is_some());
    assert!(visual.debug_bounds("import-open-fda").is_some());
    assert!(visual.debug_bounds("import-drop").is_some());
    click(cx, handle, "import-back");
    assert_eq!(stage(cx, handle), Stage::Choosing);
}

fn safari() -> ImportBrowser {
    ImportBrowser {
        id: "safari".into(),
        name: "Safari".into(),
        profiles: Vec::new(),
        kinds: vec!["bookmarks".into(), "history".into()],
        ..Default::default()
    }
}

fn send(cx: &mut TestAppContext, handle: WindowHandle<ImportWindowView>, command: &str) {
    let command = command.to_owned();
    handle
        .update(cx, |view, window, cx| {
            view.handle_command(&command, window, cx);
        })
        .expect("open");
    cx.run_until_parked();
}

fn last_plan(host: &MockUiHost) -> crate::host_data::ImportPlan {
    host.calls()
        .into_iter()
        .rev()
        .find_map(|call| match call {
            HostCall::RunImport(plan) => Some(plan),
            _ => None,
        })
        .expect("an import ran")
}

#[gpui::test]
fn a_dropped_safari_export_imports_bookmarks_history_passwords_and_cards(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, safari());
    click(cx, handle, "import-start");
    send(cx, handle, "import:safariFile:/tmp/Safari Export.zip");
    let plan = last_plan(&host);
    assert_eq!(plan.source_id, "safari-export");
    assert_eq!(plan.file.as_deref(), Some("/tmp/Safari Export.zip"));
    assert_eq!(
        plan.kinds,
        vec!["bookmarks", "history", "passwords", "cards"]
    );
}

#[gpui::test]
fn safari_direct_brings_cookies_unless_unticked(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, safari());
    click(cx, handle, "import-start");
    send(cx, handle, "import:safariDirect");
    assert!(last_plan(&host).kinds.contains(&"cookies".to_owned()));
    let (host, handle) = open(cx, safari());
    click(cx, handle, "import-start");
    send(cx, handle, "import:safariCookies");
    send(cx, handle, "import:safariDirect");
    assert!(!last_plan(&host).kinds.contains(&"cookies".to_owned()));
}

#[gpui::test]
fn a_refused_keychain_keeps_the_unlock_step_with_the_old_message(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, chrome());
    host.refuse_unlock(true);
    click(cx, handle, "import-start");
    click(cx, handle, "import-unlock");
    match stage(cx, handle) {
        Stage::Unlock { error: Some(error) } => assert!(error.contains("Chrome's keychain item")),
        other => panic!("{other:?}"),
    }
    assert!(
        !host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::RunImport(_)))
    );
}

fn two_profiles() -> ImportBrowser {
    let profile = |id: &str, default: bool| ImportBrowserProfile {
        id: id.into(),
        name: id.into(),
        path: format!("/browsers/{id}"),
        is_default: default,
        ..Default::default()
    };
    ImportBrowser {
        id: "chrome".into(),
        name: "Chrome".into(),
        profiles: vec![profile("Default", true), profile("Profile 1", false)],
        kinds: vec!["bookmarks".into()],
        ..Default::default()
    }
}

fn picked_profiles(cx: &mut TestAppContext, handle: WindowHandle<ImportWindowView>) -> Vec<String> {
    handle
        .read_with(cx, |view, _| view.source_profiles.clone())
        .expect("open")
}

#[gpui::test]
fn clicking_a_profiles_checkbox_toggles_it_once(cx: &mut TestAppContext) {
    let (_host, handle) = open(cx, two_profiles());
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Profiles);
    click(cx, handle, "import-profile:Profile 1-box");
    assert_eq!(picked_profiles(cx, handle), vec!["Default", "Profile 1"]);
    click(cx, handle, "import-profile:Profile 1-box");
    assert_eq!(picked_profiles(cx, handle), vec!["Default"]);
}

fn arc() -> ImportBrowser {
    let space = |id: &str, name: &str| crate::host_data::ImportSpace {
        id: id.into(),
        name: name.into(),
        pinned_count: 2,
        tab_count: 1,
        ..Default::default()
    };
    ImportBrowser {
        id: "arc".into(),
        name: "Arc".into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Default".into(),
            path: "/browsers/arc".into(),
            is_default: true,
            kinds: vec![
                "bookmarks".into(),
                "tabs".into(),
                "spaces".into(),
                "pinnedTabs".into(),
            ],
            spaces: vec![space("home", "Home"), space("work", "Work")],
            ..Default::default()
        }],
        kinds: vec![
            "bookmarks".into(),
            "tabs".into(),
            "spaces".into(),
            "pinnedTabs".into(),
        ],
        sidebar: crate::host_data::ImportSidebar::Arc,
        needs_keychain: true,
        ..Default::default()
    }
}

#[gpui::test]
fn copied_zen_workspaces_are_selected_only_in_their_own_profile(cx: &mut TestAppContext) {
    use crate::host_data::{ImportSidebar, import_space_selection_id};

    let mut browser = arc();
    browser.id = "zen".into();
    browser.name = "Zen".into();
    browser.sidebar = ImportSidebar::Zen;
    browser.needs_keychain = false;
    let mut native = browser.profiles.remove(0);
    native.id = "native".into();
    native.spaces.truncate(1);
    let mut flatpak = native.clone();
    flatpak.id = "flatpak".into();
    browser.profiles = vec![native, flatpak];
    let native = import_space_selection_id("native", "home");
    let flatpak = import_space_selection_id("flatpak", "home");
    assert_ne!(native, flatpak);
    assert_eq!(
        browser.default_spaces(),
        vec![native.clone(), flatpak.clone()]
    );
    let (host, handle) = open(cx, browser);
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Profiles);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    for selection in ["import-space:6:nativehome", "import-space:7:flatpakhome"] {
        assert!(visual.debug_bounds(selection).is_some());
    }
    send(cx, handle, &format!("import:space:{native}"));
    click(cx, handle, "import-start");
    let plan = last_plan(&host);
    assert_eq!(plan.spaces, vec![flatpak]);
    assert_eq!(plan.profiles.len(), 1);
    assert_eq!(plan.profiles[0].id, "flatpak");
    assert_eq!(plan.profiles[0].spaces[0].id, "home");
}

#[gpui::test]
fn arc_spaces_are_picked_and_carried_in_the_plan(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, arc());
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-data:spaces").is_none());
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Profiles);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-space:home").is_some());
    click(cx, handle, "import-space:work");
    click(cx, handle, "import-start");
    let plan = last_plan(&host);
    assert_eq!(plan.spaces, vec!["home"]);
    assert_eq!(
        plan.kinds,
        vec!["bookmarks", "tabs", "spaces", "pinnedTabs"]
    );
    assert_eq!(plan.profiles.len(), 1);
}

#[gpui::test]
fn closing_the_window_mid_import_cancels_it_and_forgets_the_key(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, chrome());
    click(cx, handle, "import-start");
    click(cx, handle, "import-unlock");
    assert!(matches!(stage(cx, handle), Stage::Started { .. }));
    handle
        .update(cx, |_, window, _| window.remove_window())
        .expect("open");
    cx.run_until_parked();
    let calls = host.calls();
    assert!(calls.contains(&HostCall::CancelImport));
    assert!(calls.contains(&HostCall::ForgetImportKeys));
}

#[gpui::test]
fn a_requested_source_is_chosen_when_the_window_opens(cx: &mut TestAppContext) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"));
    host.set_import_browsers(Some(vec![chrome(), safari()]));
    cx.update(|cx| crate::import::request_source("safari", cx));
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| open_import_window(shared, cx))
        .expect("import opens")
        .downcast::<ImportWindowView>()
        .expect("an import window");
    cx.run_until_parked();
    assert_eq!(
        handle
            .read_with(cx, |view, _| view.chosen().map(|b| b.id.clone()))
            .expect("open"),
        Some("safari".to_owned())
    );
}

#[gpui::test]
fn a_blocked_browser_asks_for_full_disk_access_and_rechecks(cx: &mut TestAppContext) {
    let blocked = ImportBrowser {
        id: "chrome".into(),
        name: "Google Chrome".into(),
        needs_full_disk_access: true,
        needs_keychain: true,
        ..Default::default()
    };
    let (host, handle) = open(cx, blocked);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-data:bookmarks").is_none());
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Access);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-access").is_some());
    click(cx, handle, "import-recheck");
    assert!(
        host.calls()
            .iter()
            .filter(|c| matches!(c, HostCall::RefreshImportBrowsers))
            .count()
            >= 2
    );
    let mut granted = chrome();
    granted.name = "Google Chrome".into();
    host.set_import_browsers(Some(vec![granted]));
    send(cx, handle, "import:recheck");
    assert_eq!(stage(cx, handle), Stage::Choosing);
}

#[gpui::test]
fn the_done_step_shows_what_was_left_behind(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, two_profiles());
    click(cx, handle, "import-start");
    click(cx, handle, "import-start");
    let mut progress = host.import_progress().expect("a run");
    for stage in &mut progress.stages {
        stage.state = crate::host_data::StageState::Done;
        stage.done = 1;
    }
    progress.finished = true;
    progress.notes = vec!["2 archived tabs stayed in Arc.".into()];
    host.set_import_progress(Some(progress));
    cx.executor().advance_clock(crate::import::DONE_DELAY * 2);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("import-notes").is_some());
}

#[gpui::test]
fn arcs_extras_show_with_the_old_names(cx: &mut TestAppContext) {
    let mut browser = arc();
    browser
        .kinds
        .extend(["linkRules".to_owned(), "archive".to_owned()]);
    assert_eq!(
        crate::import::kind_title(&browser, "linkRules"),
        "Air Traffic Control"
    );
    assert_eq!(
        crate::import::kind_title(&browser, "archive"),
        "Archived tabs"
    );
    assert_eq!(
        crate::import::kind_title(&browser, "tabs"),
        "Spaces and tabs"
    );
    let (_host, handle) = open(cx, browser);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-data:linkRules").is_some());
    assert!(visual.debug_bounds("import-data:archive").is_some());
    assert!(visual.debug_bounds("import-data:pinnedTabs").is_none());
}

#[gpui::test]
fn unchecking_spaces_and_tabs_leaves_spaces_and_pinned_tabs_out(cx: &mut TestAppContext) {
    let (host, handle) = open(cx, arc());
    send(cx, handle, "import:kind:tabs");
    click(cx, handle, "import-start");
    click(cx, handle, "import-start");
    let plan = last_plan(&host);
    assert_eq!(plan.kinds, vec!["bookmarks"]);
    assert!(plan.spaces_chosen);
}

#[gpui::test]
fn coming_back_to_the_app_rechecks_full_disk_access(cx: &mut TestAppContext) {
    let blocked = ImportBrowser {
        id: "chrome".into(),
        name: "Google Chrome".into(),
        needs_full_disk_access: true,
        needs_keychain: true,
        ..Default::default()
    };
    let (host, handle) = open(cx, blocked);
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Access);
    let rechecks = || {
        host.calls()
            .iter()
            .filter(|c| matches!(c, HostCall::RefreshImportBrowsers))
            .count()
    };
    let before = rechecks();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.deactivate_window();
    handle
        .update(cx, |_, window, _| window.activate_window())
        .expect("open");
    cx.run_until_parked();
    assert!(rechecks() > before);
}

#[gpui::test]
fn safaris_access_comes_from_the_listing_not_a_probe_while_drawing(cx: &mut TestAppContext) {
    let mut readable = safari();
    readable.safari_access = true;
    let (_host, handle) = open(cx, readable);
    click(cx, handle, "import-start");
    assert_eq!(stage(cx, handle), Stage::Safari { error: None });
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    assert!(visual.debug_bounds("import-safari").is_some());
    assert!(visual.debug_bounds("import-safari-access").is_none());
}
