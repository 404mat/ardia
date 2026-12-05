use std::path::{Path, PathBuf};

pub const MARKER_FILE: &str = "linux-webui-imported.json";
pub const JOURNAL_FILE: &str = "linux-webui-import.journal";
pub const DOCUMENTS_DIR: &str = "Ardia";
pub const HOST_PROFILE: &str = "Default";
pub const WEBUI_SESSION: &str = "linux-session.json";
pub const SESSION: &str = "session.json";
pub const UNSTAMPED_SESSION_VERSION: u64 = 9;
pub const STAGING_PREFIX: &str = ".linux-webui-import-";
pub const KEPT_ASIDE_PREFIX: &str = "before-linux-webui-import-";
pub const DOCUMENTS: &[&str] = &[
    WEBUI_SESSION,
    "onboarding.json",
    "release-notes.json",
    "air-traffic.json",
    "link-sources.json",
    "omnibox-redirects.json",
    "bookmarks-cache.json",
    "shared-folders.json",
    "pins-backup.json",
    "bangs.txt",
    "sync.json",
    "sync-state.nns",
    "sync-journal.nns",
    "sync-extensions.json",
    "plugins.json",
    "live.canonical.json",
    "live.json",
    "imported-bookmarks.json",
    "download-moves.json",
    "downloads.json",
    "extensions-load-health.json",
    "report-draft.json",
    "telemetry.json",
    "telemetry-queue.json",
    "telemetry-daily.json",
    "automation-approvals.json",
];
pub const MAX_FILES: usize = 512;
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
pub const MAX_TOTAL: u64 = 512 * 1024 * 1024;
pub const IMPORTS: &str = "linux_webui_imports";
pub const IMPORT_FAILURES: &str = "linux_webui_import_failures";
pub const RECOVERIES: &str = "linux_webui_import_recoveries";

#[derive(Debug, PartialEq, Eq)]
pub enum Imported {
    AlreadyImported,
    NothingToImport,
    Done {
        files: usize,
        kept_aside: Option<PathBuf>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recovered {
    Nothing,
    RolledBack,
    Committed,
}

#[derive(Debug)]
pub enum Failure {
    Untouched(std::io::Error),
    Stranded {
        problem: std::io::Error,
        undo: String,
    },
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Untouched(problem) => write!(f, "{problem}"),
            Failure::Stranded { problem, undo } => {
                write!(f, "{problem}, and putting the folder back failed: {undo}")
            }
        }
    }
}

pub fn documents_of(engine_dir: &Path) -> PathBuf {
    engine_dir.join(HOST_PROFILE).join(DOCUMENTS_DIR)
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit())
}

pub fn importable(name: &str) -> bool {
    DOCUMENTS.contains(&name)
        || name
            .strip_prefix("pins-backup-")
            .and_then(|rest| rest.strip_suffix(".json"))
            .is_some_and(|rest| match rest.split_once('-') {
                Some((stamp, sequence)) => digits(stamp) && digits(sequence),
                None => digits(rest),
            })
}

pub fn target_name(name: &str) -> &str {
    if name == WEBUI_SESSION { SESSION } else { name }
}

pub fn overlapping(engine_dir: &Path, data_dir: &Path) -> bool {
    let engine = crate::cli::resolved_folder(engine_dir);
    let data = crate::cli::resolved_folder(data_dir);
    engine.starts_with(&data) || data.starts_with(&engine)
}

#[cfg(unix)]
fn invalid(message: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}

#[cfg(unix)]
mod at {
    use std::ffi::CString;
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::path::Path;

    #[derive(Debug)]
    pub struct Dir {
        fd: OwnedFd,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Kind {
        File,
        Dir,
        Other,
    }

