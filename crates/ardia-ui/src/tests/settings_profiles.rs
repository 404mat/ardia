use std::sync::Arc;

use ardia_state::actions::ProfilePatch;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId};
use gpui::{
    AppContext as _, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};

use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::tests::support::Browser;
use crate::{UiHost, bind_global_keybindings, open_settings_window};

fn settings(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&MockUiHost),
) -> (Arc<MockUiHost>, WindowHandle<SettingsWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    prepare(&host);
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    let pane = visual
        .debug_bounds("settings-pane:Profiles")
        .expect("the Profiles pane is listed");
    visual.simulate_click(pane.center(), Modifiers::none());
    visual.run_until_parked();
    (host, handle)
}

#[gpui::test]
fn keeping_the_readable_theme_does_not_widen_the_profile_editor(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", "dark")
                .set("spacesFollowAppearance", false),
            from_sync: false,
        });
    });
    let profile = host.store().snapshot().profile_order[0].clone();
    let apply = |mode| {
        let theme = serde_json::from_value(serde_json::json!({
            "intensity": 1, "grain": 0, "translucency": 0, "mode": mode,
            "stops": [{"color": {"r": 0.357, "g": 0.851, "b": 0.510, "a": 1}, "x": 0.28, "y": 0.6}]
        }))
        .expect("the bright green theme");
        host.dispatch(Action::UpdateProfile {
            profile: profile.clone(),
            patch: ProfilePatch {
                theme: Some(Some(Arc::new(theme))),
                ..Default::default()
            },
        });
    };
    apply("light");
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let content = visual
        .debug_bounds("settings-card")
        .expect("the settings card");
    visual.simulate_event(ScrollEvent {
        position: content.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-415.))),
        ..ScrollEvent::default()
    });
    visual.run_until_parked();
    let light = visual
        .debug_bounds("theme-preview")
        .expect("the light preview");
    assert!(visual.debug_bounds("theme-mode-note").is_none());

    apply("dark");
    visual.run_until_parked();
    let fallback = visual
        .debug_bounds("theme-preview")
        .expect("the fallback preview");
    let editor = visual.debug_bounds("theme-editor").expect("the editor");
    let note = visual
        .debug_bounds("theme-mode-note")
        .expect("the fallback note");
    let page = visual
        .debug_bounds("theme-preview-page")
        .expect("the sample page");
    assert_eq!(light.size.width, fallback.size.width);
    assert!(fallback.right() <= editor.right() && note.right() <= editor.right());
    assert!(page.left() > fallback.left() && page.right() < fallback.right());
    assert!(note.top() > fallback.bottom());
}

fn add_profiles(host: &MockUiHost, names: &[&str]) {
    for name in names {
        host.dispatch(Action::CreateProfile {
            name: (*name).to_owned(),
            color: None,
            icon: None,
        });
    }
}

fn order_names(host: &MockUiHost) -> Vec<String> {
    let state = host.store().snapshot();
    state
        .profile_order
        .iter()
        .filter_map(|id| state.profile(id.as_str()).map(|p| p.name.clone()))
        .collect()
}

fn pill(id: &ProfileId) -> &'static str {
    Box::leak(format!("profile-pill:{id}").into_boxed_str())
}

#[gpui::test]
fn dragging_a_pill_past_its_neighbour_reorders_the_profiles(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, |host| add_profiles(host, &["Work", "Side"]));
    let before = order_names(&host);
    let ids = host.store().snapshot().profile_order.clone();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let last = visual.debug_bounds(pill(&ids[2])).expect("the last pill");
    let first = visual.debug_bounds(pill(&ids[0])).expect("the first pill");
    let start = last.center();
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let mut x = start.x;
    while x > first.left() {
        x -= px(20.);
        visual.simulate_mouse_move(point(x, start.y), MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    visual.simulate_mouse_up(point(x, start.y), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let after = order_names(&host);
    assert_eq!(after.len(), before.len());
    assert_eq!(after[0], before[2]);
    assert_eq!(&after[1..], &before[..2]);
}

#[gpui::test]
fn a_press_without_a_drag_picks_the_profile(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, |host| add_profiles(host, &["Work"]));
    let ids = host.store().snapshot().profile_order.clone();
    let before = order_names(&host);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let target = visual.debug_bounds(pill(&ids[1])).expect("the second pill");
    visual.simulate_click(target.center(), Modifiers::none());
    visual.run_until_parked();
    let picked = handle
        .read_with(cx, |view, _| view.profile.clone())
        .expect("open");
    assert_eq!(picked, Some(ids[1].clone()));
    assert_eq!(order_names(&host), before);
}

#[gpui::test]
fn the_icon_row_opens_the_picker_and_removes_the_icon(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, |_| {});
    let id = host.store().snapshot().profile_order[0].clone();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let add = visual
        .debug_bounds("profile-icon-change")
        .expect("Add… is shown");
    visual.simulate_click(add.center(), Modifiers::none());
    visual.run_until_parked();
    let picking = handle
        .read_with(cx, |view, cx| view.people.read(cx).picking_for().cloned())
        .expect("open");
    assert_eq!(picking, Some(id.clone()));
    handle
        .update(cx, |view, _, cx| {
            view.people.update(cx, |layer, cx| layer.close(cx))
        })
        .expect("open");
    host.dispatch(Action::UpdateProfile {
        profile: id.clone(),
        patch: ProfilePatch {
            icon: Some(Some("🐱".to_owned())),
            ..ProfilePatch::default()
        },
    });
    visual.run_until_parked();
    let remove = visual
        .debug_bounds("profile-icon-remove")
        .expect("Remove shows once there is an icon");
    visual.simulate_click(remove.center(), Modifiers::none());
    visual.run_until_parked();
    let icon = host
        .store()
        .snapshot()
        .profile(id.as_str())
        .and_then(|p| p.icon.clone());
    assert_eq!(icon, None);
}

