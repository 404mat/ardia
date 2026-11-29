use ardia_state::commands::Command;
use ardia_state::Action;
use gpui::TestAppContext;

use super::support::Browser;
use crate::mock::HostCall;
use crate::window::command_home::{CommandHome, home};

fn run(browser: &Browser, cx: &mut TestAppContext, id: &str) {
    browser
        .handle
        .update(cx, |view, window, cx| view.run_command(id, window, cx))
        .expect("the window is open");
    cx.run_until_parked();
}

fn app_commands_sent(browser: &Browser) -> Vec<String> {
    browser
        .host
        .take_calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::AppCommand { command, .. } => Some(command),
            _ => None,
        })
        .collect()
}


#[gpui::test]
fn every_command_runs_where_its_home_says(cx: &mut TestAppContext) {
    let mut wrong = Vec::new();
    for command in Command::ALL.iter().copied() {
        if matches!(
            command,
            Command::CloseWindow
                | Command::Hide
                | Command::HideOthers
                | Command::ShowAll
                | Command::Minimize
                | Command::ToggleFullScreen
        ) {
            continue;
        }
        let browser = Browser::open(cx);
        browser.new_tab(cx, "https://routes.example/page");
        browser.host.take_calls();
        let id = command.id();
        run(&browser, cx, id);
        let forwarded = app_commands_sent(&browser).iter().any(|sent| sent == id);
        if forwarded != (home(command) == CommandHome::App) {
            wrong.push((id, home(command), forwarded));
        }
    }
    assert!(
        wrong.is_empty(),
        "commands whose window handling disagrees with their home: {wrong:?}"
    );
}

#[gpui::test]
fn app_commands_from_the_keyboard_reach_the_app(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://routes.example/page");
    browser.host.take_calls();
    for id in [
        "caretBrowsing",
        "emailPageLocation",
        "taskManager",
        "releaseNotes",
        "copyDiagnostics",
    ] {
        run(&browser, cx, id);
        assert_eq!(app_commands_sent(&browser), vec![id.to_owned()], "{id}");
    }
}


#[gpui::test]
fn jump_to_selection_asks_the_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://routes.example/page");
    browser.host.take_calls();
    run(&browser, cx, "jumpToSelection");
    assert!(
        browser
            .host
            .take_calls()
            .contains(&HostCall::JumpToSelection(tab))
    );
}

#[gpui::test]
fn move_to_profile_from_the_menu_moves_the_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://routes.example/page");
    browser.act(
        cx,
        Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        },
    );
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| {
            browser
                .state()
                .profile(p.as_str())
                .is_some_and(|p| p.name == "Work")
        })
        .cloned()
        .expect("a work profile");
    browser.act(
        cx,
        Action::SetPopover {
            window: browser.window.clone(),
            popover: Some(ardia_state::windows::Popover::Custom(format!(
                "command:moveTabToProfile:{work}"
            ))),
        },
    );
    let moved = browser
        .state()
        .tab(tab.as_str())
        .map(|t| t.profile_id.clone());
    assert_eq!(moved, Some(work));
}

#[gpui::test]
fn move_to_window_runs_in_the_window(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://routes.example/page");
    run(&browser, cx, "moveTabToWindow:new");
    let home_window = browser
        .state()
        .tab(tab.as_str())
        .map(|t| t.window_id.clone());
    assert!(home_window.is_some_and(|w| w != browser.window));
}




