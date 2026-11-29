use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::sync_engine::store::durable::{Durable, RealFs};

pub const ADOPTED_FILE: &str = "gpui-adopted.json";
pub const BACKUPS_DIR: &str = "Backups";
pub const BACKUP_PREFIX: &str = "react-native-";
pub const ENGINE_DIR: &str = "Chromium";
pub const ENGINE_LOCK: &str = "Chromium/SingletonLock";
pub const ENGINE_FILES: &[&str] = &["Preferences", "Secure Preferences"];
pub const ENGINE_ROOT_FILES: &[&str] = &["Local State", "Last Version"];
pub const APP_EXECUTABLES: &[&str] = &["Ardia", "ardia", "Netnyahoo"];
pub const ADOPTIONS: &str = "gpui_adoptions";
pub const ADOPTION_FAILURES: &str = "gpui_adoption_failures";
pub const BESIDE_REFUSALS: &str = "gpui_refused_beside_running_app";
pub const MANIFEST_FILE: &str = "session-files.json";
pub const MANIFEST_VERSION: u64 = 2;
pub const TEST_ENGINE_GATE_ENV: &str = "ARDIA_TEST_ENGINE_GATE";
pub const TEST_ENGINE_GATE_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);
pub const TEST_ADOPT_ENV: &str = "ARDIA_TEST_ADOPT";
pub const PARTIAL_PREFIX: &str = ".partial-";
pub const RECOPIES: &str = "gpui_adoption_recopies";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Pending {
    partial: PathBuf,
    name: String,
    stamp: u128,
    listed: Vec<Listed>,
    manifest_sha: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Adopted {
    pub backup: PathBuf,
    pub files: usize,
    pub recopied: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Prepared {
    Scratch,
    Fresh,
    Pending(Pending),
    AlreadyAdopted,
    BackupFailed(String),
    OtherAppRunning { pid: u32 },
}

pub fn adopts(scratch: bool, env: &dyn Fn(&str) -> Option<String>) -> bool {
    !scratch || env(TEST_ADOPT_ENV).as_deref() == Some("1")
}

pub fn test_engine_gate(scratch: bool, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    scratch
        .then(|| env(TEST_ENGINE_GATE_ENV))
        .flatten()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

pub fn wait_for_test_gate(config: &crate::cli::LaunchConfig) {
    let Some(gate) = test_engine_gate(config.scratch, &|name| std::env::var(name).ok()) else {
        return;
    };
    log::info!("waiting for {} before the engine starts", gate.display());
    let deadline = std::time::Instant::now() + TEST_ENGINE_GATE_LIMIT;
    while std::time::Instant::now() < deadline && !gate.exists() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

pub fn prepare(data_dir: &Path, adopts: bool) -> Prepared {
    if let Some(pid) = engine_lock_holder(data_dir) {
        return Prepared::OtherAppRunning { pid };
    }
    if !adopts {
        return Prepared::Scratch;
    }
    if adopted(data_dir) {
        return Prepared::AlreadyAdopted;
    }
    if !holds_a_session(data_dir) {
        return Prepared::Fresh;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    let pending = match begin(&RealFs, data_dir, stamp) {
        Ok(pending) => pending,
        Err(problem) => return Prepared::BackupFailed(problem.to_string()),
    };
    if let Some(pid) = engine_lock_holder(data_dir) {
        pending.abandon();
        return Prepared::OtherAppRunning { pid };
    }
    Prepared::Pending(pending)
}

pub fn holds_a_session(data_dir: &Path) -> bool {
    std::fs::read_dir(data_dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            (name == "session.json"
                || (name.starts_with("session-backup-") && name.ends_with(".json")))
                && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
    })
}

pub fn adopted(data_dir: &Path) -> bool {
    let Ok(bytes) = read_regular(data_dir, ADOPTED_FILE) else {
        return false;
    };
    let Ok(marker) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let Some(relative) = marker["backup"].as_str().filter(|relative| {
        relative.starts_with(&format!("{BACKUPS_DIR}/"))
            && relative.split('/').count() == 2
            && !relative
                .split('/')
                .any(|part| part == ".." || part == "." || part.is_empty())
    }) else {
        return false;
    };
    let (Some(files), Some(manifest_sha)) =
        (marker["files"].as_u64(), marker["manifestSha256"].as_str())
    else {
        return false;
    };
    let manifest = format!("{relative}/{MANIFEST_FILE}");
    digest_regular(data_dir, &manifest).is_ok_and(|(_, sha)| sha == manifest_sha)
        && backup_listing(&data_dir.join(relative)).is_some_and(|count| count as u64 == files)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn real_dir(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_dir()),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(problem) => Err(problem),
    }
}

fn regular_file(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_file()),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(problem) => Err(problem),
    }
}

fn not_regular(path: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("{} isn't a regular file inside its folder", path.display()),
    )
}

