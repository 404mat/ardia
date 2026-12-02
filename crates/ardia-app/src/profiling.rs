use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::App;
use serde_json::{Map, Value};

pub fn start(data_dir: &Path) {
    let mode = ardia_profile::Mode::from_env(std::env::var(ardia_profile::ENV).ok().as_deref());
    if !ardia_profile::start(mode, Some(data_dir)) {
        return;
    }
    ardia_profile::set_telemetry(
        Arc::new(|| crate::counted::token().map(|consent| consent.epoch().to_owned())),
        Arc::new(submit),
    );
    ardia_profile::set_action_in_flight(action_in_flight);
}

pub fn action_in_flight() -> &'static str {
    ardia_telemetry::journeys::in_flight(ardia_telemetry::ids::now_ms()).unwrap_or(
        if crate::launch_journey::watching_pages() {
            "launch"
        } else {
            "none"
        },
    )
}

pub fn input_wait(event_uptime: f64, now_uptime: f64) -> Option<Duration> {
    (event_uptime > 0.0 && now_uptime >= event_uptime)
        .then(|| Duration::try_from_secs_f64(now_uptime - event_uptime).ok())
        .flatten()
}

#[cfg(target_os = "macos")]
fn watch_input_waits() {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSEvent, NSEventType};

    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let carried = crate::counted::carried();
        let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let _counting = carried.enter();
            let at = unsafe { event.as_ref() }.timestamp();
            let info: Retained<AnyObject> =
                unsafe { msg_send![class!(NSProcessInfo), processInfo] };
            let now: f64 = unsafe { msg_send![&*info, systemUptime] };
            if let Some(waited) = input_wait(at, now) {
                ardia_profile::input_waited(waited);
            }
            event.as_ptr()
        });
        let mask: u64 = (1 << NSEventType::KeyDown.0)
            | (1 << NSEventType::LeftMouseDown.0)
            | (1 << NSEventType::LeftMouseUp.0);
        let monitor: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
        };
        std::mem::forget(monitor);
        std::mem::forget(handler);
    });
}

#[cfg(not(target_os = "macos"))]
fn watch_input_waits() {}

fn submit(event: &'static str, mut fields: Map<String, Value>, epoch: &str) {
    let Some(gathered) = ardia_telemetry::Consent::from_epoch(epoch) else {
        return;
    };
    if !ardia_telemetry::still_valid(Some(&gathered)) {
        return;
    }
    match event {
        "app_freeze" => crate::telemetry_events::freeze_context(&mut fields),
        "perf_omnibox" => fields.extend(crate::telemetry_events::take_search_suggests(Some(
            &gathered,
        ))),
        _ => {}
    }
    ardia_telemetry::capture_for(event, fields, Some(&gathered));
}

pub fn observe_keys(cx: &mut App) {
    if !ardia_profile::ENABLED {
        return;
    }
    watch_input_waits();
    cx.intercept_keystrokes(|_, window, _| {
        ardia_profile::keystroke_began();
        ardia_profile::note_window_input(window.window_handle().window_id().as_u64());
    })
    .detach();
    cx.observe_keystrokes(|event, _, _| {
        ardia_profile::keystroke_handled(event.action.as_ref().map(|action| action.name()));
    })
    .detach();
}

pub fn stop() {
    ardia_profile::stop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_input_waits_from_its_event_time_until_the_main_thread_takes_it() {
        assert_eq!(input_wait(100.0, 100.25), Some(Duration::from_millis(250)));
        assert_eq!(input_wait(100.0, 100.0), Some(Duration::ZERO));
        assert_eq!(input_wait(100.5, 100.0), None);
        assert_eq!(input_wait(0.0, 100.0), None);
    }

    #[test]
    fn the_journey_in_flight_names_the_latest_one_begun() {
        let _started = crate::telemetry::test_client::start(true);
        ardia_telemetry::journeys::clear();
        let now = ardia_telemetry::ids::now_ms();
        ardia_telemetry::journeys::begin_navigate("t", now - 10);
        assert_eq!(action_in_flight(), "navigate");
        ardia_telemetry::journeys::begin_switch("u", now - 5, now - 5);
        assert_eq!(action_in_flight(), "switchTab");
        ardia_telemetry::journeys::clear();
    }
}
