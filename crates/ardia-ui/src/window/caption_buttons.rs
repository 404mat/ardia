use ardia_state::shortcuts::Platform;
use gpui::{
    AnyElement, App, Hsla, IntoElement, KeyDownEvent, ParentElement, Styled, Window,
    WindowControlArea, div, prelude::*, rgb,
};

use crate::look::Palette;
use crate::msg::{MenuTarget, Msg};
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::{keyboard_focus, presses_focused_button};
use crate::primitives::icons::{Icon, icon};
use crate::scale::px;
use crate::window::chrome::Chrome;

pub const BUTTON: f32 = 16.0;
pub const PITCH: f32 = 18.0;
pub const GLYPH: f32 = 10.0;
pub const LEAD: f32 = 7.0;
pub const CLOSE_HOVER: u32 = 0xC42B1C;
pub const CLOSE_PRESSED: u32 = 0xA8251A;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Menu,
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Control {
    pub fn area(self) -> Option<WindowControlArea> {
        match self {
            Control::Menu => None,
            Control::Minimize => Some(WindowControlArea::Min),
            Control::Maximize | Control::Restore => Some(WindowControlArea::Max),
            Control::Close => Some(WindowControlArea::Close),
        }
    }

    fn glyph(self) -> Icon {
        match self {
            Control::Menu => Icon::Ellipsis,
            Control::Minimize => Icon::Minus,
            Control::Maximize => Icon::Square,
            Control::Restore => Icon::Tabs,
            Control::Close => Icon::XMark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Control::Menu => "Menu",
            Control::Minimize => "Minimize",
            Control::Maximize => "Maximize",
            Control::Restore => "Restore Down",
            Control::Close => "Close",
        }
    }

    pub fn selector(self) -> &'static str {
        match self {
            Control::Menu => "app-menu",
            Control::Minimize => "caption-minimize",
            Control::Maximize => "caption-maximize",
            Control::Restore => "caption-restore",
            Control::Close => "caption-close",
        }
    }
}

pub fn captions(platform: Platform, maximized: bool, full_screen: bool) -> Vec<Control> {
    if platform != Platform::Windows || full_screen {
        return Vec::new();
    }
    vec![
        Control::Minimize,
        if maximized {
            Control::Restore
        } else {
            Control::Maximize
        },
        Control::Close,
    ]
}

pub fn controls(platform: Platform, maximized: bool, full_screen: bool) -> Vec<Control> {
    let mut out = Vec::new();
    if crate::sidebar::app_menu::shown_on(platform) {
        out.push(Control::Menu);
    }
    out.extend(captions(platform, maximized, full_screen));
    out
}

pub fn control_center(first_light: [f32; 2], index: usize) -> [f32; 2] {
    [first_light[0] - LEAD + index as f32 * PITCH, first_light[1]]
}

pub fn close_hover_fill() -> Hsla {
    rgb(CLOSE_HOVER).into()
}

pub fn close_pressed_fill() -> Hsla {
    rgb(CLOSE_PRESSED).into()
}

fn placed(selector: &'static str, center: [f32; 2]) -> gpui::Div {
    div()
        .debug_selector(move || selector.into())
        .absolute()
        .left(px(center[0] - BUTTON / 2.0))
        .top(px(center[1] - BUTTON / 2.0))
}

pub type CloseWith = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

pub fn removes_the_window() -> CloseWith {
    std::rc::Rc::new(|window, _| window.remove_window())
}

