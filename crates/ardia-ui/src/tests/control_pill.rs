use std::sync::Arc;

use gpui::{Image, ImageFormat, TestAppContext, VisualTestContext, px, size};

use super::a11y_scenes::frames;
use super::support::Browser;
use crate::mock::HostCall;
use crate::window::page_overlays::{ControlCaller, ProgramControl};

fn dummy_icon() -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Png, Vec::new()))
}

#[gpui::test]
fn control_pill_renders_app_icon_and_handles_stop_and_hide(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged
                .file_icons
                .insert("/Applications/Claude.app".into(), dummy_icon());
            staged.program_control = Some(ProgramControl {
                connected: true,
                runs: 1,
                caller: Some(ControlCaller {
                    name: "Claude Code".into(),
                    app: Some("/Applications/Claude.app".into()),
                }),
                compact: false,
                hidden: false,
            });
        });
    });
    frames(&browser, cx, 400);

    assert!(browser.bounds(cx, "control-pill").is_some());
    assert!(browser.bounds(cx, "control-pill-app-icon").is_some());

    let stop = browser
        .bounds(cx, "control-pill-stop")
        .expect("stop button bounds");
    let hide = browser
        .bounds(cx, "control-pill-hide")
        .expect("hide button bounds");
    assert!(stop.right() < hide.left());

    browser.click(cx, "control-pill-stop");
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::StopProgramControl))
    );

    browser.click(cx, "control-pill-hide");
    assert!(
        browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::DismissControlPill))
    );
}

#[gpui::test]
fn control_pill_keeps_stop_and_hide_inside_narrow_panes_with_long_caller_names(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged.program_control = Some(ProgramControl {
                connected: true,
                runs: 1,
                caller: Some(ControlCaller {
                    name: "Very Long Autonomous Browser Automation Agent Name That Exceeds Width"
                        .into(),
                    app: None,
                }),
                compact: false,
                hidden: false,
            });
        });
    });
    VisualTestContext::from_window(browser.handle.into(), cx)
        .simulate_resize(size(px(520.0), px(600.0)));
    frames(&browser, cx, 400);

    let pill = browser
        .bounds(cx, "control-pill")
        .expect("control pill bounds");
    let stop = browser
        .bounds(cx, "control-pill-stop")
        .expect("stop button bounds");
    let hide = browser
        .bounds(cx, "control-pill-hide")
        .expect("hide button bounds");

    assert!(stop.left() >= pill.left());
    assert!(stop.right() <= hide.left());
    assert!(hide.right() <= pill.right() + px(1.0));
}

#[gpui::test]
fn control_pill_stays_visible_during_disconnect_hold(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.stage(|staged| {
            staged.program_control = Some(ProgramControl {
                connected: true,
                runs: 1,
                caller: Some(ControlCaller {
                    name: "Codex".into(),
                    app: None,
                }),
                compact: false,
                hidden: false,
            });
        });
    });
    frames(&browser, cx, 400);
    assert!(browser.bounds(cx, "control-pill").is_some());

    browser.host.stage(|staged| {
        staged.program_control = Some(ProgramControl {
            connected: false,
            runs: 1,
            caller: Some(ControlCaller {
                name: "Codex".into(),
                app: None,
            }),
            compact: false,
            hidden: false,
        });
    });
    frames(&browser, cx, 100);
    assert!(browser.bounds(cx, "control-pill").is_some());
}
