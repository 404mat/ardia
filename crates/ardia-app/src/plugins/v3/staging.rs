use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::contributions::{SCRIPTS_NAME, valid_name};
use super::manifest::valid_id;

pub const FOLDER: &str = "PluginExtensions";
pub const JOURNAL_FILE: &str = "journal.json";
pub const MAX_STAGE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_STAGE_FILES: usize = 4096;
pub const MAX_STAGE_DEPTH: usize = 16;
pub const MAX_JOURNAL_BYTES: u64 = 1024 * 1024;
pub const MAX_JOURNAL_ENTRIES: usize = 4096;
pub const MAX_PROFILE_BYTES: usize = 512;
pub const STAGING_SUFFIX: &str = ".staging";
pub const NEXT_SUFFIX: &str = ".next";
pub const PREV_SUFFIX: &str = ".prev";
pub const MAX_PENDING_PATH: usize = 4096;
pub const PENDING_TTL_MS: i64 = 10 * 60 * 1000;

pub fn root(data_dir: &Path) -> PathBuf {
    data_dir.join(FOLDER)
}

pub fn plugin_dir(data_dir: &Path, plugin: &str) -> Option<PathBuf> {
    valid_id(plugin).then(|| root(data_dir).join(plugin))
}

pub fn staged_dir(data_dir: &Path, plugin: &str, name: &str) -> Option<PathBuf> {
    let name_ok = valid_name(name) || name == SCRIPTS_NAME;
    plugin_dir(data_dir, plugin)
        .filter(|_| name_ok)
        .map(|dir| dir.join(name))
}

pub fn valid_extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
}

fn clean_profile(profile: &str) -> bool {
    !profile.is_empty()
        && profile.len() <= MAX_PROFILE_BYTES
        && !profile.chars().any(char::is_control)
}

struct Budget {
    bytes: u64,
    files: usize,
}

fn refuse_link(path: &Path) -> Result<std::fs::Metadata, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a symbolic link; plugin extensions can't hold links",
            path.display()
        ));
    }
    Ok(meta)
}

fn copy_dir(from: &Path, to: &Path, budget: &mut Budget, depth: usize) -> Result<(), String> {
    if depth > MAX_STAGE_DEPTH {
        return Err(format!(
            "a plugin extension nests folders at most {MAX_STAGE_DEPTH} deep"
        ));
    }
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    let mut entries: Vec<_> = std::fs::read_dir(from)
        .map_err(|error| error.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|error| error.to_string())?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        if budget.files == 0 {
            return Err(format!(
                "a plugin extension holds at most {MAX_STAGE_FILES} files"
            ));
        }
        budget.files -= 1;
        let source = entry.path();
        let meta = refuse_link(&source)?;
        if meta.is_dir() {
            copy_dir(&source, &to.join(&name), budget, depth + 1)?;
        } else if meta.is_file() {
            copy_file(&source, &to.join(&name), meta.len(), budget)?;
        }
    }
    Ok(())
}

fn copy_file(from: &Path, to: &Path, size: u64, budget: &mut Budget) -> Result<(), String> {
    if size > budget.bytes {
        return Err(format!(
            "a plugin extension holds at most {} MB",
            MAX_STAGE_BYTES / 1024 / 1024
        ));
    }
    budget.bytes -= size;
    let copied = std::fs::copy(from, to).map_err(|error| error.to_string())?;
    if copied != size {
        return Err(format!("{} changed while it was copied", from.display()));
    }
    Ok(())
}

fn swap_in(staged: &Path, target: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(target) {
        Ok(meta) if meta.is_dir() => {
            std::fs::remove_dir_all(target).map_err(|error| error.to_string())?
        }
        Ok(_) => std::fs::remove_file(target).map_err(|error| error.to_string())?,
        Err(_) => {}
    }
    std::fs::rename(staged, target).map_err(|error| error.to_string())
}

fn sibling(target: &Path, suffix: &str) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    target.with_file_name(name)
}

fn staging_path(target: &Path) -> PathBuf {
    sibling(target, STAGING_SUFFIX)
}

fn remove_any(path: &Path) {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            let _ = std::fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = std::fs::remove_file(path);
        }
        Err(_) => {}
    }
}

pub fn recover(target: &Path) {
    let prev = sibling(target, PREV_SUFFIX);
    if std::fs::symlink_metadata(target).is_err() && std::fs::symlink_metadata(&prev).is_ok() {
        let _ = std::fs::rename(&prev, target);
    }
    remove_any(&prev);
    remove_any(&sibling(target, NEXT_SUFFIX));
}

pub fn promote(next: &Path, target: &Path) -> Result<(), String> {
    let prev = sibling(target, PREV_SUFFIX);
    remove_any(&prev);
    let had = std::fs::symlink_metadata(target).is_ok();
    if had && let Err(error) = std::fs::rename(target, &prev) {
        remove_any(next);
        return Err(error.to_string());
    }
    if let Err(error) = std::fs::rename(next, target) {
        if had {
            let _ = std::fs::rename(&prev, target);
        }
        remove_any(next);
        return Err(error.to_string());
    }
    remove_any(&prev);
    Ok(())
}

