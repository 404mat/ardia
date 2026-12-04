use gpui::{AppContext as _, PromptButton, PromptLevel, TestAppContext};

use super::support::Browser;

fn painted_native_views(browser: &Browser, cx: &mut TestAppContext) -> usize {
    browser.redraw(cx);
    cx.update_window(browser.handle.into(), |_, window, _| {
        window.rendered_scene().attached_native_views().count()
    })
    .expect("open")
}

#[gpui::test]
fn portable_confirmation_retires_slots_until_cancel_and_preserves_underlaid_hosts(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_prompt_builder(gpui::fallback_prompt_renderer));
    for tracked in [false, true] {
        let browser = Browser::open_with(cx, |host| {
            if tracked {
                host.enable_page_slots();
            }
        });
        let tab = browser.active();
        let raw = if tracked { 0x4500_0200 } else { 0x4500_0100 };
        browser.host.set_native_views(
            tab,
            Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
            None,
        );
        assert_eq!(painted_native_views(&browser, cx), 1);
        let slots = browser.host.measured_page_slots();
        assert_eq!(slots.len(), usize::from(tracked));
        let mut answer = browser
            .handle
            .update(cx, |_, window, cx| {
                window.prompt(
                    PromptLevel::Warning,
                    "Delete synthetic profile?",
                    None,
                    &[
                        PromptButton::new("Delete Profile"),
                        PromptButton::cancel("Cancel"),
                    ],
                    cx,
                )
            })
            .expect("open");
        assert_eq!(painted_native_views(&browser, cx), usize::from(!tracked));
        assert!(browser.host.measured_page_slots().is_empty());
        browser.keys(cx, "escape");
        assert_eq!(answer.try_recv().expect("answer"), Some(1));
        assert_eq!(painted_native_views(&browser, cx), 1);
        assert_eq!(browser.host.measured_page_slots(), slots);
    }
}
