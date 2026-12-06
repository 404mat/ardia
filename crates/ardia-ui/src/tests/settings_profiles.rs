use std::sync::Arc;

use ardia_state::actions::ProfilePatch;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId};
use ardia_theme::{ProfileColor, ProfileTheme, ThemeTexture};
use gpui::{
    AppContext as _, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
    WindowAppearance, WindowHandle, point, px,
};

use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::tests::support::Browser;
use crate::{UiHost, bind_global_keybindings, open_settings_window};

fn bounds(v: &mut VisualTestContext, sel: &str) -> Bounds<Pixels> {
    v.update(|w, _| w.debug_bounds(sel))
        .unwrap_or_else(|| panic!("{sel}"))
}

fn click_at(v: &mut VisualTestContext, pos: Point<Pixels>) {
    v.simulate_click(pos, Modifiers::none());
    v.run_until_parked();
}

fn click(v: &mut VisualTestContext, sel: &str) {
    let pos = bounds(v, sel).center();
    click_at(v, pos);
}

fn scroll_card(v: &mut VisualTestContext, dy: f32) {
    let position = bounds(v, "settings-card").center();
    v.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        ..Default::default()
    });
    v.run_until_parked();
}

fn open_settings(
    host: &Arc<MockUiHost>,
    cx: &mut TestAppContext,
    profiles: bool,
    scroll_y: Option<f32>,
) -> (WindowHandle<SettingsWindowView>, VisualTestContext) {
    let shared: Arc<dyn UiHost> = host.clone();
    let h = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("settings view");
    cx.run_until_parked();
    let mut v = VisualTestContext::from_window(h.into(), cx);
    if profiles {
        click(&mut v, "settings-pane:Profiles");
    }
    if let Some(dy) = scroll_y {
        scroll_card(&mut v, dy);
    }
    (h, v)
}

fn settings(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&MockUiHost),
) -> (
    Arc<MockUiHost>,
    WindowHandle<SettingsWindowView>,
    VisualTestContext,
) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("main");
    prepare(&host);
    let (h, v) = open_settings(&host, cx, true, None);
    (host, h, v)
}

fn first_profile(host: &MockUiHost) -> ProfileId {
    host.store().snapshot().profile_order[0].clone()
}

fn set_appearance(host: &MockUiHost, appearance: &str, follow: bool) {
    let patch = SettingsPatch::new()
        .set("appearance", appearance)
        .set("spacesFollowAppearance", follow);
    host.dispatch(Action::UpdateSettings {
        patch,
        from_sync: false,
    });
}

fn set_theme(host: &MockUiHost, profile: &ProfileId, theme: Option<Arc<ProfileTheme>>) {
    let patch = ProfilePatch {
        theme: Some(theme),
        ..Default::default()
    };
    host.dispatch(Action::UpdateProfile {
        profile: profile.clone(),
        patch,
    });
}

fn theme_of(host: &MockUiHost, profile: &ProfileId) -> Option<ProfileTheme> {
    host.store()
        .snapshot()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref())
        .cloned()
}

fn plum_theme(grain: f64, texture: ThemeTexture) -> Arc<ProfileTheme> {
    let mut t = crate::theme_editor::preset_starting_theme(ProfileColor::Plum.spec().swatch);
    t.look.grain = grain;
    t.look.texture = texture;
    Arc::new(t)
}

fn dual_theme(mode: &str, grain: f32, l: [f32; 3], d: [f32; 3], di: f32) -> Arc<ProfileTheme> {
    let stop = |c: [f32; 3]| serde_json::json!([{"color": {"r": c[0], "g": c[1], "b": c[2], "a": 1}, "x": 0.5, "y": 0.5}]);
    Arc::new(
        serde_json::from_value(serde_json::json!({
            "mode": mode, "intensity": 0.7, "grain": grain, "texture": "grain", "translucency": 0.0,
            "stops": stop(l),
            "dark": {"intensity": di, "grain": grain, "texture": "grain", "translucency": 0.0, "stops": stop(d)}
        }))
        .expect("dual theme"),
    )
}

