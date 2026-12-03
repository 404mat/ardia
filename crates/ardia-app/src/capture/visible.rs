use std::collections::HashMap;

use ardia_engine::{CaptureArea, CaptureFrame};
use ardia_state::{TabId, WindowId};
use ardia_ui::content::toolbar_menus::may_copy_screenshot;

use super::save::CaptureSource;
use crate::coordinator::AppCoordinator;
use crate::counted::Token;

pub const OF_VISIBLE_PAGES: &str = "captures_of_visible_pages";

#[derive(Default)]
pub struct VisiblePages {
    asked: HashMap<TabId, (u64, WindowId)>,
    asks: u64,
}

impl VisiblePages {
    pub fn ask(&mut self, tab: &TabId, window: &WindowId) -> u64 {
        self.asks += 1;
        self.asked.insert(tab.clone(), (self.asks, window.clone()));
        self.asks
    }

    pub fn answer(&mut self, tab: &TabId, ask: u64) -> Option<WindowId> {
        match self.asked.get(tab) {
            Some((latest, _)) if *latest == ask => self.asked.remove(tab).map(|(_, window)| window),
            _ => None,
        }
    }

    pub fn forget(&mut self, tab: &TabId) {
        self.asked.remove(tab);
    }
}

pub fn whole_area(frame: &CaptureFrame) -> Option<CaptureArea> {
    let whole = frame.is_whole() && frame.points_width > 0.0 && frame.points_height > 0.0;
    whole.then(|| CaptureArea {
        x: 0.0,
        y: 0.0,
        width: f64::from(frame.width),
        height: f64::from(frame.height),
        points_width: frame.points_width,
        points_height: frame.points_height,
    })
}

impl AppCoordinator {
    pub(crate) fn capture_visible_page_in(&self, tab: &TabId) {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if !may_copy_screenshot(&state, tab) || !super::captures_page(&listed.url) {
            return;
        }
        let window = listed.window_id.clone();
        if self.bridge.lock().capture.pages.is_running(tab) {
            self.capture_toast(
                &window,
                super::full_page::CAPTURING.to_owned(),
                super::COPIED_SYMBOL,
                None,
            );
            return;
        }
        let source = self.capture_source(tab);
        let consent = crate::counted::token();
        ardia_telemetry::counts::add_for(consent.as_ref(), super::STARTED, 1);
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            self.copy_capture_frame(&window, None, consent, None, None, OF_VISIBLE_PAGES);
            return;
        };
        let ask = self.bridge.lock().capture.visible.ask(tab, &window);
        let reply = engine.capture_frame(engine_tab);
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let frame = reply.await.ok().flatten();
            if let Some(me) = me.upgrade() {
                me.visible_frame_arrived(&window, &tab, ask, source, consent, frame);
            }
        });
    }

    fn visible_frame_arrived(
        &self,
        window: &WindowId,
        tab: &TabId,
        ask: u64,
        source: Option<CaptureSource>,
        consent: Token,
        frame: Option<CaptureFrame>,
    ) {
        let same_page =
            self.bridge.lock().capture.visible.answer(tab, ask).as_ref() == Some(window);
        let state = self.store.snapshot();
        let still_shown = same_page
            && may_copy_screenshot(&state, tab)
            && state
                .tab(tab.as_str())
                .is_some_and(|listed| &listed.window_id == window);
        let frame_id = frame.as_ref().map(|frame| frame.frame).filter(|id| *id > 0);
        if !still_shown {
            if let (Some(engine), Some(frame)) = (self.engine(), frame_id) {
                engine.release_capture(frame);
            }
            ardia_telemetry::counts::add_for(consent.as_ref(), super::CANCELLED, 1);
            return;
        }
        let area = frame.as_ref().and_then(whole_area);
        self.copy_capture_frame(window, source, consent, frame_id, area, OF_VISIBLE_PAGES);
    }
}
