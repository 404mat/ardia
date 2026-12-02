use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;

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
    let executable = bundle.join("Contents/MacOS").join(&info.executable);
    if !is_executable_file(&executable) {
        return None;
    }
    let modified = std::fs::symlink_metadata(bundle)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .unwrap_or(UNIX_EPOCH);
    Some(StagedApp {
        bundle: bundle.to_path_buf(),
        executable,
        modified,
    })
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
            Ok(Some(_)) => return true,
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
    let _ = child.kill();
    let _ = child.wait();
}

struct AttemptInner {
    settled: bool,
    pid: Option<u32>,
}

struct Attempt {
    version: String,
    began: Instant,
    inner: Mutex<AttemptInner>,
}

impl Attempt {
    fn new(version: String) -> Arc<Self> {
        platform::save_last_run(&version, STATUS_STARTED, 0);
        Arc::new(Self {
            version,
            began: Instant::now(),
            inner: Mutex::new(AttemptInner {
                settled: false,
                pid: None,
            }),
        })
    }

    fn spawn(&self, cmd: &mut Command) -> std::io::Result<Option<std::process::Child>> {
        let mut inner = self.inner.lock();
        if inner.settled {
            return Ok(None);
        }
        let child = cmd.spawn()?;
        inner.pid = Some(child.id());
        Ok(Some(child))
    }

    fn stop(&self) {
        let mut inner = self.inner.lock();
        if !inner.settled
            && let Some(pid) = inner.pid
        {
            #[cfg(unix)]
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
            #[cfg(not(unix))]
            let _ = pid;
        }
        self.settle_locked(&mut inner, STATUS_STOPPED);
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
        inner.pid = None;
        let ms = self.began.elapsed().as_millis() as i64;
        platform::save_last_run(&self.version, status, ms);
        log::info!(
            "[updater] prewarmed update {} in {ms} ms (status {status})",
            self.version
        );
    }
}

#[derive(Default)]
struct State {
    started: BTreeSet<String>,
    running_version: Option<String>,
    generation: u64,
    attempt: Option<Arc<Attempt>>,
    after_run: Vec<Box<dyn FnOnce() + Send>>,
}

static STATE: Mutex<State> = parking_lot::const_mutex(State {
    started: BTreeSet::new(),
    running_version: None,
    generation: 0,
    attempt: None,
    after_run: Vec::new(),
});

fn disabled() -> bool {
    std::env::var(DISABLE_ENV).is_ok_and(|val| val == "1")
}

pub fn start(version: &str) {
    if version.is_empty() || disabled() {
        return;
    }
    let fresh = STATE.lock().started.insert(version.to_owned());
    if !fresh {
        return;
    }
    warm(version);
}

pub fn warm(version: &str) {
    if version.is_empty() || disabled() {
        return;
    }
    if STATE.lock().running_version.as_deref() == Some(version) {
        return;
    }
    let Some(staged) = platform::staged_app(version) else {
        return;
    };
    stop();
    launch(staged, version.to_owned());
}

pub fn before_install(version: &str, install: impl FnOnce() + Send + 'static) {
    warm(version);
    let waiting = STATE.lock().running_version.as_deref() == Some(version);
    if !waiting {
        install();
        return;
    }
    let once = Arc::new(Mutex::new(Some(
        Box::new(install) as Box<dyn FnOnce() + Send>
    )));
    let on_done = Arc::clone(&once);
    let proceed_done = move || {
        if let Some(run) = on_done.lock().take() {
            run();
        }
    };
    let on_timeout = Arc::clone(&once);
    let proceed_timeout = move || {
        if let Some(run) = on_timeout.lock().take() {
            run();
        }
    };
    {
        let mut state = STATE.lock();
        if state.running_version.as_deref() != Some(version) {
            drop(state);
            proceed_done();
            return;
        }
        state.after_run.push(Box::new(proceed_done));
    }
    crate::counted::main_queue::later_under(crate::counted::token(), INSTALL_HOLD, proceed_timeout);
}

pub fn stop() {
    let (attempt, waiting) = {
        let mut state = STATE.lock();
        state.running_version = None;
        state.generation = state.generation.wrapping_add(1);
        (state.attempt.take(), std::mem::take(&mut state.after_run))
    };
    if let Some(attempt) = attempt {
        attempt.stop();
    }
    if !waiting.is_empty() {
        crate::counted::main_queue::later_under(
            crate::counted::token(),
            Duration::ZERO,
            move || {
                for job in waiting {
                    job();
                }
            },
        );
    }
}

fn finish(generation: u64) {
    let waiting = {
        let mut state = STATE.lock();
        if state.generation != generation {
            return;
        }
        state.running_version = None;
        state.attempt = None;
        std::mem::take(&mut state.after_run)
    };
    for job in waiting {
        job();
    }
}

fn finish_on_main(generation: u64) {
    crate::counted::main_queue::later_under(crate::counted::token(), Duration::ZERO, move || {
        finish(generation)
    });
}

fn launch(staged: StagedApp, version: String) {
    let tried = Attempt::new(version.clone());
    let generation = {
        let mut state = STATE.lock();
        state.generation = state.generation.wrapping_add(1);
        state.attempt = Some(Arc::clone(&tried));
        state.running_version = Some(version.clone());
        state.generation
    };
    let env = sanitized_env(std::env::vars_os());
    let token = crate::counted::token();
    let worker = Arc::clone(&tried);
    let spawned = crate::counted::thread_under("update-prewarm", token.clone(), move || {
        if !platform::signed_like_this_app(&staged.bundle) {
            worker.record(STATUS_REJECTED);
            log::warn!(
                "[updater] not prewarming {}: its signature isn't this app's",
                staged.bundle.display()
            );
            finish_on_main(generation);
            return;
        }
        let mut cmd = Command::new(&staged.executable);
        cmd.env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = match worker.spawn(&mut cmd) {
            Ok(Some(child)) => child,
            Ok(None) => return,
            Err(problem) => {
                worker.record(STATUS_SPAWN_FAILED);
                log::warn!("[updater] couldn't prewarm update {version}: {problem}");
                finish_on_main(generation);
                return;
            }
        };
        let watch = Arc::clone(&worker);
        crate::counted::main_queue::later_under(token, TIMEOUT, move || {
            let same = STATE
                .lock()
                .attempt
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &watch));
            if same {
                log::warn!(
                    "[updater] update prewarm still running after {} s; stopping it",
                    TIMEOUT.as_secs()
                );
                stop();
            }
        });
        let status = wait_status(child);
        worker.record(status);
        finish_on_main(generation);
        unregister_bundle(
            &staged.bundle,
            Path::new(LAUNCH_SERVICES_TOOL),
            UNREGISTER_DEADLINE,
        );
    });
    if let Err(problem) = spawned {
        tried.record(STATUS_SPAWN_FAILED);
        log::warn!("[updater] couldn't start update prewarm thread: {problem}");
        finish_on_main(generation);
    }
}

fn wait_status(mut child: std::process::Child) -> i64 {
    match child.wait() {
        Ok(status) => {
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
        Err(_) => STATUS_SPAWN_FAILED,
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
                K_SEC_CS_CHECK_NESTED_CODE | K_SEC_CS_CHECK_ALL_ARCHITECTURES,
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
        std::fs::write(&exe, b"#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        exe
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
        std::fs::write(&slow, "#!/bin/sh\nsleep 10\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = Instant::now();
        let ok = unregister_bundle(dir.path(), &slow, Duration::from_millis(120));
        assert!(!ok);
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
