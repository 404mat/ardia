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

#[gpui::test]
fn active_site_prompts_cover_native_paint_without_changing_page_slots(cx: &mut TestAppContext) {
    use ardia_state::Action;

    use crate::mock::HostCall;
    use crate::site::model::{AutofillAsk, PasswordAsk, PermissionAsk, SitePage};
    use crate::window::native_views::NativeViews;

    for tracked in [false, true] {
        let browser = Browser::open_with(cx, |host| {
            if tracked {
                host.enable_page_slots();
            }
        });
        let tab = browser.active();
        let raw = if tracked { 0x4500_0400 } else { 0x4500_0300 };
        let handle = |value| ardia_engine::NativeViewHandle(value as *mut std::ffi::c_void);
        browser
            .host
            .set_native_views(tab.clone(), Some(handle(raw)), Some(handle(raw + 64)));
        browser.host.set_devtools_layout(
            tab.clone(),
            Some(ardia_engine::DevToolsLayout {
                page: ardia_engine::Rect::new(0.0, 0.0, 600.0, 700.0),
                devtools: ardia_engine::Rect::new(600.0, 0.0, 400.0, 700.0),
            }),
        );
        assert_eq!(painted_native_views(&browser, cx), 2);
        let slots = browser.host.measured_page_slots();
        let owner = cx.read(|cx| NativeViews::owner_of(handle(raw), cx));
        assert!(owner.is_some());
        let background = browser.new_tab(cx, "https://inactive.example");
        browser.host.set_site_page(
            background,
            Some(SitePage {
                password: Some(PasswordAsk::default()),
                ..SitePage::default()
            }),
        );
        browser.act(cx, Action::ActivateTab { tab: tab.clone() });
        assert_eq!(painted_native_views(&browser, cx), 2);
        for (page, selector) in [
            (
                SitePage {
                    password: Some(PasswordAsk {
                        generation: 7,
                        origin: "https://example.com".into(),
                        username: "synthetic".into(),
                        ..PasswordAsk::default()
                    }),
                    ..SitePage::default()
                },
                "password-save",
            ),
            (
                SitePage {
                    autofill: Some(AutofillAsk {
                        id: 9,
                        kind: "saveAddress".into(),
                        title: "Save synthetic address?".into(),
                        accept: "Save".into(),
                        decline: "No Thanks".into(),
                        ..AutofillAsk::default()
                    }),
                    ..SitePage::default()
                },
                "autofill-fill",
            ),
            (
                SitePage {
                    permission: Some(PermissionAsk {
                        id: "synthetic-request".into(),
                        origin: "https://example.com".into(),
                        permissions: vec!["camera".into()],
                    }),
                    ..SitePage::default()
                },
                "prompt-block",
            ),
        ] {
            browser.host.set_site_page(tab.clone(), Some(page));
            assert_eq!(
                painted_native_views(&browser, cx),
                if tracked { 0 } else { 2 }
            );
            assert_eq!(browser.host.measured_page_slots(), slots);
            assert_eq!(cx.read(|cx| NativeViews::owner_of(handle(raw), cx)), owner);
            browser
                .handle
                .update(cx, |_, window, _| assert!(!window.has_active_prompt()))
                .expect("open");
            let bounds = browser.bounds(cx, selector).expect("prompt button");
            assert!(bounds.size.width > gpui::px(0.0));
            browser.click(cx, selector);
            browser.host.set_site_page(tab.clone(), None);
            assert_eq!(painted_native_views(&browser, cx), 2);
            assert_eq!(browser.host.measured_page_slots(), slots);
        }
        assert!(browser.host.calls().iter().any(|call| matches!(
            call,
            HostCall::Password { tab: target, action, .. } if target == &tab && action == "save"
        )));
        assert!(browser.host.calls().iter().any(|call| matches!(
            call,
            HostCall::Autofill { tab: target, prompt: 9, action } if target == &tab && action == "accept"
        )));
    }
}
