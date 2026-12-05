use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};

pub const CHROME_SYSTEM_DIR: &str = "/Library/Google/Chrome/NativeMessagingHosts";
pub const HOSTS_DIR: &str = "NativeMessagingHosts";
pub const MANAGED_LIST: &str = ".ardia-managed.json";
pub const MANAGED_DIGESTS: &str = ".ardia-managed-digests.json";
pub const ACTIVATION_RESYNC_DELAY: Duration = Duration::from_secs(2);
pub const LAUNCH_SYNC_FENCE: Duration = Duration::from_secs(5);
#[cfg(target_os = "linux")]
pub const LINUX_WATCH_STOP_WAIT: Duration = Duration::from_secs(2);
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_COUNTED: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownHost {
    pub name: String,
    pub description: String,
    pub path: String,
    pub origins: Vec<String>,
}

fn known(name: &str, description: &str, path: &str, ids: &[&str]) -> KnownHost {
    KnownHost {
        name: name.into(),
        description: description.into(),
        path: path.into(),
        origins: ids
            .iter()
            .map(|id| format!("chrome-extension://{id}/"))
            .collect(),
    }
}

pub fn known_hosts() -> Vec<KnownHost> {
    vec![
        known(
            "com.1password.1password",
            "1Password BrowserSupport",
            "/Applications/1Password.app/Contents/Library/LoginItems/1Password Browser Helper.app/Contents/MacOS/1Password-BrowserSupport",
            &[
                "hjlinigoblmkhjejkmbegnoaljkphmgo",
                "gejiddohjgogedgjnonbofjigllpkmbf",
                "khgocmkkpikpnmmkgmdnfckapcdkgfaf",
                "aeblfdkhhhdcdjpifhhbdiojplfjncoa",
                "dppgmdbiimibapkepcbdbmkaabgiofem",
            ],
        ),
        known(
            "com.8bit.bitwarden",
            "Bitwarden desktop <-> browser bridge",
            "/Applications/Bitwarden.app/Contents/MacOS/desktop_proxy",
            &[
                "nngceckbapebfimnlniiiahkandclblb",
                "hccnnhgbibccigepcmlgppchkpfdophk",
                "jbkfoedolllekgbhcbcoahefnbanhhlh",
                "ccnckbpmaceehanjmeomladnmlffdjgn",
            ],
        ),
        known(
            "org.keepassxc.keepassxc_browser",
            "KeePassXC integration with native messaging support",
            "/Applications/KeePassXC.app/Contents/MacOS/keepassxc-proxy",
            &[
                "pdffhmdngciaglkoonimfcmckehcpafo",
                "oboonakemofpalcgghocfoadofidjkkk",
            ],
        ),
        known(
            "me.proton.pass.nm",
            "Proton Pass host for native messaging with the desktop app",
            "/Applications/Proton Pass.app/Contents/Resources/assets/proton_pass_nm_host",
            &[
                "ghmbeldphafepmbegfdlkpapadhbakde",
                "hlaiofkbmjenhgeinjlmkafaipackfjh",
                "gcllgfdnfnllodcaambdaknbipemelie",
            ],
        ),
        known(
            "com.adguard.browser_extension_host.nm",
            "AdGuard Native message connector",
            "/Applications/Adguard.app/Contents/MacOS/adguard-nm",
            &[
                "fbohpolgemkbfphodcfgnpjcmedcjhpn",
                "hhaeiccdiaojoofohjiennalnphobkaf",
                "mkphddcgnalfkgjbklbepofehokofiek",
                "lcelghcpbepaoamjahfegdgocagfgpdi",
                "calilkfbhgibagenlbchfbiafnacldki",
            ],
        ),
    ]
}

pub const SYSTEM_REGISTERED: &[&str] = &["com.apple.passwordmanager"];

#[derive(Clone, Debug)]
pub struct Places {
    pub system_dir: PathBuf,
    pub known: Vec<KnownHost>,
    pub system_registered: Vec<String>,
}

