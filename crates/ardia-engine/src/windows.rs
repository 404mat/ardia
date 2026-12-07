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

pub(crate) fn destroy_hidden_window(window_handle: u64) {
    let window = window_handle as usize as *mut c_void;
    if window.is_null() || unsafe { IsWindow(window) } == 0 {
        return;
    }
    unsafe { DestroyWindow(window) };
}
