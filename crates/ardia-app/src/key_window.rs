use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use ardia_state::WindowId;
use ardia_ui::host_data::HostTopics;

use crate::coordinator::AppCoordinator;

#[derive(Default)]
pub struct KeyFamilies {
    watched: HashMap<usize, WindowId>,
    holding: Option<usize>,
    left: HashMap<WindowId, u32>,
}

impl KeyFamilies {
    pub fn watch(&mut self, root: usize, window: WindowId) {
        self.watched.retain(|_, id| *id != window);
        self.watched.insert(root, window);
    }

    pub fn forget(&mut self, window: &WindowId) {
        let roots: Vec<usize> = self
            .watched
            .iter()
            .filter(|(_, id)| *id == window)
            .map(|(root, _)| *root)
            .collect();
        for root in roots {
            self.watched.remove(&root);
            if self.holding == Some(root) {
                self.holding = None;
            }
        }
        self.left.remove(window);
    }

    pub fn became_key(&mut self, root: usize) -> bool {
        let was = self.holding.replace(root);
        self.leave(was, Some(root))
    }

    pub fn resigned_active(&mut self) -> bool {
        let was = self.holding.take();
        self.leave(was, None)
    }

    pub fn take_left(&mut self, window: &WindowId) -> bool {
        self.left.remove(window).is_some()
    }

    fn leave(&mut self, was: Option<usize>, now: Option<usize>) -> bool {
        let Some(root) = was.filter(|root| Some(*root) != now) else {
            return false;
        };
        let Some(window) = self.watched.get(&root).cloned() else {
            return false;
        };
        *self.left.entry(window).or_default() += 1;
        true
    }
}

thread_local! {
    static FAMILIES: RefCell<KeyFamilies> = RefCell::new(KeyFamilies::default());
}

pub fn install(coordinator: &Arc<AppCoordinator>) {
    let weak = Arc::downgrade(coordinator);
    observe(move |left| {
        if left && let Some(coordinator) = weak.upgrade() {
            coordinator.signal.emit(HostTopics::KEY_WINDOW);
        }
    });
}

pub fn watch(window_id: &WindowId, window: &gpui::Window) {
    if let Some(root) = native_root(window) {
        FAMILIES.with(|families| families.borrow_mut().watch(root, window_id.clone()));
    }
}

pub fn forget(window_id: &WindowId) {
    FAMILIES.with(|families| families.borrow_mut().forget(window_id));
}

pub fn take_left(window_id: &WindowId) -> bool {
    FAMILIES.with(|families| families.borrow_mut().take_left(window_id))
}

pub const TRACKS_FAMILIES: bool = cfg!(target_os = "macos");

#[cfg(target_os = "macos")]
fn native_root(window: &gpui::Window) -> Option<usize> {
    mac::root_of_gpui(window)
}

#[cfg(not(target_os = "macos"))]
fn native_root(window: &gpui::Window) -> Option<usize> {
    let _ = window;
    None
}

#[cfg(target_os = "macos")]
fn observe(changed: impl Fn(bool) + 'static) {
    use std::ptr::NonNull;
    use std::rc::Rc;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let changed = Rc::new(changed);
    unsafe {
        let center: Option<Retained<AnyObject>> =
            msg_send![class!(NSNotificationCenter), defaultCenter];
        let queue: Option<Retained<AnyObject>> = msg_send![class!(NSOperationQueue), mainQueue];
        let (Some(center), Some(queue)) = (center, queue) else {
            return;
        };
        let became = {
            let changed = Rc::clone(&changed);
            RcBlock::new(move |note: NonNull<AnyObject>| {
                let window: *mut AnyObject = msg_send![note.as_ref(), object];
                let Some(root) = mac::root_of(window) else {
                    return;
                };
                changed(FAMILIES.with(|families| families.borrow_mut().became_key(root)));
            })
        };
        let resigned = RcBlock::new(move |_: NonNull<AnyObject>| {
            changed(FAMILIES.with(|families| families.borrow_mut().resigned_active()));
        });
        let nothing: *const AnyObject = std::ptr::null();
        for (name, block) in [
            ("NSWindowDidBecomeKeyNotification", &became),
            ("NSApplicationDidResignActiveNotification", &resigned),
        ] {
            let name = NSString::from_str(name);
            let observer: Option<Retained<AnyObject>> = msg_send![
                &*center,
                addObserverForName: &*name,
                object: nothing,
                queue: &*queue,
                usingBlock: &**block
            ];
            std::mem::forget(observer);
        }
        std::mem::forget(became);
        std::mem::forget(resigned);
    }
}

