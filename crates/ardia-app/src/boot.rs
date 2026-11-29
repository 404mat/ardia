use std::ffi::OsString;
use std::sync::Arc;

use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::persistence::documents;
use ardia_state::persistence::session::{LoadOptions, SessionSource};
use ardia_state::{BrowserStore, DataDir};
use futures::channel::mpsc::unbounded;

use crate::cli::{self, CliOutcome, EngineChoice, LaunchConfig};
use crate::coordinator::{AppCoordinator, CoordinatorConfig};
use crate::policy::AppPolicy;
use crate::shell::{self, ShellMode};

pub fn run(args: impl IntoIterator<Item = OsString>) -> i32 {
    if cli::prewarm_only(&|name| std::env::var(name).ok()) {
        return 0;
    }
    crate::telemetry_events::mark_main();
    crate::logging::init();
    let config = match cli::parse(args, &|name| std::env::var(name).ok()) {
        CliOutcome::Run(config) => *config,
        CliOutcome::Exit { code, message } => {
            if code == 0 {
                println!("{}", message.trim_end());
            } else {
                eprintln!("{}", message.trim_end());
            }
            return code;
        }
    };
    match launch(config) {
        Ok(code) => code,
        Err(problem) => {
            log::error!("Ardia couldn't start: {problem:#}");
            1
        }
    }
}

fn prepare_environment(config: &LaunchConfig) {
    if config.background {
        unsafe { std::env::set_var(cli::BACKGROUND_ENV, "1") };
    }
    if let Some(framework) = &config.framework {
        unsafe { std::env::set_var(cli::FRAMEWORK_ENV, framework) };
    }
}

pub struct OwnerWrites {
    data_dir: std::path::PathBuf,
    mark_onboarding: bool,
}

impl OwnerWrites {
    pub fn run(self) {
        crate::ntp_extras::preload(&self.data_dir);
        if self.mark_onboarding {
            crate::onboarding_doc::mark_completed_for_existing_session(&self.data_dir);
        }
    }
}

pub fn open_store(config: &LaunchConfig) -> anyhow::Result<(Arc<BrowserStore>, bool, OwnerWrites)> {
    std::fs::create_dir_all(&config.data_dir)?;
    let dir = DataDir::new(&config.data_dir);
    let saved = documents::load_onboarding(&dir);
    let mut onboarding = config.onboarding && saved.as_ref().is_none_or(|doc| !doc.completed());
    let (store, report) = {
        let _span = ardia_profile::span(ardia_profile::Span::SessionRestore);
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let config_dir = crate::plugins::folders::config_dir_for(
            &config.data_dir,
            config.scratch,
            home.as_deref(),
        );
        BrowserStore::open(
            dir,
            LoadOptions {
                restore_session: crate::config_settings::launch_restore_session(&config_dir),
                ..LoadOptions::default()
            },
        )?
    };
    if let SessionSource::Backup { age_days, .. } = &report.source {
        RESTORED_BACKUP_DAYS.store(*age_days, std::sync::atomic::Ordering::Relaxed);
    }
    let mark_onboarding = saved.is_none() && report.source != SessionSource::Fresh;
    if mark_onboarding {
        onboarding = false;
    }
    log::info!(
        "session from {:?} ({} rows dropped{})",
        report.source,
        report.dropped_rows,
        report.problem.map(|p| format!(", {p}")).unwrap_or_default()
    );
    Ok((
        Arc::new(store),
        onboarding,
        OwnerWrites {
            data_dir: config.data_dir.clone(),
            mark_onboarding,
        },
    ))
}

static RESTORED_BACKUP_DAYS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);

