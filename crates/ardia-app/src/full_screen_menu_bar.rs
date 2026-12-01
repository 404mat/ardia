#[cfg(target_os = "macos")]
mod platform {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::{MainThreadMarker, NSEdgeInsets, NSPoint, NSRect, NSString};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const MENU_CLASS: u32 = u32::from_be_bytes(*b"menu");
    const MENU_BAR_SHOWN: u32 = 2000;
    const MENU_BAR_HIDDEN: u32 = 2001;
    const NOT_HANDLED: i32 = -9874;

    #[repr(C)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn InstallEventHandler(
            target: *mut c_void,
            handler: Handler,
            count: u32,
            list: *const EventTypeSpec,
            data: *mut c_void,
            out: *mut *mut c_void,
        ) -> i32;
    }

    thread_local! {
        static CHANGED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    }

    fn changed() {
        CHANGED.with(|changed| {
            if let Some(changed) = changed.borrow().as_ref() {
                changed();
            }
        });
    }

    fn changed_without_unwinding() {
        if std::panic::catch_unwind(changed).is_err() {
            log::error!("full screen: a menu bar listener panicked");
        }
    }

    extern "C" fn menu_bar_moved(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
        changed_without_unwinding();
        NOT_HANDLED
    }

    pub fn watch(on_change: impl Fn() + 'static) {
        if MainThreadMarker::new().is_none() {
            return;
        }
        CHANGED.with(|changed| *changed.borrow_mut() = Some(Box::new(on_change)));
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let kinds = [MENU_BAR_SHOWN, MENU_BAR_HIDDEN].map(|event_kind| EventTypeSpec {
                event_class: MENU_CLASS,
                event_kind,
            });
            let mut handler = std::ptr::null_mut();
            let status = unsafe {
                InstallEventHandler(
                    GetApplicationEventTarget(),
                    menu_bar_moved,
                    kinds.len() as u32,
                    kinds.as_ptr(),
                    std::ptr::null_mut(),
                    &mut handler,
                )
            };
            if status != 0 {
                log::warn!("full screen: menu bar events unavailable, InstallEventHandler returned {status}");
            }
            observe_space_changes();
        });
    }

    fn observe_space_changes() {
        unsafe {
            let workspace: Option<Retained<AnyObject>> =
                msg_send![class!(NSWorkspace), sharedWorkspace];
            let Some(workspace) = workspace else {
                return;
            };
            let center: Option<Retained<AnyObject>> = msg_send![&*workspace, notificationCenter];
            let queue: Option<Retained<AnyObject>> = msg_send![class!(NSOperationQueue), mainQueue];
            let (Some(center), Some(queue)) = (center, queue) else {
                return;
            };
            let block = RcBlock::new(|_: NonNull<AnyObject>| changed_without_unwinding());
            let name = NSString::from_str("NSWorkspaceActiveSpaceDidChangeNotification");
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

    pub fn shown_over(window: &gpui::Window) -> bool {
        if MainThreadMarker::new().is_none() {
            return false;
        }
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return false;
        };
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        let ns_window: *mut AnyObject = unsafe { msg_send![view, window] };
        if ns_window.is_null() {
            return false;
        }
        let on_active_space: Bool = unsafe { msg_send![ns_window, isOnActiveSpace] };
        if !on_active_space.as_bool() {
            return false;
        }
        let screen: *mut AnyObject = unsafe { msg_send![ns_window, screen] };
        if screen.is_null() {
            return false;
        }
        let screen_frame: NSRect = unsafe { msg_send![screen, frame] };
        let screen_top = screen_frame.origin.y + screen_frame.size.height;
        let window_frame: NSRect = unsafe { msg_send![ns_window, frame] };
        let safe_area: NSEdgeInsets = unsafe { msg_send![screen, safeAreaInsets] };
        let spans_screen = window_frame.size.width >= screen_frame.size.width - 0.5;
        let window_top = window_frame.origin.y + window_frame.size.height;
        if spans_screen && window_top < screen_top - safe_area.top - 0.5 {
            return true;
        }
        let visible: Bool = unsafe { msg_send![class!(NSMenu), menuBarVisible] };
        let pointer: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
        let pointer_on_screen = pointer.x >= screen_frame.origin.x
            && pointer.x < screen_frame.origin.x + screen_frame.size.width
            && pointer.y >= screen_frame.origin.y
            && pointer.y <= screen_top;
        visible.as_bool() && (pointer_on_screen || safe_area.top > 0.0)
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    pub fn watch(_on_change: impl Fn() + 'static) {}

    pub fn shown_over(_window: &gpui::Window) -> bool {
        false
    }
}

pub fn shown_over(window: &gpui::Window, on_change: impl Fn() + 'static) -> bool {
    platform::watch(on_change);
    platform::shown_over(window)
}