#[cfg(not(target_os = "macos"))]
fn observe(changed: impl Fn(bool) + 'static) {
    let _ = changed;
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    const OWNER_DEPTH: usize = 8;

    pub fn root_of_gpui(window: &gpui::Window) -> Option<usize> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        let ns_window: *mut AnyObject = unsafe { msg_send![view, window] };
        root_of(ns_window)
    }

    pub fn root_of(window: *mut AnyObject) -> Option<usize> {
        if window.is_null() {
            return None;
        }
        let mut current = window;
        for _ in 0..OWNER_DEPTH {
            let owner: *mut AnyObject = unsafe {
                let sheet_parent: *mut AnyObject = msg_send![current, sheetParent];
                if sheet_parent.is_null() {
                    msg_send![current, parentWindow]
                } else {
                    sheet_parent
                }
            };
            if owner.is_null() {
                break;
            }
            current = owner;
        }
        Some(current as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::KeyFamilies;
    use ardia_state::WindowId;

    const A: usize = 1;
    const B: usize = 2;

    fn families() -> (KeyFamilies, WindowId, WindowId) {
        let (a, b) = (WindowId::new("a"), WindowId::new("b"));
        let mut families = KeyFamilies::default();
        families.watch(A, a.clone());
        families.watch(B, b.clone());
        (families, a, b)
    }

    #[test]
    fn key_moving_inside_a_family_records_nothing() {
        let (mut families, a, _) = families();
        assert!(!families.became_key(A));
        assert!(!families.became_key(A));
        assert!(!families.take_left(&a));
    }

    #[test]
    fn a_handoff_to_another_family_and_back_before_anyone_drains_still_counts_as_leaving() {
        let (mut families, a, b) = families();
        families.became_key(A);
        assert!(families.became_key(B));
        assert!(families.became_key(A));
        assert!(families.take_left(&a));
        assert!(families.take_left(&b));
        assert!(!families.take_left(&a), "one leave is drained once");
    }

    #[test]
    fn the_app_resigning_active_is_leaving_for_the_family_holding_key() {
        let (mut families, a, b) = families();
        families.became_key(A);
        assert!(families.resigned_active());
        assert!(families.take_left(&a));
        assert!(!families.take_left(&b));
        assert!(!families.resigned_active(), "nothing held key any more");
    }

    #[test]
    fn a_family_that_never_held_key_never_leaves() {
        let (mut families, _, b) = families();
        assert!(!families.resigned_active());
        families.became_key(A);
        families.resigned_active();
        assert!(!families.take_left(&b));
    }

    #[test]
    fn leaving_an_unwatched_window_records_nothing() {
        let (mut families, a, b) = families();
        assert!(!families.became_key(9));
        assert!(!families.became_key(A));
        assert!(!families.take_left(&a));
        assert!(!families.take_left(&b));
    }

    #[test]
    fn a_forgotten_window_records_and_keeps_nothing() {
        let (mut families, a, _) = families();
        families.became_key(A);
        families.became_key(B);
        families.forget(&a);
        assert!(!families.take_left(&a));
        families.watch(A, a.clone());
        families.became_key(A);
        families.forget(&a);
        assert!(
            !families.became_key(B),
            "a forgotten family held key and left"
        );
    }
}