fn open_personalize(b: &Browser, cx: &mut TestAppContext) -> VisualTestContext {
    b.keys(cx, "cmd-t");
    b.redraw(cx);
    let mut v = VisualTestContext::from_window(b.handle.into(), cx);
    click(&mut v, "ntp-customize");
    v
}

fn personalize_bounds(v: &mut VisualTestContext, b: &Browser, suffix: &str) -> Bounds<Pixels> {
    bounds(
        v,
        &format!("personalize-theme:{}-{suffix}", b.window.as_str()),
    )
}

fn add_profiles(host: &MockUiHost, names: &[&str]) {
    for &name in names {
        host.dispatch(Action::CreateProfile {
            name: name.to_owned(),
            color: None,
            icon: None,
        });
    }
}

fn order_names(host: &MockUiHost) -> Vec<String> {
    let s = host.store().snapshot();
    s.profile_order
        .iter()
        .filter_map(|id| s.profile(id.as_str()).map(|p| p.name.clone()))
        .collect()
}

fn mouse_event(kind: u8, position: Point<Pixels>) -> PlatformInput {
    let (modifiers, button) = (Modifiers::none(), MouseButton::Left);
    match kind {
        0 => PlatformInput::MouseDown(MouseDownEvent {
            position,
            modifiers,
            button,
            click_count: 1,
            first_mouse: false,
        }),
        1 => PlatformInput::MouseMove(MouseMoveEvent {
            position,
            modifiers,
            pressed_button: Some(button),
        }),
        _ => PlatformInput::MouseUp(MouseUpEvent {
            position,
            modifiers,
            button,
            click_count: 1,
        }),
    }
}

#[gpui::test]
fn keeping_the_readable_theme_does_not_widen_the_profile_editor(cx: &mut TestAppContext) {
    let (host, _h, mut v) = settings(cx, |h| set_appearance(h, "dark", false));
    let profile = first_profile(&host);
    let apply = |mode| {
        let t: ProfileTheme = serde_json::from_value(serde_json::json!({
            "intensity": 1, "grain": 0, "translucency": 0, "mode": mode,
            "stops": [{"color": {"r": 0.357, "g": 0.851, "b": 0.510, "a": 1}, "x": 0.28, "y": 0.6}]
        }))
        .expect("bright green");
        set_theme(&host, &profile, Some(Arc::new(t)));
    };
    apply("light");
    v.run_until_parked();
    scroll_card(&mut v, -415.);
    let light = bounds(&mut v, "theme-preview");
    assert!(v.debug_bounds("theme-mode-note").is_none());

    apply("dark");
    v.run_until_parked();
    let (fb, ed, note, page) = (
        bounds(&mut v, "theme-preview"),
        bounds(&mut v, "theme-editor"),
        bounds(&mut v, "theme-mode-note"),
        bounds(&mut v, "theme-preview-page"),
    );
    assert!(
        light.size.width == fb.size.width && fb.right() <= ed.right() && note.right() <= ed.right()
    );
    assert!(page.left() > fb.left() && page.right() < fb.right() && note.top() > fb.bottom());
}

