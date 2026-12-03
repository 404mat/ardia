mod full_page;
mod lookup;
mod save;
#[cfg(target_os = "macos")]
mod scroll;
mod sessions;

use std::sync::Arc;
use std::time::Duration;

use ardia_engine::CaptureFrame;
use ardia_state::windows::ToastKind;
use ardia_state::{Action, TabId, WindowId};
use ardia_ui::host_data::HostTopics;
use ardia_ui::window::capture::{CaptureRect, CaptureShown};
use gpui::RenderImage;

pub use save::{SAVE_FAILED, SAVED_TITLE, capture_file_name};
pub use sessions::{Captures, pixel_area};

use crate::coordinator::AppCoordinator;

pub const STARTED: &str = "captures_started";
pub const OF_AREAS: &str = "captures_of_areas";
pub const OF_BLOCKS: &str = "captures_of_blocks";
pub const CANCELLED: &str = "captures_cancelled";
pub const FAILED: &str = "captures_failed";
pub const SAVED: &str = "captures_saved";
pub const COPIED: &str = "Capture copied";
pub const NOT_CAPTURED: &str = "Couldn't capture the page";
pub const COPIED_SYMBOL: &str = "camera.viewfinder";
pub const FAILED_SYMBOL: &str = "exclamationmark.triangle";
const SETTLED_SCROLL: Duration = Duration::from_millis(150);

fn fits(frame: &CaptureFrame, points: (f32, f32)) -> bool {
    (frame.points_width as f32 - points.0).abs() < 1.0
        && (frame.points_height as f32 - points.1).abs() < 1.0
}

fn keeps_the_block(
    fresh: &CaptureFrame,
    ended: &sessions::Ended,
    block: &CaptureRect,
    found_again: &[CaptureRect],
) -> bool {
    fits(fresh, ended.points)
        && (fresh.width, fresh.height) == ended.pixels
        && found_again.iter().any(|found| found.matches(block))
}

pub fn captures_page(url: &str) -> bool {
    cfg!(target_os = "macos") && !url.is_empty() && !ardia_ui::pages::is_internal(url)
}

fn picture_of(frame: CaptureFrame) -> Option<sessions::Taken> {
    let pixels = (frame.width, frame.height);
    let points = (frame.points_width as f32, frame.points_height as f32);
    let buffer = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)?;
    let picture = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
    Some((picture, pixels, points, frame.frame))
}

impl AppCoordinator {
    pub(crate) fn capture_shown_in(&self, window: &WindowId) -> Option<CaptureShown> {
        self.bridge.lock().capture.shown(window)
    }

    pub(crate) fn start_capture_in(&self, window: &WindowId, tab: &TabId) -> bool {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        if !captures_page(&listed.url)
            || self.engine_tab(tab).is_none()
            || self.bridge.lock().capture.pages.is_running(tab)
        {
            return false;
        }
        let consent = crate::counted::token();
        if !self
            .bridge
            .lock()
            .capture
            .begin(window, tab, consent.clone())
        {
            return false;
        }
        ardia_telemetry::counts::add_for(consent.as_ref(), STARTED, 1);
        self.take_capture_frame(window);
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
        true
    }

    pub(crate) fn refresh_capture_in(&self, window: &WindowId) {
        self.take_capture_frame(window);
    }

