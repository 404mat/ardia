use std::cell::RefCell;

use gpui::{AnyWindowHandle, AppContext as _, AsyncApp};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_RMENU};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, IsWindow, MSG, PM_REMOVE, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_GETMESSAGE, WM_KEYDOWN, WM_SYSKEYDOWN,
};

struct Watched {
    owner: isize,
    window: AnyWindowHandle,
    cx: AsyncApp,
}

struct PageKeys {
    watched: Vec<Watched>,
    hook: HHOOK,
}

impl PageKeys {
    fn drop_closed(&mut self) {
        self.watched
            .retain(|watched| unsafe { IsWindow(watched.owner as HWND) } != 0);
    }

    fn sync_hook(&mut self) {
        if self.watched.is_empty() {
            if !self.hook.is_null() {
                unsafe { UnhookWindowsHookEx(self.hook) };
                self.hook = std::ptr::null_mut();
            }
            return;
        }
        if self.hook.is_null() {
            self.hook = unsafe {
                SetWindowsHookExW(
                    WH_GETMESSAGE,
                    Some(message_hook),
                    std::ptr::null_mut(),
                    GetCurrentThreadId(),
                )
            };
            if self.hook.is_null() {
                log::warn!(
                    "browser shortcuts stay with a focused page: the key hook didn't install"
                );
            }
        }
    }
}

thread_local! {
    static PAGE_KEYS: RefCell<PageKeys> = const {
        RefCell::new(PageKeys {
            watched: Vec::new(),
            hook: std::ptr::null_mut(),
        })
    };
}

pub fn watch(owner: isize, window: AnyWindowHandle, cx: AsyncApp) {
    if owner == 0 {
        return;
    }
    PAGE_KEYS.with_borrow_mut(|keys| {
        keys.watched
            .retain(|watched| watched.owner != owner && watched.window != window);
        keys.drop_closed();
        keys.watched.push(Watched { owner, window, cx });
        keys.sync_hook();
    });
}

pub fn forget(window: AnyWindowHandle) {
    PAGE_KEYS.with_borrow_mut(|keys| {
        keys.watched.retain(|watched| watched.window != window);
        keys.drop_closed();
        keys.sync_hook();
    });
}

fn alt_gr_held() -> bool {
    unsafe { GetKeyState(i32::from(VK_RMENU)) < 0 }
}

