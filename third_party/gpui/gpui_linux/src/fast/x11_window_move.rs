use x11rb::{
    connection::Connection as _,
    protocol::{
        xinput::{self, ConnectionExt as _},
        xproto::{self, ConnectionExt as _},
    },
};

use crate::linux::X11WindowStatePtr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WindowMove {
    #[default]
    Idle,
    Asked(Anchor),
    Following(Anchor, xinput::DeviceId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Anchor {
    pointer: (i32, i32),
    origin: (i32, i32),
}

impl Anchor {
    fn origin_for(self, pointer: (i32, i32)) -> (i32, i32) {
        (
            self.origin.0 + pointer.0 - self.pointer.0,
            self.origin.1 + pointer.1 - self.pointer.1,
        )
    }
}

const PRIMARY_BUTTON_MASK: u32 = 1 << 1;

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Pass,
    Probe(Anchor),
    Place((i32, i32)),
}

fn step(window_move: WindowMove, primary_held: bool, pointer: (i32, i32)) -> Step {
    match window_move {
        WindowMove::Idle => Step::Pass,
        WindowMove::Asked(_) if !primary_held => Step::Pass,
        WindowMove::Asked(anchor) => Step::Probe(anchor),
        WindowMove::Following(anchor, _) => Step::Place(anchor.origin_for(pointer)),
    }
}

pub(crate) fn asked(window: &X11WindowStatePtr) {
    let xcb = &window.xcb;
    let pointer = xcb
        .query_pointer(window.x_window)
        .ok()
        .and_then(|cookie| cookie.reply().ok());
    let origin = pointer.as_ref().and_then(|pointer| {
        xcb.translate_coordinates(window.x_window, pointer.root, 0, 0)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
    });
    let window_move = match (pointer, origin) {
        (Some(pointer), Some(origin)) if pointer.same_screen => WindowMove::Asked(Anchor {
            pointer: (pointer.root_x.into(), pointer.root_y.into()),
            origin: (origin.dst_x.into(), origin.dst_y.into()),
        }),
        _ => WindowMove::Idle,
    };
    window.state.borrow_mut().fast_window_move = window_move;
}

pub(crate) fn pressed(window: &X11WindowStatePtr) {
    window.state.borrow_mut().fast_window_move = WindowMove::Idle;
}

pub(crate) fn moved(window: &X11WindowStatePtr, event: &xinput::MotionEvent) -> bool {
    let window_move = window.state.borrow().fast_window_move;
    let primary_held = event
        .button_mask
        .first()
        .is_some_and(|mask| mask & PRIMARY_BUTTON_MASK != 0);
    let pointer = (event.root_x >> 16, event.root_y >> 16);
    match step(window_move, primary_held, pointer) {
        Step::Pass => {
            if window_move != WindowMove::Idle {
                window.state.borrow_mut().fast_window_move = WindowMove::Idle;
            }
            false
        }
        Step::Probe(anchor) => {
            if take_pointer(window, event.deviceid) {
                window.state.borrow_mut().fast_window_move =
                    WindowMove::Following(anchor, event.deviceid);
                place(window, anchor.origin_for(pointer));
                true
            } else {
                window.state.borrow_mut().fast_window_move = WindowMove::Idle;
                false
            }
        }
        Step::Place(origin) => {
            place(window, origin);
            true
        }
    }
}

pub(crate) fn ended(window: &X11WindowStatePtr) {
    let window_move = std::mem::take(&mut window.state.borrow_mut().fast_window_move);
    if let WindowMove::Following(_, device) = window_move {
        release_pointer(window, device);
    }
}

pub(crate) fn cancelled(window: &X11WindowStatePtr) -> bool {
    let window_move = std::mem::take(&mut window.state.borrow_mut().fast_window_move);
    let WindowMove::Following(anchor, device) = window_move else {
        return false;
    };
    place(window, anchor.origin);
    release_pointer(window, device);
    true
}

fn release_pointer(window: &X11WindowStatePtr, device: xinput::DeviceId) {
    window
        .xcb
        .xinput_xi_ungrab_device(x11rb::CURRENT_TIME, device)
        .ok();
    window.xcb.flush().ok();
}

fn take_pointer(window: &X11WindowStatePtr, device: xinput::DeviceId) -> bool {
    let mask = u32::from(xinput::XIEventMask::MOTION | xinput::XIEventMask::BUTTON_RELEASE);
    window
        .xcb
        .xinput_xi_grab_device(
            window.x_window,
            x11rb::CURRENT_TIME,
            x11rb::NONE,
            device,
            xproto::GrabMode::ASYNC,
            xproto::GrabMode::ASYNC,
            xinput::GrabOwner::NO_OWNER,
            &[mask],
        )
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .is_some_and(|reply| reply.status == xproto::GrabStatus::SUCCESS)
}

fn place(window: &X11WindowStatePtr, (x, y): (i32, i32)) {
    window
        .xcb
        .configure_window(
            window.x_window,
            &xproto::ConfigureWindowAux::new().x(x).y(y),
        )
        .ok();
    window.xcb.flush().ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANCHOR: Anchor = Anchor {
        pointer: (150, 120),
        origin: (100, 100),
    };

    #[test]
    fn nothing_moves_until_a_move_is_asked() {
        assert_eq!(step(WindowMove::Idle, true, (400, 400)), Step::Pass);
    }

    #[test]
    fn an_asked_move_probes_only_while_the_primary_button_is_held() {
        assert_eq!(
            step(WindowMove::Asked(ANCHOR), true, (151, 120)),
            Step::Probe(ANCHOR)
        );
        assert_eq!(
            step(WindowMove::Asked(ANCHOR), false, (151, 120)),
            Step::Pass
        );
    }

    #[test]
    fn a_followed_move_keeps_the_grab_point_under_the_pointer() {
        assert_eq!(
            step(WindowMove::Following(ANCHOR, 2), true, (250, 200)),
            Step::Place((200, 180))
        );
        assert_eq!(
            step(WindowMove::Following(ANCHOR, 2), true, (90, 20)),
            Step::Place((40, 0))
        );
    }
}