impl Default for Places {
    fn default() -> Self {
        Places {
            system_dir: PathBuf::from(CHROME_SYSTEM_DIR),
            known: known_hosts(),
            system_registered: SYSTEM_REGISTERED.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    pub found: usize,
    pub registered: usize,
    pub kept_theirs: usize,
    pub missing: usize,
    pub unusable: usize,
}

impl Probe {
    pub fn props(&self) -> Map<String, Value> {
        let count = |n: usize| json!(n.min(MAX_COUNTED));
        Map::from_iter([
            ("native_messaging_hosts".to_owned(), count(self.found)),
            (
                "native_messaging_registered".to_owned(),
                count(self.registered),
            ),
            (
                "native_messaging_kept_theirs".to_owned(),
                count(self.kept_theirs),
            ),
            ("native_messaging_missing".to_owned(), count(self.missing)),
            ("native_messaging_unusable".to_owned(), count(self.unusable)),
        ])
    }
}

pub fn host_name_is_valid(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

fn manifest_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.json"))
}

fn is_executable(path: &str) -> bool {
    let Ok(c_path) = std::ffi::CString::new(path) else {
        return false;
    };
    Path::new(path).is_file() && unsafe { libc::access(c_path.as_ptr(), libc::X_OK) == 0 }
}

pub fn is_usable(manifest: &Value, name: &str) -> bool {
    let Some(fields) = manifest.as_object() else {
        return false;
    };
    let path = fields.get("path").and_then(Value::as_str);
    fields.get("name").and_then(Value::as_str) == Some(name)
        && fields.get("type").and_then(Value::as_str) == Some("stdio")
        && fields.get("allowed_origins").is_some_and(Value::is_array)
        && path.is_some_and(|path| Path::new(path).is_absolute() && is_executable(path))
}

fn read_capped_with(path: &Path, follow: bool) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    options.custom_flags(if follow {
        libc::O_NONBLOCK
    } else {
        libc::O_NONBLOCK | libc::O_NOFOLLOW
    });
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_MANIFEST_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= MAX_MANIFEST_BYTES).then_some(bytes))
}

fn read_capped(path: &Path) -> Option<Vec<u8>> {
    read_capped_with(path, true).ok().flatten()
}

fn read_own(path: &Path) -> Option<Vec<u8>> {
    read_capped_with(path, false).ok().flatten()
}

fn digest(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

type Digests = BTreeMap<String, BTreeSet<String>>;

fn read_digests(dir: &Path) -> Digests {
    let Some(doc) = read_own(&dir.join(MANAGED_DIGESTS))
        .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(&bytes).ok())
    else {
        return Digests::new();
    };
    doc.into_iter()
        .filter(|(name, _)| host_name_is_valid(name))
        .filter_map(|(name, value)| {
            let accepted: BTreeSet<String> = match value {
                Value::String(one) => BTreeSet::from([one]),
                Value::Array(many) => many
                    .into_iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect(),
                _ => return None,
            };
            (!accepted.is_empty()).then_some((name, accepted))
        })
        .collect()
}

fn save_digests(dir: &Path, digests: &Digests) -> bool {
    serde_json::to_vec(digests)
        .is_ok_and(|bytes| write_atomically(&dir.join(MANAGED_DIGESTS), &bytes))
}

#[cfg(not(target_os = "linux"))]
fn private_folder(dir: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir);
    let Ok(folder) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(dir)
    else {
        return false;
    };
    folder.metadata().is_ok_and(|meta| {
        meta.uid() == unsafe { libc::geteuid() }
            && (meta.mode() & 0o022 == 0
                || folder
                    .set_permissions(std::fs::Permissions::from_mode(meta.mode() & !0o022))
                    .is_ok())
    })
}

