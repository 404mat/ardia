use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::sync_engine::store::durable::Durable;

pub const ADOPTED_FILE: &str = "gpui-adopted.json";
pub const BACKUPS_DIR: &str = "Backups";
pub const BACKUP_PREFIX: &str = "react-native-";
pub const ENGINE_DIR: &str = "Chromium";
pub const ENGINE_LOCK: &str = "Chromium/SingletonLock";
pub const ENGINE_FILES: &[&str] = &["Preferences", "Secure Preferences"];
pub const ENGINE_ROOT_FILES: &[&str] = &["Local State", "Last Version"];
pub const APP_EXECUTABLES: &[&str] = &["Ardia", "ardia", "Netnyahoo"];
pub const ADOPTIONS: &str = "gpui_adoptions";
pub const ADOPTION_FAILURES: &str = "gpui_adoption_failures";
pub const BESIDE_REFUSALS: &str = "gpui_refused_beside_running_app";
pub const MANIFEST_FILE: &str = "session-files.json";
pub const MANIFEST_VERSION: u64 = 2;
pub const TEST_ENGINE_GATE_ENV: &str = "ARDIA_TEST_ENGINE_GATE";
pub const TEST_ENGINE_GATE_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);
pub const TEST_ADOPT_ENV: &str = "ARDIA_TEST_ADOPT";
pub const PARTIAL_PREFIX: &str = ".partial-";
pub const REUSES: &str = "gpui_adoption_reuses";
pub const MAX_SMALL_DOC: u64 = 1024 * 1024;
pub const MAX_ENTRIES: usize = 4096;
pub const MAX_CANDIDATES: usize = 8;
pub const MAX_SCAN: usize = 16384;
pub const MAX_DOCUMENT: u64 = 256 * 1024 * 1024;
pub const MAX_BACKUP: u64 = 1024 * 1024 * 1024;
pub const INCOMPLETE_READS: &str = "gpui_adoption_incomplete_reads";
pub const LIMITS: Limits = Limits {
    document: MAX_DOCUMENT,
    total: MAX_BACKUP,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub document: u64,
    pub total: u64,
}

#[derive(Debug)]
struct Incomplete(String);

impl std::fmt::Display for Incomplete {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Incomplete {}

fn incomplete(message: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, Incomplete(message))
}

fn is_incomplete(problem: &std::io::Error) -> bool {
    problem
        .get_ref()
        .is_some_and(|inner| inner.is::<Incomplete>())
}

struct Budget {
    limits: Limits,
    used: u64,
}

impl Budget {
    fn new(limits: Limits) -> Self {
        Budget { limits, used: 0 }
    }

    fn allowance(&self) -> u64 {
        self.limits
            .document
            .min(self.limits.total.saturating_sub(self.used))
    }

    fn stream(
        &mut self,
        root: &Path,
        relative: &str,
        sink: &mut dyn std::io::Write,
    ) -> std::io::Result<u64> {
        let (file, declared) = open_regular(root, relative)?;
        self.stream_open(file, declared, &root.join(relative), sink)
    }

    fn stream_open(
        &mut self,
        mut file: std::fs::File,
        declared: u64,
        path: &Path,
        sink: &mut dyn std::io::Write,
    ) -> std::io::Result<u64> {
        use std::io::Read;
        let allowance = self.allowance();
        if declared > allowance {
            return Err(incomplete(format!(
                "{} is {declared} bytes, over the {allowance} bytes left for it in the copy",
                path.display()
            )));
        }
        let copied = std::io::copy(&mut (&mut file).take(allowance), sink)?;
        if copied == allowance && file.read(&mut [0u8; 1])? > 0 {
            return Err(incomplete(format!(
                "{} grew past the {allowance} bytes left for it in the copy while it was read",
                path.display()
            )));
        }
        self.used += copied;
        Ok(copied)
    }
}

fn scan(dir: &Path) -> std::io::Result<impl Iterator<Item = std::io::Result<std::fs::DirEntry>>> {
    scan_up_to(dir, MAX_SCAN)
}

fn scan_up_to(
    dir: &Path,
    limit: usize,
) -> std::io::Result<impl Iterator<Item = std::io::Result<std::fs::DirEntry>>> {
    let mut entries = std::fs::read_dir(dir)?;
    let mut seen = 0usize;
    let mut over = false;
    let dir = dir.to_path_buf();
    Ok(std::iter::from_fn(move || {
        if over {
            return None;
        }
        let next = entries.next()?;
        seen += 1;
        if seen > limit {
            over = true;
            return Some(Err(incomplete(format!(
                "{} holds more than {limit} entries",
                dir.display()
            ))));
        }
        Some(next)
    }))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Adoption {
    stamp: u128,
    unreadable: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Adopted {
    pub backup: PathBuf,
    pub files: usize,
    pub reused: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Prepared {
    Scratch,
    Fresh,
    Needed(Adoption),
    AlreadyAdopted,
    OtherAppRunning { pid: u32 },
}

pub fn adopts(scratch: bool, test_hooks: bool, env: &dyn Fn(&str) -> Option<String>) -> bool {
    !scratch || (test_hooks && env(TEST_ADOPT_ENV).as_deref() == Some("1"))
}

pub fn test_engine_gate(test_hooks: bool, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    test_hooks
        .then(|| env(TEST_ENGINE_GATE_ENV))
        .flatten()
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

pub fn wait_for_test_gate(config: &crate::cli::LaunchConfig) {
    let test_hooks = crate::cli::test_hooks_allowed(config.scratch);
    let Some(gate) = test_engine_gate(test_hooks, &|name| std::env::var(name).ok()) else {
        return;
    };
    log::info!("waiting for {} before the engine starts", gate.display());
    let deadline = std::time::Instant::now() + TEST_ENGINE_GATE_LIMIT;
    while std::time::Instant::now() < deadline && !gate.exists() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

pub fn other_app_holding(data_dir: &Path) -> Option<u32> {
    engine_lock_holder(data_dir)
}

pub fn prepare(data_dir: &Path, adopts: bool) -> Prepared {
    if let Some(pid) = engine_lock_holder(data_dir) {
        return Prepared::OtherAppRunning { pid };
    }
    decide(data_dir, adopts)
}

pub fn decide(data_dir: &Path, adopts: bool) -> Prepared {
    if !adopts {
        return Prepared::Scratch;
    }
    if adopted(data_dir) {
        return Prepared::AlreadyAdopted;
    }
    let unreadable = match holds_a_session(data_dir) {
        Ok(false) => return Prepared::Fresh,
        Ok(true) => None,
        Err(problem) => Some(format!(
            "couldn't tell whether {} holds the React Native app's tabs: {problem}",
            data_dir.display()
        )),
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    Prepared::Needed(Adoption { stamp, unreadable })
}

pub fn holds_a_session(data_dir: &Path) -> std::io::Result<bool> {
    holds_a_session_within(data_dir, MAX_SCAN)
}

fn holds_a_session_within(data_dir: &Path, limit: usize) -> std::io::Result<bool> {
    if regular_file(&data_dir.join("session.json"))? {
        return Ok(true);
    }
    let entries = match scan_up_to(data_dir, limit) {
        Ok(entries) => entries,
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(problem) => return Err(problem),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("session-backup-")
            && name.ends_with(".json")
            && entry.file_type()?.is_file()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn adopted(data_dir: &Path) -> bool {
    let Ok(bytes) = read_regular(data_dir, ADOPTED_FILE) else {
        return false;
    };
    let Ok(marker) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let Some(relative) = marker["backup"].as_str().filter(|relative| {
        relative.starts_with(&format!("{BACKUPS_DIR}/"))
            && relative.split('/').count() == 2
            && !relative
                .split('/')
                .any(|part| part == ".." || part == "." || part.is_empty())
    }) else {
        return false;
    };
    let (Some(files), Some(manifest_sha)) =
        (marker["files"].as_u64(), marker["manifestSha256"].as_str())
    else {
        return false;
    };
    let manifest = format!("{relative}/{MANIFEST_FILE}");
    read_regular(data_dir, &manifest)
        .is_ok_and(|bytes| hex(&Sha256::digest(&bytes)) == manifest_sha)
        && backup_listing(&data_dir.join(relative)).is_some_and(|count| count as u64 == files)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn real_dir(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_dir()),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(problem) => Err(problem),
    }
}

fn regular_file(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.file_type().is_file()),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(problem) => Err(problem),
    }
}

fn not_regular(path: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("{} isn't a regular file inside its folder", path.display()),
    )
}

fn open_regular(root: &Path, relative: &str) -> std::io::Result<(std::fs::File, u64)> {
    let parts: Vec<&str> = relative.split('/').collect();
    let mut at = root.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        at.push(part);
        if !real_dir(&at)? {
            return Err(not_regular(&root.join(relative)));
        }
    }
    let path = root.join(relative);
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(&path).map_err(|problem| {
        #[cfg(unix)]
        if problem.raw_os_error() == Some(libc::ELOOP) {
            return not_regular(&path);
        }
        problem
    })?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_regular(&path));
    }
    Ok((file, meta.len()))
}

fn read_regular(root: &Path, relative: &str) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let (file, declared) = open_regular(root, relative)?;
    let mut bytes = Vec::new();
    if declared <= MAX_SMALL_DOC {
        file.take(MAX_SMALL_DOC + 1).read_to_end(&mut bytes)?;
    }
    if declared > MAX_SMALL_DOC || bytes.len() as u64 > MAX_SMALL_DOC {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "{} is over {MAX_SMALL_DOC} bytes",
                root.join(relative).display()
            ),
        ));
    }
    Ok(bytes)
}

