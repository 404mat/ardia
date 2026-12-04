use ardia_state::shortcuts::Platform;
use gpui::{AnyElement, IntoElement, ParentElement, Styled, WindowControlArea, div, prelude::*};

use crate::primitives::icons::{Icon, icon};
use crate::scale::px;
use crate::window::chrome::Chrome;

pub const BUTTON: f32 = 16.0;
pub const PITCH: f32 = 18.0;
pub const GLYPH: f32 = 10.0;
pub const LEAD: f32 = 7.0;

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

pub fn controls(platform: Platform, maximized: bool) -> Vec<Control> {
    let mut out = Vec::new();
    if crate::sidebar::app_menu::shown_on(platform) {
        out.push(Control::Menu);
    }
    if platform == Platform::Windows {
        out.push(Control::Minimize);
        out.push(if maximized {
            Control::Restore
        } else {
            Control::Maximize
        });
        out.push(Control::Close);
    }
    out
}

pub fn control_center(first_light: [f32; 2], index: usize) -> [f32; 2] {
    [first_light[0] - LEAD + index as f32 * PITCH, first_light[1]]
}

pub fn window_controls(
    c: &Chrome,
    platform: Platform,
    maximized: bool,
    origin: [f32; 2],
) -> Vec<AnyElement> {
    let Some(first) = c.layout.lights else {
        return Vec::new();
    };
    let first = [first[0] - origin[0], first[1] - origin[1]];
    let p = *c.p;
    controls(platform, maximized)
        .into_iter()
        .enumerate()
        .map(|(index, control)| {
            let center = control_center(first, index);
            let selector = control.selector();
            let place = |this: gpui::Div| {
                this.debug_selector(move || selector.into())
                    .absolute()
                    .left(px(center[0] - BUTTON / 2.0))
                    .top(px(center[1] - BUTTON / 2.0))
            };
            match control.area() {
                None => place(div())
                    .child(crate::sidebar::app_menu::button(
                        c,
                        BUTTON,
                        BUTTON / 2.0,
                        GLYPH,
                    ))
                    .into_any_element(),
                Some(area) => {
                    let hover = if control == Control::Close {
                        p.destructive
                    } else {
                        p.toolbar_hover
                    };
                    place(div())
                        .id(selector)
                        .size(px(BUTTON))
                        .rounded(px(BUTTON / 2.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .window_control_area(area)
                        .hover(move |style| style.bg(hover))
                        .child(icon(control.glyph(), GLYPH, p.icon))
                        .into_any_element()
                }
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
        assert!(controls(Platform::Mac, false).is_empty());
        assert_eq!(controls(Platform::Linux, false), vec![Control::Menu]);
        assert_eq!(
            controls(Platform::Windows, false),
            vec![
                Control::Menu,
                Control::Minimize,
                Control::Maximize,
                Control::Close
            ]
        );
        assert_eq!(controls(Platform::Windows, true)[2], Control::Restore);
        assert_eq!(
            controls(Platform::Windows, false)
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
}