fn note_session_counts(store: &Arc<BrowserStore>) {
    let days = RESTORED_BACKUP_DAYS.swap(-1, std::sync::atomic::Ordering::Relaxed);
    if days >= 0 {
        ardia_telemetry::counts::count("session_restored_from_backup");
        ardia_telemetry::counts::raise("session_restored_backup_days_max", days as u64);
    }
    let store = Arc::clone(store);
    let last = std::sync::atomic::AtomicU64::new(store.saves());
    ardia_telemetry::counts::register_source(move |_| {
        let now = store.saves();
        let before = last.swap(now, std::sync::atomic::Ordering::Relaxed);
        serde_json::Map::from_iter([(
            "session_saves".to_owned(),
            serde_json::json!(now.saturating_sub(before)),
        )])
    });
}

#[cfg(unix)]
fn start_ipc(
    config: &LaunchConfig,
    coordinator: &Arc<AppCoordinator>,
) -> Option<crate::ipc::socket::ControlServer> {
    if !config.ipc {
        return None;
    }
    match crate::ipc::socket::ControlServer::start(config.socket_path(), coordinator) {
        Ok(server) => Some(server),
        Err(problem) => {
            log::warn!("the control socket isn't available: {problem}");
            None
        }
    }
}

#[cfg(not(unix))]
fn start_ipc(_: &LaunchConfig, _: &Arc<AppCoordinator>) -> Option<()> {
    None
}

fn launch(config: LaunchConfig) -> anyhow::Result<i32> {
    let _instance = match crate::instance::claim(&config.data_dir)? {
        crate::instance::Claim::Ours(lock) => lock,
        crate::instance::Claim::Taken { pid } => {
            return Ok(crate::instance::hand_off(&config, pid));
        }
    };
    let adopts = crate::adopt::adopts(config.scratch, &|name| std::env::var(name).ok());
    let pending = match crate::adopt::prepare(&config.data_dir, adopts) {
        crate::adopt::Prepared::OtherAppRunning { pid } => {
            return Ok(crate::adopt::refuse_beside(pid, config.background));
        }
        crate::adopt::Prepared::Pending(pending) => Some(pending),
        crate::adopt::Prepared::BackupFailed(problem) => {
            return Ok(crate::adopt::refuse_without_backup(
                &problem,
                config.background,
            ));
        }
        _ => None,
    };
    prepare_environment(&config);
    crate::profiling::start(&config.data_dir);
    #[cfg(target_os = "macos")]
    if config.engine == EngineChoice::Auto {
        match chromium::load() {
            Ok(engine) => return chromium::run(config, engine, pending),
            Err(problem) => {
                log::warn!("Chromium isn't available, so the UI runs on the mock engine: {problem}")
            }
        }
    }
    let engine = standalone_engine(&config);
    run_standalone(config, engine, pending)
}

pub fn commit_adoption(
    pending: crate::adopt::Pending,
    data_dir: &std::path::Path,
) -> Result<(), String> {
    match pending.commit(&crate::sync_engine::store::durable::RealFs, data_dir) {
        Ok(adopted) => {
            ardia_telemetry::counts::add(crate::adopt::ADOPTIONS, 1);
            if adopted.recopied {
                ardia_telemetry::counts::add(crate::adopt::RECOPIES, 1);
            }
            log::info!(
                "kept {} React Native documents in {}{}",
                adopted.files,
                adopted.backup.display(),
                if adopted.recopied {
                    " (copied again once this app owned the folder)"
                } else {
                    ""
                }
            );
            Ok(())
        }
        Err(problem) => Err(problem.to_string()),
    }
}

fn standalone_engine(config: &LaunchConfig) -> Arc<dyn BrowserEngine> {
    if config.engine == EngineChoice::Auto {
        #[cfg(target_os = "linux")]
        match unsafe { ardia_engine::linux::load() } {
            Ok(engine) => return Arc::new(engine),
            Err(problem) => log::warn!("the Linux engine isn't available: {problem}"),
        }
        #[cfg(target_os = "windows")]
        match windows_engine() {
            Ok(engine) => return Arc::new(engine),
            Err(problem) => log::warn!("the Windows engine isn't available: {problem}"),
        }
    }
    Arc::new(MockBrowserEngine::started())
}

