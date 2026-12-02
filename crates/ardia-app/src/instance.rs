use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cli::LaunchConfig;

pub const LOCK_FILE: &str = "ardia.lock";
pub const HAND_OFF_WAIT: Duration = Duration::from_secs(15);
pub const QUEUED_LINK_LIFETIME: Duration = Duration::from_secs(10 * 60);
pub const MAX_QUEUED_LINKS: usize = 64;
pub const MAX_QUEUE_FILES: usize = 64;
pub const MAX_QUEUE_FILE: u64 = 1024 * 1024;
pub const QUEUED_LINKS: &str = "launch_queued_links";
pub const QUEUE_LINKS_REFUSED: &str = "launch_queue_links_refused";
const QUEUE_VERSION: u64 = 1;

pub fn queue_in(cache_root: &Path, data_dir: &Path) -> PathBuf {
    cache_root.join(format!(
        "launch-links-{}",
        crate::adopt::data_dir_key(data_dir)
    ))
}

pub fn launch_queue(data_dir: &Path) -> Option<PathBuf> {
    crate::adopt::cache_root(&|name| std::env::var(name).ok()).map(|root| queue_in(&root, data_dir))
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default()
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct QueueDirId {
    dev: libc::dev_t,
    ino: libc::ino_t,
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct QueueFileId {
    dev: libc::dev_t,
    ino: libc::ino_t,
}

#[cfg(unix)]
struct QueueDir {
    fd: std::os::fd::OwnedFd,
    id: QueueDirId,
}

#[cfg(unix)]
fn c_name(name: &str) -> io::Result<std::ffi::CString> {
    std::ffi::CString::new(name)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a name holds a NUL byte"))
}

#[cfg(unix)]
fn not_private(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{what}, so the launch link queue isn't used"),
    )
}

#[cfg(unix)]
fn fstatat_nofollow(dir: std::os::fd::RawFd, name: &std::ffi::CStr) -> io::Result<libc::stat> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    let found = unsafe {
        libc::fstatat(
            dir,
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if found != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { stat.assume_init() })
}

#[cfg(unix)]
fn fstat_fd(fd: std::os::fd::RawFd) -> io::Result<libc::stat> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(fd, stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { stat.assume_init() })
}

