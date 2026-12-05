use std::fs::{File, TryLockError};
use std::path::Path;

pub const START_SLACK_SECS: u64 = 1;

pub struct FileLock(File);

pub enum TryLock {
    Held(FileLock),
    Busy(File),
    Failed(File),
}

impl FileLock {
    pub fn acquire(file: File) -> Option<FileLock> {
        file.lock().ok()?;
        Some(FileLock(file))
    }

    pub fn try_acquire(file: File) -> TryLock {
        match file.try_lock() {
            Ok(()) => TryLock::Held(FileLock(file)),
            Err(TryLockError::WouldBlock) => TryLock::Busy(file),
            Err(TryLockError::Error(_)) => TryLock::Failed(file),
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Folder,
    File,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryStamp {
    pub kind: EntryKind,
    pub writable: bool,
    pub executable: Option<bool>,
    pub stamp: [u64; 9],
}

impl EntryStamp {
    pub fn same_object(&self, other: &EntryStamp) -> bool {
        self.stamp[..3] == other.stamp[..3]
    }
}

pub fn is_real_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !is_reparse(&meta))
}

pub fn is_reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub fn modified_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs())
}

pub fn process_live_since(pid: u32, written_secs: u64) -> bool {
    process::live_since(pid, written_secs)
}

pub mod pointer {
    use std::path::Path;

    pub const LIMIT: usize = 4096;

    #[cfg(unix)]
    pub fn read(folder: &Path, name: &str) -> Option<String> {
        let path = folder.join(name);
        if !std::fs::symlink_metadata(&path)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
        std::fs::read_link(path)
            .ok()?
            .into_os_string()
            .into_string()
            .ok()
    }

    #[cfg(unix)]
    pub fn swap(folder: &Path, name: &str, target: &str) -> bool {
        let path = folder.join(name);
        if std::fs::symlink_metadata(&path).is_ok_and(|meta| !meta.file_type().is_symlink()) {
            return false;
        }
        let temporary = folder.join(format!(".{name}.{}", super::unique_tag()));
        if std::os::unix::fs::symlink(target, &temporary).is_err() {
            return false;
        }
        if std::fs::rename(&temporary, &path).is_err() {
            let _ = std::fs::remove_file(&temporary);
            return false;
        }
        true
    }

    #[cfg(unix)]
    pub fn remove(folder: &Path, name: &str) -> bool {
        read(folder, name).is_some() && std::fs::remove_file(folder.join(name)).is_ok()
    }

    #[cfg(windows)]
    pub fn read(folder: &Path, name: &str) -> Option<String> {
        let folder = crate::plugins::beneath::Folder::open(folder).ok()?;
        let bytes = folder.read_bounded(name, LIMIT).ok()??;
        let text = String::from_utf8(bytes).ok()?;
        let trimmed = text.trim();
        (!trimmed.is_empty() && !trimmed.contains(['\r', '\n', '\0'])).then(|| trimmed.to_owned())
    }

    #[cfg(windows)]
    pub fn swap(folder: &Path, name: &str, target: &str) -> bool {
        if target.is_empty() || target.len() > LIMIT || target.contains(['\r', '\n', '\0']) {
            return false;
        }
        crate::plugins::beneath::Folder::open(folder)
            .and_then(|folder| folder.replace(name, format!("{target}\r\n").as_bytes()))
            .is_ok()
    }

    #[cfg(windows)]
    pub fn remove(folder: &Path, name: &str) -> bool {
        read(folder, name).is_some()
            && crate::plugins::beneath::Folder::open(folder)
                .and_then(|folder| folder.delete_regular(name))
                .is_ok()
    }

    #[cfg(not(any(unix, windows)))]
    pub fn read(folder: &Path, name: &str) -> Option<String> {
        let _ = (folder, name);
        None
    }

    #[cfg(not(any(unix, windows)))]
    pub fn swap(folder: &Path, name: &str, target: &str) -> bool {
        let _ = (folder, name, target);
        false
    }

    #[cfg(not(any(unix, windows)))]
    pub fn remove(folder: &Path, name: &str) -> bool {
        let _ = (folder, name);
        false
    }
}

pub fn unique_tag() -> String {
    format!("{}-{}", std::process::id(), uuid::Uuid::new_v4().simple())
}