fn digest_regular(
    root: &Path,
    relative: &str,
    budget: &mut Budget,
) -> std::io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let size = budget.stream(root, relative, &mut hasher)?;
    Ok((size, hex(&hasher.finalize())))
}

pub fn backup_is_whole(backup: &Path) -> bool {
    backup_listing(backup).is_some()
}

fn backup_listing(backup: &Path) -> Option<usize> {
    manifest_of(backup).map(|(files, _)| files.len())
}

fn manifest_of(backup: &Path) -> Option<(Vec<Listed>, String)> {
    if !real_dir(backup).ok()? {
        return None;
    }
    let bytes = read_regular(backup, MANIFEST_FILE).ok()?;
    let manifest = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    if manifest["version"].as_u64() != Some(MANIFEST_VERSION) {
        return None;
    }
    let entries = manifest["files"].as_array()?;
    if entries.len() > MAX_ENTRIES {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut budget = Budget::new(LIMITS);
    let mut files = Vec::with_capacity(entries.len());
    for file in entries {
        let (Some(path), Some(size), Some(sha)) = (
            file["path"].as_str(),
            file["size"].as_u64(),
            file["sha256"].as_str(),
        ) else {
            return None;
        };
        if path.is_empty()
            || path.starts_with('/')
            || path == MANIFEST_FILE
            || path
                .split('/')
                .any(|part| part == ".." || part == "." || part.is_empty())
            || !seen.insert(path.to_owned())
            || !digest_regular(backup, path, &mut budget)
                .is_ok_and(|(found, hash)| found == size && hash == sha)
        {
            return None;
        }
        files.push(Listed {
            path: path.to_owned(),
            size,
            sha256: sha.to_owned(),
        });
    }
    (!files.is_empty()).then(|| (files, hex(&Sha256::digest(&bytes))))
}

fn kept_document(name: &str) -> bool {
    name != ADOPTED_FILE
        && !name.starts_with('.')
        && (name.ends_with(".json") || name.ends_with(".nns"))
}

fn engine_profiles(engine: &Path) -> std::io::Result<Vec<String>> {
    let mut profiles = Vec::new();
    for entry in scan(engine)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let shown = name.to_string_lossy().into_owned();
        if shown == "Default" || shown.starts_with("Profile ") {
            let Some(name) = name.to_str() else {
                return Err(std::io::Error::other(format!(
                    "an engine profile folder's name isn't UTF-8: {shown}"
                )));
            };
            profiles.push(name.to_owned());
        }
    }
    profiles.sort();
    Ok(profiles)
}

fn kept_sources(data_dir: &Path) -> std::io::Result<Vec<String>> {
    let mut sources = Vec::new();
    for entry in scan(data_dir)? {
        let entry = entry?;
        let file = entry.file_name();
        let Some(file) = file.to_str() else {
            if kept_document(&file.to_string_lossy()) {
                return Err(std::io::Error::other(format!(
                    "a document's name isn't UTF-8: {}",
                    file.to_string_lossy()
                )));
            }
            continue;
        };
        if kept_document(file) && entry.file_type()?.is_file() {
            sources.push(file.to_owned());
        }
    }
    let engine = data_dir.join(ENGINE_DIR);
    if real_dir(&engine)? {
        for file in ENGINE_ROOT_FILES {
            if regular_file(&engine.join(file))? {
                sources.push(format!("{ENGINE_DIR}/{file}"));
            }
        }
        for profile in engine_profiles(&engine)? {
            for file in ENGINE_FILES {
                if regular_file(&engine.join(&profile).join(file))? {
                    sources.push(format!("{ENGINE_DIR}/{profile}/{file}"));
                }
            }
        }
    }
    if sources.len() > MAX_ENTRIES {
        return Err(std::io::Error::other(format!(
            "{} documents to keep, over the {MAX_ENTRIES} a backup holds",
            sources.len()
        )));
    }
    sources.sort();
    Ok(sources)
}

fn source_listing(
    data_dir: &Path,
    sources: &[String],
    limits: Limits,
) -> std::io::Result<Vec<Listed>> {
    let mut budget = Budget::new(limits);
    sources
        .iter()
        .map(|path| {
            digest_regular(data_dir, path, &mut budget).map(|(size, sha256)| Listed {
                path: path.clone(),
                size,
                sha256,
            })
        })
        .collect()
}

