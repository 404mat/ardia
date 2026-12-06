use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::SyncSender;

use ardia_shell::{MountSpec, Responder, ShellRuntime, ShellView};
use ardia_state::docks::DockEdge;
use ardia_ui::chrome_slots::{self, Composition, DockPanel, SlotHandle, SlotId, SlotPolicy};
use ardia_ui::keybindings::plugins::{KeymapHandle, PluginBinding, PluginKeymapRegistry};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{App, AppContext as _, ClipboardItem, Entity};
use parking_lot::Mutex;
use serde_json::{Value, json};

pub const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;

pub type Live = Option<std::sync::Weak<super::host::PluginCtx>>;

pub fn alive(live: &Live) -> bool {
    live.as_ref()
        .is_none_or(|weak| weak.upgrade().is_some_and(|ctx| ctx.alive()))
}

pub struct ViewMount {
    pub owner: String,
    pub runtime: ShellRuntime,
    pub spec: MountSpec,
    pub live: Live,
}

pub struct DockMount {
    pub view: ViewMount,
    pub id: String,
    pub title: String,
    pub edge: DockEdge,
}

pub struct SlotMount {
    pub view: ViewMount,
    pub slot: SlotId,
    pub mode: Composition,
    pub priority: i32,
    pub policy: SlotPolicy,
}

pub struct ShortcutBind {
    pub owner: String,
    pub command: String,
    pub keys: String,
    pub when: Option<String>,
    pub live: Live,
}

pub enum UiOp {
    Dock(Box<DockMount>, Option<Responder>),
    Slot(Box<SlotMount>, Option<Responder>),
    Unmount {
        owner: String,
        handle: u64,
        reply: Option<Responder>,
    },
    Bind(Box<ShortcutBind>, Option<Responder>),
    Unbind {
        owner: String,
        command: String,
        reply: Option<Responder>,
    },
    PrivateWindows {
        owner: String,
        allowed: bool,
    },
    ReadClipboard(Responder),
    WriteClipboard(String, Responder),
    Release {
        owner: String,
        done: Option<SyncSender<usize>>,
    },
}

pub trait UiSink: Send + Sync {
    fn send(&self, op: UiOp);
}

#[derive(Default)]
pub struct ChannelSink {
    tx: Mutex<Option<UnboundedSender<UiOp>>>,
    queued: Mutex<Vec<UiOp>>,
}

impl ChannelSink {
    pub fn connect(&self) -> UnboundedReceiver<UiOp> {
        let (tx, rx) = unbounded();
        for op in self.queued.lock().drain(..) {
            let _ = tx.unbounded_send(op);
        }
        *self.tx.lock() = Some(tx);
        rx
    }

    pub fn disconnect(&self) {
        self.tx.lock().take();
    }
}

impl UiSink for ChannelSink {
    fn send(&self, op: UiOp) {
        let tx = self.tx.lock();
        match tx.as_ref() {
            Some(tx) => {
                if let Err(error) = tx.unbounded_send(op) {
                    drop(error.into_inner());
                }
            }
            None => self.queued.lock().push(op),
        }
    }
}

#[derive(Default)]
struct Owned {
    handles: Vec<SlotHandle>,
    keys: Vec<(String, KeymapHandle)>,
    views: Vec<Entity<ShellView>>,
    private: bool,
}

#[derive(Default)]
pub struct UiState {
    owners: HashMap<String, Owned>,
    clipboard: Option<String>,
    isolated_clipboard: bool,
}

impl UiState {
    pub fn new(isolated_clipboard: bool) -> Self {
        UiState {
            owners: HashMap::new(),
            clipboard: None,
            isolated_clipboard,
        }
    }

    pub fn registrations(&self, owner: &str) -> usize {
        self.owners.get(owner).map_or(0, |owned| {
            owned.handles.len() + owned.keys.len() + owned.views.len()
        })
    }

    pub fn owners(&self) -> usize {
        self.owners.len()
    }