    fn take_capture_frame(&self, window: &WindowId) {
        let Some((tab, attempt)) = self.bridge.lock().capture.ask_frame(window) else {
            return;
        };
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(&tab)) else {
            self.capture_frame_arrived(window.clone(), attempt, None);
            return;
        };
        let reply = engine.capture_frame(engine_tab);
        let me = self.weak();
        let window = window.clone();
        self.spawn(async move {
            let frame = reply.await.ok().flatten();
            if let Some(me) = me.upgrade() {
                me.capture_frame_arrived(window, attempt, frame);
            }
        });
    }

    fn capture_frame_arrived(&self, window: WindowId, attempt: u64, frame: Option<CaptureFrame>) {
        let kept = frame.as_ref().map(|frame| frame.frame);
        let taken = frame.and_then(picture_of);
        let unreadable = kept.filter(|_| taken.is_none());
        let mut outcome = self
            .bridge
            .lock()
            .capture
            .frame_arrived(&window, attempt, taken);
        outcome.released.extend(unreadable);
        if let Some(engine) = self.engine() {
            for frame in &outcome.released {
                engine.release_capture(*frame);
            }
        }
        if let Some(consent) = outcome.failed {
            ardia_telemetry::counts::add_for(consent.as_ref(), FAILED, 1);
            self.capture_toast(&window, NOT_CAPTURED.to_owned(), FAILED_SYMBOL, None);
        }
        if outcome.again {
            self.take_capture_frame(&window);
        }
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
    }

    pub(crate) fn end_capture_in(&self, window: &WindowId) {
        let Some(ended) = self.bridge.lock().capture.end(window) else {
            return;
        };
        ardia_telemetry::counts::add_for(ended.consent.as_ref(), CANCELLED, 1);
        if let (Some(engine), Some(frame)) = (self.engine(), ended.frame) {
            engine.release_capture(frame);
        }
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
    }

    pub(crate) fn capture_area_in(&self, window: &WindowId, shown: u64, rect: CaptureRect) -> bool {
        let Some(ended) = self.bridge.lock().capture.end_showing(window, shown) else {
            return false;
        };
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
        let area = ended.area(rect);
        let source = self.capture_source(&ended.tab);
        self.copy_capture_frame(window, source, ended.consent, ended.frame, area, OF_AREAS);
        true
    }

    pub(crate) fn capture_block_in(&self, window: &WindowId, block: CaptureRect) {
        let Some(ended) = self.bridge.lock().capture.end(window) else {
            return;
        };
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
        let source = self.capture_source(&ended.tab);
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(&ended.tab)) else {
            let area = ended.area(block);
            self.copy_capture_frame(window, source, ended.consent, ended.frame, area, OF_BLOCKS);
            return;
        };
        let fresh = engine.capture_frame(engine_tab);
        let looked_at = ended.looked_at.unwrap_or_else(|| block.center());
        let look_again = lookup::lookup_expression(looked_at, ended.backing());
        let me = self.weak();
        let window = window.clone();
        self.spawn(async move {
            let (fresh, looked) = futures::join!(
                fresh,
                lookup::look_up(engine.as_ref(), engine_tab, ended.world, &look_again)
            );
            let fresh = fresh.ok().flatten();
            let found_again = match looked {
                lookup::Looked::Answer(Some(reply), _) => lookup::parse_blocks(&reply)
                    .map(|(blocks, _)| blocks)
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let Some(me) = me.upgrade() else {
                return;
            };
            let (frame, pixels) = match fresh {
                Some(taken) if keeps_the_block(&taken, &ended, &block, &found_again) => {
                    if let (Some(engine), Some(frozen)) = (me.engine(), ended.frame) {
                        engine.release_capture(frozen);
                    }
                    (Some(taken.frame), (taken.width, taken.height))
                }
                other => {
                    if let (Some(engine), Some(taken)) = (me.engine(), other) {
                        engine.release_capture(taken.frame);
                    }
                    (ended.frame, ended.pixels)
                }
            };
            let area = frame.and_then(|_| pixel_area(block, pixels, ended.points));
            me.copy_capture_frame(&window, source, ended.consent, frame, area, OF_BLOCKS);
        });
    }

    fn copy_capture_frame(
        &self,
        window: &WindowId,
        source: Option<save::CaptureSource>,
        consent: crate::counted::Token,
        frame: Option<u64>,
        area: Option<ardia_engine::CaptureArea>,
        copied_field: &'static str,
    ) {
        let (Some(engine), Some(frame), Some(area)) = (self.engine(), frame, area) else {
            if let (Some(engine), Some(frame)) = (self.engine(), frame) {
                engine.release_capture(frame);
            }
            ardia_telemetry::counts::add_for(consent.as_ref(), FAILED, 1);
            self.capture_toast(window, NOT_CAPTURED.to_owned(), FAILED_SYMBOL, None);
            return;
        };
        let reply = engine.copy_capture(frame, area);
        let me = self.weak();
        let window = window.clone();
        self.spawn(async move {
            let copied = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Some(engine) = me.engine() {
                engine.release_capture(frame);
            }
            match copied {
                Ok(image) => {
                    ardia_telemetry::counts::add_for(consent.as_ref(), copied_field, 1);
                    let save = me.keep_capture(&window, source, image.png);
                    me.capture_toast(
                        &window,
                        format!("{COPIED}\n{} × {}", image.width, image.height),
                        COPIED_SYMBOL,
                        save,
                    );
                }
                Err(problem) => {
                    log::debug!("the capture wasn't copied: {problem}");
                    ardia_telemetry::counts::add_for(consent.as_ref(), FAILED, 1);
                    me.capture_toast(&window, NOT_CAPTURED.to_owned(), FAILED_SYMBOL, None);
                }
            }
        });
    }

    pub(crate) fn capture_scrolled_in(&self, window: &WindowId) {
        let Some(tab) = self.bridge.lock().capture.tab_of(window) else {
            return;
        };
        #[cfg(target_os = "macos")]
        if let Some(view) = self.tab_views(&tab).and_then(|views| views.page_view) {
            scroll::forward_current_scroll(view);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = tab;
        let settle = self.bridge.lock().capture.note_scroll(window);
        self.take_capture_frame(window);
        let window = window.clone();
        self.later_under(
            "ardia-capture-settle",
            crate::counted::token(),
            SETTLED_SCROLL,
            move |me| {
                if me.bridge.lock().capture.is_latest_scroll(&window, settle) {
                    me.take_capture_frame(&window);
                }
            },
        );
    }

    pub(crate) fn capture_document_committed(&self, tab: &TabId) {
        self.end_captures_of_tab(tab);
    }

    pub(crate) fn end_captures_of_tab(&self, tab: &TabId) {
        self.drop_full_page(tab);
        let windows = self.bridge.lock().capture.windows_of(tab);
        for window in windows {
            self.end_capture_in(&window);
        }
    }

    pub(crate) fn capture_toast(
        &self,
        window: &WindowId,
        message: String,
        symbol: &str,
        action: Option<String>,
    ) {
        let now = ardia_state::store::now_ms();
        let mut toast =
            ardia_ui::popovers::toast::toast(message, ToastKind::Info, action.as_deref(), now);
        toast.icon = Some(symbol.to_owned());
        let _ = self.dispatch_quietly(Action::PushToast {
            window: window.clone(),
            toast,
        });
    }
}