#[cfg(unix)]
fn open_dir_at(
    dir: std::os::fd::RawFd,
    name: &std::ffi::CStr,
    follow: bool,
) -> io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    let mut flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    if !follow {
        flags |= libc::O_NOFOLLOW;
    }
    let fd = unsafe { libc::openat(dir, name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
pub const SYSTEM_ALIASES: &[&str] = &["var", "tmp", "etc"];

#[cfg(unix)]
fn is_system_alias(name: &str) -> bool {
    use std::os::fd::{AsRawFd, FromRawFd};
    let Ok(entry) = c_name(name) else {
        return false;
    };
    let root = unsafe {
        libc::open(
            c"/".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if root < 0 {
        return false;
    }
    let root = unsafe { std::os::fd::OwnedFd::from_raw_fd(root) };
    let trusted_parent =
        fstat_fd(root.as_raw_fd()).is_ok_and(|stat| stat.st_uid == 0 && stat.st_mode & 0o022 == 0);
    let Ok(stat) = fstatat_nofollow(root.as_raw_fd(), &entry) else {
        return false;
    };
    if !trusted_parent || !is_link(&stat) || stat.st_uid != 0 {
        return false;
    }
    let mut target = [0u8; 64];
    let read = unsafe {
        libc::readlinkat(
            root.as_raw_fd(),
            entry.as_ptr(),
            target.as_mut_ptr().cast(),
            target.len(),
        )
    };
    read > 0 && target[..read as usize] == *format!("private/{name}").as_bytes()
}

#[cfg(unix)]
fn without_system_alias(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut parts = path.components();
    let (Some(Component::RootDir), Some(Component::Normal(first))) = (parts.next(), parts.next())
    else {
        return path.to_path_buf();
    };
    let Some(first) = first
        .to_str()
        .filter(|name| SYSTEM_ALIASES.contains(name) && is_system_alias(name))
    else {
        return path.to_path_buf();
    };
    let mut resolved = PathBuf::from("/private").join(first);
    resolved.extend(parts.map(|part| part.as_os_str()));
    resolved
}

#[cfg(unix)]
fn is_link(stat: &libc::stat) -> bool {
    stat.st_mode & libc::S_IFMT == libc::S_IFLNK
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemoveOutcome {
    Removed,
    Replaced,
    TransientError,
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RewriteOutcome {
    Updated(QueueFileId),
    Replaced,
    TransientError,
}

#[cfg(unix)]
impl QueueDir {
    fn open_raw(queue: &Path, create: bool) -> io::Result<(std::os::fd::OwnedFd, libc::stat)> {
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::path::Component;
        if !queue.is_absolute() {
            return Err(not_private("the queue folder isn't an absolute path"));
        }
        let resolved = without_system_alias(queue);
        let queue = resolved.as_path();
        let parts: Vec<&std::ffi::OsStr> = queue
            .components()
            .filter_map(|part| match part {
                Component::Normal(name) => Some(name),
                _ => None,
            })
            .collect();
        if parts.len() != queue.components().count() - 1 || parts.is_empty() {
            return Err(not_private("the queue folder's path isn't plain"));
        }
        let root = unsafe {
            libc::open(
                c"/".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if root < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut at = unsafe { std::os::fd::OwnedFd::from_raw_fd(root) };
        let me = unsafe { libc::geteuid() };
        let (last, leading) = parts.split_last().expect("not empty");
        for part in leading {
            let name = c_name(&part.to_string_lossy())?;
            let stat = match fstatat_nofollow(at.as_raw_fd(), &name) {
                Ok(stat) => stat,
                Err(problem) if problem.kind() == io::ErrorKind::NotFound && create => {
                    let made = unsafe { libc::mkdirat(at.as_raw_fd(), name.as_ptr(), 0o700) };
                    if made != 0
                        && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists
                    {
                        return Err(io::Error::last_os_error());
                    }
                    fstatat_nofollow(at.as_raw_fd(), &name)?
                }
                Err(problem) => return Err(problem),
            };
            if is_link(&stat) {
                return Err(not_private(&format!(
                    "{} is a link",
                    part.to_string_lossy()
                )));
            }
            at = open_dir_at(at.as_raw_fd(), &name, false).map_err(|problem| {
                if problem.raw_os_error() == Some(libc::ELOOP) {
                    not_private(&format!("{} is a link", part.to_string_lossy()))
                } else {
                    problem
                }
            })?;
        }
        let name = c_name(&last.to_string_lossy())?;
        if create {
            let made = unsafe { libc::mkdirat(at.as_raw_fd(), name.as_ptr(), 0o700) };
            if made != 0 && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
                return Err(io::Error::last_os_error());
            }
        }
        let fd = open_dir_at(at.as_raw_fd(), &name, false).map_err(|problem| {
            if problem.raw_os_error() == Some(libc::ELOOP) {
                not_private("the queue folder is a link")
            } else {
                problem
            }
        })?;
        let stat = fstat_fd(fd.as_raw_fd())?;
        if stat.st_uid != me {
            return Err(not_private("the queue folder belongs to someone else"));
        }
        Ok((fd, stat))
    }

    fn open(queue: &Path, create: bool) -> io::Result<QueueDir> {
        use std::os::fd::AsRawFd;
        let (fd, stat) = Self::open_raw(queue, create)?;
        if stat.st_mode & 0o777 != 0o700 && unsafe { libc::fchmod(fd.as_raw_fd(), 0o700) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let checked = fstat_fd(fd.as_raw_fd())?;
        if checked.st_mode & 0o777 != 0o700 {
            return Err(not_private("the queue folder isn't private"));
        }
        Ok(QueueDir {
            fd,
            id: QueueDirId {
                dev: checked.st_dev,
                ino: checked.st_ino,
            },
        })
    }

    fn open_existing_matching(queue: &Path, expected: QueueDirId) -> io::Result<QueueDir> {
        let (fd, stat) = Self::open_raw(queue, false)?;
        let id = QueueDirId {
            dev: stat.st_dev,
            ino: stat.st_ino,
        };
        if id != expected {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the queue folder was replaced",
            ));
        }
        if stat.st_mode & 0o777 != 0o700 {
            return Err(not_private("the queue folder isn't private"));
        }
        Ok(QueueDir { fd, id })
    }

    fn names(&self) -> Vec<String> {
        use std::os::fd::AsRawFd;
        let copy = unsafe { libc::dup(self.fd.as_raw_fd()) };
        if copy < 0 {
            return Vec::new();
        }
        let dir = unsafe { libc::fdopendir(copy) };
        if dir.is_null() {
            unsafe { libc::close(copy) };
            return Vec::new();
        }
        unsafe { libc::rewinddir(dir) };
        let mut names = Vec::new();
        while names.len() < MAX_QUEUE_FILES * 4 {
            let entry = unsafe { libc::readdir(dir) };
            if entry.is_null() {
                break;
            }
            let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
            if let Ok(name) = name.to_str()
                && is_record_name(name)
            {
                names.push(name.to_owned());
            }
        }
        unsafe { libc::closedir(dir) };
        names.sort();
        names
    }

    fn read_with_id(&self, name: &str) -> Option<(Vec<u8>, QueueFileId)> {
        use std::os::fd::{AsRawFd, FromRawFd};
        let name = c_name(name).ok()?;
        let fd = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return None;
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let stat = fstat_fd(file.as_raw_fd()).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_QUEUE_FILE {
            return None;
        }
        let mut bytes = Vec::new();
        (&file)
            .take(MAX_QUEUE_FILE + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= MAX_QUEUE_FILE).then_some((
            bytes,
            QueueFileId {
                dev: stat.st_dev,
                ino: stat.st_ino,
            },
        ))
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        self.read_with_id(name).map(|(bytes, _)| bytes)
    }

    fn remove(&self, name: &str) -> bool {
        use std::os::fd::AsRawFd;
        c_name(name)
            .is_ok_and(|name| unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) } == 0)
    }

    fn remove_matching(&self, name: &str, expected: QueueFileId) -> RemoveOutcome {
        use std::os::fd::AsRawFd;
        let Ok(name) = c_name(name) else {
            return RemoveOutcome::Replaced;
        };
        let stat = match fstatat_nofollow(self.fd.as_raw_fd(), &name) {
            Ok(stat) => stat,
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => {
                return RemoveOutcome::Removed;
            }
            Err(_) => return RemoveOutcome::TransientError,
        };
        if (QueueFileId {
            dev: stat.st_dev,
            ino: stat.st_ino,
        }) != expected
        {
            return RemoveOutcome::Replaced;
        }
        let removed = unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) };
        if removed == 0 || io::Error::last_os_error().kind() == io::ErrorKind::NotFound {
            RemoveOutcome::Removed
        } else {
            RemoveOutcome::TransientError
        }
    }

    fn rewrite_matching(&self, name: &str, expected: QueueFileId, body: &[u8]) -> RewriteOutcome {
        use std::os::fd::{AsRawFd, FromRawFd};
        let Ok(target) = c_name(name) else {
            return RewriteOutcome::Replaced;
        };
        let matches = |target: &std::ffi::CStr| match fstatat_nofollow(self.fd.as_raw_fd(), target)
        {
            Ok(stat) => {
                if (QueueFileId {
                    dev: stat.st_dev,
                    ino: stat.st_ino,
                }) == expected
                {
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(()),
        };
        match matches(&target) {
            Ok(true) => {}
            Ok(false) => return RewriteOutcome::Replaced,
            Err(()) => return RewriteOutcome::TransientError,
        }
        let Ok(staging) = c_name(&format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple())) else {
            return RewriteOutcome::TransientError;
        };
        let fd = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                staging.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if fd < 0 {
            return RewriteOutcome::TransientError;
        }
        let mut file = unsafe { File::from_raw_fd(fd) };
        let new_id = file
            .write_all(body)
            .and_then(|()| fstat_fd(file.as_raw_fd()))
            .map(|stat| QueueFileId {
                dev: stat.st_dev,
                ino: stat.st_ino,
            });
        let Ok(new_id) = new_id else {
            unsafe { libc::unlinkat(self.fd.as_raw_fd(), staging.as_ptr(), 0) };
            return RewriteOutcome::TransientError;
        };
        match matches(&target) {
            Ok(true) => {}
            Ok(false) => {
                unsafe { libc::unlinkat(self.fd.as_raw_fd(), staging.as_ptr(), 0) };
                return RewriteOutcome::Replaced;
            }
            Err(()) => {
                unsafe { libc::unlinkat(self.fd.as_raw_fd(), staging.as_ptr(), 0) };
                return RewriteOutcome::TransientError;
            }
        }
        let moved = unsafe {
            libc::renameat(
                self.fd.as_raw_fd(),
                staging.as_ptr(),
                self.fd.as_raw_fd(),
                target.as_ptr(),
            )
        };
        if moved == 0 {
            RewriteOutcome::Updated(new_id)
        } else {
            unsafe { libc::unlinkat(self.fd.as_raw_fd(), staging.as_ptr(), 0) };
            RewriteOutcome::TransientError
        }
    }

    fn write(&self, name: &str, body: &[u8]) -> io::Result<()> {
        use std::os::fd::{AsRawFd, FromRawFd};
        let staging = c_name(&format!(".{name}.tmp"))?;
        let target = c_name(name)?;
        let fd = unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                staging.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut file = unsafe { File::from_raw_fd(fd) };
        let written = file.write_all(body).and_then(|()| {
            let moved = unsafe {
                libc::renameat(
                    self.fd.as_raw_fd(),
                    staging.as_ptr(),
                    self.fd.as_raw_fd(),
                    target.as_ptr(),
                )
            };
            if moved == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
        if written.is_err() {
            unsafe { libc::unlinkat(self.fd.as_raw_fd(), staging.as_ptr(), 0) };
        }
        written
    }
}

pub fn is_record_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    let Some((stamp, id)) = stem.split_once('-') else {
        return false;
    };
    stamp.len() == 20
        && stamp.bytes().all(|b| b.is_ascii_digit())
        && id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[cfg(unix)]
struct Record {
    queued_at: u128,
    urls: Vec<String>,
}

#[cfg(unix)]
fn parse_record(bytes: &[u8]) -> Option<Record> {
    let saved: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let fields = saved.as_object()?;
    if fields.len() != 3 || saved["version"].as_u64() != Some(QUEUE_VERSION) {
        return None;
    }
    let queued_at = u128::from(saved["queuedAt"].as_u64()?);
    let urls = saved["urls"]
        .as_array()?
        .iter()
        .map(|url| url.as_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()?;
    Some(Record { queued_at, urls })
}

#[cfg(unix)]
fn openable_links(record: Record) -> Vec<String> {
    let now = now_ms();
    let fresh =
        record.queued_at <= now && now - record.queued_at < QUEUED_LINK_LIFETIME.as_millis();
    if !fresh {
        return Vec::new();
    }
    record
        .urls
        .into_iter()
        .filter(|url| crate::links::is_openable(url))
        .take(MAX_QUEUED_LINKS)
        .collect()
}

pub fn queueable(urls: &[String]) -> Vec<&String> {
    urls.iter()
        .filter(|url| crate::links::is_openable(url))
        .take(MAX_QUEUED_LINKS)
        .collect()
}

#[cfg(unix)]
pub fn enqueue(queue: &Path, urls: &[String]) -> io::Result<PathBuf> {
    let dir = QueueDir::open(queue, true)?;
    let name = format!("{:020}-{}.json", now_ms(), uuid::Uuid::new_v4().simple());
    let kept = queueable(urls);
    let body = serde_json::to_vec(&serde_json::json!({
        "version": QUEUE_VERSION,
        "queuedAt": now_ms() as u64,
        "urls": kept,
    }))?;
    if body.len() as u64 > MAX_QUEUE_FILE {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "these links are too long to keep for the running Ardia",
        ));
    }
    dir.write(&name, &body)?;
    Ok(queue.join(name))
}

#[cfg(unix)]
fn claim_in(dir: &QueueDir, name: &str) -> Option<Vec<String>> {
    let record = parse_record(&dir.read(name)?)?;
    dir.remove(name).then(|| openable_links(record))
}

#[cfg(unix)]
pub fn claim_queued(file: &Path) -> Option<Vec<String>> {
    let name = file.file_name()?.to_str()?;
    if !is_record_name(name) {
        return None;
    }
    let dir = QueueDir::open(file.parent()?, false).ok()?;
    claim_in(&dir, name)
}

#[cfg(unix)]
fn take_queued_each(
    queue: &Path,
    first: Option<&str>,
    stop: impl Fn() -> bool,
    mut take: impl FnMut(Vec<String>),
) {
    let Ok(dir) = QueueDir::open(queue, false) else {
        return;
    };
    let named = first.filter(|name| is_record_name(name));
    let mut claimed = 0;
    if let Some(urls) = named
        .filter(|_| !stop())
        .and_then(|name| claim_in(&dir, name))
    {
        claimed += 1;
        take(urls);
    }
    for name in dir.names() {
        if claimed == MAX_QUEUE_FILES || stop() {
            return;
        }
        if let Some(urls) = claim_in(&dir, &name) {
            claimed += 1;
            take(urls);
        }
    }
}

#[cfg(unix)]
pub fn take_queued(queue: &Path) -> Vec<String> {
    let mut taken = Vec::new();
    take_queued_each(queue, None, || false, |urls| taken.extend(urls));
    taken
}

#[cfg(unix)]
pub fn discard_queued(queue: &Path) {
    let Ok(dir) = QueueDir::open(queue, false) else {
        return;
    };
    for name in dir.names() {
        if dir.read(&name).as_deref().and_then(parse_record).is_some() {
            dir.remove(&name);
        }
    }
}

#[cfg(not(unix))]
pub fn enqueue(_: &Path, _: &[String]) -> io::Result<PathBuf> {
    Err(io::Error::other("launch links aren't queued here"))
}

#[cfg(not(unix))]
pub fn claim_queued(_: &Path) -> Option<Vec<String>> {
    None
}

#[cfg(not(unix))]
fn take_queued_each(_: &Path, _: Option<&str>, _: impl Fn() -> bool, _: impl FnMut(Vec<String>)) {}

#[cfg(not(unix))]
pub fn take_queued(_: &Path) -> Vec<String> {
    Vec::new()
}

#[cfg(not(unix))]
pub fn discard_queued(_: &Path) {}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct QueuedRecordKey {
    #[cfg(unix)]
    dir: QueueDirId,
    #[cfg(unix)]
    name: String,
}

#[derive(Clone, Debug)]
pub(crate) struct QueuedRecordRef {
    #[cfg(unix)]
    queue: PathBuf,
    #[cfg(unix)]
    key: QueuedRecordKey,
    #[cfg(unix)]
    file_id: QueueFileId,
}

impl QueuedRecordRef {
    pub(crate) fn key(&self) -> Option<&QueuedRecordKey> {
        #[cfg(unix)]
        {
            Some(&self.key)
        }
        #[cfg(not(unix))]
        {
            None
        }
    }
}

#[cfg(unix)]
struct TrackerInner {
    queue: PathBuf,
    key: QueuedRecordKey,
    file_id: QueueFileId,
    batch_id: u64,
    queued_at: u64,
    urls: Vec<String>,
    settled_rev: Vec<Option<u64>>,
    last_written_len: usize,
    pending_rewrite_rev: Option<u64>,
    unlinked: bool,
    legacy_unlinked: bool,
    counted: bool,
}

pub(crate) struct QueuedRecordTracker {
    #[cfg(unix)]
    disk: parking_lot::Mutex<()>,
    #[cfg(unix)]
    inner: parking_lot::Mutex<TrackerInner>,
    #[cfg(unix)]
    done: parking_lot::Condvar,
}

impl QueuedRecordTracker {
    #[cfg(unix)]
    fn new(
        queue: PathBuf,
        key: QueuedRecordKey,
        file_id: QueueFileId,
        queued_at: u64,
        urls: Vec<String>,
    ) -> std::sync::Arc<Self> {
        let len = urls.len();
        std::sync::Arc::new(Self {
            disk: parking_lot::Mutex::new(()),
            inner: parking_lot::Mutex::new(TrackerInner {
                queue,
                key,
                file_id,
                batch_id: 0,
                queued_at,
                urls,
                settled_rev: vec![None; len],
                last_written_len: len,
                pending_rewrite_rev: None,
                unlinked: false,
                legacy_unlinked: false,
                counted: false,
            }),
            done: parking_lot::Condvar::new(),
        })
    }

    pub(crate) fn set_batch_id(&self, batch_id: u64) {
        #[cfg(unix)]
        {
            self.inner.lock().batch_id = batch_id;
        }
        #[cfg(not(unix))]
        {
            let _ = batch_id;
        }
    }

    pub(crate) fn batch_id(&self) -> u64 {
        #[cfg(unix)]
        {
            self.inner.lock().batch_id
        }
        #[cfg(not(unix))]
        {
            0
        }
    }

    pub(crate) fn pending_rewrite_rev(&self) -> Option<u64> {
        #[cfg(unix)]
        {
            self.inner.lock().pending_rewrite_rev
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    pub(crate) fn key(&self) -> Option<QueuedRecordKey> {
        #[cfg(unix)]
        {
            Some(self.inner.lock().key.clone())
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    pub(crate) fn note_link_settled(&self, index: usize, session_rev: u64) {
        #[cfg(unix)]
        {
            let mut inner = self.inner.lock();
            if let Some(slot) = inner.settled_rev.get_mut(index)
                && slot.is_none()
            {
                *slot = Some(session_rev);
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (index, session_rev);
        }
    }

    pub(crate) fn sync_persisted(
        &self,
        persisted_rev: u64,
        records: &crate::coordinator::QueuedRecordRegistry,
    ) {
        #[cfg(unix)]
        {
            let _disk = self.disk.lock();
            let (
                unlinked,
                legacy_unlinked,
                queue,
                key,
                file_id,
                queued_at,
                remaining,
                last_written_len,
                total_links,
            ) = {
                let inner = self.inner.lock();
                if inner.unlinked {
                    return;
                }
                let remaining: Vec<String> = inner
                    .urls
                    .iter()
                    .zip(&inner.settled_rev)
                    .filter(|(_, rev)| !rev.is_some_and(|rev| rev <= persisted_rev))
                    .map(|(url, _)| url.clone())
                    .collect();
                (
                    inner.unlinked,
                    inner.legacy_unlinked,
                    inner.queue.clone(),
                    inner.key.clone(),
                    inner.file_id,
                    inner.queued_at,
                    remaining,
                    inner.last_written_len,
                    inner.urls.len(),
                )
            };
            if unlinked {
                return;
            }
            if remaining.is_empty() {
                let count_once = || {
                    let mut inner = self.inner.lock();
                    if !inner.counted && total_links > 0 {
                        inner.counted = true;
                        log::info!(
                            "opened {total_links} links another launch left while this one was starting"
                        );
                        ardia_telemetry::counts::add(QUEUED_LINKS, total_links as u64);
                    }
                };
                if legacy_unlinked {
                    count_once();
                    self.inner.lock().unlinked = true;
                    self.done.notify_all();
                    records.mark_done(&key, self.batch_id());
                    return;
                }
                match remove_queued_matching(&queue, key.dir, &key.name, file_id) {
                    RemoveOutcome::Removed => {
                        count_once();
                        self.inner.lock().unlinked = true;
                        self.done.notify_all();
                        records.mark_done(&key, self.batch_id());
                    }
                    RemoveOutcome::Replaced => {
                        count_once();
                        self.inner.lock().unlinked = true;
                        self.done.notify_all();
                        records.forget(&key, self.batch_id());
                    }
                    RemoveOutcome::TransientError => {
                        count_once();
                        records.mark_pending_unlink(
                            QueuedRecordRef {
                                queue,
                                key,
                                file_id,
                            },
                            self.batch_id(),
                        );
                        log::warn!(
                            "couldn't remove a launch queue record after opening its links; will retry"
                        );
                    }
                }
                return;
            }
            if remaining.len() < last_written_len && !legacy_unlinked {
                let Ok(body) = serde_json::to_vec(&serde_json::json!({
                    "version": QUEUE_VERSION,
                    "queuedAt": queued_at,
                    "urls": remaining,
                })) else {
                    return;
                };
                if body.len() as u64 > MAX_QUEUE_FILE {
                    return;
                }
                match rewrite_queued_matching(&queue, key.dir, &key.name, file_id, &body) {
                    RewriteOutcome::Updated(new_id) => {
                        let mut inner = self.inner.lock();
                        inner.file_id = new_id;
                        inner.last_written_len = remaining.len();
                        inner.pending_rewrite_rev = None;
                    }
                    RewriteOutcome::Replaced => {
                        let mut inner = self.inner.lock();
                        inner.unlinked = true;
                        inner.pending_rewrite_rev = None;
                        drop(inner);
                        self.done.notify_all();
                        records.forget(&key, self.batch_id());
                    }
                    RewriteOutcome::TransientError => {
                        let mut inner = self.inner.lock();
                        inner.pending_rewrite_rev = Some(
                            inner
                                .pending_rewrite_rev
                                .map_or(persisted_rev, |prev| prev.max(persisted_rev)),
                        );
                    }
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (persisted_rev, records);
        }
    }

    pub(crate) fn legacy_unlink(&self) -> bool {
        #[cfg(unix)]
        {
            let _disk = self.disk.lock();
            let (queue, key, file_id) = {
                let inner = self.inner.lock();
                if inner.unlinked || inner.legacy_unlinked {
                    return true;
                }
                (inner.queue.clone(), inner.key.clone(), inner.file_id)
            };
            match remove_queued_matching(&queue, key.dir, &key.name, file_id) {
                RemoveOutcome::Removed | RemoveOutcome::Replaced => {
                    self.inner.lock().legacy_unlinked = true;
                    self.done.notify_all();
                    true
                }
                RemoveOutcome::TransientError => false,
            }
        }
        #[cfg(not(unix))]
        {
            true
        }
    }

    pub(crate) fn wait_until_unlinked(&self, wait: Duration, stop: impl Fn() -> bool) -> bool {
        #[cfg(unix)]
        {
            let deadline = std::time::Instant::now() + wait;
            let mut inner = self.inner.lock();
            while !inner.unlinked && !inner.legacy_unlinked {
                if stop() {
                    return false;
                }
                let now = std::time::Instant::now();
                if now >= deadline {
                    return false;
                }
                let slice = (deadline - now).min(Duration::from_millis(50));
                self.done.wait_for(&mut inner, slice);
            }
            true
        }
        #[cfg(not(unix))]
        {
            let _ = (wait, stop);
            true
        }
    }
}

pub(crate) enum QueuedRecordState {
    InFlight(std::sync::Arc<QueuedRecordTracker>),
    PendingUnlink(QueuedRecordRef),
}

pub(crate) enum ExistingQueuedRecord {
    Missing,
    InFlight(std::sync::Arc<QueuedRecordTracker>),
    PendingUnlink(QueuedRecordRef),
    RecentlyOpened,
}

pub(crate) enum StageAttempt {
    Queued,
    AlreadyClaimed(Option<std::sync::Arc<QueuedRecordTracker>>),
    ShuttingDown,
}

#[derive(Default)]
pub struct QueuedDelivery {
    pub links: usize,
    pub accepted: bool,
    pub(crate) named_tracker: Option<std::sync::Arc<QueuedRecordTracker>>,
}

#[cfg(unix)]
enum StageResult {
    Queued(usize, std::sync::Arc<QueuedRecordTracker>),
    Empty,
    AlreadyClaimed(Option<std::sync::Arc<QueuedRecordTracker>>),
    Skipped,
}

#[cfg(unix)]
fn remove_queued_matching(
    queue: &Path,
    dir_id: QueueDirId,
    name: &str,
    file_id: QueueFileId,
) -> RemoveOutcome {
    match QueueDir::open_existing_matching(queue, dir_id) {
        Ok(dir) => dir.remove_matching(name, file_id),
        Err(problem) if problem.kind() == io::ErrorKind::NotFound => RemoveOutcome::Replaced,
        Err(_) => RemoveOutcome::TransientError,
    }
}

#[cfg(unix)]
fn rewrite_queued_matching(
    queue: &Path,
    dir_id: QueueDirId,
    name: &str,
    file_id: QueueFileId,
    body: &[u8],
) -> RewriteOutcome {
    match QueueDir::open_existing_matching(queue, dir_id) {
        Ok(dir) => dir.rewrite_matching(name, file_id, body),
        Err(problem) if problem.kind() == io::ErrorKind::NotFound => RewriteOutcome::Replaced,
        Err(_) => RewriteOutcome::TransientError,
    }
}

#[cfg(unix)]
fn stage_in(
    dir: &QueueDir,
    queue: &Path,
    name: &str,
    coordinator: &crate::coordinator::AppCoordinator,
) -> StageResult {
    let key = QueuedRecordKey {
        dir: dir.id,
        name: name.to_owned(),
    };
    match coordinator.lookup_queued_record(&key) {
        ExistingQueuedRecord::InFlight(tracker) => {
            if let Some(rev) = tracker.pending_rewrite_rev() {
                tracker.sync_persisted(rev, coordinator.queued_records());
            }
            return StageResult::AlreadyClaimed(Some(tracker));
        }
        ExistingQueuedRecord::RecentlyOpened => {
            return StageResult::AlreadyClaimed(None);
        }
        ExistingQueuedRecord::PendingUnlink(record_ref) => {
            match remove_queued_matching(
                &record_ref.queue,
                record_ref.key.dir,
                &record_ref.key.name,
                record_ref.file_id,
            ) {
                RemoveOutcome::Removed => {
                    coordinator.queued_records().mark_done(&record_ref.key, 0);
                    return StageResult::AlreadyClaimed(None);
                }
                RemoveOutcome::Replaced => {
                    coordinator.queued_records().forget(&record_ref.key, 0);
                }
                RemoveOutcome::TransientError => {
                    return StageResult::AlreadyClaimed(None);
                }
            }
        }
        ExistingQueuedRecord::Missing => {}
    }
    let Some((bytes, file_id)) = dir.read_with_id(name) else {
        return StageResult::Skipped;
    };
    let Some(record) = parse_record(&bytes) else {
        return StageResult::Skipped;
    };
    let queued_at = record.queued_at as u64;
    let urls = openable_links(record);
    if urls.is_empty() {
        return match dir.remove_matching(name, file_id) {
            RemoveOutcome::Removed => StageResult::Empty,
            RemoveOutcome::Replaced | RemoveOutcome::TransientError => StageResult::Skipped,
        };
    }
    let links = urls.len();
    let tracker =
        QueuedRecordTracker::new(queue.to_path_buf(), key, file_id, queued_at, urls.clone());
    match coordinator.stage_queued_record(tracker.clone(), urls) {
        StageAttempt::Queued => StageResult::Queued(links, tracker),
        StageAttempt::AlreadyClaimed(existing) => StageResult::AlreadyClaimed(existing),
        StageAttempt::ShuttingDown => StageResult::Skipped,
    }
}

#[cfg(unix)]
pub fn deliver_queued_in(
    queue: &Path,
    first: Option<&str>,
    coordinator: &crate::coordinator::AppCoordinator,
) -> QueuedDelivery {
    let Ok(dir) = QueueDir::open(queue, false) else {
        return QueuedDelivery::default();
    };
    let named = first.filter(|name| is_record_name(name));
    let mut claimed = 0;
    let mut links = 0;
    let mut accepted = false;
    let mut named_tracker = None;
    if let Some(name) = named
        && !coordinator.is_shutting_down()
    {
        match stage_in(&dir, queue, name, coordinator) {
            StageResult::Queued(count, tracker) => {
                claimed += 1;
                links += count;
                accepted = true;
                named_tracker = Some(tracker);
            }
            StageResult::Empty => {
                claimed += 1;
                accepted = true;
            }
            StageResult::AlreadyClaimed(tracker) => {
                accepted = true;
                named_tracker = tracker;
            }
            StageResult::Skipped => {}
        }
    }
    for name in dir.names() {
        if claimed == MAX_QUEUE_FILES || coordinator.is_shutting_down() {
            break;
        }
        match stage_in(&dir, queue, &name, coordinator) {
            StageResult::Queued(count, _) => {
                claimed += 1;
                links += count;
            }
            StageResult::Empty => {
                claimed += 1;
            }
            StageResult::AlreadyClaimed(_) | StageResult::Skipped => {}
        }
    }
    QueuedDelivery {
        links,
        accepted,
        named_tracker,
    }
}

#[cfg(not(unix))]
pub fn deliver_queued_in(
    _: &Path,
    _: Option<&str>,
    _: &crate::coordinator::AppCoordinator,
) -> QueuedDelivery {
    QueuedDelivery::default()
}

pub fn deliver_queued(
    data_dir: &Path,
    first: Option<&str>,
    coordinator: &crate::coordinator::AppCoordinator,
) -> QueuedDelivery {
    let Some(queue) = launch_queue(data_dir) else {
        return QueuedDelivery::default();
    };
    deliver_queued_in(&queue, first, coordinator)
}

#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
    path: PathBuf,
}

impl InstanceLock {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(Debug)]
pub enum Claim {
    Ours(InstanceLock),
    Taken { pid: Option<u32> },
}

pub fn claim(data_dir: &Path) -> io::Result<Claim> {
    std::fs::create_dir_all(data_dir)?;
    let path = data_dir.join(LOCK_FILE);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg_attr(not(unix), allow(clippy::map_identity))]
    let mut file = options.open(&path).map_err(|problem| {
        #[cfg(unix)]
        if problem.raw_os_error() == Some(libc::ELOOP) {
            return io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is a link, so it can't be the lock", path.display()),
            );
        }
        problem
    })?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} isn't a regular file, so it can't be the lock",
                path.display()
            ),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{} has other names, so it can't be the lock",
                    path.display()
                ),
            ));
        }
    }
    match file.try_lock() {
        Ok(()) => {
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            writeln!(file, "{}", std::process::id())?;
            file.flush()?;
            #[cfg(windows)]
            write_pid_beside(&path);
            Ok(Claim::Ours(InstanceLock { _file: file, path }))
        }
        Err(TryLockError::WouldBlock) => {
            let mut text = String::new();
            #[cfg(windows)]
            let _ = std::fs::File::open(pid_beside(&path))
                .and_then(|mut beside| beside.read_to_string(&mut text));
            #[cfg(not(windows))]
            let _ = file.read_to_string(&mut text);
            Ok(Claim::Taken {
                pid: text.trim().parse().ok(),
            })
        }
        Err(TryLockError::Error(problem)) => Err(problem),
    }
}

#[cfg(windows)]
fn pid_beside(lock: &Path) -> PathBuf {
    lock.with_extension("pid")
}

#[cfg(windows)]
fn write_pid_beside(lock: &Path) {
    let beside = pid_beside(lock);
    let staged = lock.with_extension(format!("pid.{}", std::process::id()));
    let written = std::fs::write(&staged, std::process::id().to_string())
        .and_then(|_| std::fs::rename(&staged, &beside));
    if let Err(problem) = written {
        let _ = std::fs::remove_file(&staged);
        log::warn!("a second launch won't see this Ardia's pid: {problem}");
    }
}

pub fn hand_off(config: &mut LaunchConfig, pid: Option<u32>) -> i32 {
    let queue = launch_queue(&config.data_dir);
    hand_off_with(config, pid, HAND_OFF_WAIT, queue.as_deref())
}

pub fn hand_off_with(
    config: &mut LaunchConfig,
    pid: Option<u32>,
    wait: Duration,
    queue: Option<&Path>,
) -> i32 {
    let who = pid.map_or_else(
        || "Another Ardia".to_owned(),
        |pid| format!("Another Ardia (pid {pid})"),
    );
    let folder = config.data_dir.display();
    #[cfg(not(unix))]
    let _ = queue;
    #[cfg(any(unix, windows))]
    if config.ipc {
        let asked = config.open_urls.len();
        let mut deliveries = vec![LinkDelivery::Pending; asked];
        let result = forward_recording(
            &config.socket_path(),
            &config.open_urls,
            &mut deliveries,
            wait,
        );
        let accepted = accepted_links(&deliveries);
        #[cfg(windows)]
        {
            let mut deliveries = deliveries.into_iter();
            config
                .open_urls
                .retain(|_| deliveries.next() == Some(LinkDelivery::Pending));
        }
        match result {
            Ok(()) if accepted == asked => {
                match accepted {
                    0 => println!("{who} is already running with {folder}."),
                    1 => println!("{who} is running with {folder}, so it opened the link."),
                    _ => {
                        println!(
                            "{who} is running with {folder}, so it opened the {accepted} links."
                        )
                    }
                }
                return 0;
            }
            Ok(()) => {
                eprintln!(
                    "{who} is running with {folder}, but it accepted only {accepted} of {asked} links."
                );
                return 1;
            }
            Err(problem) => {
                log::warn!("the running Ardia didn't answer: {problem}");
                #[cfg(unix)]
                if let Some(code) = leave_for_later(config, queue, &who) {
                    return code;
                }
            }
        }
    }
    eprintln!("{who} is already using {folder}. Quit it first, or pass --data-dir to run another.");
    1
}

#[cfg(unix)]
fn leave_for_later(config: &LaunchConfig, queue: Option<&Path>, who: &str) -> Option<i32> {
    let queue = queue.filter(|_| !config.open_urls.is_empty())?;
    let folder = config.data_dir.display();
    let asked = config.open_urls.len();
    let accepted = queueable(&config.open_urls).len();
    if accepted < asked {
        ardia_telemetry::counts::add(QUEUE_LINKS_REFUSED, (asked - accepted) as u64);
    }
    if accepted == 0 {
        eprintln!("{who} is still starting with {folder}, and none of these links can be opened.");
        return Some(1);
    }
    let file = match enqueue(queue, &config.open_urls) {
        Ok(file) => file,
        Err(problem) => {
            log::warn!("couldn't keep the links for the running Ardia: {problem}");
            return None;
        }
    };
    let delivered = || {
        if accepted == asked {
            return Some(0);
        }
        eprintln!(
            "{who} is running with {folder}, but it opened only {accepted} of {asked} links."
        );
        Some(1)
    };
    if std::os::unix::net::UnixStream::connect(config.socket_path()).is_ok() {
        let socket = config.socket_path();
        let record = file.file_name().and_then(|name| name.to_str());
        let mut running = match RunningArdia::connect(&socket, Duration::from_secs(2)) {
            Ok(running) => running,
            Err(problem) => {
                log::warn!("the running Ardia didn't take the queued links: {problem}");
                return None;
            }
        };
        let record_name = record.unwrap_or_default();
        let mut reply = running.ask(
            0,
            crate::control_protocol::OPEN_QUEUED,
            serde_json::json!({ "record": record_name, "defer_unlink": true }),
        );
        if matches!(
            &reply,
            Ok(Reply::Refused { code, message })
                if code == "bad_request" && message.contains("defer_unlink")
        ) {
            reply = running.ask(
                1,
                crate::control_protocol::OPEN_QUEUED,
                serde_json::json!({ "record": record_name }),
            );
        }
        let gone = std::fs::symlink_metadata(&file)
            .is_err_and(|problem| problem.kind() == io::ErrorKind::NotFound);
        return match reply {
            Ok(Reply::Answered(result))
                if match result.get("accepted").and_then(serde_json::Value::as_bool) {
                    Some(accepted) => accepted,
                    None => gone,
                } =>
            {
                delivered()
            }
            Ok(Reply::Refused { code, message })
                if code == "unknown_method" || message == crate::control_protocol::CONTROL_OFF =>
            {
                log::info!("the running Ardia is an older build, so the links go over the socket");
                if gone {
                    return delivered();
                }
                let urls: Vec<String> = queueable(&config.open_urls).into_iter().cloned().collect();
                match forward_confirmed(&mut running, &urls) {
                    Ok(confirmed) if confirmed == urls.len() => {
                        claim_queued(&file);
                        delivered()
                    }
                    _ => None,
                }
            }
            Ok(Reply::Answered(_)) => {
                log::warn!(
                    "the running Ardia reads another launch queue, so it can't take the links"
                );
                None
            }
            Ok(Reply::Later) => {
                log::warn!("the running Ardia didn't answer in time, so it may not have the links");
                None
            }
            Ok(Reply::Refused { message, .. }) => {
                log::warn!("the running Ardia didn't take the queued links: {message}");
                None
            }
            Err(problem) => {
                log::warn!("the running Ardia didn't take the queued links: {problem}");
                None
            }
        };
    }
    if accepted < asked {
        eprintln!(
            "{who} is still starting with {folder}; it will open {accepted} of {asked} links when it's ready, and the others can't be opened."
        );
        return Some(1);
    }
    match config.open_urls.len() {
        1 => println!(
            "{who} is still starting with {folder}; it will open the link when it's ready."
        ),
        n => println!(
            "{who} is still starting with {folder}; it will open the {n} links when it's ready."
        ),
    }
    Some(0)
}

#[cfg(unix)]
fn connect_patiently(socket: &Path, wait: Duration) -> io::Result<std::os::unix::net::UnixStream> {
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    let deadline = Instant::now() + wait;
    loop {
        match UnixStream::connect(socket) {
            Ok(stream) => return Ok(stream),
            Err(problem)
                if Instant::now() < deadline
                    && matches!(
                        problem.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(problem) => return Err(problem),
        }
    }
}

#[cfg(unix)]
struct RunningArdia {
    reader: io::BufReader<std::os::unix::net::UnixStream>,
    writer: std::os::unix::net::UnixStream,
}

#[cfg(unix)]
impl RunningArdia {
    fn connect(socket: &Path, wait: Duration) -> io::Result<Self> {
        let stream = connect_patiently(socket, wait)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        Ok(Self {
            reader: io::BufReader::new(stream.try_clone()?),
            writer: stream,
        })
    }

    fn ask(&mut self, id: usize, method: &str, params: serde_json::Value) -> io::Result<Reply> {
        use std::io::BufRead;

        use serde_json::{Value, json};

        writeln!(
            self.writer,
            "{}",
            json!({ "id": id, "method": method, "params": params })
        )?;
        let mut line = String::new();
        let limit = crate::ipc::socket::MAX_LINE as u64;
        if (&mut self.reader).take(limit).read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the running Ardia hung up",
            ));
        }
        let reply: Value = serde_json::from_str(&line)
            .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
        let answers_this = reply.get("id") == Some(&json!(id));
        let answers_the_connection = reply.get("id").is_none_or(Value::is_null);
        if !answers_this && !(answers_the_connection && reply.get("error").is_some()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the running Ardia answered another request",
            ));
        }
        let Some(error) = reply.get("error") else {
            return if let Some(result) = reply.get("result") {
                Ok(Reply::Answered(result.clone()))
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the running Ardia's answer has no result",
                ))
            };
        };
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("the running Ardia refused")
            .to_owned();
        if !answers_this {
            return Err(io::Error::other(message));
        }
        if message == crate::control_protocol::NO_ANSWER_IN_TIME {
            return Ok(Reply::Later);
        }
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Ok(Reply::Refused { code, message })
    }
}

