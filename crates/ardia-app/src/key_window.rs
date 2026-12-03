#[cfg(target_os = "macos")]
pub fn belongs_to(window: &gpui::Window) -> bool {
    mac::belongs_to(window)
}

#[cfg(not(target_os = "macos"))]
pub fn belongs_to(window: &gpui::Window) -> bool {
    let _ = window;
    false
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};

    const OWNER_DEPTH: usize = 8;

    fn ns_window_of(window: &gpui::Window) -> Option<Retained<AnyObject>> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        unsafe {
            let ns_window: *mut AnyObject = msg_send![view, window];
            Retained::retain(ns_window)
        }
    }

    fn key_window() -> Option<Retained<AnyObject>> {
        let class = AnyClass::get(c"NSApplication")?;
        unsafe {
            let app: *mut AnyObject = msg_send![class, sharedApplication];
            if app.is_null() {
                return None;
            }
            let active: bool = msg_send![app, isActive];
            if !active {
                return None;
            }
            msg_send![app, keyWindow]
        }
    }

    fn owner_of(window: &AnyObject) -> Option<Retained<AnyObject>> {
        unsafe {
            let sheet_parent: Option<Retained<AnyObject>> = msg_send![window, sheetParent];
            sheet_parent.or_else(|| msg_send![window, parentWindow])
        }
    }

    pub fn belongs_to(window: &gpui::Window) -> bool {
        let Some(own) = ns_window_of(window) else {
            return false;
        };
        let mut current = key_window();
        for _ in 0..OWNER_DEPTH {
            let Some(candidate) = current else {
                return false;
            };
            if std::ptr::eq(&*candidate, &*own) {
                return true;
            }
            current = owner_of(&candidate);
        }
        false
    }
}