#[cfg(test)]
mod tests {
    use ardia_engine::CaptureFrame;
    use ardia_state::{TabId, WindowId};
    use ardia_ui::window::capture::CaptureRect;

    use super::keeps_the_block;
    use super::sessions::Ended;
    use crate::tab_lifecycle::tests::World;

    #[test]
    fn a_fresh_frame_stands_in_for_the_shown_one_only_while_the_block_and_its_scale_hold() {
        let ended = Ended {
            tab: TabId::new("t1"),
            consent: None,
            frame: Some(1),
            pixels: (2002, 720),
            points: (1001.0, 360.0),
            looked_at: Some((100.0, 100.0)),
            world: None,
        };
        let block = CaptureRect {
            x: 60.0,
            y: 0.0,
            w: 881.0,
            h: 180.0,
        };
        let fresh = CaptureFrame {
            frame: 2,
            width: 2002,
            height: 720,
            points_width: 1001.0,
            points_height: 360.0,
            bgra: Vec::new(),
        };
        let reflowed = CaptureRect { w: 681.0, ..block };
        assert!(keeps_the_block(&fresh, &ended, &block, &[reflowed, block]));
        let rescaled = CaptureFrame {
            width: 1602,
            ..fresh.clone()
        };
        assert!(!keeps_the_block(&rescaled, &ended, &block, &[block]));
        assert!(!keeps_the_block(&fresh, &ended, &block, &[reflowed]));
        assert!(!keeps_the_block(&fresh, &ended, &block, &[]));
        let resized = CaptureFrame {
            points_width: 1000.0,
            ..fresh
        };
        assert!(!keeps_the_block(&resized, &ended, &block, &[block]));
    }

    #[test]
    fn a_closed_window_or_an_unbound_tab_ends_its_capture() {
        let world = World::new(1);
        let window = world.app.store().snapshot().window_order[0].clone();
        let other = WindowId::new("capture-other");
        let hidden = world.hidden[0].clone();
        assert!(
            world
                .app
                .bridge
                .lock()
                .capture
                .begin(&window, &world.front, None)
        );
        assert!(world.app.bridge.lock().capture.begin(&other, &hidden, None));
        world.app.unbind_tab(&hidden);
        assert!(world.app.capture_shown_in(&other).is_none());
        assert!(world.app.capture_shown_in(&window).is_some());
        world.app.forget_closed_window(&window);
        assert!(world.app.capture_shown_in(&window).is_none());
        let began = world
            .app
            .bridge
            .lock()
            .capture
            .pages
            .begin(&hidden, &window, None, None);
        assert!(began.is_some());
        world.app.unbind_tab(&hidden);
        assert!(!world.app.bridge.lock().capture.pages.is_running(&hidden));
    }
}
