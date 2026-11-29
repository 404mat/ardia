use std::fs::{File, OpenOptions, Permissions};
use std::io;
use std::path::Path;

use crate::admit;

fn admitted<T>(what: &str, path: &Path, run: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    admit(&format!("{what} {}", path.display()))?;
    run()
}

pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let path = path.as_ref();
    admitted("write", path, || std::fs::write(path, bytes))
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    admitted("rename", to, || std::fs::rename(from, to))
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    let (from, to) = (from.as_ref(), to.as_ref());
    admitted("copy", to, || std::fs::copy(from, to))
}

pub fn hard_link(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    let (original, link) = (original.as_ref(), link.as_ref());
    admitted("hard_link", link, || std::fs::hard_link(original, link))
}

#[cfg(unix)]
pub fn symlink(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    let (original, link) = (original.as_ref(), link.as_ref());
    admitted("symlink", link, || {
        std::os::unix::fs::symlink(original, link)
    })
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    admitted("remove_file", path, || std::fs::remove_file(path))
}

pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    admitted("remove_dir", path, || std::fs::remove_dir(path))
}

pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    admitted("remove_dir_all", path, || std::fs::remove_dir_all(path))
}

pub fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    admitted("create_dir", path, || std::fs::create_dir(path))
}

pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    admitted("create_dir_all", path, || std::fs::create_dir_all(path))
}

pub fn set_permissions(path: impl AsRef<Path>, permissions: Permissions) -> io::Result<()> {
    let path = path.as_ref();
    admitted("set_permissions", path, || {
        std::fs::set_permissions(path, permissions)
    })
}

pub fn create(path: impl AsRef<Path>) -> io::Result<File> {
    let path = path.as_ref();
    admitted("create", path, || File::create(path))
}

pub fn create_new(path: impl AsRef<Path>) -> io::Result<File> {
    let path = path.as_ref();
    admitted("create_new", path, || File::create_new(path))
}

pub fn open(options: &OpenOptions, path: impl AsRef<Path>) -> io::Result<File> {
    let path = path.as_ref();
    admitted("open", path, || options.open(path))
}

pub fn read_only() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true);
    options
}

pub fn open_to_read(path: impl AsRef<Path>) -> io::Result<File> {
    read_only().open(path)
}

#[cfg(unix)]
pub fn open_to_read_with(flags: i32, path: impl AsRef<Path>) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = read_only();
    options.custom_flags(flags);
    options.open(path)
}

pub fn build_dir(builder: &std::fs::DirBuilder, path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    admitted("build_dir", path, || builder.create(path))
}

pub fn sync_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    admitted("sync_dir", path, || open_to_read(path)?.sync_all())
}