fn open_regular(root: &Path, relative: &str) -> std::io::Result<std::fs::File> {
    let parts: Vec<&str> = relative.split('/').collect();
    let mut at = root.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        at.push(part);
        if !real_dir(&at)? {
            return Err(not_regular(&root.join(relative)));
        }
    }
    let path = root.join(relative);
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(&path).map_err(|problem| {
        #[cfg(unix)]
        if problem.raw_os_error() == Some(libc::ELOOP) {
            return not_regular(&path);
        }
        problem
    })?;
    if !file.metadata()?.is_file() {
        return Err(not_regular(&path));
    }
    Ok(file)
}

fn read_regular(root: &Path, relative: &str) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    open_regular(root, relative)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn digest_regular(root: &Path, relative: &str) -> std::io::Result<(u64, String)> {
    let bytes = read_regular(root, relative)?;
    Ok((bytes.len() as u64, hex(&Sha256::digest(&bytes))))
}

pub fn backup_is_whole(backup: &Path) -> bool {
    backup_listing(backup).is_some()
}

fn backup_listing(backup: &Path) -> Option<usize> {
    if !real_dir(backup).ok()? {
        return None;
    }
    let bytes = read_regular(backup, MANIFEST_FILE).ok()?;
    let manifest = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    if manifest["version"].as_u64() != Some(MANIFEST_VERSION) {
        return None;
    }
    let files = manifest["files"].as_array()?;
    let mut seen = std::collections::HashSet::new();
    let whole = !files.is_empty()
        && files.iter().all(|file| {
            let (Some(path), Some(size), Some(sha)) = (
                file["path"].as_str(),
                file["size"].as_u64(),
                file["sha256"].as_str(),
            ) else {
                return false;
            };
            if path.is_empty()
                || path.starts_with('/')
                || path == MANIFEST_FILE
                || path
                    .split('/')
                    .any(|part| part == ".." || part == "." || part.is_empty())
                || !seen.insert(path.to_owned())
            {
                return false;
            }
            digest_regular(backup, path).is_ok_and(|(found, hash)| found == size && hash == sha)
        });
    whole.then_some(files.len())
}

fn kept_document(name: &str) -> bool {
    name != ADOPTED_FILE
        && !name.starts_with('.')
        && (name.ends_with(".json") || name.ends_with(".nns"))
}

fn engine_profiles(engine: &Path) -> std::io::Result<Vec<String>> {
    let mut profiles = Vec::new();
    for entry in std::fs::read_dir(engine)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let shown = name.to_string_lossy().into_owned();
        if shown == "Default" || shown.starts_with("Profile ") {
            let Some(name) = name.to_str() else {
                return Err(std::io::Error::other(format!(
                    "an engine profile folder's name isn't UTF-8: {shown}"
                )));
            };
            profiles.push(name.to_owned());
        }
    }
    profiles.sort();
    Ok(profiles)
}

fn kept_sources(data_dir: &Path) -> std::io::Result<Vec<String>> {
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(data_dir)? {
        let entry = entry?;
        let file = entry.file_name();
        let Some(file) = file.to_str() else {
            if kept_document(&file.to_string_lossy()) {
                return Err(std::io::Error::other(format!(
                    "a document's name isn't UTF-8: {}",
                    file.to_string_lossy()
                )));
            }
            continue;
        };
        if kept_document(file) && entry.file_type()?.is_file() {
            sources.push(file.to_owned());
        }
    }
    let engine = data_dir.join(ENGINE_DIR);
    if real_dir(&engine)? {
        for file in ENGINE_ROOT_FILES {
            if regular_file(&engine.join(file))? {
                sources.push(format!("{ENGINE_DIR}/{file}"));
            }
        }
        for profile in engine_profiles(&engine)? {
            for file in ENGINE_FILES {
                if regular_file(&engine.join(&profile).join(file))? {
                    sources.push(format!("{ENGINE_DIR}/{profile}/{file}"));
                }
            }
        }
    }
    sources.sort();
    Ok(sources)
}

