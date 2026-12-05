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
    windows: HashMap<WindowId, (isize, Weak<AppCoordinator>)>,
    hook: HHOOK,
}

impl Inert {
    fn owner(&self, native: isize) -> Option<(WindowId, Weak<AppCoordinator>)> {
        self.windows
            .iter()
            .find(|(_, (held, _))| *held == native)
            .map(|(window, (_, coordinator))| (window.clone(), coordinator.clone()))
    }

    fn sync_hook(&mut self) {
        if self.windows.is_empty() {
            if !self.hook.is_null() {
                unsafe { UnhookWindowsHookEx(self.hook) };
                self.hook = std::ptr::null_mut();
            }
        } else if self.hook.is_null() {
            self.hook = unsafe {
                SetWindowsHookExW(
                    WH_MOUSE,
                    Some(mouse_hook),
                    std::ptr::null_mut(),
                    GetCurrentThreadId(),
                )
            };
            if self.hook.is_null() {
                log::warn!("pages stay pressable under overlays: the mouse hook didn't install");
            }
        }
    }
}

thread_local! {
    static INERT: RefCell<Inert> = RefCell::new(Inert {
        windows: HashMap::new(),
        hook: std::ptr::null_mut(),
    });
}

pub fn hold(coordinator: Weak<AppCoordinator>, window: WindowId, native: isize) {
    INERT.with_borrow_mut(|state| {
        state
            .windows
            .retain(|held, (other, _)| *held == window || *other != native);
        state.windows.insert(window, (native, coordinator));
        state.sync_hook();
    });
}

pub fn release(window: &WindowId) {
    INERT.with_borrow_mut(|state| {
        state.windows.remove(window);
        state.sync_hook();
    });
}

pub fn is_inert(native: isize) -> bool {
    INERT.with_borrow(|state| state.owner(native).is_some())
}

#[cfg(test)]
fn hooked() -> bool {
    INERT.with_borrow(|state| !state.hook.is_null())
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
    let found = INERT.with_borrow(|state| state.owner(owner));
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
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GWLP_HWNDPARENT, SetWindowLongPtrW, WM_MOUSEMOVE,
        WM_MOUSEWHEEL, WS_OVERLAPPEDWINDOW, WS_POPUP,
    };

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

    fn pressed(target: HWND, message: u32) -> LRESULT {
        let info = MOUSEHOOKSTRUCT {
            pt: POINT { x: 20, y: 20 },
            hwnd: target,
            wHitTestCode: 1,
            dwExtraInfo: 0,
        };
        unsafe {
            mouse_hook(
                HC_ACTION as i32,
                message as WPARAM,
                &info as *const MOUSEHOOKSTRUCT as LPARAM,
            )
        }
    }

    fn coordinator(launch: &str) -> (Arc<AppCoordinator>, WindowId) {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch(launch),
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
        (coordinator, window_id)
    }

    #[test]
    fn button_presses_are_held_and_moves_and_wheels_pass() {
        assert_eq!(press_of(WM_LBUTTONDOWN), Some(Press::Down));
        assert_eq!(press_of(WM_RBUTTONDBLCLK), Some(Press::Down));
        assert_eq!(press_of(WM_NCLBUTTONDOWN), Some(Press::Down));
        assert_eq!(press_of(WM_LBUTTONUP), Some(Press::Up));
        assert_eq!(press_of(WM_MOUSEMOVE), None);
        assert_eq!(press_of(WM_MOUSEWHEEL), None);
    }

    #[test]
    fn a_press_on_a_page_under_an_overlay_reaches_the_app_and_never_the_page() {
        let class = wide("STATIC");
        let app = window(&class, WS_OVERLAPPEDWINDOW);
        let page = window(&class, WS_POPUP);
        assert!(!app.is_null() && !page.is_null());
        unsafe { SetWindowLongPtrW(page, GWLP_HWNDPARENT, app as isize) };
        let (coordinator, window_id) = coordinator("page-inert");

        assert_eq!(
            pressed(page, WM_LBUTTONDOWN),
            0,
            "a free page takes its press"
        );
        assert!(!coordinator.bridge.lock().page_presses.contains(&window_id));

        hold(
            Arc::downgrade(&coordinator),
            window_id.clone(),
            app as isize,
        );
        assert!(hooked(), "an open overlay installs the hook");
        assert_eq!(
            swallows(app, WM_LBUTTONDOWN),
            None,
            "the app window is never held"
        );
        assert_eq!(
            pressed(page, WM_MOUSEMOVE),
            0,
            "the pointer still moves over the page"
        );
        assert_eq!(
            pressed(page, WM_MOUSEWHEEL),
            0,
            "the page still scrolls under the wheel"
        );
        assert!(!coordinator.bridge.lock().page_presses.contains(&window_id));
        assert_eq!(
            pressed(page, WM_LBUTTONDOWN),
            1,
            "the first press is kept from the page"
        );
        assert!(
            coordinator.bridge.lock().page_presses.contains(&window_id),
            "and closes the overlay instead"
        );
        assert_eq!(
            pressed(page, WM_LBUTTONUP),
            1,
            "its release is kept from the page too"
        );

        release(&window_id);
        assert!(!hooked(), "the hook comes out once no overlay is open");
        assert_eq!(
            pressed(page, WM_LBUTTONDOWN),
            0,
            "the page is pressable again"
        );

        unsafe {
            DestroyWindow(page);
            DestroyWindow(app);
        }
    }

    #[test]
    fn a_window_closed_under_an_overlay_leaves_nothing_held_for_a_reused_handle() {
        let (coordinator, closed) = coordinator("page-inert-closed");
        let reused = 0x5150_isize;
        hold(Arc::downgrade(&coordinator), closed.clone(), reused);
        assert!(is_inert(reused) && hooked());
        release(&closed);
        assert!(
            !is_inert(reused),
            "a new window that gets the closed one's handle takes its own clicks"
        );
        assert!(
            !hooked(),
            "no overlay is open anywhere, so the hook is gone"
        );

        let other = WindowId::from("window-other");
        hold(Arc::downgrade(&coordinator), closed.clone(), reused);
        hold(Arc::downgrade(&coordinator), other.clone(), reused);
        assert_eq!(
            INERT.with_borrow(|state| state.owner(reused).map(|(window, _)| window)),
            Some(other.clone()),
            "a handle held again belongs only to the window that holds it now"
        );
        release(&closed);
        assert!(is_inert(reused));
        release(&other);
        assert!(!is_inert(reused) && !hooked());
    }
}