#[gpui::test]
fn profile_pills_align_pick_jump_from_menu_and_reorder(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |h| add_profiles(h, &["Work", "Side"]));
    for _ in 0..3 {
        v.run_until_parked();
        handle.update(&mut v, |_, w, _| w.refresh()).expect("open");
    }
    v.run_until_parked();
    let selected = handle
        .read_with(&v, |view, _| crate::settings::panes::selected_profile(view))
        .expect("open")
        .expect("selected");
    let pill = |id: &ProfileId| format!("profile-pill:{id}");
    let (thumb, sp) = (
        bounds(&mut v, "profile-thumb"),
        bounds(&mut v, &pill(&selected)),
    );
    assert_eq!((thumb.origin, thumb.size.width), (sp.origin, sp.size.width));

    let ids = host.store().snapshot().profile_order.clone();
    let before = order_names(&host);
    click(&mut v, &pill(&ids[1]));
    let picked = handle
        .read_with(cx, |view, _| view.profile.clone())
        .expect("open");
    assert_eq!(
        (picked, order_names(&host)),
        (Some(ids[1].clone()), before.clone())
    );

    let state = host.store().snapshot();
    let menu = crate::profiles::menu::profile_item_menu(&state, &ids[2], None);
    let Some(crate::popovers::context_menu::MenuEntry::Item(item)) =
        crate::popovers::context_menu::find(&menu, &["Profile Settings…"])
    else {
        panic!("no Profile Settings… item");
    };
    let shared: Arc<dyn UiHost> = host.clone();
    cx.update(|cx| {
        for m in item.msgs.clone() {
            m.deliver(shared.as_ref(), None, cx);
        }
    });
    cx.run_until_parked();
    let shown = handle
        .read_with(cx, |view, _| crate::settings::panes::selected_profile(view))
        .expect("open");
    assert_eq!(shown, Some(ids[2].clone()));
    v.run_until_parked();

    let (start, stop_x) = (
        bounds(&mut v, &pill(&ids[2])).center(),
        bounds(&mut v, &pill(&ids[0])).left(),
    );
    v.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    v.run_until_parked();
    let mut x = start.x;
    while x > stop_x {
        x -= px(20.);
        v.simulate_mouse_move(point(x, start.y), MouseButton::Left, Modifiers::none());
        v.run_until_parked();
    }
    v.simulate_mouse_up(point(x, start.y), MouseButton::Left, Modifiers::none());
    v.run_until_parked();
    let after = order_names(&host);
    assert_eq!(
        (after.len(), &after[0], &after[1..]),
        (before.len(), &before[2], &before[..2])
    );
}

#[gpui::test]
fn profile_icon_picker_shared_top_apps_and_new_tab_url(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |h| {
        add_profiles(h, &["Side"]);
        let s = h.store().snapshot();
        h.dispatch(Action::ShareProfileData {
            profile: s.profile_order[1].clone(),
            with: s.profile_order[0].clone(),
        });
    });
    let id = first_profile(&host);
    let snap = || host.store().snapshot();
    click(&mut v, "profile-icon-change");
    let picking = handle
        .read_with(cx, |view, cx| view.people.read(cx).picking_for().cloned())
        .expect("open");
    assert_eq!(picking, Some(id.clone()));
    handle
        .update(cx, |view, _, cx| {
            view.people.update(cx, |l, cx| l.close(cx))
        })
        .expect("open");
    let patch = ProfilePatch {
        icon: Some(Some("🐱".to_owned())),
        ..Default::default()
    };
    host.dispatch(Action::UpdateProfile {
        profile: id.clone(),
        patch,
    });
    v.run_until_parked();
    click(&mut v, "profile-icon-remove");
    assert_eq!(
        snap().profile(id.as_str()).and_then(|p| p.icon.clone()),
        None
    );

    assert!(v.debug_bounds("profile-shared-data").is_some());
    scroll_card(&mut v, -4000.);
    click(&mut v, &format!("toggle:shareTopApps:{id}"));
    assert!(
        snap()
            .profile(id.as_str())
            .is_some_and(|p| p.share_top_apps)
    );

    let browser = Browser::open(cx);
    let patch = SettingsPatch::new().set("newTabUrl", "start.example.org");
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
    let before = browser.tab_count();
    browser.keys(cx, "cmd-t");
    let active_url = browser
        .state()
        .active_tab(browser.window.as_str())
        .expect("active")
        .url
        .clone();
    assert_eq!(
        (browser.tab_count(), active_url.as_str()),
        (before + 1, "https://start.example.org")
    );
}

