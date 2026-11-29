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
pub const ENGINE_PROFILE_IN_USE: i32 = 21;
pub const ENGINE_NOTIFIED_OTHER_INSTANCE: i32 = 24;

#[derive(Debug, PartialEq, Eq)]
pub enum Prepared {
    Scratch,
    Fresh,
    Adopted { backup: PathBuf, files: usize },
    AlreadyAdopted,
    BackupFailed(String),
    OtherAppRunning { pid: u32 },
}

pub fn engine_handed_the_profile_away(exit: i32) -> bool {
    exit == ENGINE_PROFILE_IN_USE || exit == ENGINE_NOTIFIED_OTHER_INSTANCE
}

pub fn prepare(data_dir: &Path, scratch: bool) -> Prepared {
    if let Some(pid) = engine_lock_holder(data_dir) {
        return Prepared::OtherAppRunning { pid };
    }
    if scratch {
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
    match keep_copy(&RealFs, data_dir, stamp) {
        Ok((backup, files)) => Prepared::Adopted { backup, files },
        Err(problem) => Prepared::BackupFailed(problem.to_string()),
    }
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
    let Ok(bytes) = std::fs::read(data_dir.join(ADOPTED_FILE)) else {
        return false;
    };
    let Ok(marker) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    marker["backup"]
        .as_str()
        .filter(|relative| {
            relative.starts_with(BACKUPS_DIR) && !relative.split('/').any(|part| part == "..")
        })
        .is_some_and(|relative| backup_is_whole(&data_dir.join(relative)))
}

fn digest_of(path: &Path) -> std::io::Result<(u64, String)> {
    let bytes = std::fs::read(path)?;
    let hash = Sha256::digest(&bytes);
    Ok((
        bytes.len() as u64,
        hash.iter().map(|b| format!("{b:02x}")).collect(),
    ))
}

pub fn backup_is_whole(backup: &Path) -> bool {
    let Ok(bytes) = std::fs::read(backup.join(MANIFEST_FILE)) else {
        return false;
    };
    let Ok(manifest) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    if manifest["version"].as_u64() != Some(MANIFEST_VERSION) {
        return false;
    }
    let Some(files) = manifest["files"].as_array() else {
        return false;
    };
    !files.is_empty()
        && files.iter().all(|file| {
            let (Some(path), Some(size), Some(sha)) = (
                file["path"].as_str(),
                file["size"].as_u64(),
                file["sha256"].as_str(),
            ) else {
                return false;
            };
            if path.is_empty() || path.starts_with('/') || path.split('/').any(|part| part == "..")
            {
                return false;
            }
            digest_of(&backup.join(path)).is_ok_and(|(found, hash)| found == size && hash == sha)
        })
}

fn kept_document(name: &str) -> bool {
    name != ADOPTED_FILE
        && !name.starts_with('.')
        && (name.ends_with(".json") || name.ends_with(".nns"))
}

fn engine_profiles(data_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(data_dir.join(ENGINE_DIR)) else {
        return Vec::new();
    };
    let mut profiles: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|name| name == "Default" || name.starts_with("Profile "))
        .collect();
    profiles.sort();
    profiles
}

fn copy_durably(fs: &dyn Durable, from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::copy(from, to)?;
    fs.fsync(to)
}

