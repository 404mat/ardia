use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const MARKER_FILE: &str = "linux-webui-imported.json";
pub const DOCUMENTS_DIR: &str = "Ardia";
pub const HOST_PROFILE: &str = "Default";
pub const WEBUI_SESSION: &str = "linux-session.json";
pub const SESSION: &str = "session.json";
pub const STAGING_PREFIX: &str = ".linux-webui-import-";
pub const KEPT_ASIDE_PREFIX: &str = "before-linux-webui-import-";
pub const LEFT_BEHIND: &[&str] = &["shell-recovery.json", "shell-recovery-previous.json"];
pub const MAX_FILES: usize = 512;
pub const MAX_FILE: u64 = 64 * 1024 * 1024;
pub const MAX_TOTAL: u64 = 512 * 1024 * 1024;
pub const MAX_NAME: usize = 128;
pub const IMPORTS: &str = "linux_webui_imports";
pub const IMPORT_FAILURES: &str = "linux_webui_import_failures";

#[derive(Debug, PartialEq, Eq)]
pub enum Imported {
    AlreadyImported,
    NothingToImport,
    Done {
        files: usize,
        kept_aside: Option<PathBuf>,
    },
}

pub fn documents_of(engine_dir: &Path) -> PathBuf {
    engine_dir.join(HOST_PROFILE).join(DOCUMENTS_DIR)
}

fn regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file())
}

fn real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir())
}

fn importable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('.')
        && !name.ends_with(".tmp")
        && !LEFT_BEHIND.contains(&name)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

pub fn target_name(name: &str) -> &str {
    if name == WEBUI_SESSION { SESSION } else { name }
}

fn open_regular(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other(format!(
            "{} isn't a regular file",
            path.display()
        )));
    }
    Ok(file)
}

fn create_new(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW).mode(0o600);
    }
    options.open(path)
}

fn sync_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    std::fs::File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn listing(source: &Path) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !importable(&name) || !entry.file_type()?.is_file() {
            continue;
        }
        names.push(name);
        if names.len() > MAX_FILES {
            return Err(std::io::Error::other(format!(
                "{} holds more than {MAX_FILES} documents",
                source.display()
            )));
        }
    }
    names.sort();
    Ok(names)
}

fn copy_bounded(from: &Path, to: &Path, budget: &mut u64) -> std::io::Result<()> {
    let source = open_regular(from)?;
    let mut limited = source.take(MAX_FILE.min(*budget) + 1);
    let mut copy = create_new(to)?;
    let copied = std::io::copy(&mut limited, &mut copy)?;
    if copied > MAX_FILE || copied > *budget {
        return Err(std::io::Error::other(format!(
            "{} is larger than an import carries",
            from.display()
        )));
    }
    *budget -= copied;
    copy.flush()?;
    copy.sync_all()
}

fn clear_stale_staging(data_dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(data_dir)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(STAGING_PREFIX))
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

type Rename<'a> = &'a dyn Fn(&Path, &Path) -> std::io::Result<()>;

fn marker_staging(data_dir: &Path) -> PathBuf {
    data_dir.join(format!("{STAGING_PREFIX}marker"))
}

fn write_marker(
    data_dir: &Path,
    marker: &serde_json::Value,
    rename: Rename<'_>,
) -> std::io::Result<()> {
    let staging = marker_staging(data_dir);
    let _ = std::fs::remove_file(&staging);
    {
        let mut file = create_new(&staging)?;
        file.write_all(&serde_json::to_vec_pretty(marker)?)?;
        file.sync_all()?;
    }
    rename(&staging, &data_dir.join(MARKER_FILE))?;
    sync_dir(data_dir)
}

