use std::{
    cell::RefCell,
    ffi::c_void,
    ops::RangeInclusive,
    ptr::NonNull,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use calloop::LoopHandle;
use gpui::GraphicalEnvironment;
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    globals::{Global, GlobalList},
    protocol::{wl_callback, wl_registry},
};

use crate::linux::LinuxCommon;

use super::client::{WaylandClientStatePtr, WaylandConnection};

#[derive(Clone, Default)]
pub(super) struct SharedGlobals(Arc<Mutex<Vec<Global>>>);

impl SharedGlobals {
    pub(super) fn update(&self, event: &wl_registry::Event) {
        let mut globals = self.0.lock().unwrap();
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => {
                globals.push(Global {
                    name: *name,
                    interface: interface.clone(),
                    version: *version,
                });
            }
            wl_registry::Event::GlobalRemove { name } => {
                globals.retain(|global| global.name != *name);
            }
            _ => {}
        }
    }
}

pub(super) enum WaylandRegistry {
    Owned(GlobalList),
    Shared {
        registry: wl_registry::WlRegistry,
        globals: SharedGlobals,
    },
}

impl WaylandRegistry {
    pub(super) fn list(&self) -> Vec<Global> {
        match self {
            Self::Owned(globals) => globals.contents().clone_list(),
            Self::Shared { globals, .. } => globals.0.lock().unwrap().clone(),
        }
    }

    pub(super) fn registry(&self) -> &wl_registry::WlRegistry {
        match self {
            Self::Owned(globals) => globals.registry(),
            Self::Shared { registry, .. } => registry,
        }
    }

    pub(super) fn bind<I, State, U>(
        &self,
        qh: &QueueHandle<State>,
        versions: RangeInclusive<u32>,
        data: U,
    ) -> anyhow::Result<I>
    where
        I: Proxy + 'static,
        State: Dispatch<I, U> + 'static,
        U: Send + Sync + 'static,
    {
        let interface = I::interface();
        anyhow::ensure!(
            *versions.end() <= interface.version,
            "unsupported client protocol version"
        );
        let global = self
            .list()
            .into_iter()
            .find(|global| global.interface == interface.name)
            .ok_or_else(|| anyhow::anyhow!("{} is unavailable", interface.name))?;
        anyhow::ensure!(
            global.version >= *versions.start(),
            "{} is too old",
            interface.name
        );
        Ok(self
            .registry()
            .bind(global.name, global.version.min(*versions.end()), qh, data))
    }
}

#[derive(Clone, Default)]
struct SyncDone(Arc<AtomicBool>);

impl SyncDone {
    fn take(&self) -> bool {
        self.0.swap(false, Ordering::AcqRel)
    }
}

impl Dispatch<wl_callback::WlCallback, SyncDone> for WaylandClientStatePtr {
    fn event(
        _: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        done: &SyncDone,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            done.0.store(true, Ordering::Release);
        }
    }
}

pub(crate) struct SharedWaylandConnection {
    conn: Connection,
    queue: Option<EventQueue<WaylandClientStatePtr>>,
    pointer: WaylandClientStatePtr,
    registry: Option<WaylandRegistry>,
    done: SyncDone,
    initializing: Option<WaylandConnection>,
    ready: bool,
}

impl SharedWaylandConnection {
    pub(crate) unsafe fn new(display: NonNull<c_void>) -> anyhow::Result<Self> {
        let backend = unsafe {
            wayland_backend::client::Backend::from_foreign_display(display.as_ptr().cast())
        };
        let conn = Connection::from_backend(backend);
        let queue = conn.new_event_queue();
        let globals = SharedGlobals::default();
        let registry = conn
            .display()
            .get_registry(&queue.handle(), globals.clone());
        let done = SyncDone::default();
        conn.display().sync(&queue.handle(), done.clone());
        conn.flush()?;
        Ok(Self {
            conn,
            queue: Some(queue),
            pointer: WaylandClientStatePtr::empty(),
            registry: Some(WaylandRegistry::Shared { registry, globals }),
            done,
            initializing: None,
            ready: false,
        })
    }

    pub(crate) fn dispatch(
        &mut self,
        handle: LoopHandle<'static, ()>,
        common: Rc<RefCell<LinuxCommon>>,
        environment: &GraphicalEnvironment,
        host: Rc<dyn crate::linux::HostLoop>,
    ) -> anyhow::Result<Option<WaylandConnection>> {
        self.queue
            .as_mut()
            .unwrap()
            .dispatch_pending(&mut self.pointer)?;
        let mut initialized = None;
        if self.done.take() {
            if let Some(registry) = self.registry.take() {
                let (client, queue) = WaylandConnection::from_registry(
                    handle,
                    common,
                    environment,
                    None,
                    self.conn.clone(),
                    registry,
                    self.queue.take().unwrap(),
                    true,
                    Some(host),
                )?;
                self.pointer = client.pointer();
                self.conn.display().sync(&queue.handle(), self.done.clone());
                self.queue = Some(queue);
                self.initializing = Some(client);
            } else if !self.ready {
                self.ready = true;
                initialized = self.initializing.take();
            }
        }
        self.conn.flush()?;
        Ok(initialized)
    }
}
