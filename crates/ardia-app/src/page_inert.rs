use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Weak;

use ardia_state::WindowId;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GA_ROOT, GW_OWNER, GetAncestor, GetWindow, HC_ACTION, HHOOK, MOUSEHOOKSTRUCT,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_NCLBUTTONDBLCLK,
    WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMBUTTONDBLCLK, WM_NCMBUTTONDOWN, WM_NCMBUTTONUP,
    WM_NCRBUTTONDBLCLK, WM_NCRBUTTONDOWN, WM_NCRBUTTONUP, WM_NCXBUTTONDBLCLK, WM_NCXBUTTONDOWN,
    WM_NCXBUTTONUP, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDBLCLK,
    WM_XBUTTONDOWN, WM_XBUTTONUP,
};

use crate::coordinator::AppCoordinator;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

pub fn press_of(message: u32) -> Option<Press> {
    match message {
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_LBUTTONDBLCLK
        | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK | WM_XBUTTONDBLCLK | WM_NCLBUTTONDOWN
        | WM_NCRBUTTONDOWN | WM_NCMBUTTONDOWN | WM_NCXBUTTONDOWN | WM_NCLBUTTONDBLCLK
        | WM_NCRBUTTONDBLCLK | WM_NCMBUTTONDBLCLK | WM_NCXBUTTONDBLCLK => Some(Press::Down),
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP | WM_NCLBUTTONUP
        | WM_NCRBUTTONUP | WM_NCMBUTTONUP | WM_NCXBUTTONUP => Some(Press::Up),
        _ => None,
    }
}

struct Inert {
    windows: HashMap<isize, (WindowId, Weak<AppCoordinator>)>,
    hook: HHOOK,
}

thread_local! {
    static INERT: RefCell<Inert> = RefCell::new(Inert {
        windows: HashMap::new(),
        hook: std::ptr::null_mut(),
    });
}

pub fn set(coordinator: Weak<AppCoordinator>, window: WindowId, native: isize, inert: bool) {
    INERT.with_borrow_mut(|state| {
        if inert {
            state.windows.insert(native, (window, coordinator));
        } else {
            state.windows.remove(&native);
        }
        if state.windows.is_empty() {
            if !state.hook.is_null() {
                unsafe { UnhookWindowsHookEx(state.hook) };
                state.hook = std::ptr::null_mut();
            }
        } else if state.hook.is_null() {
            state.hook = unsafe {
                SetWindowsHookExW(
                    WH_MOUSE,
                    Some(mouse_hook),
                    std::ptr::null_mut(),
                    GetCurrentThreadId(),
                )
            };
            if state.hook.is_null() {
                log::warn!("pages stay pressable under overlays: the mouse hook didn't install");
            }
        }
    });
}

pub fn is_inert(native: isize) -> bool {
    INERT.with_borrow(|state| state.windows.contains_key(&native))
}

fn inert_owner(target: HWND) -> Option<isize> {
    if target.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(target, GA_ROOT) };
    if root.is_null() {
        return None;
    }
    let owner = unsafe { GetWindow(root, GW_OWNER) } as isize;
    (owner != 0 && is_inert(owner)).then_some(owner)
}

pub fn swallows(target: HWND, message: u32) -> Option<(Press, isize)> {
    let press = press_of(message)?;
    inert_owner(target).map(|owner| (press, owner))
}

