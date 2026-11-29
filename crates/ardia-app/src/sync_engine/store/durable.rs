use std::io;
use std::path::{Path, PathBuf};

pub trait Durable: Send + Sync {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>>;
    fn list(&self, dir: &Path) -> io::Result<Vec<String>>;
    fn exists(&self, path: &Path) -> bool;
    fn create_dir(&self, path: &Path) -> io::Result<()>;
    fn write_tmp(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    fn fsync(&self, path: &Path) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn fsync_dir(&self, dir: &Path) -> io::Result<()>;
    fn remove(&self, path: &Path) -> io::Result<()>;
    fn remove_dir_all(&self, path: &Path) -> io::Result<()>;
    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>>;
    fn ubiquitous(&self, dir: &Path) -> bool;
}

pub fn tmp_name(name: &str) -> String {
    format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Barrier {
    Strong,
    Weak,
}

pub fn flush_dir_barrier(fs: &dyn Durable, dir: &Path) -> io::Result<Barrier> {
    match fs.fsync_dir(dir) {
        Ok(()) => Ok(Barrier::Strong),
        Err(problem) if unsupported(&problem) => Ok(Barrier::Weak),
        Err(problem) => Err(problem),
    }
}

pub fn write_atomic(fs: &dyn Durable, dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs.create_dir(dir)?;
    let temp = dir.join(tmp_name(name));
    fs.write_tmp(&temp, bytes)?;
    fs.fsync(&temp)?;
    fs.rename(&temp, &dir.join(name))?;
    flush_dir_barrier(fs, dir).map(|_| ())
}

pub struct WriteFailure {
    pub visible: bool,
    pub problem: io::Error,
}

pub fn write_visible(
    fs: &dyn Durable,
    dir: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<Barrier, WriteFailure> {
    let hidden = |problem| WriteFailure {
        visible: false,
        problem,
    };
    fs.create_dir(dir).map_err(hidden)?;
    let temp = dir.join(tmp_name(name));
    fs.write_tmp(&temp, bytes).map_err(hidden)?;
    fs.fsync(&temp).map_err(hidden)?;
    fs.rename(&temp, &dir.join(name)).map_err(hidden)?;
    flush_dir_barrier(fs, dir).map_err(|problem| WriteFailure {
        visible: true,
        problem,
    })
}

pub struct RealFs;

pub fn unsupported(problem: &io::Error) -> bool {
    problem.kind() == io::ErrorKind::Unsupported
}

pub fn full_flush_may_fall_back(errno: i32) -> bool {
    errno == libc::ENOTSUP || errno == libc::EINVAL || errno == libc::ENOTTY
}

fn not_supported() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "this disk can't flush that")
}

#[cfg(target_os = "macos")]
fn full_fsync(file: &std::fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let done = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) };
    if done != -1 {
        return Ok(());
    }
    let problem = io::Error::last_os_error();
    match problem.raw_os_error() {
        Some(errno) if full_flush_may_fall_back(errno) => file.sync_all(),
        _ => Err(problem),
    }
}

#[cfg(not(target_os = "macos"))]
fn full_fsync(file: &std::fs::File) -> io::Result<()> {
    file.sync_all()
}

fn flush_dir(dir: &Path) -> io::Result<()> {
    match std::fs::File::open(dir).and_then(|d| full_fsync(&d)) {
        Err(problem) if problem.raw_os_error().is_some_and(full_flush_may_fall_back) => {
            Err(not_supported())
        }
        other => other,
    }
}

struct FileLock {
    _file: std::fs::File,
}

impl Durable for RealFs {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(problem) => Err(problem),
        }
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(problem) => return Err(problem),
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        Ok(names)
    }

    fn exists(&self, path: &Path) -> bool {
        match std::fs::symlink_metadata(path) {
            Ok(_) => true,
            Err(problem) => problem.kind() != io::ErrorKind::NotFound,
        }
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }

    fn write_tmp(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        std::fs::write(path, bytes)
    }

    fn fsync(&self, path: &Path) -> io::Result<()> {
        full_fsync(&std::fs::File::open(path)?)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn fsync_dir(&self, dir: &Path) -> io::Result<()> {
        flush_dir(dir)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        match std::fs::remove_file(path) {
            Err(problem) if problem.kind() != io::ErrorKind::NotFound => Err(problem),
            _ => Ok(()),
        }
    }

    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        match std::fs::remove_dir_all(path) {
            Err(problem) if problem.kind() != io::ErrorKind::NotFound => Err(problem),
            _ => Ok(()),
        }
    }

    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let held = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if held != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "another Ardia holds this sync store",
                ));
            }
        }
        Ok(Box::new(FileLock { _file: file }))
    }

    fn ubiquitous(&self, dir: &Path) -> bool {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        in_icloud(dir, home.as_deref())
    }
}

pub fn in_icloud(dir: &Path, home: Option<&Path>) -> bool {
    let text = dir.to_string_lossy();
    if text.contains("/Library/Mobile Documents/") || text.contains("com~apple~CloudDocs") {
        return true;
    }
    home.is_some_and(|home| dir.starts_with(home.join("Library/Mobile Documents")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_filesystem_writes_atomically_and_lists_sorted() {
        let dir = tempfile::tempdir().unwrap();
        let fs = RealFs;
        let at = dir.path().join("sync");
        write_atomic(&fs, &at, "b", b"two").unwrap();
        write_atomic(&fs, &at, "a", b"one").unwrap();
        assert_eq!(fs.read(&at.join("a")).unwrap().unwrap(), b"one");
        assert_eq!(fs.list(&at).unwrap(), vec!["a", "b"]);
        assert!(fs.read(&at.join("c")).unwrap().is_none());
        fs.remove(&at.join("c")).unwrap();
    }

    #[test]
    fn a_second_lock_on_the_same_store_is_refused_until_the_first_drops() {
        let dir = tempfile::tempdir().unwrap();
        let fs = RealFs;
        let path = dir.path().join("sync/LOCK");
        let first = fs.lock(&path).unwrap();
        assert_eq!(
            fs.lock(&path).err().map(|e| e.kind()),
            Some(io::ErrorKind::WouldBlock)
        );
        drop(first);
        assert!(fs.lock(&path).is_ok());
    }

    #[test]
    fn data_dirs_in_icloud_drive_are_recognised() {
        let home = Path::new("/Users/me");
        assert!(in_icloud(
            Path::new("/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia"),
            Some(home)
        ));
        assert!(!in_icloud(
            Path::new("/Users/me/Library/Application Support/Ardia"),
            Some(home)
        ));
    }
}