#[cfg(target_os = "windows")]
fn windows_engine() -> ardia_engine::EngineResult<ardia_engine::windows::WindowsEngine> {
    use ardia_engine::EngineError;
    use ardia_engine::loader::{EngineLibrary, LoaderEnvironment, Platform, describe_attempts};
    let library = unsafe {
        EngineLibrary::find(
            Platform::Windows,
            &LoaderEnvironment::current(Platform::Windows),
        )
    }
    .map_err(|attempts| EngineError::NotLoaded(describe_attempts(&attempts)))?;
    let entry = library
        .api_entry()
        .ok_or_else(|| EngineError::NotLoaded("the engine has no ardia_engine_api".into()))?;
    unsafe { ardia_engine::windows::from_api(entry()) }
}

fn run_standalone(
    config: LaunchConfig,
    engine: Arc<dyn BrowserEngine>,
    pending: Option<crate::adopt::Pending>,
) -> anyhow::Result<i32> {
    #[cfg(target_os = "macos")]
    if config.background {
        ardia_engine::macos::platform::install_background_guard()?;
    }
    if !engine.is_started()
        && let Err(problem) = engine.run_with_args(&config.launch_options().to_args())
    {
        if let Some(pending) = pending {
            pending.abandon();
        }
        return Err(problem.into());
    }
    if let Some(pending) = pending
        && let Err(problem) = commit_adoption(pending, &config.data_dir)
    {
        return Ok(crate::adopt::refuse_without_backup(
            &problem,
            config.background,
        ));
    }
    crate::telemetry_events::mark_engine_started();
    let (store, onboarding, owner_writes) = open_store(&config)?;
    owner_writes.run();
    crate::telemetry::start(&config.data_dir, config.scratch);
    let _usage = crate::telemetry::watch_store(&store);
    let _snapshot = crate::telemetry_snapshot::start(&store, &config.data_dir);
    note_session_counts(&store);
    let coordinator = AppCoordinator::new(
        store,
        engine.clone(),
        CoordinatorConfig {
            hosts_native_windows: false,
            background: config.background,
            onboarding,
            data_dir: Some(config.data_dir.clone()),
            scratch: config.scratch,
            favicon_dir: Some(config.data_dir.join("Favicons")),
            delays_new_tab_pages: true,
            ..CoordinatorConfig::default()
        },
    );
    engine.set_policy(Arc::new(AppPolicy::new(coordinator.weak(), Vec::new())));
    crate::telemetry::started(&coordinator);
    ardia_telemetry::counts::add("launch_command_line_links", config.open_urls.len() as u64);
    coordinator.queue_urls(config.open_urls.clone());
    coordinator.start_plugins(&config.data_dir, config.scratch);
    let control = start_ipc(&config, &coordinator);
    let (sender, wakes) = unbounded();
    coordinator.set_waker(move || {
        let _ = sender.unbounded_send(());
    });
    let app = gpui_platform::application();
    {
        let coordinator = coordinator.clone();
        app.on_reopen(move |_| coordinator.reopen());
    }
    {
        let coordinator = coordinator.clone();
        app.on_open_urls(move |urls| {
            crate::link_sources::remember(&urls, &crate::link_sources::current_sender());
            coordinator.queue_urls(urls)
        });
    }
    let shell_coordinator = coordinator.clone();
    app.run(move |cx| shell::install(cx, shell_coordinator, wakes, ShellMode::Standalone));
    coordinator.begin_shutdown();
    crate::telemetry::quit();
    crate::profiling::stop();
    coordinator.flush();
    drop(control);
    Ok(0)
}

#[cfg(target_os = "macos")]
mod main_queue {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[repr(C)]
    pub struct DispatchQueue {
        _opaque: [u8; 0],
    }