#[gpui::test]
fn profiles_that_share_data_get_share_top_apps_rows(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, |host| {
        add_profiles(host, &["Side"]);
        let state = host.store().snapshot();
        host.dispatch(Action::ShareProfileData {
            profile: state.profile_order[1].clone(),
            with: state.profile_order[0].clone(),
        });
    });
    let ids = host.store().snapshot().profile_order.clone();
    let selector: &'static str =
        Box::leak(format!("toggle:shareTopApps:{}", ids[0]).into_boxed_str());
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("profile-shared-data").is_some());
    let content = visual
        .debug_bounds("settings-card")
        .expect("the settings card");
    visual.simulate_event(ScrollEvent {
        position: content.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-4000.))),
        ..ScrollEvent::default()
    });
    visual.run_until_parked();
    let toggle = visual.debug_bounds(selector).expect("a Share Top Apps row");
    visual.simulate_click(toggle.center(), Modifiers::none());
    visual.run_until_parked();
    assert!(
        host.store()
            .snapshot()
            .profile(ids[0].as_str())
            .is_some_and(|p| p.share_top_apps)
    );
}

#[gpui::test]
fn new_tab_opens_the_saved_address(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("newTabUrl", "start.example.org"),
            from_sync: false,
        },
    );
    let before = browser.tab_count();
    browser.keys(cx, "cmd-t");
    assert_eq!(browser.tab_count(), before + 1);
    let state = browser.state();
    let active = state
        .active_tab(browser.window.as_str())
        .expect("an active tab");
    assert_eq!(active.url, "https://start.example.org");
}

#[gpui::test]
fn the_thumb_sits_on_the_selected_pill(cx: &mut TestAppContext) {
    let (_host, handle) = settings(cx, |host| add_profiles(host, &["Work", "Side"]));
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    for _ in 0..3 {
        visual.run_until_parked();
        handle
            .update(&mut visual, |_, window, _| window.refresh())
            .expect("open");
    }
    visual.run_until_parked();
    let thumb = visual.debug_bounds("profile-thumb").expect("the thumb");
    let selected = handle
        .read_with(&visual, |view, _| {
            crate::settings::panes::selected_profile(view)
        })
        .expect("open")
        .expect("a selected profile");
    let pill = visual
        .debug_bounds(pill(&selected))
        .expect("the selected pill");
    assert_eq!(thumb.origin, pill.origin);
    assert_eq!(thumb.size.width, pill.size.width);
}

#[gpui::test]
fn profile_settings_from_a_profile_menu_shows_that_profile(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, |host| add_profiles(host, &["Work"]));
    let state = host.store().snapshot();
    let work = state
        .profile_order
        .iter()
        .find(|id| state.profile(id.as_str()).is_some_and(|p| p.name == "Work"))
        .cloned()
        .expect("the Work profile");
    let shown = |cx: &mut TestAppContext| {
        handle
            .read_with(cx, |view, _| crate::settings::panes::selected_profile(view))
            .expect("open")
    };
    assert_ne!(shown(cx), Some(work.clone()));
    let menu = crate::profiles::menu::profile_item_menu(&state, &work, None);
    let Some(crate::popovers::context_menu::MenuEntry::Item(item)) =
        crate::popovers::context_menu::find(&menu, &["Profile Settings…"])
    else {
        panic!("no Profile Settings… item");
    };
    let shared: Arc<dyn UiHost> = host;
    cx.update(|cx| {
        for msg in item.msgs.clone() {
            msg.deliver(shared.as_ref(), None, cx);
        }
    });
    cx.run_until_parked();
    assert_eq!(shown(cx), Some(work), "Settings showed another profile");
}

