use std::sync::Arc;

use ardia_state::ProfileId;
use ardia_theme::ProfileTheme;
use ardia_theme::profile_theme::pad_position;
use gpui::{
    ClipboardItem, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point,
    px,
};

use crate::settings::SettingsWindowView;
use crate::tests::support::{Browser, chord};
use crate::{UiHost, open_settings_window};

const SETTINGS_HEX: &str = "settings-theme-hex";

fn open_settings_editor(browser: &Browser, cx: &mut TestAppContext) -> VisualTestContext {
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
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
    visual
}

fn focus(visual: &mut VisualTestContext, selector: &str) {
    let field = visual
        .update(|window, _| window.debug_bounds(selector))
        .unwrap_or_else(|| panic!("the {selector} field is shown"));
    visual.simulate_click(field.center(), Modifiers::none());
    visual.run_until_parked();
}

fn keys(visual: &mut VisualTestContext, strokes: &str) {
    visual.simulate_keystrokes(&chord(strokes));
    visual.run_until_parked();
}

fn field_text(visual: &mut VisualTestContext) -> String {
    visual.write_to_clipboard(ClipboardItem::new_string(String::new()));
    keys(visual, "cmd-a cmd-c");
    visual
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default()
}

fn retype(visual: &mut VisualTestContext, text: &str) {
    keys(visual, "cmd-a");
    visual.simulate_input(text);
    visual.run_until_parked();
}

fn stored(browser: &Browser, profile: &ProfileId) -> Option<ProfileTheme> {
    browser
        .state()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref().cloned())
}

fn first_stop_hex(browser: &Browser, profile: &ProfileId) -> Option<String> {
    stored(browser, profile).map(|t| t.look.stops[0].color.to_rgba().to_hex_rgb())
}

fn assert_knob_on_colour(browser: &Browser, profile: &ProfileId) {
    let theme = stored(browser, profile).expect("a stored theme");
    let stop = theme.look.stops[0];
    let (x, y) = pad_position(stop.color);
    assert!(
        (stop.x - x).abs() < 1e-9 && (stop.y - y).abs() < 1e-9,
        "the pad knob sits on the typed colour: ({}, {}) vs ({x}, {y})",
        stop.x,
        stop.y
    );
}

#[gpui::test]
fn settings_hex_field_shows_the_selected_stop_and_applies_typed_hex(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let swatch = browser
        .state()
        .profile(profile.as_str())
        .expect("a profile")
        .color
        .preset()
        .spec()
        .swatch;
    let preset = ProfileTheme::starting(swatch).look.stops[0]
        .color
        .to_rgba()
        .to_hex_rgb();
    let mut visual = open_settings_editor(&browser, cx);

    focus(&mut visual, SETTINGS_HEX);
    assert_eq!(
        field_text(&mut visual),
        preset,
        "the hex field shows the selected stop of the untouched preset"
    );
    keys(&mut visual, "enter");
    assert!(
        stored(&browser, &profile).is_none(),
        "committing the unchanged colour keeps the preset untouched"
    );

    retype(&mut visual, "#1a2");
    assert_eq!(
        field_text(&mut visual),
        "#1a2",
        "a half-typed draft is never snapped back"
    );
    assert!(
        stored(&browser, &profile).is_none(),
        "a three-digit draft does not apply while typing"
    );
    keys(&mut visual, "right");
    visual.simulate_input("b3c");
    visual.run_until_parked();
    assert_eq!(
        first_stop_hex(&browser, &profile).as_deref(),
        Some("#1A2B3C"),
        "a complete #RRGGBB applies while typing"
    );
    assert_knob_on_colour(&browser, &profile);
    assert_eq!(
        field_text(&mut visual),
        "#1a2b3c",
        "the applied draft stays as typed"
    );
    keys(&mut visual, "enter");
    assert_eq!(
        field_text(&mut visual),
        "#1A2B3C",
        "Enter normalises the field"
    );

    retype(&mut visual, "F80");
    keys(&mut visual, "enter");
    assert_eq!(
        first_stop_hex(&browser, &profile).as_deref(),
        Some("#FF8800")
    );
    assert_knob_on_colour(&browser, &profile);
    assert_eq!(field_text(&mut visual), "#FF8800");

    visual.write_to_clipboard(ClipboardItem::new_string("  3b82f6 ".into()));
    keys(&mut visual, "cmd-a cmd-v");
    assert_eq!(
        first_stop_hex(&browser, &profile).as_deref(),
        Some("#3B82F6"),
        "pasted hex without # applies"
    );
    keys(&mut visual, "enter");
    assert_eq!(field_text(&mut visual), "#3B82F6");
}

#[gpui::test]
fn settings_hex_field_reverts_invalid_text_on_enter_escape_and_blur(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut visual = open_settings_editor(&browser, cx);
    focus(&mut visual, SETTINGS_HEX);
    retype(&mut visual, "#123456");
    keys(&mut visual, "enter");
    let before = stored(&browser, &profile).expect("a stored theme");

    retype(&mut visual, "#12345g");
    keys(&mut visual, "enter");
    assert_eq!(
        field_text(&mut visual),
        "#123456",
        "Enter reverts invalid text"
    );

    retype(&mut visual, "#12");
    keys(&mut visual, "escape");
    assert_eq!(
        field_text(&mut visual),
        "#123456",
        "Escape reverts the draft"
    );

    retype(&mut visual, "nope");
    visual.update(|window, cx| window.blur(cx));
    visual.run_until_parked();
    focus(&mut visual, SETTINGS_HEX);
    assert_eq!(
        field_text(&mut visual),
        "#123456",
        "blur reverts invalid text"
    );
    assert_eq!(
        stored(&browser, &profile),
        Some(before),
        "invalid text never reaches the stored theme"
    );
}

#[gpui::test]
fn settings_hex_field_follows_the_colour_pad(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut visual = open_settings_editor(&browser, cx);
    let pad = visual.debug_bounds("theme-pad").expect("the colour pad");
    visual.simulate_click(
        point(pad.left() + pad.size.width * 0.2, pad.center().y),
        Modifiers::none(),
    );
    visual.run_until_parked();
    let picked = first_stop_hex(&browser, &profile).expect("the pad stored a colour");
    focus(&mut visual, SETTINGS_HEX);
    assert_eq!(
        field_text(&mut visual),
        picked,
        "the hex field follows the pad"
    );
}

#[gpui::test]
fn personalize_hex_field_applies_typed_hex(cx: &mut TestAppContext) {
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

    let field = format!("personalize-theme:{}-hex", browser.window.as_str());
    focus(&mut visual, &field);
    retype(&mut visual, "#0a7");
    keys(&mut visual, "enter");
    assert_eq!(
        first_stop_hex(&browser, &profile).as_deref(),
        Some("#00AA77")
    );
    assert_knob_on_colour(&browser, &profile);
    assert_eq!(field_text(&mut visual), "#00AA77");
}
