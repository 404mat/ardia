pub mod bridge;
pub mod bridge_resources;
pub mod bridge_shim;
pub mod capabilities;
pub mod contributions;
pub mod crash_guard;
pub mod crx;
pub mod discovery;
pub mod env;
pub mod extensions;
pub mod extensions_round;
pub mod grants;
pub mod host;
pub mod hot_reload;
pub mod inflight;
pub mod inspector;
pub mod journal;
pub mod lane;
pub mod manager;
pub mod manifest;
pub mod pillars;
pub mod pillars_shared;
pub mod safe_mode;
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
mod zen_tests;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use manager::{Manager, ManagerConfig};

use crate::coordinator::AppCoordinator;

pub const THEME_CHECK: Duration = Duration::from_millis(250);

static THEME_STALE: AtomicBool = AtomicBool::new(true);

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

pub fn launch_safe_mode(
    coordinator: &Arc<AppCoordinator>,
    manager: &Arc<Manager>,
    data_dir: &Path,
) -> Option<safe_mode::SafeModeReason> {
    let config = coordinator.config();
    let started_ms = ardia_shell::diagnostics::now_ms();
    let reason = safe_mode::decide_at_launch(
        data_dir,
        config.safe_mode,
        config.background,
        manager.any_enabled(),
        started_ms,
    );
    let marker = crash_guard::path(data_dir);
    let healthy = crate::counted::schedule_under(
        "ardia-plugins-v3-crash-guard",
        crash_guard::HEALTHY_AFTER,
        move || {
            crash_guard::mark_healthy(&marker, started_ms);
        },
    );
    if !healthy {
        log::warn!(target: "ardia_app::plugins::v3", "couldn't arm the crash guard's healthy mark");
    }
    reason
}

pub fn start_in_background(manager: &Arc<Manager>, safe_mode: Option<safe_mode::SafeModeReason>) {
    let manager = Arc::clone(manager);
    let spawned = crate::counted::thread_under(
        "ardia-plugins-v3-start",
        crate::counted::token(),
        move || {
            if let Some(reason) = safe_mode {
                manager.enter_safe_mode(reason);
            }
            manager.start()
        },
    );
    if spawned.is_err() {
        log::warn!(target: "ardia_app::plugins::v3", "couldn't start programmable plugins");
    }
}

pub fn window_opened() {
    THEME_STALE.store(true, Ordering::Release);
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
    ardia_ui::plugins::inspector::install_source(
        std::rc::Rc::new(inspector::ManagerSource::new(Arc::downgrade(coordinator))),
        cx,
    );
    let latching = Arc::downgrade(coordinator);
    ardia_ui::chrome_slots::observe_safe_mode(
        std::rc::Rc::new(move |on: bool, _: &mut gpui::App| {
            let Some(manager) = latching.upgrade().and_then(|c| c.plugins_v3()) else {
                return;
            };
            let spawned = crate::counted::thread_under(
                "ardia-plugins-v3-safe-mode",
                crate::counted::token(),
                move || {
                    if on {
                        manager.enter_safe_mode(safe_mode::SafeModeReason::Chord);
                    } else if let Err(problem) = manager.exit_safe_mode() {
                        log::warn!(target: "ardia_app::plugins::v3", "plugins didn't all resume: {problem}");
                    }
                },
            );
            if spawned.is_err() {
                log::warn!(target: "ardia_app::plugins::v3", "couldn't change Safe Mode");
            }
        }),
        cx,
    );
    let watched = Arc::downgrade(coordinator);
    let watch = coordinator.store().subscribe(
        ardia_state::Interest::Topics(
            ardia_state::Topics::SETTINGS
                | ardia_state::Topics::PROFILES
                | ardia_state::Topics::FOCUS,
        ),
        |_| THEME_STALE.store(true, Ordering::Release),
    );
    cx.spawn(async move |cx| {
        let _watch = watch;
        let mut appearance = None;
        loop {
            cx.background_executor().timer(THEME_CHECK).await;
            let Some(coordinator) = watched.upgrade() else {
                break;
            };
            if coordinator.is_shutting_down() {
                break;
            }
            let Some(manager) = coordinator.plugins_v3() else {
                continue;
            };
            if !manager.has_running() {
                continue;
            }
            let now = cx.update(|cx| cx.window_appearance());
            let changed = appearance.replace(now) != Some(now);
            if !(changed || THEME_STALE.swap(false, Ordering::AcqRel)) {
                continue;
            }
            if let Some((palette, dark)) = cx.update(|cx| focused_palette(&coordinator, cx)) {
                manager.set_theme(palette, dark);
            }
        }
    })
    .detach();
}
