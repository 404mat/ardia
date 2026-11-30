use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_state::{BrowserState, WindowId};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, prelude::*};

use crate::content::auto_hide::{GLIDE, STRIP_HEIGHT, UNPEEK_DELAY};
use crate::content::load_fill::ease_enter;
use crate::content::toolbar::ink_for;
use crate::scale::px;
use crate::window::chrome::Chrome;
use crate::window::layout::{ChromeLayout, Rect};

pub const REVEAL_BAND: f32 = 6.0;
pub const EDGE_REACH: f32 = 12.0;
pub const HIDE_DELAY: Duration = UNPEEK_DELAY;
pub const REVEAL_DELAY: Duration = Duration::from_millis(80);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Holds {
    pub focus: bool,
    pub open_ui: bool,
    pub no_page: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealCause {
    Hover,
    Focus,
}

impl RevealCause {
    pub fn counter(self) -> &'static str {
        match self {
            RevealCause::Hover => "toolbar_hover_reveals",
            RevealCause::Focus => "toolbar_focus_reveals",
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Reveal {
    shown: bool,
    from: f32,
    start: Option<Instant>,
    zone_over: bool,
    zone_since: Option<Instant>,
    bar_over: bool,
    hover_left: Option<Instant>,
    focused: bool,
    focus_left: Option<Instant>,
}

impl Reveal {
    pub fn shown(&self) -> bool {
        self.shown
    }

    pub fn progress(&self, now: Instant) -> f32 {
        let to = if self.shown { 1.0 } else { 0.0 };
        match self.start {
            Some(at) => {
                let t = now.saturating_duration_since(at).as_secs_f32() / GLIDE.as_secs_f32();
                self.from + (to - self.from) * ease_enter(t)
            }
            None => to,
        }
    }

    pub fn running(&self, now: Instant) -> bool {
        self.start
            .is_some_and(|at| now.saturating_duration_since(at) < GLIDE)
            || (self.zone_over && !self.shown)
            || self.hover_left.is_some()
            || self.focus_left.is_some()
    }

    fn pointer(&self) -> bool {
        self.zone_over || self.bar_over
    }

    fn point(&mut self, zone: Option<bool>, bar: Option<bool>, now: Instant) {
        let was = self.pointer();
        if let Some(zone) = zone {
            if zone && !self.zone_over {
                self.zone_since = Some(now);
            }
            self.zone_over = zone;
        }
        if let Some(bar) = bar {
            self.bar_over = bar;
        }
        if self.pointer() {
            self.hover_left = None;
        } else if was {
            self.hover_left = Some(now);
        }
    }

    pub fn point_zone(&mut self, over: bool, now: Instant) {
        self.point(Some(over), None, now);
    }

    pub fn point_bar(&mut self, over: bool, now: Instant) {
        self.point(None, Some(over), now);
    }

    pub fn step(&mut self, holds: Holds, now: Instant, still: bool) -> Option<RevealCause> {
        if holds.focus {
            self.focused = true;
            self.focus_left = None;
        } else if self.focused {
            let left = *self.focus_left.get_or_insert(now);
            if now.saturating_duration_since(left) >= HIDE_DELAY {
                self.focused = false;
                self.focus_left = None;
            }
        }
        let lingering = self.shown
            && self
                .hover_left
                .is_some_and(|at| now.saturating_duration_since(at) < HIDE_DELAY);
        if !lingering {
            self.hover_left = None;
        }
        let zone_ready = self.zone_over
            && (self.shown
                || self
                    .zone_since
                    .is_some_and(|at| now.saturating_duration_since(at) >= REVEAL_DELAY));
        let hovered = zone_ready || self.bar_over || lingering;
        let wanted = hovered || self.focused || holds.no_page || (holds.open_ui && self.shown);
        let cause = (wanted && !self.shown && !holds.no_page).then_some(if self.focused {
            RevealCause::Focus
        } else {
            RevealCause::Hover
        });
        if wanted != self.shown {
            self.from = self.progress(now);
            self.shown = wanted;
            self.start = (!still && !wanted).then_some(now);
            if !wanted {
                self.bar_over = false;
            }
        }
        cause
    }
}

thread_local! {
    static REVEALS: RefCell<HashMap<WindowId, Reveal>> = RefCell::new(HashMap::new());
}

pub fn with_reveal<R>(window: &WindowId, f: impl FnOnce(&mut Reveal) -> R) -> R {
    REVEALS.with(|r| f(r.borrow_mut().entry(window.clone()).or_default()))
}

pub(crate) fn forget_window(window: &WindowId) {
    REVEALS.with(|r| r.borrow_mut().remove(window));
}

#[cfg(test)]
pub(crate) fn kept_for(window: &WindowId) -> Vec<(&'static str, usize)> {
    vec![(
        "hidden_toolbar::REVEALS",
        REVEALS.with(|r| usize::from(r.borrow().contains_key(window))),
    )]
}

pub fn window_has_toolbar_row(state: &BrowserState, window: &str) -> bool {
    state
        .window(window)
        .is_some_and(|w| w.kind != ardia_state::windows::WindowKind::LittleArdia)
        && state.effective_layout(window) != ardia_state::model::EffectiveLayout::ArcSidebar
}

pub fn applies(state: &BrowserState, window: &WindowId, layout: &ChromeLayout) -> bool {
    state.settings.hide_toolbar
        && layout.toolbar > STRIP_HEIGHT
        && state
            .active_tab(window.as_str())
            .is_none_or(|tab| state.split_of(tab.id.as_str()).is_none())
}

pub fn drive(window: &WindowId, holds: Holds, now: Instant, still: bool) -> (f32, bool) {
    with_reveal(window, |r| {
        if let Some(cause) = r.step(holds, now, still) {
            ardia_telemetry::counts::count(cause.counter());
        }
        (r.progress(now), r.running(now))
    })
}

pub fn loading_pill_room(hides_toolbar: bool, shown: f32, toolbar_row: f32) -> bool {
    if hides_toolbar {
        shown <= 0.0
    } else {
        toolbar_row <= 0.0
    }
}

pub fn zone_of(card: Rect) -> Rect {
    let top = if card.y <= EDGE_REACH { 0.0 } else { card.y };
    Rect::new(card.x, top, card.w, card.y - top + REVEAL_BAND)
}

pub fn layer(c: &Chrome, card: Rect, shown: f32, bar: Option<AnyElement>) -> Vec<AnyElement> {
    let row = ardia_theme::layout::toolbar::row(c.state.settings.compact_toolbar);
    let zone = zone_of(card);
    let zone_window = c.window.id.clone();
    let mut out = vec![
        div()
            .id("toolbar-reveal-zone")
            .debug_selector(|| "toolbar-reveal-zone".into())
            .absolute()
            .left(px(zone.x))
            .top(px(zone.y))
            .w(px(zone.w))
            .h(px(zone.h))
            .on_hover(move |hovered, window, _| {
                with_reveal(&zone_window, |r| r.point_zone(*hovered, Instant::now()));
                window.refresh();
            })
            .into_any_element(),
    ];
    let Some(bar) = bar.filter(|_| shown > 0.0) else {
        return out;
    };
    let ink = ink_for(c, c.active.map(|tab| tab.as_ref()));
    let bar_window = c.window.id.clone();
    out.push(
        div()
            .id("toolbar-revealed")
            .debug_selector(|| "toolbar-revealed".into())
            .absolute()
            .left(px(card.x))
            .top(px(card.y))
            .w(px(card.w))
            .h(px(row.height))
            .overflow_hidden()
            .rounded_t(px(c.layout.frame.radius))
            .occlude()
            .on_hover(move |hovered, window, _| {
                with_reveal(&bar_window, |r| r.point_bar(*hovered, Instant::now()));
                window.refresh();
            })
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(-(1.0 - shown) * row.height))
                    .w(px(card.w))
                    .h(px(row.height))
                    .bg(ink.fill.unwrap_or(c.p.card))
                    .child(bar)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(crate::content::toolbar::DIVIDER))
                            .bg(ink.divider),
                    ),
            )
            .into_any_element(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_and_focus_reveal_and_hide_after_the_delay() {
        let now = Instant::now();
        let mut r = Reveal::default();
        assert_eq!(r.step(Holds::default(), now, false), None);
        assert!(!r.shown());
        r.point_zone(true, now);
        r.point_zone(false, now + REVEAL_DELAY / 2);
        assert_eq!(r.step(Holds::default(), now + REVEAL_DELAY, false), None);
        assert!(!r.shown());
        r.point_zone(true, now);
        assert_eq!(r.step(Holds::default(), now, false), None);
        assert!(r.running(now));
        assert_eq!(
            r.step(Holds::default(), now + REVEAL_DELAY, false),
            Some(RevealCause::Hover)
        );
        assert_eq!(r.progress(now + REVEAL_DELAY), 1.0);
        r.point_bar(true, now);
        r.point_zone(false, now);
        r.point_bar(false, now);
        assert_eq!(r.step(Holds::default(), now + HIDE_DELAY / 2, false), None);
        assert!(r.shown());
        let gone = now + HIDE_DELAY;
        r.step(Holds::default(), gone, false);
        assert!(!r.shown());
        assert_eq!(r.progress(gone), 1.0);
        assert_eq!(r.progress(gone + GLIDE), 0.0);
        let focus = Holds {
            focus: true,
            ..Holds::default()
        };
        assert_eq!(r.step(focus, now, true), Some(RevealCause::Focus));
        assert_eq!(r.progress(now), 1.0);
        r.step(Holds::default(), now, true);
        assert!(r.shown());
        r.step(Holds::default(), now + HIDE_DELAY, true);
        assert!(!r.shown());
    }

    #[test]
    fn open_ui_keeps_but_never_reveals_and_no_page_shows_uncounted() {
        let now = Instant::now();
        let mut r = Reveal::default();
        let open = Holds {
            open_ui: true,
            ..Holds::default()
        };
        assert_eq!(r.step(open, now, true), None);
        assert!(!r.shown());
        r.point_zone(true, now);
        r.step(open, now + REVEAL_DELAY, true);
        assert!(r.shown());
        r.point_zone(false, now);
        r.step(open, now + HIDE_DELAY * 4, true);
        assert!(r.shown());
        r.step(Holds::default(), now + HIDE_DELAY * 4, true);
        assert!(!r.shown());
        let empty = Holds {
            no_page: true,
            ..Holds::default()
        };
        assert_eq!(r.step(empty, now, true), None);
        assert!(r.shown());
    }

    #[test]
    fn the_loading_pill_stands_in_only_while_the_hidden_toolbar_is_out_of_sight() {
        assert!(loading_pill_room(true, 0.0, 0.0));
        assert!(!loading_pill_room(true, 1.0, 0.0));
        assert!(!loading_pill_room(true, 0.4, 0.0));
        assert!(loading_pill_room(false, 0.0, 0.0));
        assert!(!loading_pill_room(false, 0.0, 41.0));
    }

    #[test]
    fn the_zone_reaches_the_window_edge_only_across_a_thin_inset() {
        assert_eq!(
            zone_of(Rect::new(250.0, 8.0, 900.0, 700.0)),
            Rect::new(250.0, 0.0, 900.0, 14.0)
        );
        assert_eq!(
            zone_of(Rect::new(0.0, 40.0, 900.0, 700.0)),
            Rect::new(0.0, 40.0, 900.0, 6.0)
        );
    }
}
