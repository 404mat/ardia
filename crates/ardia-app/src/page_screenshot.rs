use ardia_engine::{Reply, ScreenshotCopy};
use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, TabId};
use ardia_ui::popovers::toast::toast;

use crate::coordinator::AppCoordinator;
use crate::menu_bridge::CommandOutcome;

pub const COPIED: &str = "Copied Screenshot";
pub const NOT_CAPTURED: &str = "Couldn't capture this page";
pub const COPIED_SYMBOL: &str = "camera.viewfinder";
pub const FAILED_SYMBOL: &str = "exclamationmark.triangle";
pub const COPIES: &str = "screenshot_copies";
pub const FAILURES: &str = "screenshot_copy_failures";

pub fn captures_page(url: &str) -> bool {
    !url.is_empty() && !ardia_ui::pages::is_internal(url)
}

pub fn counted_field(copy: &ScreenshotCopy) -> Option<&'static str> {
    if copy.left_unreported() {
        None
    } else if copy.ok {
        Some(COPIES)
    } else {
        Some(FAILURES)
    }
}

pub fn screenshot_toast(copy: &ScreenshotCopy, now: i64) -> Option<Toast> {
    let (message, symbol) = match counted_field(copy)? {
        COPIES => (
            format!("{COPIED}\n{} × {}", copy.width, copy.height),
            COPIED_SYMBOL,
        ),
        _ => (NOT_CAPTURED.to_owned(), FAILED_SYMBOL),
    };
    let mut shown = toast(message, ToastKind::Info, None, now);
    shown.icon = Some(symbol.to_owned());
    Some(shown)
}

impl AppCoordinator {
    pub(crate) fn copy_page_screenshot(&self, tab: &TabId) -> Result<CommandOutcome, String> {
        let state = self.store().snapshot();
        let listed = state.tab(tab.as_str()).ok_or("there's no tab")?;
        if !captures_page(&listed.url) || !self.has_capture_target(tab) {
            return Err("this tab has no page to capture".to_owned());
        }
        let window = listed.window_id.clone();
        let consent = crate::counted::token();
        let reply = self.screenshot_reply(tab);
        let me = self.weak();
        self.spawn(async move {
            let copy = reply
                .await
                .unwrap_or_else(|problem| ScreenshotCopy::refused(&problem.to_string()));
            let Some(field) = counted_field(&copy) else {
                return;
            };
            ardia_telemetry::counts::add_for(consent.as_ref(), field, 1);
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Some(toast) = screenshot_toast(&copy, ardia_state::store::now_ms()) {
                let _ = me.dispatch_quietly(Action::PushToast { window, toast });
            }
        });
        Ok(CommandOutcome::Ran)
    }

    pub(crate) fn has_capture_target(&self, tab: &TabId) -> bool {
        #[cfg(target_os = "macos")]
        if crate::webkit::page::view(tab).is_some() {
            return true;
        }
        self.engine_tab(tab).is_some()
    }

    fn screenshot_reply(&self, tab: &TabId) -> Reply<ScreenshotCopy> {
        #[cfg(target_os = "macos")]
        if let Some(view) = crate::webkit::page::view(tab) {
            return unsafe { ardia_engine::macos::copy_view_screenshot(view) };
        }
        match (self.engine_tab(tab), self.engine()) {
            (Some(engine_tab), Some(engine)) => engine.copy_screenshot(engine_tab),
            _ => Reply::ok(ScreenshotCopy::refused(ScreenshotCopy::NO_PAGE)),
        }
    }
}