pub fn stage_prepared(
    plugin_root: &Path,
    relative: &str,
    target: &Path,
    prepare: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    recover(target);
    let next = sibling(target, NEXT_SUFFIX);
    stage(plugin_root, relative, &next)?;
    if let Err(problem) = prepare(&next) {
        remove_any(&next);
        return Err(problem);
    }
    promote(&next, target)
}

fn inside(base: &Path, path: &Path) -> Result<PathBuf, String> {
    let base = std::fs::canonicalize(base).map_err(|error| error.to_string())?;
    let real = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    if real.starts_with(&base) {
        Ok(real)
    } else {
        Err(format!("{} leaves the plugin folder", path.display()))
    }
}

pub fn stage(plugin_root: &Path, relative: &str, target: &Path) -> Result<(), String> {
    if !super::contributions::valid_relative(relative) {
        return Err(format!("{relative} isn't a path inside the plugin"));
    }
    let source = plugin_root.join(relative);
    let mut walked = plugin_root.to_path_buf();
    for part in relative.split('/') {
        walked.push(part);
        refuse_link(&walked)?;
    }
    let source = inside(plugin_root, &source)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let staged = staging_path(target);
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_file(&staged);
    let mut budget = Budget {
        bytes: MAX_STAGE_BYTES,
        files: MAX_STAGE_FILES,
    };
    let meta = refuse_link(&source)?;
    let copied = if meta.is_dir() {
        copy_dir(&source, &staged, &mut budget, 0)
    } else if meta.is_file() && relative.ends_with(".crx") {
        copy_file(&source, &staged, meta.len(), &mut budget)
    } else {
        Err(format!("{relative} must be a folder or a .crx file"))
    };
    if let Err(problem) = copied {
        let _ = std::fs::remove_dir_all(&staged);
        let _ = std::fs::remove_file(&staged);
        return Err(problem);
    }
    swap_in(&staged, target)
}

pub fn read_plugin_file(plugin_root: &Path, relative: &str, max: u64) -> Result<String, String> {
    if !super::contributions::valid_relative(relative) {
        return Err(format!("{relative} isn't a path inside the plugin"));
    }
    let mut walked = plugin_root.to_path_buf();
    for part in relative.split('/') {
        walked.push(part);
        refuse_link(&walked)?;
    }
    inside(plugin_root, &walked)?;
    crate::plugins::folders::read_regular_capped(&walked, max).map_err(|problem| match problem {
        crate::plugins::folders::ReadProblem::Missing => format!("{relative} is missing"),
        crate::plugins::folders::ReadProblem::TooLarge => {
            format!("{relative} is over {} KB", max / 1024)
        }
        crate::plugins::folders::ReadProblem::Unreadable => format!("{relative} can't be read"),
    })
}

pub fn write_tree(target: &Path, files: &[(String, String)]) -> Result<(), String> {
    let staged = staging_path(target);
    let _ = std::fs::remove_dir_all(&staged);
    let written = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(&staged)?;
        for (relative, text) in files {
            if !super::contributions::valid_relative(relative) {
                return Err(std::io::Error::other(format!(
                    "{relative} isn't a relative path"
                )));
            }
            let path = staged.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            super::bridge_shim::write_private(&path, text.as_bytes())
                .map_err(std::io::Error::other)?;
        }
        Ok(())
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(error.to_string());
    }
    recover(target);
    promote(&staged, target)
}

fn digest_into(hasher: &mut Sha256, base: &Path, path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    let shown = path.strip_prefix(base).unwrap_or(path).to_string_lossy();
    hasher.update((shown.len() as u64).to_le_bytes());
    hasher.update(shown.as_bytes());
    if meta.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<_, _>>()?;
        entries.sort();
        for entry in entries {
            digest_into(hasher, base, &entry)?;
        }
    } else if meta.is_file() {
        let bytes = std::fs::read(path)?;
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(())
}

