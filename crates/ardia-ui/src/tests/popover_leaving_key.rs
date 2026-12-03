use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use ardia_state::{Action, ProfileId};
use gpui::{TestAppContext, VisualTestContext};

use super::support::Browser;
use super::usage_sharing::sharing_on;
use crate::UiHost;
use crate::msg::Msg;
use crate::pages::bookmarks::edits;

fn popover(browser: &Browser) -> Option<Popover> {
    browser
        .state()
        .window(browser.window.as_str())
        .and_then(|w| w.chrome.popover.clone())
}

fn toggle(browser: &Browser, cx: &mut TestAppContext, popover: Popover) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::TogglePopover(popover), window, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
    browser.redraw(cx);
}

fn leave(browser: &Browser, cx: &mut TestAppContext) {
    VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
    cx.run_until_parked();
    browser.redraw(cx);
}

fn come_back(browser: &Browser, cx: &mut TestAppContext) {
    browser
        .handle
        .update(cx, |_, window, _| window.activate_window())
        .expect("the window is open");
    cx.run_until_parked();
    browser.redraw(cx);
}

fn profile(browser: &Browser) -> ProfileId {
    browser
        .state()
        .tab(browser.active().as_str())
        .expect("a tab")
        .profile_id
        .clone()
}

#[gpui::test]
fn switching_to_another_app_closes_each_site_panel_and_downloads_and_it_stays_closed(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("popover-closes-on-deactivate");
    let browser = Browser::open(cx);
    for shown in [
        Popover::Downloads,
        Popover::SiteControls,
        Popover::Zoom,
        Popover::BlockedPopups,
        Popover::Custom(crate::site::render::HIDDEN_ELEMENTS_POPOVER.into()),
    ] {
        come_back(&browser, cx);
        toggle(&browser, cx, shown.clone());
        assert_eq!(popover(&browser), Some(shown.clone()));
        let _ = sharing.taken();
        leave(&browser, cx);
        assert_eq!(
            popover(&browser),
            None,
            "{shown:?} closes when the app is left"
        );
        assert_eq!(sharing.take_one("popover_closes_on_deactivate"), 1);
        come_back(&browser, cx);
        assert_eq!(popover(&browser), None, "{shown:?} stays closed on return");
    }
}

#[gpui::test]
fn leaving_with_nothing_open_counts_nothing(cx: &mut TestAppContext) {
    let sharing = sharing_on("popover-closes-on-deactivate-idle");
    let browser = Browser::open(cx);
    let _ = sharing.taken();
    leave(&browser, cx);
    assert_eq!(sharing.take_one("popover_closes_on_deactivate"), 0);
}

#[gpui::test]
fn a_sheet_or_child_window_of_this_window_taking_key_keeps_the_popover(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    toggle(&browser, cx, Popover::Downloads);
    browser.host.keep_key_window_in(true);
    leave(&browser, cx);
    assert_eq!(popover(&browser), Some(Popover::Downloads));
    browser.host.keep_key_window_in(false);
}

#[gpui::test]
fn leaving_keeps_the_command_bar_and_closes_the_popover(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    assert!(browser.view(cx, |view| view.panel().is_open()));
    browser.act(
        cx,
        Action::SetPopover {
            window: browser.window.clone(),
            popover: Some(Popover::Downloads),
        },
    );
    browser.redraw(cx);
    assert_eq!(popover(&browser), Some(Popover::Downloads));
    assert!(browser.view(cx, |view| view.panel().is_open()));
    leave(&browser, cx);
    assert!(
        browser.view(cx, |view| view.panel().is_open()),
        "the command bar stays, as before"
    );
    assert_eq!(popover(&browser), None);
}

#[gpui::test]
fn switching_to_another_app_closes_a_bookmarks_bar_folder_menu(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = profile(&browser);
    let store = browser.host.store();
    let folder = edits::add_folder_to_bar(store, &profile, "Work").expect("a folder");
    edits::add_url(
        store,
        &profile,
        &folder,
        None,
        "Inside",
        "https://inside.example/",
    )
    .expect("a bookmark");
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("bookmarksBar", "always"),
            from_sync: false,
        },
    );
    browser.click(cx, "bookmarks-bar-item:Work");
    assert!(browser.bounds(cx, "bookmark-folder-menu:0").is_some());
    leave(&browser, cx);
    let open = cx.update(|cx| {
        crate::bookmarks_bar::ui_for(&browser.window, cx)
            .read(cx)
            .menu_open()
    });
    assert!(!open, "the folder menu closes when the app is left");
}

#[gpui::test]
fn switching_to_another_app_closes_a_pinned_folder_panel(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let a = browser.new_tab(cx, "https://a.example/");
    let b = browser.new_tab(cx, "https://b.example/");
    for tab in [&a, &b] {
        browser.act(
            cx,
            Action::SetPin {
                tab: tab.clone(),
                pin: Some(TabPin::TILE),
            },
        );
    }
    browser.act(
        cx,
        Action::AddToTileFolder {
            tabs: vec![b],
            onto: a.clone(),
            before: None,
        },
    );
    let folder = browser
        .state()
        .tab(a.as_str())
        .and_then(|t| t.pin.as_ref().and_then(TabPin::folder).cloned())
        .expect("a folder");
    crate::sidebar::folders::toggle_folder_panel(
        browser.window.clone(),
        folder.id,
        Some(browser.active()),
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "folder-panel").is_some());
    leave(&browser, cx);
    assert!(browser.bounds(cx, "folder-panel").is_none());
}
