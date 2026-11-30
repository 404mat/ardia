use std::sync::Arc;

use ardia_state::Action;
use ardia_state::windows::CommandBarState;
use ardia_ui::omnibox::key_loss::{BarKeyLoss, open_bars};
use gpui::App;

use crate::coordinator::{AppCoordinator, ShellEffect};

pub fn install(coordinator: &Arc<AppCoordinator>) {
    let weak = Arc::downgrade(coordinator);
    observe(move || {
        if let Some(coordinator) = weak.upgrade() {
            coordinator.effect(ShellEffect::ScreenLocked);
        }
    });
}

pub fn locked(coordinator: &AppCoordinator, cx: &mut App) {
    let bars = open_bars(&coordinator.store().snapshot());
    let close = cx.default_global::<BarKeyLoss>().screen_locked(&bars);
    for window in close {
        coordinator.dispatch_quietly(Action::SetCommandBar {
            window,
            state: CommandBarState::default(),
        });
    }
}

#[cfg(target_os = "macos")]
fn observe(locked: impl Fn() + 'static) {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    unsafe {
        let center: Option<Retained<AnyObject>> =
            msg_send![class!(NSDistributedNotificationCenter), defaultCenter];
        let queue: Option<Retained<AnyObject>> = msg_send![class!(NSOperationQueue), mainQueue];
        let (Some(center), Some(queue)) = (center, queue) else {
            return;
        };
        let block = RcBlock::new(move |_: NonNull<AnyObject>| locked());
        let name = NSString::from_str("com.apple.screenIsLocked");
        let nothing: *const AnyObject = std::ptr::null();
        let observer: Option<Retained<AnyObject>> = msg_send![
            &*center,
            addObserverForName: &*name,
            object: nothing,
            queue: &*queue,
            usingBlock: &*block
        ];
        std::mem::forget(observer);
        std::mem::forget(block);
    }
}

#[cfg(not(target_os = "macos"))]
fn observe(_locked: impl Fn() + 'static) {}