fn source_listing(data_dir: &Path, sources: &[String]) -> std::io::Result<Vec<Listed>> {
    sources
        .iter()
        .map(|path| {
            digest_regular(data_dir, path).map(|(size, sha256)| Listed {
                path: path.clone(),
                size,
                sha256,
            })
        })
        .collect()
}

fn copy_into(
    fs: &dyn Durable,
    data_dir: &Path,
    partial: &Path,
    sources: &[String],
) -> std::io::Result<(Vec<Listed>, String)> {
    std::fs::create_dir_all(partial)?;
    let mut folders = std::collections::BTreeSet::new();
    for path in sources {
        let to = partial.join(path);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
            folders.insert(parent.to_path_buf());
        }
        let mut from = open_regular(data_dir, path)?;
        let mut copy = std::fs::File::create(&to)?;
        std::io::copy(&mut from, &mut copy)?;
        drop(copy);
        fs.fsync(&to)?;
    }
    for folder in folders.iter().rev() {
        fs.fsync_dir(folder)?;
    }
    let listed = source_listing(partial, sources)?;
    let entries: Vec<serde_json::Value> = listed
        .iter()
        .map(|file| serde_json::json!({ "path": file.path, "size": file.size, "sha256": file.sha256 }))
        .collect();
    let manifest = serde_json::to_vec_pretty(
        &serde_json::json!({ "version": MANIFEST_VERSION, "files": entries }),
    )?;
    let manifest_sha = hex(&Sha256::digest(&manifest));
    std::fs::write(partial.join(MANIFEST_FILE), manifest)?;
    fs.fsync(&partial.join(MANIFEST_FILE))?;
    fs.fsync_dir(partial)?;
    Ok((listed, manifest_sha))
}

fn clear_partials(backups: &Path) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(backups) {
        Ok(entries) => entries,
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(problem) => return Err(problem),
    };
    for entry in entries {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(PARTIAL_PREFIX)
        {
            if entry.file_type()?.is_dir() {
                std::fs::remove_dir_all(entry.path())?;
            } else {
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

pub fn begin(fs: &dyn Durable, data_dir: &Path, stamp: u128) -> std::io::Result<Pending> {
    let backups = data_dir.join(BACKUPS_DIR);
    clear_partials(&backups)?;
    let name = (0..)
        .map(|n: u32| match n {
            0 => format!("{BACKUP_PREFIX}{stamp}"),
            n => format!("{BACKUP_PREFIX}{stamp}-{n}"),
        })
        .find(|name| !backups.join(name).exists())
        .unwrap_or_else(|| format!("{BACKUP_PREFIX}{stamp}"));
    let partial = backups.join(format!("{PARTIAL_PREFIX}{name}"));
    let copied =
        kept_sources(data_dir).and_then(|sources| copy_into(fs, data_dir, &partial, &sources));
    match copied {
        Ok((listed, manifest_sha)) => Ok(Pending {
            partial,
            name,
            stamp,
            listed,
            manifest_sha,
        }),
        Err(problem) => {
            let _ = std::fs::remove_dir_all(&partial);
            Err(problem)
        }
    }
}

impl Pending {
    pub fn partial(&self) -> &Path {
        &self.partial
    }

    pub fn abandon(self) {
        match std::fs::remove_dir_all(&self.partial) {
            Ok(()) => log::info!(
                "dropped the copy of the React Native documents: this start didn't own the folder"
            ),
            Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => {}
            Err(problem) => log::warn!("couldn't drop {}: {problem}", self.partial.display()),
        }
    }

    pub fn commit(self, fs: &dyn Durable, data_dir: &Path) -> std::io::Result<Adopted> {
        let result = self.commit_owned(fs, data_dir);
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&self.partial);
        }
        result
    }

    fn commit_owned(&self, fs: &dyn Durable, data_dir: &Path) -> std::io::Result<Adopted> {
        let sources = kept_sources(data_dir)?;
        let unchanged = source_listing(data_dir, &sources).is_ok_and(|now| now == self.listed)
            && real_dir(&self.partial)?
            && backup_listing(&self.partial) == Some(self.listed.len());
        let (files, manifest_sha) = if unchanged {
            (self.listed.len(), self.manifest_sha.clone())
        } else {
            log::info!(
                "the React Native documents changed after the first copy; copying them again now that this app owns the folder"
            );
            std::fs::remove_dir_all(&self.partial).or_else(|problem| match problem.kind() {
                std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(problem),
            })?;
            let (listed, manifest_sha) = copy_into(fs, data_dir, &self.partial, &sources)?;
            (listed.len(), manifest_sha)
        };
        let backups = data_dir.join(BACKUPS_DIR);
        let kept = backups.join(&self.name);
        std::fs::rename(&self.partial, &kept)?;
        fs.fsync_dir(&backups)?;
        let marker = serde_json::json!({
            "version": 1,
            "adoptedAt": self.stamp as u64,
            "backup": format!("{BACKUPS_DIR}/{}", self.name),
            "files": files,
            "manifestSha256": manifest_sha,
            "app": crate::cli::app_version(),
        });
        let marker_partial = data_dir.join(format!(".{ADOPTED_FILE}.partial"));
        std::fs::write(&marker_partial, serde_json::to_vec_pretty(&marker)?)?;
        fs.fsync(&marker_partial)?;
        std::fs::rename(&marker_partial, data_dir.join(ADOPTED_FILE))?;
        fs.fsync_dir(data_dir)?;
        Ok(Adopted {
            backup: kept,
            files,
            recopied: !unchanged,
        })
    }
}

pub fn lock_owner(target: &str) -> Option<(String, u32)> {
    let (host, pid) = target.rsplit_once('-')?;
    let pid = pid.parse::<u32>().ok().filter(|pid| *pid > 0)?;
    (!host.is_empty()).then(|| (host.to_owned(), pid))
}

pub fn is_app_executable(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| APP_EXECUTABLES.contains(&name))
}

