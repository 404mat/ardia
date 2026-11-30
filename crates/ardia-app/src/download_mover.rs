use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_engine::DownloadItem;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

pub const STORE_FILE: &str = "download-moves.json";
const STAGING_PREFIX: &str = ".ardia-moving-";
const MAX_MOVED: usize = 200;
const MAX_RECORDS: usize = 1000;
const MAX_COLLISIONS: u32 = 999;
const MAX_STAGING_TRIES: u32 = 16;
const MAX_NAME_BYTES: usize = 255;
const MAX_KEPT_EXTENSION: usize = 24;
const HASH_CHUNK: usize = 1 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum MoveResult {
    Moved {
        path: String,
        event: Option<DownloadItem>,
    },
    Failed {
        reason: &'static str,
        staged_path: Option<String>,
        stray_path: Option<String>,
    },
}

impl MoveResult {
    fn failure(reason: &'static str) -> Self {
        Self::staged(reason, None)
    }

    fn staged(reason: &'static str, staged_path: Option<String>) -> Self {
        Self::Failed {
            reason,
            staged_path,
            stray_path: None,
        }
    }

    pub fn reason(&self) -> &'static str {
        match self {
            Self::Moved { .. } => "ok",
            Self::Failed { reason, .. } => reason,
        }
    }

    pub fn landed(&self) -> Option<&str> {
        match self {
            Self::Moved { path, .. } => Some(path),
            Self::Failed { staged_path, .. } => staged_path.as_deref(),
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Self::Moved { path, .. } => json!({ "ok": true, "path": path }),
            Self::Failed {
                reason,
                staged_path,
                stray_path,
            } => {
                let mut out = json!({ "ok": false, "reason": reason });
                if let Some(staged) = staged_path {
                    out["stagedPath"] = json!(staged);
                }
                if let Some(stray) = stray_path {
                    out["strayPath"] = json!(stray);
                }
                out
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Moved {
    id: String,
    from: String,
    to: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    sha256: String,
    size: u64,
}

type StepHook = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Default)]
struct Inner {
    approved: Vec<Vec<String>>,
    records: HashMap<String, DownloadItem>,
    record_order: VecDeque<String>,
    identities: HashMap<String, Identity>,
    moved: Vec<Moved>,
    journal: Map<String, Value>,
    in_flight: HashSet<String>,
}

impl Inner {
    fn moved_entry_for(&self, id: &str) -> Option<&Moved> {
        self.moved.iter().rev().find(|m| m.id == id)
    }

    fn remember(&mut self, id: &str, from: &str, to: &str) {
        let from = self
            .moved_entry_for(id)
            .map_or_else(|| from.to_owned(), |m| m.from.clone());
        self.moved.push(Moved {
            id: id.to_owned(),
            from,
            to: to.to_owned(),
        });
        if self.moved.len() > MAX_MOVED {
            let extra = self.moved.len() - MAX_MOVED;
            self.moved.drain(..extra);
        }
    }

    fn relocate_record(&mut self, id: &str, to: &str) {
        if let Some(record) = self.records.get_mut(id) {
            record.path = to.to_owned();
            record.filename = last_component(to);
        }
    }
}

pub struct DownloadMover {
    home: PathBuf,
    store: Option<PathBuf>,
    inner: Mutex<Inner>,
    saving: Mutex<()>,
    step_hook: Mutex<Option<StepHook>>,
}

fn last_component(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return path.to_owned();
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed).to_owned()
}

fn join_component(directory: &str, name: &str) -> String {
    if name.is_empty() {
        directory.to_owned()
    } else if directory.ends_with('/') {
        format!("{directory}{name}")
    } else {
        format!("{directory}/{name}")
    }
}

fn read_store(path: &Path) -> (Vec<Moved>, Map<String, Value>) {
    let Some(doc) = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return Default::default();
    };
    let moved = doc
        .get("moved")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    Some(Moved {
                        id: entry.get("id")?.as_str()?.to_owned(),
                        from: entry.get("from")?.as_str()?.to_owned(),
                        to: entry.get("to")?.as_str()?.to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let journal = doc
        .get("journal")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    (moved, journal)
}

pub fn folder_components(folder: &str) -> Option<Vec<String>> {
    let rest = folder.strip_prefix("~/")?.trim_end_matches('/');
    if rest.is_empty() {
        return None;
    }
    let parts: Vec<String> = rest.split('/').map(str::to_owned).collect();
    parts
        .iter()
        .all(|p| !p.is_empty() && p != "." && p != ".." && !p.contains('\0'))
        .then_some(parts)
}

fn has_prefix(components: &[String], prefix: &[String]) -> bool {
    prefix.len() <= components.len() && components.iter().zip(prefix).all(|(a, b)| a == b)
}

fn is_sha256(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        v.len() == 64
            && v.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn truncated(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut kept = String::new();
    for c in text.chars() {
        if kept.len() + c.len_utf8() > max_bytes {
            break;
        }
        kept.push(c);
    }
    kept
}

fn path_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at + 1..]),
        _ => (name, ""),
    }
}

fn split_name(name: &str) -> (String, String) {
    let (base, ext) = path_extension(name);
    let (mut base, mut ext) = (base.to_owned(), ext.to_owned());
    if !ext.is_empty() {
        let (inner_base, inner_ext) = path_extension(&base);
        if inner_ext.eq_ignore_ascii_case("tar") {
            ext = format!("tar.{ext}");
            base = inner_base.to_owned();
        }
    }
    if base.is_empty() || ext.encode_utf16().count() > MAX_KEPT_EXTENSION {
        return (name.to_owned(), String::new());
    }
    (base, ext)
}

fn name_with_suffix(name: &str, suffix: &str) -> String {
    let (stem, ext) = split_name(name);
    let tail = if ext.is_empty() {
        suffix.to_owned()
    } else {
        format!("{suffix}.{ext}")
    };
    let room = MAX_NAME_BYTES - tail.len().min(MAX_NAME_BYTES - 1);
    truncated(&stem, room) + &tail
}

pub fn safe_file_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| {
            let u = *c as u32;
            !(u < 0x20
                || u == 0x7F
                || (0x202A..=0x202E).contains(&u)
                || (0x2066..=0x2069).contains(&u)
                || u == 0x200E
                || u == 0x200F
                || u == 0xFEFF)
        })
        .map(|c| if c == '/' || c == ':' { '_' } else { c })
        .collect();
    let mut trimmed = clean.trim();
    while let Some(rest) = trimmed.strip_prefix('.') {
        trimmed = rest.trim();
    }
    if trimmed.is_empty() {
        return "download".to_owned();
    }
    if trimmed.len() <= MAX_NAME_BYTES {
        return trimmed.to_owned();
    }
    name_with_suffix(trimmed, "")
}

impl DownloadMover {
    pub fn new(home: PathBuf, store: Option<PathBuf>) -> Self {
        let (mover, journal) = Self::open(home, store);
        let _ = mover.recover(journal);
        mover
    }

    pub fn open(home: PathBuf, store: Option<PathBuf>) -> (Self, Map<String, Value>) {
        let (moved, journal) = store.as_deref().map(read_store).unwrap_or_default();
        let mover = Self {
            home,
            store,
            inner: Mutex::new(Inner {
                moved,
                journal: journal.clone(),
                ..Inner::default()
            }),
            saving: Mutex::new(()),
            step_hook: Mutex::new(None),
        };
        (mover, journal)
    }

    pub fn recover(&self, journal: Map<String, Value>) -> Vec<(String, String)> {
        self.reconcile_journal(journal)
    }

    #[cfg(test)]
    fn set_step_hook(&self, hook: Option<StepHook>) {
        *self.step_hook.lock() = hook;
    }