fn create_new(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

fn copy_into(
    fs: &dyn Durable,
    data_dir: &Path,
    partial: &Path,
    sources: &[String],
    limits: Limits,
) -> std::io::Result<(Vec<Listed>, String)> {
    let mut folders = std::collections::BTreeSet::new();
    let mut budget = Budget::new(limits);
    for path in sources {
        let to = partial.join(path);
        if let Some(parent) = to.parent()
            && parent != partial
        {
            std::fs::create_dir_all(parent)?;
            folders.insert(parent.to_path_buf());
        }
        let mut copy = create_new(&to)?;
        budget.stream(data_dir, path, &mut copy)?;
        drop(copy);
        fs.fsync(&to)?;
    }
    for folder in folders.iter().rev() {
        fs.fsync_dir(folder)?;
    }
    let listed = source_listing(partial, sources, limits)?;
    let entries: Vec<serde_json::Value> = listed
        .iter()
        .map(|file| serde_json::json!({ "path": file.path, "size": file.size, "sha256": file.sha256 }))
        .collect();
    let manifest = serde_json::to_vec_pretty(
        &serde_json::json!({ "version": MANIFEST_VERSION, "files": entries }),
    )?;
    if manifest.len() as u64 > MAX_SMALL_DOC || listed.len() > MAX_ENTRIES {
        return Err(std::io::Error::other(format!(
            "the backup's manifest would be {} bytes for {} files, over what a start reads back",
            manifest.len(),
            listed.len()
        )));
    }
    let manifest_sha = hex(&Sha256::digest(&manifest));
    {
        use std::io::Write;
        let mut file = create_new(&partial.join(MANIFEST_FILE))?;
        file.write_all(&manifest)?;
    }
    fs.fsync(&partial.join(MANIFEST_FILE))?;
    fs.fsync_dir(partial)?;
    Ok((listed, manifest_sha))
}

fn backups_folder(data_dir: &Path) -> std::io::Result<PathBuf> {
    let backups = data_dir.join(BACKUPS_DIR);
    match std::fs::symlink_metadata(&backups) {
        Ok(meta) if meta.file_type().is_dir() => Ok(backups),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "{} isn't a folder of its own (a link or a file), so no backup goes there",
                backups.display()
            ),
        )),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(&backups)?;
            Ok(backups)
        }
        Err(problem) => Err(problem),
    }
}

fn interrupted(name: &str) -> Option<&str> {
    let kept = name.strip_prefix(PARTIAL_PREFIX).unwrap_or(name);
    kept.starts_with(BACKUP_PREFIX).then_some(kept)
}

fn reusable(backups: &Path, now: &[Listed]) -> std::io::Result<Option<(PathBuf, String, String)>> {
    let mut candidates = Vec::new();
    for entry in scan(backups)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        if let Some(kept) = name.to_str().and_then(interrupted) {
            candidates.push((entry.path(), kept.to_owned()));
        }
    }
    candidates.sort_by(|a, b| b.1.cmp(&a.1));
    for (path, kept) in candidates.into_iter().take(MAX_CANDIDATES) {
        if let Some((files, manifest_sha)) = manifest_of(&path)
            && files == now
        {
            return Ok(Some((path, kept, manifest_sha)));
        }
    }
    Ok(None)
}

fn clear_partials(backups: &Path) -> std::io::Result<()> {
    for entry in scan(backups)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(PARTIAL_PREFIX)
        {
            if entry.file_type()?.is_dir() {
                std::fs::remove_dir_all(entry.path())?;
            } else {
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

fn write_marker(
    fs: &dyn Durable,
    data_dir: &Path,
    marker: &serde_json::Value,
) -> std::io::Result<()> {
    use std::io::Write;
    let staging = data_dir.join(format!(".{ADOPTED_FILE}.partial"));
    match std::fs::symlink_metadata(&staging) {
        Ok(meta) if meta.file_type().is_dir() => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{} is a folder", staging.display()),
            ));
        }
        Ok(_) => std::fs::remove_file(&staging)?,
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => {}
        Err(problem) => return Err(problem),
    }
    {
        let mut file = create_new(&staging)?;
        file.write_all(&serde_json::to_vec_pretty(marker)?)?;
    }
    fs.fsync(&staging)?;
    std::fs::rename(&staging, data_dir.join(ADOPTED_FILE))?;
    fs.fsync_dir(data_dir)
}

impl Adoption {
    pub fn at(stamp: u128) -> Self {
        Adoption {
            stamp,
            unreadable: None,
        }
    }

    pub fn take(self, fs: &dyn Durable, data_dir: &Path) -> std::io::Result<Adopted> {
        self.take_within(fs, data_dir, LIMITS)
    }

    pub fn take_within(
        self,
        fs: &dyn Durable,
        data_dir: &Path,
        limits: Limits,
    ) -> std::io::Result<Adopted> {
        let taken = self.keep_copy(fs, data_dir, limits);
        if taken.as_ref().is_err_and(is_incomplete) {
            ardia_telemetry::counts::add(INCOMPLETE_READS, 1);
        }
        taken
    }

    fn keep_copy(
        self,
        fs: &dyn Durable,
        data_dir: &Path,
        limits: Limits,
    ) -> std::io::Result<Adopted> {
        if let Some(problem) = self.unreadable {
            return Err(incomplete(problem));
        }
        let sources = kept_sources(data_dir)?;
        let now = source_listing(data_dir, &sources, limits)?;
        let backups = backups_folder(data_dir)?;
        let (from, name, manifest_sha, reused) = match reusable(&backups, &now)? {
            Some((from, name, manifest_sha)) => (from, name, manifest_sha, true),
            None => {
                clear_partials(&backups)?;
                let name = (0..)
                    .map(|n: u32| match n {
                        0 => format!("{BACKUP_PREFIX}{}", self.stamp),
                        n => format!("{BACKUP_PREFIX}{}-{n}", self.stamp),
                    })
                    .find(|name| {
                        std::fs::symlink_metadata(backups.join(name)).is_err()
                            && std::fs::symlink_metadata(
                                backups.join(format!("{PARTIAL_PREFIX}{name}")),
                            )
                            .is_err()
                    })
                    .unwrap_or_else(|| format!("{BACKUP_PREFIX}{}", self.stamp));
                let partial = backups.join(format!("{PARTIAL_PREFIX}{name}"));
                std::fs::create_dir(&partial)?;
                match copy_into(fs, data_dir, &partial, &sources, limits) {
                    Ok((_, manifest_sha)) => (partial, name, manifest_sha, false),
                    Err(problem) => {
                        let _ = std::fs::remove_dir_all(&partial);
                        return Err(problem);
                    }
                }
            }
        };
        let kept = backups.join(&name);
        if from != kept {
            std::fs::rename(&from, &kept)?;
            fs.fsync_dir(&backups)?;
        }
        clear_partials(&backups)?;
        write_marker(
            fs,
            data_dir,
            &serde_json::json!({
                "version": 1,
                "adoptedAt": self.stamp as u64,
                "backup": format!("{BACKUPS_DIR}/{name}"),
                "files": now.len(),
                "manifestSha256": manifest_sha,
                "app": crate::cli::app_version(),
            }),
        )?;
        Ok(Adopted {
            backup: kept,
            files: now.len(),
            reused,
        })
    }
}

pub fn holds_engine_lock(data_dir: &Path, acquired: &Path) -> Result<(), String> {
    let expected = data_dir.join(ENGINE_DIR);
    if !crate::cli::same_folder(&expected, acquired) {
        return Err(format!(
            "the engine took {} but this app opens {}",
            acquired.display(),
            expected.display()
        ));
    }
    let lock = data_dir.join(ENGINE_LOCK);
    let target = std::fs::read_link(&lock)
        .map_err(|problem| format!("{} isn't the engine's lock: {problem}", lock.display()))?;
    let Some((host, pid)) = target.to_str().and_then(lock_owner) else {
        return Err(format!("{} names {}", lock.display(), target.display()));
    };
    match this_host() {
        Some(here) if here == host && pid == std::process::id() => Ok(()),
        _ => Err(format!(
            "{} names {host}-{pid}, not this process ({})",
            lock.display(),
            std::process::id()
        )),
    }
}