#[gpui::test]
fn dragging_the_settings_noise_slider_keeps_full_grain_on_the_inactive_browser_sidebar(
    cx: &mut TestAppContext,
) {
    use crate::window::browser_window::BrowserWindowView;
    let browser = Browser::open(cx);
    let second_id = browser
        .host
        .open_window(WindowKind::Main, Some("https://example.com/second"))
        .expect("second");
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let target = crate::OpenWindowTarget {
        window_id: second_id,
        ..Default::default()
    };
    let second = cx
        .update(|cx| crate::open_browser_window(shared, target, cx))
        .expect("open")
        .downcast::<BrowserWindowView>()
        .expect("view");
    let profile = first_profile(&browser.host);
    let (_h, mut v) = open_settings(&browser.host, cx, false, None);
    for w in [browser.handle.into(), second.into()] {
        VisualTestContext::from_window(w, cx).deactivate_window();
    }
    cx.run_until_parked();
    v.update(|w, _| w.activate_window());
    click(&mut v, "settings-pane:Profiles");
    scroll_card(&mut v, -450.);

    let s = bounds(&mut v, "settings-theme-noise");
    let (a, b) = (
        point(s.left() + px(8.), s.center().y),
        point(s.right() - px(2.), s.center().y),
    );
    v.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
    v.run_until_parked();

    let grain = |view: &BrowserWindowView| view.backdrop.shown().map_or(0.0, |s| s.grain_intensity);
    let intensities = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        second.update(cx, |_, w, _| w.refresh()).expect("open");
        cx.run_until_parked();
        (
            browser.view(cx, grain),
            second.read_with(cx, |v, _| grain(v)).expect("open"),
        )
    };
    assert!(theme_of(&browser.host, &profile).map_or(0.0, |t| t.look.grain) > 0.9);
    let full = intensities(cx);
    assert!(full.0 > 0.7 && full.1 > 0.7, "{full:?}");

    for step in 0..5 {
        match step {
            0 => click(&mut v, "settings-pane:General"),
            1 => click(&mut v, "settings-pane:Profiles"),
            2 => v.deactivate_window(),
            3 => v.update(|w, _| w.activate_window()),
            _ => v.update(|w, _| w.remove_window()),
        }
        cx.run_until_parked();
        let (x, y) = intensities(cx);
        if step == 1 || step == 3 {
            assert!(x > 0.7 && y > 0.7, "step {step}: ({x}, {y})");
        } else if !crate::window::keeps_key_look() {
            assert!(
                x < full.0 * 0.5 && y < full.1 * 0.5,
                "step {step}: ({x}, {y}) vs {full:?}"
            );
        }
    }
}

#[gpui::test]
fn personalize_noise_slider_updates_active_dark_look_on_dual_look_themes(cx: &mut TestAppContext) {
    let cases = [
        (false, "dark", [0.7, 0.8, 0.9], [0.15, 0.18, 0.28], 0.7),
        (true, "auto", [0.25, 0.35, 0.55], [0.96, 0.96, 0.96], 1.0),
    ];
    for (bright, mode, l, d, di) in cases {
        let browser = Browser::open_with(cx, |h| {
            set_appearance(h, "dark", bright);
            let p = first_profile(h);
            set_theme(h, &p, Some(dual_theme(mode, 0.0, l, d, di)));
        });
        let mut v = open_personalize(&browser, cx);
        if bright {
            assert!(!browser.view(cx, |v| v.look().dark));
        }
        let s = personalize_bounds(&mut v, &browser, "noise");
        click_at(&mut v, point(s.right() - px(2.), s.center().y));
        browser.redraw(cx);

        let stored = theme_of(&browser.host, &first_profile(&browser.host)).expect("dual");
        assert!(stored.dark.as_ref().map_or(0.0, |k| k.grain) > 0.9);
        if bright {
            assert_eq!(stored.look.grain, 0.0);
        } else {
            let shown = browser.view(cx, |v| {
                v.backdrop.shown().map_or(0.0, |s| s.grain_intensity)
            });
            assert!(shown > 0.7);
        }
    }
}