#[cfg(any(target_os = "linux", test))]
fn open_private_folder(path: &Path) -> std::io::Result<std::fs::File> {
    use std::io::{Error, ErrorKind};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::Component;

    let absolute = std::path::absolute(path)?;
    let mut components = absolute.components();
    if components.next() != Some(Component::RootDir) {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "expected an absolute path",
        ));
    }
    let uid = unsafe { libc::geteuid() };
    let mut dir = std::fs::File::open("/")?;
    for component in components {
        let meta = dir.metadata()?;
        let sticky_root = meta.uid() == 0 && meta.mode() & 0o1000 != 0;
        if (meta.uid() != uid && meta.uid() != 0) || (!sticky_root && meta.mode() & 0o022 != 0) {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "unsafe parent directory",
            ));
        }
        let name = match component {
            Component::Normal(name) => name,
            Component::ParentDir => std::ffi::OsStr::new(".."),
            _ => {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    "unexpected path component",
                ));
            }
        };
        let name = std::ffi::CString::new(name.as_bytes())?;
        let open = || unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        let mut fd = open();
        if fd < 0 && Error::last_os_error().kind() == ErrorKind::NotFound {
            let made = unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) };
            if made < 0 && Error::last_os_error().kind() != ErrorKind::AlreadyExists {
                return Err(Error::last_os_error());
            }
            fd = open();
        }
        if fd < 0 {
            return Err(Error::last_os_error());
        }
        dir = unsafe { std::fs::File::from_raw_fd(fd) };
    }
    let meta = dir.metadata()?;
    if meta.uid() != uid || meta.mode() & 0o022 != 0 {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "unsafe native messaging directory",
        ));
    }
    Ok(dir)
}

fn usable_system_manifest(system_dir: &Path, name: &str) -> Option<Vec<u8>> {
    let bytes = read_capped(&manifest_path(system_dir, name))?;
    let manifest: Value = serde_json::from_slice(&bytes).ok()?;
    is_usable(&manifest, name).then_some(bytes)
}

fn app_bundle_of(path: &str) -> Option<&str> {
    path.find(".app/").map(|at| &path[..at + 4])
}

pub fn built_in_manifest(host: &KnownHost) -> Value {
    json!({
        "name": host.name,
        "description": host.description,
        "path": host.path,
        "type": "stdio",
        "allowed_origins": host.origins,
    })
}

pub fn installed_hosts(places: &Places) -> (BTreeMap<String, Vec<u8>>, usize) {
    let mut hosts = BTreeMap::new();
    let mut unusable = 0;
    for host in &places.known {
        let built_in = built_in_manifest(host);
        if let Some(system) = usable_system_manifest(&places.system_dir, &host.name) {
            hosts.insert(host.name.clone(), system);
        } else if is_usable(&built_in, &host.name) {
            if let Ok(bytes) = serde_json::to_vec_pretty(&built_in) {
                hosts.insert(host.name.clone(), bytes);
            }
        } else if app_bundle_of(&host.path).is_some_and(|bundle| Path::new(bundle).exists()) {
            unusable += 1;
        }
    }
    for name in &places.system_registered {
        if let Some(system) = usable_system_manifest(&places.system_dir, name) {
            hosts.insert(name.clone(), system);
        }
    }
    (hosts, unusable)
}

