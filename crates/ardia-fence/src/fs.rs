use std::fs::{File, OpenOptions, Permissions};
use std::io;
use std::path::Path;

use crate::commit_at;

pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let path = path.as_ref();
    commit_at(path, || std::fs::write(path, bytes))
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    commit_at(to, || commit_at(from, || std::fs::rename(from, to)))
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    let (from, to) = (from.as_ref(), to.as_ref());
    commit_at(to, || std::fs::copy(from, to))
}

pub fn hard_link(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    let (original, link) = (original.as_ref(), link.as_ref());
    commit_at(link, || std::fs::hard_link(original, link))
}

#[cfg(unix)]
pub fn symlink(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    let (original, link) = (original.as_ref(), link.as_ref());
    commit_at(link, || std::os::unix::fs::symlink(original, link))
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    commit_at(path, || std::fs::remove_file(path))
}

pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    commit_at(path, || std::fs::remove_dir(path))
}

pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    commit_at(path, || std::fs::remove_dir_all(path))
}

pub fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    commit_at(path, || std::fs::create_dir(path))
}

pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    commit_at(path, || std::fs::create_dir_all(path))
}

pub fn set_permissions(path: impl AsRef<Path>, permissions: Permissions) -> io::Result<()> {
    let path = path.as_ref();
    commit_at(path, || std::fs::set_permissions(path, permissions))
}

pub fn create(path: impl AsRef<Path>) -> io::Result<File> {
    let path = path.as_ref();
    commit_at(path, || File::create(path))
}

pub fn create_new(path: impl AsRef<Path>) -> io::Result<File> {
    let path = path.as_ref();
    commit_at(path, || File::create_new(path))
}

pub fn open(options: &OpenOptions, path: impl AsRef<Path>) -> io::Result<File> {
    let path = path.as_ref();
    commit_at(path, || options.open(path))
}

pub fn open_to_read(options: &OpenOptions, path: impl AsRef<Path>) -> io::Result<File> {
    options.open(path)
}

pub fn build_dir(builder: &std::fs::DirBuilder, path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    commit_at(path, || builder.create(path))
}

pub trait FencedOpen {
    fn open_fenced(&self, path: impl AsRef<Path>) -> io::Result<File>;
    fn open_to_read(&self, path: impl AsRef<Path>) -> io::Result<File>;
}

impl FencedOpen for OpenOptions {
    fn open_fenced(&self, path: impl AsRef<Path>) -> io::Result<File> {
        open(self, path)
    }

    fn open_to_read(&self, path: impl AsRef<Path>) -> io::Result<File> {
        open_to_read(self, path)
    }
}

pub trait FencedBuild {
    fn create_fenced(&self, path: impl AsRef<Path>) -> io::Result<()>;
}

impl FencedBuild for std::fs::DirBuilder {
    fn create_fenced(&self, path: impl AsRef<Path>) -> io::Result<()> {
        build_dir(self, path)
    }
}