    fn save(&self, sync: bool) {
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let _saving = self.saving.lock();
        let doc = {
            let inner = self.inner.lock();
            json!({
                "moved": inner.moved.iter().map(|m| json!({ "id": m.id, "from": m.from, "to": m.to })).collect::<Vec<_>>(),
                "journal": inner.journal,
            })
        };
        let written = (|| -> std::io::Result<()> {
            let tmp = store.with_extension("json.tmp");
            let bytes = serde_json::to_vec(&doc).map_err(std::io::Error::other)?;
            {
                use std::io::Write;
                let mut file = std::fs::File::create(&tmp)?;
                file.write_all(&bytes)?;
                if sync {
                    file.sync_all()?;
                }
            }
            std::fs::rename(&tmp, store)
        })();
        if let Err(problem) = written {
            log::warn!("[automation] couldn't save the moved downloads: {problem}");
        }
    }

    fn journal(&self, id: &str, entry: Option<Value>) {
        {
            let mut inner = self.inner.lock();
            match entry {
                Some(entry) => inner.journal.insert(id.to_owned(), entry),
                None => inner.journal.remove(id),
            };
        }
        self.save(true);
    }

    fn reconcile_journal(&self, journal: Map<String, Value>) -> Vec<(String, String)> {
        let mut relocated = Vec::new();
        if journal.is_empty() {
            return relocated;
        }
        for (id, entry) in &journal {
            #[cfg(unix)]
            match self.recover_entry(id, entry) {
                Err(()) => ardia_telemetry::counts::count("cli_download_journal_entries_refused"),
                Ok(Some(landed)) => relocated.push((id.clone(), landed)),
                Ok(None) => {}
            }
            self.inner.lock().journal.remove(id);
        }
        self.save(true);
        relocated
    }

    #[cfg(unix)]
    fn recover_entry(&self, id: &str, entry: &Value) -> Result<Option<String>, ()> {
        let text = |key: &str| entry.get(key).and_then(Value::as_str);
        let (Some(source), Some(staging), Some(name)) =
            (text("source"), text("staging"), text("name"))
        else {
            return Err(());
        };
        let Some(sha256) = text("sha256").filter(|v| is_sha256(Some(v))) else {
            return Err(());
        };
        let Some(size) = entry.get("size").and_then(Value::as_u64) else {
            return Err(());
        };
        let identity = Identity {
            sha256: sha256.to_owned(),
            size,
        };
        let given = Path::new(source);
        let named = given.file_name().and_then(|n| n.to_str());
        let staging_name = Path::new(staging).file_name().and_then(|n| n.to_str());
        let (Some(parent), Some(staging_name)) =
            (given.parent().and_then(Path::to_str), staging_name)
        else {
            return Err(());
        };
        if !given.is_absolute()
            || named != Some(name)
            || !staging_name.starts_with(STAGING_PREFIX)
            || staging_name.contains('/')
        {
            return Err(());
        }
        let Ok(source_dir) = sys::open_dir(parent) else {
            return Err(());
        };
        let staged = sys::open_own_staging(&source_dir, staging_name)
            .filter(|dir| sys::directory_path(dir).as_deref() == Some(staging));
        let swapped = staged.is_none() && sys::stat_at(&source_dir, staging_name).is_ok();
        let folder = text("folder");
        let placed = text("placed").and_then(|placed| {
            let placed_name = Path::new(placed).file_name()?.to_str()?;
            let destination = self.open_folder_no_follow(folder?)?;
            verified_at(&destination, placed_name, &identity).then(|| {
                let directory = sys::directory_path(&destination)?;
                Some(join_component(&directory, placed_name))
            })?
        });
        let staged_file = staged
            .as_ref()
            .is_some_and(|dir| sys::stat_at(dir, name).is_ok());
        let placed = placed.or_else(|| {
            let source_gone = sys::stat_at(&source_dir, name)
                .is_err_and(|e| e.raw_os_error() == Some(libc::ENOENT));
            if swapped || staged_file || !source_gone {
                return None;
            }
            let destination = self.open_folder_no_follow(folder?)?;
            let found = self.placed_before_a_crash(&destination, name, &identity)?;
            ardia_telemetry::counts::count("cli_download_moves_found_after_crash");
            Some(found)
        });
        let recovered = match (placed, &staged) {
            (Some(placed), _) => {
                self.inner.lock().remember(id, source, &placed);
                Ok(Some(placed))
            }
            (None, Some(staging_dir)) if verified_at(staging_dir, name, &identity) => {
                let source_free = sys::stat_at(&source_dir, name)
                    .is_err_and(|e| e.raw_os_error() == Some(libc::ENOENT));
                if source_free && sys::rename_excl_at(staging_dir, name, &source_dir, name).is_ok()
                {
                    Ok(None)
                } else {
                    let kept = sys::directory_path(staging_dir)
                        .map(|directory| join_component(&directory, name));
                    if let Some(kept) = &kept {
                        self.inner.lock().remember(id, source, kept);
                    }
                    Ok(kept)
                }
            }
            _ => Err(()),
        };
        if staged.is_some() {
            sys::remove_dir_at(&source_dir, staging_name);
        }
        recovered
    }

    #[cfg(unix)]
    fn placed_before_a_crash(
        &self,
        destination: &std::os::fd::OwnedFd,
        name: &str,
        identity: &Identity,
    ) -> Option<String> {
        let directory = sys::directory_path(destination)?;
        let claimed: HashSet<String> = self
            .inner
            .lock()
            .moved
            .iter()
            .map(|m| m.to.clone())
            .collect();
        let safe = safe_file_name(name);
        (0..=MAX_COLLISIONS)
            .map(|n| {
                if n == 0 {
                    safe.clone()
                } else {
                    name_with_suffix(&safe, &format!(" ({n})"))
                }
            })
            .filter(|candidate| sys::stat_at(destination, candidate).is_ok())
            .map(|candidate| (join_component(&directory, &candidate), candidate))
            .filter(|(path, candidate)| {
                !claimed.contains(path) && verified_at(destination, candidate, identity)
            })
            .map(|(path, _)| path)
            .next_back()
    }

    #[cfg(unix)]
    fn open_folder_no_follow(&self, folder: &str) -> Option<std::os::fd::OwnedFd> {
        let components = folder_components(folder)?;
        let mut directory = sys::open_dir(self.home.to_str()?).ok()?;
        for name in &components {
            directory = sys::open_dir_at(&directory, name).ok()?;
        }
        Some(directory)
    }

    pub fn remember_move(&self, id: &str, from: &str, to: &str) {
        if id.is_empty() || from.is_empty() || to.is_empty() {
            return;
        }
        {
            let mut inner = self.inner.lock();
            inner.remember(id, from, to);
            inner.relocate_record(id, to);
        }
        self.save(false);
    }

    pub fn note_download_event(&self, download: DownloadItem) -> DownloadItem {
        if download.id.is_empty() {
            return download;
        }
        let mut inner = self.inner.lock();
        let mut event = download;
        if let Some(moved) = inner.moved_entry_for(&event.id)
            && event.path == moved.from
        {
            event.path = moved.to.clone();
            event.filename = last_component(&moved.to);
        }
        if !inner.records.contains_key(&event.id) {
            inner.record_order.push_back(event.id.clone());
            if inner.record_order.len() > MAX_RECORDS
                && let Some(oldest) = inner.record_order.pop_front()
            {
                inner.records.remove(&oldest);
                inner.identities.remove(&oldest);
            }
        }
        inner.records.insert(event.id.clone(), event.clone());
        if !inner.identities.contains_key(&event.id)
            && event.state == "finished"
            && !event.dangerous
            && !event.off_the_record
            && is_sha256(event.sha256.as_deref())
            && event.received.is_finite()
            && event.received >= 0.0
        {
            inner.identities.insert(
                event.id.clone(),
                Identity {
                    sha256: event.sha256.clone().unwrap_or_default(),
                    size: event.received as u64,
                },
            );
        }
        event
    }

