use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex};

pub const TIMEOUT: Duration = Duration::from_secs(90);
pub const INSTALL_HOLD: Duration = Duration::from_secs(15);
pub const UNREGISTER_DEADLINE: Duration = Duration::from_secs(10);
pub const LAST_RUN_KEY: &str = "ACUpdatePrewarm";
pub const DISABLE_ENV: &str = "ARDIA_DISABLE_UPDATE_PREWARM";
pub const LAUNCH_SERVICES_TOOL: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

pub const STATUS_STARTED: i64 = -1;
pub const STATUS_SPAWN_FAILED: i64 = -2;
pub const STATUS_REJECTED: i64 = -3;
pub const STATUS_STOPPED: i64 = 9;

const SCAN_DEPTH: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrewarmRecord {
    pub status: i64,
    pub at_ms: i64,
    pub ms: i64,
}

impl PrewarmRecord {
    pub fn label(self) -> &'static str {
        if self.status == 0 { "done" } else { "failed" }
    }
}

pub fn cache_name(bundle_id: &str) -> String {
    if bundle_id.ends_with(".app") || bundle_id.ends_with(".APP") {
        format!("{bundle_id}.sparkle")
    } else {
        bundle_id.to_owned()
    }
}

pub fn is_plain_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.file_type().is_dir() && !meta.file_type().is_symlink())
}

pub fn installation_root(bundle_id: &str, caches: &Path) -> Option<PathBuf> {
    if bundle_id.is_empty() || bundle_id.contains('/') || bundle_id == "." || bundle_id == ".." {
        return None;
    }
    let mut folder = std::fs::canonicalize(caches).ok()?;
    for component in [
        cache_name(bundle_id),
        "org.sparkle-project.Sparkle".to_owned(),
        "Installation".to_owned(),
    ] {
        folder.push(component);
        if !is_plain_dir(&folder) {
            return None;
        }
    }
    Some(folder)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedApp {
    pub bundle: PathBuf,
    pub executable: PathBuf,
    pub modified: SystemTime,
}

pub fn staged_app_in(version: &str, bundle_id: &str, caches: &Path) -> Option<StagedApp> {
    if version.is_empty() {
        return None;
    }
    let root = installation_root(bundle_id, caches)?;
    let mut found = Vec::new();
    collect_apps(&root, SCAN_DEPTH, bundle_id, version, &mut found);
    found.into_iter().max_by_key(|app| app.modified)
}

fn collect_apps(
    folder: &Path,
    depth: usize,
    bundle_id: &str,
    version: &str,
    out: &mut Vec<StagedApp>,
) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_str().is_some_and(|text| text.starts_with('.')) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() || kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "app") {
            if let Some(staged) = read_staged_app(&path, bundle_id, version) {
                out.push(staged);
            }
            continue;
        }
        if depth > 1 {
            collect_apps(&path, depth - 1, bundle_id, version, out);
        }
    }
}

fn read_staged_app(bundle: &Path, bundle_id: &str, version: &str) -> Option<StagedApp> {
    let info = platform::read_bundle_info(bundle)?;
    if info.bundle_id != bundle_id || info.version != version {
        return None;
    }
    if info.executable.is_empty()
        || info.executable.contains('/')
        || info.executable == "."
        || info.executable == ".."
    {
        return None;
    }
    let executable = bundle.join("Contents").join("MacOS").join(&info.executable);
    let modified = std::fs::symlink_metadata(bundle)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .unwrap_or(UNIX_EPOCH);
    let staged = StagedApp {
        bundle: bundle.to_path_buf(),
        executable,
        modified,
    };
    bundle_layout_is_plain(&staged).then_some(staged)
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.file_type().is_file()
            && !meta.file_type().is_symlink()
            && meta.permissions().mode() & 0o111 != 0
    })
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

pub fn sanitized_env<I>(vars: I) -> Vec<(std::ffi::OsString, std::ffi::OsString)>
where
    I: IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
{
    let mut env: Vec<(std::ffi::OsString, std::ffi::OsString)> = vars
        .into_iter()
        .filter(|(key, _)| {
            !key.to_string_lossy().starts_with("DYLD_")
                && key.to_string_lossy() != crate::cli::PREWARM_ENV
        })
        .collect();
    env.push((crate::cli::PREWARM_ENV.into(), "1".into()));
    env
}

pub fn unregister_bundle(bundle: &Path, tool: &Path, deadline: Duration) -> bool {
    let mut child = match Command::new(tool)
        .arg("-u")
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(problem) => {
            log::warn!(
                "[updater] couldn't unregister {} from Launch Services: {problem}",
                bundle.display()
            );
            return false;
        }
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return true;
                }
                log::warn!(
                    "[updater] lsregister failed to unregister {} ({status})",
                    bundle.display()
                );
                return false;
            }
            Ok(None) => {
                if start.elapsed() >= deadline {
                    log::warn!(
                        "[updater] lsregister didn't unregister {} within {} s; stopping it",
                        bundle.display(),
                        deadline.as_secs()
                    );
                    terminate_child(&mut child);
                    return false;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                terminate_child(&mut child);
                return false;
            }
        }
    }
}