#[cfg(target_os = "macos")]
fn executable_of(pid: u32) -> Option<PathBuf> {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let written = unsafe {
        libc::proc_pidpath(
            pid as libc::c_int,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        )
    };
    if written <= 0 {
        return None;
    }
    buffer.truncate(written as usize);
    String::from_utf8(buffer).ok().map(PathBuf::from)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn executable_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(unix)]
fn holder(data_dir: &Path) -> Option<u32> {
    let target = std::fs::read_link(data_dir.join(ENGINE_LOCK)).ok()?;
    let (host, pid) = lock_owner(target.to_str()?)?;
    if host != this_host()? || pid == std::process::id() {
        return None;
    }
    executable_of(pid)
        .filter(|path| is_app_executable(path))
        .map(|_| pid)
}

#[cfg(unix)]
fn engine_lock_holder(data_dir: &Path) -> Option<u32> {
    holder(data_dir)
}

#[cfg(not(unix))]
fn engine_lock_holder(_: &Path) -> Option<u32> {
    None
}

#[cfg(unix)]
fn this_host() -> Option<String> {
    let mut buffer = [0u8; 256];
    let made = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
    if made != 0 {
        return None;
    }
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    std::str::from_utf8(&buffer[..end]).ok().map(str::to_owned)
}

pub const RUNNING_TITLE: &str = "Ardia is already open";
pub const RUNNING_DETAIL: &str =
    "Another copy of Ardia is using your tabs and profiles. Quit it, then open Ardia again.";
pub const BACKUP_TITLE: &str = "Ardia couldn't start";
pub const BACKUP_DETAIL: &str = "Before its first start, the new Ardia keeps a copy of your tabs and settings, and that copy couldn't be saved. Nothing was changed. Check that your disk has free space, then open Ardia again.";

pub fn refuse_beside(pid: u32, background: bool) -> i32 {
    log::error!("another app (pid {pid}) holds this data folder's engine; not starting beside it");
    ardia_telemetry::counts::add(BESIDE_REFUSALS, 1);
    if !background {
        alert(RUNNING_TITLE, RUNNING_DETAIL);
    }
    3
}

pub fn refuse_without_backup(problem: &str, background: bool) -> i32 {
    log::error!("couldn't keep a copy of the React Native documents, so not starting: {problem}");
    ardia_telemetry::counts::add(ADOPTION_FAILURES, 1);
    if !background {
        alert(BACKUP_TITLE, BACKUP_DETAIL);
    }
    4
}

#[cfg(target_os = "macos")]
fn alert(title: &str, detail: &str) {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    unsafe {
        let _: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let alert: Option<Retained<AnyObject>> = msg_send![class!(NSAlert), new];
        let Some(alert) = alert else { return };
        let title = NSString::from_str(title);
        let detail = NSString::from_str(detail);
        let ok = NSString::from_str("OK");
        let _: () = msg_send![&*alert, setMessageText: &*title];
        let _: () = msg_send![&*alert, setInformativeText: &*detail];
        let _: Option<Retained<AnyObject>> = msg_send![&*alert, addButtonWithTitle: &*ok];
        let _: isize = msg_send![&*alert, runModal];
    }
}

