pub mod model;
mod overlay;

pub use model::{CaptureMsg, CapturePress, CaptureRect, CaptureShown, DRAG_SLOP, SMALLEST_DRAG};
pub use overlay::{CAPTURE_HINT, CaptureScene};

use std::sync::Arc;

use ardia_state::TabId;
use gpui::{
    Context, FocusHandle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    RenderImage, ScrollEvent, Window,
};

use crate::window::browser_window::BrowserWindowView;
use crate::window::layout::Rect;

struct Painted {
    frame: u64,
    picture: Arc<RenderImage>,
    points: (f32, f32),
}

pub struct CaptureUi {
    focus: FocusHandle,
    press: Option<CapturePress>,
    held_focus: bool,
    ending: bool,
    refreshes: model::Refreshes,
    painted: Option<Painted>,
}

impl CaptureUi {
    pub fn new(focus: FocusHandle) -> CaptureUi {
        CaptureUi {
            focus,
            press: None,
            held_focus: false,
            ending: false,
            refreshes: model::Refreshes::default(),
            painted: None,
        }
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }
}

pub(crate) fn pane_points(pane: Rect) -> (f32, f32) {
    let scale = crate::scale::current();
    (pane.w * scale, pane.h * scale)
}

fn page_point(pane: Rect, position: Point<Pixels>) -> (f32, f32) {
    let scale = crate::scale::current();
    (
        f32::from(position.x) - pane.x * scale,
        f32::from(position.y) - pane.y * scale,
    )
}

impl BrowserWindowView {
    pub(crate) fn capture(&mut self, msg: CaptureMsg, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.host.capture_shown(&self.window_id);
        match msg {
            CaptureMsg::Toggle if shown.is_some() => self.end_capture(),
            CaptureMsg::Toggle => {
                if let Some(tab) = self.active_tab() {
                    self.capture.ending = false;
                    self.capture.press = None;
                    self.host.start_capture(&self.window_id, &tab.id);
                }
            }
            CaptureMsg::Cancel => self.end_capture(),
        }
        let _ = window;
        cx.notify();
    }

    fn end_capture(&mut self) {
        self.capture.press = None;
        self.capture.ending = true;
        self.host.end_capture(&self.window_id);
    }

    pub(crate) fn sync_capture(
        &mut self,
        page: Rect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<CaptureScene> {
        let Some(shown) = self.host.capture_shown(&self.window_id) else {
            self.capture.press = None;
            self.capture.ending = false;
            self.capture.refreshes.settled();
            self.forget_painted(window);
            self.give_back_capture_focus(window, cx);
            return None;
        };
        let active = self.active_tab().map(|tab| tab.id.clone());
        if active.as_ref() != Some(&shown.tab) && !self.capture.ending {
            self.end_capture();
        }
        if self.capture.ending {
            self.forget_painted(window);
            self.give_back_capture_focus(window, cx);
            return None;
        }
        let picture = shown.picture.clone()?;
        self.paint(shown.frame, &picture, shown.picture_points, window);
        let pane = self.capture_viewport(page, &shown.tab);
        let size = pane_points(pane);
        if model::frame_fits(size, shown.picture_points) {
            self.capture.refreshes.settled();
        } else if self.capture.refreshes.asks_again(size, shown.frame) {
            self.host.refresh_capture(&self.window_id);
        }
        if let Some(press) = self.capture.press.as_mut() {
            press.bounds = size;
        }
        if !self.capture.held_focus || self.natives.holds_focus(window, cx) {
            self.take_capture_focus(window, cx);
        }
        Some(CaptureScene {
            pane,
            picture,
            picture_points: shown.picture_points,
            drag: self.capture.press.and_then(|press| press.rect()),
            pressing: self.capture.press.is_some(),
        })
    }

    fn capture_viewport(&self, page: Rect, tab: &TabId) -> Rect {
        let pane = self.active_pane(page, tab);
        let docked = self
            .host
            .tab_native_views(tab.clone())
            .is_some_and(|views| views.devtools_view.is_some());
        if !docked {
            return pane;
        }
        let scale = crate::scale::current();
        let size = pane_points(pane);
        let layout = self.host.devtools_layout(tab.clone(), [size.0, size.1]);
        let (x, y, w, h) = crate::content::web_slot::page_area(size, layout);
        Rect::new(pane.x + x / scale, pane.y + y / scale, w / scale, h / scale)
    }

    fn paint(
        &mut self,
        frame: u64,
        picture: &Arc<RenderImage>,
        points: (f32, f32),
        window: &mut Window,
    ) {
        let same = self
            .capture
            .painted
            .as_ref()
            .is_some_and(|painted| Arc::ptr_eq(&painted.picture, picture));
        if !same {
            self.forget_painted(window);
        }
        self.capture.painted = Some(Painted {
            frame,
            picture: Arc::clone(picture),
            points,
        });
    }

    fn forget_painted(&mut self, window: &mut Window) {
        if let Some(painted) = self.capture.painted.take() {
            let _ = window.drop_image(painted.picture);
        }
    }

    fn take_capture_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture.held_focus = true;
        window.focus(&self.capture.focus, cx);
    }

    fn give_back_capture_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.capture.held_focus) && self.capture.focus.is_focused(window) {
            self.refocus_page(window, cx);
        }
    }

    pub(crate) fn capture_pressed(
        &mut self,
        pane: Rect,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.prevent_default();
        self.capture.press = Some(CapturePress::at(
            page_point(pane, event.position),
            pane_points(pane),
        ));
        self.take_capture_focus(window, cx);
        cx.notify();
    }

    pub(crate) fn capture_moved(
        &mut self,
        pane: Rect,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(press) = self.capture.press.as_mut() else {
            return;
        };
        if event.pressed_button == Some(MouseButton::Left) {
            press.move_to(page_point(pane, event.position));
        } else {
            self.capture.press = None;
        }
        cx.notify();
    }

    pub(crate) fn capture_released(
        &mut self,
        pane: Rect,
        event: &MouseUpEvent,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        let Some(mut press) = self.capture.press.take() else {
            return;
        };
        press.move_to(page_point(pane, event.position));
        let painted = self
            .capture
            .painted
            .as_ref()
            .map(|painted| (painted.frame, painted.points));
        if let (Some(rect), Some((frame, points))) =
            (press.rect().filter(CaptureRect::copies), painted)
            && self
                .host
                .capture_area(&self.window_id, frame, rect.in_frame(press.bounds, points))
        {
            self.capture.ending = true;
        }
        cx.notify();
    }

    pub(crate) fn capture_scrolled(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        if event.modifiers.platform {
            return;
        }
        cx.stop_propagation();
        self.host.capture_scrolled(&self.window_id);
    }
}