#[cfg(unix)]
enum Reply {
    Answered(serde_json::Value),
    Later,
    Refused { code: String, message: String },
}

#[cfg(unix)]
fn forward_confirmed(running: &mut RunningArdia, urls: &[String]) -> io::Result<usize> {
    let mut confirmed = 0;
    for (index, url) in urls.iter().enumerate() {
        match running.ask(index + 2, "open_url", serde_json::json!({ "url": url }))? {
            Reply::Answered(_) => confirmed += 1,
            Reply::Later | Reply::Refused { .. } => break,
        }
    }
    Ok(confirmed)
}

pub fn forward_lines(
    reader: &mut impl io::BufRead,
    writer: &mut impl Write,
    urls: &[String],
) -> usize {
    let mut deliveries = vec![LinkDelivery::Pending; urls.len()];
    forward_lines_before(reader, writer, urls, &mut deliveries, || true);
    accepted_links(&deliveries)
}

fn accepted_links(deliveries: &[LinkDelivery]) -> usize {
    deliveries
        .iter()
        .filter(|delivery| **delivery == LinkDelivery::Opened)
        .count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkDelivery {
    Pending,
    Written,
    Opened,
}

enum LinkReply {
    Opened,
    Refused,
    Full,
    Unsent,
}

fn send_link(
    reader: &mut impl io::BufRead,
    writer: &mut impl Write,
    id: usize,
    url: &str,
    delivery: &mut LinkDelivery,
) -> io::Result<LinkReply> {
    use std::io::BufRead;

    use serde_json::{Value, json};

    let request = json!({ "id": id, "method": "open_url", "params": { "url": url } });
    let frame = format!("{request}\n");
    if let Err(problem) = writer.write_all(frame.as_bytes()) {
        return if pipe_disconnected(&problem) {
            Ok(LinkReply::Unsent)
        } else {
            Err(problem)
        };
    }
    *delivery = LinkDelivery::Written;
    writer.flush()?;
    let mut line = String::new();
    let limit = crate::ipc::wire::MAX_LINE as u64;
    if reader.take(limit).read_line(&mut line)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the running Ardia hung up",
        ));
    }
    if !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the running Ardia sent an incomplete reply",
        ));
    }
    let reply: Value = serde_json::from_str(&line)
        .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
    let answer_id = reply.get("id");
    let matches_request = answer_id.and_then(Value::as_u64) == Some(id as u64);
    let result = reply.get("result");
    let error = reply.get("error");
    if matches_request
        && error.is_none()
        && result.is_some_and(|result| result.get("opened").and_then(Value::as_bool) == Some(true))
    {
        return Ok(LinkReply::Opened);
    }
    let refusal = answer_id.is_some_and(Value::is_null) && result.is_none();
    let Some(error) = error.filter(|_| result.is_none() && (matches_request || refusal)) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the running Ardia sent an invalid reply",
        ));
    };
    if refusal && error.get("code").and_then(Value::as_str) == Some("busy") {
        return Ok(LinkReply::Full);
    }
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("the running Ardia refused");
    log::warn!("a link didn't open in the running Ardia: {message}");
    Ok(LinkReply::Refused)
}

