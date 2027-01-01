//! Window teardown after the HWND is gone.
//!
//! Closing a window from its title bar runs `DefWindowProc` → `DestroyWindow`
//! before GPUI drops the `WindowsWindow`. Upstream's `Drop` and deferred
//! teardown then call `ShowWindowAsync`, `RevokeDragDrop` and `DestroyWindow`
//! on a handle that no longer exists, and `mouse_position` calls
//! `ScreenToClient` on it, each logging `ERROR_INVALID_WINDOW_HANDLE`.
//! We record when `WM_DESTROY` arrives, revoke the drop target while the
//! handle is still valid, and skip the calls that would run on a dead handle.

use std::cell::Cell;

use gpui_util::ResultExt;
use windows::Win32::{
    Foundation::{ERROR_INVALID_WINDOW_HANDLE, HWND, POINT},
    Graphics::Gdi::ScreenToClient,
    System::Ole::RevokeDragDrop,
    UI::WindowsAndMessaging::{DestroyWindow, SW_HIDE, ShowWindowAsync},
};

pub(crate) fn ignore_closed_window(error: windows::core::Error) -> windows::core::Result<()> {
    if error.code() == ERROR_INVALID_WINDOW_HANDLE.to_hresult() {
        Ok(())
    } else {
        Err(error)
    }
}

pub(crate) fn clear_bounds_callbacks(callbacks: &crate::window::Callbacks) {
    callbacks.resize.take();
    callbacks.moved.take();
}

pub(crate) fn clear_frame_callbacks(state: &crate::window::WindowsWindowState) {
    state.callbacks.request_frame.take();
    state.restore_from_minimized.take();
}

#[derive(Default)]
pub(crate) struct Teardown {
    destroyed: Cell<bool>,
    dropped: Cell<bool>,
}

impl Teardown {
    /// The HWND has been destroyed and must not be used any more.
    pub(crate) fn destroyed(&self) -> bool {
        self.destroyed.get()
    }

    pub(crate) fn dropped(&self) -> bool {
        self.dropped.get()
    }

    pub(crate) fn closed(&self) -> bool {
        self.destroyed() || self.dropped()
    }
}

pub(crate) fn on_drop(teardown: &Teardown) {
    teardown.dropped.set(true);
}

/// Called from `WM_DESTROY`, while the handle is still valid.
pub(crate) fn on_destroy(teardown: &Teardown, hwnd: HWND) {
    teardown.destroyed.set(true);
    crate::fast::popup_host::destroyed(hwnd);
    unsafe { RevokeDragDrop(hwnd).ok() };
}

/// Deferred teardown from `Drop`; the drop target was revoked in `WM_DESTROY`
/// or is revoked by `DestroyWindow` sending it.
pub(crate) fn destroy_window(teardown: &Teardown, hwnd: HWND) {
    if !teardown.destroyed() {
        unsafe { DestroyWindow(hwnd).log_err() };
    }
}

/// `Drop` hides the window before destroying it; nothing to hide once destroyed.
pub(crate) fn hide_window(teardown: &Teardown, hwnd: HWND) {
    if !teardown.destroyed() {
        unsafe { ShowWindowAsync(hwnd, SW_HIDE).ok().log_err() };
    }
}

/// Converts `point` to client coordinates. After `WM_DESTROY` there is no
/// client area, so `point` is left in screen coordinates.
pub(crate) fn to_client(teardown: &Teardown, hwnd: HWND, point: &mut POINT) {
    if !teardown.destroyed() {
        unsafe { ScreenToClient(hwnd, point).ok().log_err() };
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use gpui::PlatformWindow;
    use windows::Win32::{
        Foundation::{ERROR_ACCESS_DENIED, HWND, WPARAM},
        UI::WindowsAndMessaging::{
            IsWindow, SIZE_MINIMIZED, SIZE_RESTORED, SendMessageW, WM_PAINT, WM_SIZE,
        },
    };

    use crate::fast::title_bar_pointer_tests::with_window;

    fn on_frame(window: &dyn PlatformWindow, frame: impl Fn() + 'static) -> Rc<Cell<usize>> {
        let frames = Rc::new(Cell::new(0));
        let count = frames.clone();
        window.on_request_frame(Box::new(move |_| {
            count.set(count.get() + 1);
            frame();
        }));
        frames
    }

    fn resize(hwnd: HWND, kind: u32) {
        unsafe { SendMessageW(hwnd, WM_SIZE, Some(WPARAM(kind as usize)), None) };
    }

    fn paint(hwnd: HWND) {
        assert!(unsafe { IsWindow(Some(hwnd)) }.as_bool(), "it still exists");
        unsafe { SendMessageW(hwnd, WM_PAINT, None, None) };
    }

    #[test]
    fn a_window_closed_while_minimized_draws_no_frame_when_it_is_restored() {
        with_window(|window, hwnd| {
            let frames = on_frame(&*window, || {});
            resize(hwnd, SIZE_MINIMIZED);
            drop(window);
            resize(hwnd, SIZE_RESTORED);
            paint(hwnd);
            assert_eq!(frames.get(), 0);
        });
    }

    #[test]
    fn a_closed_window_draws_no_frame_before_it_is_destroyed() {
        with_window(|window, hwnd| {
            let frames = on_frame(&*window, || {});
            paint(hwnd);
            assert_eq!(frames.get(), 1, "an open window draws");
            drop(window);
            paint(hwnd);
            assert_eq!(frames.get(), 1);
        });
    }

    #[test]
    fn a_window_that_closes_in_its_own_frame_draws_no_other() {
        with_window(|window, hwnd| {
            let open = Rc::new(RefCell::new(None));
            let closing = open.clone();
            let frames = on_frame(&*window, move || drop(closing.take()));
            open.replace(Some(window));
            paint(hwnd);
            assert!(open.borrow().is_none(), "the first frame closed it");
            paint(hwnd);
            assert_eq!(frames.get(), 1);
        });
    }

    #[test]
    fn vsync_dispatch_preserves_unrelated_errors() {
        let code = ERROR_ACCESS_DENIED.to_hresult();
        let result = super::ignore_closed_window(windows::core::Error::from(code));
        assert_eq!(result.unwrap_err().code(), code);
    }

    #[test]
    fn a_window_is_closed_once_it_is_dropped_or_destroyed() {
        let teardown = super::Teardown::default();
        assert!(!teardown.closed());
        super::on_drop(&teardown);
        assert!(teardown.closed());
        let teardown = super::Teardown::default();
        teardown.destroyed.set(true);
        assert!(teardown.closed());
    }

    #[test]
    fn deferred_destruction_drops_both_bounds_callbacks() {
        let callbacks = crate::window::Callbacks::default();
        callbacks.resize.set(Some(Box::new(|_, _| {})));
        callbacks.moved.set(Some(Box::new(|| {})));
        super::clear_bounds_callbacks(&callbacks);
        assert!(callbacks.resize.take().is_none());
        assert!(callbacks.moved.take().is_none());
    }
}