    unsafe extern "C" {
        static _dispatch_main_q: DispatchQueue;
        fn dispatch_async_f(
            queue: *const DispatchQueue,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    static SCHEDULED: AtomicBool = AtomicBool::new(false);

    pub fn schedule(work: extern "C" fn(*mut c_void)) {
        if !SCHEDULED.swap(true, Ordering::AcqRel) {
            unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), work) };
        }
    }

    pub fn ran() {
        SCHEDULED.store(false, Ordering::Release);
    }
}

#[cfg(target_os = "macos")]
mod chromium {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use ardia_engine::macos::menu::MenuContext;
    use ardia_engine::macos::{MacEngine, install_hosted_window_hooks, platform};
    use ardia_engine::{BrowserEngine, EngineResult};
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};

    use super::{main_queue, open_store, start_ipc};
    use crate::cli::LaunchConfig;
    use crate::coordinator::{AppCoordinator, CoordinatorConfig};
    use crate::hosted_input::GpuiInputRoutes;
    use crate::menu_bridge::native;
    use crate::policy::{AppPolicy, reserved_chords};
    use crate::shell::{self, ShellMode};

    type Owned = Box<dyn FnOnce() -> Option<Vec<Box<dyn std::any::Any>>>>;

    struct Boot {
        coordinator: Arc<AppCoordinator>,
        wakes: Option<UnboundedReceiver<()>>,
        app: Option<gpui::ApplicationHandle>,
        booted: Arc<AtomicBool>,
        updates: (bool, bool),
        once_owned: Option<Owned>,
        kept: Vec<Box<dyn std::any::Any>>,
    }

    thread_local! {
        static BOOT: RefCell<Option<Boot>> = const { RefCell::new(None) };
    }

    impl Boot {
        fn tick(&mut self) {
            if self.app.is_some() {
                return;
            }
            let started = self
                .coordinator
                .engine()
                .is_some_and(|engine| engine.is_started());
            if !started {
                self.coordinator.pump();
                return;
            }
            crate::telemetry_events::mark_engine_started();
            let Some(wakes) = self.wakes.take() else {
                return;
            };
            if let Some(owned) = self.once_owned.take() {
                match owned() {
                    Some(kept) => self.kept = kept,
                    None => return,
                }
            }
            self.booted.store(true, Ordering::Release);
            let coordinator = self.coordinator.clone();
            let app = gpui_platform::attached_macos_application()
                .run_embedded(move |cx| shell::install(cx, coordinator, wakes, ShellMode::Hosted));
            self.app = Some(app);
            crate::updater::with(self.updates.0, self.updates.1, |_| ());
        }
    }

    extern "C" fn boot_tick(_: *mut c_void) {
        main_queue::ran();
        let ran = BOOT.with(|slot| match slot.try_borrow_mut() {
            Ok(mut slot) => {
                if let Some(boot) = slot.as_mut() {
                    boot.tick();
                }
                true
            }
            Err(_) => false,
        });
        if !ran {
            main_queue::schedule(boot_tick);
        }
    }

    pub fn load() -> EngineResult<Arc<MacEngine>> {
        unsafe { MacEngine::load() }.map(Arc::new)
    }

    pub fn run(
        config: LaunchConfig,
        engine: Arc<MacEngine>,
        pending: Option<crate::adopt::Pending>,
    ) -> anyhow::Result<i32> {
        log::info!("Chromium from {}", engine.framework_path().display());
        crate::symbols::register_icon_symbols();
        ardia_ui::primitives::haptics::install_performer(crate::profile_sync::haptic_alignment);
        crate::window_frames::use_defaults_dir(config.scratch.then_some(config.data_dir.as_path()));
        let hooks = install_hosted_window_hooks(GpuiInputRoutes)?;
        platform::install_app_events(true, true)?;
        let (store, onboarding, owner_writes) = open_store(&config)?;
        store.hold_saves();
        crate::adopt::wait_for_test_gate(&config);
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let coordinator = AppCoordinator::new(
            store,
            shared,
            CoordinatorConfig {
                hosts_native_windows: true,
                background: config.background,
                onboarding,
                data_dir: Some(config.data_dir.clone()),
                scratch: config.scratch,
                favicon_dir: Some(config.data_dir.join("Favicons")),
                delays_new_tab_pages: true,
                ..CoordinatorConfig::default()
            },
        );
        let reserved = reserved_chords(&native::menu_bar(&MenuContext::default()));
        engine.set_policy(Arc::new(AppPolicy::new(coordinator.weak(), reserved)));
        ardia_telemetry::counts::add("launch_command_line_links", config.open_urls.len() as u64);
        coordinator.queue_urls(config.open_urls.clone());
        let pending = std::rc::Rc::new(RefCell::new(pending));
        let refused = std::rc::Rc::new(std::cell::Cell::new(false));
        let once_owned: Owned = {
            let coordinator = coordinator.clone();
            let config = config.clone();
            let pending = pending.clone();
            let refused = refused.clone();
            let engine = engine.clone();
            Box::new(move || {
                if let Some(adoption) = pending.borrow_mut().take()
                    && let Err(problem) = super::commit_adoption(adoption, &config.data_dir)
                {
                    refused.set(true);
                    crate::adopt::refuse_without_backup(&problem, config.background);
                    if let Err(problem) = engine.quit() {
                        log::error!("the engine didn't quit after the backup failed: {problem}");
                    }
                    return None;
                }
                let store = coordinator.store().clone();
                crate::telemetry::start(&config.data_dir, config.scratch);
                let mut kept: Vec<Box<dyn std::any::Any>> = vec![
                    Box::new(crate::telemetry::watch_store(&store)),
                    Box::new(crate::telemetry_snapshot::start(&store, &config.data_dir)),
                ];
                super::note_session_counts(&store);
                crate::telemetry::started(&coordinator);
                owner_writes.run();
                store.release_saves();
                coordinator.start_plugins(&config.data_dir, config.scratch);
                kept.push(Box::new(start_ipc(&config, &coordinator)));
                Some(kept)
            })
        };
        let (sender, wakes) = unbounded();
        let booted = Arc::new(AtomicBool::new(false));
        let booted_flag = booted.clone();
        BOOT.with_borrow_mut(|slot| {
            *slot = Some(Boot {
                coordinator: coordinator.clone(),
                wakes: Some(wakes),
                app: None,
                booted: booted.clone(),
                updates: (config.scratch, config.background),
                once_owned: Some(once_owned),
                kept: Vec::new(),
            })
        });
        coordinator.set_waker(move || {
            let _ = sender.unbounded_send(());
            if !booted.load(Ordering::Acquire) {
                main_queue::schedule(boot_tick);
            }
        });
        let exit = engine.launch(&config.launch_options());
        if !booted_flag.load(Ordering::Acquire) {
            if let Some(adoption) = pending.borrow_mut().take() {
                adoption.abandon();
            }
            if refused.get() {
                log::warn!(
                    "quitting without writing anything: the backup of the React Native documents failed"
                );
            } else {
                log::warn!(
                    "the engine never started (it handed the launch to the app that holds the profile, or failed); quitting without writing anything"
                );
                ardia_telemetry::counts::add(crate::adopt::BESIDE_REFUSALS, 1);
            }
            if !coordinator
                .store()
                .abandon_unsaved(std::time::Duration::from_secs(5))
            {
                log::warn!("a session write was still running after 5 s");
            }
            let boot = BOOT.with_borrow_mut(Option::take);
            drop(boot);
            drop(hooks);
            if refused.get() {
                return Ok(4);
            }
            return Ok(exit.unwrap_or(0));
        }
        coordinator.begin_shutdown();
        crate::telemetry::quit();
        crate::profiling::stop();
        if !coordinator.flush() {
            log::warn!("the session didn't finish saving before Chromium exited");
        }
        let boot = BOOT.with_borrow_mut(Option::take);
        drop(boot);
        drop(hooks);
        Ok(exit?)
    }
}