pub fn press_caption(control: Control, close: &CloseWith, window: &mut Window, cx: &mut App) {
    ardia_telemetry::counts::count("caption_buttons_pressed_by_assistive_tech");
    match control {
        Control::Minimize => window.minimize_window(),
        Control::Maximize | Control::Restore => window.zoom_window(),
        Control::Close => close(window, cx),
        Control::Menu => {}
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptionInk {
    pub icon: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
}

impl CaptionInk {
    pub fn of_palette(p: &Palette) -> CaptionInk {
        CaptionInk {
            icon: p.icon,
            hover: p.toolbar_hover,
            pressed: p.toolbar_pressed,
        }
    }

    pub fn of_toolbar(ink: &crate::content::toolbar::ToolbarInk) -> CaptionInk {
        CaptionInk {
            icon: ink.icon,
            hover: ink.hover,
            pressed: ink.pressed,
        }
    }
}

pub fn corner_caption_ink(
    toolbar: &crate::content::toolbar::ToolbarInk,
    on_plate: bool,
    p: &Palette,
) -> CaptionInk {
    if on_plate {
        CaptionInk::of_palette(p)
    } else {
        CaptionInk::of_toolbar(toolbar)
    }
}

pub fn caption_button(
    control: Control,
    center: [f32; 2],
    p: &Palette,
    close_with: CloseWith,
) -> AnyElement {
    inked_caption_button(control, center, CaptionInk::of_palette(p), close_with)
}

pub fn inked_caption_button(
    control: Control,
    center: [f32; 2],
    ink: CaptionInk,
    close_with: CloseWith,
) -> AnyElement {
    let selector = control.selector();
    let close = control == Control::Close;
    let (hover, pressed) = if close {
        (close_hover_fill(), close_pressed_fill())
    } else {
        (ink.hover, ink.pressed)
    };
    let group = selector;
    let glyph = |color: Hsla| icon(control.glyph(), GLYPH, color);
    let button = placed(selector, center)
        .id(selector)
        .group(group)
        .a11y_button(control.label())
        .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            press_caption(control, &close_with, window, cx)
        })
        .size(px(BUTTON))
        .rounded(px(BUTTON / 2.0))
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed));
    let button = match control.area() {
        Some(area) => button.window_control_area(area),
        None => button,
    };
    if close {
        button
            .child(
                div()
                    .id("caption-close-glyph")
                    .group_hover(group, |style| style.opacity(0.0))
                    .group_active(group, |style| style.opacity(0.0))
                    .child(glyph(ink.icon)),
            )
            .child(
                div()
                    .id("caption-close-glyph-lit")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.0)
                    .group_hover(group, |style| style.opacity(1.0))
                    .group_active(group, |style| style.opacity(1.0))
                    .child(glyph(gpui::white())),
            )
            .into_any_element()
    } else {
        button.child(glyph(ink.icon)).into_any_element()
    }
}

pub fn caption_buttons(
    first_light: [f32; 2],
    p: &Palette,
    platform: Platform,
    maximized: bool,
    full_screen: bool,
    close: CloseWith,
) -> Vec<AnyElement> {
    captions(platform, maximized, full_screen)
        .into_iter()
        .enumerate()
        .map(|(index, control)| {
            caption_button(
                control,
                control_center(first_light, index),
                p,
                std::rc::Rc::clone(&close),
            )
        })
        .collect()
}

fn closes_the_browser_window(c: &Chrome) -> CloseWith {
    let emit = c.emit.clone();
    std::rc::Rc::new(move |window, cx| {
        emit.send(
            Msg::command(ardia_state::commands::Command::CloseWindow.id()),
            window,
            cx,
        )
    })
}

pub const CORNER_INSET: f32 = 8.0;
pub const CORNER_GAP: f32 = 4.0;
pub const CORNER_PLATE_PAD: f32 = 3.0;

pub fn corner_first(corner: [f32; 2], count: usize) -> [f32; 2] {
    let last = corner[0] - CORNER_INSET - BUTTON / 2.0;
    [last - count.saturating_sub(1) as f32 * PITCH, corner[1]]
}

pub fn corner_room(count: usize) -> f32 {
    if count == 0 {
        0.0
    } else {
        CORNER_INSET + BUTTON + (count - 1) as f32 * PITCH + CORNER_GAP
    }
}

pub fn toolbar_corner_room(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
    pane_right: f32,
) -> f32 {
    if layout.caption_corner.is_none() || pane_right < layout.card.w - 0.5 {
        return 0.0;
    }
    corner_room(captions(platform, false, false).len())
}

pub fn bar_trailing_edge(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
    bar_width: f32,
    edge: f32,
) -> f32 {
    edge + toolbar_corner_room(layout, platform, bar_width)
}

pub const MOST_CONTROLS: usize = 4;

pub fn controls_on_screen(first_light: [f32; 2], window_width: f32) -> bool {
    let first = control_center(first_light, 0);
    let last = control_center(first_light, MOST_CONTROLS - 1);
    first[0] - BUTTON / 2.0 >= 0.0 && last[0] + BUTTON / 2.0 <= window_width
}