pub fn taken_for(message: u32, target: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<isize> {
    if message != WM_KEYDOWN && message != WM_SYSKEYDOWN {
        return None;
    }
    let owner = crate::page_inert::page_owner(target)?;
    let (window, mut cx) = PAGE_KEYS.with_borrow(|keys| {
        keys.watched
            .iter()
            .find(|watched| watched.owner == owner)
            .map(|watched| (watched.window, watched.cx.clone()))
    })?;
    if alt_gr_held() {
        return None;
    }
    let keystroke = gpui_platform::windows_key_down_keystroke(message, wparam, lparam)?;
    match cx.update_window(window, |_, window, cx| {
        ardia_ui::keybindings::reserved_command_for(&keystroke, &window.context_stack(), cx)
    }) {
        Ok(command) => command.map(|_| owner),
        Err(_) => {
            if unsafe { IsWindow(owner as HWND) } == 0 {
                forget(window);
            }
            None
        }
    }
}

unsafe extern "system" fn message_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wparam == PM_REMOVE as WPARAM && lparam != 0 {
        let queued = lparam as *mut MSG;
        let seen = unsafe { std::ptr::read_unaligned(queued) };
        if let Some(owner) = taken_for(seen.message, seen.hwnd, seen.wParam, seen.lParam) {
            ardia_telemetry::counts::count("windows_page_shortcuts_taken");
            unsafe {
                SetFocus(owner as HWND);
                std::ptr::write_unaligned(&raw mut (*queued).hwnd, owner as HWND);
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, InteractiveElement, IntoElement, Render, Window};
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardState, SetKeyboardState, VK_CONTROL, VK_LCONTROL,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GWLP_HWNDPARENT, SetWindowLongPtrW, WM_KEYUP,
        WS_OVERLAPPEDWINDOW, WS_POPUP,
    };

    struct Browser {
        focus: gpui::FocusHandle,
    }

    impl Render for Browser {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::div()
                .key_context("ArdiaWindow BrowserWindow")
                .track_focus(&self.focus)
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn window(class: &[u16], style: u32) -> HWND {
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                style,
                0,
                0,
                200,
                200,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        }
    }

    struct ControlHeld([u8; 256]);

    impl ControlHeld {
        fn press() -> Self {
            let mut before = [0u8; 256];
            unsafe { GetKeyboardState(before.as_mut_ptr()) };
            let mut held = before;
            held[usize::from(VK_CONTROL)] = 0x80;
            held[usize::from(VK_LCONTROL)] = 0x80;
            unsafe { SetKeyboardState(held.as_ptr()) };
            Self(before)
        }
    }

    impl Drop for ControlHeld {
        fn drop(&mut self) {
            unsafe { SetKeyboardState(self.0.as_ptr()) };
        }
    }

    fn pressed(target: HWND, message: u32, key: u8, removed: bool) -> HWND {
        let scan = match key {
            b'T' => 0x14,
            b'C' => 0x2E,
            _ => 0,
        };
        let mut queued = MSG {
            hwnd: target,
            message,
            wParam: usize::from(key),
            lParam: (scan << 16) | 1,
            time: 0,
            pt: POINT { x: 0, y: 0 },
        };
        unsafe {
            message_hook(
                HC_ACTION as i32,
                if removed { PM_REMOVE as WPARAM } else { 0 },
                &mut queued as *mut MSG as LPARAM,
            )
        };
        queued.hwnd
    }

    #[gpui::test]
    fn a_reserved_shortcut_pressed_in_an_owned_page_goes_to_its_ardia_window(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(ardia_ui::keybindings::bind_defaults);
        let handle: AnyWindowHandle = cx
            .add_window(|window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                Browser { focus }
            })
            .into();
        cx.run_until_parked();

        let static_class = wide("STATIC");
        let owner = window(&static_class, WS_OVERLAPPEDWINDOW);
        let page = window(&static_class, WS_POPUP);
        let stranger = window(&static_class, WS_POPUP);
        let other_owner = window(&static_class, WS_OVERLAPPEDWINDOW);
        unsafe { SetWindowLongPtrW(page, GWLP_HWNDPARENT, owner as isize) };
        unsafe { SetWindowLongPtrW(stranger, GWLP_HWNDPARENT, other_owner as isize) };
        watch(owner as isize, handle, cx.to_async());

        let held = ControlHeld::press();
        assert_eq!(
            pressed(page, WM_KEYDOWN, b'T', true),
            owner,
            "Ctrl+T in the page goes to Ardia's window"
        );
        assert_eq!(
            pressed(page, WM_KEYDOWN, b'C', true),
            page,
            "Ctrl+C stays with the page"
        );
        assert_eq!(
            pressed(page, WM_KEYUP, b'T', true),
            page,
            "a release is never taken"
        );
        assert_eq!(
            pressed(page, WM_KEYDOWN, b'T', false),
            page,
            "a peek that leaves the key queued changes nothing"
        );
        assert_eq!(
            pressed(stranger, WM_KEYDOWN, b'T', true),
            stranger,
            "a page owned by a window Ardia doesn't watch keeps its keys"
        );
        assert_eq!(
            pressed(owner, WM_KEYDOWN, b'T', true),
            owner,
            "keys for Ardia's own window reach it as before"
        );
        drop(held);
        assert_eq!(
            pressed(page, WM_KEYDOWN, b'T', true),
            page,
            "a plain T is typing"
        );

        forget(handle);
        let _held = ControlHeld::press();
        assert_eq!(
            pressed(page, WM_KEYDOWN, b'T', true),
            page,
            "a forgotten window takes nothing"
        );
        PAGE_KEYS.with_borrow(|keys| assert!(keys.hook.is_null()));
        for window in [page, stranger, owner, other_owner] {
            unsafe { DestroyWindow(window) };
        }
    }
}