pub fn keep_copy(
    fs: &dyn Durable,
    data_dir: &Path,
    stamp: u128,
) -> std::io::Result<(PathBuf, usize)> {
    let backups = data_dir.join(BACKUPS_DIR);
    let name = (0..)
        .map(|n: u32| match n {
            0 => format!("{BACKUP_PREFIX}{stamp}"),
            n => format!("{BACKUP_PREFIX}{stamp}-{n}"),
        })
        .find(|name| !backups.join(name).exists())
        .unwrap_or_else(|| format!("{BACKUP_PREFIX}{stamp}"));
    let partial = backups.join(format!(".partial-{name}"));
    if partial.exists() {
        std::fs::remove_dir_all(&partial)?;
    }
    std::fs::create_dir_all(&partial)?;
    let mut copied: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(data_dir)? {
        let entry = entry?;
        let file = entry.file_name();
        let Some(file) = file.to_str() else { continue };
        if !kept_document(file) || !entry.file_type()?.is_file() {
            continue;
        }
        copy_durably(fs, &entry.path(), &partial.join(file))?;
        copied.push(file.to_owned());
    }
    let engine = data_dir.join(ENGINE_DIR);
    let engine_copy = partial.join(ENGINE_DIR);
    for file in ENGINE_ROOT_FILES {
        if engine.join(file).is_file() {
            std::fs::create_dir_all(&engine_copy)?;
            copy_durably(fs, &engine.join(file), &engine_copy.join(file))?;
            copied.push(format!("{ENGINE_DIR}/{file}"));
        }
    }
    for profile in engine_profiles(data_dir) {
        for file in ENGINE_FILES {
            let source = engine.join(&profile).join(file);
            if !source.is_file() {
                continue;
            }
            let folder = engine_copy.join(&profile);
            std::fs::create_dir_all(&folder)?;
            copy_durably(fs, &source, &folder.join(file))?;
            copied.push(format!("{ENGINE_DIR}/{profile}/{file}"));
        }
        if engine_copy.join(&profile).is_dir() {
            fs.fsync_dir(&engine_copy.join(&profile))?;
        }
    }
    if engine_copy.is_dir() {
        fs.fsync_dir(&engine_copy)?;
    }
    copied.sort();
    let mut listed = Vec::with_capacity(copied.len());
    for path in &copied {
        let (size, sha256) = digest_of(&partial.join(path))?;
        listed.push(serde_json::json!({ "path": path, "size": size, "sha256": sha256 }));
    }
    let listing = serde_json::to_vec_pretty(
        &serde_json::json!({ "version": MANIFEST_VERSION, "files": listed }),
    )?;
    std::fs::write(partial.join(MANIFEST_FILE), listing)?;
    fs.fsync(&partial.join(MANIFEST_FILE))?;
    fs.fsync_dir(&partial)?;
    let kept = backups.join(&name);
    std::fs::rename(&partial, &kept)?;
    fs.fsync_dir(&backups)?;
    let relative = format!("{BACKUPS_DIR}/{name}");
    let marker = serde_json::json!({
        "version": 1,
        "adoptedAt": stamp as u64,
        "backup": relative,
        "files": copied.len(),
        "app": crate::cli::app_version(),
    });
    let marker_partial = data_dir.join(format!(".{ADOPTED_FILE}.partial"));
    std::fs::write(&marker_partial, serde_json::to_vec_pretty(&marker)?)?;
    fs.fsync(&marker_partial)?;
    std::fs::rename(&marker_partial, data_dir.join(ADOPTED_FILE))?;
    fs.fsync_dir(data_dir)?;
    Ok((kept, copied.len()))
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
        let Prepared::Adopted { backup, files } = prepare(dir.path(), false) else {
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
        assert_eq!(prepare(dir.path(), false), Prepared::AlreadyAdopted);
        let kept = std::fs::read_dir(dir.path().join(BACKUPS_DIR))
            .unwrap()
            .count();
        assert_eq!(kept, 1);
    }

    #[test]
    fn a_marker_whose_backup_is_gone_is_not_trusted() {
        let dir = react_native_folder();
        let Prepared::Adopted { backup, .. } = prepare(dir.path(), false) else {
            panic!("not adopted");
        };
        std::fs::remove_dir_all(&backup).unwrap();
        let _ = std::fs::remove_file(dir.path().join(ENGINE_LOCK));
        assert!(!adopted(dir.path()));
        assert!(matches!(
            prepare(dir.path(), false),
            Prepared::Adopted { .. }
        ));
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
        prepare(dir.path(), false);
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
            prepare(dir.path(), false),
            Prepared::Adopted { files: 2, .. }
        ));
    }

    #[test]
    fn a_backup_that_cant_be_written_stops_the_start_and_writes_no_marker() {
        let dir = folder_with(&[
            ("session.json", "{}"),
            (BACKUPS_DIR, "a file, not a folder"),
        ]);
        assert!(matches!(
            prepare(dir.path(), false),
            Prepared::BackupFailed(_)
        ));
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        assert!(!adopted(dir.path()));
    }

    #[test]
    fn a_partial_backup_from_a_killed_start_is_replaced() {
        let dir = react_native_folder();
        let leftover = dir.path().join(BACKUPS_DIR).join(".partial-react-native-7");
        std::fs::create_dir_all(&leftover).unwrap();
        std::fs::write(leftover.join("session.json"), "half").unwrap();
        let (backup, _) = keep_copy(&RealFs, dir.path(), 7).unwrap();
        assert!(!leftover.exists());
        assert_eq!(
            std::fs::read_to_string(backup.join("session.json")).unwrap(),
            "{\"version\":11}"
        );
    }

    #[test]
    fn scratch_and_fresh_folders_get_no_copy() {
        let scratch = folder_with(&[("session.json", "{}")]);
        assert_eq!(prepare(scratch.path(), true), Prepared::Scratch);
        assert!(!scratch.path().join(ADOPTED_FILE).exists());
        let fresh = folder_with(&[]);
        assert_eq!(prepare(fresh.path(), false), Prepared::Fresh);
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
        assert_eq!(prepare(fresh.path(), false), Prepared::Fresh);
        assert!(!fresh.path().join(ENGINE_DIR).exists());
        let kept = react_native_folder();
        prepare(kept.path(), false);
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
    fn the_engine_handing_the_profile_to_another_app_is_told_apart() {
        assert!(engine_handed_the_profile_away(
            ENGINE_NOTIFIED_OTHER_INSTANCE
        ));
        assert!(engine_handed_the_profile_away(ENGINE_PROFILE_IN_USE));
        assert!(!engine_handed_the_profile_away(0));
        assert!(!engine_handed_the_profile_away(1));
    }

    #[test]
    fn a_backup_missing_a_file_or_with_a_changed_one_is_not_trusted() {
        let dir = react_native_folder();
        let Prepared::Adopted { backup, .. } = prepare(dir.path(), false) else {
            panic!("not adopted");
        };
        assert!(backup_is_whole(&backup));
        std::fs::remove_file(backup.join("session.json")).unwrap();
        assert!(!adopted(dir.path()));
        assert!(matches!(
            prepare(dir.path(), false),
            Prepared::Adopted { .. }
        ));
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
        assert!(matches!(
            prepare(dir.path(), false),
            Prepared::Adopted { .. }
        ));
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
            prepare(dir.path(), false),
            Prepared::OtherAppRunning { pid: other.id() }
        );
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        assert!(!dir.path().join(BACKUPS_DIR).exists());
        other.kill().unwrap();
        other.wait().unwrap();
        assert!(matches!(
            prepare(dir.path(), false),
            Prepared::Adopted { .. }
        ));
    }
}