    fn name_of(name: &str) -> std::io::Result<CString> {
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("{name:?} isn't a plain name"),
            ));
        }
        CString::new(name).map_err(|_| std::io::Error::other("a name holds a NUL"))
    }

    fn checked(result: libc::c_int) -> std::io::Result<libc::c_int> {
        if result < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(result)
        }
    }

    impl Dir {
        fn open_with(path: &Path, extra: libc::c_int) -> std::io::Result<Dir> {
            let path = CString::new(path.as_os_str().as_encoded_bytes())
                .map_err(|_| std::io::Error::other("a path holds a NUL"))?;
            let fd = checked(unsafe {
                libc::open(
                    path.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | extra,
                )
            })?;
            Ok(Dir {
                fd: unsafe { OwnedFd::from_raw_fd(fd) },
            })
        }

        pub fn open_unfollowed(path: &Path) -> std::io::Result<Dir> {
            match Dir::open_with(path, libc::O_NOFOLLOW) {
                Err(problem)
                    if matches!(problem.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR))
                        && std::fs::symlink_metadata(path)
                            .is_ok_and(|meta| meta.file_type().is_symlink()) =>
                {
                    Dir::open_with(&std::fs::canonicalize(path)?, libc::O_NOFOLLOW)
                }
                other => other,
            }
        }

        pub fn identity(&self) -> std::io::Result<(u64, u64)> {
            let mut stat: libc::stat = unsafe { std::mem::zeroed() };
            checked(unsafe { libc::fstat(self.raw(), &mut stat) })?;
            Ok((stat.st_dev as u64, stat.st_ino as u64))
        }

        #[cfg(target_os = "macos")]
        pub fn real_path(&self) -> std::io::Result<std::path::PathBuf> {
            let mut buffer = vec![0u8; libc::PATH_MAX as usize];
            checked(unsafe { libc::fcntl(self.raw(), libc::F_GETPATH, buffer.as_mut_ptr()) })?;
            let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
            buffer.truncate(end);
            let path: std::ffi::OsString = std::os::unix::ffi::OsStringExt::from_vec(buffer);
            Ok(std::path::PathBuf::from(path))
        }

        #[cfg(not(target_os = "macos"))]
        pub fn real_path(&self) -> std::io::Result<std::path::PathBuf> {
            std::fs::read_link(format!("/proc/self/fd/{}", self.raw()))
        }

        fn raw(&self) -> libc::c_int {
            self.fd.as_raw_fd()
        }

        #[cfg(target_os = "linux")]
        pub fn raw_fd(&self) -> libc::c_int {
            self.raw()
        }

        pub fn child(&self, name: &str) -> std::io::Result<Dir> {
            let name = name_of(name)?;
            let fd = checked(unsafe {
                libc::openat(
                    self.raw(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            })?;
            Ok(Dir {
                fd: unsafe { OwnedFd::from_raw_fd(fd) },
            })
        }

        pub fn kind(&self, name: &str) -> std::io::Result<Option<Kind>> {
            let name = name_of(name)?;
            let mut stat: libc::stat = unsafe { std::mem::zeroed() };
            let result = unsafe {
                libc::fstatat(
                    self.raw(),
                    name.as_ptr(),
                    &mut stat,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if result < 0 {
                let problem = std::io::Error::last_os_error();
                return if problem.kind() == std::io::ErrorKind::NotFound {
                    Ok(None)
                } else {
                    Err(problem)
                };
            }
            Ok(Some(match stat.st_mode & libc::S_IFMT {
                libc::S_IFREG => Kind::File,
                libc::S_IFDIR => Kind::Dir,
                _ => Kind::Other,
            }))
        }

        pub fn names(&self) -> std::io::Result<Vec<String>> {
            let copy = checked(unsafe { libc::dup(self.raw()) })?;
            let stream = unsafe { libc::fdopendir(copy) };
            if stream.is_null() {
                let problem = std::io::Error::last_os_error();
                unsafe { libc::close(copy) };
                return Err(problem);
            }
            unsafe { libc::rewinddir(stream) };
            let mut names = Vec::new();
            loop {
                let entry = unsafe { libc::readdir(stream) };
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
            unsafe { libc::closedir(stream) };
            Ok(names)
        }

        pub fn mkdir(&self, name: &str) -> std::io::Result<()> {
            let name = name_of(name)?;
            checked(unsafe { libc::mkdirat(self.raw(), name.as_ptr(), 0o700) }).map(drop)
        }

        pub fn create(&self, name: &str) -> std::io::Result<File> {
            let name = name_of(name)?;
            let fd = checked(unsafe {
                libc::openat(
                    self.raw(),
                    name.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    0o600 as libc::c_uint,
                )
            })?;
            Ok(unsafe { File::from_raw_fd(fd) })
        }

        pub fn read_file(&self, name: &str) -> std::io::Result<File> {
            let cname = name_of(name)?;
            let fd = checked(unsafe {
                libc::openat(
                    self.raw(),
                    cname.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            })?;
            let file = unsafe { File::from_raw_fd(fd) };
            if !file.metadata()?.is_file() {
                return Err(super::invalid(format!("{name} isn't a regular file")));
            }
            Ok(file)
        }

        pub fn identity_of(&self, name: &str) -> std::io::Result<Option<(u64, u64)>> {
            let name = name_of(name)?;
            let mut stat: libc::stat = unsafe { std::mem::zeroed() };
            let result = unsafe {
                libc::fstatat(
                    self.raw(),
                    name.as_ptr(),
                    &mut stat,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if result < 0 {
                let problem = std::io::Error::last_os_error();
                return if problem.kind() == std::io::ErrorKind::NotFound {
                    Ok(None)
                } else {
                    Err(problem)
                };
            }
            Ok(Some((stat.st_dev as u64, stat.st_ino as u64)))
        }

        #[cfg(target_os = "linux")]
        fn exclusive_rename(&self, from: &str, to_dir: &Dir, to: &str) -> std::io::Result<()> {
            let (cfrom, cto) = (name_of(from)?, name_of(to)?);
            checked(unsafe {
                libc::renameat2(
                    self.raw(),
                    cfrom.as_ptr(),
                    to_dir.raw(),
                    cto.as_ptr(),
                    libc::RENAME_NOREPLACE,
                )
            })
            .map(drop)
        }

        #[cfg(target_os = "macos")]
        fn exclusive_rename(&self, from: &str, to_dir: &Dir, to: &str) -> std::io::Result<()> {
            let (cfrom, cto) = (name_of(from)?, name_of(to)?);
            checked(unsafe {
                libc::renameatx_np(
                    self.raw(),
                    cfrom.as_ptr(),
                    to_dir.raw(),
                    cto.as_ptr(),
                    libc::RENAME_EXCL,
                )
            })
            .map(drop)
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        fn exclusive_rename(&self, _: &str, _: &Dir, _: &str) -> std::io::Result<()> {
            Err(std::io::Error::from_raw_os_error(libc::ENOSYS))
        }

        fn exclusive_rename_unsupported(problem: &std::io::Error) -> bool {
            problem.raw_os_error().is_some_and(|code| {
                [libc::EINVAL, libc::ENOSYS, libc::ENOTSUP, libc::EOPNOTSUPP].contains(&code)
            })
        }

        pub fn rename_new(&self, from: &str, to_dir: &Dir, to: &str) -> std::io::Result<()> {
            match self.exclusive_rename(from, to_dir, to) {
                Err(problem) if Self::exclusive_rename_unsupported(&problem) => {
                    self.link(from, to_dir, to)?;
                    self.remove_file(from)
                }
                other => other,
            }
        }

        fn remove_if_there(&self, name: &str) -> std::io::Result<()> {
            match self.remove_file(name) {
                Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        }

        pub fn moves_without_replacing(&self) -> std::io::Result<bool> {
            const PROBE: &str = ".no-replace-probe";
            const PROBED: &str = ".no-replace-probe-moved";
            self.remove_if_there(PROBE)?;
            self.remove_if_there(PROBED)?;
            drop(self.create(PROBE)?);
            let moved = self.exclusive_rename(PROBE, self, PROBED);
            self.remove_if_there(PROBE)?;
            self.remove_if_there(PROBED)?;
            match moved {
                Ok(()) => Ok(true),
                Err(problem) if Self::exclusive_rename_unsupported(&problem) => Ok(false),
                Err(problem) => Err(problem),
            }
        }

        pub fn link(&self, from: &str, to_dir: &Dir, to: &str) -> std::io::Result<()> {
            let (from, to) = (name_of(from)?, name_of(to)?);
            checked(unsafe {
                libc::linkat(self.raw(), from.as_ptr(), to_dir.raw(), to.as_ptr(), 0)
            })
            .map(drop)
        }

        pub fn rename(&self, from: &str, to_dir: &Dir, to: &str) -> std::io::Result<()> {
            let (from, to) = (name_of(from)?, name_of(to)?);
            checked(unsafe { libc::renameat(self.raw(), from.as_ptr(), to_dir.raw(), to.as_ptr()) })
                .map(drop)
        }

        pub fn remove_file(&self, name: &str) -> std::io::Result<()> {
            let name = name_of(name)?;
            checked(unsafe { libc::unlinkat(self.raw(), name.as_ptr(), 0) }).map(drop)
        }

        pub fn remove_dir(&self, name: &str) -> std::io::Result<()> {
            let name = name_of(name)?;
            checked(unsafe { libc::unlinkat(self.raw(), name.as_ptr(), libc::AT_REMOVEDIR) })
                .map(drop)
        }

        pub fn sync(&self) -> std::io::Result<()> {
            checked(unsafe { libc::fsync(self.raw()) }).map(drop)
        }

        pub fn open_lock(&self, name: &str) -> std::io::Result<File> {
            let cname = name_of(name)?;
            let fd = unsafe {
                libc::openat(
                    self.raw(),
                    cname.as_ptr(),
                    libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    0o666 as libc::c_uint,
                )
            };
            if fd < 0 {
                let problem = std::io::Error::last_os_error();
                if problem.raw_os_error() == Some(libc::ELOOP) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!("{name} is a link, so it can't be the lock"),
                    ));
                }
                return Err(problem);
            }
            Ok(unsafe { File::from_raw_fd(fd) })
        }
    }
}

#[cfg(unix)]
mod imp {
    use super::at::{Dir, Kind};
    use super::*;
    use std::io::{Read, Write};

    pub type Hook<'a> = &'a dyn Fn(usize) -> std::io::Result<()>;
    pub const JOURNAL_WRITTEN: usize = 0;
    pub const JOURNAL_CLEARED: usize = usize::MAX;
    pub const ROLLBACK_TAKING: usize = usize::MAX - 1;
    pub const NO_REPLACE_PROBED: usize = usize::MAX - 2;
    pub const HELD_SUFFIX: &str = ".rolled-back";
    pub const STAMPED_SESSION: &str = "session.json.stamped";

    #[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Journal {
        pub version: u64,
        pub stamp: u64,
        pub staging: String,
        pub aside: Option<String>,
        pub backups_made: bool,
        pub targets: Vec<String>,
        pub in_the_way: Vec<String>,
        pub digests: std::collections::BTreeMap<String, String>,
    }

    fn digest_of(dir: &Dir, name: &str) -> std::io::Result<String> {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        let mut reader = dir.read_file(name)?.take(MAX_FILE + 1);
        let mut buffer = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            total += read as u64;
            hasher.update(&buffer[..read]);
        }
        if total > MAX_FILE {
            return Err(invalid(format!("{name} is larger than an import carries")));
        }
        Ok(hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }

    fn not_found(problem: &std::io::Error) -> bool {
        problem.kind() == std::io::ErrorKind::NotFound
    }

    fn quietly(done: std::io::Result<()>) -> std::io::Result<()> {
        match done {
            Err(problem) if not_found(&problem) => Ok(()),
            other => other,
        }
    }

    fn write_atomically(dir: &Dir, temp: &str, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        quietly(dir.remove_file(temp))?;
        {
            let mut file = dir.create(temp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        dir.rename(temp, dir, name)?;
        dir.sync()
    }

    fn read_small(dir: &Dir, name: &str) -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        dir.read_file(name)?
            .take(crate::adopt::MAX_SMALL_DOC + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > crate::adopt::MAX_SMALL_DOC {
            return Err(invalid(format!("{name} is larger than it can be")));
        }
        Ok(bytes)
    }

    fn marker_stamp(data: &Dir) -> Option<u64> {
        let bytes = read_small(data, MARKER_FILE).ok()?;
        serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()?
            .get("importedAt")?
            .as_u64()
    }

    pub fn journal(data: &Dir) -> std::io::Result<Option<Journal>> {
        match data.kind(JOURNAL_FILE)? {
            None => Ok(None),
            Some(Kind::File) => {
                let bytes = read_small(data, JOURNAL_FILE)?;
                let journal: Journal = serde_json::from_slice(&bytes).map_err(|problem| {
                    invalid(format!("{JOURNAL_FILE} can't be read: {problem}"))
                })?;
                if let Some(problem) = journal_problem(&journal) {
                    return Err(invalid(format!(
                        "{JOURNAL_FILE} can't have been written by this app: {problem}"
                    )));
                }
                Ok(Some(journal))
            }
            Some(_) => Err(invalid(format!("{JOURNAL_FILE} isn't a regular file"))),
        }
    }

    pub fn journal_problem(journal: &Journal) -> Option<&'static str> {
        let unique = |names: &[String]| {
            let mut sorted: Vec<&String> = names.iter().collect();
            sorted.sort();
            sorted.windows(2).all(|pair| pair[0] != pair[1])
        };
        let carried =
            |name: &String| name == SESSION || (importable(name) && name != WEBUI_SESSION);
        if journal.version != 1 {
            return Some("an unknown version");
        }
        if journal.staging != format!("{STAGING_PREFIX}{}", journal.stamp) {
            return Some("a staging folder that isn't its own");
        }
        if journal.targets.len() > MAX_FILES || !journal.targets.iter().any(|name| name == SESSION)
        {
            return Some("no session, or more files than an import carries");
        }
        if journal.targets.is_empty()
            || !unique(&journal.targets)
            || !journal.targets.iter().all(carried)
        {
            return Some("files it doesn't carry, or the same file twice");
        }
        let hex = |value: &String| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if journal.digests.len() != journal.targets.len()
            || !journal
                .targets
                .iter()
                .all(|name| journal.digests.get(name).is_some_and(hex))
        {
            return Some("digests that don't match its files");
        }
        if !unique(&journal.in_the_way)
            || !journal
                .in_the_way
                .iter()
                .all(|name| journal.targets.contains(name))
        {
            return Some("files set aside that it didn't carry");
        }
        let aside = format!("{KEPT_ASIDE_PREFIX}{}", journal.stamp);
        match (&journal.aside, journal.in_the_way.is_empty()) {
            (None, true) if !journal.backups_made => None,
            (Some(named), false) if *named == aside => None,
            _ => Some("a backup that doesn't match what it set aside"),
        }
    }

    fn present(dir: &Dir, name: &str) -> Result<Option<Dir>, String> {
        match dir.child(name) {
            Ok(child) => Ok(Some(child)),
            Err(problem) if not_found(&problem) => Ok(None),
            Err(problem) => Err(format!("opening {name}: {problem}")),
        }
    }

    fn staged_by_import(_: &Dir, name: &str) -> bool {
        importable(name) || name == SESSION || name == STAMPED_SESSION
    }

    fn clear_staging(
        data: &Dir,
        staging_name: &str,
        staging: &Dir,
        ours: impl Fn(&Dir, &str) -> bool,
    ) -> Result<(), String> {
        let identity = staging
            .identity()
            .map_err(|problem| format!("looking at {staging_name}: {problem}"))?;
        let mut left = false;
        for name in staging
            .names()
            .map_err(|problem| format!("listing {staging_name}: {problem}"))?
        {
            if staging.kind(&name).ok().flatten() == Some(Kind::File) && ours(staging, &name) {
                quietly(staging.remove_file(&name))
                    .map_err(|problem| format!("removing {staging_name}/{name}: {problem}"))?;
            } else {
                left = true;
            }
        }
        staging
            .sync()
            .map_err(|problem| format!("syncing {staging_name}: {problem}"))?;
        let current = data
            .identity_of(staging_name)
            .map_err(|problem| format!("looking at {staging_name}: {problem}"))?;
        if !left && current == Some(identity) {
            quietly(data.remove_dir(staging_name))
                .map_err(|problem| format!("removing {staging_name}: {problem}"))?;
        }
        Ok(())
    }

    fn clear_transaction_staging(
        data: &Dir,
        journal: &Journal,
        staging: Option<&Dir>,
    ) -> Result<(), String> {
        let Some(staging) = staging else {
            return Ok(());
        };
        clear_staging(data, &journal.staging, staging, |dir, name| {
            journal
                .digests
                .get(name)
                .is_some_and(|digest| digest_of(dir, name).is_ok_and(|found| &found == digest))
        })
    }

    fn settle_interrupted(
        data: &Dir,
        journal: &Journal,
        aside: Option<&Dir>,
        staging: Option<&Dir>,
    ) -> Result<Vec<String>, String> {
        let looked = |what: &str, problem: std::io::Error| format!("{what}: {problem}");
        let mut restored = Vec::new();
        if let Some(aside) = aside {
            for name in &journal.in_the_way {
                let kept = aside
                    .identity_of(name)
                    .map_err(|problem| looked(&format!("looking for {name} set aside"), problem))?;
                let here = data
                    .identity_of(name)
                    .map_err(|problem| looked(&format!("looking for {name}"), problem))?;
                if kept.is_some() && kept == here {
                    restored.push(name.clone());
                }
            }
        }
        if let Some(staging) = staging {
            for name in &journal.targets {
                let held = format!("{name}{HELD_SUFFIX}");
                let Some(held_identity) = staging
                    .identity_of(&held)
                    .map_err(|problem| looked(&format!("looking for {held}"), problem))?
                else {
                    continue;
                };
                let here = data
                    .identity_of(name)
                    .map_err(|problem| looked(&format!("looking for {name}"), problem))?;
                if here == Some(held_identity) {
                    continue;
                }
                let imported = staging.kind(&held).ok().flatten() == Some(Kind::File)
                    && digest_of(staging, &held)
                        .is_ok_and(|digest| digest == journal.digests[name]);
                if imported {
                    staging
                        .remove_file(&held)
                        .map_err(|problem| looked(&format!("dropping {held}"), problem))?;
                } else {
                    staging.rename_new(&held, data, name).map_err(|problem| {
                        format!(
                            "{name} changed while an earlier rollback took it out and can't go back ({problem}); it is kept in {}/{held}",
                            journal.staging
                        )
                    })?;
                }
            }
        }
        Ok(restored)
    }

    pub fn roll_back(
        data: &Dir,
        journal: &Journal,
        staging: Option<Dir>,
        hook: Hook<'_>,
    ) -> Result<(), String> {
        let backups = present(data, crate::adopt::BACKUPS_DIR)?;
        let aside = match (&backups, journal.aside.as_deref()) {
            (Some(backups), Some(name)) => present(backups, name)?,
            _ => None,
        };
        let mut staging = staging;
        let restored = settle_interrupted(data, journal, aside.as_ref(), staging.as_ref())?;
        let mut kept_names = Vec::new();
        if let Some(aside) = &aside {
            for name in &journal.in_the_way {
                if !restored.contains(name)
                    && aside
                        .kind(name)
                        .map_err(|problem| format!("looking for {name} set aside: {problem}"))?
                        .is_some()
                {
                    kept_names.push(name.clone());
                }
            }
        }
        let mut ours = Vec::new();
        for name in &journal.targets {
            let existed = journal.in_the_way.contains(name);
            if existed && !kept_names.contains(name) {
                continue;
            }
            let here = data
                .kind(name)
                .map_err(|problem| format!("looking for {name}: {problem}"))?;
            if here.is_none() {
                continue;
            }
            let imported = here == Some(Kind::File)
                && digest_of(data, name).map_err(|problem| format!("reading {name}: {problem}"))?
                    == journal.digests[name];
            if imported {
                ours.push(name.clone());
            } else if existed {
                return Err(format!(
                    "{name} here isn't the copy the import put in, so the one it set aside can't go back over it"
                ));
            }
        }
        if !ours.is_empty() && staging.is_none() {
            data.mkdir(&journal.staging)
                .and_then(|()| data.child(&journal.staging))
                .map(|made| staging = Some(made))
                .map_err(|problem| {
                    format!(
                        "making {} to hold what rollback takes out: {problem}",
                        journal.staging
                    )
                })?;
        }
        let mut problems = Vec::new();
        let mut step = |what: String, done: std::io::Result<()>| {
            if let Err(problem) = quietly(done) {
                problems.push(format!("{what}: {problem}"));
            }
        };
        if marker_stamp(data) == Some(journal.stamp) {
            step(
                format!("removing {MARKER_FILE}"),
                data.remove_file(MARKER_FILE),
            );
        }
        step(
            "removing the marker's staging file".into(),
            data.remove_file(&format!("{STAGING_PREFIX}marker")),
        );
        let mut held_back = Vec::new();
        for name in &journal.targets {
            if let Some(holding) = &staging
                && ours.contains(name)
            {
                step(
                    format!("checking before taking {name} out"),
                    hook(ROLLBACK_TAKING),
                );
                let held = format!("{name}{HELD_SUFFIX}");
                match data.rename_new(name, holding, &held) {
                    Err(problem) if not_found(&problem) => {}
                    Err(problem) => step(format!("taking {name} back out"), Err(problem)),
                    Ok(()) => {
                        let still_ours = holding.kind(&held).ok().flatten() == Some(Kind::File)
                            && digest_of(holding, &held)
                                .is_ok_and(|digest| digest == journal.digests[name]);
                        if still_ours {
                            step(format!("dropping {held}"), holding.remove_file(&held));
                        } else if let Err(problem) = holding.rename_new(&held, data, name) {
                            held_back.push(format!(
                                "{name} changed while rollback took it out and can't go back ({problem}); it is kept in {}/{held}",
                                journal.staging
                            ));
                        }
                    }
                }
            }
            if let Some(aside) = &aside
                && kept_names.contains(name)
            {
                step(
                    format!("putting {name} back"),
                    aside.rename_new(name, data, name),
                );
            }
        }
        if let Some(aside) = &aside {
            step("syncing the folder set aside".into(), aside.sync());
        }
        if restored.is_empty() {
            if let (Some(backups), Some(aside_name)) = (&backups, journal.aside.as_deref()) {
                step(
                    format!("removing {aside_name}"),
                    backups.remove_dir(aside_name),
                );
                step(
                    format!("syncing {}", crate::adopt::BACKUPS_DIR),
                    backups.sync(),
                );
            }
            if journal.backups_made {
                step(
                    format!("removing {}", crate::adopt::BACKUPS_DIR),
                    data.remove_dir(crate::adopt::BACKUPS_DIR),
                );
            }
        }
        problems.extend(held_back);
        if problems.is_empty()
            && let Err(problem) = clear_transaction_staging(data, journal, staging.as_ref())
        {
            problems.push(problem);
        }
        if let Err(problem) = data.sync() {
            problems.push(format!("syncing the data folder: {problem}"));
        }
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        data.remove_file(JOURNAL_FILE)
            .and_then(|()| data.sync())
            .map_err(|problem| format!("removing {JOURNAL_FILE}: {problem}"))
    }

    fn commit(data: &Dir, journal: &Journal, staging: Option<&Dir>) -> std::io::Result<()> {
        clear_transaction_staging(data, journal, staging).map_err(std::io::Error::other)?;
        data.sync()?;
        data.remove_file(JOURNAL_FILE)?;
        data.sync()
    }

    pub fn recover(data: &Dir) -> Result<Recovered, Failure> {
        recover_with(data, &|_| Ok(()))
    }

    pub fn recover_with(data: &Dir, hook: Hook<'_>) -> Result<Recovered, Failure> {
        let journal = match journal(data) {
            Ok(Some(journal)) => journal,
            Ok(None) => return Ok(Recovered::Nothing),
            Err(problem) => {
                return Err(Failure::Stranded {
                    problem,
                    undo: format!("{JOURNAL_FILE} is left for a later start"),
                });
            }
        };
        let staging = match present(data, &journal.staging) {
            Ok(staging) => staging,
            Err(undo) => {
                return Err(Failure::Stranded {
                    problem: std::io::Error::other("an interrupted import was found"),
                    undo,
                });
            }
        };
        if marker_stamp(data) == Some(journal.stamp) {
            return commit(data, &journal, staging.as_ref())
                .map(|()| Recovered::Committed)
                .map_err(|problem| Failure::Stranded {
                    problem,
                    undo: "finishing a committed import".into(),
                });
        }
        roll_back(data, &journal, staging, hook)
            .map(|()| Recovered::RolledBack)
            .map_err(|undo| Failure::Stranded {
                problem: std::io::Error::other("an interrupted import was found"),
                undo,
            })
    }

    fn listing(source: &Dir) -> std::io::Result<Vec<String>> {
        let mut names = Vec::new();
        for name in source.names()? {
            if importable(&name) && source.kind(&name)? == Some(Kind::File) {
                names.push(name);
            }
        }
        if names.len() > MAX_FILES {
            return Err(invalid(format!(
                "more than {MAX_FILES} documents to carry over"
            )));
        }
        names.sort();
        Ok(names)
    }

    fn copy_bounded(
        source: &Dir,
        name: &str,
        staging: &Dir,
        to: &str,
        budget: &mut u64,
    ) -> std::io::Result<()> {
        let mut limited = source.read_file(name)?.take(MAX_FILE.min(*budget) + 1);
        let mut copy = staging.create(to)?;
        let copied = std::io::copy(&mut limited, &mut copy)?;
        if copied > MAX_FILE || copied > *budget {
            return Err(invalid(format!("{name} is larger than an import carries")));
        }
        *budget -= copied;
        copy.flush()?;
        copy.sync_all()
    }

    fn clear_stale_staging(data: &Dir) -> std::io::Result<()> {
        for name in data.names()? {
            if name.starts_with(STAGING_PREFIX)
                && data.kind(&name)? == Some(Kind::Dir)
                && let Some(stale) = present(data, &name).map_err(std::io::Error::other)?
            {
                clear_staging(data, &name, &stale, staged_by_import)
                    .map_err(std::io::Error::other)?;
            }
        }
        Ok(())
    }

    fn stamped_session(staging: &Dir) -> std::io::Result<()> {
        let mut bytes = Vec::new();
        staging
            .read_file(SESSION)?
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)?;
        let mut session: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|problem| invalid(format!("{WEBUI_SESSION} isn't JSON: {problem}")))?;
        let Some(fields) = session.as_object_mut() else {
            return Err(invalid(format!("{WEBUI_SESSION} isn't an object")));
        };
        if fields.contains_key("version") {
            return Ok(());
        }
        fields.insert("version".into(), UNSTAMPED_SESSION_VERSION.into());
        let stamped = serde_json::to_vec(&session)?;
        write_atomically(staging, STAMPED_SESSION, SESSION, &stamped)
    }

    fn session_loads(staging: &Dir) -> std::io::Result<()> {
        let mut bytes = Vec::new();
        staging
            .read_file(SESSION)?
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)?;
        ardia_state::persistence::session::usable_session(&bytes)
            .map(drop)
            .map_err(|problem| {
                invalid(format!(
                    "this app wouldn't open the earlier session ({problem})"
                ))
            })
    }

    fn apply(
        data: &Dir,
        staging: &Dir,
        journal: &Journal,
        source: &Path,
        hook: Hook<'_>,
    ) -> std::io::Result<()> {
        let mut moves = 0;
        let next = |moves: &mut usize| {
            *moves += 1;
            hook(*moves)
        };
        if let Some(aside_name) = &journal.aside {
            if journal.backups_made {
                data.mkdir(crate::adopt::BACKUPS_DIR)?;
            }
            let backups = data.child(crate::adopt::BACKUPS_DIR)?;
            backups.mkdir(aside_name)?;
            let aside = backups.child(aside_name)?;
            for name in &journal.in_the_way {
                next(&mut moves)?;
                data.rename(name, &aside, name)?;
            }
            aside.sync()?;
            backups.sync()?;
        }
        for name in &journal.targets {
            next(&mut moves)?;
            staging.rename(name, data, name)?;
        }
        data.sync()?;
        let marker = serde_json::json!({
            "version": 1,
            "importedAt": journal.stamp,
            "from": source.to_string_lossy(),
            "files": journal.targets,
            "keptAside": journal.aside.as_ref().map(|aside| format!("{}/{aside}", crate::adopt::BACKUPS_DIR)),
            "app": crate::cli::current_app_version(),
        });
        let staged_marker = format!("{STAGING_PREFIX}marker");
        quietly(data.remove_file(&staged_marker))?;
        {
            let mut file = data.create(&staged_marker)?;
            file.write_all(&serde_json::to_vec_pretty(&marker)?)?;
            file.sync_all()?;
        }
        next(&mut moves)?;
        data.rename(&staged_marker, data, MARKER_FILE)?;
        next(&mut moves)?;
        data.sync()?;
        next(&mut moves)
    }

    pub fn open_folder(data_dir: &Path) -> std::io::Result<(Dir, PathBuf)> {
        std::fs::create_dir_all(data_dir)?;
        let data = Dir::open_unfollowed(data_dir)?;
        let real = data.real_path()?;
        Ok((data, real))
    }

    pub fn open_engine(engine_dir: &Path) -> std::io::Result<Option<(Dir, PathBuf)>> {
        match Dir::open_unfollowed(engine_dir) {
            Ok(engine) => {
                let real = engine.real_path()?;
                Ok(Some((engine, real)))
            }
            Err(problem) if not_found(&problem) => Ok(None),
            Err(problem) => Err(problem),
        }
    }

    pub fn overlap(engine: &Path, data: &Path) -> Option<std::io::Error> {
        (engine.starts_with(data) || data.starts_with(engine)).then(|| {
            invalid(format!(
                "{} and {} overlap, so neither can be carried into the other",
                engine.display(),
                data.display()
            ))
        })
    }

    pub fn import_with(
        engine_dir: &Path,
        data_dir: &Path,
        stamp: u128,
        hook: Hook<'_>,
    ) -> Result<Imported, Failure> {
        let (data, data_path) = open_folder(data_dir).map_err(Failure::Untouched)?;
        let engine = open_engine(engine_dir).map_err(Failure::Untouched)?;
        import_in(
            engine.as_ref().map(|(dir, real)| (dir, real.as_path())),
            &data,
            &data_path,
            stamp,
            hook,
        )
    }

    pub fn import_in(
        engine: Option<(&Dir, &Path)>,
        data: &Dir,
        data_path: &Path,
        stamp: u128,
        hook: Hook<'_>,
    ) -> Result<Imported, Failure> {
        let untouched = Failure::Untouched;
        if let Some((_, engine_path)) = engine
            && let Some(problem) = overlap(engine_path, data_path)
        {
            return Err(Failure::Untouched(problem));
        }
        recover(data)?;
        if data.kind(MARKER_FILE).map_err(untouched)?.is_some() {
            return Ok(Imported::AlreadyImported);
        }
        let Some((engine, engine_path)) = engine else {
            return Ok(Imported::NothingToImport);
        };
        let Some(source) = engine
            .child(HOST_PROFILE)
            .and_then(|profile| profile.child(DOCUMENTS_DIR))
            .ok()
        else {
            return Ok(Imported::NothingToImport);
        };
        if source.kind(WEBUI_SESSION).map_err(untouched)? != Some(Kind::File) {
            return Ok(Imported::NothingToImport);
        }
        let names = listing(&source).map_err(untouched)?;
        let staging_name = format!("{STAGING_PREFIX}{stamp}");
        let staging = (|| {
            clear_stale_staging(data)?;
            data.mkdir(&staging_name)?;
            data.child(&staging_name)
        })()
        .map_err(untouched)?;
        let staged = (|| {
            let mut budget = MAX_TOTAL;
            for name in &names {
                copy_bounded(&source, name, &staging, target_name(name), &mut budget)?;
            }
            stamped_session(&staging)?;
            session_loads(&staging)?;
            staging.sync()?;
            let mut digests = std::collections::BTreeMap::new();
            for name in &names {
                let target = target_name(name);
                digests.insert(target.to_owned(), digest_of(&staging, target)?);
            }
            Ok::<std::collections::BTreeMap<String, String>, std::io::Error>(digests)
        })();
        let digests = match staged {
            Ok(digests) => digests,
            Err(problem) => {
                let _ = clear_staging(data, &staging_name, &staging, staged_by_import);
                return Err(Failure::Untouched(problem));
            }
        };
        let targets: Vec<String> = names
            .iter()
            .map(|name| target_name(name).to_owned())
            .collect();
        let mut in_the_way = Vec::new();
        let mut folder_in_the_way = None;
        for name in &targets {
            match data.kind(name).map_err(untouched)? {
                None => continue,
                Some(Kind::Dir) => folder_in_the_way = Some(name.clone()),
                Some(_) => {}
            }
            in_the_way.push(name.clone());
        }
        if let Some(folder) = folder_in_the_way {
            let can_put_back = staging.moves_without_replacing().map_err(untouched)?
                && hook(NO_REPLACE_PROBED).is_ok();
            if !can_put_back {
                let _ = clear_staging(data, &staging_name, &staging, staged_by_import);
                return Err(Failure::Untouched(invalid(format!(
                    "{folder} here is a folder, and this filesystem can't move a folder back without risking replacing what is at its name, so nothing moves"
                ))));
            }
        }
        let backups_made = !in_the_way.is_empty()
            && data
                .kind(crate::adopt::BACKUPS_DIR)
                .map_err(untouched)?
                .is_none();
        let journal = Journal {
            version: 1,
            stamp: stamp as u64,
            staging: staging_name.clone(),
            aside: (!in_the_way.is_empty()).then(|| format!("{KEPT_ASIDE_PREFIX}{stamp}")),
            backups_made,
            targets: targets.clone(),
            in_the_way,
            digests,
        };
        let journaled = (|| {
            let bytes = serde_json::to_vec_pretty(&journal)?;
            let temp = format!("{STAGING_PREFIX}journal");
            quietly(data.remove_file(&temp))?;
            {
                let mut file = data.create(&temp)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
            }
            data.rename(&temp, data, JOURNAL_FILE)?;
            hook(JOURNAL_WRITTEN)?;
            data.sync()
        })();
        if let Err(problem) = journaled {
            let _ = clear_staging(data, &staging_name, &staging, staged_by_import);
            let cleared = hook(JOURNAL_CLEARED)
                .and_then(|()| quietly(data.remove_file(JOURNAL_FILE)))
                .and_then(|()| data.sync());
            return Err(match cleared {
                Ok(()) => Failure::Untouched(problem),
                Err(undo) => Failure::Stranded {
                    problem,
                    undo: format!(
                        "the journal couldn't be cleared, so the next start replays it: {undo}"
                    ),
                },
            });
        }
        let source_path = engine_path.join(HOST_PROFILE).join(DOCUMENTS_DIR);
        if let Err(problem) = apply(data, &staging, &journal, &source_path, hook) {
            if marker_stamp(data) == Some(journal.stamp) {
                return Err(Failure::Stranded {
                    problem,
                    undo: "the marker is in place but not known to be on disk, so the journal stays and the next start finishes the import".into(),
                });
            }
            return match roll_back(data, &journal, Some(staging), hook) {
                Ok(()) => Err(Failure::Untouched(problem)),
                Err(undo) => Err(Failure::Stranded { problem, undo }),
            };
        }
        if let Err(problem) = commit(data, &journal, Some(&staging)) {
            return Err(Failure::Stranded {
                problem,
                undo: "the import is in place but its journal couldn't be cleared, so the next start finishes it".into(),
            });
        }
        Ok(Imported::Done {
            files: targets.len(),
            kept_aside: journal
                .aside
                .map(|aside| data_path.join(crate::adopt::BACKUPS_DIR).join(aside)),
        })
    }

    pub fn recover_in(data_dir: &Path) -> Result<Recovered, Failure> {
        if std::fs::symlink_metadata(data_dir).is_err() {
            return Ok(Recovered::Nothing);
        }
        let (data, _) = open_folder(data_dir).map_err(Failure::Untouched)?;
        recover(&data)
    }
}

#[cfg(unix)]
pub fn import(engine_dir: &Path, data_dir: &Path, stamp: u128) -> Result<Imported, Failure> {
    imp::import_with(engine_dir, data_dir, stamp, &|_| Ok(()))
}

#[cfg(not(unix))]
pub fn import(_: &Path, _: &Path, _: u128) -> Result<Imported, Failure> {
    Ok(Imported::NothingToImport)
}

#[cfg(unix)]
pub fn recover_in(data_dir: &Path) -> Result<Recovered, Failure> {
    imp::recover_in(data_dir)
}

#[cfg(not(unix))]
pub fn recover_in(_: &Path) -> Result<Recovered, Failure> {
    Ok(Recovered::Nothing)
}

pub fn imported(data_dir: &Path) -> bool {
    std::fs::symlink_metadata(data_dir.join(MARKER_FILE))
        .is_ok_and(|meta| meta.file_type().is_file())
}

#[cfg(unix)]
#[derive(Debug)]
pub struct DataFolder {
    dir: at::Dir,
    real: PathBuf,
    identity: (u64, u64),
    engine: Option<(at::Dir, PathBuf)>,
}

#[cfg(not(unix))]
#[derive(Debug)]
pub struct DataFolder {
    path: PathBuf,
}

impl DataFolder {
    #[cfg(unix)]
    pub fn open_at(data_dir: &Path, engine_dir: Option<&Path>) -> Result<DataFolder, String> {
        let refused = |problem: std::io::Error| {
            format!(
                "Ardia didn't start because it couldn't open its data folder {}: {problem}",
                data_dir.display()
            )
        };
        let (dir, real) = imp::open_folder(data_dir).map_err(refused)?;
        let identity = dir.identity().map_err(refused)?;
        let engine = match engine_dir {
            Some(engine_dir) => imp::open_engine(engine_dir).map_err(|problem| {
                format!(
                    "Ardia didn't start because it couldn't open the earlier Linux app's profile {}: {problem}",
                    engine_dir.display()
                )
            })?,
            None => None,
        };
        if let Some((_, engine_real)) = &engine
            && imp::overlap(engine_real, &real).is_some()
        {
            return Err(format!(
                "Ardia didn't start because its data folder {} ({}) and the earlier Linux app's profile {} overlap; point one of them elsewhere",
                data_dir.display(),
                real.display(),
                engine_real.display()
            ));
        }
        Ok(DataFolder {
            dir,
            real,
            identity,
            engine,
        })
    }

    #[cfg(unix)]
    pub fn open(config: &crate::cli::LaunchConfig) -> Result<DataFolder, String> {
        DataFolder::open_at(&config.data_dir, config.kept_engine_dir.as_deref())
    }

    #[cfg(not(unix))]
    pub fn open(config: &crate::cli::LaunchConfig) -> Result<DataFolder, String> {
        Ok(DataFolder {
            path: config.data_dir.clone(),
        })
    }

    #[cfg(unix)]
    pub fn claim(&self) -> std::io::Result<crate::instance::Claim> {
        let file = self.dir.open_lock(crate::instance::LOCK_FILE)?;
        Ok(
            match crate::instance::claim_file(file, self.real.join(crate::instance::LOCK_FILE))? {
                crate::instance::Claim::Ours(lock) => {
                    crate::instance::Claim::Ours(lock.bound_to(self.identity))
                }
                taken => taken,
            },
        )
    }

    #[cfg(not(unix))]
    pub fn claim(&self) -> std::io::Result<crate::instance::Claim> {
        crate::instance::claim(&self.path)
    }

    #[cfg(target_os = "linux")]
    pub fn pinned_path(&self) -> Option<PathBuf> {
        Some(PathBuf::from(format!(
            "/proc/self/fd/{}",
            self.dir.raw_fd()
        )))
    }

    #[cfg(not(target_os = "linux"))]
    pub fn pinned_path(&self) -> Option<PathBuf> {
        None
    }

    #[cfg(unix)]
    pub fn is(&self, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).is_ok_and(|meta| (meta.dev(), meta.ino()) == self.identity)
    }

    #[cfg(not(unix))]
    pub fn is(&self, _: &Path) -> bool {
        true
    }
}

#[cfg(unix)]
fn recover_folder(folder: &DataFolder) -> Result<Recovered, Failure> {
    imp::recover(&folder.dir)
}

#[cfg(not(unix))]
fn recover_folder(_: &DataFolder) -> Result<Recovered, Failure> {
    Ok(Recovered::Nothing)
}

#[cfg(unix)]
fn import_folder(folder: &DataFolder, stamp: u128) -> Result<Imported, Failure> {
    imp::import_in(
        folder
            .engine
            .as_ref()
            .map(|(dir, real)| (dir, real.as_path())),
        &folder.dir,
        &folder.real,
        stamp,
        &|_| Ok(()),
    )
}

#[cfg(not(unix))]
fn import_folder(_: &DataFolder, _: u128) -> Result<Imported, Failure> {
    Ok(Imported::NothingToImport)
}

pub fn import_for_start(
    config: &crate::cli::LaunchConfig,
    folder: &DataFolder,
) -> Result<(), String> {
    let counted = |field: &'static str| {
        if let Some(pending) = crate::adopt::PendingCounts::for_start(&config.data_dir)
            && let Err(problem) = pending.record(field)
        {
            log::warn!("couldn't keep the {field} count: {problem}");
        }
    };
    let stranded = |problem: &Failure| {
        format!(
            "Ardia didn't start because an import of the earlier Linux app's documents into {} stopped halfway: {problem}",
            config.data_dir.display()
        )
    };
    match recover_folder(folder) {
        Ok(Recovered::Nothing) => {}
        Ok(recovered) => {
            log::warn!(
                "finished an interrupted import of the earlier Linux app's documents: {recovered:?}"
            );
            counted(RECOVERIES);
        }
        Err(Failure::Untouched(problem)) => {
            log::warn!("couldn't look for an interrupted import: {problem}");
        }
        Err(problem) => {
            counted(IMPORT_FAILURES);
            return Err(stranded(&problem));
        }
    }
    let Some(engine_dir) = config.kept_engine_dir.as_deref() else {
        return Ok(());
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    let source = documents_of(engine_dir);
    match import_folder(folder, stamp) {
        Ok(Imported::Done { files, kept_aside }) => {
            log::info!(
                "carried {files} documents of the earlier Linux app over from {}{}",
                source.display(),
                kept_aside
                    .map(|aside| format!(", keeping what was here in {}", aside.display()))
                    .unwrap_or_default()
            );
            counted(IMPORTS);
            Ok(())
        }
        Ok(Imported::AlreadyImported | Imported::NothingToImport) => Ok(()),
        Err(Failure::Untouched(problem)) => {
            log::error!(
                "couldn't carry the earlier Linux app's documents over from {}; nothing changed and the next start tries again: {problem}",
                source.display()
            );
            counted(IMPORT_FAILURES);
            Ok(())
        }
        Err(problem) => {
            counted(IMPORT_FAILURES);
            Err(stranded(&problem))
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
