use std::path::PathBuf;

use ardia_state::downloads::{Download, DownloadState};
use ardia_state::windows::Popover;
use ardia_state::{Action, DownloadId};
use gpui::{
    InputEvent as _, Modifiers, MouseButton, MouseMoveEvent, MouseUpEvent, TestAppContext,
    VisualTestContext,
};

use crate::tests::support::Browser;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ardia-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

fn download(id: &str, path: &PathBuf, state: DownloadState, start_time: f64) -> Download {
    Download {
        id: DownloadId::new(id),
        url: format!("https://files.example/{id}"),
        filename: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: path.to_string_lossy().into_owned(),
        state,
        paused: false,
        dangerous: None,
        received: 10.0,
        total: 10.0,
        speed: 0.0,
        mime_type: "image/png".into(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: Some(start_time),
        file: None,
        extra: Default::default(),
    }
}

fn add(browser: &Browser, cx: &mut TestAppContext, download: Download) {
    browser.act(
        cx,
        Action::UpsertDownload {
            download: Box::new(download),
        },
    );
    crate::pages::downloads::recheck_files();
    browser.redraw(cx);
}

fn popover(browser: &Browser) -> Option<Popover> {
    browser
        .state()
        .window(browser.window.as_str())
        .and_then(|w| w.chrome.popover.clone())
}

fn drag_from_button(
    browser: &Browser,
    cx: &mut TestAppContext,
    release_on_button: bool,
) -> Option<Vec<PathBuf>> {
    let button = browser
        .bounds(cx, "downloads-button")
        .expect("the Downloads button shows");
    let away = gpui::point(button.center().x + gpui::px(40.), button.center().y);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
    let dragged = cx
        .update_window(browser.handle.into(), |_, window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position: away,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }
                .to_platform_input(),
                cx,
            );
            let dragged = cx
                .active_drag_value::<gpui::ExternalPaths>()
                .map(|paths| paths.paths().to_vec());
            if release_on_button {
                window.dispatch_event(
                    MouseMoveEvent {
                        position: button.center(),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }
                    .to_platform_input(),
                    cx,
                );
            }
            window.dispatch_event(
                MouseUpEvent {
                    position: if release_on_button {
                        button.center()
                    } else {
                        away
                    },
                    button: MouseButton::Left,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
            dragged
        })
        .expect("open");
    cx.run_until_parked();
    dragged
}

#[gpui::test]
fn the_downloads_button_drags_out_the_newest_finished_file(cx: &mut TestAppContext) {
    let dir = scratch("button-drag");
    let older = dir.join("older.png");
    let newest = dir.join("photo.png");
    std::fs::write(&older, b"png").expect("file");
    std::fs::write(&newest, b"png").expect("file");
    let browser = Browser::open(cx);
    add(
        &browser,
        cx,
        download("older", &older, DownloadState::Finished, 1_000.0),
    );
    add(
        &browser,
        cx,
        download("newest", &newest, DownloadState::Finished, 2_000.0),
    );
    let tabs_before = browser.state().tabs.len();
    assert_eq!(
        drag_from_button(&browser, cx, true),
        Some(vec![newest]),
        "the circle drags the newest download's file"
    );
    assert_eq!(
        browser.state().tabs.len(),
        tabs_before,
        "dropping back on the circle opens nothing"
    );
    assert_eq!(
        popover(&browser),
        Some(Popover::Downloads),
        "a drag let go on the circle counts as its click"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn the_downloads_button_does_not_drag_an_unfinished_newest_download(cx: &mut TestAppContext) {
    let dir = scratch("button-drag-busy");
    let done = dir.join("done.png");
    let partial = dir.join("partial.zip");
    std::fs::write(&done, b"png").expect("file");
    std::fs::write(&partial, b"zip").expect("file");
    let browser = Browser::open(cx);
    add(
        &browser,
        cx,
        download("done", &done, DownloadState::Finished, 1_000.0),
    );
    add(
        &browser,
        cx,
        download("busy", &partial, DownloadState::Downloading, 2_000.0),
    );
    assert_eq!(drag_from_button(&browser, cx, false), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn the_downloads_button_does_not_drag_a_deleted_file(cx: &mut TestAppContext) {
    let dir = scratch("button-drag-gone");
    let gone = dir.join("gone.png");
    let browser = Browser::open(cx);
    add(
        &browser,
        cx,
        download("gone", &gone, DownloadState::Finished, 1_000.0),
    );
    assert_eq!(drag_from_button(&browser, cx, false), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_file_deleted_mid_drag_never_leaves_the_window(cx: &mut TestAppContext) {
    let dir = scratch("button-drag-vanish");
    let file = dir.join("vanish.png");
    std::fs::write(&file, b"png").expect("file");
    let paths = crate::primitives::file_drag::dragged_file(&file.to_string_lossy())
        .expect("a finished download's path drags");
    assert!(crate::primitives::file_drag::outbound(&paths).is_some());
    std::fs::remove_file(&file).expect("delete");
    assert!(
        crate::primitives::file_drag::outbound(&paths).is_none(),
        "the platform is offered nothing once the file is gone"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
