use std::ffi::c_void;
use std::ptr::{null, null_mut};

use crate::desktop::{ApiTransport, ArdiaEngineApi, DesktopEngine};
use crate::error::{EngineError, EngineResult};
use crate::types::{EngineBackend, Rect};

pub type WindowsEngine = DesktopEngine<ApiTransport>;

#[allow(clippy::missing_safety_doc)]
pub unsafe fn from_api(api: *const ArdiaEngineApi) -> EngineResult<WindowsEngine> {
    DesktopEngine::new(unsafe { ApiTransport::new(api, EngineBackend::Windows) }?)
}

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const OFF_SCREEN: i32 = -32000;
const LARGEST_SIDE: f64 = 16384.0;

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: *mut c_void,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *const c_void,
    ) -> *mut c_void;
    fn DestroyWindow(window: *mut c_void) -> i32;
    fn IsWindow(window: *mut c_void) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn side(value: f64) -> i32 {
    value.round().clamp(1.0, LARGEST_SIDE) as i32
}

pub(crate) fn create_hidden_window(frame: Rect) -> EngineResult<u64> {
    let class = wide("STATIC");
    let title = wide("Ardia hidden pages");
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            OFF_SCREEN,
            OFF_SCREEN,
            side(frame.width),
            side(frame.height),
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    if window.is_null() {
        return Err(EngineError::failed(format!(
            "Windows didn't make a hidden page window: {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(window as usize as u64)
}

pub(crate) fn destroy_hidden_window(window_handle: u64) -> EngineResult<()> {
    let window = window_handle as usize as *mut c_void;
    if window.is_null() || unsafe { IsWindow(window) } == 0 {
        return Ok(());
    }
    if unsafe { DestroyWindow(window) } != 0 {
        return Ok(());
    }
    Err(EngineError::failed(format!(
        "Windows didn't destroy a hidden page window: {}",
        std::io::Error::last_os_error()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(C)]
    #[derive(Default)]
    struct Bounds {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsWindowVisible(window: *mut c_void) -> i32;
        fn GetWindowRect(window: *mut c_void, bounds: *mut Bounds) -> i32;
        fn GetForegroundWindow() -> *mut c_void;
    }

    #[test]
    fn a_hidden_page_window_stays_invisible_off_screen_and_unfocused_until_destroyed() {
        let foreground = unsafe { GetForegroundWindow() };
        let handle = create_hidden_window(Rect::new(0.0, 0.0, 400.0, 300.0)).unwrap();
        let window = handle as usize as *mut c_void;
        assert_ne!(unsafe { IsWindow(window) }, 0);
        assert_eq!(unsafe { IsWindowVisible(window) }, 0);
        let mut bounds = Bounds::default();
        assert_ne!(unsafe { GetWindowRect(window, &mut bounds) }, 0);
        assert_eq!((bounds.left, bounds.top), (OFF_SCREEN, OFF_SCREEN));
        assert_eq!(
            (bounds.right - bounds.left, bounds.bottom - bounds.top),
            (400, 300)
        );
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        assert_eq!(destroy_hidden_window(handle), Ok(()));
        assert_eq!(unsafe { IsWindow(window) }, 0);
        assert_eq!(
            destroy_hidden_window(handle),
            Ok(()),
            "a window already gone counts as destroyed"
        );
    }

    #[test]
    fn a_hidden_page_window_side_is_clamped_to_what_windows_takes() {
        assert_eq!(side(0.0), 1);
        assert_eq!(side(-5.0), 1);
        assert_eq!(side(400.4), 400);
        assert_eq!(side(1.0e9), LARGEST_SIDE as i32);
    }
}