    pub fn set_approved_folders(&self, folders: &[String]) {
        let approved: Vec<Vec<String>> = folders
            .iter()
            .filter_map(|f| folder_components(f))
            .collect();
        self.inner.lock().approved = approved;
    }

    pub fn move_download(&self, path: &str, folder: &str) -> MoveResult {
        if path.is_empty() {
            return MoveResult::failure("notADownload");
        }
        let (id, record, identity, approved) = {
            let mut inner = self.inner.lock();
            let id = inner
                .record_order
                .iter()
                .rev()
                .find(|c| inner.records.get(*c).is_some_and(|r| r.path == path))
                .cloned();
            let record = id.as_ref().and_then(|id| inner.records.get(id).cloned());
            let identity = id.as_ref().and_then(|id| inner.identities.get(id).cloned());
            let refusal = match (&id, &record) {
                (Some(id), Some(record)) => {
                    if record.off_the_record {
                        Some("private")
                    } else if record.dangerous {
                        Some("dangerous")
                    } else if record.state != "finished" {
                        Some("notFinished")
                    } else if identity.is_none() {
                        Some("noIdentity")
                    } else if inner.in_flight.contains(id) {
                        Some("busy")
                    } else {
                        None
                    }
                }
                _ => Some("notADownload"),
            };
            if let Some(refusal) = refusal {
                return MoveResult::failure(refusal);
            }
            let (Some(id), Some(record), Some(identity)) = (id, record, identity) else {
                return MoveResult::failure("notADownload");
            };
            inner.in_flight.insert(id.clone());
            (id, record, identity, inner.approved.clone())
        };
        let result = self.relocate(&id, &record, &identity, &approved, path, folder);
        self.inner.lock().in_flight.remove(&id);
        result
    }

    #[cfg(not(unix))]
    fn relocate(
        &self,
        _id: &str,
        _record: &DownloadItem,
        _identity: &Identity,
        _approved: &[Vec<String>],
        _path: &str,
        _folder: &str,
    ) -> MoveResult {
        MoveResult::failure("failed")
    }

    #[cfg(unix)]
    fn step(&self, name: &str, staging: &std::os::fd::OwnedFd) {
        let hook = self.step_hook.lock().clone();
        if let Some(hook) = hook {
            hook(name, &sys::directory_path(staging).unwrap_or_default());
        }
    }

    #[cfg(unix)]
    fn relocate(
        &self,
        id: &str,
        record: &DownloadItem,
        identity: &Identity,
        approved: &[Vec<String>],
        path: &str,
        folder: &str,
    ) -> MoveResult {
        use std::os::fd::AsRawFd;

        let Some(components) = folder_components(folder) else {
            return MoveResult::failure("folderNotAllowed");
        };
        let downloads = vec!["Downloads".to_owned()];
        let root_length = approved
            .iter()
            .chain(std::iter::once(&downloads))
            .filter(|root| has_prefix(&components, root))
            .map(Vec::len)
            .max()
            .unwrap_or(0);
        if root_length == 0 {
            return MoveResult::failure("folderNotAllowed");
        }

        let Some(home) = self.home.to_str() else {
            return MoveResult::failure("folderUnreadable");
        };
        let Ok(mut destination) = sys::open_dir(home) else {
            return MoveResult::failure("folderUnreadable");
        };
        for (i, name) in components.iter().enumerate() {
            let mut next = sys::open_dir_at(&destination, name);
            if next
                .as_ref()
                .is_err_and(|e| e.raw_os_error() == Some(libc::ENOENT))
                && i + 1 >= root_length
            {
                if let Err(problem) = sys::mkdir_at(&destination, name, 0o755)
                    && problem.raw_os_error() != Some(libc::EEXIST)
                {
                    return MoveResult::failure("folderNotCreated");
                }
                next = sys::open_dir_at(&destination, name);
            }
            match next {
                Ok(fd) => destination = fd,
                Err(_) => {
                    return MoveResult::failure(sys::reason_for_missing_directory(
                        &destination,
                        name,
                    ));
                }
            }
        }

        let given = Path::new(path);
        let (Some(source_name), Some(parent)) = (
            given.file_name().and_then(|n| n.to_str()),
            given.parent().and_then(Path::to_str),
        ) else {
            return MoveResult::failure("missing");
        };
        let Ok(source) = sys::open_dir(parent) else {
            return MoveResult::failure("missing");
        };
        let Ok(entry) = sys::stat_at(&source, source_name) else {
            return MoveResult::failure("missing");
        };
        if !sys::is_file(&entry) {
            return MoveResult::failure("notAFile");
        }
        if entry.st_nlink != 1 {
            return MoveResult::failure("linked");
        }
        let (Ok(source_dir), Ok(destination_dir)) = (
            sys::fstat(source.as_raw_fd()),
            sys::fstat(destination.as_raw_fd()),
        ) else {
            return MoveResult::failure("failed");
        };
        if source_dir.st_dev == destination_dir.st_dev
            && source_dir.st_ino == destination_dir.st_ino
        {
            return MoveResult::Moved {
                path: path.to_owned(),
                event: None,
            };
        }
        if source_dir.st_dev != destination_dir.st_dev {
            return MoveResult::failure("crossesVolumes");
        }

        let Some(staging_name) = sys::make_staging(&source) else {
            return MoveResult::failure("failed");
        };
        let Some(staging) = sys::open_own_staging(&source, &staging_name) else {
            return MoveResult::failure("failed");
        };
        let mut journal = json!({
            "source": path,
            "staging": sys::directory_path(&staging).unwrap_or_default(),
            "name": source_name,
            "sha256": identity.sha256,
            "size": identity.size,
            "folder": folder,
        });
        self.journal(id, Some(journal.clone()));
        let finish = || {
            sys::remove_dir_at(&source, &staging_name);
            self.journal(id, None);
        };
        let keep_staged = |reason: &'static str, name: &str| -> MoveResult {
            let staged_path = sys::directory_path(&staging).map(|d| join_component(&d, name));
            if let Some(staged) = &staged_path
                && name == source_name
            {
                {
                    let mut inner = self.inner.lock();
                    inner.remember(id, path, staged);
                    inner.relocate_record(id, staged);
                }
                self.save(false);
            }
            self.journal(id, None);
            MoveResult::staged(reason, staged_path)
        };
        let give_back = |reason: &'static str| -> MoveResult {
            if sys::rename_excl_at(&staging, source_name, &source, source_name).is_err() {
                return keep_staged(reason, source_name);
            }
            finish();
            MoveResult::failure(reason)
        };

        if let Err(problem) = sys::rename_excl_at(&source, source_name, &staging, source_name) {
            finish();
            return MoveResult::failure(if problem.raw_os_error() == Some(libc::ENOENT) {
                "missing"
            } else {
                "failed"
            });
        }
        self.step("claimed", &staging);

        let Ok(mut claimed) = sys::open_file_at(&staging, source_name) else {
            return give_back("changed");
        };
        let verified = match sys::fstat(claimed.as_raw_fd()) {
            Ok(info) if sys::is_file(&info) => info,
            _ => return give_back("changed"),
        };
        if verified.st_nlink != 1 {
            return give_back("linked");
        }
        if u64::try_from(verified.st_size).ok() != Some(identity.size)
            || sha256_of(&mut claimed).as_deref() != Some(identity.sha256.as_str())
        {
            return give_back("changed");
        }
        drop(claimed);
        self.step("verified", &staging);

        let safe = safe_file_name(source_name);
        let mut placed = None;
        for n in 0..=MAX_COLLISIONS {
            let candidate = if n == 0 {
                safe.clone()
            } else {
                name_with_suffix(&safe, &format!(" ({n})"))
            };
            match sys::rename_excl_at(&staging, source_name, &destination, &candidate) {
                Ok(()) => {
                    placed = Some(candidate);
                    break;
                }
                Err(problem) => match problem.raw_os_error() {
                    Some(libc::EEXIST) => continue,
                    Some(libc::ENOENT) => return keep_staged("changed", ""),
                    Some(libc::EXDEV) => return give_back("crossesVolumes"),
                    _ => return give_back("failed"),
                },
            }
        }
        let Some(placed) = placed else {
            return give_back("tooManyCollisions");
        };
        self.step("renamed", &staging);
        let directory = sys::directory_path(&destination)
            .unwrap_or_else(|| join_component(&self.home.to_string_lossy(), &components.join("/")));
        let final_path = join_component(&directory, &placed);
        journal["placed"] = json!(final_path);
        self.journal(id, Some(journal));
        self.step("placed", &staging);

        let landed = sys::stat_at(&destination, &placed).ok();
        let same_file = landed
            .as_ref()
            .is_some_and(|l| l.st_dev == verified.st_dev && l.st_ino == verified.st_ino);
        if !same_file {
            let stray = format!("not-{source_name}");
            let staged = keep_staged("changed", "");
            if landed.is_none()
                || sys::rename_excl_at(&destination, &placed, &staging, &stray).is_ok()
            {
                return staged;
            }
            return match staged {
                MoveResult::Failed {
                    reason,
                    staged_path,
                    ..
                } => MoveResult::Failed {
                    reason,
                    staged_path,
                    stray_path: Some(final_path),
                },
                moved => moved,
            };
        }
        if landed.is_some_and(|l| l.st_nlink != 1) {
            if sys::rename_excl_at(&destination, &placed, &staging, source_name).is_ok() {
                return give_back("linked");
            }
            self.journal(id, None);
            return MoveResult::staged("linked", Some(final_path));
        }

        let event = {
            let mut inner = self.inner.lock();
            inner.remember(id, path, &final_path);
            let mut event = record.clone();
            event.path = final_path.clone();
            event.filename = placed;
            inner.records.insert(id.to_owned(), event.clone());
            event
        };
        self.save(false);
        finish();
        MoveResult::Moved {
            path: final_path,
            event: Some(event),
        }
    }
}

