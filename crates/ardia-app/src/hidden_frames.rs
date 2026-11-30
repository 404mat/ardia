use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use gpui::{AnyWindowHandle, App, Window};

pub const HIDDEN_FRAME_PACE: Duration = Duration::from_millis(16);

#[cfg(target_os = "macos")]
pub fn request_frame(window: &mut Window) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    unsafe {
        let layer: *mut AnyObject = msg_send![view, layer];
        if let Some(layer) = layer.as_ref() {
            let _: () = msg_send![layer, setNeedsDisplay];
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn request_frame(window: &mut Window) {
    let _ = window;
}

pub fn nudges_hidden_windows(background: bool) -> bool {
    nudges_hidden_windows_when(background, gpui::frame_tap::films_hidden_windows())
}

fn nudges_hidden_windows_when(background: bool, filmed: bool) -> bool {
    background && !filmed
}

pub fn keep_drawing(cx: &mut App) {
    nudge_on_demand(cx, request_frame);
}

fn nudge_on_demand(cx: &mut App, nudge: impl Fn(&mut Window) + 'static) {
    let nudge: Rc<dyn Fn(&mut Window)> = Rc::new(nudge);
    let scheduled: Rc<RefCell<HashSet<AnyWindowHandle>>> = Rc::default();
    let executor = cx.foreground_executor().clone();
    let async_cx = cx.to_async();
    cx.on_frame_demand(move |handle| {
        if !scheduled.borrow_mut().insert(handle) {
            return;
        }
        let scheduled = Rc::clone(&scheduled);
        let nudge = Rc::clone(&nudge);
        let mut cx = async_cx.clone();
        executor
            .spawn(async move {
                cx.background_executor().timer(HIDDEN_FRAME_PACE).await;
                scheduled.borrow_mut().remove(&handle);
                let _ = handle.update(&mut cx, |_, window, _| {
                    if window.wants_frame() {
                        nudge(window);
                    }
                });
            })
            .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext;
    use std::cell::Cell;

    struct Blank;

    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    #[gpui::test]
    fn idle_hidden_windows_get_no_nudges_and_a_refresh_gets_one_within_a_frame(
        cx: &mut gpui::TestAppContext,
    ) {
        let nudged = Rc::new(Cell::new(0));
        cx.update({
            let nudged = Rc::clone(&nudged);
            move |cx| nudge_on_demand(cx, move |_| nudged.set(nudged.get() + 1))
        });
        let window: AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.executor().advance_clock(HIDDEN_FRAME_PACE);
        cx.run_until_parked();
        nudged.set(0);

        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
        assert_eq!(nudged.get(), 0, "an idle hidden window was nudged");
        assert!(
            !cx.executor()
                .dispatcher()
                .as_test()
                .unwrap()
                .advance_clock_to_next_timer(),
            "a timer stays armed while every hidden window is idle"
        );

        cx.update_window(window, |_, window, _| {
            window.refresh();
            window.refresh();
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(nudged.get(), 0, "nudged before the frame pace");
        cx.executor().advance_clock(HIDDEN_FRAME_PACE);
        cx.run_until_parked();
        assert_eq!(nudged.get(), 1, "a dirty hidden window waits for one nudge");
    }

    #[test]
    fn hidden_windows_are_nudged_unless_the_frame_tap_films_them() {
        assert!(nudges_hidden_windows_when(true, false));
        assert!(!nudges_hidden_windows_when(true, true));
        assert!(!nudges_hidden_windows_when(false, false));
        assert!(!nudges_hidden_windows_when(false, true));
    }

    #[test]
    fn without_the_frame_tap_hidden_windows_are_nudged_as_before() {
        if std::env::var_os(gpui::frame_tap::FRAME_TAP_ENV).is_none() {
            assert!(nudges_hidden_windows(true));
            assert!(!nudges_hidden_windows(false));
        }
    }
}