pub fn digest(path: &Path) -> String {
    let mut hasher = Sha256::new();
    if digest_into(&mut hasher, path, path).is_err() {
        return String::new();
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let staged = staging_path(path);
    std::fs::write(&staged, bytes)?;
    std::fs::rename(&staged, path)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Owned {
    pub plugin: String,
    pub name: String,
    pub profile: String,
    pub id: String,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub crx: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub plugin: String,
    pub name: String,
    pub profile: String,
    #[serde(default)]
    pub expected_id: Option<String>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub crx: bool,
    #[serde(default)]
    pub discard: bool,
    #[serde(default)]
    pub since_ms: i64,
}

impl Pending {
    fn valid(&self) -> bool {
        valid_id(&self.plugin)
            && (valid_name(&self.name) || self.name == SCRIPTS_NAME)
            && clean_profile(&self.profile)
            && self.expected_id.as_deref().is_none_or(valid_extension_id)
            && (self.expected_id.is_some() || !self.discard)
            && self.path.len() <= MAX_PENDING_PATH
    }

    pub fn same_slot(&self, other: &Pending) -> bool {
        self.plugin == other.plugin
            && self.name == other.name
            && self.profile == other.profile
            && self.discard == other.discard
            && (!self.discard || self.expected_id == other.expected_id)
    }

    pub fn stale(&self, now_ms: i64) -> bool {
        now_ms.saturating_sub(self.since_ms) > PENDING_TTL_MS
    }
}

impl Owned {
    fn valid(&self) -> bool {
        valid_id(&self.plugin)
            && (valid_name(&self.name) || self.name == SCRIPTS_NAME)
            && clean_profile(&self.profile)
            && valid_extension_id(&self.id)
            && self.digest.len() <= 64
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    version: u32,
    owned: Vec<Owned>,
    pending: Vec<Pending>,
}

pub struct Journal {
    path: Option<PathBuf>,
    owned: Vec<Owned>,
    pending: Vec<Pending>,
}

impl Journal {
    pub fn in_memory() -> Journal {
        Journal {
            path: None,
            owned: Vec::new(),
            pending: Vec::new(),
        }
    }

    pub fn load(data_dir: &Path) -> Journal {
        let path = root(data_dir).join(JOURNAL_FILE);
        let stored = crate::plugins::folders::read_regular_capped(&path, MAX_JOURNAL_BYTES)
            .ok()
            .and_then(|text| serde_json::from_str::<Stored>(&text).ok())
            .unwrap_or_default();
        Journal {
            path: Some(path),
            owned: stored
                .owned
                .into_iter()
                .filter(Owned::valid)
                .take(MAX_JOURNAL_ENTRIES)
                .collect(),
            pending: stored
                .pending
                .into_iter()
                .filter(Pending::valid)
                .take(MAX_JOURNAL_ENTRIES)
                .collect(),
        }
    }

    pub fn pending(&self) -> &[Pending] {
        &self.pending
    }

    pub fn pending_of(&self, plugin: &str) -> Vec<Pending> {
        self.pending
            .iter()
            .filter(|pending| pending.plugin == plugin)
            .cloned()
            .collect()
    }

    pub fn plugins(&self) -> std::collections::BTreeSet<String> {
        self.owned
            .iter()
            .map(|owned| owned.plugin.clone())
            .chain(self.pending.iter().map(|pending| pending.plugin.clone()))
            .collect()
    }

    pub fn holds(&self, plugin: &str) -> bool {
        self.owned.iter().any(|owned| owned.plugin == plugin)
            || self.pending.iter().any(|pending| pending.plugin == plugin)
    }

    pub fn begin(&mut self, pending: Pending) -> Result<(), String> {
        if !pending.valid() {
            return Err("the pending extension record isn't valid".into());
        }
        self.pending.retain(|known| !known.same_slot(&pending));
        if self.pending.len() >= MAX_JOURNAL_ENTRIES {
            return Err("too many plugin extensions are waiting to install".into());
        }
        self.pending.push(pending);
        self.save()
    }

    pub fn settle(&mut self, keep: impl Fn(&Pending) -> bool) -> Result<usize, String> {
        let before = self.pending.len();
        self.pending.retain(keep);
        let gone = before - self.pending.len();
        if gone > 0 {
            self.save()?;
        }
        Ok(gone)
    }

    pub fn all(&self) -> &[Owned] {
        &self.owned
    }

    pub fn of(&self, plugin: &str) -> Vec<Owned> {
        self.owned
            .iter()
            .filter(|owned| owned.plugin == plugin)
            .cloned()
            .collect()
    }

    pub fn find(&self, plugin: &str, name: &str, profile: &str) -> Option<&Owned> {
        self.owned
            .iter()
            .find(|owned| owned.plugin == plugin && owned.name == name && owned.profile == profile)
    }

    pub fn owns(&self, profile: &str, id: &str) -> bool {
        self.owned
            .iter()
            .any(|owned| owned.profile == profile && owned.id == id)
    }

    pub fn record(&mut self, owned: Owned) -> Result<(), String> {
        if !owned.valid() {
            return Err("the extension record isn't valid".into());
        }
        self.owned.retain(|known| {
            !(known.plugin == owned.plugin
                && known.name == owned.name
                && known.profile == owned.profile)
        });
        if self.owned.len() >= MAX_JOURNAL_ENTRIES {
            return Err("too many plugin extensions are installed".into());
        }
        self.owned.push(owned);
        self.save()
    }

    pub fn clear_digests(&mut self, plugin: &str) -> Result<(), String> {
        for owned in self.owned.iter_mut().filter(|owned| owned.plugin == plugin) {
            owned.digest.clear();
        }
        self.save()
    }

    pub fn forget(&mut self, keep: impl Fn(&Owned) -> bool) -> Result<usize, String> {
        let before = self.owned.len();
        self.owned.retain(keep);
        let gone = before - self.owned.len();
        if gone > 0 {
            self.save()?;
        }
        Ok(gone)
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        let stored = Stored {
            version: 1,
            owned: self.owned.clone(),
            pending: self.pending.clone(),
        };
        serde_json::to_vec_pretty(&stored)
            .map_err(std::io::Error::other)
            .and_then(|bytes| write_atomic(path, &bytes))
            .map_err(|error| format!("couldn't save the plugin extension journal ({error})"))
    }
}