#[gpui::test]
fn dragging_the_settings_noise_slider_keeps_full_grain_on_the_inactive_browser_sidebar(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let second_window = browser
        .host
        .open_window(WindowKind::Main, Some("https://example.com/second"))
        .expect("a second browser window");
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let second_handle = cx
        .update(|cx| {
            crate::open_browser_window(
                shared.clone(),
                crate::OpenWindowTarget {
                    window_id: second_window,
                    ..crate::OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("second browser open")
        .downcast::<crate::window::browser_window::BrowserWindowView>()
        .expect("a second browser window view");
    let profile = browser.state().profile_order[0].clone();
    let settings_handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
    VisualTestContext::from_window(second_handle.into(), cx).deactivate_window();
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(settings_handle.into(), cx);
    visual.update(|window, _| window.activate_window());
    let pane = visual
        .debug_bounds("settings-pane:Profiles")
        .expect("the Profiles pane is listed");
    visual.simulate_click(pane.center(), Modifiers::none());
    visual.run_until_parked();

    let content = visual
        .debug_bounds("settings-card")
        .expect("the settings card");
    visual.simulate_event(ScrollEvent {
        position: content.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-450.))),
        ..ScrollEvent::default()
    });
    visual.run_until_parked();

    let slider = visual
        .debug_bounds("settings-theme-noise")
        .expect("the Noise slider in Settings");
    let start = point(slider.left() + px(8.), slider.center().y);
    let end = point(slider.right() - px(2.), slider.center().y);
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let redraw_both = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        second_handle
            .update(cx, |_, window, _| window.refresh())
            .expect("second open");
        cx.run_until_parked();
    };
    let intensities = |cx: &mut TestAppContext| {
        let first = browser.view(cx, |view| {
            view.backdrop
                .shown()
                .map_or(0.0, |spec| spec.grain_intensity)
        });
        let second = second_handle
            .read_with(cx, |view, _| {
                view.backdrop
                    .shown()
                    .map_or(0.0, |spec| spec.grain_intensity)
            })
            .expect("second open");
        (first, second)
    };
    redraw_both(cx);

    let stored_grain = browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref())
        .map_or(0.0, |t| t.look.grain);
    assert!(
        stored_grain > 0.9,
        "dragging Noise right sets stored grain near 1.0, got {stored_grain}"
    );
    let (full_first, full_second) = intensities(cx);
    assert!(
        full_first > 0.7 && full_second > 0.7,
        "both themed browser windows hold full grain while Settings Profiles is active, got ({full_first}, {full_second})"
    );

    let general = visual
        .debug_bounds("settings-pane:General")
        .expect("the General pane is listed");
    visual.simulate_click(general.center(), Modifiers::none());
    visual.run_until_parked();
    redraw_both(cx);
    let (general_first, general_second) = intensities(cx);
    if !crate::window::keeps_key_look() {
        assert!(
            general_first < full_first * 0.5 && general_second < full_second * 0.5,
            "leaving Profiles releases the key-look hold on both windows: ({general_first}, {general_second}) vs ({full_first}, {full_second})"
        );
    }

    let profiles_again = visual
        .debug_bounds("settings-pane:Profiles")
        .expect("the Profiles pane is listed");
    visual.simulate_click(profiles_again.center(), Modifiers::none());
    visual.run_until_parked();
    redraw_both(cx);
    let (reheld_first, reheld_second) = intensities(cx);
    assert!(
        reheld_first > 0.7 && reheld_second > 0.7,
        "returning to Profiles re-acquires the hold on both windows: ({reheld_first}, {reheld_second})"
    );

    visual.deactivate_window();
    visual.run_until_parked();
    redraw_both(cx);
    let (blurred_first, blurred_second) = intensities(cx);
    if !crate::window::keeps_key_look() {
        assert!(
            blurred_first < full_first * 0.5 && blurred_second < full_second * 0.5,
            "losing Settings focus releases the hold on both windows: ({blurred_first}, {blurred_second})"
        );
    }

    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    redraw_both(cx);
    let (refocused_first, refocused_second) = intensities(cx);
    assert!(
        refocused_first > 0.7 && refocused_second > 0.7,
        "refocusing Settings on Profiles re-acquires the hold: ({refocused_first}, {refocused_second})"
    );

    visual.update(|window, _| window.remove_window());
    cx.run_until_parked();
    redraw_both(cx);
    let (closed_first, closed_second) = intensities(cx);
    if !crate::window::keeps_key_look() {
        assert!(
            closed_first < full_first * 0.5 && closed_second < full_second * 0.5,
            "closing Settings releases the hold on both windows: ({closed_first}, {closed_second})"
        );
    }
}