fn read_managed(dir: &Path) -> BTreeSet<String> {
    read_own(&dir.join(MANAGED_LIST))
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|list| {
            list.as_array().map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|name| host_name_is_valid(name))
                    .map(str::to_owned)
                    .collect()
            })
        })
        .unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    static FAILING_DIGEST_SAVES: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
    static FAILING_MANIFEST_CHANGES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn write_atomically(path: &Path, bytes: &[u8]) -> bool {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(test)]
    if FAILING_MANIFEST_CHANGES.with(std::cell::Cell::get)
        && path
            .file_name()
            .is_some_and(|n| n != MANAGED_DIGESTS && n != MANAGED_LIST)
    {
        return false;
    }
    #[cfg(test)]
    if path.file_name().is_some_and(|n| n == MANAGED_DIGESTS)
        && FAILING_DIGEST_SAVES.with(|plan| {
            let mut plan = plan.borrow_mut();
            (!plan.is_empty()) && plan.remove(0)
        })
    {
        return false;
    }
    let temp = path.with_file_name(format!(
        ".nm-{}-{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let created = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&temp);
    let Ok(mut file) = created else {
        return false;
    };
    let written = file.write_all(bytes).is_ok() && std::fs::rename(&temp, path).is_ok();
    if !written {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

pub fn hosts_dir(user_data_dir: &Path) -> PathBuf {
    user_data_dir.join(HOSTS_DIR)
}

fn remove_own(path: &Path) -> bool {
    #[cfg(test)]
    if FAILING_MANIFEST_CHANGES.with(std::cell::Cell::get) {
        return false;
    }
    std::fs::remove_file(path).is_ok() || std::fs::symlink_metadata(path).is_err()
}

fn current_digests(path: &Path, recorded: Option<&BTreeSet<String>>) -> BTreeSet<String> {
    let mut kept = recorded.cloned().unwrap_or_default();
    if let Some(current) = read_own(path) {
        kept.insert(digest(&current));
    }
    kept
}

fn still_ours(path: &Path, recorded: Option<&BTreeSet<String>>, legacy: bool) -> bool {
    match std::fs::symlink_metadata(path) {
        Err(_) => true,
        Ok(meta) if !meta.file_type().is_file() => false,
        Ok(_) => match recorded {
            Some(recorded) => {
                read_own(path).is_some_and(|current| recorded.contains(&digest(&current)))
            }
            None => legacy,
        },
    }
}

pub fn sync_hosts(user_data_dir: &Path, places: &Places) -> Probe {
    let (hosts, unusable) = installed_hosts(places);
    sync_manifests(user_data_dir, hosts, unusable, &BTreeSet::new())
}

fn sync_manifests(
    user_data_dir: &Path,
    hosts: BTreeMap<String, Vec<u8>>,
    unusable: usize,
    unreadable: &BTreeSet<String>,
) -> Probe {
    let dir = hosts_dir(user_data_dir);
    #[cfg(target_os = "linux")]
    let dir_fd = {
        match open_private_folder(&dir) {
            Ok(dir_fd) => dir_fd,
            Err(error) => {
                log::warn!("Couldn't open Ardia's native messaging directory: {error}");
                return Probe {
                    found: hosts.len(),
                    missing: hosts.len(),
                    unusable,
                    ..Probe::default()
                };
            }
        }
    };
    #[cfg(target_os = "linux")]
    let dir = {
        use std::os::fd::AsRawFd;
        PathBuf::from(format!("/proc/self/fd/{}", dir_fd.as_raw_fd()))
    };
    #[cfg(not(target_os = "linux"))]
    if !private_folder(&dir) {
        return probe(&dir, &hosts, unusable);
    }
    let managed = read_managed(&dir);
    let digests = read_digests(&dir);
    let legacy = std::fs::symlink_metadata(dir.join(MANAGED_DIGESTS)).is_err();
    let mut now_managed = BTreeSet::new();
    let mut now_digests = Digests::new();
    let mut to_write: Vec<(&String, &Vec<u8>, bool)> = Vec::new();
    for (name, bytes) in &hosts {
        let path = manifest_path(&dir, name);
        let recorded = digests.get(name);
        let ours = (managed.contains(name) || recorded.is_some())
            && (still_ours(&path, recorded, legacy)
                || (recorded.is_none()
                    && read_own(&path).is_some_and(|current| current == *bytes)));
        if !ours && std::fs::symlink_metadata(&path).is_ok() {
            continue;
        }
        if read_own(&path).is_some_and(|current| current == *bytes) {
            now_managed.insert(name.clone());
            now_digests.insert(name.clone(), BTreeSet::from([digest(bytes)]));
        } else {
            to_write.push((name, bytes, ours));
        }
    }
    let mut ahead = digests.clone();
    for (name, bytes, ours) in &to_write {
        let accepted = ahead.entry((*name).clone()).or_default();
        if *ours && let Some(current) = read_own(&manifest_path(&dir, name)) {
            accepted.insert(digest(&current));
        }
        accepted.insert(digest(bytes));
    }
    let saved_ahead = !to_write.is_empty() && ahead != digests && save_digests(&dir, &ahead);
    let recorded_ahead = to_write.is_empty() || ahead == digests || saved_ahead;
    let on_disk = if saved_ahead { &ahead } else { &digests };
    for (name, bytes, ours) in to_write {
        if recorded_ahead && write_atomically(&manifest_path(&dir, name), bytes) {
            now_managed.insert(name.clone());
            now_digests.insert(name.clone(), BTreeSet::from([digest(bytes)]));
        } else if ours {
            now_managed.insert(name.clone());
            let kept = current_digests(&manifest_path(&dir, name), digests.get(name));
            if !kept.is_empty() {
                now_digests.insert(name.clone(), kept);
            }
        }
    }
    let listed: BTreeSet<String> = managed
        .union(&digests.keys().cloned().collect::<BTreeSet<String>>())
        .cloned()
        .collect();
    let gone: Vec<String> = listed.difference(&now_managed).cloned().collect();
    for name in gone {
        let path = manifest_path(&dir, &name);
        if !hosts.contains_key(&name)
            && still_ours(&path, digests.get(&name), legacy)
            && (unreadable.contains(&name) || !remove_own(&path))
        {
            let kept = current_digests(&path, digests.get(&name));
            now_managed.insert(name.clone());
            if !kept.is_empty() {
                now_digests.insert(name, kept);
            }
        }
    }
    let digests_saved = now_digests == *on_disk || save_digests(&dir, &now_digests);
    if digests_saved && now_managed != managed {
        let names: Vec<&String> = now_managed.iter().collect();
        if let Ok(bytes) = serde_json::to_vec(&names) {
            write_atomically(&dir.join(MANAGED_LIST), &bytes);
        }
    }
    probe(&dir, &hosts, unusable)
}

fn probe(dir: &Path, hosts: &BTreeMap<String, Vec<u8>>, unusable: usize) -> Probe {
    let managed = read_managed(dir);
    let mut probe = Probe {
        found: hosts.len(),
        unusable,
        ..Probe::default()
    };
    for name in hosts.keys() {
        let present = manifest_path(dir, name).exists();
        if present && managed.contains(name) {
            probe.registered += 1;
        } else if present {
            probe.kept_theirs += 1;
        } else {
            probe.missing += 1;
        }
    }
    probe
}

struct LaunchSyncState {
    probe: Option<Probe>,
    in_flight: usize,
}

static LAUNCH_SYNC: (Mutex<LaunchSyncState>, parking_lot::Condvar) = (
    Mutex::new(LaunchSyncState {
        probe: None,
        in_flight: 0,
    }),
    parking_lot::Condvar::new(),
);

struct LaunchSyncGuard {
    probe: Option<Probe>,
}

impl Drop for LaunchSyncGuard {
    fn drop(&mut self) {
        let (lock, done) = &LAUNCH_SYNC;
        let mut state = lock.lock();
        if let Some(probe) = self.probe.take() {
            state.probe = Some(probe);
        }
        state.in_flight = state.in_flight.saturating_sub(1);
        if state.in_flight == 0 {
            done.notify_all();
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn start_launch_sync<F>(run: F)
where
    F: FnOnce() -> Option<Probe> + Send + 'static,
{
    {
        let (lock, _) = &LAUNCH_SYNC;
        let mut state = lock.lock();
        state.probe = None;
        state.in_flight += 1;
    }
    let job = std::sync::Arc::new(Mutex::new(Some(run)));
    let worker_job = std::sync::Arc::clone(&job);
    let spawned = crate::counted::thread_under(
        "ardia-native-messaging-launch",
        crate::counted::token(),
        move || {
            let mut guard = LaunchSyncGuard { probe: None };
            if let Some(run) = worker_job.lock().take() {
                guard.probe = run();
            }
        },
    );
    if spawned.is_err() {
        let mut guard = LaunchSyncGuard { probe: None };
        if let Some(run) = job.lock().take() {
            guard.probe = run();
        }
    }
}

pub fn launch_props() -> Map<String, Value> {
    LAUNCH_SYNC
        .0
        .lock()
        .probe
        .map(|probe| probe.props())
        .unwrap_or_default()
}

pub fn launch_props_after_sync(wait: Duration) -> Map<String, Value> {
    let deadline = std::time::Instant::now() + wait;
    let (lock, done) = &LAUNCH_SYNC;
    let mut state = lock.lock();
    while state.in_flight > 0 {
        if done.wait_until(&mut state, deadline).timed_out() {
            break;
        }
    }
    state.probe.map(|probe| probe.props()).unwrap_or_default()
}

pub fn wait_for_launch_sync_by(deadline: std::time::Instant) -> bool {
    let (lock, done) = &LAUNCH_SYNC;
    let mut state = lock.lock();
    while state.in_flight > 0 {
        if done.wait_until(&mut state, deadline).timed_out() {
            break;
        }
    }
    state.in_flight == 0
}

#[cfg(any(target_os = "macos", test))]
struct LaunchSyncFence {
    wait: Duration,
    settled: bool,
}

#[cfg(any(target_os = "macos", test))]
impl LaunchSyncFence {
    fn finish(mut self) -> bool {
        self.settled = true;
        wait_for_launch_sync_by(std::time::Instant::now() + self.wait)
    }
}

#[cfg(any(target_os = "macos", test))]
impl Drop for LaunchSyncFence {
    fn drop(&mut self) {
        if !self.settled {
            let _ = wait_for_launch_sync_by(std::time::Instant::now() + self.wait);
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn run_with_launch_sync<W, T>(start: impl FnOnce(), work: W, fence: Duration) -> (T, bool)
where
    W: FnOnce() -> T,
{
    start();
    let guard = LaunchSyncFence {
        wait: fence,
        settled: false,
    };
    let outcome = work();
    (outcome, guard.finish())
}

#[cfg(any(target_os = "linux", test))]
fn linux_config_root(
    mut environment: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    ["CHROME_CONFIG_HOME", "XDG_CONFIG_HOME"]
        .into_iter()
        .find_map(|name| {
            environment(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        })
        .or_else(|| environment("HOME").map(|home| PathBuf::from(home).join(".config")))
        .filter(|root| root.is_absolute())
}

#[cfg(any(target_os = "linux", test))]
fn sync_linux_hosts(user_data_dir: &Path, config_root: Option<&Path>) -> Probe {
    let mut hosts = BTreeMap::new();
    let mut unreadable = BTreeSet::new();
    let mut unusable = 0;
    let Some(config_root) = config_root else {
        return Probe::default();
    };
    let chromium = config_root.join("chromium").join(HOSTS_DIR);
    let chrome = config_root.join("google-chrome").join(HOSTS_DIR);
    match std::fs::read_dir(&chromium) {
        Ok(entries) => {
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        log::warn!("Couldn't list Chromium's native messaging hosts: {error}");
                        return Probe::default();
                    }
                };
                let filename = entry.file_name();
                let Some(name) = filename
                    .to_str()
                    .and_then(|name| name.strip_suffix(".json"))
                else {
                    continue;
                };
                if !host_name_is_valid(name) || chrome.join(&filename).exists() {
                    continue;
                }
                let path = entry.path();
                match read_capped_with(&path, true) {
                    Ok(Some(bytes))
                        if serde_json::from_slice(&bytes)
                            .is_ok_and(|manifest| is_usable(&manifest, name)) =>
                    {
                        hosts.insert(name.to_owned(), bytes);
                    }
                    Ok(_) => unusable += 1,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::NotFound
                            && std::fs::symlink_metadata(&path).is_err_and(|metadata_error| {
                                metadata_error.kind() == std::io::ErrorKind::NotFound
                            }) => {}
                    Err(_) => {
                        unreadable.insert(name.to_owned());
                        unusable += 1;
                    }
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let dangling_link = chromium
                .ancestors()
                .take_while(|path| *path != config_root)
                .any(|path| {
                    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink())
                        && std::fs::metadata(path)
                            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                });
            if !config_root.is_dir() || dangling_link {
                return Probe::default();
            }
        }
        Err(error) => {
            log::warn!("Couldn't read Chromium's native messaging hosts: {error}");
            return Probe::default();
        }
    }
    sync_manifests(user_data_dir, hosts, unusable, &unreadable)
}

#[cfg(any(target_os = "linux", test))]
struct LinuxSyncState {
    active: bool,
    syncing: bool,
}

#[cfg(any(target_os = "linux", test))]
struct LinuxSyncGate {
    state: Mutex<LinuxSyncState>,
    changed: parking_lot::Condvar,
}

#[cfg(any(target_os = "linux", test))]
struct LinuxSyncGuard<'a> {
    gate: &'a LinuxSyncGate,
}

#[cfg(any(target_os = "linux", test))]
impl Drop for LinuxSyncGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.gate.state.lock();
        state.syncing = false;
        self.gate.changed.notify_all();
    }
}

#[cfg(any(target_os = "linux", test))]
impl LinuxSyncGate {
    fn new() -> Self {
        Self {
            state: Mutex::new(LinuxSyncState {
                active: true,
                syncing: false,
            }),
            changed: parking_lot::Condvar::new(),
        }
    }

    fn begin(&self) -> Option<LinuxSyncGuard<'_>> {
        let mut state = self.state.lock();
        while state.active && state.syncing {
            self.changed.wait(&mut state);
        }
        if !state.active {
            return None;
        }
        state.syncing = true;
        Some(LinuxSyncGuard { gate: self })
    }

    fn deactivate(&self) {
        let mut state = self.state.lock();
        state.active = false;
        self.changed.notify_all();
    }

    fn wait_idle_by(&self, deadline: std::time::Instant) -> bool {
        let mut state = self.state.lock();
        while state.syncing {
            if self.changed.wait_until(&mut state, deadline).timed_out() {
                break;
            }
        }
        !state.syncing
    }

    #[cfg(test)]
    fn stop_by(&self, deadline: std::time::Instant) -> bool {
        self.deactivate();
        self.wait_idle_by(deadline)
    }
}

#[cfg(target_os = "linux")]
pub struct LinuxHostWatch {
    watcher: crate::folder_watch::FolderWatcher,
    gate: std::sync::Arc<LinuxSyncGate>,
    stopped: bool,
}

#[cfg(target_os = "linux")]
impl LinuxHostWatch {
    pub fn stop_by(&mut self, deadline: std::time::Instant) -> bool {
        self.stopped = true;
        self.gate.deactivate();
        self.watcher
            .stop_within(deadline.saturating_duration_since(std::time::Instant::now()));
        self.gate.wait_idle_by(deadline)
    }
}

#[cfg(target_os = "linux")]
impl Drop for LinuxHostWatch {
    fn drop(&mut self) {
        if !self.stopped {
            let _ = self.stop_by(std::time::Instant::now() + LINUX_WATCH_STOP_WAIT);
        }
    }
}

#[cfg(target_os = "linux")]
pub fn sync_at_launch(user_data_dir: &Path) -> Option<LinuxHostWatch> {
    let root = linux_config_root(|name| std::env::var_os(name))?;
    let paths = ["chromium", "google-chrome"]
        .into_iter()
        .map(|browser| root.join(browser).join(HOSTS_DIR))
        .collect();
    let gate = std::sync::Arc::new(LinuxSyncGate::new());
    let watcher = crate::folder_watch::FolderWatcher::new(Box::new({
        let gate = std::sync::Arc::clone(&gate);
        let config_root = root.clone();
        let data_dir = user_data_dir.to_path_buf();
        move |_| {
            let Some(_guard) = gate.begin() else {
                return;
            };
            sync_linux_hosts(&data_dir, Some(&config_root));
            ardia_telemetry::counts::count("native_messaging_live_resyncs");
        }
    }));
    watcher.watch_paths(paths);
    let launch_gate = std::sync::Arc::clone(&gate);
    let data_dir = user_data_dir.to_path_buf();
    start_launch_sync(move || {
        let _guard = launch_gate.begin()?;
        Some(sync_linux_hosts(&data_dir, Some(&root)))
    });
    Some(LinuxHostWatch {
        watcher,
        gate,
        stopped: false,
    })
}

#[cfg(target_os = "macos")]
static SYNCING: Mutex<()> = Mutex::new(());
#[cfg(target_os = "macos")]
static RESYNC_QUEUED: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "macos")]
static WATCHED: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(target_os = "macos")]
pub fn sync_at_launch(user_data_dir: &Path) {
    let dir = user_data_dir.to_path_buf();
    let first = WATCHED.lock().replace(dir.clone()).is_none();
    if first {
        platform::observe_activation(resync_after_activation);
    }
    start_launch_sync(move || {
        let _one_at_a_time = SYNCING.lock();
        Some(sync_hosts(&dir, &Places::default()))
    });
}

#[cfg(target_os = "macos")]
pub fn sync_during_launch<T>(user_data_dir: &Path, work: impl FnOnce() -> T) -> T {
    let (outcome, settled) =
        run_with_launch_sync(|| sync_at_launch(user_data_dir), work, LAUNCH_SYNC_FENCE);
    if !settled {
        log::warn!("native messaging launch sync was still running before profile load");
    }
    outcome
}

#[cfg(target_os = "macos")]
fn resync_after_activation() {
    if RESYNC_QUEUED.swap(true, Ordering::AcqRel) {
        return;
    }
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-native-messaging".into())
        .spawn(move || {
            let _counting = carried.enter();
            std::thread::sleep(ACTIVATION_RESYNC_DELAY);
            RESYNC_QUEUED.store(false, Ordering::Release);
            let Some(dir) = WATCHED.lock().clone() else {
                return;
            };
            let _one_at_a_time = SYNCING.lock();
            sync_hosts(&dir, &Places::default());
        });
    if spawned.is_err() {
        RESYNC_QUEUED.store(false, Ordering::Release);
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    pub fn observe_activation(run: fn()) {
        unsafe {
            let center: Option<Retained<AnyObject>> =
                msg_send![class!(NSNotificationCenter), defaultCenter];
            let queue: Option<Retained<AnyObject>> = msg_send![class!(NSOperationQueue), mainQueue];
            let (Some(center), Some(queue)) = (center, queue) else {
                return;
            };
            let block = RcBlock::new(move |_: NonNull<AnyObject>| run());
            let name = NSString::from_str("NSApplicationDidBecomeActiveNotification");
            let nothing: *const AnyObject = std::ptr::null();
            let observer: Option<Retained<AnyObject>> = msg_send![
                &*center,
                addObserverForName: &*name,
                object: nothing,
                queue: &*queue,
                usingBlock: &*block
            ];
            std::mem::forget(observer);
            std::mem::forget(block);
        }
    }
}

#[cfg(test)]
mod tests;