#[cfg(not(target_os = "macos"))]
fn alert(_: &str, _: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        dir
    }

    fn adopt_now(dir: &Path) -> Result<Adopted, Prepared> {
        match prepare(dir, true) {
            Prepared::Pending(pending) => Ok(pending.commit(&RealFs, dir).expect("commit")),
            other => Err(other),
        }
    }

    fn react_native_folder() -> tempfile::TempDir {
        folder_with(&[
            ("session.json", "{\"version\":11}"),
            ("sync-state.nns", "state"),
            ("plugins.json", "{}"),
            ("Chromium/Local State", "{\"profile\":{}}"),
            ("Chromium/Default/Preferences", "{\"a\":1}"),
            ("Chromium/Default/Secure Preferences", "{\"protection\":{}}"),
            ("Chromium/Default/Cookies", "sqlite"),
            ("Chromium/Profile p-1/Preferences", "{\"b\":2}"),
            ("ardia.lock", ""),
        ])
    }

    #[test]
    fn a_react_native_folder_is_copied_once_with_the_engine_preferences() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, files, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        assert_eq!(files, 7);
        assert_eq!(
            std::fs::read_to_string(backup.join("session.json")).unwrap(),
            "{\"version\":11}"
        );
        assert!(backup.join("sync-state.nns").is_file());
        assert!(backup.join("Chromium/Local State").is_file());
        assert!(backup.join("Chromium/Default/Secure Preferences").is_file());
        assert!(backup.join("Chromium/Profile p-1/Preferences").is_file());
        assert!(!backup.join("Chromium/Default/Cookies").exists());
        assert!(!backup.join("ardia.lock").exists());
        let marker: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join(ADOPTED_FILE)).unwrap()).unwrap();
        assert_eq!(dir.path().join(marker["backup"].as_str().unwrap()), backup);
        let _ = std::fs::remove_file(dir.path().join(ENGINE_LOCK));
        assert_eq!(prepare(dir.path(), true), Prepared::AlreadyAdopted);
        let kept = std::fs::read_dir(dir.path().join(BACKUPS_DIR))
            .unwrap()
            .count();
        assert_eq!(kept, 1);
    }

    #[test]
    fn a_marker_whose_backup_is_gone_is_not_trusted() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        std::fs::remove_dir_all(&backup).unwrap();
        let _ = std::fs::remove_file(dir.path().join(ENGINE_LOCK));
        assert!(!adopted(dir.path()));
        assert!(adopt_now(dir.path()).is_ok());
    }

    #[test]
    fn a_marker_pointing_outside_the_backups_is_not_trusted() {
        let dir = folder_with(&[
            ("session.json", "{}"),
            (ADOPTED_FILE, "{\"backup\":\"../elsewhere\"}"),
        ]);
        assert!(!adopted(dir.path()));
    }

    #[test]
    fn the_react_native_files_are_left_as_they_were() {
        let dir = react_native_folder();
        adopt_now(dir.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("session.json")).unwrap(),
            "{\"version\":11}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Chromium/Default/Preferences")).unwrap(),
            "{\"a\":1}"
        );
    }

    #[test]
    fn a_folder_with_only_session_backups_is_adopted() {
        let dir = folder_with(&[("session-backup-2.json", "{}"), ("plugins.json", "{}")]);
        assert!(matches!(
            adopt_now(dir.path()),
            Ok(Adopted { files: 2, .. })
        ));
    }

    #[test]
    fn a_backup_that_cant_be_written_stops_the_start_and_writes_no_marker() {
        let dir = folder_with(&[
            ("session.json", "{}"),
            (BACKUPS_DIR, "a file, not a folder"),
        ]);
        assert!(matches!(
            prepare(dir.path(), true),
            Prepared::BackupFailed(_)
        ));
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        assert!(!adopted(dir.path()));
    }

    #[test]
    fn a_partial_backup_from_a_killed_start_is_replaced() {
        let dir = react_native_folder();
        let leftover = dir.path().join(BACKUPS_DIR).join(".partial-react-native-7");
        let older = dir.path().join(BACKUPS_DIR).join(".partial-react-native-3");
        for half in [&leftover, &older] {
            std::fs::create_dir_all(half).unwrap();
            std::fs::write(half.join("session.json"), "half").unwrap();
        }
        let pending = begin(&RealFs, dir.path(), 7).unwrap();
        assert!(
            !older.exists(),
            "a killed start's partial copy under another name"
        );
        assert_eq!(
            std::fs::read_to_string(leftover.join("session.json")).unwrap(),
            "{\"version\":11}",
            "the same name holds a whole new copy, not the half one"
        );
        let backup = pending.commit(&RealFs, dir.path()).unwrap().backup;
        assert!(!leftover.exists());
        assert_eq!(
            std::fs::read_to_string(backup.join("session.json")).unwrap(),
            "{\"version\":11}"
        );
    }

    #[test]
    fn scratch_and_fresh_folders_get_no_copy() {
        let scratch = folder_with(&[("session.json", "{}")]);
        assert_eq!(prepare(scratch.path(), false), Prepared::Scratch);
        assert!(!scratch.path().join(ADOPTED_FILE).exists());
        let fresh = folder_with(&[]);
        assert_eq!(prepare(fresh.path(), true), Prepared::Fresh);
        assert!(!fresh.path().join(BACKUPS_DIR).exists());
    }

    #[test]
    fn the_engine_lock_names_its_host_and_pid() {
        assert_eq!(
            lock_owner("studio.local-4242"),
            Some(("studio.local".into(), 4242))
        );
        assert_eq!(lock_owner("host-0"), None);
        assert_eq!(lock_owner("-12"), None);
        assert_eq!(lock_owner("nohyphen"), None);
    }

    #[test]
    fn only_ardia_executables_hold_the_lock() {
        assert!(is_app_executable(Path::new(
            "/Applications/Ardia.app/Contents/MacOS/Ardia"
        )));
        assert!(is_app_executable(Path::new(
            "/tmp/x/Ardia.app/Contents/MacOS/ardia"
        )));
        assert!(!is_app_executable(Path::new("/bin/sleep")));
        assert!(!is_app_executable(Path::new("/bin/zsh")));
    }

    #[test]
    fn a_start_writes_nothing_into_the_engine_folder() {
        let fresh = folder_with(&[]);
        assert_eq!(prepare(fresh.path(), true), Prepared::Fresh);
        assert!(!fresh.path().join(ENGINE_DIR).exists());
        let kept = react_native_folder();
        adopt_now(kept.path()).unwrap();
        assert!(std::fs::symlink_metadata(kept.path().join(ENGINE_LOCK)).is_err());
        let names: Vec<String> = std::fs::read_dir(kept.path().join(ENGINE_DIR))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        let mut names = names;
        names.sort();
        assert_eq!(names, ["Default", "Local State", "Profile p-1"]);
    }

    #[test]
    fn a_marker_must_match_its_manifest_and_file_count() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, files, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        assert!(adopted(dir.path()));
        let marker_path = dir.path().join(ADOPTED_FILE);
        let marker: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&marker_path).unwrap()).unwrap();
        let mut fewer = marker.clone();
        fewer["files"] = serde_json::json!(files - 1);
        std::fs::write(&marker_path, serde_json::to_vec(&fewer).unwrap()).unwrap();
        assert!(
            !adopted(dir.path()),
            "a marker counting other files than the manifest"
        );
        std::fs::write(&marker_path, serde_json::to_vec(&marker).unwrap()).unwrap();
        assert!(adopted(dir.path()));
        let manifest = backup.join(MANIFEST_FILE);
        let mut listed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        let first = listed["files"][0].clone();
        listed["files"].as_array_mut().unwrap().pop();
        listed["files"].as_array_mut().unwrap().push(first);
        std::fs::write(&manifest, serde_json::to_vec(&listed).unwrap()).unwrap();
        assert!(
            !backup_is_whole(&backup),
            "a manifest listing one file twice"
        );
        assert!(
            !adopted(dir.path()),
            "a manifest that isn't the one the marker hashed"
        );
        let mut no_manifest = marker;
        no_manifest
            .as_object_mut()
            .unwrap()
            .remove("manifestSha256");
        std::fs::write(&marker_path, serde_json::to_vec(&no_manifest).unwrap()).unwrap();
        assert!(!adopted(dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_engine_folder_stops_the_backup() {
        use std::os::unix::fs::PermissionsExt;
        let dir = react_native_folder();
        let engine = dir.path().join(ENGINE_DIR);
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o000)).unwrap();
        let prepared = prepare(dir.path(), true);
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            matches!(prepared, Prepared::BackupFailed(_)),
            "{prepared:?}"
        );
        assert!(!dir.path().join(ADOPTED_FILE).exists());
    }

    #[test]
    fn the_engine_gate_is_only_for_scratch_instances() {
        let named = |name: &str| (name == TEST_ENGINE_GATE_ENV).then(|| "/tmp/gate".to_owned());
        assert_eq!(
            test_engine_gate(true, &named),
            Some(PathBuf::from("/tmp/gate"))
        );
        assert_eq!(test_engine_gate(false, &named), None);
        assert_eq!(test_engine_gate(true, &|_| None), None);
        assert_eq!(test_engine_gate(true, &|_| Some(String::new())), None);
    }

    #[test]
    fn a_backup_missing_a_file_or_with_a_changed_one_is_not_trusted() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        assert!(backup_is_whole(&backup));
        std::fs::remove_file(backup.join("session.json")).unwrap();
        assert!(!adopted(dir.path()));
        assert!(adopt_now(dir.path()).is_ok());
        let Some(newest) = std::fs::read_dir(dir.path().join(BACKUPS_DIR))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| backup_is_whole(path))
            .max()
        else {
            panic!("no whole backup");
        };
        std::fs::write(newest.join("Chromium/Default/Preferences"), "{\"a\":2}").unwrap();
        assert!(!backup_is_whole(&newest));
        std::fs::write(newest.join("Chromium/Default/Preferences"), "{\"a\":1}").unwrap();
        assert!(backup_is_whole(&newest));
        std::fs::write(newest.join(MANIFEST_FILE), "{\"version\":2,\"files\":[{\"path\":\"../session.json\",\"size\":1,\"sha256\":\"x\"}]}").unwrap();
        assert!(!backup_is_whole(&newest));
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_held_by_a_process_that_isnt_ardia_is_stale() {
        let dir = folder_with(&[("session.json", "{}")]);
        std::fs::create_dir_all(dir.path().join(ENGINE_DIR)).unwrap();
        let host = this_host().unwrap();
        let mut other = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        std::os::unix::fs::symlink(
            format!("{host}-{}", other.id()),
            dir.path().join(ENGINE_LOCK),
        )
        .unwrap();
        assert!(adopt_now(dir.path()).is_ok());
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_live_ardia_process_holding_the_lock_stops_the_start() {
        let dir = folder_with(&[("session.json", "{}")]);
        std::fs::create_dir_all(dir.path().join(ENGINE_DIR)).unwrap();
        let fake = tempfile::tempdir().unwrap();
        let executable = fake.path().join("Ardia");
        std::fs::copy("/bin/sleep", &executable).unwrap();
        let mut other = std::process::Command::new(&executable)
            .arg("30")
            .spawn()
            .unwrap();
        let host = this_host().unwrap();
        std::os::unix::fs::symlink(
            format!("{host}-{}", other.id()),
            dir.path().join(ENGINE_LOCK),
        )
        .unwrap();
        assert_eq!(
            prepare(dir.path(), true),
            Prepared::OtherAppRunning { pid: other.id() }
        );
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        assert!(!dir.path().join(BACKUPS_DIR).exists());
        other.kill().unwrap();
        other.wait().unwrap();
        assert!(adopt_now(dir.path()).is_ok());
    }

    #[test]
    fn a_start_writes_no_marker_until_it_owns_the_folder() {
        let dir = react_native_folder();
        let Prepared::Pending(pending) = prepare(dir.path(), true) else {
            panic!("no pending copy");
        };
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        assert!(!adopted(dir.path()));
        let names: Vec<String> = std::fs::read_dir(dir.path().join(BACKUPS_DIR))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.len() == 1 && names[0].starts_with(PARTIAL_PREFIX),
            "only a partial copy before the engine owns the folder: {names:?}"
        );
        let committed = pending.commit(&RealFs, dir.path()).unwrap();
        assert!(!committed.recopied);
        assert!(adopted(dir.path()));
        assert_eq!(prepare(dir.path(), true), Prepared::AlreadyAdopted);
    }

    #[test]
    fn a_start_whose_engine_never_owned_the_folder_leaves_no_copy_or_marker() {
        let dir = react_native_folder();
        let Prepared::Pending(pending) = prepare(dir.path(), true) else {
            panic!("no pending copy");
        };
        pending.abandon();
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        assert_eq!(
            std::fs::read_dir(dir.path().join(BACKUPS_DIR))
                .unwrap()
                .count(),
            0
        );
        assert!(matches!(prepare(dir.path(), true), Prepared::Pending(_)));
    }

    #[test]
    fn documents_written_after_the_first_copy_are_copied_again_once_the_folder_is_owned() {
        let dir = react_native_folder();
        let Prepared::Pending(pending) = prepare(dir.path(), true) else {
            panic!("no pending copy");
        };
        std::fs::write(dir.path().join("session.json"), "{\"version\":12}").unwrap();
        std::fs::write(dir.path().join("late.json"), "{\"late\":true}").unwrap();
        std::fs::write(dir.path().join("Chromium/Default/Preferences"), "{\"a\":3}").unwrap();
        let committed = pending.commit(&RealFs, dir.path()).unwrap();
        assert!(committed.recopied);
        assert_eq!(committed.files, 8);
        assert_eq!(
            std::fs::read_to_string(committed.backup.join("session.json")).unwrap(),
            "{\"version\":12}"
        );
        assert_eq!(
            std::fs::read_to_string(committed.backup.join("late.json")).unwrap(),
            "{\"late\":true}"
        );
        assert_eq!(
            std::fs::read_to_string(committed.backup.join("Chromium/Default/Preferences")).unwrap(),
            "{\"a\":3}"
        );
        assert!(adopted(dir.path()));
    }

    #[test]
    fn a_partial_copy_changed_before_the_commit_is_made_again() {
        let dir = react_native_folder();
        let Prepared::Pending(pending) = prepare(dir.path(), true) else {
            panic!("no pending copy");
        };
        std::fs::write(pending.partial().join("session.json"), "tampered").unwrap();
        let committed = pending.commit(&RealFs, dir.path()).unwrap();
        assert!(committed.recopied);
        assert_eq!(
            std::fs::read_to_string(committed.backup.join("session.json")).unwrap(),
            "{\"version\":11}"
        );
        assert!(adopted(dir.path()));
    }

    #[test]
    fn scratch_instances_adopt_only_when_a_test_asks() {
        assert!(adopts(false, &|_| None));
        assert!(!adopts(true, &|_| None));
        assert!(adopts(true, &|name| (name == TEST_ADOPT_ENV)
            .then(|| "1".to_owned())));
        assert!(!adopts(true, &|name| (name == TEST_ADOPT_ENV)
            .then(|| "0".to_owned())));
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_file_swapped_for_a_link_is_not_trusted() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        let preferences = backup.join("Chromium/Default/Preferences");
        let elsewhere = tempfile::tempdir().unwrap();
        let outside = elsewhere.path().join("Preferences");
        std::fs::copy(&preferences, &outside).unwrap();
        std::fs::remove_file(&preferences).unwrap();
        std::os::unix::fs::symlink(&outside, &preferences).unwrap();
        assert!(
            !backup_is_whole(&backup),
            "a linked file with the same bytes"
        );
        assert!(!adopted(dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_folder_swapped_for_a_link_is_not_trusted() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        let elsewhere = tempfile::tempdir().unwrap();
        let moved = elsewhere.path().join("copy");
        std::fs::rename(&backup, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &backup).unwrap();
        assert!(!adopted(dir.path()), "the whole backup behind a link");
        std::fs::remove_file(&backup).unwrap();
        std::fs::create_dir(&backup).unwrap();
        std::fs::rename(moved.join(MANIFEST_FILE), backup.join(MANIFEST_FILE)).unwrap();
        std::os::unix::fs::symlink(moved.join("Chromium"), backup.join("Chromium")).unwrap();
        for name in ["session.json", "sync-state.nns", "plugins.json"] {
            std::fs::rename(moved.join(name), backup.join(name)).unwrap();
        }
        assert!(
            !backup_is_whole(&backup),
            "a folder inside the backup behind a link"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_engine_file_is_not_copied_through_its_link() {
        let dir = react_native_folder();
        let elsewhere = tempfile::tempdir().unwrap();
        let outside = elsewhere.path().join("secret");
        std::fs::write(&outside, "not the profile's").unwrap();
        let preferences = dir.path().join("Chromium/Profile p-1/Preferences");
        std::fs::remove_file(&preferences).unwrap();
        std::os::unix::fs::symlink(&outside, &preferences).unwrap();
        let Ok(Adopted { backup, files, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        assert_eq!(files, 6);
        assert!(!backup.join("Chromium/Profile p-1/Preferences").exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_engine_file_whose_metadata_cant_be_read_stops_the_backup() {
        use std::os::unix::fs::PermissionsExt;
        let dir = react_native_folder();
        let profile = dir.path().join("Chromium/Default");
        std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o000)).unwrap();
        let prepared = prepare(dir.path(), true);
        std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            matches!(prepared, Prepared::BackupFailed(_)),
            "an unreadable profile isn't an empty one: {prepared:?}"
        );
        assert!(!dir.path().join(ADOPTED_FILE).exists());
    }
}