#[gpui::test]
fn personalize_noise_slider_updates_active_dark_look_on_dual_look_themes(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", "dark")
                .set("spacesFollowAppearance", false),
            from_sync: false,
        });
        let profile = host.store().snapshot().profile_order[0].clone();
        let dual: ardia_theme::ProfileTheme = serde_json::from_value(serde_json::json!({
            "mode": "dark",
            "intensity": 0.7, "grain": 0.0, "texture": "grain", "translucency": 0.0,
            "stops": [{"color": {"r": 0.7, "g": 0.8, "b": 0.9, "a": 1}, "x": 0.5, "y": 0.5}],
            "dark": {
                "intensity": 0.7, "grain": 0.0, "texture": "grain", "translucency": 0.0,
                "stops": [{"color": {"r": 0.15, "g": 0.18, "b": 0.28, "a": 1}, "x": 0.5, "y": 0.5}]
            }
        }))
        .expect("dual-look theme");
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(Some(Arc::new(dual))),
                ..Default::default()
            },
        });
    });
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);

    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let button = visual
        .debug_bounds("ntp-customize")
        .expect("Personalize button on New Tab page");
    visual.simulate_click(button.center(), Modifiers::none());
    visual.run_until_parked();

    let noise_id = format!("personalize-theme:{}-noise", browser.window.as_str());
    let slider = visual
        .update(|window, _| window.debug_bounds(&noise_id))
        .expect("Personalize Noise slider");
    let end = point(slider.right() - px(2.), slider.center().y);
    visual.simulate_click(end, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);

    let profile = browser.state().profile_order[0].clone();
    let dark_grain = browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref())
        .and_then(|t| t.dark.as_ref())
        .map_or(0.0, |d| d.grain);
    assert!(
        dark_grain > 0.9,
        "Personalize updates the active dark look grain, got {dark_grain}"
    );
    let shown_grain = browser.view(cx, |view| {
        view.backdrop
            .shown()
            .map_or(0.0, |spec| spec.grain_intensity)
    });
    assert!(
        shown_grain > 0.7,
        "sidebar backdrop reflects updated dark-look grain, got {shown_grain}"
    );
}

#[gpui::test]
fn personalize_dual_look_with_bright_dark_look_still_edits_dark_look(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", "dark")
                .set("spacesFollowAppearance", true),
            from_sync: false,
        });
        let profile = host.store().snapshot().profile_order[0].clone();
        let dual: ardia_theme::ProfileTheme = serde_json::from_value(serde_json::json!({
            "mode": "auto",
            "intensity": 0.7, "grain": 0.0, "texture": "grain", "translucency": 0.0,
            "stops": [{"color": {"r": 0.25, "g": 0.35, "b": 0.55, "a": 1}, "x": 0.5, "y": 0.5}],
            "dark": {
                "intensity": 1.0, "grain": 0.0, "texture": "grain", "translucency": 0.0,
                "stops": [{"color": {"r": 0.96, "g": 0.96, "b": 0.96, "a": 1}, "x": 0.5, "y": 0.5}]
            }
        }))
        .expect("dual-look theme with bright dark look");
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(Some(Arc::new(dual))),
                ..Default::default()
            },
        });
    });
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    assert!(
        !browser.view(cx, |view| view.look().dark),
        "bright dark look flips chrome readability to light while app_dark stays dark"
    );

    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let button = visual
        .debug_bounds("ntp-customize")
        .expect("Personalize button on New Tab page");
    visual.simulate_click(button.center(), Modifiers::none());
    visual.run_until_parked();

    let noise_id = format!("personalize-theme:{}-noise", browser.window.as_str());
    let slider = visual
        .update(|window, _| window.debug_bounds(&noise_id))
        .expect("Personalize Noise slider");
    let end = point(slider.right() - px(2.), slider.center().y);
    visual.simulate_click(end, Modifiers::none());
    visual.run_until_parked();

    let profile = browser.state().profile_order[0].clone();
    let stored = browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref())
        .cloned()
        .expect("stored dual-look theme");
    let dark_grain = stored.dark.as_ref().map_or(0.0, |d| d.grain);
    assert!(
        dark_grain > 0.9,
        "Personalize edits stored.dark even when readability falls back to light, got {dark_grain}"
    );
    assert_eq!(
        stored.look.grain, 0.0,
        "Personalize leaves hidden stored.look untouched"
    );
}