pub fn imported(data_dir: &Path) -> bool {
    regular_file(&data_dir.join(MARKER_FILE))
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

#[derive(Default)]
struct Applied {
    backups_made: Option<PathBuf>,
    aside: Option<PathBuf>,
    moved_aside: Vec<String>,
    moved_in: Vec<String>,
}

impl Applied {
    fn undo(&self, data_dir: &Path, staging: &Path) -> Result<(), String> {
        let mut problems = Vec::new();
        let mut step = |what: String, done: std::io::Result<()>| {
            if let Err(problem) = done
                && problem.kind() != std::io::ErrorKind::NotFound
            {
                problems.push(format!("{what}: {problem}"));
            }
        };
        step(
            format!("removing {}", data_dir.join(MARKER_FILE).display()),
            std::fs::remove_file(data_dir.join(MARKER_FILE)),
        );
        step(
            format!("removing {}", marker_staging(data_dir).display()),
            std::fs::remove_file(marker_staging(data_dir)),
        );
        for name in self.moved_in.iter().rev() {
            step(
                format!("taking {name} back out"),
                std::fs::rename(data_dir.join(name), staging.join(name)),
            );
        }
        if let Some(aside) = &self.aside {
            for name in self.moved_aside.iter().rev() {
                step(
                    format!("putting {name} back"),
                    std::fs::rename(aside.join(name), data_dir.join(name)),
                );
            }
            step(
                format!("removing {}", aside.display()),
                std::fs::remove_dir(aside),
            );
        }
        if let Some(backups) = &self.backups_made {
            step(
                format!("removing {}", backups.display()),
                std::fs::remove_dir(backups),
            );
        }
        step(
            format!("syncing {}", data_dir.display()),
            sync_dir(data_dir),
        );
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }
}

pub fn import(engine_dir: &Path, data_dir: &Path, stamp: u128) -> Result<Imported, Failure> {
    import_with(engine_dir, data_dir, stamp, &|from, to| {
        std::fs::rename(from, to)
    })
}

fn import_with(
    engine_dir: &Path,
    data_dir: &Path,
    stamp: u128,
    rename: Rename<'_>,
) -> Result<Imported, Failure> {
    if imported(data_dir) {
        return Ok(Imported::AlreadyImported);
    }
    let source = documents_of(engine_dir);
    if !real_dir(&source) || !regular_file(&source.join(WEBUI_SESSION)) {
        return Ok(Imported::NothingToImport);
    }
    let names = listing(&source).map_err(Failure::Untouched)?;
    let staging = data_dir.join(format!("{STAGING_PREFIX}{stamp}"));
    let staged = (|| {
        std::fs::create_dir_all(data_dir)?;
        clear_stale_staging(data_dir)?;
        std::fs::create_dir(&staging)?;
        let mut budget = MAX_TOTAL;
        for name in &names {
            copy_bounded(
                &source.join(name),
                &staging.join(target_name(name)),
                &mut budget,
            )?;
        }
        sync_dir(&staging)
    })();
    if let Err(problem) = staged {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(Failure::Untouched(problem));
    }
    let targets: Vec<&str> = names.iter().map(|name| target_name(name)).collect();
    let mut applied = Applied::default();
    let done = apply(
        data_dir,
        &staging,
        &targets,
        stamp,
        &source,
        rename,
        &mut applied,
    );
    match done {
        Ok(kept_aside) => {
            let _ = std::fs::remove_dir_all(&staging);
            Ok(Imported::Done {
                files: targets.len(),
                kept_aside,
            })
        }
        Err(problem) => {
            let undone = applied.undo(data_dir, &staging);
            let _ = std::fs::remove_dir_all(&staging);
            match undone {
                Ok(()) => Err(Failure::Untouched(problem)),
                Err(undo) => Err(Failure::Stranded { problem, undo }),
            }
        }
    }
}

fn apply(
    data_dir: &Path,
    staging: &Path,
    targets: &[&str],
    stamp: u128,
    source: &Path,
    rename: Rename<'_>,
    applied: &mut Applied,
) -> std::io::Result<Option<PathBuf>> {
    let in_the_way: Vec<&str> = targets
        .iter()
        .copied()
        .filter(|name| std::fs::symlink_metadata(data_dir.join(name)).is_ok())
        .collect();
    if !in_the_way.is_empty() {
        let backups = data_dir.join(crate::adopt::BACKUPS_DIR);
        if !real_dir(&backups) {
            std::fs::create_dir(&backups)?;
            applied.backups_made = Some(backups.clone());
        }
        let aside = backups.join(format!("{KEPT_ASIDE_PREFIX}{stamp}"));
        std::fs::create_dir(&aside)?;
        applied.aside = Some(aside.clone());
        for name in &in_the_way {
            rename(&data_dir.join(name), &aside.join(name))?;
            applied.moved_aside.push((*name).to_owned());
        }
        sync_dir(&aside)?;
        sync_dir(&backups)?;
    }
    for name in targets {
        rename(&staging.join(name), &data_dir.join(name))?;
        applied.moved_in.push((*name).to_owned());
    }
    sync_dir(data_dir)?;
    let kept_aside = applied.aside.clone();
    write_marker(
        data_dir,
        &serde_json::json!({
            "version": 1,
            "importedAt": stamp as u64,
            "from": source.to_string_lossy(),
            "files": targets,
            "keptAside": kept_aside.as_ref().and_then(|aside| aside.strip_prefix(data_dir).ok()).map(|aside| aside.to_string_lossy().into_owned()),
            "app": crate::cli::current_app_version(),
        }),
        rename,
    )?;
    Ok(kept_aside)
}

pub fn import_for_start(config: &crate::cli::LaunchConfig) -> Result<(), String> {
    let Some(engine_dir) = config.kept_engine_dir.as_deref() else {
        return Ok(());
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    let counted = |field: &'static str| {
        if let Some(pending) = crate::adopt::PendingCounts::for_start(&config.data_dir)
            && let Err(problem) = pending.record(field)
        {
            log::warn!("couldn't keep the {field} count: {problem}");
        }
    };
    let source = documents_of(engine_dir);
    match import(engine_dir, &config.data_dir, stamp) {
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
        Err(stranded) => {
            counted(IMPORT_FAILURES);
            Err(format!(
                "Ardia didn't start because carrying the earlier Linux app's documents over from {} into {} stopped halfway: {stranded}",
                source.display(),
                config.data_dir.display()
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webui_profile(files: &[(&str, &str)]) -> tempfile::TempDir {
        let engine = tempfile::tempdir().unwrap();
        std::fs::write(engine.path().join("Local State"), "{}").unwrap();
        let documents = documents_of(engine.path());
        std::fs::create_dir_all(&documents).unwrap();
        for (name, body) in files {
            std::fs::write(documents.join(name), body).unwrap();
        }
        engine
    }

    fn read(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name)).unwrap()
    }

    const SESSION_TABLES: &str = r#"{"version":11,"windows":{"w1":{"id":"w1"}},"tabs":{"t1":{"id":"t1","url":"https://example.com/"}}}"#;

    #[test]
    fn the_earlier_linux_apps_documents_become_this_apps_and_the_session_is_renamed() {
        let engine = webui_profile(&[
            (WEBUI_SESSION, SESSION_TABLES),
            ("onboarding.json", r#"{"done":true}"#),
            ("live.canonical.json", r#"{"payload":{}}"#),
            ("sync-state.nns", "state"),
            ("shell-recovery.json", "{}"),
            (".hidden.json", "{}"),
        ]);
        let data = tempfile::tempdir().unwrap();
        let result = import(engine.path(), data.path(), 7).unwrap();
        assert_eq!(
            result,
            Imported::Done {
                files: 4,
                kept_aside: None
            }
        );
        assert_eq!(read(data.path(), SESSION), SESSION_TABLES);
        assert_eq!(read(data.path(), "onboarding.json"), r#"{"done":true}"#);
        assert_eq!(
            read(data.path(), "live.canonical.json"),
            r#"{"payload":{}}"#
        );
        assert_eq!(read(data.path(), "sync-state.nns"), "state");
        assert!(!data.path().join(WEBUI_SESSION).exists());
        assert!(!data.path().join("shell-recovery.json").exists());
        assert!(!data.path().join(".hidden.json").exists());
        assert!(imported(data.path()));
        let marker: serde_json::Value =
            serde_json::from_str(&read(data.path(), MARKER_FILE)).unwrap();
        assert_eq!(marker["files"].as_array().unwrap().len(), 4);
        assert!(marker["keptAside"].is_null());
        assert_eq!(
            read(&documents_of(engine.path()), WEBUI_SESSION),
            SESSION_TABLES
        );
        assert!(std::fs::read_dir(data.path()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(STAGING_PREFIX)
        }));
    }

    #[test]
    fn a_fresh_start_of_the_new_app_is_kept_aside_not_lost_and_the_import_runs_once() {
        let engine = webui_profile(&[
            (WEBUI_SESSION, SESSION_TABLES),
            ("onboarding.json", r#"{"done":true}"#),
        ]);
        let data = tempfile::tempdir().unwrap();
        std::fs::write(data.path().join(SESSION), r#"{"version":11,"fresh":true}"#).unwrap();
        std::fs::write(data.path().join("onboarding.json"), r#"{"fresh":true}"#).unwrap();
        std::fs::write(data.path().join("downloads.json"), "[]").unwrap();
        let Imported::Done { files, kept_aside } = import(engine.path(), data.path(), 9).unwrap()
        else {
            panic!("the import must run over a fresh start");
        };
        assert_eq!(files, 2);
        let aside = kept_aside.unwrap();
        assert_eq!(
            aside,
            data.path()
                .join(crate::adopt::BACKUPS_DIR)
                .join(format!("{KEPT_ASIDE_PREFIX}9"))
        );
        assert_eq!(read(&aside, SESSION), r#"{"version":11,"fresh":true}"#);
        assert_eq!(read(&aside, "onboarding.json"), r#"{"fresh":true}"#);
        assert_eq!(read(data.path(), SESSION), SESSION_TABLES);
        assert_eq!(read(data.path(), "downloads.json"), "[]");
        std::fs::write(data.path().join(SESSION), r#"{"version":11,"later":true}"#).unwrap();
        assert_eq!(
            import(engine.path(), data.path(), 10).unwrap(),
            Imported::AlreadyImported
        );
        assert_eq!(read(data.path(), SESSION), r#"{"version":11,"later":true}"#);
    }

    #[test]
    fn a_profile_without_a_saved_session_imports_nothing_and_leaves_no_marker() {
        let engine = webui_profile(&[("onboarding.json", "{}")]);
        let data = tempfile::tempdir().unwrap();
        assert_eq!(
            import(engine.path(), data.path(), 1).unwrap(),
            Imported::NothingToImport
        );
        assert!(!imported(data.path()));
        assert_eq!(std::fs::read_dir(data.path()).unwrap().count(), 0);
        let none = tempfile::tempdir().unwrap();
        assert_eq!(
            import(&none.path().join("missing"), data.path(), 1).unwrap(),
            Imported::NothingToImport
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_document_that_cant_be_read_leaves_both_folders_as_they_were_and_the_next_start_retries() {
        use std::os::unix::fs::PermissionsExt;
        let engine = webui_profile(&[
            (WEBUI_SESSION, SESSION_TABLES),
            ("zz-unreadable.json", "{}"),
        ]);
        let blocked = documents_of(engine.path()).join("zz-unreadable.json");
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&blocked).is_ok() {
            return;
        }
        let data = tempfile::tempdir().unwrap();
        std::fs::write(data.path().join(SESSION), "mine").unwrap();
        assert!(import(engine.path(), data.path(), 3).is_err());
        assert_eq!(read(data.path(), SESSION), "mine");
        assert!(!imported(data.path()));
        assert!(!data.path().join(crate::adopt::BACKUPS_DIR).exists());
        assert_eq!(std::fs::read_dir(data.path()).unwrap().count(), 1);
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(
            import(engine.path(), data.path(), 4).unwrap(),
            Imported::Done { files: 2, .. }
        ));
        assert_eq!(read(data.path(), SESSION), SESSION_TABLES);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_document_is_not_followed() {
        let engine = webui_profile(&[(WEBUI_SESSION, SESSION_TABLES)]);
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "outside").unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret"),
            documents_of(engine.path()).join("linked.json"),
        )
        .unwrap();
        let data = tempfile::tempdir().unwrap();
        assert!(matches!(
            import(engine.path(), data.path(), 5).unwrap(),
            Imported::Done { files: 1, .. }
        ));
        assert!(!data.path().join("linked.json").exists());
    }

    #[test]
    fn a_staging_folder_left_by_a_killed_start_is_cleared_first() {
        let engine = webui_profile(&[(WEBUI_SESSION, SESSION_TABLES)]);
        let data = tempfile::tempdir().unwrap();
        let stale = data.path().join(format!("{STAGING_PREFIX}1"));
        std::fs::create_dir(&stale).unwrap();
        std::fs::write(stale.join(SESSION), "half").unwrap();
        assert!(matches!(
            import(engine.path(), data.path(), 2).unwrap(),
            Imported::Done { files: 1, .. }
        ));
        assert!(!stale.exists());
        assert_eq!(read(data.path(), SESSION), SESSION_TABLES);
    }

    #[test]
    fn a_real_shaped_linux_session_loads_whole_after_the_import() {
        let mut doc: serde_json::Value = serde_json::from_str(include_str!(
            "../../ardia-state/tests/fixtures/session-v11.json"
        ))
        .unwrap();
        let mut rows = 0;
        for key in ["windows", "tabs", "groups", "splits"] {
            let listed = doc[key].as_array().cloned().unwrap_or_default();
            rows += listed.len();
            doc[key] = serde_json::Value::Object(
                listed
                    .into_iter()
                    .map(|row| (row["id"].as_str().unwrap().to_owned(), row))
                    .collect(),
            );
        }
        assert!(rows > 0);
        let engine = webui_profile(&[(WEBUI_SESSION, &doc.to_string())]);
        let data = tempfile::tempdir().unwrap();
        import(engine.path(), data.path(), 6).unwrap();
        let (state, report, _) = ardia_state::store::load_state(
            &ardia_state::persistence::DataDir::new(data.path()),
            ardia_state::persistence::session::LoadOptions::default(),
            1_795_660_000_000,
        );
        assert_eq!(report.dropped_rows, 0);
        assert!(state.persisted.row_tables);
        let saved = state.to_session_value();
        let kept: usize = ["windows", "tabs", "groups", "splits"]
            .iter()
            .map(|key| saved[*key].as_object().map_or(0, |rows| rows.len()))
            .sum();
        assert_eq!(kept, rows);
    }

    fn snapshot(dir: &Path) -> Vec<(String, Option<Vec<u8>>)> {
        let mut seen = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                let relative = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                if path.is_dir() {
                    seen.push((relative, None));
                    folders.push(path);
                } else {
                    seen.push((relative, Some(std::fs::read(&path).unwrap())));
                }
            }
        }
        seen.sort();
        seen
    }

    #[test]
    fn a_failure_at_any_move_or_the_marker_puts_the_folder_back_exactly_and_the_next_start_retries()
    {
        let engine = webui_profile(&[
            (WEBUI_SESSION, SESSION_TABLES),
            ("onboarding.json", r#"{"done":true}"#),
            ("sync-state.nns", "state"),
        ]);
        let renames = 2 + 3 + 1;
        for failing in 1..=renames {
            let data = tempfile::tempdir().unwrap();
            std::fs::write(data.path().join(SESSION), "fresh session").unwrap();
            std::fs::write(data.path().join("onboarding.json"), "fresh onboarding").unwrap();
            std::fs::write(data.path().join("downloads.json"), "[]").unwrap();
            let before = snapshot(data.path());
            let calls = std::cell::Cell::new(0);
            let rename = |from: &Path, to: &Path| {
                calls.set(calls.get() + 1);
                if calls.get() == failing {
                    return Err(std::io::Error::other("the disk filled"));
                }
                std::fs::rename(from, to)
            };
            let result = import_with(engine.path(), data.path(), 11, &rename);
            assert!(
                matches!(result, Err(Failure::Untouched(_))),
                "rename {failing}: {result:?}"
            );
            assert_eq!(
                snapshot(data.path()),
                before,
                "rename {failing} left changes"
            );
            assert!(!imported(data.path()));
            assert!(matches!(
                import(engine.path(), data.path(), 12).unwrap(),
                Imported::Done { files: 3, .. }
            ));
            assert_eq!(read(data.path(), SESSION), SESSION_TABLES);
        }
        assert_eq!(
            read(&documents_of(engine.path()), WEBUI_SESSION),
            SESSION_TABLES
        );
    }

    #[test]
    fn only_plain_document_names_are_carried() {
        assert!(importable("session-backup-1.json"));
        assert!(importable("sync-state.nns"));
        assert!(importable("bangs.txt"));
        assert!(!importable("shell-recovery.json"));
        assert!(!importable(".linux-session.json"));
        assert!(!importable("session.json.tmp"));
        assert!(!importable("a b.json"));
        assert!(!importable(&"x".repeat(MAX_NAME + 1)));
        assert_eq!(target_name(WEBUI_SESSION), SESSION);
        assert_eq!(target_name("onboarding.json"), "onboarding.json");
    }
}
