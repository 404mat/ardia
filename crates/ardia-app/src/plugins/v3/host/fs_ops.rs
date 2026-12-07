use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
#[cfg(unix)]
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;
#[cfg(unix)]
use serde_json::json;

#[cfg(unix)]
use super::fs::MAX_LISTED;
use super::fs::MAX_WATCHED_ENTRIES;
use super::fs_guard::{self, ProtectedRoots};

pub type Snapshot = BTreeMap<PathBuf, (u64, Option<SystemTime>)>;

#[cfg(unix)]
fn unix_stat_time(secs: i128, nsecs: i128) -> Option<SystemTime> {
    let secs = u64::try_from(secs).ok()?;
    let nsecs = u32::try_from(nsecs).ok()?;
    UNIX_EPOCH.checked_add(Duration::new(secs, nsecs))
}

#[cfg(unix)]
fn stat_json(st: &libc::stat) -> Value {
    let kind = match st.st_mode & libc::S_IFMT {
        libc::S_IFLNK => "symlink",
        libc::S_IFDIR => "directory",
        libc::S_IFREG => "file",
        _ => "other",
    };
    let size = u64::try_from(st.st_size).unwrap_or(0);
    let modified = unix_stat_time(i128::from(st.st_mtime), i128::from(st.st_mtime_nsec))
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(Value::Null, |d| json!(d.as_millis() as u64));
    #[cfg(target_os = "macos")]
    let created = unix_stat_time(
        i128::from(st.st_birthtime),
        i128::from(st.st_birthtime_nsec),
    )
    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
    .map_or(Value::Null, |d| json!(d.as_millis() as u64));
    #[cfg(not(target_os = "macos"))]
    let created = Value::Null;
    let readonly = (st.st_mode & 0o222) == 0;
    json!({
        "kind": kind,
        "size": size,
        "modified": modified,
        "created": created,
        "readonly": readonly,
    })
}