#[gpui::test]
fn personalize_texture_menu_merges_against_live_store_state(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.hold_menus();
        let profile = host.store().snapshot().profile_order[0].clone();
        let mut initial = crate::theme_editor::preset_starting_theme(
            ardia_theme::ProfileColor::Plum.spec().swatch,
        );
        initial.look.grain = 0.25;
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(Some(Arc::new(initial))),
                ..Default::default()
            },
        });
    });
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);

    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let button = visual
        .debug_bounds("ntp-customize")
        .expect("Personalize button on New Tab page");
    visual.simulate_click(button.center(), Modifiers::none());
    visual.run_until_parked();

    let texture_id = format!("personalize-theme:{}-texture", browser.window.as_str());
    let texture_button = visual
        .update(|window, _| window.debug_bounds(&texture_id))
        .expect("Personalize texture button");
    visual.simulate_click(texture_button.center(), Modifiers::none());
    visual.run_until_parked();

    let profile = browser.state().profile_order[0].clone();
    let mut synced = browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref())
        .cloned()
        .expect("theme before sync");
    synced.look.grain = 0.85;
    browser.host.dispatch(Action::UpdateProfile {
        profile: profile.clone(),
        patch: ProfilePatch {
            theme: Some(Some(Arc::new(synced))),
            ..Default::default()
        },
    });
    visual.run_until_parked();

    assert!(browser.host.resolve_menu(Some("tweed".to_owned())));
    visual.run_until_parked();

    let updated = browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref())
        .cloned()
        .expect("updated theme");
    assert_eq!(updated.look.texture, ardia_theme::ThemeTexture::Tweed);
    assert!(
        (updated.look.grain - 0.85).abs() < 1e-5,
        "concurrent sync edit to grain is preserved when texture menu resolves, got {}",
        updated.look.grain
    );
}

#[gpui::test]
fn floating_sidebar_holds_active_vibrancy_during_theme_key_look_hold(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        let profile = host.store().snapshot().profile_order[0].clone();
        let mut themed = crate::theme_editor::preset_starting_theme(
            ardia_theme::ProfileColor::Plum.spec().swatch,
        );
        themed.look.grain = 1.0;
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(Some(Arc::new(themed))),
                ..Default::default()
            },
        });
    });
    VisualTestContext::from_window(browser.handle.into(), cx).set_composites_visual_effects(true);
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.dock.snap(0.0))
        .expect("open");
    browser.redraw(cx);
    let mut browser_visual = VisualTestContext::from_window(browser.handle.into(), cx);
    browser_visual.simulate_mouse_move(point(px(300.), px(400.)), None, Modifiers::none());
    browser_visual.simulate_mouse_move(point(px(1.), px(400.)), None, Modifiers::none());
    browser_visual.run_until_parked();
    browser
        .handle
        .update(cx, |view, _, _| view.peek.snap(1.0))
        .expect("open");
    browser.redraw(cx);

    let shared: Arc<dyn UiHost> = browser.host.clone();
    let settings_handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
    cx.run_until_parked();
    let mut settings_visual = VisualTestContext::from_window(settings_handle.into(), cx);
    settings_visual.update(|window, _| window.activate_window());
    let profiles = settings_visual
        .debug_bounds("settings-pane:Profiles")
        .expect("Profiles pane");
    settings_visual.simulate_click(profiles.center(), Modifiers::none());
    settings_visual.run_until_parked();

    let peek_state = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        let panel = browser.bounds(cx, "peek-sidebar").expect("peek sidebar");
        cx.update_window(browser.handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scale = window.scale_factor();
            let near =
                |a: gpui::ScaledPixels, b: gpui::Pixels| (a.0 / scale - f32::from(b)).abs() <= 1.0;
            window
                .rendered_scene()
                .visual_effect_regions
                .iter()
                .find(|region| {
                    near(region.bounds.origin.x, panel.origin.x)
                        && near(region.bounds.origin.y, panel.origin.y)
                        && near(region.bounds.size.width, panel.size.width)
                        && near(region.bounds.size.height, panel.size.height)
                })
                .map(|region| region.state)
                .expect("floating sidebar visual effect region")
        })
        .expect("browser open")
    };

    assert_eq!(peek_state(cx), gpui::VisualEffectState::Active);

    let general = settings_visual
        .debug_bounds("settings-pane:General")
        .expect("General pane");
    settings_visual.simulate_click(general.center(), Modifiers::none());
    settings_visual.run_until_parked();

    if !crate::window::keeps_key_look() {
        assert_eq!(
            peek_state(cx),
            gpui::VisualEffectState::FollowsWindowActiveState
        );
    }
}