pub fn lock_owner(target: &str) -> Option<(String, u32)> {
    let (host, pid) = target.rsplit_once('-')?;
    let pid = pid.parse::<u32>().ok().filter(|pid| *pid > 0)?;
    (!host.is_empty()).then(|| (host.to_owned(), pid))
}

pub fn is_app_executable(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| APP_EXECUTABLES.contains(&name))
}

#[cfg(target_os = "macos")]
fn executable_of(pid: u32) -> Option<PathBuf> {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let written = unsafe {
        libc::proc_pidpath(
            pid as libc::c_int,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        )
    };
    if written <= 0 {
        return None;
    }
    buffer.truncate(written as usize);
    String::from_utf8(buffer).ok().map(PathBuf::from)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn executable_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(unix)]
fn holder(data_dir: &Path) -> Option<u32> {
    let target = std::fs::read_link(data_dir.join(ENGINE_LOCK)).ok()?;
    let (host, pid) = lock_owner(target.to_str()?)?;
    if host != this_host()? || pid == std::process::id() {
        return None;
    }
    executable_of(pid)
        .filter(|path| is_app_executable(path))
        .map(|_| pid)
}

#[cfg(unix)]
fn engine_lock_holder(data_dir: &Path) -> Option<u32> {
    holder(data_dir)
}

#[cfg(not(unix))]
fn engine_lock_holder(_: &Path) -> Option<u32> {
    None
}

#[cfg(not(unix))]
fn this_host() -> Option<String> {
    None
}

#[cfg(unix)]
fn this_host() -> Option<String> {
    let mut buffer = [0u8; 256];
    let made = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
    if made != 0 {
        return None;
    }
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    std::str::from_utf8(&buffer[..end]).ok().map(str::to_owned)
}

pub const RUNNING_TITLE: &str = "Ardia is already open";
pub const RUNNING_DETAIL: &str =
    "Another copy of Ardia is using your tabs and profiles. Quit it, then open Ardia again.";
pub const BACKUP_TITLE: &str = "Ardia couldn't start";
pub const BACKUP_DETAIL: &str = "Before its first start, the new Ardia keeps a copy of your tabs and settings, and that copy couldn't be saved. Nothing was changed. Check that your disk has free space, then open Ardia again.";

pub fn refuse_beside(pid: u32, background: bool) -> i32 {
    log::error!("another app (pid {pid}) holds this data folder's engine; not starting beside it");
    ardia_telemetry::counts::add(BESIDE_REFUSALS, 1);
    if !background {
        alert(RUNNING_TITLE, RUNNING_DETAIL);
    }
    3
}

pub const ENGINE_TITLE: &str = "Ardia couldn't start";
pub const ENGINE_DETAIL: &str = "Its browser engine is missing or doesn't match this version of Ardia. Nothing was changed. Download Ardia again from ardia.dev and install it over this copy.";
pub const ENGINE_REFUSALS: &str = "gpui_refused_without_engine";

pub fn refuse_without_engine(problem: &str, background: bool) -> i32 {
    log::error!("not starting on this data folder without its engine: {problem}");
    ardia_telemetry::counts::add(ENGINE_REFUSALS, 1);
    if !background {
        alert(ENGINE_TITLE, ENGINE_DETAIL);
    }
    5
}

pub const FOREIGN_REFUSALS: &str = "gpui_refused_foreign_profile";

pub fn refuse_foreign_profile(problem: &str, background: bool) -> i32 {
    log::error!("the engine took a profile this app didn't ask for, so not starting: {problem}");
    ardia_telemetry::counts::add(FOREIGN_REFUSALS, 1);
    if !background {
        alert(
            BACKUP_TITLE,
            "Ardia's engine opened a different profile folder than Ardia's own, so Ardia stopped before using it. Nothing was changed. Quit any other copy of Ardia, then open Ardia again.",
        );
    }
    6
}

pub fn refuse_without_backup(problem: &str, background: bool) -> i32 {
    log::error!("couldn't keep a copy of the React Native documents, so not starting: {problem}");
    ardia_telemetry::counts::add(ADOPTION_FAILURES, 1);
    if !background {
        alert(BACKUP_TITLE, BACKUP_DETAIL);
    }
    4
}

#[cfg(target_os = "macos")]
fn alert(title: &str, detail: &str) {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    unsafe {
        let _: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let alert: Option<Retained<AnyObject>> = msg_send![class!(NSAlert), new];
        let Some(alert) = alert else { return };
        let title = NSString::from_str(title);
        let detail = NSString::from_str(detail);
        let ok = NSString::from_str("OK");
        let _: () = msg_send![&*alert, setMessageText: &*title];
        let _: () = msg_send![&*alert, setInformativeText: &*detail];
        let _: Option<Retained<AnyObject>> = msg_send![&*alert, addButtonWithTitle: &*ok];
        let _: isize = msg_send![&*alert, runModal];
    }
}