#[cfg(target_os = "macos")]
mod process {
    pub fn live_since(pid: u32, written_secs: u64) -> bool {
        let Some(pid) = i32::try_from(pid).ok().filter(|pid| *pid > 0) else {
            return false;
        };
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let read = unsafe {
            libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size)
        };
        read == size
            && info.pbi_status != libc::SZOMB
            && info.pbi_start_tvsec <= written_secs.saturating_add(super::START_SLACK_SECS)
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod process {
    pub fn live_since(pid: u32, _written_secs: u64) -> bool {
        i32::try_from(pid).is_ok_and(|pid| pid > 0)
            && std::fs::read(format!("/proc/{pid}/stat")).is_ok_and(|stat| live_from_stat(&stat))
    }

    pub fn live_from_stat(stat: &[u8]) -> bool {
        super::stat_fields(stat)
            .and_then(|mut fields| fields.next())
            .is_some_and(super::is_live_state)
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn stat_fields(stat: &[u8]) -> Option<impl Iterator<Item = &[u8]>> {
    let after_comm = stat.iter().rposition(|byte| *byte == b')')? + 1;
    Some(
        stat[after_comm..]
            .split(u8::is_ascii_whitespace)
            .filter(|field| !field.is_empty()),
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn is_live_state(state: &[u8]) -> bool {
    !matches!(state, b"Z" | b"X" | b"x")
}

#[cfg(windows)]
mod process {
    use windows_sys::Win32::Foundation as win;
    use windows_sys::Win32::System::Threading as threading;

    const WINDOWS_EPOCH_DIFF_SECS: u64 = 11_644_473_600;

    pub fn live_since(pid: u32, written_secs: u64) -> bool {
        started_secs(pid)
            .is_some_and(|started| started <= written_secs.saturating_add(super::START_SLACK_SECS))
    }

    fn started_secs(pid: u32) -> Option<u64> {
        if pid == 0 {
            return None;
        }
        let handle = unsafe {
            threading::OpenProcess(
                threading::PROCESS_QUERY_LIMITED_INFORMATION | threading::PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            return None;
        }
        let running = unsafe { threading::WaitForSingleObject(handle, 0) } == win::WAIT_TIMEOUT;
        let mut exit_code = 0u32;
        let still_active = unsafe { threading::GetExitCodeProcess(handle, &mut exit_code) } != 0
            && exit_code == win::STILL_ACTIVE as u32;
        let empty = win::FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut creation, mut exit, mut kernel, mut user) = (empty, empty, empty, empty);
        let timed = unsafe {
            threading::GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
        } != 0;
        unsafe { win::CloseHandle(handle) };
        if !(running && still_active && timed) {
            return None;
        }
        let ticks = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
        (ticks / 10_000_000).checked_sub(WINDOWS_EPOCH_DIFF_SECS)
    }
}

#[cfg(not(any(unix, windows)))]
mod process {
    pub fn live_since(pid: u32, written_secs: u64) -> bool {
        let _ = (pid, written_secs);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now_secs() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    #[test]
    fn this_process_is_live_since_now() {
        assert!(process_live_since(std::process::id(), now_secs()));
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_lease_written_before_this_process_started_belongs_to_a_reused_pid() {
        assert!(!process_live_since(std::process::id(), 0));
    }

    #[test]
    fn a_pid_of_zero_or_one_that_never_existed_is_not_live() {
        assert!(!process_live_since(0, now_secs()));
        assert!(!process_live_since(u32::MAX - 7, now_secs()));
    }

    #[test]
    fn an_exited_child_no_longer_counts_as_live() {
        let mut child = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "exit 0"])
                .spawn()
        } else {
            std::process::Command::new("/bin/sh")
                .args(["-c", "exit 0"])
                .spawn()
        }
        .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!process_live_since(pid, now_secs()));
    }

    #[test]
    fn a_second_lock_on_the_same_file_waits_its_turn() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".lock");
        let open = || {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .unwrap()
        };
        let held = FileLock::acquire(open()).expect("first lock");
        assert!(matches!(FileLock::try_acquire(open()), TryLock::Busy(_)));
        drop(held);
        assert!(matches!(FileLock::try_acquire(open()), TryLock::Held(_)));
    }

    #[test]
    fn a_pointer_swaps_reads_back_and_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(dir.path()).unwrap();
        assert_eq!(pointer::read(&folder, "current"), None);
        assert!(pointer::swap(&folder, "current", "1.0.0-abc"));
        assert_eq!(
            pointer::read(&folder, "current").as_deref(),
            Some("1.0.0-abc")
        );
        assert!(pointer::swap(&folder, "current", "2.0.0-def"));
        assert_eq!(
            pointer::read(&folder, "current").as_deref(),
            Some("2.0.0-def")
        );
        assert!(pointer::remove(&folder, "current"));
        assert_eq!(pointer::read(&folder, "current"), None);
        assert!(!pointer::remove(&folder, "current"));
    }

    #[test]
    fn a_pointer_never_replaces_a_real_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir(folder.join("current")).unwrap();
        assert!(!pointer::swap(&folder, "current", "1.0.0"));
        assert!(folder.join("current").is_dir());
        assert!(!pointer::remove(&folder, "current"));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_linux_lease_holds_for_any_live_process_whatever_the_clock_did() {
        assert!(process_live_since(std::process::id(), 0));
        let live = "42 (my (app) 1) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
        assert!(process::live_from_stat(live.as_bytes()));
        let zombie = "42 (my (app) 1) Z 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
        assert!(!process::live_from_stat(zombie.as_bytes()));
        let dead = "42 (app) X 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0";
        assert!(!process::live_from_stat(dead.as_bytes()));
        assert!(!process::live_from_stat(b"42 (app"));
        assert!(process::live_from_stat(
            b"42 (\xff\xfe) caf\xc3) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0"
        ));
        assert!(!process::live_from_stat(
            b"42 (\xff) Z\xfe) Z 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 25000 0"
        ));
    }
}