#[cfg(test)]
thread_local! {
    static PLATFORM_FOR_TESTS: std::cell::Cell<Option<Platform>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub fn draw_as(platform: Option<Platform>) {
    PLATFORM_FOR_TESTS.with(|cell| cell.set(platform));
}

pub fn platform() -> Platform {
    #[cfg(test)]
    if let Some(platform) = PLATFORM_FOR_TESTS.with(std::cell::Cell::get) {
        return platform;
    }
    Platform::current()
}

pub fn corner_left(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
) -> Option<f32> {
    let corner = layout.caption_corner?;
    let count = captions(platform, false, false).len();
    (count > 0).then(|| corner_first(corner, count)[0] - BUTTON / 2.0)
}

pub const CAPTION_COUNT: usize = 3;

pub fn corner_floor() -> f32 {
    CORNER_INSET + BUTTON + (CAPTION_COUNT - 1) as f32 * PITCH
}

pub fn corner_plate(
    layout: &crate::window::layout::ChromeLayout,
    count: usize,
) -> Option<crate::window::layout::Rect> {
    let corner = layout.caption_corner?;
    if count == 0 {
        return None;
    }
    let first = corner_first(corner, count);
    let top = corner[1] - BUTTON / 2.0 - CORNER_PLATE_PAD;
    let bottom = corner[1] + BUTTON / 2.0 + CORNER_PLATE_PAD;
    if layout.card.y + layout.toolbar >= bottom {
        return None;
    }
    let left = first[0] - BUTTON / 2.0 - CORNER_PLATE_PAD;
    let right = corner[0] - CORNER_INSET + CORNER_PLATE_PAD;
    Some(crate::window::layout::Rect::new(
        left,
        top,
        right - left,
        bottom - top,
    ))
}

pub fn corner_captions(
    c: &Chrome,
    platform: Platform,
    maximized: bool,
    full_screen: bool,
) -> Vec<AnyElement> {
    let Some(corner) = c.layout.caption_corner else {
        return Vec::new();
    };
    let shown = captions(platform, maximized, full_screen);
    let first = corner_first(corner, shown.len());
    let plate = corner_plate(c.layout, shown.len()).map(|rect| {
        let radius = rect.h / 2.0;
        div()
            .debug_selector(|| "caption-corner-plate".into())
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .rounded(px(radius))
            .bg(c.p.card)
            .occlude()
            .window_control_area(WindowControlArea::Drag)
            .child(crate::content::web_slot::page_hole(radius))
            .into_any_element()
    });
    if shown.is_empty() {
        return Vec::new();
    }
    let ink = corner_caption_ink(
        &crate::content::toolbar::corner_ink(c),
        plate.is_some(),
        c.p,
    );
    let left = first[0] - BUTTON / 2.0;
    let top = first[1] - BUTTON / 2.0;
    let group = div()
        .debug_selector(|| "caption-corner".into())
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(corner[0] - CORNER_INSET - left))
        .h(px(BUTTON))
        .children(shown.into_iter().enumerate().map(|(index, control)| {
            inked_caption_button(
                control,
                [BUTTON / 2.0 + index as f32 * PITCH, BUTTON / 2.0],
                ink,
                closes_the_browser_window(c),
            )
        }))
        .into_any_element();
    plate.into_iter().chain([group]).collect()
}

pub fn menu_anchor(center: [f32; 2], origin: [f32; 2]) -> gpui::Point<gpui::Pixels> {
    gpui::point(
        px(center[0] + origin[0] - BUTTON / 2.0),
        px(center[1] + origin[1] + BUTTON / 2.0),
    )
}

fn menu_control(
    c: &Chrome,
    center: [f32; 2],
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id: gpui::ElementId = "app-menu-key".into();
    let focus = keyboard_focus(&id, true, window, cx);
    let emit = c.emit.clone();
    let anchor = menu_anchor(center, origin);
    placed(Control::Menu.selector(), center)
        .id(id)
        .track_focus(&focus)
        .rounded(px(BUTTON / 2.0))
        .focus(|style| style.bg(c.p.toolbar_hover))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if presses_focused_button(&event.keystroke) {
                cx.stop_propagation();
                emit.send(Msg::Menu(Some((MenuTarget::App, anchor))), window, cx);
            }
        })
        .child(crate::sidebar::app_menu::button(
            c,
            BUTTON,
            BUTTON / 2.0,
            GLYPH,
        ))
        .into_any_element()
}