#[derive(Debug, PartialEq, Eq)]
enum LinkAttempt {
    Done,
    Full,
    Unsent,
}

fn pipe_disconnected(problem: &io::Error) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED,
        };
        if matches!(
            problem.raw_os_error().map(|code| code as u32),
            Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED)
        ) {
            return true;
        }
    }
    matches!(
        problem.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    )
}

fn forward_lines_before(
    reader: &mut impl io::BufRead,
    writer: &mut impl Write,
    urls: &[String],
    deliveries: &mut [LinkDelivery],
    mut begin: impl FnMut() -> bool,
) -> LinkAttempt {
    for (index, (url, delivery)) in urls.iter().zip(deliveries).enumerate() {
        if *delivery != LinkDelivery::Pending {
            continue;
        }
        if !begin() {
            break;
        }
        match send_link(reader, writer, index, url, delivery) {
            Ok(LinkReply::Opened) => *delivery = LinkDelivery::Opened,
            Ok(LinkReply::Refused) => {}
            Ok(LinkReply::Full) => {
                *delivery = LinkDelivery::Pending;
                return LinkAttempt::Full;
            }
            Ok(LinkReply::Unsent) => return LinkAttempt::Unsent,
            Err(problem) => {
                log::warn!("a link didn't open in the running Ardia: {problem}");
                break;
            }
        }
    }
    LinkAttempt::Done
}

#[cfg(any(unix, windows))]
pub fn forward(socket: &Path, urls: &[String], wait: Duration) -> io::Result<usize> {
    let mut deliveries = vec![LinkDelivery::Pending; urls.len()];
    forward_recording(socket, urls, &mut deliveries, wait)?;
    Ok(accepted_links(&deliveries))
}

#[cfg(unix)]
fn forward_recording(
    socket: &Path,
    urls: &[String],
    deliveries: &mut [LinkDelivery],
    wait: Duration,
) -> io::Result<()> {
    let stream = connect_patiently(socket, wait)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = io::BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    forward_lines_before(&mut reader, &mut writer, urls, deliveries, || true);
    Ok(())
}

#[cfg(windows)]
fn wait_for_pipe_retry(deadline: std::time::Instant) -> bool {
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    if left.is_zero() {
        return false;
    }
    std::thread::sleep(left.min(Duration::from_millis(100)));
    std::time::Instant::now() < deadline
}

#[cfg(windows)]
fn connect_pipe_patiently(
    data: &Path,
    name: &str,
    owner_file: &Path,
    user: &[u8],
    deadline: std::time::Instant,
) -> io::Result<crate::ipc::socket::Pipe> {
    use crate::ipc::socket::{Pipe, identity, pipe_names};
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

    loop {
        let mut problem = io::Error::from(io::ErrorKind::NotFound);
        for candidate in pipe_names(data, name) {
            problem = match Pipe::open(&candidate) {
                Ok(pipe) => {
                    let owner = std::fs::read_to_string(owner_file)
                        .ok()
                        .and_then(|pid| pid.trim().parse().ok());
                    if owner.is_some_and(|pid| identity::server_is(&pipe, user, pid)) {
                        return Ok(pipe);
                    }
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "the control pipe doesn't belong to the data folder's running Ardia",
                    )
                }
                Err(problem) => problem,
            };
        }
        let retryable = matches!(
            problem.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
        ) || problem.raw_os_error() == Some(ERROR_PIPE_BUSY as i32);
        if !retryable || !wait_for_pipe_retry(deadline) {
            return Err(problem);
        }
    }
}

#[cfg(windows)]
fn forward_recording(
    socket: &Path,
    urls: &[String],
    deliveries: &mut [LinkDelivery],
    wait: Duration,
) -> io::Result<()> {
    use crate::ipc::socket::identity;

    const MISSING_USER: &str = "this Windows user's identity can't be read";

    let name =
        crate::ipc::socket::own_pipe_name(socket).ok_or_else(|| io::Error::other(MISSING_USER))?;
    let user = identity::current_user().ok_or_else(|| io::Error::other(MISSING_USER))?;
    let data = socket
        .parent()
        .ok_or_else(|| io::Error::other("the control pipe has no data folder"))?;
    let owner_file = pid_beside(&data.join(LOCK_FILE));
    forward_pipe_links(urls, deliveries, wait, |deadline| {
        connect_pipe_patiently(data, &name, &owner_file, &user, deadline)
    })
}

