use std::{os::fd::RawFd, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FdInterest {
    pub readable: bool,
    pub writable: bool,
}

impl FdInterest {
    pub const READABLE: Self = Self {
        readable: true,
        writable: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HostWatch(pub u64);

#[derive(Clone, Copy)]
pub struct SharedWaylandDisplay(std::ptr::NonNull<std::ffi::c_void>);

impl SharedWaylandDisplay {
    #[allow(clippy::missing_safety_doc)]
    pub unsafe fn from_ptr(display: std::ptr::NonNull<std::ffi::c_void>) -> Self {
        Self(display)
    }

    #[cfg(feature = "wayland")]
    pub(crate) fn as_ptr(self) -> std::ptr::NonNull<std::ffi::c_void> {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaylandViewPlacement {
    pub bounds: [i32; 4],
    pub scale: f32,
    pub above: Option<u64>,
}

pub trait WaylandNativeView {
    fn place(&self, placement: WaylandViewPlacement) -> anyhow::Result<()>;
    fn hide(&self);
}

pub trait HostLoop {
    fn watch_fd(
        &self,
        fd: RawFd,
        interest: FdInterest,
        callback: Box<dyn FnMut()>,
    ) -> anyhow::Result<HostWatch>;

    fn unwatch(&self, watch: HostWatch);

    fn post_task(&self, delay: Duration, task: Box<dyn FnOnce()>);

    fn request_quit(&self);

    fn attach_wayland_view(
        &self,
        _parent: u64,
        _view: u64,
    ) -> anyhow::Result<Box<dyn WaylandNativeView>> {
        anyhow::bail!("the host cannot attach Wayland page views")
    }

    fn wayland_display(&self) -> Option<SharedWaylandDisplay> {
        None
    }

    fn set_display_dispatch(&self, callback: Option<Box<dyn FnMut()>>) -> anyhow::Result<()> {
        if callback.is_some() {
            anyhow::bail!("the host cannot dispatch a shared Wayland connection");
        }
        Ok(())
    }
}

pub const ATTACHED_NEEDS_X11: &str =
    "attached mode needs X11 until #5077 L5: set DISPLAY (XWayland works)";
