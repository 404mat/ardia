use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::{TabId, WindowId};

pub const AUTO_SCROLL_ZONE: f32 = 48.0;
pub const AUTO_SCROLL_MAX: f32 = 14.0;
pub const LIFT_SLOP: f32 = 12.0;
pub const USER_SCROLL_QUIET: Duration = Duration::from_millis(200);

pub fn auto_scroll_speed(pointer: f32, (left, right): (f32, f32), offset: f32, max: f32) -> f32 {
    let into = |depth: f32| AUTO_SCROLL_MAX * (depth.max(0.0) / AUTO_SCROLL_ZONE).min(1.0);
    if pointer < left + AUTO_SCROLL_ZONE && offset > 0.5 {
        return -(into(left + AUTO_SCROLL_ZONE - pointer)).max(1.0);
    }
    if pointer > right - AUTO_SCROLL_ZONE && offset < max - 0.5 {
        return into(pointer - (right - AUTO_SCROLL_ZONE)).max(1.0);
    }
    0.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reveal {
    Now,
    Skip,
    AfterPress,
    AfterScroll(Duration),
}

#[derive(Default)]
struct StripScroll {
    viewport: Option<(f32, f32)>,
    pointer: Option<(f32, f32)>,
    scrolled: f32,
    pressed: bool,
    user_scroll_at: Option<Instant>,
    held_for_press: Option<TabId>,
    held_for_scroll: Option<TabId>,
    quiet_armed: bool,
    skip_reveal: bool,
}

thread_local! {
    static SCROLLS: RefCell<HashMap<WindowId, StripScroll>> = RefCell::new(HashMap::new());
}

fn with<R>(window: &WindowId, f: impl FnOnce(&mut StripScroll) -> R) -> R {
    SCROLLS.with(|s| f(s.borrow_mut().entry(window.clone()).or_default()))
}

pub fn forget(window: &WindowId) {
    SCROLLS.with(|s| s.borrow_mut().remove(window));
}

#[cfg(test)]
pub(crate) fn kept_for(window: &WindowId) -> Vec<(&'static str, usize)> {
    SCROLLS.with(|s| {
        vec![(
            "strip_scroll::SCROLLS",
            usize::from(s.borrow().contains_key(window)),
        )]
    })
}

pub fn note_viewport(window: &WindowId, viewport: (f32, f32)) {
    with(window, |s| s.viewport = Some(viewport));
}

pub fn viewport(window: &WindowId) -> Option<(f32, f32)> {
    SCROLLS.with(|s| s.borrow().get(window).and_then(|s| s.viewport))
}

pub fn drag_moved(window: &WindowId, pointer: (f32, f32)) {
    with(window, |s| s.pointer = Some(pointer));
}

pub fn drag_pointer(window: &WindowId) -> Option<(f32, f32)> {
    SCROLLS.with(|s| s.borrow().get(window).and_then(|s| s.pointer))
}

pub fn auto_scrolled(window: &WindowId, by: f32) {
    with(window, |s| s.scrolled += by.abs());
}

pub fn drag_ended(window: &WindowId) {
    let scrolled = with(window, |s| {
        if s.pointer.take().is_some() && s.held_for_press.is_some() {
            s.skip_reveal = true;
        }
        std::mem::take(&mut s.scrolled)
    });
    if scrolled > 0.0 {
        ardia_telemetry::counts::count("tab_strip_edge_scroll_drags");
    }
}

pub fn pressed(window: &WindowId, down: bool) {
    with(window, |s| s.pressed = down);
}

pub fn user_scrolled(window: &WindowId, at: Instant) {
    with(window, |s| s.user_scroll_at = Some(at));
}

pub fn arm_quiet_refresh(window: &WindowId, w: &mut gpui::Window, cx: &mut gpui::App) {
    let armed = with(window, |s| !std::mem::replace(&mut s.quiet_armed, true));
    if !armed {
        return;
    }
    let key = window.clone();
    w.spawn(cx, async move |cx| {
        while let Some(wait) = quiet_left(&key, Instant::now()) {
            cx.background_executor().timer(wait).await;
        }
        let waiting = SCROLLS.with(|s| {
            s.borrow_mut().get_mut(&key).is_some_and(|s| {
                s.quiet_armed = false;
                s.held_for_scroll.is_some()
            })
        });
        if waiting {
            let _ = cx.update(|w, _| w.refresh());
        }
    })
    .detach();
}

fn quiet_left(window: &WindowId, now: Instant) -> Option<Duration> {
    SCROLLS.with(|s| {
        let s = s.borrow();
        let at = s.get(window)?.user_scroll_at?;
        USER_SCROLL_QUIET
            .checked_sub(now.saturating_duration_since(at))
            .filter(|d| !d.is_zero())
    })
}

pub fn reveal(window: &WindowId, active: &TabId, now: Instant) -> Reveal {
    with(window, |s| {
        if s.pressed {
            if s.held_for_press.as_ref() != Some(active) {
                s.held_for_press = Some(active.clone());
                ardia_telemetry::counts::count("tab_strip_reveals_after_press");
            }
            return Reveal::AfterPress;
        }
        if std::mem::take(&mut s.skip_reveal) {
            s.held_for_press = None;
            return Reveal::Skip;
        }
        let quiet = s
            .user_scroll_at
            .map(|at| now.saturating_duration_since(at))
            .filter(|since| *since < USER_SCROLL_QUIET);
        if let Some(since) = quiet {
            if s.held_for_scroll.as_ref() != Some(active) {
                s.held_for_scroll = Some(active.clone());
                ardia_telemetry::counts::count("tab_strip_reveals_held_for_scroll");
            }
            return Reveal::AfterScroll(USER_SCROLL_QUIET - since);
        }
        s.held_for_press = None;
        s.held_for_scroll = None;
        Reveal::Now
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_scrolls_faster_the_deeper_the_pointer_goes_into_an_edge() {
        let view = (100.0, 700.0);
        assert_eq!(
            auto_scroll_speed(400.0, view, 50.0, 500.0),
            0.0,
            "mid-strip"
        );
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(
            auto_scroll_speed(140.0, view, 50.0, 500.0),
            -AUTO_SCROLL_MAX * 8.0 / 48.0
        ));
        assert_eq!(
            auto_scroll_speed(60.0, view, 50.0, 500.0),
            -AUTO_SCROLL_MAX,
            "past the edge is full speed"
        );
        assert!(near(
            auto_scroll_speed(690.0, view, 50.0, 500.0),
            AUTO_SCROLL_MAX * 38.0 / 48.0
        ));
        assert_eq!(
            auto_scroll_speed(653.0, view, 50.0, 500.0),
            1.0,
            "never slower than a point a frame"
        );
        assert_eq!(
            auto_scroll_speed(60.0, view, 0.0, 500.0),
            0.0,
            "already at the start"
        );
        assert_eq!(
            auto_scroll_speed(690.0, view, 500.0, 500.0),
            0.0,
            "already at the end"
        );
    }

    #[test]
    fn a_reveal_waits_for_the_press_and_for_scrolling_to_go_quiet() {
        let sharing = crate::tests::sharing::on("strip-reveal-gate");
        let w = WindowId::new("reveal-gate");
        let a = TabId::new("a");
        let b = TabId::new("b");
        let now = Instant::now();
        pressed(&w, true);
        assert_eq!(reveal(&w, &a, now), Reveal::AfterPress);
        assert_eq!(
            reveal(&w, &a, now),
            Reveal::AfterPress,
            "one held reveal is counted once"
        );
        pressed(&w, false);
        assert_eq!(reveal(&w, &a, now), Reveal::Now);
        user_scrolled(&w, now);
        assert_eq!(
            reveal(&w, &b, now + Duration::from_millis(50)),
            Reveal::AfterScroll(Duration::from_millis(150))
        );
        assert_eq!(reveal(&w, &b, now + USER_SCROLL_QUIET), Reveal::Now);
        pressed(&w, true);
        assert_eq!(reveal(&w, &a, now + USER_SCROLL_QUIET), Reveal::AfterPress);
        drag_moved(&w, (5.0, 5.0));
        pressed(&w, false);
        drag_ended(&w);
        assert_eq!(
            reveal(&w, &a, now + USER_SCROLL_QUIET),
            Reveal::Skip,
            "a press that became a drag leaves the strip where the drag left it"
        );
        assert_eq!(reveal(&w, &b, now + USER_SCROLL_QUIET), Reveal::Now);
        drag_moved(&w, (10.0, 10.0));
        auto_scrolled(&w, -14.0);
        drag_ended(&w);
        drag_moved(&w, (10.0, 10.0));
        drag_ended(&w);
        let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
        let field = |name: &str| {
            counts
                .get(name)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        assert_eq!(field("tab_strip_reveals_after_press"), 2, "{counts:?}");
        assert_eq!(field("tab_strip_reveals_held_for_scroll"), 1, "{counts:?}");
        assert_eq!(field("tab_strip_edge_scroll_drags"), 1, "{counts:?}");
        forget(&w);
    }
}