    fn mount_view(&mut self, mount: ViewMount, cx: &mut App) -> Entity<ShellView> {
        let ViewMount {
            owner,
            runtime,
            spec,
            live: _,
        } = mount;
        let view = cx.new(|cx| ShellView::new(runtime, spec, cx));
        self.owners
            .entry(owner)
            .or_default()
            .views
            .push(view.clone());
        view
    }

    fn keep(&mut self, owner: &str, handle: SlotHandle) -> u64 {
        let id = handle.id();
        self.owners
            .entry(owner.to_owned())
            .or_default()
            .handles
            .push(handle);
        id
    }

    pub fn apply(&mut self, op: UiOp, cx: &mut App) {
        match op {
            UiOp::Dock(mount, reply) if !alive(&mount.view.live) => {
                answer(reply, Err(super::host::STOPPED.into()));
            }
            UiOp::Slot(mount, reply) if !alive(&mount.view.live) => {
                answer(reply, Err(super::host::STOPPED.into()));
            }
            UiOp::Bind(bind, reply) if !alive(&bind.live) => {
                answer(reply, Err(super::host::STOPPED.into()));
            }
            UiOp::Dock(mount, reply) => {
                let DockMount {
                    view,
                    id,
                    title,
                    edge,
                } = *mount;
                let owner = view.owner.clone();
                let panel = DockPanel {
                    id: id.into(),
                    title: title.into(),
                    owner: owner.clone().into(),
                    view: self.mount_view(view, cx).into(),
                };
                let outcome = chrome_slots::register_dock_panel_checked(edge, panel, cx)
                    .map(|handle| self.keep(&owner, handle));
                answer(
                    reply,
                    outcome.map(|id| json!(id)).map_err(|why| why.to_string()),
                );
                if outcome.is_ok() {
                    ardia_telemetry::plugins_v3::note(
                        ardia_telemetry::plugins_v3::Event::DockPanelRegistered,
                    );
                } else {
                    self.drop_last_view(&owner);
                }
            }
            UiOp::Slot(mount, reply) => {
                let SlotMount {
                    view,
                    slot,
                    mode,
                    priority,
                    policy,
                } = *mount;
                let owner = view.owner.clone();
                let shown = self.mount_view(view, cx);
                let contribution =
                    chrome_slots::view_contribution(owner.clone(), slot, mode, shown.into())
                        .priority(priority);
                let outcome = chrome_slots::register_checked(contribution, policy, cx)
                    .map(|handle| self.keep(&owner, handle));
                if outcome.is_ok() {
                    ardia_telemetry::plugins_v3::note(
                        ardia_telemetry::plugins_v3::Event::SlotRegistered,
                    );
                } else {
                    self.drop_last_view(&owner);
                    ardia_telemetry::plugins_v3::failed(
                        ardia_telemetry::plugins_v3::Failure::Refused,
                    );
                }
                answer(
                    reply,
                    outcome.map(|id| json!(id)).map_err(|why| why.to_string()),
                );
            }
            UiOp::Unmount {
                owner,
                handle,
                reply,
            } => {
                let found = self.owners.get_mut(&owner).and_then(|owned| {
                    let at = owned.handles.iter().position(|kept| kept.id() == handle)?;
                    Some(owned.handles.swap_remove(at))
                });
                let removed = found.is_some_and(|handle| handle.dispose(cx));
                answer(reply, Ok(json!(removed)));
            }
            UiOp::Bind(bind, reply) => {
                let ShortcutBind {
                    owner,
                    command,
                    keys,
                    when,
                    live: _,
                } = *bind;
                let outcome = bind_key(&owner, &command, &keys, when.as_deref(), cx);
                let outcome = outcome.map(|handle| {
                    self.owners
                        .entry(owner)
                        .or_default()
                        .keys
                        .push((command, handle));
                    ardia_telemetry::plugins_v3::note(
                        ardia_telemetry::plugins_v3::Event::ShortcutRegistered,
                    );
                    Value::Bool(true)
                });
                answer(reply, outcome);
            }
            UiOp::Unbind {
                owner,
                command,
                reply,
            } => {
                let mut removed = 0;
                if let Some(owned) = self.owners.get_mut(&owner) {
                    let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut owned.keys)
                        .into_iter()
                        .partition(|(bound, _)| *bound == command);
                    owned.keys = kept;
                    let registry = cx.default_global::<PluginKeymapRegistry>();
                    for (_, handle) in gone {
                        removed += usize::from(registry.unregister(handle));
                    }
                }
                answer(reply, Ok(json!(removed)));
            }
            UiOp::PrivateWindows { owner, allowed } => {
                if chrome_slots::allow_private_windows(&owner, allowed, cx) {
                    self.owners.entry(owner).or_default().private = allowed;
                }
            }
            UiOp::ReadClipboard(reply) => {
                let text = if self.isolated_clipboard {
                    self.clipboard.clone()
                } else {
                    cx.read_from_clipboard().and_then(|item| item.text())
                };
                reply.resolve(text.map_or(Value::Null, Value::String));
            }
            UiOp::WriteClipboard(text, reply) => {
                if text.len() > MAX_CLIPBOARD_BYTES {
                    return reply.reject("clipboard text is over 1 MB");
                }
                if self.isolated_clipboard {
                    self.clipboard = Some(text);
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                reply.resolve(Value::Null);
            }
            UiOp::Release { owner, done } => {
                let released = self.release(&owner, cx);
                if let Some(done) = done {
                    let _ = done.try_send(released);
                }
            }
        }
    }

