#![allow(clippy::disallowed_methods)]

pub mod fs;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::RwLock;

#[derive(Debug, Default)]
pub struct Fence {
    closed: AtomicBool,
    writers: RwLock<()>,
}

#[derive(Debug)]
pub struct Fenced;

impl std::fmt::Display for Fenced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the profile is closed to writes: the app no longer owns it")
    }
}

impl std::error::Error for Fenced {}

pub fn fenced() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, Fenced)
}

pub fn is_fenced(problem: &io::Error) -> bool {
    problem.get_ref().is_some_and(|inner| inner.is::<Fenced>())
}

impl Fence {
    pub fn commit<T>(&self, write: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let _writing = self.writers.read_recursive();
        if self.closed.load(Ordering::Acquire) {
            return Err(fenced());
        }
        write()
    }

    pub fn close(&self, wait: Duration) -> bool {
        self.closed.store(true, Ordering::Release);
        self.writers.try_write_for(wait).is_some()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
}

struct Claimed {
    roots: Vec<PathBuf>,
    fence: Arc<Fence>,
}

static CLAIMED: RwLock<Vec<Claimed>> = RwLock::new(Vec::new());

fn spellings(root: &Path) -> Vec<PathBuf> {
    let mut roots = vec![root.to_path_buf()];
    if let Ok(real) = root.canonicalize()
        && real != root
    {
        roots.push(real);
    }
    roots
}

pub fn claim(root: &Path) -> Arc<Fence> {
    let roots = spellings(root);
    let mut claimed = CLAIMED.write();
    if let Some(found) = claimed
        .iter()
        .find(|c| c.roots.iter().any(|r| roots.contains(r)))
    {
        return found.fence.clone();
    }
    let fence = Arc::new(Fence::default());
    claimed.push(Claimed {
        roots,
        fence: fence.clone(),
    });
    fence
}

pub fn covering(path: &Path) -> Option<Arc<Fence>> {
    let claimed = CLAIMED.read();
    claimed
        .iter()
        .filter_map(|c| {
            c.roots
                .iter()
                .filter(|root| path.starts_with(root))
                .map(|root| root.components().count())
                .max()
                .map(|depth| (depth, &c.fence))
        })
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, fence)| fence.clone())
}

pub fn commit_at<T>(path: &Path, write: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    match covering(path) {
        Some(fence) => fence.commit(write),
        None => write(),
    }
}

pub fn close(root: &Path, wait: Duration) -> bool {
    claim(root).close(wait)
}

pub fn is_closed(root: &Path) -> bool {
    covering(root).is_some_and(|fence| fence.is_closed())
}

#[cfg(test)]
mod tests;