fn terminate_child(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        unsafe {
            libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
        }
        let grace = Instant::now();
        while grace.elapsed() < Duration::from_secs(1) {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallOutcome {
    Proceed,
    Reject,
}

type InstallCallback = Box<dyn FnOnce(InstallOutcome) + Send>;

struct PendingSlot {
    cancelled: AtomicBool,
    callback: Mutex<Option<InstallCallback>>,
}

impl PendingSlot {
    fn new(callback: InstallCallback) -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            callback: Mutex::new(Some(callback)),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn is_waiting(&self) -> bool {
        !self.is_cancelled() && self.callback.lock().is_some()
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let dropped = self.callback.lock().take();
        drop(dropped);
    }

    fn take_for_reject(&self) -> Option<InstallCallback> {
        if self.is_cancelled() {
            return None;
        }
        self.callback.lock().take()
    }

    fn fire(&self, outcome: InstallOutcome) {
        if self.is_cancelled() {
            return;
        }
        let Some(run) = self.callback.lock().take() else {
            return;
        };
        if self.is_cancelled() {
            return;
        }
        run(outcome);
    }
}

#[derive(Clone, Default)]
pub struct InstallHold(Option<Arc<PendingSlot>>);

impl InstallHold {
    pub fn cancel(&self) {
        if let Some(slot) = &self.0 {
            slot.cancel();
        }
    }
}

#[derive(Clone, Default)]
pub struct PendingInstall(Arc<Mutex<Option<InstallHold>>>);

impl PendingInstall {
    pub fn replace(&self, next: Option<InstallHold>) {
        let previous = std::mem::replace(&mut *self.0.lock(), next);
        if let Some(previous) = previous {
            previous.cancel();
        }
    }

    pub fn clear(&self) {
        self.replace(None);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct StagedCopy {
    version: String,
    bundle: PathBuf,
    executable: PathBuf,
    modified: SystemTime,
    executable_modified: SystemTime,
}

impl StagedCopy {
    fn of(version: &str, staged: &StagedApp) -> Self {
        let executable_modified = std::fs::symlink_metadata(&staged.executable)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .unwrap_or(UNIX_EPOCH);
        Self {
            version: version.to_owned(),
            bundle: staged.bundle.clone(),
            executable: staged.executable.clone(),
            modified: staged.modified,
            executable_modified,
        }
    }
}

#[cfg(all(target_os = "macos", not(test)))]
fn schedule_later(
    token: crate::counted::Token,
    delay: Duration,
    job: impl FnOnce() + Send + 'static,
) {
    crate::counted::main_queue::later_under(token, delay, job);
}

#[cfg(any(not(target_os = "macos"), test))]
fn schedule_later(
    token: crate::counted::Token,
    delay: Duration,
    job: impl FnOnce() + Send + 'static,
) {
    let _ = crate::counted::schedule_under("update-prewarm", delay, move || {
        ardia_telemetry::counts::counting_under(token, job);
    });
}

fn kill_process_tree(child: &mut Child) {
    #[cfg(unix)]
    unsafe {
        libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
    }
    let _ = child.kill();
}

struct AttemptInner {
    settled: bool,
    stop_requested: bool,
    child: Option<Child>,
}

struct Attempt {
    version: String,
    began: Instant,
    inner: Mutex<AttemptInner>,
    wake: Condvar,
}

impl Attempt {
    fn new(version: String) -> Arc<Self> {
        platform::save_last_run(&version, STATUS_STARTED, 0);
        Arc::new(Self {
            version,
            began: Instant::now(),
            inner: Mutex::new(AttemptInner {
                settled: false,
                stop_requested: false,
                child: None,
            }),
            wake: Condvar::new(),
        })
    }

    fn is_stopped(&self) -> bool {
        self.inner.lock().stop_requested
    }

    fn spawn(&self, cmd: &mut Command) -> std::io::Result<bool> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut inner = self.inner.lock();
        if inner.stop_requested {
            return Ok(false);
        }
        inner.child = Some(cmd.spawn()?);
        Ok(true)
    }

    fn request_stop(&self) {
        let mut inner = self.inner.lock();
        inner.stop_requested = true;
        if let Some(child) = inner.child.as_mut() {
            kill_process_tree(child);
        }
        self.settle_locked(&mut inner, STATUS_STOPPED);
        self.wake.notify_all();
    }

    fn record(&self, status: i64) {
        let mut inner = self.inner.lock();
        self.settle_locked(&mut inner, status);
    }

    fn settle_locked(&self, inner: &mut AttemptInner, status: i64) {
        if inner.settled {
            return;
        }
        inner.settled = true;
        let ms = self.began.elapsed().as_millis() as i64;
        platform::save_last_run(&self.version, status, ms);
        log::info!(
            "[updater] prewarmed update {} in {ms} ms (status {status})",
            self.version
        );
    }
}

struct State {
    started: BTreeSet<StagedCopy>,
    running: Option<StagedCopy>,
    completed: Option<StagedCopy>,
    generation: u64,
    attempt: Option<Arc<Attempt>>,
    after_run: Vec<Arc<PendingSlot>>,
}

pub struct Prewarmer {
    state: Mutex<State>,
}

static PREWARMER: Prewarmer = Prewarmer::new();

fn disabled() -> bool {
    std::env::var(DISABLE_ENV).is_ok_and(|val| val == "1")
}

pub fn start(version: &str) {
    PREWARMER.start(version);
}

pub fn warm(version: &str) {
    PREWARMER.warm(version);
}

pub fn before_install(
    version: &str,
    install: impl FnOnce(InstallOutcome) + Send + 'static,
) -> InstallHold {
    PREWARMER.warm(version);
    PREWARMER.park_install(version, INSTALL_HOLD, install)
}

pub fn reject() {
    PREWARMER.reject();
}

pub fn stop() {
    PREWARMER.stop();
}

impl Prewarmer {
    const fn new() -> Self {
        Self {
            state: parking_lot::const_mutex(State {
                started: BTreeSet::new(),
                running: None,
                completed: None,
                generation: 0,
                attempt: None,
                after_run: Vec::new(),
            }),
        }
    }

    fn start(&'static self, version: &str) {
        if version.is_empty() || disabled() {
            return;
        }
        let Some(staged) = platform::staged_app(version) else {
            return;
        };
        let copy = StagedCopy::of(version, &staged);
        let fresh = self.state.lock().started.insert(copy.clone());
        if !fresh {
            return;
        }
        self.warm_staged(staged, copy, platform::signed_like_this_app, TIMEOUT, true);
    }

    fn warm(&'static self, version: &str) {
        if version.is_empty() || disabled() {
            return;
        }
        let Some(staged) = platform::staged_app(version) else {
            return;
        };
        let copy = StagedCopy::of(version, &staged);
        self.warm_staged(staged, copy, platform::signed_like_this_app, TIMEOUT, true);
    }

    fn warm_staged(
        &'static self,
        staged: StagedApp,
        copy: StagedCopy,
        verify: fn(&Path) -> bool,
        timeout: Duration,
        unregister: bool,
    ) -> bool {
        {
            let state = self.state.lock();
            if state.running.as_ref() == Some(&copy) || state.completed.as_ref() == Some(&copy) {
                return false;
            }
        }
        self.reject();
        self.launch(staged, copy, verify, timeout, unregister);
        true
    }

    fn park_install(
        &'static self,
        version: &str,
        hold: Duration,
        install: impl FnOnce(InstallOutcome) + Send + 'static,
    ) -> InstallHold {
        let (slot, generation) = {
            let mut state = self.state.lock();
            if version.is_empty()
                || state
                    .running
                    .as_ref()
                    .is_none_or(|copy| copy.version != version)
            {
                drop(state);
                install(InstallOutcome::Proceed);
                return InstallHold::default();
            }
            let slot = Arc::new(PendingSlot::new(Box::new(install)));
            state.after_run.push(Arc::clone(&slot));
            (slot, state.generation)
        };
        let timeout_slot = Arc::clone(&slot);
        schedule_later(crate::counted::token(), hold, move || {
            if timeout_slot.is_waiting() {
                self.abandon(generation);
            }
            timeout_slot.fire(InstallOutcome::Proceed);
        });
        InstallHold(Some(slot))
    }

    fn abandon(&self, generation: u64) {
        let (attempt, waiting) = {
            let mut state = self.state.lock();
            if state.generation != generation || state.running.is_none() {
                return;
            }
            log::warn!(
                "[updater] update prewarm didn't finish within {} s of install; stopping it",
                INSTALL_HOLD.as_secs()
            );
            state.running = None;
            state.generation = state.generation.wrapping_add(1);
            (state.attempt.take(), std::mem::take(&mut state.after_run))
        };
        if let Some(attempt) = attempt {
            attempt.request_stop();
        }
        for slot in waiting {
            slot.fire(InstallOutcome::Proceed);
        }
    }

    fn reject(&'static self) {
        let (attempt, rejected) = {
            let mut state = self.state.lock();
            state.running = None;
            state.completed = None;
            state.generation = state.generation.wrapping_add(1);
            let waiting = std::mem::take(&mut state.after_run);
            let rejected: Vec<(Arc<PendingSlot>, InstallCallback)> = waiting
                .into_iter()
                .filter_map(|slot| slot.take_for_reject().map(|job| (slot, job)))
                .collect();
            (state.attempt.take(), rejected)
        };
        if let Some(attempt) = attempt {
            attempt.request_stop();
        }
        if !rejected.is_empty() {
            schedule_later(crate::counted::token(), Duration::ZERO, move || {
                for (slot, job) in rejected {
                    if !slot.is_cancelled() {
                        job(InstallOutcome::Reject);
                    }
                }
            });
        }
    }

    fn stop(&self) {
        let (attempt, waiting) = {
            let mut state = self.state.lock();
            state.running = None;
            state.completed = None;
            state.generation = state.generation.wrapping_add(1);
            (state.attempt.take(), std::mem::take(&mut state.after_run))
        };
        for slot in waiting {
            slot.cancel();
        }
        if let Some(attempt) = attempt {
            attempt.request_stop();
        }
    }

    fn finish(&self, generation: u64) {
        let waiting = {
            let mut state = self.state.lock();
            if state.generation != generation {
                return;
            }
            state.running = None;
            state.attempt = None;
            std::mem::take(&mut state.after_run)
        };
        for slot in waiting {
            slot.fire(InstallOutcome::Proceed);
        }
    }

    fn finish_on_main(&'static self, generation: u64) {
        schedule_later(crate::counted::token(), Duration::ZERO, move || {
            self.finish(generation)
        });
    }

    fn launch(
        &'static self,
        staged: StagedApp,
        copy: StagedCopy,
        verify: fn(&Path) -> bool,
        timeout: Duration,
        unregister: bool,
    ) {
        let version = copy.version.clone();
        let tried = Attempt::new(version.clone());
        let generation = {
            let mut state = self.state.lock();
            state.generation = state.generation.wrapping_add(1);
            state.attempt = Some(Arc::clone(&tried));
            state.running = Some(copy.clone());
            state.generation
        };
        let env = sanitized_env(std::env::vars_os());
        let token = crate::counted::token();
        let worker = Arc::clone(&tried);
        let spawned = crate::counted::thread_under("update-prewarm", token, move || {
            if worker.is_stopped() {
                return;
            }
            if !bundle_layout_is_plain(&staged) || !verify(&staged.bundle) {
                worker.record(STATUS_REJECTED);
                log::warn!(
                    "[updater] not prewarming {}: it isn't a plain bundle signed like this app",
                    staged.bundle.display()
                );
                self.finish_on_main(generation);
                return;
            }
            let mut cmd = Command::new(&staged.executable);
            cmd.env_clear()
                .envs(env)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            match worker.spawn(&mut cmd) {
                Ok(true) => {}
                Ok(false) => return,
                Err(problem) => {
                    worker.record(STATUS_SPAWN_FAILED);
                    log::warn!("[updater] couldn't prewarm update {version}: {problem}");
                    self.finish_on_main(generation);
                    return;
                }
            }
            let status = wait_child(&worker, timeout);
            worker.record(status);
            if status == 0 {
                let mut state = self.state.lock();
                if state.generation == generation {
                    state.completed = Some(copy);
                }
            }
            self.finish_on_main(generation);
            if unregister {
                unregister_bundle(
                    &staged.bundle,
                    Path::new(LAUNCH_SERVICES_TOOL),
                    UNREGISTER_DEADLINE,
                );
            }
        });
        if let Err(problem) = spawned {
            tried.record(STATUS_SPAWN_FAILED);
            log::warn!("[updater] couldn't start update prewarm thread: {problem}");
            self.finish_on_main(generation);
        }
    }
}

fn no_symlink_on_path(path: &Path) -> bool {
    path.ancestors()
        .filter(|ancestor| !ancestor.as_os_str().is_empty())
        .all(|ancestor| {
            std::fs::symlink_metadata(ancestor).is_ok_and(|meta| !meta.file_type().is_symlink())
        })
}

fn bundle_layout_is_plain(staged: &StagedApp) -> bool {
    let macos = staged.bundle.join("Contents").join("MacOS");
    staged.executable.parent() == Some(macos.as_path())
        && is_plain_dir(&staged.bundle)
        && is_plain_dir(&staged.bundle.join("Contents"))
        && is_plain_dir(&macos)
        && is_executable_file(&staged.executable)
        && no_symlink_on_path(&staged.executable)
}

fn exit_status_code(status: std::process::ExitStatus) -> i64 {
    if let Some(code) = status.code() {
        return i64::from(code);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return i64::from(sig);
        }
    }
    STATUS_SPAWN_FAILED
}

fn reap_killed(inner: &mut AttemptInner) {
    let Some(mut child) = inner.child.take() else {
        return;
    };
    kill_process_tree(&mut child);
    let _ = child.wait();
}

fn wait_child(worker: &Attempt, timeout: Duration) -> i64 {
    let mut inner = worker.inner.lock();
    loop {
        if inner.stop_requested {
            reap_killed(&mut inner);
            return STATUS_STOPPED;
        }
        let Some(child) = inner.child.as_mut() else {
            return STATUS_STOPPED;
        };
        match child.try_wait() {
            Ok(Some(status)) => {
                inner.child = None;
                return exit_status_code(status);
            }
            Ok(None) => {
                let elapsed = worker.began.elapsed();
                if elapsed >= timeout {
                    log::warn!(
                        "[updater] update prewarm still running after {} s; stopping it",
                        timeout.as_secs()
                    );
                    reap_killed(&mut inner);
                    return STATUS_STOPPED;
                }
                let step = (timeout - elapsed).min(Duration::from_millis(25));
                worker.wake.wait_for(&mut inner, step);
            }
            Err(_) => {
                reap_killed(&mut inner);
                return STATUS_SPAWN_FAILED;
            }
        }
    }
}

pub fn last_run_for_current_build() -> Option<PrewarmRecord> {
    platform::last_run_for_current_build()
}

pub struct BundleInfo {
    pub bundle_id: String,
    pub version: String,
    pub executable: String,
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSNumber, NSString};

    use super::{BundleInfo, LAST_RUN_KEY, PrewarmRecord, StagedApp, staged_app_in};

    const K_SEC_CS_DEFAULT_FLAGS: u32 = 0;
    const K_SEC_CS_CHECK_ALL_ARCHITECTURES: u32 = 1 << 0;
    const K_SEC_CS_CHECK_NESTED_CODE: u32 = 1 << 3;
    const K_SEC_CS_STRICT_VALIDATE: u32 = 1 << 4;
    const K_SEC_CS_RESTRICT_SYMLINKS: u32 = 1 << 7;
    const ERR_SEC_SUCCESS: i32 = 0;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            buffer: *const u8,
            buf_len: isize,
            is_directory: u8,
        ) -> *const c_void;
    }

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecCodeCopySelf(flags: u32, self_code: *mut *const c_void) -> i32;
        fn SecCodeCopyStaticCode(
            code: *const c_void,
            flags: u32,
            static_code: *mut *const c_void,
        ) -> i32;
        fn SecCodeCopyDesignatedRequirement(
            code: *const c_void,
            flags: u32,
            requirement: *mut *const c_void,
        ) -> i32;
        fn SecStaticCodeCreateWithPath(
            path: *const c_void,
            flags: u32,
            static_code: *mut *const c_void,
        ) -> i32;
        fn SecStaticCodeCheckValidity(
            static_code: *const c_void,
            flags: u32,
            requirement: *const c_void,
        ) -> i32;
    }

    struct CfRef(*const c_void);

    impl Drop for CfRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn own_requirement() -> Option<CfRef> {
        let mut running: *const c_void = std::ptr::null();
        if unsafe { SecCodeCopySelf(K_SEC_CS_DEFAULT_FLAGS, &mut running) } != ERR_SEC_SUCCESS
            || running.is_null()
        {
            return None;
        }
        let running = CfRef(running);
        let mut static_code: *const c_void = std::ptr::null();
        if unsafe { SecCodeCopyStaticCode(running.0, K_SEC_CS_DEFAULT_FLAGS, &mut static_code) }
            != ERR_SEC_SUCCESS
            || static_code.is_null()
        {
            return None;
        }
        let static_code = CfRef(static_code);
        let mut requirement: *const c_void = std::ptr::null();
        if unsafe {
            SecCodeCopyDesignatedRequirement(
                static_code.0,
                K_SEC_CS_DEFAULT_FLAGS,
                &mut requirement,
            )
        } != ERR_SEC_SUCCESS
            || requirement.is_null()
        {
            return None;
        }
        Some(CfRef(requirement))
    }

    pub fn signed_like_this_app(bundle: &Path) -> bool {
        let Some(requirement) = own_requirement() else {
            return false;
        };
        let bytes = bundle.as_os_str().as_bytes();
        let url = unsafe {
            CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                1,
            )
        };
        if url.is_null() {
            return false;
        }
        let url = CfRef(url);
        let mut code: *const c_void = std::ptr::null();
        if unsafe { SecStaticCodeCreateWithPath(url.0, K_SEC_CS_DEFAULT_FLAGS, &mut code) }
            != ERR_SEC_SUCCESS
            || code.is_null()
        {
            return false;
        }
        let code = CfRef(code);
        unsafe {
            SecStaticCodeCheckValidity(
                code.0,
                K_SEC_CS_CHECK_NESTED_CODE
                    | K_SEC_CS_CHECK_ALL_ARCHITECTURES
                    | K_SEC_CS_STRICT_VALIDATE
                    | K_SEC_CS_RESTRICT_SYMLINKS,
                requirement.0,
            ) == ERR_SEC_SUCCESS
        }
    }

    pub fn read_bundle_info(bundle: &Path) -> Option<BundleInfo> {
        let plist = bundle.join("Contents/Info.plist");
        let text = plist.to_str()?;
        autoreleasepool(|_| {
            let path = NSString::from_str(text);
            let dict: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSDictionary), dictionaryWithContentsOfFile: &*path] };
            let dict = dict?;
            let get = |key: &str| -> Option<String> {
                let key = NSString::from_str(key);
                let value: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&*dict, objectForKey: &*key] };
                let text = value?.downcast::<NSString>().ok()?;
                Some(text.to_string())
            };
            Some(BundleInfo {
                bundle_id: get("CFBundleIdentifier")?,
                version: get("CFBundleVersion")?,
                executable: get("CFBundleExecutable")?,
            })
        })
    }

    fn main_bundle_string(key: &str) -> Option<String> {
        autoreleasepool(|_| {
            let bundle: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSBundle), mainBundle] };
            let bundle = bundle?;
            let key = NSString::from_str(key);
            let value: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
            let text = value?.downcast::<NSString>().ok()?;
            let text = text.to_string();
            (!text.is_empty()).then_some(text)
        })
    }

    pub fn staged_app(version: &str) -> Option<StagedApp> {
        let bundle_id = main_bundle_string("CFBundleIdentifier")?;
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
        let caches = PathBuf::from(home).join("Library/Caches");
        staged_app_in(version, &bundle_id, &caches)
    }

    pub fn save_last_run(version: &str, status: i64, ms: i64) {
        let at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
        autoreleasepool(|_| {
            let defaults: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] };
            let Some(defaults) = defaults else {
                return;
            };
            let dict: Retained<AnyObject> =
                unsafe { msg_send![class!(NSMutableDictionary), dictionaryWithCapacity: 4usize] };
            let build_key = NSString::from_str("build");
            let build_val = NSString::from_str(version);
            let at_key = NSString::from_str("at");
            let at_val = NSNumber::new_f64(at_ms);
            let ms_key = NSString::from_str("ms");
            let ms_val = NSNumber::new_i64(ms);
            let status_key = NSString::from_str("status");
            let status_val = NSNumber::new_i64(status);
            let pref_key = NSString::from_str(LAST_RUN_KEY);
            unsafe {
                let _: () = msg_send![&*dict, setObject: &*build_val, forKey: &*build_key];
                let _: () = msg_send![&*dict, setObject: &*at_val, forKey: &*at_key];
                let _: () = msg_send![&*dict, setObject: &*ms_val, forKey: &*ms_key];
                let _: () = msg_send![&*dict, setObject: &*status_val, forKey: &*status_key];
                let _: () = msg_send![&*defaults, setObject: &*dict, forKey: &*pref_key];
            }
        });
    }

    pub fn last_run_for_current_build() -> Option<PrewarmRecord> {
        let current = main_bundle_string("CFBundleVersion")?;
        autoreleasepool(|_| {
            let defaults: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] };
            let defaults = defaults?;
            let pref_key = NSString::from_str(LAST_RUN_KEY);
            let dict: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*defaults, dictionaryForKey: &*pref_key] };
            let dict = dict?;
            let build_key = NSString::from_str("build");
            let build_val: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*dict, objectForKey: &*build_key] };
            let build = build_val?.downcast::<NSString>().ok()?.to_string();
            if build != current {
                return None;
            }
            let status_key = NSString::from_str("status");
            let status_val: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*dict, objectForKey: &*status_key] };
            let status = status_val?.downcast::<NSNumber>().ok()?.as_i64();
            let at_key = NSString::from_str("at");
            let at_val: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*dict, objectForKey: &*at_key] };
            let at_ms = at_val?.downcast::<NSNumber>().ok()?.as_f64() as i64;
            let ms_key = NSString::from_str("ms");
            let ms_val: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*dict, objectForKey: &*ms_key] };
            let ms = ms_val
                .and_then(|val| val.downcast::<NSNumber>().ok())
                .map_or(0, |n| n.as_i64());
            Some(PrewarmRecord { status, at_ms, ms })
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use std::path::Path;

    use super::{BundleInfo, PrewarmRecord, StagedApp};

    pub fn signed_like_this_app(_bundle: &Path) -> bool {
        false
    }

    pub fn read_bundle_info(bundle: &Path) -> Option<BundleInfo> {
        let text = std::fs::read_to_string(bundle.join("Contents/Info.plist")).ok()?;
        let extract = |key: &str| -> Option<String> {
            let needle = format!("<key>{key}</key>");
            let after_key = text.split_once(&needle)?.1;
            let after_start = after_key.split_once("<string>")?.1;
            let value = after_start.split_once("</string>")?.0;
            (!value.is_empty()).then(|| value.to_owned())
        };
        Some(BundleInfo {
            bundle_id: extract("CFBundleIdentifier")?,
            version: extract("CFBundleVersion")?,
            executable: extract("CFBundleExecutable")?,
        })
    }

    pub fn staged_app(_version: &str) -> Option<StagedApp> {
        None
    }

    pub fn save_last_run(_version: &str, _status: i64, _ms: i64) {}

    pub fn last_run_for_current_build() -> Option<PrewarmRecord> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_bundle(root: &Path, bundle_id: &str, version: &str, exec_name: &str) -> PathBuf {
        let contents = root.join("Contents");
        let macos = contents.join("MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(
            contents.join("Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
                 <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                 \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\
                 <plist version=\"1.0\"><dict>\
                 <key>CFBundleIdentifier</key><string>{bundle_id}</string>\
                 <key>CFBundleVersion</key><string>{version}</string>\
                 <key>CFBundleExecutable</key><string>{exec_name}</string>\
                 </dict></plist>"
            ),
        )
        .unwrap();
        let exe = macos.join(exec_name);
        write_script(&exe, "#!/bin/sh\nexit 0\n");
        exe
    }

    #[cfg(unix)]
    fn write_script(path: &Path, body: &str) {
        let status = Command::new("/bin/sh")
            .arg("-c")
            .arg("printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"")
            .arg("sh")
            .arg(body)
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[cfg(not(unix))]
    fn write_script(path: &Path, body: &str) {
        std::fs::write(path, body).unwrap();
    }

    #[test]
    fn finds_matching_staged_bundle_and_ignores_symlinks_and_other_bundles() {
        let dir = tempfile::tempdir().unwrap();
        let caches = dir.path();
        let install = caches
            .join("dev.ardia.browser")
            .join("org.sparkle-project.Sparkle")
            .join("Installation");
        let app_dir = install.join("abc123").join("Ardia.app");
        let exe = make_bundle(&app_dir, "dev.ardia.browser", "146", "ardia");
        let other = install.join("def456").join("Other.app");
        make_bundle(&other, "com.example.other", "146", "other");
        let old = install.join("ghi789").join("Ardia.app");
        make_bundle(&old, "dev.ardia.browser", "145", "ardia");

        let found = staged_app_in("146", "dev.ardia.browser", caches).expect("staged app");
        assert_eq!(found.bundle, std::fs::canonicalize(&app_dir).unwrap());
        assert_eq!(found.executable, std::fs::canonicalize(&exe).unwrap());
        assert_eq!(staged_app_in("147", "dev.ardia.browser", caches), None);
    }

    #[cfg(unix)]
    #[test]
    fn installation_root_rejects_symlinks_in_path() {
        let dir = tempfile::tempdir().unwrap();
        let caches = dir.path().join("caches");
        let real = dir.path().join("real");
        std::fs::create_dir_all(real.join("Installation")).unwrap();
        std::fs::create_dir_all(caches.join("dev.ardia.browser")).unwrap();
        std::os::unix::fs::symlink(
            &real,
            caches
                .join("dev.ardia.browser")
                .join("org.sparkle-project.Sparkle"),
        )
        .unwrap();
        assert_eq!(installation_root("dev.ardia.browser", &caches), None);
    }

    #[test]
    fn sanitized_env_strips_dyld_and_sets_prewarm_flag() {
        let env = sanitized_env([
            ("PATH".into(), "/usr/bin".into()),
            ("DYLD_INSERT_LIBRARIES".into(), "/tmp/evil.dylib".into()),
            ("DYLD_LIBRARY_PATH".into(), "/tmp".into()),
            ("ARDIA_PREWARM".into(), "0".into()),
        ]);
        assert!(
            env.iter()
                .all(|(k, _)| !k.to_string_lossy().starts_with("DYLD_"))
        );
        assert!(env.iter().any(|(k, v)| k == "PATH" && v == "/usr/bin"));
        assert!(
            env.iter()
                .filter(|(k, _)| k == crate::cli::PREWARM_ENV)
                .count()
                == 1
        );
        assert!(
            env.iter()
                .any(|(k, v)| k == crate::cli::PREWARM_ENV && v == "1")
        );
    }

    #[test]
    fn prewarm_record_labels_zero_as_done_and_nonzero_as_failed() {
        assert_eq!(
            PrewarmRecord {
                status: 0,
                at_ms: 1000,
                ms: 500
            }
            .label(),
            "done"
        );
        assert_eq!(
            PrewarmRecord {
                status: STATUS_REJECTED,
                at_ms: 1000,
                ms: 10
            }
            .label(),
            "failed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn unregister_bundle_enforces_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let slow = dir.path().join("slow-tool");
        write_script(&slow, "#!/bin/sh\nexec sleep 10\n");
        let started = Instant::now();
        let ok = unregister_bundle(dir.path(), &slow, Duration::from_millis(120));
        assert!(!ok);
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[cfg(unix)]
    #[test]
    fn unregister_bundle_returns_false_on_nonzero_exit() {
        let dir = tempfile::tempdir().unwrap();
        let fail = dir.path().join("fail-tool");
        write_script(&fail, "#!/bin/sh\nexit 1\n");
        let pass = dir.path().join("pass-tool");
        write_script(&pass, "#!/bin/sh\nexit 0\n");
        assert!(!unregister_bundle(
            dir.path(),
            &fail,
            Duration::from_secs(2)
        ));
        assert!(unregister_bundle(dir.path(), &pass, Duration::from_secs(2)));
    }

    fn fresh_prewarmer() -> &'static Prewarmer {
        Box::leak(Box::new(Prewarmer::new()))
    }

    #[cfg(unix)]
    fn always_valid(_bundle: &Path) -> bool {
        true
    }

    #[cfg(unix)]
    fn wait_until(cond: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        cond()
    }

    #[cfg(unix)]
    fn process_alive(pid: libc::pid_t) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[cfg(unix)]
    fn read_pid(path: &Path) -> Option<libc::pid_t> {
        std::fs::read_to_string(path).ok()?.trim().parse().ok()
    }

    #[cfg(unix)]
    fn canonical_tempdir() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        (dir, root)
    }

    #[cfg(unix)]
    fn staged_with_script(root: &Path, name: &str, body: &str) -> (StagedApp, StagedCopy) {
        let bundle = root.join(name);
        let exe = make_bundle(&bundle, "dev.ardia.browser", "146", "ardia");
        write_script(&exe, body);
        let staged = StagedApp {
            bundle: bundle.clone(),
            executable: exe,
            modified: std::fs::symlink_metadata(&bundle)
                .unwrap()
                .modified()
                .unwrap(),
        };
        let copy = StagedCopy::of("146", &staged);
        (staged, copy)
    }

    #[cfg(unix)]
    fn pid_recording_sleeper(pid_file: &Path) -> String {
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 10\n",
            pid_file.display()
        )
    }

    fn parked_copy() -> StagedCopy {
        StagedCopy {
            version: "146".into(),
            bundle: PathBuf::from("/tmp/Ardia.app"),
            executable: PathBuf::from("/tmp/Ardia.app/Contents/MacOS/ardia"),
            modified: UNIX_EPOCH,
            executable_modified: UNIX_EPOCH,
        }
    }

    #[test]
    fn reject_and_cancel_handle_parked_installs_without_spawning() {
        let prewarmer = fresh_prewarmer();
        prewarmer.state.lock().running = Some(parked_copy());
        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install("146", Duration::from_millis(60), move |outcome| {
            let _ = tx.send(outcome);
        });
        prewarmer.reject();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            InstallOutcome::Reject
        );
        assert!(rx.recv_timeout(Duration::from_millis(120)).is_err());

        prewarmer.state.lock().running = Some(parked_copy());
        let (tx, rx) = std::sync::mpsc::channel();
        let hold = prewarmer.park_install("146", Duration::from_millis(50), move |outcome| {
            let _ = tx.send(outcome);
        });
        hold.cancel();
        prewarmer.reject();
        assert!(rx.recv_timeout(Duration::from_millis(120)).is_err());
    }

    #[test]
    fn parking_an_empty_build_proceeds_at_once() {
        let prewarmer = fresh_prewarmer();
        prewarmer.state.lock().running = Some(StagedCopy {
            version: String::new(),
            ..parked_copy()
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let hold = prewarmer.park_install("", Duration::from_secs(5), move |outcome| {
            let _ = tx.send(outcome);
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(200)).unwrap(),
            InstallOutcome::Proceed
        );
        assert!(hold.0.is_none());
        assert!(prewarmer.state.lock().after_run.is_empty());
    }

    fn is_holding(pending: &PendingInstall) -> bool {
        pending
            .0
            .lock()
            .as_ref()
            .is_some_and(|hold| hold.0.is_some())
    }

    struct ClearsOnDrop(PendingInstall);

    impl Drop for ClearsOnDrop {
        fn drop(&mut self) {
            self.0.clear();
        }
    }

    #[test]
    fn replacing_a_pending_install_drops_the_old_callback_outside_its_locks() {
        let pending = PendingInstall::default();
        let reentrant = ClearsOnDrop(pending.clone());
        let slot = Arc::new(PendingSlot::new(Box::new(move |_| {
            let _keep = &reentrant;
        })));
        pending.replace(Some(InstallHold(Some(Arc::clone(&slot)))));
        assert!(is_holding(&pending));
        let (done, finished) = std::sync::mpsc::channel();
        let replacer = pending.clone();
        std::thread::spawn(move || {
            replacer.replace(Some(InstallHold::default()));
            let _ = done.send(());
        });
        assert!(
            finished.recv_timeout(Duration::from_secs(2)).is_ok(),
            "replacing a hold whose callback re-enters the pending slot deadlocked"
        );
        assert!(slot.is_cancelled());
        assert!(!is_holding(&pending));
    }

    #[cfg(unix)]
    #[test]
    fn completed_prewarm_reuses_same_staged_copy_and_retries_after_failure_or_replacement() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let (staged, copy) = staged_with_script(&root, "Ardia.app", "#!/bin/sh\nexit 0\n");
        assert!(prewarmer.warm_staged(
            staged.clone(),
            copy.clone(),
            always_valid,
            Duration::from_secs(5),
            false
        ));
        assert!(wait_until(|| {
            let s = prewarmer.state.lock();
            s.running.is_none() && s.completed.as_ref() == Some(&copy)
        }));
        assert!(!prewarmer.warm_staged(staged, copy, always_valid, Duration::from_secs(5), false));

        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install("146", Duration::from_secs(5), move |outcome| {
            let _ = tx.send(outcome);
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(500)).unwrap(),
            InstallOutcome::Proceed
        );

        let (replaced, replaced_copy) =
            staged_with_script(&root, "Ardia-new.app", "#!/bin/sh\nexit 1\n");
        assert!(prewarmer.warm_staged(
            replaced.clone(),
            replaced_copy.clone(),
            always_valid,
            Duration::from_secs(5),
            false
        ));
        assert!(wait_until(|| prewarmer.state.lock().running.is_none()));
        assert_eq!(prewarmer.state.lock().completed, None);
        assert!(prewarmer.warm_staged(
            replaced,
            replaced_copy,
            always_valid,
            Duration::from_secs(5),
            false
        ));
        assert!(wait_until(|| prewarmer.state.lock().running.is_none()));
        prewarmer.stop();
    }

    #[cfg(unix)]
    #[test]
    fn reject_delivers_rejected_outcome_and_blocks_hold_timer() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let (staged, copy) = staged_with_script(&root, "Ardia.app", "#!/bin/sh\nexec sleep 10\n");
        assert!(prewarmer.warm_staged(staged, copy, always_valid, Duration::from_secs(10), false));
        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install("146", Duration::from_millis(60), move |outcome| {
            let _ = tx.send(outcome);
        });
        prewarmer.reject();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            InstallOutcome::Reject
        );
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        prewarmer.stop();
    }

    #[cfg(unix)]
    #[test]
    fn cancel_handle_prevents_proceed_reject_and_timeout() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let (staged, copy) = staged_with_script(&root, "Ardia.app", "#!/bin/sh\nexec sleep 10\n");
        assert!(prewarmer.warm_staged(staged, copy, always_valid, Duration::from_secs(10), false));
        let (tx, rx) = std::sync::mpsc::channel();
        let hold = prewarmer.park_install("146", Duration::from_millis(50), move |outcome| {
            let _ = tx.send(outcome);
        });
        hold.cancel();
        prewarmer.reject();
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        prewarmer.stop();
    }

    #[cfg(unix)]
    #[test]
    fn install_hold_timeout_kills_the_running_prewarm_child() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let pid_file = root.join("prewarm.pid");
        let (staged, copy) =
            staged_with_script(&root, "Ardia.app", &pid_recording_sleeper(&pid_file));
        assert!(prewarmer.warm_staged(staged, copy, always_valid, Duration::from_secs(30), false));
        assert!(wait_until(|| read_pid(&pid_file).is_some()));
        let pid = read_pid(&pid_file).unwrap();
        assert!(process_alive(pid));
        let (tx, rx) = std::sync::mpsc::channel();
        let _hold = prewarmer.park_install("146", Duration::from_millis(100), move |outcome| {
            let _ = tx.send(outcome);
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            InstallOutcome::Proceed
        );
        assert!(
            wait_until(|| !process_alive(pid)),
            "the prewarm child kept running after the install hold ran out"
        );
        let state = prewarmer.state.lock();
        assert!(state.running.is_none());
        assert!(state.attempt.is_none());
        assert!(state.completed.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn stop_kills_the_running_prewarm_child_at_once() {
        let prewarmer = fresh_prewarmer();
        let (_dir, root) = canonical_tempdir();
        let pid_file = root.join("prewarm.pid");
        let (staged, copy) =
            staged_with_script(&root, "Ardia.app", &pid_recording_sleeper(&pid_file));
        assert!(prewarmer.warm_staged(staged, copy, always_valid, Duration::from_secs(30), false));
        assert!(wait_until(|| read_pid(&pid_file).is_some()));
        let pid = read_pid(&pid_file).unwrap();
        let attempt = prewarmer.state.lock().attempt.clone().expect("attempt");
        assert!(wait_until(|| attempt.inner.lock().child.is_some()));
        prewarmer.stop();
        assert!(
            wait_until(|| !process_alive(pid)),
            "stop() left the prewarm child running"
        );
        assert!(wait_until(|| attempt.inner.lock().child.is_none()));
    }

    #[cfg(unix)]
    #[test]
    fn request_stop_kills_and_reaps_the_whole_process_group() {
        let (_dir, root) = canonical_tempdir();
        let pid_file = root.join("grandchild.pid");
        let script = root.join("slow-prewarm");
        write_script(
            &script,
            &format!(
                "#!/bin/sh\nsleep 10 &\necho $! > '{}'\nwait\n",
                pid_file.display()
            ),
        );
        let attempt = Attempt::new("146".into());
        let mut cmd = Command::new(&script);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        assert!(attempt.spawn(&mut cmd).unwrap());
        assert!(wait_until(|| read_pid(&pid_file).is_some()));
        let grandchild = read_pid(&pid_file).unwrap();
        let worker = Arc::clone(&attempt);
        let handle = std::thread::spawn(move || wait_child(&worker, Duration::from_secs(10)));
        let stopped_at = Instant::now();
        attempt.request_stop();
        let status = handle.join().unwrap();
        assert_eq!(status, STATUS_STOPPED);
        assert!(stopped_at.elapsed() < Duration::from_secs(2));
        assert!(attempt.inner.lock().child.is_none());
        assert!(
            wait_until(|| !process_alive(grandchild)),
            "a process the prewarm child started outlived it"
        );
    }

    #[cfg(unix)]
    #[test]
    fn prewarm_timeout_kills_the_child() {
        let (_dir, root) = canonical_tempdir();
        let pid_file = root.join("prewarm.pid");
        let script = root.join("slow-prewarm");
        write_script(&script, &pid_recording_sleeper(&pid_file));
        let attempt = Attempt::new("146".into());
        let mut cmd = Command::new(&script);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        assert!(attempt.spawn(&mut cmd).unwrap());
        assert!(wait_until(|| read_pid(&pid_file).is_some()));
        let pid = read_pid(&pid_file).unwrap();
        assert_eq!(
            wait_child(&attempt, Duration::from_millis(150)),
            STATUS_STOPPED
        );
        assert!(attempt.inner.lock().child.is_none());
        assert!(!process_alive(pid));
    }

    #[cfg(unix)]
    #[test]
    fn spawning_after_stop_starts_nothing() {
        let attempt = Attempt::new("146".into());
        attempt.request_stop();
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg("exit 0");
        assert!(!attempt.spawn(&mut cmd).unwrap());
        assert!(attempt.inner.lock().child.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn bundles_with_symlinked_insides_are_not_launched() {
        let (_dir, root) = canonical_tempdir();
        let install = root
            .join("dev.ardia.browser")
            .join("org.sparkle-project.Sparkle")
            .join("Installation")
            .join("abc");
        let bundle = install.join("Ardia.app");
        let exe = make_bundle(&bundle, "dev.ardia.browser", "146", "ardia");
        let staged = StagedApp {
            bundle: bundle.clone(),
            executable: exe,
            modified: UNIX_EPOCH,
        };
        assert!(bundle_layout_is_plain(&staged));
        assert!(staged_app_in("146", "dev.ardia.browser", &root).is_some());

        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let macos = bundle.join("Contents").join("MacOS");
        std::fs::rename(&macos, elsewhere.join("MacOS")).unwrap();
        std::os::unix::fs::symlink(elsewhere.join("MacOS"), &macos).unwrap();
        assert!(!bundle_layout_is_plain(&staged));
        assert_eq!(staged_app_in("146", "dev.ardia.browser", &root), None);

        let prewarmer = fresh_prewarmer();
        let copy = StagedCopy::of("146", &staged);
        assert!(prewarmer.warm_staged(staged, copy, always_valid, Duration::from_secs(5), false));
        assert!(wait_until(|| prewarmer.state.lock().running.is_none()));
        assert!(prewarmer.state.lock().completed.is_none());
    }
}
