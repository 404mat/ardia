use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, Window};

pub const ROWS_SETTLE: Duration = Duration::from_millis(150);

type Enter = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Default)]
struct Held {
    enters: HashMap<String, Enter>,
    settling: bool,
}

thread_local! {
    static SCROLLED_AT: RefCell<HashMap<String, Instant>> = RefCell::new(HashMap::new());
    static HELD: RefCell<HashMap<String, Held>> = RefCell::new(HashMap::new());
}

pub fn note_scrolled(window: &str, at: Instant) {
    SCROLLED_AT.with(|map| {
        map.borrow_mut().insert(window.to_owned(), at);
    });
}

pub fn settle_left(window: &str, now: Instant) -> Duration {
    SCROLLED_AT.with(|map| {
        map.borrow().get(window).map_or(Duration::ZERO, |at| {
            ROWS_SETTLE.saturating_sub(now.saturating_duration_since(*at))
        })
    })
}

pub fn hold_enter(
    window_key: &str,
    row: &str,
    enter: Enter,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if settle_left(window_key, Instant::now()).is_zero() {
        return false;
    }
    let start_settling = HELD.with(|held| {
        let mut held = held.borrow_mut();
        let entry = held.entry(window_key.to_owned()).or_default();
        if entry.enters.insert(row.to_owned(), enter).is_none() {
            ardia_telemetry::counts::count("sidebar_scroll_held_hovers");
        }
        !std::mem::replace(&mut entry.settling, true)
    });
    if start_settling {
        settle_when_still(window_key.to_owned(), window, cx);
    }
    true
}

pub fn drop_held(window_key: &str, row: &str) -> bool {
    HELD.with(|held| {
        held.borrow_mut()
            .get_mut(window_key)
            .is_some_and(|entry| entry.enters.remove(row).is_some())
    })
}

fn settle_when_still(window_key: String, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            loop {
                let left = settle_left(&window_key, Instant::now());
                if left.is_zero() {
                    break;
                }
                cx.background_executor().timer(left).await;
            }
            let enters: Vec<Enter> = HELD.with(|held| {
                held.borrow_mut()
                    .remove(&window_key)
                    .map(|entry| entry.enters.into_values().collect())
                    .unwrap_or_default()
            });
            let _ = cx.update(|window, cx| {
                for enter in enters {
                    enter(window, cx);
                }
            });
        })
        .detach();
}

pub fn held_hover(
    window_key: String,
    row: String,
    inner: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    let inner = Rc::new(inner);
    move |hovered, window, cx| {
        if *hovered {
            let run = Rc::clone(&inner);
            let enter: Enter = Rc::new(move |window, cx| run(&true, window, cx));
            if hold_enter(&window_key, &row, enter, window, cx) {
                return;
            }
        } else if drop_held(&window_key, &row) {
            return;
        }
        inner(hovered, window, cx)
    }
}

pub async fn when_rows_still(window_key: &str, cx: &gpui::AsyncWindowContext) {
    let mut held = false;
    loop {
        let left = settle_left(window_key, Instant::now());
        if left.is_zero() {
            return;
        }
        if !held {
            held = true;
            ardia_telemetry::counts::count("sidebar_scroll_held_teardowns");
        }
        cx.background_executor().timer(left).await;
    }
}

pub(crate) fn forget_window(window: &str) {
    SCROLLED_AT.with(|map| crate::window::forget::drop_window_keys(&mut map.borrow_mut(), window));
    HELD.with(|map| crate::window::forget::drop_window_keys(&mut map.borrow_mut(), window));
}

#[cfg(test)]
pub(crate) fn kept_for(window: &str) -> Vec<(&'static str, usize)> {
    vec![
        (
            "scroll_hold::SCROLLED_AT",
            SCROLLED_AT.with(|m| crate::window::forget::count_window_keys(&m.borrow(), window)),
        ),
        (
            "scroll_hold::HELD",
            HELD.with(|m| crate::window::forget::count_window_keys(&m.borrow(), window)),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_count_as_still_one_settle_after_the_last_scroll() {
        let window = "scroll-hold-settle";
        let t0 = Instant::now();
        assert_eq!(settle_left(window, t0), Duration::ZERO);
        note_scrolled(window, t0);
        assert_eq!(settle_left(window, t0), ROWS_SETTLE);
        assert_eq!(
            settle_left(window, t0 + Duration::from_millis(100)),
            Duration::from_millis(50)
        );
        assert_eq!(settle_left(window, t0 + ROWS_SETTLE), Duration::ZERO);
        forget_window(window);
        assert_eq!(settle_left(window, t0), Duration::ZERO);
    }
}
