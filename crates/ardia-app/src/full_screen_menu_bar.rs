use ardia_engine::NativeWindowHandle;

const AUTO_HIDE_DOCK: usize = 1 << 0;
const HIDE_DOCK: usize = 1 << 1;
const AUTO_HIDE_MENU_BAR: usize = 1 << 2;
const HIDE_MENU_BAR: usize = 1 << 3;

pub fn presentation(proposed: usize, hides: bool, system_keeps_menu_bar: bool) -> Option<usize> {
    if !hides || !system_keeps_menu_bar || proposed & HIDE_MENU_BAR != 0 {
        return None;
    }
    Some((proposed & !(AUTO_HIDE_DOCK | AUTO_HIDE_MENU_BAR)) | HIDE_DOCK | HIDE_MENU_BAR)
}

pub fn set(handle: NativeWindowHandle, hides: bool) {
    #[cfg(target_os = "macos")]
    mac::set(handle, hides);
    #[cfg(not(target_os = "macos"))]
    let _ = (handle, hides);
}

pub fn hid(handle: NativeWindowHandle) -> bool {
    #[cfg(target_os = "macos")]
    return mac::hid(handle);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = handle;
        false
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::collections::{HashMap, HashSet};

    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::sel;
    use objc2_foundation::NSString;
    use parking_lot::Mutex;

    use ardia_engine::NativeWindowHandle;

    #[derive(Clone, Copy, Default)]
    struct Choice {
        hid: bool,
    }

    static WINDOWS: Mutex<Option<HashMap<usize, Choice>>> = Mutex::new(None);
    static HOOKED: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

    type PresentationOptions =
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, usize) -> usize;

    fn system_keeps_menu_bar() -> bool {
        unsafe {
            let defaults: *mut AnyObject =
                msg_send![objc2::class!(NSUserDefaults), standardUserDefaults];
            if defaults.is_null() {
                return false;
            }
            let global: *mut AnyObject = msg_send![
                defaults,
                persistentDomainForName: &*NSString::from_str("NSGlobalDomain")
            ];
            if global.is_null() {
                return false;
            }
            let value: *mut AnyObject = msg_send![
                global,
                objectForKey: &*NSString::from_str("AppleMenuBarVisibleInFullscreen")
            ];
            if value.is_null() {
                return false;
            }
            let answers: Bool = msg_send![value, respondsToSelector: sel!(boolValue)];
            if !answers.as_bool() {
                return false;
            }
            let keeps: Bool = msg_send![value, boolValue];
            keeps.as_bool()
        }
    }

    unsafe extern "C-unwind" fn presentation_options(
        _delegate: *mut AnyObject,
        _cmd: Sel,
        window: *mut AnyObject,
        proposed: usize,
    ) -> usize {
        let key = window as usize;
        let hides = WINDOWS
            .lock()
            .as_ref()
            .is_some_and(|windows| windows.contains_key(&key));
        let chosen = super::presentation(proposed, hides, hides && system_keeps_menu_bar());
        if let Some(choice) = WINDOWS.lock().as_mut().and_then(|w| w.get_mut(&key)) {
            choice.hid = chosen.is_some();
        }
        chosen.unwrap_or(proposed)
    }

    fn hook(window: *mut AnyObject) -> bool {
        let delegate: *mut AnyObject = unsafe { msg_send![window, delegate] };
        if delegate.is_null() {
            return false;
        }
        let class: *const AnyClass = unsafe { msg_send![delegate, class] };
        if class.is_null() {
            return false;
        }
        let mut hooked = HOOKED.lock();
        let hooked = hooked.get_or_insert_with(HashSet::new);
        if hooked.contains(&(class as usize)) {
            return true;
        }
        let selector = sel!(window:willUseFullScreenPresentationOptions:);
        let class_ref = unsafe { &*class };
        if class_ref.instance_method(selector).is_some() {
            log::warn!(
                "page full screen menu bar: {} already chooses its full-screen options",
                class_ref.name().to_string_lossy()
            );
            return false;
        }
        let ours: PresentationOptions = presentation_options;
        let added = unsafe {
            objc2::ffi::class_addMethod(
                class as *mut AnyClass,
                selector,
                std::mem::transmute::<PresentationOptions, Imp>(ours),
                c"Q@:@Q".as_ptr(),
            )
        };
        if added.as_bool() {
            hooked.insert(class as usize);
        }
        added.as_bool()
    }

    pub fn set(handle: NativeWindowHandle, hides: bool) {
        if !crate::acted_full_screen::plausible_object(handle) {
            return;
        }
        let window = handle.0 as *mut AnyObject;
        let mut windows = WINDOWS.lock();
        let windows = windows.get_or_insert_with(HashMap::new);
        if hides && hook(window) {
            windows.insert(window as usize, Choice::default());
        } else {
            windows.remove(&(window as usize));
        }
    }

    pub fn hid(handle: NativeWindowHandle) -> bool {
        WINDOWS
            .lock()
            .as_ref()
            .and_then(|windows| windows.get(&(handle.0 as usize)))
            .is_some_and(|choice| choice.hid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_SCREEN: usize = 1 << 10;
    const PROPOSED: usize = FULL_SCREEN | AUTO_HIDE_MENU_BAR | AUTO_HIDE_DOCK;

    #[test]
    fn a_page_full_screen_hides_the_menu_bar_and_dock_only_when_the_system_keeps_the_menu_bar() {
        assert_eq!(
            presentation(PROPOSED, false, true),
            None,
            "window full screen follows the setting"
        );
        assert_eq!(
            presentation(PROPOSED, true, false),
            None,
            "the system already auto-hides it, so a move to the top still shows it"
        );
        assert_eq!(
            presentation(PROPOSED, true, true),
            Some(FULL_SCREEN | HIDE_MENU_BAR | HIDE_DOCK)
        );
        let hidden = FULL_SCREEN | HIDE_MENU_BAR | HIDE_DOCK;
        assert_eq!(presentation(hidden, true, true), None);
    }
}
