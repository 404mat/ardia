use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

use ardia_engine::engine_api::HostCallFn;
use gpui_platform::{WaylandNativeView, WaylandViewPlacement};
use serde_json::{Value, json};

#[derive(Default)]
struct Replies {
    next: u64,
    pending: HashMap<u64, Rc<RefCell<Option<Value>>>>,
}

thread_local! {
    static REPLIES: RefCell<Replies> = RefCell::new(Replies::default());
}

unsafe extern "C" fn replied(context: *mut c_void, answer: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let pending =
            REPLIES.with_borrow_mut(|replies| replies.pending.remove(&(context as usize as u64)));
        if let Some(pending) = pending {
            let answer = if answer.is_null() {
                json!({ "error": "the native view operation returned no answer" })
            } else {
                serde_json::from_slice(unsafe { CStr::from_ptr(answer) }.to_bytes())
                    .unwrap_or_else(|_| json!({ "error": "invalid native view answer" }))
            };
            *pending.borrow_mut() = Some(answer);
        }
    }));
}

pub struct WaylandViews {
    call: HostCallFn,
    stopped: Rc<Cell<bool>>,
}

impl WaylandViews {
    pub fn new(call: HostCallFn) -> Self {
        Self {
            call,
            stopped: Rc::new(Cell::new(false)),
        }
    }

    pub fn attach(&self, parent: u64, view: u64) -> anyhow::Result<Box<dyn WaylandNativeView>> {
        let lease = REPLIES.with_borrow_mut(|replies| {
            replies.next = replies
                .next
                .checked_add(1)
                .expect("Wayland view IDs exhausted");
            replies.next
        });
        let attached = NativeView {
            call: self.call,
            stopped: self.stopped.clone(),
            parent,
            view,
            lease,
        };
        attached.invoke("attach", json!({}))?;
        Ok(Box::new(attached))
    }

    pub fn stop(&self) {
        self.stopped.set(true);
        REPLIES.with_borrow_mut(|replies| replies.pending.clear());
    }
}

struct NativeView {
    call: HostCallFn,
    stopped: Rc<Cell<bool>>,
    parent: u64,
    view: u64,
    lease: u64,
}

impl NativeView {
    fn invoke(&self, op: &str, mut args: Value) -> anyhow::Result<()> {
        anyhow::ensure!(!self.stopped.get(), "the Wayland view host stopped");
        args["op"] = json!(op);
        args["view"] = json!(self.view.to_string());
        args["lease"] = json!(self.lease.to_string());
        let args = CString::new(args.to_string())?;
        let pending = Rc::new(RefCell::new(None));
        let id = REPLIES.with_borrow_mut(|replies| {
            replies.next = replies
                .next
                .checked_add(1)
                .expect("Wayland view IDs exhausted");
            let id = replies.next;
            replies.pending.insert(id, pending.clone());
            id
        });
        unsafe {
            (self.call)(
                c"view.wayland".as_ptr(),
                args.as_ptr(),
                self.parent,
                replied,
                id as usize as *mut c_void,
            )
        };
        REPLIES.with_borrow_mut(|replies| replies.pending.remove(&id));
        let answer = pending
            .borrow_mut()
            .take()
            .ok_or_else(|| anyhow::anyhow!("Wayland placement requires an inline native reply"))?;
        if let Some(error) = answer.get("error") {
            anyhow::bail!("Wayland view {op}: {error}");
        }
        anyhow::ensure!(
            answer.get("ok").and_then(Value::as_bool) == Some(true),
            "the engine did not acknowledge Wayland {op}"
        );
        Ok(())
    }
}

impl WaylandNativeView for NativeView {
    fn place(&self, placement: WaylandViewPlacement) -> anyhow::Result<()> {
        let [x, y, width, height] = placement.bounds;
        self.invoke(
            "place",
            json!({
                "x": x, "y": y, "width": width, "height": height,
                "scale": placement.scale, "above": placement.above.unwrap_or(0).to_string(),
            }),
        )
    }

    fn hide(&self) {
        if !self.stopped.get() {
            let _ = self.invoke("hide", json!({}));
        }
    }
}

impl Drop for NativeView {
    fn drop(&mut self) {
        if !self.stopped.get() {
            let _ = self.invoke("detach", json!({}));
        }
    }
}
