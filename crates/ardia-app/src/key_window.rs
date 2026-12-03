use std::sync::Arc;

use ardia_ui::host_data::HostTopics;

use crate::coordinator::AppCoordinator;

pub fn install(coordinator: &Arc<AppCoordinator>) {
    let weak = Arc::downgrade(coordinator);
    observe(move || {
        if let Some(coordinator) = weak.upgrade() {
            coordinator.signal.emit(HostTopics::KEY_WINDOW);
        }
    });
}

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
fn observe(changed: impl Fn() + 'static) {
    use std::ptr::NonNull;
    use std::rc::Rc;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    const KEY_CHANGES: [&str; 2] = [
        "NSWindowDidBecomeKeyNotification",
        "NSApplicationDidResignActiveNotification",
    ];
    let changed = Rc::new(changed);
    unsafe {
        let center: Option<Retained<AnyObject>> =
            msg_send![class!(NSNotificationCenter), defaultCenter];
        let queue: Option<Retained<AnyObject>> = msg_send![class!(NSOperationQueue), mainQueue];
        let (Some(center), Some(queue)) = (center, queue) else {
            return;
        };
        for name in KEY_CHANGES {
            let changed = Rc::clone(&changed);
            let block = RcBlock::new(move |_: NonNull<AnyObject>| changed());
            let name = NSString::from_str(name);
            let nothing: *const AnyObject = std::ptr::null();
            let observer: Option<Retained<AnyObject>> = msg_send![
                &*center,
                addObserverForName: &*name,
                object: nothing,
                queue: &*queue,
                usingBlock: &*block
            ];
            std::mem::forget(observer);
            std::mem::forget(block);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn observe(changed: impl Fn() + 'static) {
    let _ = changed;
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
