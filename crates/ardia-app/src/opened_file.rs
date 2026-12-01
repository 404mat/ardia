use std::fs::{File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Links {
    Follow,
    Refuse,
}

pub enum Opened {
    Missing,
    Failed(std::io::Error),
    File(File, Metadata),
}

pub fn open(path: &Path, links: Links) -> Opened {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let refuse = if links == Links::Refuse {
            libc::O_NOFOLLOW
        } else {
            0
        };
        options.custom_flags(refuse | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    match options.open(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Opened::Missing,
        Err(error) => Opened::Failed(error),
        Ok(file) => match file.metadata() {
            Ok(meta) => Opened::File(file, meta),
            Err(error) => Opened::Failed(error),
        },
    }
}

pub fn read_limited(file: File, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

pub fn read_regular(path: &Path, limit: u64, links: Links) -> Option<Vec<u8>> {
    match open(path, links) {
        Opened::File(file, meta) if meta.is_file() && meta.len() <= limit => {
            read_limited(file, limit)
        }
        _ => None,
    }
}

#[cfg(target_os = "macos")]
pub fn opened_path(file: &File) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::AsRawFd;
    let mut buffer = vec![0u8; libc::PATH_MAX as usize];
    let read = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) };
    if read == -1 {
        return None;
    }
    let end = buffer.iter().position(|b| *b == 0)?;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buffer[..end])))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn opened_path(file: &File) -> Option<PathBuf> {
    use std::os::unix::io::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
}

#[cfg(not(unix))]
pub fn opened_path(_: &File) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_takes_the_file_it_checked_and_stops_at_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data");
        std::fs::write(&file, b"twelve bytes").unwrap();
        assert_eq!(
            read_regular(&file, 12, Links::Refuse).as_deref(),
            Some(&b"twelve bytes"[..])
        );
        assert_eq!(
            read_regular(&file, 11, Links::Refuse),
            None,
            "over the limit"
        );
        assert_eq!(
            read_regular(dir.path(), 1 << 20, Links::Refuse),
            None,
            "a folder"
        );
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(
            read_regular(&link, 1 << 20, Links::Refuse),
            None,
            "a link is refused"
        );
        assert!(read_regular(&link, 1 << 20, Links::Follow).is_some());
        assert_eq!(
            read_regular(&dir.path().join("none"), 12, Links::Refuse),
            None
        );
    }

    #[test]
    fn the_opened_path_names_the_file_behind_the_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data");
        std::fs::write(&file, b"x").unwrap();
        let Opened::File(opened, _) = open(&file, Links::Refuse) else {
            panic!("opened");
        };
        let named = opened_path(&opened).expect("a path");
        assert_eq!(named.canonicalize().unwrap(), file.canonicalize().unwrap());
    }
}
