use std::time::Duration;

use super::model::{CaptureLookup, CaptureRect};

pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(1);
pub const SWIPE_STEP: f32 = 32.0;
pub const SWIPE_PAUSE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Asking {
    #[default]
    Idle,
    Busy,
    BusyAgain,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ask {
    pub ask: u64,
    pub point: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Asked {
    ask: u64,
    point: (f32, f32),
    scrolls: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Outcome {
    pub ask: Option<Ask>,
    pub copy: Option<CaptureRect>,
}

impl Outcome {
    fn asking(ask: Option<Ask>) -> Outcome {
        Outcome { ask, copy: None }
    }

    fn copying(copy: Option<CaptureRect>) -> Outcome {
        Outcome { ask: None, copy }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    Precise(f32),
    Notch(f32),
}

#[derive(Clone, Debug, Default)]
pub struct Blocks {
    asking: Asking,
    asks: u64,
    asked: Option<Asked>,
    hover: Option<(f32, f32)>,
    last_pointer: Option<(f32, f32)>,
    click: Option<(f32, f32)>,
    answered: Option<(f32, f32)>,
    candidates: Vec<CaptureRect>,
    level: Option<usize>,
    pinned: Option<CaptureRect>,
    lens: Option<CaptureRect>,
    lens_scrolls: u64,
    scrolls: u64,
    awaiting_frame: bool,
    wheel: f32,
    wheel_at: Option<Duration>,
}

impl Blocks {
    pub fn fresh(&self) -> Blocks {
        Blocks {
            asks: self.asks,
            ..Blocks::default()
        }
    }

    pub fn lens(&self) -> Option<CaptureRect> {
        self.lens
    }

    pub fn pointer(&self) -> Option<(f32, f32)> {
        self.hover.or(self.last_pointer)
    }

    pub fn outlines_blocks(&self) -> bool {
        !(self.candidates.is_empty() && self.lens.is_none() && self.hover.is_some())
    }

    pub fn hover_at(&mut self, point: (f32, f32)) -> Outcome {
        self.hover = Some(point);
        self.last_pointer = Some(point);
        Outcome::asking(self.request())
    }

    pub fn left(&mut self, point: Option<(f32, f32)>) {
        if point.is_some() {
            self.last_pointer = point;
        }
        self.hover = None;
        self.pinned = None;
        self.candidates.clear();
        self.level = None;
        self.lens = None;
    }

    pub fn drop_lens(&mut self) {
        self.lens = None;
    }

    pub fn click(&mut self, point: (f32, f32)) -> Outcome {
        if let Some(lens) = self
            .lens
            .filter(|lens| lens.contains(point) && self.current())
        {
            return Outcome::copying(Some(lens));
        }
        self.click = Some(point);
        self.hover = Some(point);
        Outcome::asking(self.request())
    }

    pub fn confirm(&mut self) -> Outcome {
        if let Some(lens) = self.lens.filter(|_| self.current()) {
            return Outcome::copying(Some(lens));
        }
        let Some(point) = self.hover else {
            return Outcome::default();
        };
        self.click = Some(point);
        Outcome::asking(self.request())
    }

    pub fn step(&mut self, outward: bool) -> bool {
        let Some(last) = self.candidates.len().checked_sub(1) else {
            return false;
        };
        let next = match (self.level, outward) {
            (None, true) => 0,
            (None, false) => last,
            (Some(level), true) => (level + 1).min(last),
            (Some(level), false) => level.saturating_sub(1),
        };
        self.level = Some(next);
        self.pinned = Some(self.candidates[next]);
        self.lens = self.pinned;
        self.lens_scrolls = self.scrolls;
        true
    }

    pub fn wheel(&mut self, wheel: Wheel, began: bool, at: Duration) -> bool {
        if self.candidates.is_empty() {
            return false;
        }
        if began
            || self
                .wheel_at
                .is_none_or(|then| at.saturating_sub(then) > SWIPE_PAUSE)
        {
            self.wheel = 0.0;
        }
        self.wheel_at = Some(at);
        match wheel {
            Wheel::Precise(delta) => {
                self.wheel += delta;
                if self.wheel.abs() < SWIPE_STEP {
                    return false;
                }
                let outward = self.wheel > 0.0;
                self.wheel = 0.0;
                self.step(outward)
            }
            Wheel::Notch(delta) if delta != 0.0 => self.step(delta > 0.0),
            Wheel::Notch(_) => false,
        }
    }

    pub fn scrolled(&mut self) {
        self.pinned = None;
        self.candidates.clear();
        self.level = None;
        self.answered = None;
        self.click = None;
        self.scrolls += 1;
        self.awaiting_frame = true;
    }

    pub fn resized(&mut self) {
        self.scrolled();
    }

    pub fn frame_arrived(&mut self, pointer: Option<(f32, f32)>) -> Outcome {
        let waited = std::mem::take(&mut self.awaiting_frame);
        if let Some(point) = pointer {
            self.hover = Some(point);
            self.last_pointer = Some(point);
        }
        if !waited && pointer.is_none() {
            return Outcome::default();
        }
        Outcome::asking(self.request())
    }

    pub fn answer(&mut self, lookup: &CaptureLookup, pressing: bool) -> Outcome {
        let Some(asked) = self.asked.filter(|asked| asked.ask == lookup.ask) else {
            return Outcome::default();
        };
        if lookup.timed_out {
            return self.timed_out(asked.ask);
        }
        self.asked = None;
        let copy = if asked.scrolls == self.scrolls && !pressing {
            self.answered(lookup, asked.point)
        } else {
            None
        };
        if copy.is_some() {
            self.asking = Asking::Idle;
            return Outcome::copying(copy);
        }
        if self.asking == Asking::BusyAgain {
            self.asking = Asking::Busy;
            Outcome::asking(self.ask_page())
        } else {
            self.asking = Asking::Idle;
            Outcome::default()
        }
    }

    pub fn timed_out(&mut self, ask: u64) -> Outcome {
        if self.asked.is_none_or(|asked| asked.ask != ask) {
            return Outcome::default();
        }
        self.asked = None;
        let taken = self.click.and_then(|point| {
            self.lens
                .filter(|lens| lens.contains(point) && self.lens_scrolls == self.scrolls)
        });
        if taken.is_some() {
            self.click = None;
            self.asking = Asking::Idle;
            return Outcome::copying(taken);
        }
        if self.asking == Asking::BusyAgain {
            self.asking = Asking::Busy;
            return Outcome::asking(self.ask_page());
        }
        self.click = None;
        self.asking = Asking::Idle;
        Outcome::default()
    }

    fn current(&self) -> bool {
        self.pinned.is_some() || (self.asking == Asking::Idle && self.answered == self.hover)
    }

    fn request(&mut self) -> Option<Ask> {
        if self.awaiting_frame {
            return None;
        }
        match self.asking {
            Asking::Idle => {
                self.asking = Asking::Busy;
                self.ask_page()
            }
            Asking::Busy => {
                self.asking = Asking::BusyAgain;
                None
            }
            Asking::BusyAgain => None,
        }
    }

    fn ask_page(&mut self) -> Option<Ask> {
        let Some(point) = self.click.or(self.hover).filter(|_| !self.awaiting_frame) else {
            self.asking = Asking::Idle;
            return None;
        };
        self.asks += 1;
        self.asked = Some(Asked {
            ask: self.asks,
            point,
            scrolls: self.scrolls,
        });
        Some(Ask {
            ask: self.asks,
            point,
        })
    }

    fn answered(&mut self, lookup: &CaptureLookup, point: (f32, f32)) -> Option<CaptureRect> {
        let clicked = self.click == Some(point);
        self.answered = Some(point);
        if clicked {
            self.click = None;
        }
        if !clicked && self.hover.is_none() {
            return None;
        }
        self.candidates = lookup.blocks.clone();
        self.level = lookup.best.filter(|best| *best < self.candidates.len());
        match self.pinned.filter(|held| held.contains(point)) {
            Some(held) => match self
                .candidates
                .iter()
                .position(|block| block.matches(&held))
            {
                Some(kept) => self.level = Some(kept),
                None => {
                    self.lens = Some(held);
                    self.lens_scrolls = self.scrolls;
                    return clicked.then_some(held);
                }
            },
            None => self.pinned = None,
        }
        self.lens = self.level.map(|level| self.candidates[level]);
        self.lens_scrolls = self.scrolls;
        if clicked { self.lens } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(x: f32, y: f32, w: f32, h: f32) -> CaptureRect {
        CaptureRect { x, y, w, h }
    }

    fn answer(ask: Ask, blocks: Vec<CaptureRect>, best: Option<usize>) -> CaptureLookup {
        CaptureLookup {
            ask: ask.ask,
            point: ask.point,
            blocks,
            best,
            timed_out: false,
        }
    }

    fn nested() -> Vec<CaptureRect> {
        vec![
            block(100.0, 100.0, 50.0, 40.0),
            block(80.0, 80.0, 200.0, 150.0),
            block(0.0, 0.0, 600.0, 400.0),
        ]
    }

    #[test]
    fn one_lookup_goes_out_at_a_time_and_the_latest_spot_follows() {
        let mut blocks = Blocks::default();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        assert_eq!(blocks.hover_at((120.0, 120.0)).ask, None);
        assert_eq!(blocks.hover_at((130.0, 120.0)).ask, None);
        let next = blocks.answer(&answer(first, nested(), Some(1)), false);
        assert_eq!(
            next.ask,
            Some(Ask {
                ask: 2,
                point: (130.0, 120.0)
            })
        );
        assert_eq!(blocks.lens(), Some(nested()[1]));
    }

    #[test]
    fn an_old_answer_is_dropped() {
        let mut blocks = Blocks::default();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.timed_out(first.ask);
        let second = blocks.hover_at((120.0, 110.0)).ask.expect("asks again");
        assert_eq!(
            blocks.answer(&answer(first, nested(), Some(0)), false),
            Outcome::default()
        );
        assert_eq!(blocks.lens(), None);
        blocks.answer(&answer(second, nested(), Some(0)), false);
        assert_eq!(blocks.lens(), Some(nested()[0]));
    }

    #[test]
    fn a_chosen_depth_holds_while_the_pointer_stays_inside_it() {
        let mut blocks = Blocks::default();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(0)), false);
        assert!(blocks.step(true));
        let inside = blocks.hover_at((200.0, 200.0)).ask.expect("asks");
        blocks.answer(&answer(inside, nested()[1..].to_vec(), Some(1)), false);
        assert_eq!(blocks.lens(), Some(nested()[1]));
        let outside = blocks.hover_at((500.0, 300.0)).ask.expect("asks");
        blocks.answer(&answer(outside, nested()[2..].to_vec(), Some(0)), false);
        assert_eq!(blocks.lens(), Some(nested()[2]));
    }

    #[test]
    fn a_precise_swipe_steps_once_per_thirty_two_points() {
        let mut blocks = Blocks::default();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(0)), false);
        let at = Duration::from_secs(5);
        assert!(!blocks.wheel(Wheel::Precise(20.0), false, at));
        assert!(blocks.wheel(Wheel::Precise(20.0), false, at));
        assert_eq!(blocks.lens(), Some(nested()[1]));
        assert!(!blocks.wheel(Wheel::Precise(20.0), false, at));
        let later = at + SWIPE_PAUSE + Duration::from_millis(1);
        assert!(!blocks.wheel(Wheel::Precise(20.0), false, later));
        assert!(blocks.wheel(Wheel::Notch(-1.0), false, later));
        assert_eq!(blocks.lens(), Some(nested()[0]));
    }

    #[test]
    fn a_scroll_waits_for_the_new_frame_before_asking_again() {
        let mut blocks = Blocks::default();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.scrolled();
        assert_eq!(
            blocks.answer(&answer(first, nested(), Some(0)), false),
            Outcome::default()
        );
        assert!(!blocks.step(true));
        assert_eq!(blocks.hover_at((115.0, 110.0)).ask, None);
        assert_eq!(
            blocks.frame_arrived(None).ask,
            Some(Ask {
                ask: 2,
                point: (115.0, 110.0)
            })
        );
    }

    #[test]
    fn a_waiting_click_takes_the_outline_it_is_inside_when_the_lookup_times_out() {
        let mut blocks = Blocks::default();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(1)), false);
        let moved = blocks.hover_at((150.0, 150.0)).ask.expect("asks");
        assert_eq!(blocks.click((150.0, 150.0)).copy, None);
        assert_eq!(blocks.timed_out(moved.ask).copy, Some(nested()[1]));
    }

    #[test]
    fn a_resize_drops_the_answer_and_asks_again_once_the_new_frame_is_in() {
        let mut blocks = Blocks::default();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(1)), false);
        blocks.resized();
        assert_eq!(blocks.confirm(), Outcome::default());
        assert_eq!(
            blocks.frame_arrived(None).ask,
            Some(Ask {
                ask: 2,
                point: (110.0, 110.0)
            })
        );
    }

    #[test]
    fn a_lookup_that_times_out_after_a_scroll_copies_nothing_from_before_it() {
        let mut blocks = Blocks::default();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        blocks.answer(&answer(first, nested(), Some(1)), false);
        let moving = blocks.hover_at((150.0, 150.0)).ask.expect("asks");
        assert_eq!(blocks.click((150.0, 150.0)).copy, None);
        blocks.scrolled();
        assert_eq!(blocks.timed_out(moving.ask), Outcome::default());
    }

    #[test]
    fn a_timed_out_lookup_asks_for_where_the_pointer_went() {
        let mut blocks = Blocks::default();
        let first = blocks.hover_at((110.0, 110.0)).ask.expect("asks");
        assert_eq!(blocks.hover_at((500.0, 300.0)).ask, None);
        assert_eq!(
            blocks.timed_out(first.ask).ask,
            Some(Ask {
                ask: 2,
                point: (500.0, 300.0)
            })
        );
    }
}
