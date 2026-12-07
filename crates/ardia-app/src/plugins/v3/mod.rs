pub mod bridge;
pub mod bridge_resources;
pub mod bridge_shim;
pub mod capabilities;
pub mod contributions;
pub mod crx;
pub mod discovery;
pub mod env;
pub mod extensions;
pub mod extensions_round;
pub mod grants;
pub mod host;
pub mod inflight;
pub mod journal;
pub mod lane;
pub mod manager;
pub mod manifest;
pub mod pillars;
pub mod pillars_shared;
pub mod scripts;
pub mod staging;
pub mod style_shim;
pub mod themes;
pub mod ui;
pub mod url_match;
pub mod webkit_bridge;

#[cfg(test)]
mod attempt_tests;
#[cfg(test)]
mod bridge_tests;
#[cfg(test)]
mod cleanup_tests;
#[cfg(test)]
mod confine_tests;
#[cfg(test)]
mod defer_tests;
#[cfg(test)]
mod hardening_tests;
#[cfg(test)]
mod inflight_tests;
#[cfg(test)]
mod late_tests;
#[cfg(test)]
mod pillars_tests;
#[cfg(test)]
mod reply_tests;
#[cfg(test)]
mod review_live_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod rollback_tests;
#[cfg(test)]
mod settle_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod theme_bell_tests;

use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;

use futures::task::AtomicWaker;

pub use manager::{Manager, ManagerConfig};

use crate::coordinator::AppCoordinator;

pub struct ThemeBell {
    rung: AtomicBool,
    waker: AtomicWaker,
}

impl ThemeBell {
    pub const fn new() -> Self {
        Self {
            rung: AtomicBool::new(true),
            waker: AtomicWaker::new(),
        }
    }

    pub fn ring(&self) {
        self.rung.store(true, Ordering::Release);
        self.waker.wake();
    }

    pub async fn rung(&self) {
        std::future::poll_fn(|task| {
            self.waker.register(task.waker());
            if self.rung.swap(false, Ordering::AcqRel) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }
}

impl Default for ThemeBell {
    fn default() -> Self {
        Self::new()
    }
}

static THEME_BELL: ThemeBell = ThemeBell::new();

pub fn theme_stale() {
    THEME_BELL.ring();
}

pub fn watch_theme(
    cx: &mut gpui::App,
    bell: &'static ThemeBell,
    mut push: impl FnMut(&mut gpui::AsyncApp) -> ControlFlow<()> + 'static,
) {
    cx.spawn(async move |cx| {
        loop {
            bell.rung().await;
            if push(cx).is_break() {
                break;
            }
        }
    })
    .detach();
}

pub fn create(coordinator: &Arc<AppCoordinator>, data_dir: &Path, scratch: bool) -> Arc<Manager> {
    let home = super::folders::home_dir();
    let config_dir = super::folders::config_dir_for(data_dir, scratch, home.as_deref());
    Manager::new(
        ManagerConfig {
            data_dir: data_dir.to_path_buf(),
            config_dir,
            isolated: scratch || coordinator.config().background,
            persist_grants: true,
        },
        Arc::new(env::CoordinatorV3Env::new(Arc::downgrade(coordinator))),
        coordinator.plugin_ui.clone(),
    )
}

pub fn start_in_background(manager: &Arc<Manager>) {
    let manager = Arc::clone(manager);
    let spawned = crate::counted::thread_under(
        "ardia-plugins-v3-start",
        crate::counted::token(),
        move || manager.start(),
    );
    if spawned.is_err() {
        log::warn!(target: "ardia_app::plugins::v3", "couldn't start programmable plugins");
    }
}

pub fn window_opened() {
    theme_stale();
}

fn focused_palette(
    coordinator: &AppCoordinator,
    cx: &gpui::App,
) -> Option<(ardia_shell::ThemePalette, bool)> {
    let state = coordinator.store().snapshot();
    let window = host::browser::focused_window(&state, false)?;
    let look = ardia_ui::look::Look::new(&state, window.as_str(), cx.window_appearance());
    Some((ardia_ui::shell_widgets::shell_palette(&look.p), look.dark))
}

pub fn install_ui(cx: &mut gpui::App, coordinator: &Arc<AppCoordinator>) {
    let firing = Arc::downgrade(coordinator);
    let fired: ui::CommandFired = Arc::new(move |owner, command| {
        if let Some(manager) = firing.upgrade().and_then(|c| c.plugins_v3()) {
            manager.fire(owner, command);
        }
    });
    ui::install(
        cx,
        &coordinator.plugin_ui,
        coordinator.config().background || coordinator.config().scratch,
        fired,
    );
    let watched = Arc::downgrade(coordinator);
    let watch = coordinator.store().subscribe(
        ardia_state::Interest::Topics(
            ardia_state::Topics::SETTINGS
                | ardia_state::Topics::PROFILES
                | ardia_state::Topics::FOCUS,
        ),
        |_| theme_stale(),
    );
    watch_theme(cx, &THEME_BELL, move |cx| {
        let _watch = &watch;
        let Some(coordinator) = watched.upgrade() else {
            return ControlFlow::Break(());
        };
        if coordinator.is_shutting_down() {
            return ControlFlow::Break(());
        }
        let Some(manager) = coordinator.plugins_v3() else {
            return ControlFlow::Continue(());
        };
        if !manager.has_running() {
            return ControlFlow::Continue(());
        }
        if let Some((palette, dark)) = cx.update(|cx| focused_palette(&coordinator, cx)) {
            manager.set_theme(palette, dark);
        }
        ControlFlow::Continue(())
    });
}