fn pressed_in(owner: isize) {
    let found = INERT.with_borrow(|state| state.windows.get(&owner).cloned());
    if let Some((window, coordinator)) = found
        && let Some(coordinator) = coordinator.upgrade()
    {
        ardia_telemetry::counts::count("page_presses_held_by_overlays");
        coordinator.page_pressed_in(window);
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam != 0 {
        let info = unsafe { &*(lparam as *const MOUSEHOOKSTRUCT) };
        if let Some((press, owner)) = swallows(info.hwnd, wparam as u32) {
            if press == Press::Down {
                pressed_in(owner);
            }
            return 1;
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_HWNDPARENT, MSG,
        PM_REMOVE, PeekMessageW, PostMessageW, RegisterClassW, SetWindowLongPtrW, WNDCLASSW,
        WS_OVERLAPPEDWINDOW, WS_POPUP,
    };

    thread_local! {
        static PAGE_DOWNS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    unsafe extern "system" fn page_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if press_of(message) == Some(Press::Down) {
            PAGE_DOWNS.with(|downs| downs.set(downs.get() + 1));
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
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

    fn pump() {
        let mut message: MSG = unsafe { std::mem::zeroed() };
        while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe { DispatchMessageW(&message) };
        }
    }

    #[test]
    fn button_presses_are_held_and_moves_and_wheels_pass() {
        assert_eq!(press_of(WM_LBUTTONDOWN), Some(Press::Down));
        assert_eq!(press_of(WM_RBUTTONDBLCLK), Some(Press::Down));
        assert_eq!(press_of(WM_NCLBUTTONDOWN), Some(Press::Down));
        assert_eq!(press_of(WM_LBUTTONUP), Some(Press::Up));
        assert_eq!(
            press_of(windows_sys::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE),
            None
        );
        assert_eq!(
            press_of(windows_sys::Win32::UI::WindowsAndMessaging::WM_MOUSEWHEEL),
            None
        );
    }

    #[test]
    fn a_press_on_a_page_under_an_overlay_reaches_the_app_and_never_the_page() {
        let class = wide("ArdiaPageInertTest");
        let registration = WNDCLASSW {
            lpfnWndProc: Some(page_proc),
            hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
            lpszClassName: class.as_ptr(),
            ..unsafe { std::mem::zeroed() }
        };
        unsafe { RegisterClassW(&registration) };
        let app = window(&class, WS_OVERLAPPEDWINDOW);
        let page = window(&class, WS_POPUP);
        assert!(!app.is_null() && !page.is_null());
        unsafe { SetWindowLongPtrW(page, GWLP_HWNDPARENT, app as isize) };

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("page-inert"),
        ));
        let window_id = store.snapshot().window_order[0].clone();
        let engine: Arc<dyn ardia_engine::BrowserEngine> =
            Arc::new(ardia_engine::MockBrowserEngine::new());
        let coordinator = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig {
                scratch: true,
                ..Default::default()
            },
        );

        PAGE_DOWNS.with(|downs| downs.set(0));
        unsafe { PostMessageW(page, WM_LBUTTONDOWN, 1, 0) };
        pump();
        assert_eq!(
            PAGE_DOWNS.with(std::cell::Cell::get),
            1,
            "a free page takes its press"
        );

        set(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
            true,
        );
        assert_eq!(
            swallows(page, WM_LBUTTONDOWN),
            Some((Press::Down, app as isize))
        );
        assert_eq!(
            swallows(app, WM_LBUTTONDOWN),
            None,
            "the app window is never held"
        );
        PAGE_DOWNS.with(|downs| downs.set(0));
        unsafe { PostMessageW(page, WM_LBUTTONDOWN, 1, 0) };
        unsafe { PostMessageW(page, WM_LBUTTONUP, 0, 0) };
        pump();
        assert_eq!(
            PAGE_DOWNS.with(std::cell::Cell::get),
            0,
            "the page never sees a press while an overlay is open"
        );
        assert!(
            coordinator.bridge.lock().page_presses.contains(&window_id),
            "the press closes the overlay instead"
        );

        set(Arc::downgrade(&coordinator), window_id, app as isize, false);
        PAGE_DOWNS.with(|downs| downs.set(0));
        unsafe { PostMessageW(page, WM_LBUTTONDOWN, 1, 0) };
        pump();
        assert_eq!(
            PAGE_DOWNS.with(std::cell::Cell::get),
            1,
            "the page is pressable again"
        );

        unsafe {
            DestroyWindow(page);
            DestroyWindow(app);
        }
    }
}