#[cfg(unix)]
fn verified_at(dir: &std::os::fd::OwnedFd, name: &str, identity: &Identity) -> bool {
    use std::os::fd::AsRawFd;
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return false;
    }
    let Ok(entry) = sys::stat_at(dir, name) else {
        return false;
    };
    if !sys::is_file(&entry) || entry.st_nlink != 1 {
        return false;
    }
    let Ok(mut file) = sys::open_file_at(dir, name) else {
        return false;
    };
    let Ok(opened) = sys::fstat(file.as_raw_fd()) else {
        return false;
    };
    opened.st_dev == entry.st_dev
        && opened.st_ino == entry.st_ino
        && u64::try_from(opened.st_size).ok() == Some(identity.size)
        && sha256_of(&mut file).as_deref() == Some(identity.sha256.as_str())
}

fn sha256_of(file: &mut std::fs::File) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Seek, SeekFrom};
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; HASH_CHUNK];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => hasher.update(&buffer[..count]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    Some(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

#[cfg(unix)]
mod sys {
    use std::ffi::CString;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

    use super::{MAX_STAGING_TRIES, STAGING_PREFIX};

    fn name(text: &str) -> io::Result<CString> {
        CString::new(text).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
    }

    fn owned(fd: libc::c_int) -> io::Result<OwnedFd> {
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        }
    }

    fn done(result: libc::c_int) -> io::Result<()> {
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn open_dir(path: &str) -> io::Result<OwnedFd> {
        let path = name(path)?;
        owned(unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })
    }

    pub fn open_dir_at(dir: &OwnedFd, child: &str) -> io::Result<OwnedFd> {
        let child = name(child)?;
        owned(unsafe {
            libc::openat(
                dir.as_raw_fd(),
                child.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        })
    }

    pub fn open_file_at(dir: &OwnedFd, child: &str) -> io::Result<std::fs::File> {
        let child = name(child)?;
        owned(unsafe {
            libc::openat(
                dir.as_raw_fd(),
                child.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        })
        .map(std::fs::File::from)
    }

    pub fn mkdir_at(dir: &OwnedFd, child: &str, mode: libc::mode_t) -> io::Result<()> {
        let child = name(child)?;
        done(unsafe { libc::mkdirat(dir.as_raw_fd(), child.as_ptr(), mode) })
    }

    pub fn remove_dir_at(dir: &OwnedFd, child: &str) {
        if let Ok(child) = name(child) {
            unsafe { libc::unlinkat(dir.as_raw_fd(), child.as_ptr(), libc::AT_REMOVEDIR) };
        }
    }

    pub fn stat_at(dir: &OwnedFd, child: &str) -> io::Result<libc::stat> {
        let child = name(child)?;
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        done(unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                child.as_ptr(),
                &mut info,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        })
        .map(|()| info)
    }

    pub fn fstat(fd: RawFd) -> io::Result<libc::stat> {
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        done(unsafe { libc::fstat(fd, &mut info) }).map(|()| info)
    }

    fn kind(info: &libc::stat) -> libc::mode_t {
        info.st_mode & libc::S_IFMT
    }

    pub fn is_file(info: &libc::stat) -> bool {
        kind(info) == libc::S_IFREG
    }

    pub fn reason_for_missing_directory(dir: &OwnedFd, child: &str) -> &'static str {
        match stat_at(dir, child) {
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => "folderMissing",
            Err(_) => "folderUnreadable",
            Ok(info) if kind(&info) == libc::S_IFLNK => "symlink",
            Ok(info) if kind(&info) != libc::S_IFDIR => "notAFolder",
            Ok(_) => "folderUnreadable",
        }
    }

    #[cfg(target_os = "macos")]
    fn rename_excl_raw(
        from_dir: libc::c_int,
        from: &CString,
        to_dir: libc::c_int,
        to: &CString,
    ) -> io::Result<()> {
        done(unsafe {
            libc::renameatx_np(
                from_dir,
                from.as_ptr(),
                to_dir,
                to.as_ptr(),
                libc::RENAME_EXCL,
            )
        })
    }

    #[cfg(target_os = "linux")]
    fn rename_excl_raw(
        from_dir: libc::c_int,
        from: &CString,
        to_dir: libc::c_int,
        to: &CString,
    ) -> io::Result<()> {
        done(unsafe {
            libc::renameat2(
                from_dir,
                from.as_ptr(),
                to_dir,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        })
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn rename_excl_raw(
        _from_dir: libc::c_int,
        _from: &CString,
        _to_dir: libc::c_int,
        _to: &CString,
    ) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::ENOTSUP))
    }

    pub fn rename_excl_at(
        from_dir: &OwnedFd,
        from: &str,
        to_dir: &OwnedFd,
        to: &str,
    ) -> io::Result<()> {
        rename_excl_raw(
            from_dir.as_raw_fd(),
            &name(from)?,
            to_dir.as_raw_fd(),
            &name(to)?,
        )
    }

    #[cfg(target_os = "macos")]
    pub fn directory_path(fd: &OwnedFd) -> Option<String> {
        let mut buffer = vec![0u8; libc::PATH_MAX as usize];
        if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) } != 0 {
            return None;
        }
        let end = buffer.iter().position(|b| *b == 0)?;
        Some(String::from_utf8_lossy(&buffer[..end]).into_owned())
    }

    #[cfg(not(target_os = "macos"))]
    pub fn directory_path(fd: &OwnedFd) -> Option<String> {
        std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    }

    pub fn make_staging(source: &OwnedFd) -> Option<String> {
        for _ in 0..MAX_STAGING_TRIES {
            let child = format!(
                "{STAGING_PREFIX}{:016x}",
                uuid::Uuid::new_v4().as_u64_pair().0
            );
            match mkdir_at(source, &child, 0o700) {
                Ok(()) => return Some(child),
                Err(e) if e.raw_os_error() == Some(libc::EEXIST) => continue,
                Err(_) => return None,
            }
        }
        None
    }

    pub fn open_own_staging(source: &OwnedFd, child: &str) -> Option<OwnedFd> {
        let fd = open_dir_at(source, child).ok()?;
        let info = fstat(fd.as_raw_fd()).ok()?;
        let own = kind(&info) == libc::S_IFDIR
            && info.st_uid == unsafe { libc::getuid() }
            && info.st_mode & 0o077 == 0;
        own.then_some(fd)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    struct Fixture {
        _dir: tempfile::TempDir,
        home: PathBuf,
        source: PathBuf,
        store: PathBuf,
        next_id: std::cell::Cell<u32>,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("dir");
            let home = std::fs::canonicalize(dir.path()).expect("real path");
            std::fs::create_dir_all(home.join("Downloads")).expect("downloads");
            Self {
                source: home.join("src"),
                store: home.join("prefs.json"),
                home,
                _dir: dir,
                next_id: std::cell::Cell::new(0),
            }
        }

        fn mover(&self) -> DownloadMover {
            DownloadMover::new(self.home.clone(), Some(self.store.clone()))
        }

        fn at(&self, relative: &str) -> String {
            self.home.join(relative).to_string_lossy().into_owned()
        }

        fn make(&self, relative: &str, text: &str) -> String {
            let path = self.home.join(relative);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            std::fs::write(&path, text).expect("write");
            path.to_string_lossy().into_owned()
        }

        fn event(&self, path: &str, downloaded: &str) -> DownloadItem {
            self.next_id.set(self.next_id.get() + 1);
            DownloadItem {
                id: format!("d{}", self.next_id.get()),
                path: path.to_owned(),
                state: "finished".into(),
                filename: last_component(path),
                sha256: Some(hex_sha(downloaded.as_bytes())),
                received: downloaded.len() as f64,
                ..DownloadItem::default()
            }
        }

        fn last_id(&self) -> String {
            format!("d{}", self.next_id.get())
        }

        fn finished(&self, mover: &DownloadMover, name: &str, text: &str) -> String {
            self.finished_with(mover, name, text, |_| {})
        }

        fn finished_with(
            &self,
            mover: &DownloadMover,
            name: &str,
            text: &str,
            extra: impl FnOnce(&mut DownloadItem),
        ) -> String {
            let path = self.make(&format!("src/{name}"), text);
            let mut event = self.event(&path, text);
            extra(&mut event);
            mover.note_download_event(event);
            path
        }

        fn staging_dirs(&self) -> usize {
            std::fs::read_dir(&self.source)
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .filter(|e| e.file_name().to_string_lossy().starts_with(STAGING_PREFIX))
                        .count()
                })
                .unwrap_or(0)
        }

        fn journal_empty(&self) -> bool {
            read_store(&self.store).1.is_empty()
        }
    }

    fn hex_sha(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn exists(path: &str) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }

    fn text(path: &str) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    fn staged_of(result: &MoveResult) -> String {
        match result {
            MoveResult::Failed {
                staged_path: Some(p),
                ..
            } => p.clone(),
            _ => String::new(),
        }
    }

    fn hook(run: impl Fn(&str, &str) + Send + Sync + 'static) -> Option<StepHook> {
        Some(Arc::new(run))
    }

    #[test]
    fn refuses_what_is_not_a_finished_safe_download() {
        let f = Fixture::new();
        let mover = f.mover();
        let stranger = f.make("src/stranger.txt", "not ours");
        assert_eq!(
            mover.move_download(&stranger, "~/Downloads").reason(),
            "notADownload"
        );
        assert!(exists(&stranger));

        let partial = f.make("src/partial.bin", "partial");
        mover.note_download_event(DownloadItem {
            id: "partial".into(),
            path: partial.clone(),
            state: "downloading".into(),
            ..DownloadItem::default()
        });
        assert_eq!(
            mover.move_download(&partial, "~/Downloads/Sorted").reason(),
            "notFinished"
        );
        let risky = f.finished_with(&mover, "risky.dmg", "x", |e| e.dangerous = true);
        assert_eq!(
            mover.move_download(&risky, "~/Downloads/Sorted").reason(),
            "dangerous"
        );
        let hidden = f.finished_with(&mover, "private.txt", "x", |e| e.off_the_record = true);
        assert_eq!(
            mover.move_download(&hidden, "~/Downloads/Sorted").reason(),
            "private"
        );
        assert!(exists(&partial) && exists(&risky) && exists(&hidden));

        let no_hash = f.make("src/no-hash.txt", "webkit");
        let mut event = f.event(&no_hash, "webkit");
        event.sha256 = None;
        mover.note_download_event(event);
        assert_eq!(
            mover.move_download(&no_hash, "~/Downloads").reason(),
            "noIdentity"
        );
        assert!(exists(&no_hash));
    }

    #[test]
    fn folders_must_stay_under_home_and_never_follow_links() {
        let f = Fixture::new();
        let mover = f.mover();
        let path = f.finished(&mover, "rules.txt", "rules");
        for folder in [
            "/tmp",
            "Downloads",
            "~/",
            "~",
            "~/../Downloads",
            "~/Downloads/../Documents",
            "~/Downloads/./x",
            "~/Downloads//x",
            "~/Documents",
            "~root/Downloads",
        ] {
            assert_eq!(
                mover.move_download(&path, folder).reason(),
                "folderNotAllowed",
                "{folder}"
            );
        }
        assert!(exists(&path));

        let outside = f.home.join("outside");
        std::fs::create_dir_all(&outside).expect("outside");
        std::os::unix::fs::symlink(&outside, f.home.join("Downloads/link")).expect("link");
        let linked = f.finished(&mover, "linked.txt", "linked");
        assert_eq!(
            mover
                .move_download(&linked, "~/Downloads/link/sub")
                .reason(),
            "symlink"
        );
        assert_eq!(
            mover.move_download(&linked, "~/Downloads/link").reason(),
            "symlink"
        );
        assert!(exists(&linked));
        assert!(!outside.join("sub").exists());
        assert!(!outside.join("linked.txt").exists());
        f.make("Downloads/plain", "a file");
        assert_eq!(
            mover
                .move_download(&linked, "~/Downloads/plain/sub")
                .reason(),
            "notAFolder"
        );
    }

    #[test]
    fn moves_name_collisions_and_remembers_across_relaunches() {
        let f = Fixture::new();
        let mover = f.mover();
        let path = f.finished(&mover, "report.pdf", "first");
        #[cfg(target_os = "macos")]
        {
            let c = std::ffi::CString::new(path.as_str()).expect("path");
            let key = c"com.apple.quarantine";
            let value = b"0083;00000000;Ardia;";
            unsafe {
                libc::setxattr(
                    c.as_ptr(),
                    key.as_ptr(),
                    value.as_ptr().cast(),
                    value.len(),
                    0,
                    0,
                )
            };
        }
        let result = mover.move_download(&path, "~/Downloads/Sorted/2026");
        let moved = f.at("Downloads/Sorted/2026/report.pdf");
        assert_eq!(result.reason(), "ok");
        assert_eq!(result.landed(), Some(moved.as_str()));
        assert_eq!(text(&moved), "first");
        assert!(!exists(&path));
        #[cfg(target_os = "macos")]
        {
            let c = std::ffi::CString::new(moved.as_str()).expect("path");
            let size = unsafe {
                libc::getxattr(
                    c.as_ptr(),
                    c"com.apple.quarantine".as_ptr(),
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                )
            };
            assert!(size > 0);
        }
        match &result {
            MoveResult::Moved {
                event: Some(event), ..
            } => {
                assert_eq!(event.path, moved);
                assert_eq!(event.filename, "report.pdf");
            }
            other => panic!("{other:?}"),
        }

        let second = f.finished(&mover, "report.pdf", "second");
        let again = mover.move_download(&second, "~/Downloads/Sorted/2026/");
        assert_eq!(
            again.landed(),
            Some(f.at("Downloads/Sorted/2026/report (1).pdf").as_str())
        );
        assert_eq!(text(&moved), "first");
        assert_eq!(text(again.landed().unwrap_or_default()), "second");

        let tarball = f.finished(&mover, "site.tar.gz", "one");
        mover.move_download(&tarball, "~/Downloads/Sorted");
        let tarball2 = f.finished(&mover, "site.tar.gz", "two");
        let landed = mover.move_download(&tarball2, "~/Downloads/Sorted");
        assert_eq!(
            last_component(landed.landed().unwrap_or_default()),
            "site (1).tar.gz"
        );

        let stale = mover.note_download_event(DownloadItem {
            id: "unknown".into(),
            path: "/nowhere".into(),
            ..DownloadItem::default()
        });
        assert_eq!(stale.path, "/nowhere");
        let moved_id = format!("d{}", f.next_id.get() - 2);
        let replay = |m: &DownloadMover| {
            m.note_download_event(DownloadItem {
                id: moved_id.clone(),
                path: second.clone(),
                state: "finished".into(),
                ..DownloadItem::default()
            })
            .path
        };
        assert_eq!(Some(replay(&mover).as_str()), again.landed());
        assert_eq!(Some(replay(&f.mover()).as_str()), again.landed());
        assert_eq!(
            again.to_value(),
            json!({ "ok": true, "path": again.landed().unwrap_or_default() })
        );
    }

    #[test]
    fn a_swapped_or_missing_file_is_left_alone() {
        let f = Fixture::new();
        let mover = f.mover();
        let path = f.finished(&mover, "swapped.txt", "original");
        std::fs::remove_file(&path).expect("rm");
        f.make("src/swapped.txt", "impostor");
        assert_eq!(
            mover.move_download(&path, "~/Downloads").reason(),
            "changed"
        );
        assert_eq!(text(&path), "impostor");
        let gone = f.finished(&mover, "gone.txt", "x");
        std::fs::remove_file(&gone).expect("rm");
        assert_eq!(
            mover.move_download(&gone, "~/Downloads").reason(),
            "missing"
        );

        let invoice = f.make("src/invoice.pdf", "an impostor another process put there");
        mover.note_download_event(f.event(&invoice, "the bytes the browser downloaded"));
        assert_eq!(
            mover.move_download(&invoice, "~/Downloads/Bills").reason(),
            "changed"
        );
        assert_eq!(text(&invoice), "an impostor another process put there");
        assert!(!exists(&f.at("Downloads/Bills/invoice.pdf")));
        assert_eq!(f.staging_dirs(), 0);
    }

    #[test]
    fn approved_folders_open_only_themselves() {
        let f = Fixture::new();
        let mover = f.mover();
        let path = f.finished(&mover, "finance.csv", "numbers");
        assert_eq!(
            mover.move_download(&path, "~/Docs/Finance").reason(),
            "folderNotAllowed"
        );
        mover.set_approved_folders(&[
            "~/Docs/Finance".into(),
            "/etc".into(),
            "~/../escape".into(),
            "Docs".into(),
        ]);
        assert_eq!(
            mover.move_download(&path, "~/Docs/Finance").reason(),
            "folderMissing"
        );
        assert!(!f.home.join("Docs").exists());
        std::fs::create_dir_all(f.home.join("Docs")).expect("docs");
        assert_eq!(
            mover.move_download(&path, "~/Docs/Finance/2026").reason(),
            "ok"
        );
        assert_eq!(text(&f.at("Docs/Finance/2026/finance.csv")), "numbers");
        let other = f.finished(&mover, "other.csv", "x");
        assert_eq!(
            mover.move_download(&other, "~/Docs").reason(),
            "folderNotAllowed"
        );
        assert_eq!(
            mover.move_download(&other, "~/etc").reason(),
            "folderNotAllowed"
        );
        mover.set_approved_folders(&[]);
        assert_eq!(
            mover.move_download(&other, "~/Docs/Finance").reason(),
            "folderNotAllowed"
        );
    }

    #[test]
    fn a_file_swapped_during_the_move_is_kept_aside() {
        let f = Fixture::new();
        let mover = f.mover();
        let before = f.finished(&mover, "before-claim.txt", "genuine");
        std::fs::remove_file(&before).expect("rm");
        f.make("src/before-claim.txt", "swapped in before the claim");
        assert_eq!(
            mover.move_download(&before, "~/Downloads/Bills").reason(),
            "changed"
        );
        assert_eq!(text(&before), "swapped in before the claim");
        assert_eq!(f.staging_dirs(), 0);

        let after = f.finished(&mover, "after-check.txt", "genuine bytes");
        mover.set_step_hook(hook(|step, staging| {
            if step != "verified" {
                return;
            }
            let staged = format!("{staging}/after-check.txt");
            std::fs::rename(&staged, format!("{staging}/hidden-away")).expect("hide");
            std::fs::write(&staged, "swapped in after the check").expect("swap");
        }));
        let result = mover.move_download(&after, "~/Downloads/Bills");
        mover.set_step_hook(None);
        assert_eq!(result.reason(), "changed");
        assert!(!exists(&f.at("Downloads/Bills/after-check.txt")));
        let staging = staged_of(&result);
        assert!(!staging.is_empty() && exists(&staging));
        assert_eq!(text(&format!("{staging}/hidden-away")), "genuine bytes");
        assert_eq!(
            text(&format!("{staging}/not-after-check.txt")),
            "swapped in after the check"
        );
        std::fs::remove_dir_all(&staging).expect("rm");

        let blocked = f.finished(&mover, "blocked.txt", "genuine");
        let source = f.source.clone();
        mover.set_step_hook(hook(move |step, staging| {
            if step != "claimed" {
                return;
            }
            use std::io::Write;
            let mut staged = std::fs::OpenOptions::new()
                .append(true)
                .open(format!("{staging}/blocked.txt"))
                .expect("open");
            staged.write_all(b" and tampered").expect("append");
            std::fs::write(source.join("blocked.txt"), "something new at the old name")
                .expect("blocker");
        }));
        let result = mover.move_download(&blocked, "~/Downloads/Bills");
        mover.set_step_hook(None);
        assert_eq!(result.reason(), "changed");
        assert_eq!(text(&blocked), "something new at the old name");
        let staged = staged_of(&result);
        assert_eq!(last_component(&staged), "blocked.txt");
        assert_eq!(text(&staged), "genuine and tampered");
        assert!(!exists(&f.at("Downloads/Bills/blocked.txt")));
        let staging_dir = Path::new(&staged).parent().expect("dir").to_owned();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&staging_dir)
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        std::fs::remove_dir_all(&staging_dir).expect("rm");

        let clean = f.finished(&mover, "clean.txt", "clean");
        assert_eq!(
            mover.move_download(&clean, "~/Downloads/Bills").reason(),
            "ok"
        );
        assert_eq!(f.staging_dirs(), 0);
    }

    #[test]
    fn hard_links_are_refused_before_and_after_the_check() {
        let f = Fixture::new();
        let mover = f.mover();
        let before = f.finished(&mover, "linked-before.txt", "two names");
        let other = f.at("elsewhere-link.txt");
        std::fs::hard_link(&before, &other).expect("link");
        assert_eq!(
            mover.move_download(&before, "~/Downloads/Linked").reason(),
            "linked"
        );
        assert_eq!(text(&before), "two names");
        assert_eq!(f.staging_dirs(), 0);
        std::fs::remove_file(&other).expect("rm");

        let after = f.finished(&mover, "linked-after.txt", "linked later");
        let target = f.at("later-link.txt");
        mover.set_step_hook(hook(move |step, staging| {
            if step == "verified" {
                std::fs::hard_link(format!("{staging}/linked-after.txt"), &target).expect("link");
            }
        }));
        let result = mover.move_download(&after, "~/Downloads/Linked");
        mover.set_step_hook(None);
        assert_eq!(result.reason(), "linked");
        assert_eq!(text(&after), "linked later");
        assert!(!exists(&f.at("Downloads/Linked/linked-after.txt")));
        assert_eq!(f.staging_dirs(), 0);
    }

    #[test]
    fn an_impostor_that_cannot_be_pulled_back_is_reported_as_a_stray() {
        let f = Fixture::new();
        let mover = f.mover();
        let path = f.finished(&mover, "stray.txt", "genuine stray");
        mover.set_step_hook(hook(|step, staging| {
            if step != "verified" {
                return;
            }
            let staged = format!("{staging}/stray.txt");
            std::fs::rename(&staged, format!("{staging}/kept")).expect("keep");
            std::fs::write(&staged, "impostor").expect("impostor");
            std::fs::write(format!("{staging}/not-stray.txt"), "blocker").expect("blocker");
        }));
        let result = mover.move_download(&path, "~/Downloads/Strays");
        mover.set_step_hook(None);
        assert_eq!(result.reason(), "changed");
        let stray = f.at("Downloads/Strays/stray.txt");
        let staged = staged_of(&result);
        match &result {
            MoveResult::Failed { stray_path, .. } => {
                assert_eq!(stray_path.as_deref(), Some(stray.as_str()))
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(text(&stray), "impostor");
        assert_eq!(text(&format!("{staged}/kept")), "genuine stray");
        let value = result.to_value();
        assert_eq!(value["ok"], json!(false));
        assert_eq!(value["strayPath"], json!(stray));
        assert_eq!(value["stagedPath"], json!(staged));
    }

    #[test]
    fn a_renamed_staging_folder_is_still_reported() {
        let f = Fixture::new();
        let mover = f.mover();
        let path = f.finished(&mover, "renamed.txt", "genuine");
        let renamed = f.source.join("renamed-staging");
        let (source, target) = (f.source.clone(), renamed.clone());
        mover.set_step_hook(hook(move |step, staging| {
            if step != "claimed" {
                return;
            }
            use std::io::Write;
            let mut staged = std::fs::OpenOptions::new()
                .append(true)
                .open(format!("{staging}/renamed.txt"))
                .expect("open");
            staged.write_all(b"!").expect("append");
            std::fs::write(source.join("renamed.txt"), "blocker").expect("blocker");
            std::fs::rename(staging, &target).expect("rename");
        }));
        let result = mover.move_download(&path, "~/Downloads/Bills");
        mover.set_step_hook(None);
        let expected = renamed.join("renamed.txt").to_string_lossy().into_owned();
        assert_eq!(staged_of(&result), expected);
        assert_eq!(text(&expected), "genuine!");
        let rewritten = mover.note_download_event(DownloadItem {
            id: f.last_id(),
            path,
            ..DownloadItem::default()
        });
        assert_eq!(rewritten.path, expected);
    }

    fn crash_at(
        f: &Fixture,
        mover: &Arc<DownloadMover>,
        name: &str,
        body: &str,
        at: &'static str,
    ) -> String {
        let path = f.finished(mover, name, body);
        let (reached, wait_reached) = mpsc::channel::<()>();
        let (never, wait_never) = mpsc::channel::<()>();
        let wait_never = Mutex::new(wait_never);
        let reached = Mutex::new(reached);
        mover.set_step_hook(hook(move |step, _| {
            if step != at {
                return;
            }
            let _ = reached.lock().send(());
            let _ = wait_never.lock().recv();
        }));
        std::mem::forget(never);
        let worker = mover.clone();
        let moving = path.clone();
        std::thread::spawn(move || {
            worker.move_download(&moving, "~/Downloads/Crash");
        });
        wait_reached
            .recv_timeout(Duration::from_secs(30))
            .expect("the move reached its step");
        path
    }

    fn journal_with(f: &Fixture, id: &str, entry: Value) {
        std::fs::write(
            &f.store,
            json!({ "moved": [], "journal": { id: entry } }).to_string(),
        )
        .expect("store");
    }

    #[test]
    fn journal_recovery_never_trusts_a_staged_file_that_changed() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        let staging = f.source.join(format!("{STAGING_PREFIX}0000000000000001"));
        std::fs::create_dir_all(&staging).expect("staging");
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o700)).expect("mode");
        std::fs::write(staging.join("a.txt"), "tampered").expect("staged");
        let source = f.source.join("a.txt").to_string_lossy().into_owned();
        journal_with(
            &f,
            "j1",
            json!({
                "source": source,
                "staging": staging.to_string_lossy(),
                "name": "a.txt",
                "sha256": hex_sha(b"original"),
                "size": 8,
                "folder": "~/Downloads/Crash",
            }),
        );
        let mover = f.mover();
        assert!(
            !exists(&source),
            "a changed file never comes back as the download"
        );
        let reported = mover.note_download_event(DownloadItem {
            id: "j1".into(),
            path: source.clone(),
            ..DownloadItem::default()
        });
        assert_eq!(reported.path, source);
        assert!(f.journal_empty());
    }

    #[test]
    fn journal_recovery_never_follows_a_linked_folder_or_an_odd_entry() {
        let f = Fixture::new();
        let outside = f.home.join("outside");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(outside.join("p.txt"), "landed").expect("file");
        std::os::unix::fs::symlink(&outside, f.home.join("Downloads/Link")).expect("link");
        let source = f.source.join("p.txt").to_string_lossy().into_owned();
        std::fs::create_dir_all(&f.source).expect("src");
        journal_with(
            &f,
            "j2",
            json!({
                "source": source,
                "staging": f.source.join(format!("{STAGING_PREFIX}0000000000000002")).to_string_lossy(),
                "name": "p.txt",
                "sha256": hex_sha(b"landed"),
                "size": 6,
                "folder": "~/Downloads/Link",
                "placed": f.at("Downloads/Link/p.txt"),
            }),
        );
        let mover = f.mover();
        let reported = mover.note_download_event(DownloadItem {
            id: "j2".into(),
            path: source.clone(),
            ..DownloadItem::default()
        });
        assert_eq!(
            reported.path, source,
            "a placed file behind a link isn't ours"
        );
        let elsewhere = f.home.join("elsewhere");
        std::fs::create_dir_all(elsewhere.join(format!("{STAGING_PREFIX}3"))).expect("dir");
        journal_with(
            &f,
            "j3",
            json!({
                "source": f.at("src/q.txt"),
                "staging": elsewhere.join(format!("{STAGING_PREFIX}3")).to_string_lossy(),
                "name": "other.txt",
                "sha256": hex_sha(b"x"),
                "size": 1,
            }),
        );
        let mover = f.mover();
        assert!(!exists(&f.at("src/q.txt")));
        assert!(!exists(&f.at("src/other.txt")));
        assert!(f.journal_empty());
        drop(mover);
    }

    #[test]
    fn a_crash_mid_move_is_put_right_on_the_next_start() {
        let f = Fixture::new();
        let mover = Arc::new(f.mover());
        let freed = crash_at(&f, &mover, "crash-free.txt", "put back", "claimed");
        let restarted = Arc::new(f.mover());
        assert_eq!(text(&freed), "put back");
        assert_eq!(f.staging_dirs(), 0);
        assert!(f.journal_empty());

        let taken = crash_at(&f, &restarted, "crash-taken.txt", "still mine", "claimed");
        let taken_id = f.last_id();
        f.make("src/crash-taken.txt", "someone else");
        let again = Arc::new(f.mover());
        let reported = again
            .note_download_event(DownloadItem {
                id: taken_id,
                path: taken.clone(),
                ..DownloadItem::default()
            })
            .path;
        let prefix = f.source.join(STAGING_PREFIX).to_string_lossy().into_owned();
        assert!(reported.starts_with(&prefix), "{reported}");
        assert_eq!(text(&reported), "still mine");
        assert_eq!(text(&taken), "someone else");
        std::fs::remove_dir_all(Path::new(&reported).parent().expect("dir")).expect("rm");

        let placed = crash_at(&f, &again, "crash-placed.txt", "landed", "placed");
        let placed_id = f.last_id();
        let last = f.mover();
        let landed = f.at("Downloads/Crash/crash-placed.txt");
        let committed = last.note_download_event(DownloadItem {
            id: placed_id,
            path: placed,
            ..DownloadItem::default()
        });
        assert_eq!(committed.path, landed);
        assert_eq!(text(&landed), "landed");
        assert_eq!(f.staging_dirs(), 0);
    }

    #[test]
    fn a_crash_right_after_the_final_rename_still_finds_the_moved_file() {
        let f = Fixture::new();
        let mover = Arc::new(f.mover());
        let earlier = f.make("Downloads/Crash/renamed.txt", "landed twice");
        let moving = crash_at(&f, &mover, "renamed.txt", "landed twice", "renamed");
        let id = f.last_id();
        let landed = f.at("Downloads/Crash/renamed (1).txt");
        assert_eq!(text(&landed), "landed twice");
        assert!(!exists(&moving));
        mover.remember_move("older", "/elsewhere/renamed.txt", &earlier);
        let (restarted, journal) = DownloadMover::open(f.home.clone(), Some(f.store.clone()));
        let relocated = restarted.recover(journal);
        assert_eq!(relocated, vec![(id.clone(), landed.clone())]);
        let reported = restarted.note_download_event(DownloadItem {
            id,
            path: moving,
            ..DownloadItem::default()
        });
        assert_eq!(reported.path, landed);
        assert_eq!(f.staging_dirs(), 0);
        assert!(f.journal_empty());
    }

    #[test]
    fn recovery_never_follows_a_source_folder_swapped_for_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        let real = f.home.join("real");
        let staging = real.join(format!("{STAGING_PREFIX}00000000000000aa"));
        std::fs::create_dir_all(&staging).expect("staging");
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o700)).expect("mode");
        std::fs::write(staging.join("s.txt"), "original").expect("staged");
        std::os::unix::fs::symlink(&real, &f.source).expect("swapped for a link");
        let journaled = f.source.join(format!("{STAGING_PREFIX}00000000000000aa"));
        journal_with(
            &f,
            "j9",
            json!({
                "source": f.source.join("s.txt").to_string_lossy(),
                "staging": journaled.to_string_lossy(),
                "name": "s.txt",
                "sha256": hex_sha(b"original"),
                "size": 8,
                "folder": "~/Downloads/Crash",
            }),
        );
        let _mover = f.mover();
        assert!(!exists(&real.join("s.txt").to_string_lossy()));
        assert_eq!(text(&staging.join("s.txt").to_string_lossy()), "original");
        assert!(f.journal_empty());
    }

    #[test]
    fn recovery_reports_where_each_interrupted_download_now_is() {
        let f = Fixture::new();
        let mover = Arc::new(f.mover());
        let freed = crash_at(&f, &mover, "back.txt", "put back", "claimed");
        let placed = crash_at(&f, &mover, "kept.txt", "landed", "placed");
        let placed_id = f.last_id();
        let (restarted, journal) = DownloadMover::open(f.home.clone(), Some(f.store.clone()));
        let relocated = restarted.recover(journal);
        assert_eq!(
            relocated,
            vec![(placed_id, f.at("Downloads/Crash/kept.txt"))],
            "a download put back where it was needs no change"
        );
        assert_eq!(text(&freed), "put back");
        assert!(!exists(&placed));
    }

    #[test]
    fn noting_events_never_waits_for_a_move_in_progress() {
        let f = Fixture::new();
        let mover = Arc::new(f.mover());
        let body = vec![7u8; 8 << 20];
        let path = f.source.join("large.bin");
        std::fs::create_dir_all(&f.source).expect("src");
        std::fs::write(&path, &body).expect("write");
        let path = path.to_string_lossy().into_owned();
        mover.note_download_event(DownloadItem {
            id: "large".into(),
            path: path.clone(),
            state: "finished".into(),
            sha256: Some(hex_sha(&body)),
            received: body.len() as f64,
            ..DownloadItem::default()
        });
        let (claimed, wait_claimed) = mpsc::channel::<()>();
        let (proceed, wait_proceed) = mpsc::channel::<()>();
        let (claimed, wait_proceed) = (Mutex::new(claimed), Mutex::new(wait_proceed));
        mover.set_step_hook(hook(move |step, _| {
            if step == "claimed" {
                let _ = claimed.lock().send(());
                let _ = wait_proceed.lock().recv_timeout(Duration::from_secs(30));
            }
        }));
        let worker = mover.clone();
        let handle = std::thread::spawn(move || worker.move_download(&path, "~/Downloads/Large"));
        wait_claimed
            .recv_timeout(Duration::from_secs(30))
            .expect("claimed");
        let start = Instant::now();
        mover.note_download_event(DownloadItem {
            id: "meanwhile".into(),
            path: "/elsewhere".into(),
            state: "downloading".into(),
            ..DownloadItem::default()
        });
        let waited = start.elapsed();
        proceed.send(()).expect("proceed");
        let result = handle.join().expect("join");
        mover.set_step_hook(None);
        assert!(waited < Duration::from_millis(50), "{waited:?}");
        assert_eq!(result.reason(), "ok");
    }

    #[test]
    fn safe_file_names_drop_controls_and_fit_the_limit() {
        assert_eq!(safe_file_name(".hidden"), "hidden");
        assert_eq!(safe_file_name("a/b:c.txt"), "a_b_c.txt");
        assert_eq!(safe_file_name("in\u{202E}gnp.exe"), "ingnp.exe");
        assert_eq!(safe_file_name("tab\there\n.txt"), "tabhere.txt");
        assert_eq!(safe_file_name(" .. "), "download");
        let long = format!("{}.pdf", "é".repeat(400));
        let cut = safe_file_name(&long);
        assert!(cut.len() <= 255);
        assert!(cut.ends_with(".pdf"));
        assert_eq!(name_with_suffix("site.tar.gz", " (1)"), "site (1).tar.gz");
    }

    #[test]
    fn a_move_made_elsewhere_is_followed_by_later_moves() {
        let f = Fixture::new();
        let mover = f.mover();
        let from = f.make("src/armed.bin", "armed bytes");
        let mut event = f.event(&from, "armed bytes");
        event.id = "armed".into();
        mover.note_download_event(event);
        let placed = f.at("elsewhere/armed.bin");
        std::fs::create_dir_all(f.home.join("elsewhere")).expect("dir");
        std::fs::rename(&from, &placed).expect("rename");
        mover.remember_move("armed", &from, &placed);
        let moved = mover.move_download(&placed, "~/Downloads/Sorted");
        assert_eq!(moved.reason(), "ok");
        let replayed = mover.note_download_event(DownloadItem {
            id: "armed".into(),
            path: from,
            state: "finished".into(),
            ..DownloadItem::default()
        });
        assert_eq!(Some(replayed.path.as_str()), moved.landed());
        assert_eq!(replayed.filename, "armed.bin");
    }
}