#[gpui::test]
fn texture_menus_merge_live_store_and_follow_appearance_switch(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |h| {
        h.hold_menus();
        let p = first_profile(h);
        set_theme(h, &p, Some(plum_theme(0.25, ThemeTexture::Grain)));
    });
    let mut v = open_personalize(&browser, cx);
    let btn = personalize_bounds(&mut v, &browser, "texture");
    click_at(&mut v, btn.center());
    let profile = first_profile(&browser.host);
    let mut synced = theme_of(&browser.host, &profile).expect("theme");
    synced.look.grain = 0.85;
    set_theme(&browser.host, &profile, Some(Arc::new(synced)));
    v.run_until_parked();
    assert!(browser.host.resolve_menu(Some("tweed".to_owned())));
    v.run_until_parked();
    let updated = theme_of(&browser.host, &profile).expect("updated");
    assert!(
        updated.look.texture == ThemeTexture::Tweed && (updated.look.grain - 0.85).abs() < 1e-5
    );

    let browser = Browser::open_with(cx, |h| {
        h.hold_menus();
        set_appearance(h, "auto", true);
        let p = first_profile(h);
        let theme = dual_theme("auto", 0.4, [0.7, 0.8, 0.9], [0.15, 0.18, 0.28], 0.7);
        set_theme(h, &p, Some(theme));
    });
    let profile = first_profile(&browser.host);
    for (use_settings, pick, want) in [
        (false, "tweed", ThemeTexture::Tweed),
        (true, "denim", ThemeTexture::Denim),
    ] {
        let (_h, mut v, btn) = if use_settings {
            let (h, mut v) = open_settings(&browser.host, cx, false, None);
            v.simulate_appearance_change(WindowAppearance::Light);
            click(&mut v, "settings-pane:Profiles");
            scroll_card(&mut v, -450.);
            let b = bounds(&mut v, "settings-theme-texture");
            (Some(h), v, b)
        } else {
            browser.keys(cx, "cmd-t");
            browser.redraw(cx);
            let mut v = VisualTestContext::from_window(browser.handle.into(), cx);
            v.simulate_appearance_change(WindowAppearance::Light);
            click(&mut v, "ntp-customize");
            let b = personalize_bounds(&mut v, &browser, "texture");
            (None, v, b)
        };
        click_at(&mut v, btn.center());
        v.simulate_appearance_change(WindowAppearance::Dark);
        assert!(browser.host.resolve_menu(Some(pick.to_owned())));
        v.run_until_parked();
        let after = theme_of(&browser.host, &profile).expect("dual");
        assert_eq!(
            (after.dark.as_ref().map(|d| d.texture), after.look.texture),
            (Some(want), ThemeTexture::Grain)
        );
    }
}

