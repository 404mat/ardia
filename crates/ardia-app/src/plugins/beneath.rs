use std::ffi::CString;
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub struct Folder {
    fd: OwnedFd,
}

fn c_name(name: &str) -> Result<CString> {
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return Err(Error::new(ErrorKind::InvalidInput, "not a plain file name"));
    }
    CString::new(name).map_err(|_| Error::new(ErrorKind::InvalidInput, "a name with a NUL"))
}

fn checked(fd: libc::c_int) -> Result<OwnedFd> {
    if fd < 0 {
        return Err(Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn kind_of(fd: &OwnedFd) -> Result<libc::stat> {
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut info) } != 0 {
        return Err(Error::last_os_error());
    }
    Ok(info)
}

fn is_regular(info: &libc::stat) -> bool {
    info.st_mode & libc::S_IFMT == libc::S_IFREG
}

fn not_a_file() -> Error {
    Error::new(ErrorKind::InvalidData, "not a regular file")
}

impl Folder {
    pub fn open(path: &Path) -> Result<Folder> {
        let text = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "a path with a NUL"))?;
        let fd = checked(unsafe {
            libc::open(
                text.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        })?;
        let info = kind_of(&fd)?;
        if info.st_mode & libc::S_IFMT != libc::S_IFDIR || info.st_uid != unsafe { libc::geteuid() }
        {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "not a folder Ardia owns",
            ));
        }
        Ok(Folder { fd })
    }

    pub fn open_read_only(path: &Path) -> Result<Folder> {
        Folder::open_with(path, libc::O_NOFOLLOW)
    }

    pub fn open_chosen(path: &Path) -> Result<Folder> {
        Folder::open_with(path, 0)
    }

    fn open_with(path: &Path, extra: libc::c_int) -> Result<Folder> {
        let text = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "a path with a NUL"))?;
        let fd = checked(unsafe {
            libc::open(
                text.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | extra,
            )
        })?;
        if kind_of(&fd)?.st_mode & libc::S_IFMT != libc::S_IFDIR {
            return Err(Error::new(ErrorKind::InvalidData, "not a folder"));
        }
        Ok(Folder { fd })
    }

    pub fn id(&self) -> Result<String> {
        let info = kind_of(&self.fd)?;
        Ok(format!("{}:{}", info.st_dev as u64, info.st_ino))
    }

    pub fn names(&self) -> Result<Vec<String>> {
        let copy = checked(unsafe { libc::dup(self.fd.as_raw_fd()) })?;
        let raw = copy.as_raw_fd();
        let listing = unsafe { libc::fdopendir(raw) };
        if listing.is_null() {
            return Err(Error::last_os_error());
        }
        std::mem::forget(copy);
        let mut names = Vec::new();
        loop {
            let entry = unsafe { libc::readdir(listing) };
            if entry.is_null() {
                break;
            }
            let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
            if let Ok(name) = name.to_str()
                && name != "."
                && name != ".."
            {
                names.push(name.to_owned());
            }
        }
        unsafe { libc::closedir(listing) };
        Ok(names)
    }

    pub fn regular_modified(&self, name: &str) -> Result<Option<std::time::SystemTime>> {
        Ok(self.entry(name)?.filter(is_regular).map(|info| {
            std::time::UNIX_EPOCH
                + std::time::Duration::new(
                    info.st_mtime.max(0) as u64,
                    info.st_mtime_nsec.clamp(0, 999_999_999) as u32,
                )
        }))
    }

    pub fn folder_at(&self, name: &str) -> Result<Folder> {
        let name = c_name(name)?;
        let fd = checked(unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        })?;
        if kind_of(&fd)?.st_mode & libc::S_IFMT != libc::S_IFDIR {
            return Err(Error::new(ErrorKind::InvalidData, "not a folder"));
        }
        Ok(Folder { fd })
    }

    pub fn read_path_bounded(&self, relative: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        let parts: Vec<&str> = relative.split('/').collect();
        let Some((file, folders)) = parts.split_last() else {
            return Err(Error::new(ErrorKind::InvalidInput, "an empty path"));
        };
        let mut inner: Option<Folder> = None;
        for name in folders {
            match inner.as_ref().unwrap_or(self).folder_at(name) {
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                next => inner = Some(next?),
            }
        }
        inner.as_ref().unwrap_or(self).read_bounded(file, limit)
    }

    fn entry(&self, name: &str) -> Result<Option<libc::stat>> {
        let name = c_name(name)?;
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe {
            libc::fstatat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                &mut info,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            let error = Error::last_os_error();
            return if error.kind() == ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(error)
            };
        }
        Ok(Some(info))
    }

    pub fn regular_size(&self, name: &str) -> Result<Option<u64>> {
        Ok(self
            .entry(name)?
            .filter(is_regular)
            .map(|info| info.st_size.max(0) as u64))
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (c_name(from)?, c_name(to)?);
        let fd = self.fd.as_raw_fd();
        if unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) } != 0 {
            return Err(Error::last_os_error());
        }
        Ok(())
    }

    pub fn remove(&self, name: &str) {
        if let Ok(name) = c_name(name) {
            unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) };
        }
    }

    fn open_at(&self, name: &str, flags: libc::c_int) -> Result<File> {
        let name = c_name(name)?;
        let fd = checked(unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                0o600 as libc::c_uint,
            )
        })?;
        if !is_regular(&kind_of(&fd)?) {
            return Err(not_a_file());
        }
        let raw = fd.as_raw_fd();
        unsafe {
            let flags = libc::fcntl(raw, libc::F_GETFL);
            if flags < 0 || libc::fcntl(raw, libc::F_SETFL, flags & !libc::O_NONBLOCK) < 0 {
                return Err(Error::last_os_error());
            }
        }
        Ok(File::from(fd))
    }

    pub fn append(&self, name: &str) -> Result<File> {
        self.open_at(name, libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND)
    }

    pub fn read_bounded(&self, name: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        let mut file = match self.open_at(name, libc::O_RDONLY) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        if file.metadata()?.len() > limit as u64 {
            return Err(Error::new(ErrorKind::FileTooLarge, "over its size limit"));
        }
        let mut bytes = Vec::new();
        (&mut file).take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(Error::new(ErrorKind::FileTooLarge, "over its size limit"));
        }
        Ok(Some(bytes))
    }

    pub fn replace(&self, name: &str, bytes: &[u8]) -> Result<()> {
        if self.entry(name)?.is_some_and(|info| !is_regular(&info)) {
            return Err(not_a_file());
        }
        let staged = format!(".{name}.{}", uuid::Uuid::new_v4());
        let written = self
            .open_at(&staged, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
            .and_then(|mut file| {
                file.write_all(bytes)?;
                file.sync_all()
            })
            .and_then(|_| self.rename(&staged, name));
        if written.is_err() {
            self.remove(&staged);
        }
        written
    }
}