#[gpui::test]
fn clicking_noise_at_zero_on_untouched_preset_does_not_mark_theme_cleared(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    assert!(
        browser
            .state()
            .profile(profile.as_str())
            .unwrap()
            .theme
            .is_none()
    );
    assert!(
        !browser
            .state()
            .profile(profile.as_str())
            .unwrap()
            .theme_cleared
    );

    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let button = visual
        .debug_bounds("ntp-customize")
        .expect("Personalize button");
    visual.simulate_click(button.center(), Modifiers::none());
    visual.run_until_parked();

    let noise_id = format!("personalize-theme:{}-noise", browser.window.as_str());
    let slider = visual
        .update(|window, _| window.debug_bounds(&noise_id))
        .expect("Personalize Noise slider");
    let zero = point(slider.left() + px(1.), slider.center().y);
    visual.simulate_click(zero, Modifiers::none());
    visual.run_until_parked();

    let after_personalize = browser.state().profile(profile.as_str()).cloned().unwrap();
    assert!(after_personalize.theme.is_none());
    assert!(
        !after_personalize.theme_cleared,
        "clicking Noise at 0 in Personalize must not mark an untouched preset as theme_cleared"
    );

    let shared: Arc<dyn UiHost> = browser.host.clone();
    let settings_handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    let mut settings_visual = VisualTestContext::from_window(settings_handle.into(), cx);
    let profiles = settings_visual
        .debug_bounds("settings-pane:Profiles")
        .expect("Profiles pane");
    settings_visual.simulate_click(profiles.center(), Modifiers::none());
    settings_visual.run_until_parked();
    let content = settings_visual
        .debug_bounds("settings-card")
        .expect("settings card");
    settings_visual.simulate_event(ScrollEvent {
        position: content.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-450.))),
        ..ScrollEvent::default()
    });
    settings_visual.run_until_parked();
    let settings_slider = settings_visual
        .debug_bounds("settings-theme-noise")
        .expect("Settings Noise slider");
    settings_visual.simulate_click(
        point(settings_slider.left() + px(1.), settings_slider.center().y),
        Modifiers::none(),
    );
    settings_visual.run_until_parked();

    let after_settings = browser.state().profile(profile.as_str()).cloned().unwrap();
    assert!(after_settings.theme.is_none());
    assert!(
        !after_settings.theme_cleared,
        "clicking Noise at 0 in Settings must not mark an untouched preset as theme_cleared"
    );
}

#[gpui::test]
fn returning_noise_slider_to_zero_before_redraw_clears_just_saved_theme(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);

    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let button = visual
        .debug_bounds("ntp-customize")
        .expect("Personalize button");
    visual.simulate_click(button.center(), Modifiers::none());
    visual.run_until_parked();

    let noise_id = format!("personalize-theme:{}-noise", browser.window.as_str());
    let slider = visual
        .update(|window, _| window.debug_bounds(&noise_id))
        .expect("Personalize Noise slider");
    let high = point(slider.right() - px(2.), slider.center().y);
    let zero = point(slider.left() + px(1.), slider.center().y);
    let host = browser.host.clone();
    let profile_check = profile.clone();
    visual.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position: high,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        assert!(
            host.store()
                .snapshot()
                .profile(profile_check.as_str())
                .and_then(|p| p.theme.as_ref())
                .is_some(),
            "moving Personalize Noise above 0 saves a theme immediately"
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                position: zero,
                modifiers: Modifiers::none(),
                pressed_button: Some(MouseButton::Left),
            }),
            cx,
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position: zero,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
            }),
            cx,
        );
    });
    visual.run_until_parked();
    assert!(
        browser
            .state()
            .profile(profile.as_str())
            .and_then(|p| p.theme.as_ref())
            .is_none(),
        "returning Personalize Noise to 0 before redraw clears the just-saved theme"
    );

    let shared: Arc<dyn UiHost> = browser.host.clone();
    let settings_handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    let mut settings_visual = VisualTestContext::from_window(settings_handle.into(), cx);
    let profiles = settings_visual
        .debug_bounds("settings-pane:Profiles")
        .expect("Profiles pane");
    settings_visual.simulate_click(profiles.center(), Modifiers::none());
    settings_visual.run_until_parked();
    let content = settings_visual
        .debug_bounds("settings-card")
        .expect("settings card");
    settings_visual.simulate_event(ScrollEvent {
        position: content.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-450.))),
        ..ScrollEvent::default()
    });
    settings_visual.run_until_parked();
    let settings_slider = settings_visual
        .debug_bounds("settings-theme-noise")
        .expect("Settings Noise slider");
    let settings_high = point(settings_slider.right() - px(2.), settings_slider.center().y);
    let settings_zero = point(settings_slider.left() + px(1.), settings_slider.center().y);
    let host = browser.host.clone();
    let profile_check = profile.clone();
    settings_visual.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position: settings_high,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        assert!(
            host.store()
                .snapshot()
                .profile(profile_check.as_str())
                .and_then(|p| p.theme.as_ref())
                .is_some(),
            "moving Settings Noise above 0 saves a theme immediately"
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                position: settings_zero,
                modifiers: Modifiers::none(),
                pressed_button: Some(MouseButton::Left),
            }),
            cx,
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position: settings_zero,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
            }),
            cx,
        );
    });
    settings_visual.run_until_parked();
    assert!(
        browser
            .state()
            .profile(profile.as_str())
            .and_then(|p| p.theme.as_ref())
            .is_none(),
        "returning Settings Noise to 0 before redraw clears the just-saved theme"
    );
}