pub fn window_controls(
    c: &Chrome,
    platform: Platform,
    maximized: bool,
    full_screen: bool,
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let Some(first) = c.layout.controls else {
        return Vec::new();
    };
    let first = [first[0] - origin[0], first[1] - origin[1]];
    window_controls_at(
        c,
        first,
        platform,
        maximized,
        full_screen,
        origin,
        window,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn window_controls_at(
    c: &Chrome,
    first: [f32; 2],
    platform: Platform,
    maximized: bool,
    full_screen: bool,
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    draw_controls(
        c,
        first,
        controls(platform, maximized, full_screen),
        origin,
        window,
        cx,
    )
}

pub fn strip_peek_controls(
    platform: Platform,
    maximized: bool,
    full_screen: bool,
    corner_holds_captions: bool,
) -> Vec<Control> {
    controls(platform, maximized, full_screen)
        .into_iter()
        .filter(|control| !corner_holds_captions || *control == Control::Menu)
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn strip_peek_window_controls(
    c: &Chrome,
    first: [f32; 2],
    platform: Platform,
    maximized: bool,
    full_screen: bool,
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    draw_controls(
        c,
        first,
        strip_peek_controls(
            platform,
            maximized,
            full_screen,
            c.layout.caption_corner.is_some(),
        ),
        origin,
        window,
        cx,
    )
}

pub fn strip_body_right(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
    body_right: f32,
    pad: f32,
) -> f32 {
    corner_left(layout, platform).map_or(pad, |left| pad.max(body_right - left + CORNER_GAP))
}

fn draw_controls(
    c: &Chrome,
    first: [f32; 2],
    shown: Vec<Control>,
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    shown
        .into_iter()
        .enumerate()
        .map(|(index, control)| {
            let center = control_center(first, index);
            if control == Control::Menu {
                menu_control(c, center, origin, window, cx)
            } else {
                caption_button(control, center, c.p, closes_the_browser_window(c))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_theme::layout::lights;

    #[test]
    fn windows_draws_the_menu_and_caption_buttons_where_the_mac_has_traffic_lights() {
        assert!(controls(Platform::Mac, false, false).is_empty());
        assert_eq!(controls(Platform::Linux, false, false), vec![Control::Menu]);
        assert_eq!(
            controls(Platform::Windows, false, false),
            vec![
                Control::Menu,
                Control::Minimize,
                Control::Maximize,
                Control::Close
            ]
        );
        assert_eq!(
            controls(Platform::Windows, true, false)[2],
            Control::Restore
        );
        assert_eq!(
            controls(Platform::Windows, false, true),
            vec![Control::Menu],
            "full screen keeps the menu and drops the caption buttons"
        );
        assert_eq!(
            controls(Platform::Windows, false, false)
                .into_iter()
                .map(Control::area)
                .collect::<Vec<_>>(),
            vec![
                None,
                Some(WindowControlArea::Min),
                Some(WindowControlArea::Max),
                Some(WindowControlArea::Close)
            ]
        );
        assert_eq!(
            [
                Control::Menu,
                Control::Minimize,
                Control::Maximize,
                Control::Restore,
                Control::Close
            ]
            .map(Control::label),
            ["Menu", "Minimize", "Maximize", "Restore Down", "Close"]
        );
    }

    #[test]
    fn the_window_controls_stay_inside_the_sidebar_and_clear_of_its_toggle() {
        let last = control_center(lights::ARC_CENTER, 3);
        let toggle_left =
            crate::sidebar::header::TOOLS_TOGGLE_X - crate::sidebar::header::TOOLS_PLATE / 2.0;
        assert!(last[0] + BUTTON / 2.0 <= toggle_left, "{last:?}");
        let first = control_center(lights::ARC_CENTER, 0);
        assert!(
            first[0] - BUTTON / 2.0 >= ardia_theme::layout::CARD_INSET,
            "{first:?}"
        );
    }

    #[test]
    fn a_peeking_horizontal_strip_makes_room_for_the_window_controls() {
        use crate::sidebar::tab_strip::{
            PEEK_CONTROLS_LEFT, PEEK_HEIGHT, peek_controls_first, peek_controls_room,
        };
        assert_eq!(peek_controls_room(0), 0.0);
        let shown = controls(Platform::Windows, false, false).len();
        let first = control_center(peek_controls_first(), 0);
        let last = control_center(peek_controls_first(), shown - 1);
        assert!(first[0] - BUTTON / 2.0 >= PEEK_CONTROLS_LEFT, "{first:?}");
        assert!(
            last[0] + BUTTON / 2.0 <= PEEK_CONTROLS_LEFT + peek_controls_room(shown),
            "{last:?}"
        );
        assert_eq!(first[1], PEEK_HEIGHT / 2.0);
    }

    fn hidden_layout(
        kind: ardia_state::model::EffectiveLayout,
        dock: f32,
        peek: f32,
        has_sidebar: bool,
    ) -> crate::window::layout::ChromeLayout {
        crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
            dock,
            peek,
            has_sidebar,
            ..input_of(kind)
        })
    }

    #[test]
    fn a_hidden_sidebar_puts_the_caption_buttons_in_the_top_right_corner() {
        use ardia_state::model::EffectiveLayout;
        for (kind, has_sidebar) in [
            (EffectiveLayout::Sidebar, true),
            (EffectiveLayout::ArcSidebar, true),
            (EffectiveLayout::TopStrip, false),
            (EffectiveLayout::Sidebar, false),
        ] {
            let layout = hidden_layout(kind, 0.0, 0.0, has_sidebar);
            assert_eq!(layout.controls, None, "{kind:?}: no sidebar holds them");
            let corner = layout
                .caption_corner
                .unwrap_or_else(|| panic!("{kind:?}: the caption buttons keep a spot"));
            let count = captions(Platform::Windows, false, false).len();
            let first = corner_first(corner, count);
            let last = [first[0] + (count - 1) as f32 * PITCH, first[1]];
            let card = layout.card;
            assert!(
                (card.right() - (last[0] + BUTTON / 2.0) - CORNER_INSET).abs() < 0.01,
                "{kind:?}: close sits at the card's right edge: {last:?} in {card:?}"
            );
            assert!(first[0] - BUTTON / 2.0 > card.x + card.w / 2.0, "{kind:?}");
            assert!(
                first[1] - BUTTON / 2.0 >= card.y,
                "{kind:?}: below the window's top edge"
            );
            assert!(
                first[1] + BUTTON / 2.0 <= card.y + ardia_theme::layout::toolbar::REGULAR.height,
                "{kind:?}: within the toolbar row"
            );
            let room = toolbar_corner_room(&layout, Platform::Windows, card.w);
            assert!(
                card.right() - room <= first[0] - BUTTON / 2.0 - CORNER_GAP + 0.01,
                "{kind:?}: the toolbar's trailing items stop short of minimize"
            );
            assert_eq!(
                toolbar_corner_room(&layout, Platform::Windows, card.w / 2.0),
                0.0,
                "{kind:?}: only the rightmost toolbar makes room"
            );
            assert_eq!(
                toolbar_corner_room(&layout, Platform::Mac, card.w),
                0.0,
                "{kind:?}: the Mac has no caption buttons to make room for"
            );
        }
    }

    #[test]
    fn the_caption_buttons_draw_in_one_place_at_a_time() {
        use ardia_state::model::EffectiveLayout;
        for kind in [EffectiveLayout::Sidebar, EffectiveLayout::ArcSidebar] {
            let docked = hidden_layout(kind, 1.0, 0.0, true);
            assert!(docked.controls.is_some(), "{kind:?}");
            assert_eq!(docked.caption_corner, None, "{kind:?}: docked sidebar");
            let peeking = hidden_layout(kind, 0.0, 1.0, true);
            assert!(peeking.controls.is_some(), "{kind:?}");
            assert_eq!(peeking.caption_corner, None, "{kind:?}: peeking sidebar");
            let sliding = hidden_layout(kind, 0.5, 0.0, true);
            assert!(
                sliding.controls.is_some() != sliding.caption_corner.is_some(),
                "{kind:?}: a sliding sidebar hands the controls over without a gap or a double"
            );
        }
        let strip = hidden_layout(EffectiveLayout::TopStrip, 0.0, 0.0, true);
        assert!(strip.controls.is_some());
        assert_eq!(strip.caption_corner, None, "a shown tab strip holds them");
        let full_screen =
            crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
                full_screen: true,
                ..input_of(EffectiveLayout::Sidebar)
            });
        assert_eq!(full_screen.caption_corner, None, "full screen has none");
        let page_full_screen =
            crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
                page_full_screen: true,
                ..input_of(EffectiveLayout::Sidebar)
            });
        assert_eq!(
            page_full_screen.caption_corner, None,
            "a full-screen page has none"
        );
    }

    fn input_of(kind: ardia_state::model::EffectiveLayout) -> crate::window::layout::LayoutInput {
        crate::window::layout::LayoutInput {
            width: 1200.0,
            height: 800.0,
            layout: kind,
            inset: 9.0,
            sidebar_width: 236.0,
            trailing: false,
            dock: 0.0,
            peek: 0.0,
            compact: false,
            full_screen: false,
            page_full_screen: false,
            has_sidebar: true,
            field_hidden: false,
            window_radius: crate::window::layout::WINDOW_CORNER_RADIUS,
            window_edge_radius: crate::window::layout::WINDOW_CORNER_RADIUS,
        }
    }

    #[test]
    fn corner_captions_over_the_page_sit_on_a_plate_and_inside_a_toolbar_need_none() {
        use ardia_state::model::EffectiveLayout;
        let count = captions(Platform::Windows, false, false).len();
        let arc = hidden_layout(EffectiveLayout::ArcSidebar, 0.0, 0.0, true);
        assert_eq!(arc.toolbar, 0.0);
        let plate = corner_plate(&arc, count).expect("over the page they need a plate");
        let corner = arc.caption_corner.expect("a corner");
        let first = corner_first(corner, count);
        assert!(plate.x < first[0] - BUTTON / 2.0);
        assert!(plate.right() > corner[0] - CORNER_INSET);
        assert!(plate.y < corner[1] - BUTTON / 2.0);
        assert!(plate.y + plate.h > corner[1] + BUTTON / 2.0);
        assert!(plate.right() <= arc.card.right());
        let dia = hidden_layout(EffectiveLayout::Sidebar, 0.0, 0.0, true);
        assert_eq!(
            corner_plate(&dia, count),
            None,
            "the toolbar row backs them"
        );
        assert_eq!(corner_plate(&arc, 0), None, "no captions, no plate");
        assert_eq!(corner_room(0), 0.0);
    }

    #[test]
    fn a_sliding_sidebar_takes_the_controls_only_once_they_are_all_on_screen() {
        use ardia_state::model::EffectiveLayout;
        for kind in [EffectiveLayout::Sidebar, EffectiveLayout::ArcSidebar] {
            for trailing in [false, true] {
                for step in 0..=100 {
                    let t = step as f32 / 100.0;
                    for (dock, peek) in [(t, 0.0), (0.0, t)] {
                        let layout = crate::window::layout::chrome_layout(
                            crate::window::layout::LayoutInput {
                                dock,
                                peek,
                                trailing,
                                ..input_of(kind)
                            },
                        );
                        let case = format!("{kind:?} trailing {trailing} dock {dock} peek {peek}");
                        assert!(
                            layout.controls.is_some() != layout.caption_corner.is_some(),
                            "{case}: exactly one set of window controls"
                        );
                        if let Some(spot) = layout.controls {
                            let first = control_center(spot, 0);
                            let last = control_center(spot, MOST_CONTROLS - 1);
                            assert!(
                                first[0] - BUTTON / 2.0 >= 0.0
                                    && last[0] + BUTTON / 2.0 <= layout.width,
                                "{case}: the sidebar's controls are on screen: {first:?}..{last:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn an_open_side_panel_moves_the_corner_caption_buttons_off_its_header() {
        use ardia_state::model::EffectiveLayout;
        for kind in [EffectiveLayout::Sidebar, EffectiveLayout::ArcSidebar] {
            let mut layout = hidden_layout(kind, 0.0, 0.0, true);
            let panel_room = 320.0;
            layout.reserve_side_panel_room(panel_room);
            let corner = layout.caption_corner.expect("a corner");
            assert_eq!(corner[0], layout.card.right(), "{kind:?}");
            let count = captions(Platform::Windows, false, false).len();
            let first = corner_first(corner, count);
            let close_right = first[0] + (count - 1) as f32 * PITCH + BUTTON / 2.0;
            assert!(
                close_right <= layout.card.right(),
                "{kind:?}: close stays left of the side panel at {}: {close_right}",
                layout.card.right()
            );
            assert!(
                toolbar_corner_room(&layout, Platform::Windows, layout.card.w) > 0.0,
                "{kind:?}: the narrowed toolbar still makes room"
            );
            if let Some(plate) = corner_plate(&layout, count) {
                assert!(plate.right() <= layout.card.right(), "{kind:?}: {plate:?}");
            }
        }
    }

    #[test]
    fn the_strip_peek_keeps_only_the_menu_while_the_corner_holds_the_captions() {
        assert_eq!(
            strip_peek_controls(Platform::Windows, false, false, true),
            vec![Control::Menu]
        );
        assert_eq!(
            strip_peek_controls(Platform::Windows, false, false, false),
            controls(Platform::Windows, false, false)
        );
        assert_eq!(
            strip_peek_controls(Platform::Linux, false, false, true),
            vec![Control::Menu]
        );
        assert_eq!(
            captions(Platform::Windows, false, false).len(),
            CAPTION_COUNT
        );
    }

    #[test]
    fn the_strip_peek_items_stop_short_of_the_corner_caption_buttons() {
        use ardia_state::model::EffectiveLayout;
        let layout = hidden_layout(EffectiveLayout::TopStrip, 0.0, 0.0, false);
        let left = corner_left(&layout, Platform::Windows).expect("a corner");
        let body_right = layout.width - 6.0;
        let pad = strip_body_right(&layout, Platform::Windows, body_right, 8.0);
        assert!(
            body_right - pad <= left - CORNER_GAP + 0.01,
            "the strip's items end left of minimize at {left}: {}",
            body_right - pad
        );
        assert_eq!(
            strip_body_right(&layout, Platform::Mac, body_right, 8.0),
            8.0
        );
    }

    #[test]
    fn corner_caption_buttons_take_the_toolbar_ink_on_a_coloured_toolbar() {
        let look = crate::look::Look::new(
            &ardia_state::BrowserState::default(),
            "corner",
            gpui::WindowAppearance::Light,
        );
        for (name, site) in [
            ("dark", ardia_theme::RgbaColor::new(0.08, 0.09, 0.14, 1.0)),
            ("light", ardia_theme::RgbaColor::new(0.97, 0.95, 0.86, 1.0)),
            (
                "saturated",
                ardia_theme::RgbaColor::new(0.80, 0.10, 0.20, 1.0),
            ),
        ] {
            let toolbar = crate::content::toolbar::site_ink(site);
            let fill = toolbar.fill.expect("a site toolbar has a fill");
            let ink = corner_caption_ink(&toolbar, false, &look.p);
            assert_eq!(ink, CaptionInk::of_toolbar(&toolbar), "{name}");
            assert!(
                contrast(ink.icon, fill) >= 3.0,
                "{name}: caption glyphs read on the toolbar: {}",
                contrast(ink.icon, fill)
            );
        }
        let toolbar =
            crate::content::toolbar::site_ink(ardia_theme::RgbaColor::new(0.08, 0.09, 0.14, 1.0));
        assert_eq!(
            corner_caption_ink(&toolbar, true, &look.p),
            CaptionInk::of_palette(&look.p),
            "on the plate over the page they keep the window's own ink"
        );
    }

    #[test]
    fn a_side_panel_wider_than_a_narrow_window_keeps_the_caption_buttons_on_screen() {
        use ardia_state::model::EffectiveLayout;
        for kind in [EffectiveLayout::Sidebar, EffectiveLayout::ArcSidebar] {
            let mut layout =
                crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
                    width: 500.0,
                    ..input_of(kind)
                });
            layout.reserve_side_panel_room(600.0);
            let corner = layout.caption_corner.expect("a corner");
            let first = corner_first(corner, CAPTION_COUNT);
            let close_right = first[0] + (CAPTION_COUNT - 1) as f32 * PITCH + BUTTON / 2.0;
            assert!(
                first[0] - BUTTON / 2.0 >= 0.0 && close_right <= layout.width,
                "{kind:?}: {first:?}..{close_right} inside 0..{}",
                layout.width
            );
        }
    }

    #[test]
    fn replacement_toolbars_stop_short_of_the_corner_caption_buttons() {
        use ardia_state::model::EffectiveLayout;
        let layout = hidden_layout(EffectiveLayout::ArcSidebar, 0.0, 0.0, true);
        let corner = layout.caption_corner.expect("a corner");
        let count = captions(Platform::Windows, false, false).len();
        let minimize_left = corner_first(corner, count)[0] - BUTTON / 2.0;
        for edge in [
            crate::content::developer_bar::TRAILING_EDGE,
            crate::plugins::page_bar::TRAILING_EDGE,
        ] {
            let padded = bar_trailing_edge(&layout, Platform::Windows, layout.card.w, edge);
            assert!(
                layout.card.right() - padded <= minimize_left - CORNER_GAP + 0.01,
                "a bar's trailing items end left of minimize"
            );
            assert_eq!(
                bar_trailing_edge(&layout, Platform::Mac, layout.card.w, edge),
                edge
            );
        }
    }

    #[test]
    fn a_keyboard_opened_menu_hangs_under_its_button_at_any_interface_scale() {
        let before = crate::scale::current();
        for wanted in [1.0, 1.25, 0.875] {
            crate::scale::set(wanted);
            let scale = crate::scale::current();
            let anchor = menu_anchor([30.0, 20.0], [100.0, 4.0]);
            assert_eq!(anchor.x, gpui::px((130.0 - BUTTON / 2.0) * scale));
            assert_eq!(anchor.y, gpui::px((24.0 + BUTTON / 2.0) * scale));
        }
        crate::scale::set(before);
    }

    #[gpui::test]
    fn closing_the_app_menu_any_way_gives_keyboard_focus_back(cx: &mut gpui::TestAppContext) {
        use crate::msg::{MenuTarget, Msg};
        let browser = crate::tests::support::Browser::open(cx);
        let send = |cx: &mut gpui::TestAppContext, msg: Msg| {
            browser
                .handle
                .update(cx, |view, window, cx| view.handle(msg, window, cx))
                .expect("the window is open");
            browser.redraw(cx);
            cx.run_until_parked();
        };
        let root_focused = |cx: &mut gpui::TestAppContext| {
            browser
                .handle
                .update(cx, |view, window, cx| {
                    window.focused(cx) == Some(view.focus.clone())
                })
                .expect("the window is open")
        };
        browser
            .handle
            .update(cx, |view, window, cx| window.focus(&view.focus, cx))
            .expect("the window is open");
        cx.run_until_parked();
        assert!(root_focused(cx));
        for close in [Msg::CloseOverlays, Msg::Menu(None)] {
            send(
                cx,
                Msg::Menu(Some((
                    MenuTarget::App,
                    gpui::point(gpui::px(40.0), gpui::px(40.0)),
                ))),
            );
            assert!(!root_focused(cx), "the app menu takes keyboard focus");
            send(cx, close.clone());
            assert!(root_focused(cx), "focus comes back after {close:?}");
        }
    }

    fn luminance(color: Hsla) -> f32 {
        let rgba = color.to_rgb();
        let channel = |value: f32| {
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgba.r) + 0.7152 * channel(rgba.g) + 0.0722 * channel(rgba.b)
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (light, dark) = {
            let (a, b) = (luminance(a), luminance(b));
            if a > b { (a, b) } else { (b, a) }
        };
        (light + 0.05) / (dark + 0.05)
    }

    #[test]
    fn a_full_screen_utility_window_draws_no_caption_buttons() {
        let look = crate::look::Look::new(
            &ardia_state::BrowserState::default(),
            "utility",
            gpui::WindowAppearance::Light,
        );
        let drawn = |full_screen: bool| {
            caption_buttons(
                [0.0, 0.0],
                &look.p,
                Platform::Windows,
                false,
                full_screen,
                removes_the_window(),
            )
            .len()
        };
        assert_eq!(drawn(false), 3);
        assert_eq!(
            drawn(true),
            0,
            "full screen hides minimize, maximize and close"
        );
    }

    #[test]
    fn a_hovered_or_pressed_close_button_shows_a_white_glyph_at_readable_contrast() {
        assert!(contrast(gpui::white(), close_hover_fill()) >= 4.5);
        assert!(contrast(gpui::white(), close_pressed_fill()) >= 4.5);
    }

    #[gpui::test]
    #[cfg(not(target_os = "macos"))]
    fn the_menu_button_opens_the_app_menu_on_windows_and_linux(cx: &mut gpui::TestAppContext) {
        let browser = crate::tests::support::Browser::open(cx);
        let button = browser
            .bounds(cx, "app-menu")
            .expect("the menu button is drawn");
        let header = browser
            .bounds(cx, "sidebar-header")
            .expect("the sidebar header is drawn");
        assert!(
            header.contains(&button.center()),
            "{button:?} in {header:?}"
        );
        browser.click(cx, "app-menu");
        let menu = browser.view(cx, |view| view.ui.menu.clone());
        assert!(
            matches!(menu, Some((crate::msg::MenuTarget::App, _))),
            "the app menu opens: {menu:?}"
        );
    }

    #[gpui::test]
    #[cfg(not(target_os = "macos"))]
    fn tab_from_the_window_reaches_the_menu_button_on_windows_and_linux(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::msg::{MenuTarget, Msg};
        let browser = crate::tests::support::Browser::open(cx);
        browser.redraw(cx);
        for keys in ["tab", "shift-tab"] {
            browser
                .handle
                .update(cx, |view, window, cx| window.focus(&view.focus, cx))
                .expect("the window is open");
            cx.run_until_parked();
            let mut reached = false;
            for _ in 0..32 {
                browser.keys(cx, keys);
                browser.keys(cx, "enter");
                let menu = browser.view(cx, |view| view.ui.menu.clone());
                if matches!(menu, Some((MenuTarget::App, _))) {
                    reached = true;
                    break;
                }
                if menu.is_some() {
                    browser
                        .handle
                        .update(cx, |view, window, cx| {
                            view.handle(Msg::Menu(None), window, cx)
                        })
                        .expect("the window is open");
                    browser.redraw(cx);
                }
            }
            assert!(reached, "{keys} then Enter reaches the menu button");
            browser
                .handle
                .update(cx, |view, window, cx| {
                    view.handle(Msg::Menu(None), window, cx)
                })
                .expect("the window is open");
            browser.redraw(cx);
        }
    }

    #[gpui::test]
    #[cfg(not(target_os = "macos"))]
    fn escape_from_the_menu_button_returns_focus_to_the_page(cx: &mut gpui::TestAppContext) {
        let browser = crate::tests::support::Browser::open(cx);
        browser.redraw(cx);
        browser
            .handle
            .update(cx, |view, window, cx| window.focus(&view.focus, cx))
            .expect("the window is open");
        cx.run_until_parked();
        browser.keys(cx, "tab");
        let on_root = browser
            .handle
            .update(cx, |view, window, cx| {
                window.focused(cx) == Some(view.focus.clone())
            })
            .expect("the window is open");
        assert!(!on_root, "Tab moves focus onto a chrome control");
        let sharing = crate::tests::sharing::on("escape-from-chrome");
        browser.keys(cx, "escape");
        assert!(
            sharing.taken("page_focus_returns_to_page") >= 1,
            "Escape from a focused chrome control gives focus back to the page"
        );
    }

    #[gpui::test]
    #[cfg(target_os = "windows")]
    fn pressing_a_caption_button_never_starts_a_window_drag(cx: &mut gpui::TestAppContext) {
        let sharing = crate::tests::sharing::on("caption-buttons-no-drag");
        let browser = crate::tests::support::Browser::open(cx);
        browser.redraw(cx);
        let _ = sharing.taken("window_drags_native");
        for selector in [
            "caption-minimize",
            "caption-maximize",
            "caption-close",
            "app-menu",
        ] {
            let bounds = browser
                .bounds(cx, selector)
                .unwrap_or_else(|| panic!("{selector} is drawn"));
            let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
            visual.simulate_mouse_down(
                bounds.center(),
                gpui::MouseButton::Left,
                gpui::Modifiers::none(),
            );
            visual.simulate_mouse_up(
                bounds.center(),
                gpui::MouseButton::Left,
                gpui::Modifiers::none(),
            );
            visual.run_until_parked();
            assert_eq!(
                sharing.taken("window_drags_native"),
                0,
                "{selector} started a window drag"
            );
        }
    }
}