#[gpui::test]
fn floating_sidebar_holds_active_vibrancy_during_theme_key_look_hold(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |h| {
        let p = first_profile(h);
        set_theme(h, &p, Some(plum_theme(1.0, ThemeTexture::Grain)));
    });
    VisualTestContext::from_window(browser.handle.into(), cx).set_composites_visual_effects(true);
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |v, _, _| v.dock.snap(0.0))
        .expect("open");
    browser.redraw(cx);
    let mut bv = VisualTestContext::from_window(browser.handle.into(), cx);
    for x in [300., 1.] {
        bv.simulate_mouse_move(point(px(x), px(400.)), None, Modifiers::none());
    }
    bv.run_until_parked();
    browser
        .handle
        .update(cx, |v, _, _| v.peek.snap(1.0))
        .expect("open");
    browser.redraw(cx);

    let (_h, mut sv) = open_settings(&browser.host, cx, false, None);
    VisualTestContext::from_window(browser.handle.into(), cx).deactivate_window();
    cx.run_until_parked();
    sv.update(|w, _| w.activate_window());
    click(&mut sv, "settings-pane:Profiles");

    let peek_state = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        let p = browser.bounds(cx, "peek-sidebar").expect("peek");
        cx.update_window(browser.handle.into(), |_, w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
            let s = w.scale_factor();
            let near = |a: gpui::ScaledPixels, c: Pixels| (a.0 / s - f32::from(c)).abs() <= 1.0;
            w.rendered_scene()
                .visual_effect_regions
                .iter()
                .find(|r| {
                    let b = r.bounds;
                    near(b.origin.x, p.origin.x)
                        && near(b.origin.y, p.origin.y)
                        && near(b.size.width, p.size.width)
                        && near(b.size.height, p.size.height)
                })
                .map(|r| r.state)
                .expect("region")
        })
        .expect("open")
    };
    assert_eq!(peek_state(cx), gpui::VisualEffectState::Active);
    click(&mut sv, "settings-pane:General");
    if !crate::window::keeps_key_look() {
        let want = gpui::VisualEffectState::FollowsWindowActiveState;
        assert_eq!(peek_state(cx), want);
    }
}

#[gpui::test]
fn noise_slider_at_zero_preserves_untouched_clears_unsaved_and_keeps_synced_themes(
    cx: &mut TestAppContext,
) {
    let synced = plum_theme(0.65, ThemeTexture::Tweed);
    for use_settings in [false, true] {
        let browser = Browser::open(cx);
        let profile = first_profile(&browser.host);
        let untouched = || {
            browser
                .state()
                .profile(profile.as_str())
                .is_some_and(|p| p.theme.is_none() && !p.theme_cleared)
        };
        assert!(untouched());

        let (_h, mut v, slider) = if use_settings {
            let (h, mut v) = open_settings(&browser.host, cx, true, Some(-450.));
            let s = bounds(&mut v, "settings-theme-noise");
            (Some(h), v, s)
        } else {
            let mut v = open_personalize(&browser, cx);
            let s = personalize_bounds(&mut v, &browser, "noise");
            (None, v, s)
        };
        let zero = point(slider.left() + px(1.), slider.center().y);
        let high = point(slider.right() - px(2.), slider.center().y);

        click_at(&mut v, zero);
        assert!(untouched());

        v.update(|w, cx| {
            w.dispatch_event(mouse_event(0, high), cx);
            assert!(theme_of(&browser.host, &profile).is_some());
            w.dispatch_event(mouse_event(1, zero), cx);
            w.dispatch_event(mouse_event(2, zero), cx);
        });
        v.run_until_parked();
        assert!(theme_of(&browser.host, &profile).is_none());

        let sync_zero =
            |v: &mut VisualTestContext, rect: Bounds<Pixels>, want: &Arc<ProfileTheme>| {
                let z = point(rect.left() + px(1.), rect.center().y);
                v.update(|w, cx| {
                    set_theme(&browser.host, &profile, Some(Arc::clone(want)));
                    w.dispatch_event(mouse_event(0, z), cx);
                    w.dispatch_event(mouse_event(2, z), cx);
                });
                v.run_until_parked();
                let after = browser.state().profile(profile.as_str()).cloned().unwrap();
                assert!(after.theme.as_deref() == Some(want.as_ref()) && !after.theme_cleared);
            };
        sync_zero(&mut v, slider, &synced);
        if use_settings {
            set_theme(
                &browser.host,
                &profile,
                Some(plum_theme(0.0, ThemeTexture::Tweed)),
            );
            v.run_until_parked();
            let rect = bounds(&mut v, "settings-theme-noise");
            sync_zero(&mut v, rect, &plum_theme(0.55, ThemeTexture::Denim));
        }
    }
}