#[gpui::test]
fn texture_menu_follows_live_window_appearance_after_system_switch(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.hold_menus();
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", "auto")
                .set("spacesFollowAppearance", true),
            from_sync: false,
        });
        let profile = host.store().snapshot().profile_order[0].clone();
        let dual: ardia_theme::ProfileTheme = serde_json::from_value(serde_json::json!({
            "mode": "auto",
            "intensity": 0.7, "grain": 0.4, "texture": "grain", "translucency": 0.0,
            "stops": [{"color": {"r": 0.7, "g": 0.8, "b": 0.9, "a": 1}, "x": 0.5, "y": 0.5}],
            "dark": {
                "intensity": 0.7, "grain": 0.4, "texture": "grain", "translucency": 0.0,
                "stops": [{"color": {"r": 0.15, "g": 0.18, "b": 0.28, "a": 1}, "x": 0.5, "y": 0.5}]
            }
        }))
        .expect("dual-look auto theme");
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(Some(Arc::new(dual))),
                ..Default::default()
            },
        });
    });
    let profile = browser.state().profile_order[0].clone();
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);

    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_appearance_change(gpui::WindowAppearance::Light);
    let button = visual
        .debug_bounds("ntp-customize")
        .expect("Personalize button");
    visual.simulate_click(button.center(), Modifiers::none());
    visual.run_until_parked();

    let texture_id = format!("personalize-theme:{}-texture", browser.window.as_str());
    let texture_button = visual
        .update(|window, _| window.debug_bounds(&texture_id))
        .expect("Personalize texture button");
    visual.simulate_click(texture_button.center(), Modifiers::none());
    visual.run_until_parked();

    visual.simulate_appearance_change(gpui::WindowAppearance::Dark);
    assert!(browser.host.resolve_menu(Some("tweed".to_owned())));
    visual.run_until_parked();

    let after_personalize = browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref())
        .cloned()
        .expect("dual theme after Personalize pick");
    assert_eq!(
        after_personalize.dark.as_ref().map(|d| d.texture),
        Some(ardia_theme::ThemeTexture::Tweed),
        "Personalize texture pick targets dark look after system switches Light -> Dark"
    );
    assert_eq!(
        after_personalize.look.texture,
        ardia_theme::ThemeTexture::Grain,
        "Personalize leaves light look untouched after switching to Dark"
    );

    let shared: Arc<dyn UiHost> = browser.host.clone();
    let settings_handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    let mut settings_visual = VisualTestContext::from_window(settings_handle.into(), cx);
    settings_visual.simulate_appearance_change(gpui::WindowAppearance::Light);
    let profiles = settings_visual
        .debug_bounds("settings-pane:Profiles")
        .expect("Profiles pane");
    settings_visual.simulate_click(profiles.center(), Modifiers::none());
    settings_visual.run_until_parked();
    let content = settings_visual
        .debug_bounds("settings-card")
        .expect("settings card");
    settings_visual.simulate_event(ScrollEvent {
        position: content.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-450.))),
        ..ScrollEvent::default()
    });
    settings_visual.run_until_parked();
    let settings_texture = settings_visual
        .debug_bounds("settings-theme-texture")
        .expect("Settings texture button");
    settings_visual.simulate_click(settings_texture.center(), Modifiers::none());
    settings_visual.run_until_parked();

    settings_visual.simulate_appearance_change(gpui::WindowAppearance::Dark);
    assert!(browser.host.resolve_menu(Some("denim".to_owned())));
    settings_visual.run_until_parked();

    let after_settings = browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref())
        .cloned()
        .expect("dual theme after Settings pick");
    assert_eq!(
        after_settings.dark.as_ref().map(|d| d.texture),
        Some(ardia_theme::ThemeTexture::Denim),
        "Settings texture pick targets dark look after system switches Light -> Dark"
    );
    assert_eq!(
        after_settings.look.texture,
        ardia_theme::ThemeTexture::Grain,
        "Settings leaves light look untouched after switching to Dark"
    );
}