#[cfg(unix)]
pub fn stat_validated(entry: &Path, roots: &ProtectedRoots<'_>) -> Result<Value, String> {
    use std::os::fd::AsRawFd as _;
    let entry = fs_guard::entry_refusal(entry, roots, false)?;
    let parent = fs_guard::open_validated_parent(&entry, roots, false)?;
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe {
        libc::fstatat(
            parent.dir.as_raw_fd(),
            parent.name.as_ptr(),
            &raw mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } < 0
    {
        return Err(format!(
            "{}: {}",
            entry.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(stat_json(&st))
}

#[cfg(not(unix))]
pub fn stat_validated(entry: &Path, roots: &ProtectedRoots<'_>) -> Result<Value, String> {
    let entry = fs_guard::entry_refusal(entry, roots, false)?;
    super::fs::stat(&entry)
}

#[cfg(unix)]
pub fn exists_validated(entry: &Path, roots: &ProtectedRoots<'_>) -> Result<bool, String> {
    use std::os::fd::AsRawFd as _;
    let entry = fs_guard::entry_refusal(entry, roots, false)?;
    let parent = match fs_guard::open_validated_parent(&entry, roots, false) {
        Ok(parent) => parent,
        Err(_) if entry.parent().is_some_and(|p| !p.exists()) => return Ok(false),
        Err(error) => return Err(error),
    };
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe {
        libc::fstatat(
            parent.dir.as_raw_fd(),
            parent.name.as_ptr(),
            &raw mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } < 0
    {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::NotFound {
            return Ok(false);
        }
        return Err(format!("{}: {err}", entry.display()));
    }
    Ok(true)
}

#[cfg(not(unix))]
pub fn exists_validated(entry: &Path, roots: &ProtectedRoots<'_>) -> Result<bool, String> {
    let entry = fs_guard::entry_refusal(entry, roots, false)?;
    Ok(std::fs::symlink_metadata(&entry).is_ok())
}

#[cfg(unix)]
pub fn list_validated(target: &Path, roots: &ProtectedRoots<'_>) -> Result<Value, String> {
    use std::ffi::{CStr, CString};
    use std::os::fd::AsRawFd as _;

    let target = fs_guard::path_refusal(target, roots)?;
    let (dir, _) = fs_guard::open_validated_dir(&target, roots, false)?;
    let dup_fd = unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if dup_fd < 0 {
        return Err(format!(
            "{}: {}",
            target.display(),
            std::io::Error::last_os_error()
        ));
    }
    let dirp = unsafe { libc::fdopendir(dup_fd) };
    if dirp.is_null() {
        unsafe {
            libc::close(dup_fd);
        }
        return Err(format!(
            "{}: {}",
            target.display(),
            std::io::Error::last_os_error()
        ));
    }
    let mut out = Vec::new();
    while out.len() < MAX_LISTED {
        let entry = unsafe { libc::readdir(dirp) };
        if entry.is_null() {
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        let c_name = CString::from(name);
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let kind = if unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                c_name.as_ptr(),
                &raw mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } == 0
        {
            match st.st_mode & libc::S_IFMT {
                libc::S_IFLNK => "symlink",
                libc::S_IFDIR => "directory",
                libc::S_IFREG => "file",
                _ => "other",
            }
        } else {
            "other"
        };
        out.push(json!({ "name": name.to_string_lossy(), "kind": kind }));
    }
    unsafe {
        libc::closedir(dirp);
    }
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(Value::Array(out))
}

#[cfg(not(unix))]
pub fn list_validated(target: &Path, roots: &ProtectedRoots<'_>) -> Result<Value, String> {
    let target = fs_guard::path_refusal(target, roots)?;
    super::fs::list(&target)
}

#[cfg(unix)]
pub fn mkdir_validated(
    target: &Path,
    recursive: bool,
    roots: &ProtectedRoots<'_>,
) -> Result<(), String> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    use std::os::unix::ffi::OsStrExt as _;

    let target = fs_guard::path_refusal(target, roots)?;
    let mut missing = Vec::new();
    let mut probe = target.as_path();
    while !probe.exists() {
        let Some(name) = probe.file_name() else {
            break;
        };
        missing.push(name.to_os_string());
        let Some(parent) = probe.parent() else {
            break;
        };
        probe = parent;
    }
    if missing.is_empty() {
        if recursive {
            let _ = fs_guard::open_validated_dir(&target, roots, false)?;
            return Ok(());
        }
        return Err(format!("{}: already exists", target.display()));
    }
    if !recursive && missing.len() > 1 {
        return Err(format!("{}: parent folder doesn't exist", target.display()));
    }
    let (mut cur, _) = fs_guard::open_validated_dir(probe, roots, false)?;
    for name in missing.into_iter().rev() {
        let c_name =
            CString::new(name.as_bytes()).map_err(|_| "path holds a null byte".to_owned())?;
        if unsafe { libc::mkdirat(cur.as_raw_fd(), c_name.as_ptr(), 0o777) } < 0 {
            let err = std::io::Error::last_os_error();
            if !(recursive && err.kind() == std::io::ErrorKind::AlreadyExists) {
                return Err(format!("{}: {err}", target.display()));
            }
        }
        let next_raw = unsafe {
            libc::openat(
                cur.as_raw_fd(),
                c_name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if next_raw < 0 {
            return Err(format!(
                "{}: {}",
                target.display(),
                std::io::Error::last_os_error()
            ));
        }
        let next = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(next_raw) });
        let next_path = fs_guard::fd_canonical_path(next.as_raw_fd())?;
        fs_guard::check_resolved(&next_path, roots, false)?;
        cur = next;
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn mkdir_validated(
    target: &Path,
    recursive: bool,
    roots: &ProtectedRoots<'_>,
) -> Result<(), String> {
    let target = fs_guard::path_refusal(target, roots)?;
    let made = if recursive {
        std::fs::create_dir_all(&target)
    } else {
        std::fs::create_dir(&target)
    };
    made.map_err(|error| format!("{}: {error}", target.display()))
}

#[cfg(unix)]
pub enum WatchHandle {
    Dir {
        dir: std::fs::File,
        base: PathBuf,
    },
    Entry {
        parent: std::fs::File,
        name: std::ffi::CString,
        path: PathBuf,
    },
}

#[cfg(not(unix))]
pub struct WatchHandle {
    path: PathBuf,
}

#[cfg(unix)]
pub fn open_watch(target: &Path, roots: &ProtectedRoots<'_>) -> Result<WatchHandle, String> {
    let real = fs_guard::path_refusal(target, roots)?;
    if let Ok((dir, base)) = fs_guard::open_validated_dir(&real, roots, false) {
        return Ok(WatchHandle::Dir { dir, base });
    }
    let parent = fs_guard::open_validated_parent(&real, roots, false)?;
    Ok(WatchHandle::Entry {
        parent: parent.dir,
        name: parent.name,
        path: real,
    })
}

#[cfg(not(unix))]
pub fn open_watch(target: &Path, roots: &ProtectedRoots<'_>) -> Result<WatchHandle, String> {
    let path = fs_guard::path_refusal(target, roots)?;
    Ok(WatchHandle { path })
}

#[cfg(unix)]
pub fn snapshot_handle(handle: &WatchHandle) -> Snapshot {
    use std::ffi::{CStr, CString, OsStr};
    use std::os::fd::AsRawFd as _;
    use std::os::unix::ffi::OsStrExt as _;

    let mut seen = Snapshot::new();
    let stamp = |st: &libc::stat| {
        (
            u64::try_from(st.st_size).unwrap_or(0),
            unix_stat_time(i128::from(st.st_mtime), i128::from(st.st_mtime_nsec)),
        )
    };
    match handle {
        WatchHandle::Entry { parent, name, path } => {
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe {
                libc::fstatat(
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    &raw mut st,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } == 0
            {
                seen.insert(path.clone(), stamp(&st));
            }
        }
        WatchHandle::Dir { dir, base } => {
            if let Ok(meta) = dir.metadata() {
                seen.insert(base.clone(), (meta.len(), meta.modified().ok()));
            }
            let dup_fd = unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
            if dup_fd < 0 {
                return seen;
            }
            let dirp = unsafe { libc::fdopendir(dup_fd) };
            if dirp.is_null() {
                unsafe {
                    libc::close(dup_fd);
                }
                return seen;
            }
            let mut count = 0usize;
            while count < MAX_WATCHED_ENTRIES {
                let entry = unsafe { libc::readdir(dirp) };
                if entry.is_null() {
                    break;
                }
                let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
                if name.to_bytes() == b"." || name.to_bytes() == b".." {
                    continue;
                }
                count += 1;
                let c_name = CString::from(name);
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                if unsafe {
                    libc::fstatat(
                        dir.as_raw_fd(),
                        c_name.as_ptr(),
                        &raw mut st,
                        libc::AT_SYMLINK_NOFOLLOW,
                    )
                } == 0
                {
                    seen.insert(base.join(OsStr::from_bytes(name.to_bytes())), stamp(&st));
                }
            }
            unsafe {
                libc::closedir(dirp);
            }
        }
    }
    seen
}

#[cfg(not(unix))]
pub fn snapshot_handle(handle: &WatchHandle) -> Snapshot {
    let mut seen = Snapshot::new();
    let mut note = |path: PathBuf| {
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            seen.insert(path, (meta.len(), meta.modified().ok()));
        }
    };
    note(handle.path.clone());
    if let Ok(entries) = std::fs::read_dir(&handle.path) {
        for entry in entries.flatten().take(MAX_WATCHED_ENTRIES) {
            note(entry.path());
        }
    }
    seen
}
