use std::fs::{DirBuilder, File, Metadata, OpenOptions};
use std::path::Path;

use super::{OpenFlags, UnixMode};

pub const KEEPS_EXECUTE_BITS: bool = true;
pub const NO_FOLLOW: i32 = libc::O_NOFOLLOW;
pub const NO_WAIT: i32 = libc::O_NONBLOCK;

impl UnixMode for OpenOptions {
    fn unix_mode(&mut self, mode: u32) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.mode(mode)
    }
}

impl UnixMode for DirBuilder {
    fn unix_mode(&mut self, mode: u32) -> &mut Self {
        use std::os::unix::fs::DirBuilderExt;
        self.mode(mode)
    }
}

impl OpenFlags for OpenOptions {
    fn open_flags(&mut self, flags: i32) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.custom_flags(flags)
    }
}

pub fn mode_of(meta: &Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode()
}

pub fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

pub fn set_file_mode(file: &File, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(std::fs::Permissions::from_mode(mode))
}

pub fn is_runnable_file(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
        && std::ffi::CString::new(path.as_os_str().as_bytes()).is_ok_and(|file| unsafe {
            libc::faccessat(libc::AT_FDCWD, file.as_ptr(), libc::X_OK, libc::AT_EACCESS) == 0
        })
}

fn is_private_file(meta: &Metadata, owner: libc::uid_t, cap: u64) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.is_file()
        && meta.uid() == owner
        && meta.mode() & 0o077 == 0
        && (1..=cap).contains(&meta.len())
}

pub fn open_private_file(path: &Path, cap: u64) -> Option<File> {
    let file = OpenOptions::new()
        .read(true)
        .open_flags(NO_FOLLOW | NO_WAIT)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    is_private_file(&meta, unsafe { libc::getuid() }, cap).then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_file_opens_without_waiting_only_at_its_own_path_and_within_the_cap() {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret");
        std::fs::write(&secret, b"12345").unwrap();
        set_mode(&secret, 0o600).unwrap();
        for cap in [5, u64::MAX] {
            let mut file = open_private_file(&secret, cap).unwrap();
            let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
            assert_ne!(flags & NO_WAIT, 0);
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, b"12345");
        }
        for cap in [0, 4] {
            assert!(open_private_file(&secret, cap).is_none(), "{cap}");
        }
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        let empty = dir.path().join("empty");
        std::fs::write(&empty, b"").unwrap();
        set_mode(&empty, 0o600).unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        set_mode(&folder, 0o700).unwrap();
        let pipe = dir.path().join("pipe");
        let name = std::ffi::CString::new(pipe.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        for path in [link, empty, folder, pipe, dir.path().join("missing")] {
            assert!(open_private_file(&path, u64::MAX).is_none(), "{path:?}");
        }
    }

    #[test]
    fn a_file_someone_else_owns_or_may_use_is_not_private() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("secret");
        std::fs::write(&secret, b"12345").unwrap();
        for (mode, private) in [
            (0o600, true),
            (0o700, true),
            (0o640, false),
            (0o620, false),
            (0o610, false),
            (0o604, false),
            (0o602, false),
            (0o601, false),
        ] {
            set_mode(&secret, mode).unwrap();
            assert_eq!(open_private_file(&secret, 5).is_some(), private, "{mode:o}");
        }
        set_mode(&secret, 0o600).unwrap();
        let meta = std::fs::metadata(&secret).unwrap();
        assert!(is_private_file(&meta, meta.uid(), 5));
        assert!(!is_private_file(&meta, meta.uid() ^ 1, 5));
    }

    #[test]
    fn a_file_is_runnable_exactly_when_this_user_can_start_it() {
        let dir = tempfile::tempdir().unwrap();
        for mode in [0o755, 0o700, 0o500, 0o641, 0o614, 0o644, 0o611, 0o000] {
            let program = dir.path().join(format!("{mode:o}"));
            std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
            set_mode(&program, mode).unwrap();
            let link = dir.path().join(format!("link to {mode:o}"));
            std::os::unix::fs::symlink(&program, &link).unwrap();
            let starts = std::process::Command::new(&program)
                .status()
                .map_err(|error| error.kind())
                != Err(std::io::ErrorKind::PermissionDenied);
            for path in [&program, &link] {
                assert_eq!(is_runnable_file(path), starts, "{mode:o}: {path:?}");
            }
        }
        std::fs::create_dir(dir.path().join("folder")).unwrap();
        for path in ["folder", "missing", "with\0nul"] {
            assert!(!is_runnable_file(&dir.path().join(path)), "{path:?}");
        }
    }
}