    fn drop_last_view(&mut self, owner: &str) {
        if let Some(owned) = self.owners.get_mut(owner) {
            owned.views.pop();
        }
    }

    pub fn release(&mut self, owner: &str, cx: &mut App) -> usize {
        let Some(owned) = self.owners.remove(owner) else {
            cx.default_global::<PluginKeymapRegistry>()
                .unregister_owner(owner);
            return 0;
        };
        let mut released = 0;
        for handle in owned.handles {
            released += usize::from(handle.dispose(cx));
        }
        let registry = cx.default_global::<PluginKeymapRegistry>();
        for (_, handle) in owned.keys {
            released += usize::from(registry.unregister(handle));
        }
        registry.unregister_owner(owner);
        if owned.private {
            chrome_slots::allow_private_windows(owner, false, cx);
        }
        released += owned.views.len();
        drop(owned.views);
        cx.refresh_windows();
        released
    }
}

fn answer(reply: Option<Responder>, outcome: Result<Value, String>) {
    if let Some(reply) = reply {
        match outcome {
            Ok(value) => reply.resolve(value),
            Err(message) => reply.reject(message),
        }
    }
}

fn bind_key(
    owner: &str,
    command: &str,
    keys: &str,
    when: Option<&str>,
    cx: &mut App,
) -> Result<KeymapHandle, String> {
    let mut binding =
        PluginBinding::new(owner, command, keys).map_err(|error| error.to_string())?;
    if !ardia_ui::keybindings::plugins::chord_starts_with_modifier(&binding.keys) {
        return Err("a plugin shortcut must start with Cmd, Ctrl, Alt or a function key".into());
    }
    if let Some(when) = when {
        binding = binding.when(when).map_err(|error| error.to_string())?;
    }
    cx.default_global::<PluginKeymapRegistry>()
        .register(binding)
        .map_err(|error| error.to_string())
}

pub type CommandFired = Arc<dyn Fn(&str, &str) + Send + Sync>;

pub fn install(
    cx: &mut App,
    sink: &ChannelSink,
    isolated_clipboard: bool,
    fired: CommandFired,
) -> Rc<RefCell<UiState>> {
    let state = Rc::new(RefCell::new(UiState::new(isolated_clipboard)));
    let mut ops = sink.connect();
    ardia_ui::keybindings::plugins::set_command_sink(
        Some(Rc::new(move |owner: &str, command: &str, _: &mut App| {
            fired(owner, command)
        })),
        cx,
    );
    let applier = Rc::clone(&state);
    cx.spawn(async move |cx| {
        while let Some(op) = ops.next().await {
            cx.update(|cx| applier.borrow_mut().apply(op, cx));
        }
    })
    .detach();
    state
}
