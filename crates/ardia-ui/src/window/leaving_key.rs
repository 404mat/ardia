use ardia_state::Action;
use ardia_state::windows::Popover;
use gpui::{Context, Window};

use crate::window::browser_window::BrowserWindowView;

pub fn closes_on_leaving_key(popover: &Popover) -> bool {
    match popover {
        Popover::SiteControls | Popover::Zoom | Popover::Downloads | Popover::BlockedPopups => true,
        Popover::Custom(name) => name == crate::site::render::HIDDEN_ELEMENTS_POPOVER,
        _ => false,
    }
}

impl BrowserWindowView {
    pub(crate) fn close_popovers_on_leaving_key(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.is_window_active() || self.host.key_window_belongs_to(window) {
            return;
        }
        let popover = self
            .state
            .window(self.window_id.as_str())
            .and_then(|w| w.chrome.popover.clone())
            .filter(closes_on_leaving_key);
        let bar_menu = crate::bookmarks_bar::escape(&self.window_id, cx);
        let folder_panel = crate::sidebar::folders::close_folder_panel_in(&self.window_id);
        let menu = self.ui.menu.take().is_some();
        if popover.is_none() && !bar_menu && !folder_panel && !menu {
            return;
        }
        ardia_telemetry::counts::count("popover_closes_on_deactivate");
        if popover.is_some() {
            self.dispatch(
                Action::SetPopover {
                    window: self.window_id.clone(),
                    popover: None,
                },
                window,
                cx,
            );
        }
        cx.notify();
    }
}