#[gpui::test]
fn clicking_noise_at_zero_before_redraw_preserves_newly_synced_theme(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut synced =
        crate::theme_editor::preset_starting_theme(ardia_theme::ProfileColor::Plum.spec().swatch);
    synced.look.grain = 0.65;
    synced.look.texture = ardia_theme::ThemeTexture::Tweed;
    let synced = Arc::new(synced);

    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let button = visual
        .debug_bounds("ntp-customize")
        .expect("Personalize button");
    visual.simulate_click(button.center(), Modifiers::none());
    visual.run_until_parked();

    let noise_id = format!("personalize-theme:{}-noise", browser.window.as_str());
    let slider = visual
        .update(|window, _| window.debug_bounds(&noise_id))
        .expect("Personalize Noise slider");
    let zero = point(slider.left() + px(1.), slider.center().y);
    let host = browser.host.clone();
    let profile_sync = profile.clone();
    let synced_personalize = Arc::clone(&synced);
    visual.update(|window, cx| {
        host.dispatch(Action::UpdateProfile {
            profile: profile_sync,
            patch: ProfilePatch {
                theme: Some(Some(synced_personalize)),
                ..Default::default()
            },
        });
        window.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position: zero,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position: zero,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
            }),
            cx,
        );
    });
    visual.run_until_parked();
    let after_personalize = browser.state().profile(profile.as_str()).cloned().unwrap();
    assert_eq!(
        after_personalize.theme.as_deref(),
        Some(synced.as_ref()),
        "clicking Noise at 0 in Personalize before redraw must preserve a newly synced theme"
    );
    assert!(!after_personalize.theme_cleared);

    browser.host.dispatch(Action::UpdateProfile {
        profile: profile.clone(),
        patch: ProfilePatch {
            theme: Some(None),
            ..Default::default()
        },
    });
    cx.run_until_parked();

    let shared: Arc<dyn UiHost> = browser.host.clone();
    let settings_handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    let mut settings_visual = VisualTestContext::from_window(settings_handle.into(), cx);
    let profiles = settings_visual
        .debug_bounds("settings-pane:Profiles")
        .expect("Profiles pane");
    settings_visual.simulate_click(profiles.center(), Modifiers::none());
    settings_visual.run_until_parked();
    let content = settings_visual
        .debug_bounds("settings-card")
        .expect("settings card");
    settings_visual.simulate_event(ScrollEvent {
        position: content.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-450.))),
        ..ScrollEvent::default()
    });
    settings_visual.run_until_parked();
    let settings_slider = settings_visual
        .debug_bounds("settings-theme-noise")
        .expect("Settings Noise slider");
    let settings_zero = point(settings_slider.left() + px(1.), settings_slider.center().y);
    let host = browser.host.clone();
    let profile_sync = profile.clone();
    let synced_settings = Arc::clone(&synced);
    settings_visual.update(|window, cx| {
        host.dispatch(Action::UpdateProfile {
            profile: profile_sync,
            patch: ProfilePatch {
                theme: Some(Some(synced_settings)),
                ..Default::default()
            },
        });
        window.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position: settings_zero,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position: settings_zero,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
            }),
            cx,
        );
    });
    settings_visual.run_until_parked();
    let after_settings = browser.state().profile(profile.as_str()).cloned().unwrap();
    assert_eq!(
        after_settings.theme.as_deref(),
        Some(synced.as_ref()),
        "clicking Noise at 0 in Settings before redraw must preserve a newly synced theme"
    );
    assert!(!after_settings.theme_cleared);

    let mut tweed =
        crate::theme_editor::preset_starting_theme(ardia_theme::ProfileColor::Plum.spec().swatch);
    tweed.look.grain = 0.0;
    tweed.look.texture = ardia_theme::ThemeTexture::Tweed;
    let mut synced_denim =
        crate::theme_editor::preset_starting_theme(ardia_theme::ProfileColor::Plum.spec().swatch);
    synced_denim.look.grain = 0.55;
    synced_denim.look.texture = ardia_theme::ThemeTexture::Denim;
    let synced_denim = Arc::new(synced_denim);

    browser.host.dispatch(Action::UpdateProfile {
        profile: profile.clone(),
        patch: ProfilePatch {
            theme: Some(Some(Arc::new(tweed))),
            ..Default::default()
        },
    });
    settings_visual.run_until_parked();
    let settings_slider = settings_visual
        .debug_bounds("settings-theme-noise")
        .expect("Settings Noise slider for Tweed");
    let settings_zero = point(settings_slider.left() + px(1.), settings_slider.center().y);
    let host = browser.host.clone();
    let profile_sync = profile.clone();
    let synced_tweed_settings = Arc::clone(&synced_denim);
    settings_visual.update(|window, cx| {
        host.dispatch(Action::UpdateProfile {
            profile: profile_sync,
            patch: ProfilePatch {
                theme: Some(Some(synced_tweed_settings)),
                ..Default::default()
            },
        });
        window.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position: settings_zero,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position: settings_zero,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: 1,
            }),
            cx,
        );
    });
    settings_visual.run_until_parked();
    let after_tweed = browser.state().profile(profile.as_str()).cloned().unwrap();
    assert_eq!(
        after_tweed.theme.as_deref(),
        Some(synced_denim.as_ref()),
        "clicking Noise at 0 on a custom Tweed theme before redraw must preserve a newly synced theme"
    );
    assert!(!after_tweed.theme_cleared);
}