#[cfg(not(target_os = "macos"))]
fn alert(_: &str, _: &str) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_engine::store::durable::RealFs;

    fn folder_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        dir
    }

    fn adopt_now(dir: &Path) -> Result<Adopted, String> {
        match prepare(dir, true) {
            Prepared::Needed(adoption) => adoption
                .take(&RealFs, dir)
                .map_err(|problem| problem.to_string()),
            other => Err(format!("{other:?}")),
        }
    }

    fn react_native_folder() -> tempfile::TempDir {
        folder_with(&[
            ("session.json", "{\"version\":11}"),
            ("sync-state.nns", "state"),
            ("plugins.json", "{}"),
            ("Chromium/Local State", "{\"profile\":{}}"),
            ("Chromium/Default/Preferences", "{\"a\":1}"),
            ("Chromium/Default/Secure Preferences", "{\"protection\":{}}"),
            ("Chromium/Default/Cookies", "sqlite"),
            ("Chromium/Profile p-1/Preferences", "{\"b\":2}"),
            ("ardia.lock", ""),
        ])
    }

    #[test]
    fn a_react_native_folder_is_copied_once_with_the_engine_preferences() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, files, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        assert_eq!(files, 7);
        assert_eq!(
            std::fs::read_to_string(backup.join("session.json")).unwrap(),
            "{\"version\":11}"
        );
        assert!(backup.join("sync-state.nns").is_file());
        assert!(backup.join("Chromium/Local State").is_file());
        assert!(backup.join("Chromium/Default/Secure Preferences").is_file());
        assert!(backup.join("Chromium/Profile p-1/Preferences").is_file());
        assert!(!backup.join("Chromium/Default/Cookies").exists());
        assert!(!backup.join("ardia.lock").exists());
        let marker: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join(ADOPTED_FILE)).unwrap()).unwrap();
        assert_eq!(dir.path().join(marker["backup"].as_str().unwrap()), backup);
        let _ = std::fs::remove_file(dir.path().join(ENGINE_LOCK));
        assert_eq!(prepare(dir.path(), true), Prepared::AlreadyAdopted);
        let kept = std::fs::read_dir(dir.path().join(BACKUPS_DIR))
            .unwrap()
            .count();
        assert_eq!(kept, 1);
    }

    #[test]
    fn a_marker_whose_backup_is_gone_is_not_trusted() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        std::fs::remove_dir_all(&backup).unwrap();
        let _ = std::fs::remove_file(dir.path().join(ENGINE_LOCK));
        assert!(!adopted(dir.path()));
        assert!(adopt_now(dir.path()).is_ok());
    }

    #[test]
    fn a_marker_pointing_outside_the_backups_is_not_trusted() {
        let dir = folder_with(&[
            ("session.json", "{}"),
            (ADOPTED_FILE, "{\"backup\":\"../elsewhere\"}"),
        ]);
        assert!(!adopted(dir.path()));
    }

    #[test]
    fn the_react_native_files_are_left_as_they_were() {
        let dir = react_native_folder();
        adopt_now(dir.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("session.json")).unwrap(),
            "{\"version\":11}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Chromium/Default/Preferences")).unwrap(),
            "{\"a\":1}"
        );
    }

    #[test]
    fn a_folder_with_only_session_backups_is_adopted() {
        let dir = folder_with(&[("session-backup-2.json", "{}"), ("plugins.json", "{}")]);
        assert!(matches!(
            adopt_now(dir.path()),
            Ok(Adopted { files: 2, .. })
        ));
    }

    #[test]
    fn a_backup_that_cant_be_written_stops_the_start_and_writes_no_marker() {
        let dir = folder_with(&[
            ("session.json", "{}"),
            (BACKUPS_DIR, "a file, not a folder"),
        ]);
        assert!(adopt_now(dir.path()).is_err());
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        assert!(!adopted(dir.path()));
    }

    #[test]
    fn a_partial_backup_from_a_killed_start_is_replaced() {
        let dir = react_native_folder();
        let leftover = dir.path().join(BACKUPS_DIR).join(".partial-react-native-7");
        let older = dir.path().join(BACKUPS_DIR).join(".partial-react-native-3");
        for half in [&leftover, &older] {
            std::fs::create_dir_all(half).unwrap();
            std::fs::write(half.join("session.json"), "half").unwrap();
        }
        let adopted = Adoption::at(7).take(&RealFs, dir.path()).unwrap();
        assert!(!adopted.reused);
        assert!(!older.exists() && !leftover.exists());
        assert_eq!(
            std::fs::read_to_string(adopted.backup.join("session.json")).unwrap(),
            "{\"version\":11}"
        );
        assert!(super::adopted(dir.path()));
    }

    #[test]
    fn an_interrupted_backup_that_still_matches_the_documents_is_kept_not_copied_again() {
        let dir = react_native_folder();
        let first = Adoption::at(5).take(&RealFs, dir.path()).unwrap();
        std::fs::remove_file(dir.path().join(ADOPTED_FILE)).unwrap();
        let partial = dir
            .path()
            .join(BACKUPS_DIR)
            .join(format!("{PARTIAL_PREFIX}react-native-5"));
        std::fs::rename(&first.backup, &partial).unwrap();
        let inode = |path: &Path| {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(path.join("session.json")).unwrap().ino()
        };
        let before = inode(&partial);
        let again = Adoption::at(9).take(&RealFs, dir.path()).unwrap();
        assert!(again.reused, "the killed start's whole copy is kept");
        assert_eq!(again.backup, first.backup);
        assert_eq!(inode(&again.backup), before, "renamed, not copied");
        assert!(super::adopted(dir.path()));
        std::fs::remove_file(dir.path().join(ADOPTED_FILE)).unwrap();
        let kept = Adoption::at(11).take(&RealFs, dir.path()).unwrap();
        assert!(
            kept.reused,
            "a finished backup without its marker is kept too"
        );
        assert_eq!(kept.backup, first.backup);
    }

    #[test]
    fn an_interrupted_backup_that_no_longer_matches_is_replaced() {
        let dir = react_native_folder();
        let first = Adoption::at(5).take(&RealFs, dir.path()).unwrap();
        std::fs::remove_file(dir.path().join(ADOPTED_FILE)).unwrap();
        std::fs::write(dir.path().join("session.json"), "{\"version\":12}").unwrap();
        let again = Adoption::at(9).take(&RealFs, dir.path()).unwrap();
        assert!(!again.reused);
        assert_ne!(again.backup, first.backup);
        assert_eq!(
            std::fs::read_to_string(again.backup.join("session.json")).unwrap(),
            "{\"version\":12}"
        );
    }

    #[test]
    fn scratch_and_fresh_folders_get_no_copy() {
        let scratch = folder_with(&[("session.json", "{}")]);
        assert_eq!(prepare(scratch.path(), false), Prepared::Scratch);
        assert!(!scratch.path().join(ADOPTED_FILE).exists());
        let fresh = folder_with(&[]);
        assert_eq!(prepare(fresh.path(), true), Prepared::Fresh);
        assert!(!fresh.path().join(BACKUPS_DIR).exists());
    }

    #[test]
    fn the_engine_lock_names_its_host_and_pid() {
        assert_eq!(
            lock_owner("studio.local-4242"),
            Some(("studio.local".into(), 4242))
        );
        assert_eq!(lock_owner("host-0"), None);
        assert_eq!(lock_owner("-12"), None);
        assert_eq!(lock_owner("nohyphen"), None);
    }

    #[test]
    fn only_ardia_executables_hold_the_lock() {
        assert!(is_app_executable(Path::new(
            "/Applications/Ardia.app/Contents/MacOS/Ardia"
        )));
        assert!(is_app_executable(Path::new(
            "/tmp/x/Ardia.app/Contents/MacOS/ardia"
        )));
        assert!(!is_app_executable(Path::new("/bin/sleep")));
        assert!(!is_app_executable(Path::new("/bin/zsh")));
    }

    #[test]
    fn a_start_writes_nothing_into_the_engine_folder() {
        let fresh = folder_with(&[]);
        assert_eq!(prepare(fresh.path(), true), Prepared::Fresh);
        assert!(!fresh.path().join(ENGINE_DIR).exists());
        let kept = react_native_folder();
        adopt_now(kept.path()).unwrap();
        assert!(std::fs::symlink_metadata(kept.path().join(ENGINE_LOCK)).is_err());
        let names: Vec<String> = std::fs::read_dir(kept.path().join(ENGINE_DIR))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        let mut names = names;
        names.sort();
        assert_eq!(names, ["Default", "Local State", "Profile p-1"]);
    }

    #[test]
    fn a_marker_must_match_its_manifest_and_file_count() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, files, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        assert!(adopted(dir.path()));
        let marker_path = dir.path().join(ADOPTED_FILE);
        let marker: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&marker_path).unwrap()).unwrap();
        let mut fewer = marker.clone();
        fewer["files"] = serde_json::json!(files - 1);
        std::fs::write(&marker_path, serde_json::to_vec(&fewer).unwrap()).unwrap();
        assert!(
            !adopted(dir.path()),
            "a marker counting other files than the manifest"
        );
        std::fs::write(&marker_path, serde_json::to_vec(&marker).unwrap()).unwrap();
        assert!(adopted(dir.path()));
        let manifest = backup.join(MANIFEST_FILE);
        let mut listed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        let first = listed["files"][0].clone();
        listed["files"].as_array_mut().unwrap().pop();
        listed["files"].as_array_mut().unwrap().push(first);
        std::fs::write(&manifest, serde_json::to_vec(&listed).unwrap()).unwrap();
        assert!(
            !backup_is_whole(&backup),
            "a manifest listing one file twice"
        );
        assert!(
            !adopted(dir.path()),
            "a manifest that isn't the one the marker hashed"
        );
        let mut no_manifest = marker;
        no_manifest
            .as_object_mut()
            .unwrap()
            .remove("manifestSha256");
        std::fs::write(&marker_path, serde_json::to_vec(&no_manifest).unwrap()).unwrap();
        assert!(!adopted(dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_engine_folder_stops_the_backup() {
        use std::os::unix::fs::PermissionsExt;
        let dir = react_native_folder();
        let engine = dir.path().join(ENGINE_DIR);
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o000)).unwrap();
        let taken = adopt_now(dir.path());
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(taken.is_err(), "{taken:?}");
        assert!(!dir.path().join(ADOPTED_FILE).exists());
    }

    #[test]
    fn the_engine_gate_is_only_for_scratch_instances() {
        let named = |name: &str| (name == TEST_ENGINE_GATE_ENV).then(|| "/tmp/gate".to_owned());
        assert_eq!(
            test_engine_gate(true, &named),
            Some(PathBuf::from("/tmp/gate"))
        );
        assert_eq!(test_engine_gate(false, &named), None);
        assert_eq!(test_engine_gate(true, &|_| None), None);
        assert_eq!(test_engine_gate(true, &|_| Some(String::new())), None);
    }

    #[test]
    fn a_backup_missing_a_file_or_with_a_changed_one_is_not_trusted() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        assert!(backup_is_whole(&backup));
        std::fs::remove_file(backup.join("session.json")).unwrap();
        assert!(!adopted(dir.path()));
        assert!(adopt_now(dir.path()).is_ok());
        let Some(newest) = std::fs::read_dir(dir.path().join(BACKUPS_DIR))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| backup_is_whole(path))
            .max()
        else {
            panic!("no whole backup");
        };
        std::fs::write(newest.join("Chromium/Default/Preferences"), "{\"a\":2}").unwrap();
        assert!(!backup_is_whole(&newest));
        std::fs::write(newest.join("Chromium/Default/Preferences"), "{\"a\":1}").unwrap();
        assert!(backup_is_whole(&newest));
        std::fs::write(newest.join(MANIFEST_FILE), "{\"version\":2,\"files\":[{\"path\":\"../session.json\",\"size\":1,\"sha256\":\"x\"}]}").unwrap();
        assert!(!backup_is_whole(&newest));
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_held_by_a_process_that_isnt_ardia_is_stale() {
        let dir = folder_with(&[("session.json", "{}")]);
        std::fs::create_dir_all(dir.path().join(ENGINE_DIR)).unwrap();
        let host = this_host().unwrap();
        let mut other = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        std::os::unix::fs::symlink(
            format!("{host}-{}", other.id()),
            dir.path().join(ENGINE_LOCK),
        )
        .unwrap();
        assert!(adopt_now(dir.path()).is_ok());
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_live_ardia_process_holding_the_lock_stops_the_start() {
        let dir = folder_with(&[("session.json", "{}")]);
        std::fs::create_dir_all(dir.path().join(ENGINE_DIR)).unwrap();
        let fake = tempfile::tempdir().unwrap();
        let executable = fake.path().join("Ardia");
        std::fs::copy("/bin/sleep", &executable).unwrap();
        let mut other = std::process::Command::new(&executable)
            .arg("30")
            .spawn()
            .unwrap();
        let host = this_host().unwrap();
        std::os::unix::fs::symlink(
            format!("{host}-{}", other.id()),
            dir.path().join(ENGINE_LOCK),
        )
        .unwrap();
        assert_eq!(
            prepare(dir.path(), true),
            Prepared::OtherAppRunning { pid: other.id() }
        );
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        assert!(!dir.path().join(BACKUPS_DIR).exists());
        other.kill().unwrap();
        other.wait().unwrap();
        assert!(adopt_now(dir.path()).is_ok());
    }

    #[test]
    fn deciding_writes_nothing_until_the_folder_is_owned() {
        let dir = react_native_folder();
        let before: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        let Prepared::Needed(adoption) = prepare(dir.path(), true) else {
            panic!("no adoption needed");
        };
        let after: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(
            before.len(),
            after.len(),
            "no Backups, no marker before ownership"
        );
        assert!(!dir.path().join(BACKUPS_DIR).exists());
        let taken = adoption.take(&RealFs, dir.path()).unwrap();
        assert!(!taken.reused);
        assert!(adopted(dir.path()));
        assert_eq!(prepare(dir.path(), true), Prepared::AlreadyAdopted);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_backups_folder_is_refused_before_anything_is_cleaned_or_written() {
        let dir = react_native_folder();
        let elsewhere = tempfile::tempdir().unwrap();
        let precious = elsewhere.path().join(".partial-react-native-1");
        std::fs::create_dir_all(&precious).unwrap();
        std::fs::write(precious.join("keep.txt"), "mine").unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), dir.path().join(BACKUPS_DIR)).unwrap();
        let taken = adopt_now(dir.path());
        assert!(taken.is_err(), "{taken:?}");
        assert!(
            precious.join("keep.txt").exists(),
            "nothing behind the link was cleaned"
        );
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 1);
        assert!(!dir.path().join(ADOPTED_FILE).exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_marker_is_staged_in_a_file_of_its_own_not_through_a_planted_link() {
        let dir = react_native_folder();
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("target");
        std::fs::write(&target, "untouched").unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join(format!(".{ADOPTED_FILE}.partial")))
            .unwrap();
        adopt_now(dir.path()).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "untouched");
        assert!(adopted(dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_in_a_backup_fails_its_check_instead_of_blocking_it() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        let fifo = backup.join("session.json");
        std::fs::remove_file(&fifo).unwrap();
        let path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let (sender, answer) = std::sync::mpsc::channel();
        let checked = backup;
        std::thread::spawn(move || {
            let _ = sender.send(backup_is_whole(&checked));
        });
        let whole = answer
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the check blocked on a FIFO");
        assert!(!whole);
    }

    #[test]
    fn scratch_instances_adopt_only_when_a_test_asks() {
        let asked = |name: &str| (name == TEST_ADOPT_ENV).then(|| "1".to_owned());
        assert!(adopts(false, false, &|_| None));
        assert!(!adopts(true, true, &|_| None));
        assert!(adopts(true, true, &asked));
        assert!(
            !adopts(true, false, &asked),
            "a release copy never honours it"
        );
        assert!(!adopts(true, true, &|name| (name == TEST_ADOPT_ENV)
            .then(|| "0".to_owned())));
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_file_swapped_for_a_link_is_not_trusted() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        let preferences = backup.join("Chromium/Default/Preferences");
        let elsewhere = tempfile::tempdir().unwrap();
        let outside = elsewhere.path().join("Preferences");
        std::fs::copy(&preferences, &outside).unwrap();
        std::fs::remove_file(&preferences).unwrap();
        std::os::unix::fs::symlink(&outside, &preferences).unwrap();
        assert!(
            !backup_is_whole(&backup),
            "a linked file with the same bytes"
        );
        assert!(!adopted(dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_folder_swapped_for_a_link_is_not_trusted() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        let elsewhere = tempfile::tempdir().unwrap();
        let moved = elsewhere.path().join("copy");
        std::fs::rename(&backup, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &backup).unwrap();
        assert!(!adopted(dir.path()), "the whole backup behind a link");
        std::fs::remove_file(&backup).unwrap();
        std::fs::create_dir(&backup).unwrap();
        std::fs::rename(moved.join(MANIFEST_FILE), backup.join(MANIFEST_FILE)).unwrap();
        std::os::unix::fs::symlink(moved.join("Chromium"), backup.join("Chromium")).unwrap();
        for name in ["session.json", "sync-state.nns", "plugins.json"] {
            std::fs::rename(moved.join(name), backup.join(name)).unwrap();
        }
        assert!(
            !backup_is_whole(&backup),
            "a folder inside the backup behind a link"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_engine_file_is_not_copied_through_its_link() {
        let dir = react_native_folder();
        let elsewhere = tempfile::tempdir().unwrap();
        let outside = elsewhere.path().join("secret");
        std::fs::write(&outside, "not the profile's").unwrap();
        let preferences = dir.path().join("Chromium/Profile p-1/Preferences");
        std::fs::remove_file(&preferences).unwrap();
        std::os::unix::fs::symlink(&outside, &preferences).unwrap();
        let Ok(Adopted { backup, files, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        assert_eq!(files, 6);
        assert!(!backup.join("Chromium/Profile p-1/Preferences").exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_engine_file_whose_metadata_cant_be_read_stops_the_backup() {
        use std::os::unix::fs::PermissionsExt;
        let dir = react_native_folder();
        let profile = dir.path().join("Chromium/Default");
        std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o000)).unwrap();
        let taken = adopt_now(dir.path());
        std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            taken.is_err(),
            "an unreadable profile isn't an empty one: {taken:?}"
        );
        assert!(!dir.path().join(ADOPTED_FILE).exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_engine_lock_must_be_this_processs_in_the_folder_this_app_opens() {
        let dir = folder_with(&[("session.json", "{}")]);
        let engine = dir.path().join(ENGINE_DIR);
        std::fs::create_dir_all(&engine).unwrap();
        assert!(
            holds_engine_lock(dir.path(), &engine).is_err(),
            "no lock yet"
        );
        let host = this_host().unwrap();
        std::os::unix::fs::symlink(
            format!("{host}-{}", std::process::id()),
            dir.path().join(ENGINE_LOCK),
        )
        .unwrap();
        assert_eq!(holds_engine_lock(dir.path(), &engine), Ok(()));
        let elsewhere = tempfile::tempdir().unwrap();
        let other = holds_engine_lock(dir.path(), elsewhere.path());
        assert!(
            other
                .as_ref()
                .is_err_and(|why| why.contains("the engine took")),
            "a lock of ours, but Chromium took another folder: {other:?}"
        );
        std::fs::remove_file(dir.path().join(ENGINE_LOCK)).unwrap();
        std::os::unix::fs::symlink(format!("{host}-1"), dir.path().join(ENGINE_LOCK)).unwrap();
        assert!(
            holds_engine_lock(dir.path(), &engine).is_err(),
            "another pid's lock"
        );
    }

    #[test]
    fn a_session_made_after_the_early_check_is_still_adopted() {
        let dir = folder_with(&[("plugins.json", "{}")]);
        assert_eq!(other_app_holding(dir.path()), None);
        assert_eq!(
            decide(dir.path(), true),
            Prepared::Fresh,
            "no session at the early check"
        );
        std::fs::write(dir.path().join("session.json"), "{\"version\":11}").unwrap();
        assert!(
            matches!(decide(dir.path(), true), Prepared::Needed(_)),
            "deciding again at acquisition sees the session the React Native app made meanwhile"
        );
    }

    #[test]
    fn oversized_or_overlong_backups_are_bounded() {
        let dir = react_native_folder();
        let Ok(Adopted { backup, .. }) = adopt_now(dir.path()) else {
            panic!("not adopted");
        };
        let manifest = backup.join(MANIFEST_FILE);
        let mut listed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        let first = listed["files"][0].clone();
        let many: Vec<serde_json::Value> = (0..=MAX_ENTRIES).map(|_| first.clone()).collect();
        listed["files"] = serde_json::Value::Array(many);
        std::fs::write(&manifest, serde_json::to_vec(&listed).unwrap()).unwrap();
        assert!(
            !backup_is_whole(&backup),
            "more entries than a backup holds"
        );
        let big = vec![b' '; (MAX_SMALL_DOC + 10) as usize];
        std::fs::write(&manifest, big).unwrap();
        assert!(
            !backup_is_whole(&backup),
            "a manifest over the size cap isn't read whole"
        );
        let (size, _) =
            digest_regular(dir.path(), "session.json", &mut Budget::new(LIMITS)).unwrap();
        assert_eq!(size, "{\"version\":11}".len() as u64);
    }

    #[test]
    fn only_the_newest_few_interrupted_backups_are_looked_at() {
        let dir = react_native_folder();
        let backups = dir.path().join(BACKUPS_DIR);
        std::fs::create_dir_all(&backups).unwrap();
        for n in 0..(MAX_CANDIDATES + 5) {
            std::fs::create_dir_all(backups.join(format!("{PARTIAL_PREFIX}react-native-{n:04}")))
                .unwrap();
        }
        let sources = kept_sources(dir.path()).unwrap();
        let now = source_listing(dir.path(), &sources, LIMITS).unwrap();
        assert_eq!(reusable(&backups, &now).unwrap(), None);
    }

    #[test]
    fn a_scan_stops_at_its_limit_with_an_error() {
        let dir = folder_with(&[
            ("a.json", "{}"),
            ("b.json", "{}"),
            ("c.json", "{}"),
            ("d.json", "{}"),
        ]);
        let seen: Vec<std::io::Result<std::fs::DirEntry>> =
            scan_up_to(dir.path(), 3).unwrap().collect();
        assert_eq!(seen.len(), 4, "three entries, then one error, then nothing");
        assert!(seen[3].is_err());
        assert_eq!(scan_up_to(dir.path(), 10).unwrap().count(), 4);
    }

    #[test]
    fn a_manifest_a_start_couldnt_read_back_is_never_published() {
        let dir = folder_with(&[("session.json", "{}")]);
        let long = "x".repeat(200);
        for n in 0..4000 {
            std::fs::write(dir.path().join(format!("{long}-{n:04}.json")), "{}").unwrap();
        }
        let taken = adopt_now(dir.path());
        assert!(
            taken
                .as_ref()
                .is_err_and(|why| why.contains("over what a start reads back")),
            "{taken:?}"
        );
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        assert!(!adopted(dir.path()));
    }

    fn read_dir_names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn backups_kept(dir: &Path) -> usize {
        std::fs::read_dir(dir.join(BACKUPS_DIR)).map_or(0, |entries| entries.count())
    }

    #[test]
    fn a_session_past_where_the_scan_stops_is_still_found() {
        let dir = folder_with(&[("session.json", "{\"version\":11}")]);
        let mut made = 0;
        let at = loop {
            std::fs::write(dir.path().join(format!("junk-{made:03}.txt")), "").unwrap();
            made += 1;
            let names = read_dir_names(dir.path());
            let at = names
                .iter()
                .position(|name| name == "session.json")
                .unwrap();
            if at > 0 {
                break at;
            }
        };
        assert!(
            !scan_up_to(dir.path(), at)
                .unwrap()
                .filter_map(|entry| entry.ok())
                .any(|entry| entry.file_name() == "session.json"),
            "the scan stops before it reaches session.json"
        );
        assert!(holds_a_session_within(dir.path(), at).unwrap());
        std::fs::rename(
            dir.path().join("session.json"),
            dir.path().join("session-backup-1.json"),
        )
        .unwrap();
        let unsure = holds_a_session_within(dir.path(), 0);
        assert!(
            unsure.as_ref().is_err_and(is_incomplete),
            "a scan cut short is an incomplete answer, not a fresh folder: {unsure:?}"
        );
    }

    #[test]
    fn a_folder_over_the_scan_limit_is_never_fresh() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..=MAX_SCAN {
            std::fs::File::create(dir.path().join(format!("junk-{n:05}"))).unwrap();
        }
        let Prepared::Needed(adoption) = decide(dir.path(), true) else {
            panic!("a folder too big to scan was taken for a fresh one");
        };
        let refused = adoption.take(&RealFs, dir.path());
        assert!(refused.as_ref().is_err_and(is_incomplete), "{refused:?}");
        assert!(!dir.path().join(BACKUPS_DIR).exists());
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        std::fs::write(dir.path().join("session.json"), "{\"version\":11}").unwrap();
        let Prepared::Needed(adoption) = decide(dir.path(), true) else {
            panic!("the session wasn't found");
        };
        let refused = adoption.take(&RealFs, dir.path());
        assert!(
            refused.as_ref().is_err_and(
                |problem| is_incomplete(problem) && problem.to_string().contains("more than")
            ),
            "a backup that couldn't list every document refuses the start: {refused:?}"
        );
        assert!(!dir.path().join(BACKUPS_DIR).exists());
        assert!(!adopted(dir.path()));
    }

    #[test]
    fn a_missing_data_folder_is_fresh() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(decide(&dir.path().join("absent"), true), Prepared::Fresh);
    }

    #[test]
    fn an_oversized_document_is_refused_before_it_is_read() {
        let dir = react_native_folder();
        std::fs::File::create(dir.path().join("sync-state.nns"))
            .unwrap()
            .set_len(1 << 40)
            .unwrap();
        let started = std::time::Instant::now();
        let refused = adopt_now(dir.path());
        assert!(
            refused
                .as_ref()
                .is_err_and(|why| why.contains("is 1099511627776 bytes, over the")),
            "{refused:?}"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(30),
            "a terabyte was read before it was refused"
        );
        assert_eq!(backups_kept(dir.path()), 0);
        assert!(!dir.path().join(ADOPTED_FILE).exists());
    }

    #[test]
    fn a_copy_over_its_total_is_refused() {
        let dir = react_native_folder();
        let Prepared::Needed(adoption) = decide(dir.path(), true) else {
            panic!("no adoption needed");
        };
        let limits = Limits {
            document: 1024,
            total: 40,
        };
        let refused = adoption.take_within(&RealFs, dir.path(), limits);
        assert!(refused.as_ref().is_err_and(is_incomplete), "{refused:?}");
        assert_eq!(backups_kept(dir.path()), 0);
        assert!(!dir.path().join(ADOPTED_FILE).exists());
        let roomy = Limits {
            document: 1024,
            total: 4096,
        };
        assert!(
            Adoption::at(3)
                .take_within(&RealFs, dir.path(), roomy)
                .is_ok()
        );
    }

    struct GrowsOnFirstFsync {
        grows: PathBuf,
        done: std::sync::atomic::AtomicBool,
    }

    impl Durable for GrowsOnFirstFsync {
        fn read(&self, path: &Path) -> std::io::Result<Option<Vec<u8>>> {
            RealFs.read(path)
        }
        fn list(&self, dir: &Path) -> std::io::Result<Vec<String>> {
            RealFs.list(dir)
        }
        fn exists(&self, path: &Path) -> bool {
            RealFs.exists(path)
        }
        fn create_dir(&self, path: &Path) -> std::io::Result<()> {
            RealFs.create_dir(path)
        }
        fn write_tmp(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            RealFs.write_tmp(path, bytes)
        }
        fn fsync(&self, path: &Path) -> std::io::Result<()> {
            if !self.done.swap(true, std::sync::atomic::Ordering::SeqCst) {
                use std::io::Write;
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(&self.grows)?
                    .write_all(&[b'x'; 64])?;
            }
            RealFs.fsync(path)
        }
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            RealFs.rename(from, to)
        }
        fn fsync_dir(&self, dir: &Path) -> std::io::Result<()> {
            RealFs.fsync_dir(dir)
        }
        fn remove(&self, path: &Path) -> std::io::Result<()> {
            RealFs.remove(path)
        }
        fn remove_dir_all(&self, path: &Path) -> std::io::Result<()> {
            RealFs.remove_dir_all(path)
        }
        fn lock(&self, path: &Path) -> std::io::Result<Box<dyn Send + Sync>> {
            RealFs.lock(path)
        }
        fn ubiquitous(&self, dir: &Path) -> bool {
            RealFs.ubiquitous(dir)
        }
    }

    #[test]
    fn a_document_that_grows_after_it_was_listed_is_refused_at_the_copy() {
        let dir = react_native_folder();
        let Prepared::Needed(adoption) = decide(dir.path(), true) else {
            panic!("no adoption needed");
        };
        let fs = GrowsOnFirstFsync {
            grows: dir.path().join("sync-state.nns"),
            done: std::sync::atomic::AtomicBool::new(false),
        };
        let limits = Limits {
            document: 32,
            total: 4096,
        };
        let refused = adoption.take_within(&fs, dir.path(), limits);
        assert!(
            refused.as_ref().is_err_and(|problem| is_incomplete(problem)
                && problem.to_string().contains("is 69 bytes, over the 32")),
            "{refused:?}"
        );
        assert_eq!(backups_kept(dir.path()), 0, "the partial copy is removed");
        assert!(!dir.path().join(ADOPTED_FILE).exists());
    }

    #[test]
    fn a_stream_stops_at_its_allowance_when_the_file_grows_after_it_was_measured() {
        use std::io::Write;
        let dir = folder_with(&[("sync-state.nns", "state")]);
        let (file, declared) = open_regular(dir.path(), "sync-state.nns").unwrap();
        assert_eq!(declared, 5);
        std::fs::OpenOptions::new()
            .append(true)
            .open(dir.path().join("sync-state.nns"))
            .unwrap()
            .write_all(&[b'x'; 100])
            .unwrap();
        let mut budget = Budget::new(Limits {
            document: 16,
            total: 1024,
        });
        let mut sink = Vec::new();
        let streamed = budget.stream_open(
            file,
            declared,
            &dir.path().join("sync-state.nns"),
            &mut sink,
        );
        assert!(streamed.is_err_and(|problem| is_incomplete(&problem)));
        assert_eq!(sink.len(), 16, "nothing past the limit is read");
    }
}
