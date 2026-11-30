use ardia_state::windows::WindowKind;
use gpui::{App, MouseDownEvent, NavigationDirection, Window};

use crate::msg::Msg;
use crate::sidebar::motion_clock;
use crate::sidebar::pager::with_pager;
use crate::window::chrome::Chrome;

pub const STEP_COUNT: &str = "profile_mouse_button_steps";

pub fn profile_step(
    c: &Chrome,
    direction: NavigationDirection,
) -> Option<impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static> {
    if !c.state.settings.mouse_buttons_switch_profiles || c.window.kind == WindowKind::Incognito {
        return None;
    }
    let order = c.state.profile_order.clone();
    let index = order.iter().position(|id| *id == c.window.profile_id)?;
    let target = match direction {
        NavigationDirection::Back => index.checked_sub(1),
        NavigationDirection::Forward => Some(index + 1),
    }
    .and_then(|target| Some((target, order.get(target)?.clone())));
    let emit = c.emit.clone();
    let window_id = c.window.id.clone();
    Some(
        move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            let Some((target, profile)) = target.clone() else {
                return;
            };
            with_pager(window_id.as_str(), |pager| {
                pager.page_to(&profile, target, motion_clock::now(), true);
            });
            ardia_telemetry::counts::count(STEP_COUNT);
            emit.send(
                Msg::Store(ardia_state::Action::SwitchProfile {
                    window: window_id.clone(),
                    profile,
                }),
                window,
                cx,
            );
            window.refresh();
        },
    )
}