#[cfg(windows)]
pub(crate) fn forward_pipe_links(
    urls: &[String],
    deliveries: &mut [LinkDelivery],
    wait: Duration,
    mut connect: impl FnMut(std::time::Instant) -> io::Result<crate::ipc::socket::Pipe>,
) -> io::Result<()> {
    use std::time::Instant;

    const LINK_WAIT: Duration = Duration::from_secs(10);
    const TOTAL_WAIT: Duration = Duration::from_secs(30);

    let connect_deadline = Instant::now() + wait;
    let mut pipe = connect(connect_deadline)?;
    let deadline = Instant::now() + TOTAL_WAIT;
    loop {
        let mut reader = io::BufReader::new(pipe.clone());
        let mut writer = pipe.clone();
        let attempt = forward_lines_before(&mut reader, &mut writer, urls, deliveries, || {
            let now = Instant::now();
            pipe.set_deadline((now + LINK_WAIT).min(deadline));
            now < deadline
        });
        match attempt {
            LinkAttempt::Done => return Ok(()),
            LinkAttempt::Unsent if deliveries.contains(&LinkDelivery::Opened) => {
                return Ok(());
            }
            LinkAttempt::Unsent | LinkAttempt::Full => {}
        }
        drop((reader, writer, pipe));
        let retry_deadline = connect_deadline.min(deadline);
        if !wait_for_pipe_retry(retry_deadline) {
            return Ok(());
        }
        pipe = match connect(retry_deadline) {
            Ok(pipe) => pipe,
            Err(problem) => {
                log::warn!("the running Ardia didn't free a control slot: {problem}");
                return Ok(());
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handoff_only_retries_disconnects_before_a_complete_write() {
        struct ClosedWriter;

        impl Write for ClosedWriter {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let urls = ["https://example.com/".into()];
        let mut deliveries = [LinkDelivery::Pending];
        assert_eq!(
            forward_lines_before(
                &mut io::Cursor::new([]),
                &mut ClosedWriter,
                &urls,
                &mut deliveries,
                || true,
            ),
            LinkAttempt::Unsent
        );
        assert_eq!(deliveries, [LinkDelivery::Pending]);
        for reply in [b"".as_slice(), br#"{"id":null,"error":{"code":"busy"}"#] {
            let mut written = Vec::new();
            let mut deliveries = [LinkDelivery::Pending];
            assert_eq!(
                forward_lines_before(
                    &mut io::Cursor::new(reply),
                    &mut written,
                    &urls,
                    &mut deliveries,
                    || true,
                ),
                LinkAttempt::Done
            );
            assert!(written.ends_with(b"\n"));
            assert_eq!(deliveries, [LinkDelivery::Written]);
        }
    }

    #[test]
    fn a_capacity_refusal_leaves_the_link_pending() {
        let mut deliveries = [LinkDelivery::Pending];
        let reply = b"{\"id\":null,\"error\":{\"code\":\"busy\"}}\n";
        assert_eq!(
            forward_lines_before(
                &mut io::Cursor::new(reply),
                &mut Vec::new(),
                &["https://example.com/".into()],
                &mut deliveries,
                || true,
            ),
            LinkAttempt::Full
        );
        assert_eq!(deliveries, [LinkDelivery::Pending]);
    }

    #[test]
    fn the_hand_off_asks_for_each_link_and_counts_what_opened() {
        let replies = [
            serde_json::json!({ "id": 0, "result": { "opened": true } }).to_string(),
            serde_json::json!({ "id": 1, "error": { "code": "refused", "message": "nope" } })
                .to_string(),
            serde_json::json!({
                "id": 2,
                "error": { "code": "busy", "message": crate::control_protocol::NO_ANSWER_IN_TIME }
            })
            .to_string(),
        ]
        .join("\n")
            + "\n";
        let mut reader = io::Cursor::new(replies.into_bytes());
        let mut written = Vec::new();
        let urls = [
            "https://a.example/".to_owned(),
            "https://b.example/".to_owned(),
            "https://c.example/".to_owned(),
        ];
        assert_eq!(forward_lines(&mut reader, &mut written, &urls), 1);
        let asked: Vec<serde_json::Value> = String::from_utf8(written)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(asked.len(), 3);
        assert!(asked.iter().all(|a| a["method"] == "open_url"));
        assert_eq!(asked[2]["params"]["url"], "https://c.example/");
        let mut hung_up = io::Cursor::new(Vec::new());
        assert_eq!(forward_lines(&mut hung_up, &mut Vec::new(), &urls[..1]), 0);
    }

    #[test]
    fn hand_off_requires_an_answer_for_the_link_it_sent() {
        let urls = ["https://a.example/".to_owned()];
        for reply in [
            "{}",
            r#"{"id":0}"#,
            r#"{"id":1,"result":{}}"#,
            r#"{"id":null,"result":{}}"#,
            r#"{"id":0,"result":{},"error":{}}"#,
            r#"{"id":0,"result":false}"#,
            r#"{"id":0,"result":{"opened":false}}"#,
        ] {
            assert_eq!(
                forward_lines(
                    &mut io::Cursor::new(format!("{reply}\n")),
                    &mut Vec::new(),
                    &urls
                ),
                0,
                "{reply}"
            );
        }
        let unterminated = r#"{"id":0,"result":{"opened":true}}"#;
        assert_eq!(
            forward_lines(&mut io::Cursor::new(unterminated), &mut Vec::new(), &urls),
            0
        );
    }

    #[test]
    fn one_instance_holds_a_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        let first = match claim(dir.path()).unwrap() {
            Claim::Ours(lock) => lock,
            Claim::Taken { .. } => panic!("an empty folder is free"),
        };
        assert_eq!(first.path(), dir.path().join(LOCK_FILE));
        match claim(dir.path()).unwrap() {
            Claim::Taken { pid } => assert_eq!(pid, Some(std::process::id())),
            Claim::Ours(_) => panic!("a second instance can't share the folder"),
        }
        drop(first);
        assert!(
            matches!(claim(dir.path()).unwrap(), Claim::Ours(_)),
            "the folder frees up on exit"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_lock_file_is_refused_and_its_target_kept() {
        let dir = tempfile::tempdir().unwrap();
        let sentinel = dir.path().join("sentinel");
        std::fs::write(&sentinel, b"keep me").unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::os::unix::fs::symlink(&sentinel, data.join(LOCK_FILE)).unwrap();
        let refused = claim(&data).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep me");
        std::fs::remove_file(data.join(LOCK_FILE)).unwrap();
        std::fs::hard_link(&sentinel, data.join(LOCK_FILE)).unwrap();
        let refused = claim(&data).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
        assert_eq!(
            std::fs::read(&sentinel).unwrap(),
            b"keep me",
            "a second name for a file is refused too"
        );
        std::fs::remove_file(data.join(LOCK_FILE)).unwrap();
        std::fs::create_dir(data.join(LOCK_FILE)).unwrap();
        assert!(claim(&data).is_err(), "a folder can't be the lock either");
    }

    #[cfg(unix)]
    #[test]
    fn links_from_a_launch_while_the_first_is_still_deciding_wait_for_it() {
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let parsed = crate::cli::parse(
            [
                "ardia".into(),
                "--data-dir".into(),
                data.path().as_os_str().to_owned(),
                "https://example.com/a".into(),
                "https://example.com/b".into(),
            ],
            &|_| None,
        );
        let crate::cli::CliOutcome::Run(mut config) = parsed else {
            panic!("no launch config");
        };
        assert!(config.ipc);
        let code = hand_off_with(
            &mut config,
            Some(1),
            Duration::from_millis(200),
            Some(&queue),
        );
        assert_eq!(
            code, 0,
            "the links wait for the running Ardia instead of being lost"
        );
        assert_eq!(
            take_queued(&queue),
            ["https://example.com/a", "https://example.com/b"]
        );
        assert!(
            take_queued(&queue).is_empty(),
            "each link is delivered once"
        );
        assert!(
            !queue.starts_with(data.path()),
            "the queue lives outside the profile"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_timed_out_unix_link_and_an_opened_link_report_partial_delivery() {
        use std::io::BufRead;
        use std::os::unix::net::UnixListener;

        let data = tempfile::tempdir().unwrap();
        let parsed = crate::cli::parse(
            [
                "ardia".into(),
                "--data-dir".into(),
                data.path().as_os_str().to_owned(),
                "https://example.com/a".into(),
                "https://example.com/b".into(),
            ],
            &|_| None,
        );
        let crate::cli::CliOutcome::Run(mut config) = parsed else {
            panic!("no launch config");
        };
        let listener = UnixListener::bind(config.socket_path()).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = io::BufReader::new(stream.try_clone().unwrap());
            let replies = [
                serde_json::json!({
                    "id": 0,
                    "error": { "code": "busy", "message": crate::control_protocol::NO_ANSWER_IN_TIME }
                }),
                serde_json::json!({ "id": 1, "result": { "opened": true } }),
            ];
            for (index, reply) in replies.into_iter().enumerate() {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["id"], index);
                assert_eq!(request["method"], "open_url");
                writeln!(stream, "{reply}").unwrap();
            }
        });

        let exit = hand_off_with(&mut config, None, Duration::from_secs(3), None);
        server.join().unwrap();
        assert_eq!(exit, 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_queued_link_stays_until_the_running_ardia_takes_it() {
        use std::io::BufRead;
        use std::os::unix::net::{UnixListener, UnixStream};

        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let parsed = crate::cli::parse(
            [
                "ardia".into(),
                "--data-dir".into(),
                data.path().as_os_str().to_owned(),
                "https://example.com/a".into(),
            ],
            &|_| None,
        );
        let crate::cli::CliOutcome::Run(config) = parsed else {
            panic!("no launch config");
        };
        let socket = config.socket_path();
        let serve = |drains: bool| {
            let _ = std::fs::remove_file(&socket);
            let listener = UnixListener::bind(&socket).unwrap();
            let queue = queue.clone();
            std::thread::spawn(move || {
                let mut taken = Vec::new();
                for stream in listener.incoming().take(2) {
                    let mut stream = stream.unwrap();
                    let mut line = String::new();
                    if !drains || io::BufReader::new(&stream).read_line(&mut line).unwrap() == 0 {
                        continue;
                    }
                    let asked: serde_json::Value = serde_json::from_str(&line).unwrap();
                    assert_eq!(asked["method"], crate::control_protocol::OPEN_QUEUED);
                    let record = asked["params"]["record"].as_str().unwrap();
                    assert!(is_record_name(record), "{record} names a queue record");
                    take_queued_each(&queue, Some(record), || false, |urls| taken.push(urls));
                    writeln!(stream, "{}", serde_json::json!({ "id": 0, "result": {} })).unwrap();
                }
                taken
            })
        };
        let finish = |server: std::thread::JoinHandle<Vec<Vec<String>>>| {
            let _ = UnixStream::connect(&socket);
            server.join().unwrap()
        };

        let hangs_up = serve(false);
        assert_eq!(
            leave_for_later(&config, Some(&queue), "Another Ardia"),
            None
        );
        finish(hangs_up);
        assert_eq!(
            take_queued(&queue),
            ["https://example.com/a"],
            "a running Ardia that hangs up leaves the link queued"
        );

        let drains = serve(true);
        assert_eq!(
            leave_for_later(&config, Some(&queue), "Another Ardia"),
            Some(0)
        );
        assert_eq!(finish(drains), [["https://example.com/a"]]);
        assert!(take_queued(&queue).is_empty(), "the link is opened once");
    }

    #[cfg(unix)]
    #[test]
    fn a_queued_link_is_claimed_once_and_stale_or_foreign_files_are_dropped() {
        let cache = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        let file = enqueue(&queue, &["https://example.com".to_owned()]).unwrap();
        assert_eq!(
            claim_queued(&file),
            Some(vec!["https://example.com".to_owned()])
        );
        assert_eq!(claim_queued(&file), None, "already claimed");
        std::fs::write(
            queue.join("00000000000000000001-0123456789abcdef0123456789abcdef.json"),
            serde_json::json!({"version": 1, "queuedAt": 1, "urls": ["https://old.example"]})
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            queue.join("00000000000000000002-0123456789abcdef0123456789abcdee.json"),
            serde_json::json!({"version": 2, "queuedAt": now_ms() as u64, "urls": ["https://x.example"]})
                .to_string(),
        )
        .unwrap();
        assert!(take_queued(&queue).is_empty());
        let left: Vec<String> = std::fs::read_dir(&queue)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            left,
            ["00000000000000000002-0123456789abcdef0123456789abcdee.json"],
            "a stale record is dropped, a file of another version isn't a record and stays"
        );
        enqueue(&queue, &["https://example.com".to_owned()]).unwrap();
        discard_queued(&queue);
        assert!(take_queued(&queue).is_empty(), "a refused start drops them");
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_records_never_use_up_the_claims_of_a_launch() {
        let cache = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        enqueue(&queue, &["https://example.com/first".to_owned()]).unwrap();
        for n in 0..MAX_QUEUE_FILES {
            std::fs::write(
                queue.join(format!("{:020}-{:032x}.json", n + 1, n)),
                b"not a record",
            )
            .unwrap();
        }
        assert_eq!(
            take_queued(&queue),
            vec!["https://example.com/first".to_owned()],
            "a launch still takes the link behind {MAX_QUEUE_FILES} unreadable files"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_launch_that_queues_only_some_of_its_links_says_so_and_fails() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let cache = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        let config = |urls: &[&str]| crate::cli::LaunchConfig {
            program: "ardia".into(),
            data_dir: data.path().to_path_buf(),
            scratch: true,
            engine: crate::cli::EngineChoice::Mock,
            background: true,
            allow_audio: false,
            allow_occlusion: false,
            remote_debugging_port: None,
            open_urls: urls.iter().map(|url| (*url).to_owned()).collect(),
            switches: Vec::new(),
            framework: None,
            onboarding: false,
            ipc: true,
            force_release_notes: false,
        };
        assert_eq!(
            leave_for_later(&config(&["https://example.com/a"]), Some(&queue), "Ardia"),
            Some(0)
        );
        assert_eq!(
            leave_for_later(
                &config(&["https://example.com/b", "   "]),
                Some(&queue),
                "Ardia"
            ),
            Some(1),
            "a link the queue refused isn't reported as opened"
        );
        assert_eq!(
            leave_for_later(&config(&["   "]), Some(&queue), "Ardia"),
            Some(1)
        );
        let mut taken = take_queued(&queue);
        taken.sort();
        assert_eq!(
            taken,
            vec![
                "https://example.com/a".to_owned(),
                "https://example.com/b".to_owned()
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn only_queue_records_are_ever_removed_from_the_queue_folder() {
        let cache = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        enqueue(&queue, &["https://example.com/a".to_owned()]).unwrap();
        let notes = queue.join("notes.json");
        std::fs::write(&notes, b"{\"mine\":true}").unwrap();
        let lookalike = queue.join("00000000000000000001-0123456789abcdef0123456789abcdef.json");
        std::fs::write(&lookalike, b"{\"version\":1,\"not\":\"a record\"}").unwrap();
        assert_eq!(take_queued(&queue), ["https://example.com/a"]);
        discard_queued(&queue);
        assert_eq!(std::fs::read(&notes).unwrap(), b"{\"mine\":true}");
        assert!(
            lookalike.exists(),
            "a file that doesn't parse as a queue record stays"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_queue_folder_behind_a_link_is_never_read_or_cleared() {
        let cache = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let real = elsewhere.path().join("real");
        enqueue(&real, &["https://example.com/a".to_owned()]).unwrap();
        let before: Vec<_> = std::fs::read_dir(&real)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        let queue = cache.path().join("launch-links-x");
        std::os::unix::fs::symlink(&real, &queue).unwrap();
        assert!(
            take_queued(&queue).is_empty(),
            "nothing is taken through a link"
        );
        discard_queued(&queue);
        for file in &before {
            assert!(
                file.exists(),
                "{} was removed through a link",
                file.display()
            );
        }
        assert!(enqueue(&queue, &["https://example.com/b".to_owned()]).is_err());
        let parent_link = cache.path().join("cache-link");
        std::os::unix::fs::symlink(elsewhere.path(), &parent_link).unwrap();
        assert!(
            take_queued(&parent_link.join("real")).is_empty(),
            "a link earlier in the path"
        );
        for file in &before {
            assert!(file.exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn queued_links_get_the_same_checks_as_links_sent_over_the_socket() {
        let cache = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        let long = format!("https://example.com/{}", "a".repeat(40 * 1024));
        enqueue(
            &queue,
            &[
                "https://example.com/ok".to_owned(),
                "https://example.com/\u{7}bell".to_owned(),
                long,
            ],
        )
        .unwrap();
        assert_eq!(take_queued(&queue), ["https://example.com/ok"]);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&queue).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_system_link_that_isnt_a_root_alias_is_never_followed() {
        let link = Path::new("/usr/share/zoneinfo");
        if !std::fs::symlink_metadata(link).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return;
        }
        let opened = QueueDir::open(&link.join("America"), false);
        let Err(problem) = opened else {
            panic!("a queue folder was opened through a link");
        };
        assert!(
            problem.to_string().contains("zoneinfo") && problem.to_string().contains("link"),
            "refused at the link itself: {problem}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_the_root_system_aliases_are_resolved_and_nothing_after_them() {
        assert_eq!(
            without_system_alias(Path::new("/var/folders/x/T")),
            Path::new("/private/var/folders/x/T")
        );
        assert_eq!(
            without_system_alias(Path::new("/tmp/a")),
            Path::new("/private/tmp/a")
        );
        assert_eq!(
            without_system_alias(Path::new("/usr/share/zoneinfo")),
            Path::new("/usr/share/zoneinfo"),
            "only a root alias, never a link deeper down"
        );
        assert_eq!(
            without_system_alias(Path::new("/Users/me/var/x")),
            Path::new("/Users/me/var/x")
        );
    }

    #[cfg(unix)]
    fn test_launch_config(data_dir: &Path, urls: &[&str]) -> crate::cli::LaunchConfig {
        crate::cli::LaunchConfig {
            program: "ardia".into(),
            data_dir: data_dir.to_path_buf(),
            scratch: true,
            engine: crate::cli::EngineChoice::Mock,
            background: true,
            allow_audio: false,
            allow_occlusion: false,
            remote_debugging_port: None,
            open_urls: urls.iter().map(|url| (*url).to_owned()).collect(),
            switches: Vec::new(),
            framework: None,
            onboarding: false,
            ipc: true,
            force_release_notes: false,
        }
    }

    #[cfg(unix)]
    fn test_coordinator(
        data_dir: &Path,
        queue: &Path,
    ) -> std::sync::Arc<crate::coordinator::AppCoordinator> {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::ids::IdGen;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        use ardia_state::{BrowserState, BrowserStore};

        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("lq"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::coordinator::AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig {
                data_dir: Some(data_dir.to_path_buf()),
                launch_queue: Some(queue.to_path_buf()),
                scratch: true,
                background: true,
                ..crate::coordinator::CoordinatorConfig::default()
            },
        );
        app.set_waker(|| {});
        app
    }

    #[cfg(unix)]
    fn queued_record_names(queue: &Path) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(queue) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| is_record_name(name))
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    fn tab_urls(app: &crate::coordinator::AppCoordinator) -> Vec<String> {
        let state = app.store().snapshot();
        let mut urls: Vec<String> = state
            .tabs
            .values()
            .map(|tab| tab.url.clone())
            .filter(|url| !url.is_empty())
            .collect();
        urls.sort();
        urls
    }

    #[cfg(unix)]
    fn apply_shell_browser_windows(app: &crate::coordinator::AppCoordinator) -> usize {
        let mut opened = 0;
        for effect in app.take_effects() {
            if let crate::coordinator::ShellEffect::OpenBrowserWindow { window, .. } = effect {
                app.note_browser_window_opened(&window);
                opened += 1;
            }
        }
        opened
    }

    #[cfg(unix)]
    #[test]
    fn queued_record_survives_open_queued_before_start_and_recovers_on_next_launch() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let config = test_launch_config(data.path(), &["https://example.com/before-start"]);

        {
            let first = test_coordinator(data.path(), &queue);
            assert!(!first.is_started());
            let _server =
                crate::ipc::socket::ControlServer::start(config.socket_path(), &first).unwrap();
            assert_eq!(
                leave_for_later(&config, Some(&queue), "Another Ardia"),
                Some(0)
            );
            assert_eq!(
                queued_record_names(&queue).len(),
                1,
                "record stays on disk until UI pump opens it"
            );
        }

        assert_eq!(
            queued_record_names(&queue).len(),
            1,
            "record survives receiver exit before start"
        );

        let second = test_coordinator(data.path(), &queue);
        let staged = deliver_queued_in(&queue, None, &second);
        assert_eq!(staged.links, 1);
        assert_eq!(
            queued_record_names(&queue).len(),
            1,
            "startup deliver_queued keeps record on disk until pump"
        );
        second.start();
        assert!(
            tab_urls(&second).contains(&"https://example.com/before-start".to_owned()),
            "next launch recovers and opens the queued link"
        );
        apply_shell_browser_windows(&second);
        assert!(
            queued_record_names(&queue).is_empty(),
            "pump and shell unlink the record once opened"
        );

        let third = test_coordinator(data.path(), &queue);
        assert_eq!(deliver_queued_in(&queue, None, &third).links, 0);
        third.start();
        assert!(
            !tab_urls(&third).contains(&"https://example.com/before-start".to_owned()),
            "subsequent launch does not duplicate the tab"
        );
    }

    #[cfg(unix)]
    #[test]
    fn queued_record_survives_open_queued_after_start_if_receiver_exits_before_pump() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let config = test_launch_config(data.path(), &["https://example.com/before-pump"]);

        {
            let first = test_coordinator(data.path(), &queue);
            first.start();
            assert!(first.is_started());
            let _server =
                crate::ipc::socket::ControlServer::start(config.socket_path(), &first).unwrap();
            assert_eq!(
                leave_for_later(&config, Some(&queue), "Another Ardia"),
                Some(0)
            );
            assert_eq!(
                queued_record_names(&queue).len(),
                1,
                "record stays on disk while queued in pending_urls before pump"
            );
            assert!(
                !tab_urls(&first).contains(&"https://example.com/before-pump".to_owned()),
                "not opened before pump"
            );
        }

        assert_eq!(
            queued_record_names(&queue).len(),
            1,
            "record remains on disk after exit without pumping"
        );

        let recovered = test_coordinator(data.path(), &queue);
        assert_eq!(deliver_queued_in(&queue, None, &recovered).links, 1);
        recovered.start();
        assert!(
            tab_urls(&recovered).contains(&"https://example.com/before-pump".to_owned()),
            "next launch recovers and opens the queued link"
        );
        apply_shell_browser_windows(&recovered);
        assert!(queued_record_names(&queue).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn repeated_deliver_queued_and_open_queued_never_double_open_in_same_process() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let file = enqueue(
            &queue,
            &[
                "https://example.com/once-a".to_owned(),
                "https://example.com/once-b".to_owned(),
            ],
        )
        .unwrap();
        let record = file.file_name().unwrap().to_str().unwrap().to_owned();
        let config = test_launch_config(data.path(), &[]);
        let app = test_coordinator(data.path(), &queue);
        let _server = crate::ipc::socket::ControlServer::start(config.socket_path(), &app).unwrap();

        let first = deliver_queued_in(&queue, None, &app);
        assert_eq!(first.links, 2);
        assert_eq!(queued_record_names(&queue), vec![record.clone()]);

        let second = deliver_queued_in(&queue, Some(&record), &app);
        assert_eq!(second.links, 0);
        assert!(second.accepted);

        let mut running =
            RunningArdia::connect(&config.socket_path(), Duration::from_secs(2)).unwrap();
        let reply = running
            .ask(
                0,
                crate::control_protocol::OPEN_QUEUED,
                serde_json::json!({ "record": record, "defer_unlink": true }),
            )
            .unwrap();
        match reply {
            Reply::Answered(result) => {
                assert_eq!(result["opened"], 0);
                assert_eq!(result["accepted"], true);
            }
            _ => panic!("expected an accepted answer"),
        }
        assert_eq!(queued_record_names(&queue).len(), 1);

        app.start();
        let urls = tab_urls(&app);
        assert_eq!(
            urls.iter()
                .filter(|url| url.as_str() == "https://example.com/once-a")
                .count(),
            1
        );
        assert_eq!(
            urls.iter()
                .filter(|url| url.as_str() == "https://example.com/once-b")
                .count(),
            1
        );
        assert!(queued_record_names(&queue).is_empty());

        let after_pump = running
            .ask(
                1,
                crate::control_protocol::OPEN_QUEUED,
                serde_json::json!({ "record": record, "defer_unlink": true }),
            )
            .unwrap();
        match after_pump {
            Reply::Answered(result) => {
                assert_eq!(result["opened"], 0);
                assert_eq!(result["accepted"], true);
            }
            _ => panic!("expected an accepted answer after pump"),
        }
        app.pump();
        assert_eq!(
            tab_urls(&app)
                .iter()
                .filter(|url| url.as_str() == "https://example.com/once-a")
                .count(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn open_queued_from_another_queue_folder_is_not_accepted_and_keeps_record() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let sender_cache = tempfile::tempdir().unwrap();
        let receiver_cache = tempfile::tempdir().unwrap();
        let sender_queue = queue_in(sender_cache.path(), data.path());
        let receiver_queue = queue_in(receiver_cache.path(), data.path());
        let config = test_launch_config(data.path(), &["https://example.com/other-queue"]);

        let receiver = test_coordinator(data.path(), &receiver_queue);
        let _server =
            crate::ipc::socket::ControlServer::start(config.socket_path(), &receiver).unwrap();

        assert_eq!(
            leave_for_later(&config, Some(&sender_queue), "Another Ardia"),
            None
        );
        assert_eq!(
            take_queued(&sender_queue),
            ["https://example.com/other-queue"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn shutting_down_receiver_keeps_queued_record_on_disk() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let file = enqueue(&queue, &["https://example.com/during-quit".to_owned()]).unwrap();
        let record = file.file_name().unwrap().to_str().unwrap().to_owned();
        let config = test_launch_config(data.path(), &[]);
        let app = test_coordinator(data.path(), &queue);
        let _server = crate::ipc::socket::ControlServer::start(config.socket_path(), &app).unwrap();

        assert_eq!(deliver_queued_in(&queue, None, &app).links, 1);
        app.hold_for_quit();
        app.start();
        app.pump();
        assert_eq!(
            queued_record_names(&queue),
            vec![record.clone()],
            "shutdown never unlinks a staged record"
        );

        let mut running =
            RunningArdia::connect(&config.socket_path(), Duration::from_secs(2)).unwrap();
        let reply = running
            .ask(
                0,
                crate::control_protocol::OPEN_QUEUED,
                serde_json::json!({ "record": record }),
            )
            .unwrap();
        assert!(matches!(
            reply,
            Reply::Refused { message, .. } if message == crate::control_protocol::QUITTING
        ));
        assert_eq!(take_queued(&queue), ["https://example.com/during-quit"]);
    }

    #[cfg(unix)]
    fn disk_coordinator(
        data_dir: &Path,
        queue: &Path,
    ) -> std::sync::Arc<crate::coordinator::AppCoordinator> {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::persistence::session::LoadOptions;
        use ardia_state::{BrowserStore, DataDir};

        let (store, _) = BrowserStore::open(
            DataDir::new(data_dir),
            LoadOptions {
                restore_session: Some(true),
                ..LoadOptions::default()
            },
        )
        .unwrap();
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = crate::coordinator::AppCoordinator::new(
            Arc::new(store),
            engine,
            crate::coordinator::CoordinatorConfig {
                data_dir: Some(data_dir.to_path_buf()),
                launch_queue: Some(queue.to_path_buf()),
                scratch: true,
                background: true,
                ..crate::coordinator::CoordinatorConfig::default()
            },
        );
        app.set_waker(|| {});
        app
    }

    #[cfg(unix)]
    #[test]
    fn queued_record_waits_for_disk_session_save_and_survives_save_failure() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        enqueue(&queue, &["https://example.com/needs-save".to_owned()]).unwrap();

        let app = disk_coordinator(data.path(), &queue);
        app.start();
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("openLinksInLittleArdia", false),
            from_sync: false,
        })
        .unwrap();
        assert!(app.store().flush(Duration::from_secs(30)));
        app.store().hold_saves();
        assert_eq!(deliver_queued_in(&queue, None, &app).links, 1);
        app.pump();
        assert!(
            tab_urls(&app).contains(&"https://example.com/needs-save".to_owned()),
            "tab opened in memory"
        );
        assert_eq!(
            queued_record_names(&queue).len(),
            1,
            "record stays on disk while session save is paused"
        );
        app.store().release_saves();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert!(
            queued_record_names(&queue).is_empty(),
            "record unlinks after disk session save lands"
        );
        let saved = std::fs::read_to_string(data.path().join("session.json")).unwrap();
        assert!(saved.contains("https://example.com/needs-save"));

        let failing_data = tempfile::tempdir().unwrap();
        let failing_queue = queue_in(cache.path(), failing_data.path());
        enqueue(
            &failing_queue,
            &["https://example.com/save-fails".to_owned()],
        )
        .unwrap();
        let failing_app = disk_coordinator(failing_data.path(), &failing_queue);
        failing_app.store().hold_saves();
        let session_path = failing_data.path().join("session.json");
        let _ = std::fs::remove_file(&session_path);
        std::fs::create_dir_all(&session_path).unwrap();
        assert_eq!(
            deliver_queued_in(&failing_queue, None, &failing_app).links,
            1
        );
        failing_app.start();
        failing_app.store().release_saves();
        let _ = failing_app.store().flush(Duration::from_secs(30));
        assert!(
            failing_app.store().last_save_error().is_some(),
            "session save failed"
        );
        assert_eq!(
            queued_record_names(&failing_queue).len(),
            1,
            "record stays on disk when session save fails"
        );
        drop(failing_app);
        let _ = std::fs::remove_dir_all(&session_path);
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_quit_mid_pump_preserves_queued_and_ordinary_urls() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        enqueue(
            &queue,
            &["https://example.com/after-cancel-queued".to_owned()],
        )
        .unwrap();

        let app = disk_coordinator(data.path(), &queue);
        app.start();
        assert_eq!(deliver_queued_in(&queue, None, &app).links, 1);
        app.queue_urls(["https://example.com/after-cancel-ordinary".to_owned()]);
        app.post(|coordinator| coordinator.hold_for_quit());
        app.pump();
        assert!(app.is_shutting_down());
        assert!(
            !tab_urls(&app).contains(&"https://example.com/after-cancel-queued".to_owned()),
            "queued url did not open while quitting"
        );
        assert!(
            !tab_urls(&app).contains(&"https://example.com/after-cancel-ordinary".to_owned()),
            "ordinary url did not open while quitting"
        );
        assert_eq!(queued_record_names(&queue).len(), 1);

        app.quit_cancelled_by_engine();
        assert!(!app.is_shutting_down());
        app.pump();
        apply_shell_browser_windows(&app);
        assert!(app.store().flush(Duration::from_secs(30)));
        let urls = tab_urls(&app);
        assert!(urls.contains(&"https://example.com/after-cancel-queued".to_owned()));
        assert!(urls.contains(&"https://example.com/after-cancel-ordinary".to_owned()));
        assert!(queued_record_names(&queue).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn partial_batch_rewrites_queue_record_so_restart_does_not_duplicate_opened_link() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        enqueue(
            &queue,
            &[
                "https://free.test/first".to_owned(),
                "https://ask.test/second".to_owned(),
            ],
        )
        .unwrap();

        let hooks = serde_json::json!({"hooks": [
            {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
        ]});
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::create_dir_all(data.path().join("config")).unwrap();
        std::fs::write(data.path().join("config/hooks.json"), hooks.to_string()).unwrap();
        std::fs::write(
            data.path()
                .join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .unwrap();

        {
            let first = disk_coordinator(data.path(), &queue);
            first.start();
            first
                .dispatch_action(ardia_state::actions::Action::UpdateSettings {
                    patch: ardia_state::settings::SettingsPatch::new()
                        .set("openLinksInLittleArdia", false),
                    from_sync: false,
                })
                .unwrap();
            let connection = 9_617_201;
            struct Sink;
            impl io::Write for Sink {
                fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                    Ok(buf.len())
                }

                fn flush(&mut self) -> io::Result<()> {
                    Ok(())
                }
            }
            crate::control_events::connected(
                connection,
                std::sync::Arc::new(parking_lot::Mutex::new(Box::new(Sink))),
            );
            first
                .control_subscribe(
                    connection,
                    &serde_json::json!({"events": [], "hooks": hooks["hooks"]}),
                )
                .unwrap();
            assert_eq!(deliver_queued_in(&queue, None, &first).links, 2);
            first.pump();
            assert!(first.store().flush(Duration::from_secs(30)));
            assert!(tab_urls(&first).contains(&"https://free.test/first".to_owned()));
            assert!(!tab_urls(&first).contains(&"https://ask.test/second".to_owned()));
            let names = queued_record_names(&queue);
            assert_eq!(names.len(), 1);
            let remaining =
                std::fs::read_to_string(queue.join(&names[0])).expect("rewritten record");
            assert!(
                !remaining.contains("https://free.test/first"),
                "opened link removed from record: {remaining}"
            );
            assert!(
                remaining.contains("https://ask.test/second"),
                "pending link kept in record: {remaining}"
            );
            crate::control_events::closed(connection);
        }

        let second = disk_coordinator(data.path(), &queue);
        assert_eq!(deliver_queued_in(&queue, None, &second).links, 1);
        second.start();
        apply_shell_browser_windows(&second);
        assert!(second.store().flush(Duration::from_secs(30)));
        let urls = tab_urls(&second);
        assert_eq!(
            urls.iter()
                .filter(|url| url.as_str() == "https://free.test/first")
                .count(),
            1,
            "already-opened link is not duplicated after restart"
        );
        assert_eq!(
            urls.iter()
                .filter(|url| url.as_str() == "https://ask.test/second")
                .count(),
            1,
            "unopened link replays on restart"
        );
        assert!(queued_record_names(&queue).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn queued_settings_link_stays_on_disk_until_shell_applies_effect() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        enqueue(&queue, &["ardia://settings/general".to_owned()]).unwrap();

        let app = disk_coordinator(data.path(), &queue);
        assert_eq!(deliver_queued_in(&queue, None, &app).links, 1);
        app.start();
        assert!(app.store().flush(Duration::from_secs(30)));
        let effects = app.take_effects();
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, crate::coordinator::ShellEffect::OpenSettings(_))),
            "settings effect emitted"
        );
        assert_eq!(
            queued_record_names(&queue).len(),
            1,
            "record stays on disk until shell applies OpenSettings"
        );

        app.note_settings_opened();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert!(
            queued_record_names(&queue).is_empty(),
            "record unlinks after shell applies OpenSettings"
        );
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_verifies_file_inode_and_never_chmods_replaced_queue_dir() {
        use std::os::unix::fs::PermissionsExt;

        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();

        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let file = enqueue(&queue, &["https://example.com/original".to_owned()]).unwrap();
        let app = disk_coordinator(data.path(), &queue);
        app.store().hold_saves();
        assert_eq!(deliver_queued_in(&queue, None, &app).links, 1);

        let replacement = serde_json::json!({
            "version": 1,
            "queuedAt": now_ms() as u64,
            "urls": ["https://example.com/replacement"]
        })
        .to_string();
        let staged_replacement = queue.join(".replacement.json");
        std::fs::write(&staged_replacement, &replacement).unwrap();
        std::fs::rename(&staged_replacement, &file).unwrap();

        app.start();
        apply_shell_browser_windows(&app);
        app.store().release_saves();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            replacement,
            "a replacement file with the same name is never unlinked"
        );

        let data2 = tempfile::tempdir().unwrap();
        let queue2 = queue_in(cache.path(), data2.path());
        let file2 = enqueue(&queue2, &["https://example.com/dir-replace".to_owned()]).unwrap();
        let app2 = disk_coordinator(data2.path(), &queue2);
        app2.store().hold_saves();
        assert_eq!(deliver_queued_in(&queue2, None, &app2).links, 1);

        let moved = cache.path().join("moved-aside");
        std::fs::rename(&queue2, &moved).unwrap();
        std::fs::create_dir(&queue2).unwrap();
        std::fs::set_permissions(&queue2, std::fs::Permissions::from_mode(0o755)).unwrap();
        let keep = queue2.join(file2.file_name().unwrap());
        std::fs::write(&keep, b"keep-in-replaced-dir").unwrap();

        app2.start();
        apply_shell_browser_windows(&app2);
        app2.store().release_saves();
        assert!(app2.store().flush(Duration::from_secs(30)));
        assert_eq!(
            std::fs::metadata(&queue2).unwrap().permissions().mode() & 0o777,
            0o755,
            "cleanup never chmods a replaced queue directory"
        );
        assert_eq!(std::fs::read(&keep).unwrap(), b"keep-in-replaced-dir");
    }

    #[cfg(unix)]
    #[test]
    fn legacy_open_queued_senders_and_receivers_remain_compatible() {
        use std::io::BufRead;
        use std::os::unix::net::UnixListener;

        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let file = enqueue(&queue, &["https://example.com/legacy-sender".to_owned()]).unwrap();
        let record = file.file_name().unwrap().to_str().unwrap().to_owned();
        let config = test_launch_config(data.path(), &[]);

        let app = disk_coordinator(data.path(), &queue);
        let _server = crate::ipc::socket::ControlServer::start(config.socket_path(), &app).unwrap();
        let mut running =
            RunningArdia::connect(&config.socket_path(), Duration::from_secs(2)).unwrap();
        let reply = running
            .ask(
                0,
                crate::control_protocol::OPEN_QUEUED,
                serde_json::json!({ "record": record }),
            )
            .unwrap();
        assert!(matches!(reply, Reply::Answered(_)));
        assert!(
            !file.exists(),
            "legacy sender without defer_unlink sees record removed"
        );
        app.start();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert!(tab_urls(&app).contains(&"https://example.com/legacy-sender".to_owned()));

        let data2 = tempfile::tempdir().unwrap();
        let queue2 = queue_in(cache.path(), data2.path());
        let config2 = test_launch_config(data2.path(), &["https://example.com/old-receiver"]);
        let socket2 = config2.socket_path();
        let listener = UnixListener::bind(&socket2).unwrap();
        let queue_for_server = queue2.clone();
        let server = std::thread::spawn(move || {
            let mut drained = Vec::new();
            for stream in listener.incoming().take(2) {
                let mut stream = stream.unwrap();
                let mut reader = io::BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 {
                        break;
                    }
                    let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                    assert_eq!(req["method"], crate::control_protocol::OPEN_QUEUED);
                    if req["params"].get("defer_unlink").is_some() {
                        writeln!(
                            stream,
                            "{}",
                            serde_json::json!({
                                "id": req["id"],
                                "error": {
                                    "code": "bad_request",
                                    "message": "open_queued: This method takes no defer_unlink (it takes record)."
                                }
                            })
                        )
                        .unwrap();
                    } else {
                        let rec = req["params"]["record"].as_str().unwrap();
                        take_queued_each(
                            &queue_for_server,
                            Some(rec),
                            || false,
                            |u| {
                                drained.extend(u);
                            },
                        );
                        writeln!(
                            stream,
                            "{}",
                            serde_json::json!({ "id": req["id"], "result": { "opened": 1 } })
                        )
                        .unwrap();
                    }
                }
            }
            drained
        });

        assert_eq!(
            leave_for_later(&config2, Some(&queue2), "Another Ardia"),
            Some(0)
        );
        assert_eq!(server.join().unwrap(), ["https://example.com/old-receiver"]);
    }

    #[cfg(unix)]
    #[test]
    fn transient_unlink_failure_retries_without_reopening() {
        use std::os::unix::fs::PermissionsExt;

        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        enqueue(&queue, &["https://example.com/retry-unlink".to_owned()]).unwrap();

        let app = disk_coordinator(data.path(), &queue);
        app.store().hold_saves();
        assert_eq!(deliver_queued_in(&queue, None, &app).links, 1);
        std::fs::set_permissions(&queue, std::fs::Permissions::from_mode(0o500)).unwrap();

        app.start();
        apply_shell_browser_windows(&app);
        app.store().release_saves();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert_eq!(
            queued_record_names(&queue).len(),
            1,
            "record remains when unlink fails transiently"
        );

        std::fs::set_permissions(&queue, std::fs::Permissions::from_mode(0o700)).unwrap();
        let retry = deliver_queued_in(&queue, None, &app);
        assert_eq!(retry.links, 0, "retry unlinks without reopening the link");
        assert!(queued_record_names(&queue).is_empty());
        assert_eq!(
            tab_urls(&app)
                .iter()
                .filter(|url| url.as_str() == "https://example.com/retry-unlink")
                .count(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn explicit_accepted_false_is_rejected_even_when_record_file_is_gone() {
        use std::io::BufRead;
        use std::os::unix::net::UnixListener;

        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let config = test_launch_config(data.path(), &["https://example.com/rejected-gone"]);
        let socket = config.socket_path();
        let listener = UnixListener::bind(&socket).unwrap();
        let queue_for_server = queue.clone();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.unwrap();
                let mut line = String::new();
                if io::BufReader::new(&stream).read_line(&mut line).unwrap() == 0 {
                    continue;
                }
                let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                let rec = req["params"]["record"].as_str().unwrap();
                let _ = std::fs::remove_file(queue_for_server.join(rec));
                writeln!(
                    stream,
                    "{}",
                    serde_json::json!({
                        "id": req["id"],
                        "result": { "opened": 0, "accepted": false }
                    })
                )
                .unwrap();
            }
        });

        assert_eq!(
            leave_for_later(&config, Some(&queue), "Another Ardia"),
            None
        );
        server.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn little_ardia_queued_link_stays_on_disk_until_shell_opens_window() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        enqueue(&queue, &["https://example.com/little-ardia".to_owned()]).unwrap();

        let app = disk_coordinator(data.path(), &queue);
        assert_eq!(deliver_queued_in(&queue, None, &app).links, 1);
        app.start();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert!(
            tab_urls(&app).contains(&"https://example.com/little-ardia".to_owned()),
            "little ardia window created in state"
        );
        assert_eq!(
            queued_record_names(&queue).len(),
            1,
            "little ardia record stays on disk until shell opens the window"
        );

        let opened = apply_shell_browser_windows(&app);
        assert!(opened >= 1);
        assert!(app.store().flush(Duration::from_secs(30)));
        assert!(
            queued_record_names(&queue).is_empty(),
            "little ardia record unlinks after shell opens its window"
        );
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_pump_and_stage_never_strands_queued_record() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let app = disk_coordinator(data.path(), &queue);
        app.start();
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("openLinksInLittleArdia", false),
            from_sync: false,
        })
        .unwrap();
        assert!(app.store().flush(Duration::from_secs(30)));

        let stop = Arc::new(AtomicBool::new(false));
        let stop_sender = stop.clone();
        let app_sender = app.clone();
        let queue_sender = queue.clone();
        let count = 24usize;
        let producer = std::thread::spawn(move || {
            for index in 0..count {
                let file = enqueue(
                    &queue_sender,
                    &[format!("https://example.com/concurrent-{index}")],
                )
                .unwrap();
                let name = file.file_name().unwrap().to_str().unwrap().to_owned();
                let delivered = deliver_queued_in(&queue_sender, Some(&name), &app_sender);
                assert!(delivered.accepted);
                std::thread::yield_now();
            }
            stop_sender.store(true, Ordering::Release);
        });

        while !stop.load(Ordering::Acquire) {
            app.pump();
            std::thread::yield_now();
        }
        producer.join().unwrap();
        app.pump();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert!(
            queued_record_names(&queue).is_empty(),
            "no queued record stranded by concurrent pump"
        );
        let urls = tab_urls(&app);
        for index in 0..count {
            let expected = format!("https://example.com/concurrent-{index}");
            assert_eq!(
                urls.iter().filter(|url| **url == expected).count(),
                1,
                "{expected} opened exactly once"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn failed_settings_window_open_keeps_queued_record_on_disk() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        enqueue(&queue, &["ardia://settings/general".to_owned()]).unwrap();

        let app = disk_coordinator(data.path(), &queue);
        assert_eq!(deliver_queued_in(&queue, None, &app).links, 1);
        app.start();
        let _ = app.take_effects();
        app.note_settings_failed();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert_eq!(
            queued_record_names(&queue).len(),
            1,
            "failed settings open leaves record on disk"
        );
    }

    #[cfg(unix)]
    #[test]
    fn inflight_opening_hook_during_shutdown_defers_until_quit_cancelled() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        enqueue(&queue, &["https://ask.test/deferred-quit".to_owned()]).unwrap();

        let hooks = serde_json::json!({"hooks": [
            {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
        ]});
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::create_dir_all(data.path().join("config")).unwrap();
        std::fs::write(data.path().join("config/hooks.json"), hooks.to_string()).unwrap();
        std::fs::write(
            data.path()
                .join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .unwrap();

        let app = disk_coordinator(data.path(), &queue);
        app.start();
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("openLinksInLittleArdia", false),
            from_sync: false,
        })
        .unwrap();
        let connection = 9_617_202;
        let buffer = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<u8>::new()));
        struct Capture(std::sync::Arc<parking_lot::Mutex<Vec<u8>>>);
        impl io::Write for Capture {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.lock().extend_from_slice(buf);
                Ok(buf.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        crate::control_events::connected(
            connection,
            std::sync::Arc::new(parking_lot::Mutex::new(Box::new(Capture(buffer.clone())))),
        );
        app.control_subscribe(
            connection,
            &serde_json::json!({"events": [], "hooks": hooks["hooks"]}),
        )
        .unwrap();

        let parked_before = app.poll_parked();
        assert_eq!(deliver_queued_in(&queue, None, &app).links, 1);
        app.pump();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let decide_id = loop {
            app.pump();
            let text = String::from_utf8_lossy(&buffer.lock()).into_owned();
            if let Some(id) = text.lines().find_map(|line| {
                serde_json::from_str::<serde_json::Value>(line)
                    .ok()
                    .and_then(|v| v.get("decide")?.as_str().map(str::to_owned))
            }) {
                break id;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "decide ask never arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(
            app.poll_parked(),
            parked_before + 1,
            "opening hook is parked waiting for answer"
        );

        app.hold_for_quit();
        crate::control_decide::answer(
            connection,
            &serde_json::json!({
                "decide": decide_id,
                "answer": {"url": "https://rewritten.example/deferred-quit"}
            }),
        )
        .unwrap();
        for _ in 0..8 {
            app.poll_parked();
            app.pump();
        }
        assert_eq!(
            app.poll_parked(),
            parked_before,
            "hook continuation resolved during shutdown"
        );
        assert!(
            !tab_urls(&app).contains(&"https://ask.test/deferred-quit".to_owned())
                && !tab_urls(&app).contains(&"https://rewritten.example/deferred-quit".to_owned()),
            "hook resolving during shutdown does not open tab"
        );
        assert_eq!(
            queued_record_names(&queue).len(),
            1,
            "record stays on disk during shutdown"
        );

        crate::control_events::closed(connection);
        app.quit_cancelled_by_engine();
        for _ in 0..8 {
            app.poll_parked();
            app.pump();
        }
        assert!(app.store().flush(Duration::from_secs(30)));
        assert!(
            tab_urls(&app).contains(&"https://rewritten.example/deferred-quit".to_owned()),
            "deferred continuation keeps hook verdict after quit is cancelled"
        );
        assert!(queued_record_names(&queue).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn transient_partial_batch_rewrite_error_retries_on_next_scan() {
        use std::os::unix::fs::PermissionsExt;

        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        enqueue(
            &queue,
            &[
                "https://free.test/rewrite-first".to_owned(),
                "https://ask.test/rewrite-second".to_owned(),
            ],
        )
        .unwrap();

        let hooks = serde_json::json!({"hooks": [
            {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}
        ]});
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::create_dir_all(data.path().join("config")).unwrap();
        std::fs::write(data.path().join("config/hooks.json"), hooks.to_string()).unwrap();
        std::fs::write(
            data.path()
                .join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .unwrap();

        let app = disk_coordinator(data.path(), &queue);
        app.start();
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("openLinksInLittleArdia", false),
            from_sync: false,
        })
        .unwrap();
        let connection = 9_617_203;
        struct Sink;
        impl io::Write for Sink {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                Ok(buf.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        crate::control_events::connected(
            connection,
            std::sync::Arc::new(parking_lot::Mutex::new(Box::new(Sink))),
        );
        app.control_subscribe(
            connection,
            &serde_json::json!({"events": [], "hooks": hooks["hooks"]}),
        )
        .unwrap();

        app.store().hold_saves();
        assert_eq!(deliver_queued_in(&queue, None, &app).links, 2);
        std::fs::set_permissions(&queue, std::fs::Permissions::from_mode(0o500)).unwrap();
        app.pump();
        app.store().release_saves();
        assert!(app.store().flush(Duration::from_secs(30)));
        let names = queued_record_names(&queue);
        assert_eq!(names.len(), 1);
        let before_retry = std::fs::read_to_string(queue.join(&names[0])).unwrap();
        assert!(
            before_retry.contains("https://free.test/rewrite-first"),
            "transient error kept original record before retry"
        );

        std::fs::set_permissions(&queue, std::fs::Permissions::from_mode(0o700)).unwrap();
        let retry = deliver_queued_in(&queue, None, &app);
        assert_eq!(retry.links, 0);
        let after_retry = std::fs::read_to_string(queue.join(&names[0])).unwrap();
        assert!(
            !after_retry.contains("https://free.test/rewrite-first"),
            "retry rewrote out the persisted link: {after_retry}"
        );
        assert!(after_retry.contains("https://ask.test/rewrite-second"));
        crate::control_events::closed(connection);
    }

    #[cfg(unix)]
    #[test]
    fn replaced_queued_record_is_not_marked_recently_opened() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let file = enqueue(
            &queue,
            &["https://example.com/original-before-replace".to_owned()],
        )
        .unwrap();
        let name = file.file_name().unwrap().to_str().unwrap().to_owned();

        let app = disk_coordinator(data.path(), &queue);
        app.start();
        app.dispatch_action(ardia_state::actions::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("openLinksInLittleArdia", false),
            from_sync: false,
        })
        .unwrap();
        app.store().hold_saves();
        assert_eq!(deliver_queued_in(&queue, Some(&name), &app).links, 1);
        app.pump();

        let staged = queue.join(".replacement-record.json");
        let replacement = serde_json::json!({
            "version": QUEUE_VERSION,
            "queuedAt": now_ms(),
            "urls": ["https://example.com/replacement-after-replace"]
        })
        .to_string();
        std::fs::write(&staged, &replacement).unwrap();
        std::fs::rename(&staged, &file).unwrap();

        app.store().release_saves();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert!(file.exists(), "replacement record is preserved on disk");

        let delivery = deliver_queued_in(&queue, Some(&name), &app);
        assert!(delivery.accepted);
        assert_eq!(
            delivery.links, 1,
            "replacement record with new inode is staged rather than skipped as recently opened"
        );
        app.pump();
        assert!(app.store().flush(Duration::from_secs(30)));
        assert!(
            tab_urls(&app).contains(&"https://example.com/replacement-after-replace".to_owned())
        );
        assert!(
            !file.exists(),
            "replacement record is removed once opened and saved"
        );
    }
}
