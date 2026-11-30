use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ardia_state::TabId;
use gpui::{AnyElement, App, Bounds, Pixels, Point, Window, canvas, prelude::*};

use crate::UiHost;

pub const HOVER_WAKE_MS: u64 = 150;

struct Armed {
    tab: TabId,
    serial: u64,
    drawn_at: Option<Bounds<Pixels>>,
}

thread_local! {
    static ARMED: RefCell<Option<Armed>> = const { RefCell::new(None) };
    static SERIAL: Cell<u64> = const { Cell::new(0) };
}

pub fn armed_tab() -> Option<TabId> {
    ARMED.with(|armed| armed.borrow().as_ref().map(|armed| armed.tab.clone()))
}

pub fn cancel(only_for: Option<&TabId>) {
    ARMED.with(|armed| {
        let mut armed = armed.borrow_mut();
        if only_for.is_none_or(|tab| armed.as_ref().is_some_and(|held| &held.tab == tab)) {
            *armed = None;
        }
    });
}

fn note_drawn(tab: &TabId, bounds: Bounds<Pixels>) {
    ARMED.with(|armed| {
        if let Some(armed) = armed
            .borrow_mut()
            .as_mut()
            .filter(|armed| &armed.tab == tab)
        {
            armed.drawn_at = Some(bounds);
        }
    });
}

pub fn probe(tab: &TabId) -> AnyElement {
    let tab = tab.clone();
    canvas(
        move |bounds, _, _| {
            note_drawn(&tab, bounds);
            crate::window::parts::on_reuse(|| {
                let tab = tab.clone();
                Rc::new(move |_, _| note_drawn(&tab, bounds))
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn still_resting(drawn_at: Option<Bounds<Pixels>>, pointer: Point<Pixels>) -> bool {
    drawn_at.is_some_and(|bounds| bounds.contains(&pointer))
}

fn take_if_rested(serial: u64, pointer: Point<Pixels>) -> bool {
    ARMED.with(|armed| {
        let mut armed = armed.borrow_mut();
        let Some(held) = armed.as_ref().filter(|held| held.serial == serial) else {
            return false;
        };
        let rested = still_resting(held.drawn_at, pointer);
        *armed = None;
        rested
    })
}

pub fn pointed(
    tab: &TabId,
    hovered: bool,
    host: &Arc<dyn UiHost>,
    window: &mut Window,
    cx: &mut App,
) {
    if !hovered {
        cancel(Some(tab));
        return;
    }
    if cx.has_active_drag() {
        cancel(None);
        return;
    }
    if armed_tab().as_ref() == Some(tab) {
        return;
    }
    let serial = SERIAL.with(|serial| {
        serial.set(serial.get() + 1);
        serial.get()
    });
    ARMED.with(|armed| {
        *armed.borrow_mut() = Some(Armed {
            tab: tab.clone(),
            serial,
            drawn_at: None,
        })
    });
    window.refresh();
    let consent = ardia_telemetry::consent_now();
    let host = Arc::clone(host);
    let tab = tab.clone();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(HOVER_WAKE_MS))
                .await;
            let _ = cx.update(|window, _| {
                let pointer = host
                    .live_pointer(window)
                    .unwrap_or_else(|| window.mouse_position());
                if take_if_rested(serial, pointer) {
                    host.wake_tab_on_hover(&tab, consent);
                }
            });
        })
        .detach();
}
