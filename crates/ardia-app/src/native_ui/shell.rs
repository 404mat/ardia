use std::path::Path;

use super::Trashed;

pub fn move_to_trash(path: &str) -> Trashed {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Trashed::NotMoved;
    }
    os::move_to_trash(path)
}

pub fn open_file_path(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute() && os::open(path)
}

pub fn reveal_path(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute() && os::reveal(path)
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub(crate) mod freedesktop {
    use std::path::PathBuf;

    const KEPT_IN_URIS: &[u8] = b"-_.~/";
    const NAME_ATTEMPTS: u32 = 1000;

    pub(crate) fn percent_encoded(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len());
        for byte in bytes {
            if byte.is_ascii_alphanumeric() || KEPT_IN_URIS.contains(byte) {
                out.push(char::from(*byte));
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    }

    pub(crate) fn file_uri(path_bytes: &[u8]) -> String {
        format!("file://{}", percent_encoded(path_bytes))
    }

    pub(crate) fn trash_info(path_bytes: &[u8], deleted: &str) -> String {
        format!(
            "[Trash Info]\nPath={}\nDeletionDate={deleted}\n",
            percent_encoded(path_bytes)
        )
    }

    pub(crate) fn deletion_date(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> String {
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
    }

    pub(crate) fn trash_name(name: &str, attempt: u32) -> String {
        if attempt == 0 {
            return name.to_owned();
        }
        let number = attempt + 1;
        match name.rfind('.').filter(|dot| *dot > 0) {
            Some(dot) => format!("{}.{number}{}", &name[..dot], &name[dot..]),
            None => format!("{name}.{number}"),
        }
    }

    pub(crate) fn home_trash(
        xdg_data_home: Option<std::ffi::OsString>,
        home: Option<std::ffi::OsString>,
    ) -> Option<PathBuf> {
        let data = xdg_data_home
            .map(PathBuf::from)
            .filter(|data| data.is_absolute())
            .or_else(|| {
                home.map(PathBuf::from)
                    .filter(|home| home.is_absolute())
                    .map(|home| home.join(".local/share"))
            })?;
        Some(data.join("Trash"))
    }

    #[cfg(unix)]
    pub(crate) use on_unix::{local_deletion_date, trash_into};

    #[cfg(unix)]
    mod on_unix {
        use std::io::Write;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
        use std::path::{Path, PathBuf};

        pub(crate) fn local_deletion_date() -> String {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs() as libc::time_t);
            let mut parts: libc::tm = unsafe { std::mem::zeroed() };
            if unsafe { libc::localtime_r(&now, &mut parts) }.is_null() {
                return super::deletion_date(1970, 1, 1, 0, 0, 0);
            }
            super::deletion_date(
                parts.tm_year + 1900,
                (parts.tm_mon + 1) as u32,
                parts.tm_mday as u32,
                parts.tm_hour as u32,
                parts.tm_min as u32,
                parts.tm_sec as u32,
            )
        }

        fn private_folder(path: &Path) -> bool {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path)
                .is_ok()
                && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
        }

        pub(crate) fn trash_into(path: &Path, trash: &Path, deleted: &str) -> Option<PathBuf> {
            let item = std::fs::symlink_metadata(path).ok()?;
            let name = path.file_name()?.to_str()?;
            let (files, info) = (trash.join("files"), trash.join("info"));
            if !private_folder(&files) || !private_folder(&info) {
                return None;
            }
            if std::fs::metadata(trash).ok()?.dev() != item.dev() {
                return None;
            }
            let text = super::trash_info(path.as_os_str().as_bytes(), deleted);
            for attempt in 0..super::NAME_ATTEMPTS {
                let chosen = super::trash_name(name, attempt);
                let info_path = info.join(format!("{chosen}.trashinfo"));
                let created = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                    .open(&info_path);
                let mut written = match created {
                    Ok(file) => file,
                    Err(problem) if problem.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(_) => return None,
                };
                if written.write_all(text.as_bytes()).is_err() {
                    let _ = std::fs::remove_file(&info_path);
                    return None;
                }
                drop(written);
                let landed = files.join(&chosen);
                if std::fs::symlink_metadata(&landed).is_ok() {
                    let _ = std::fs::remove_file(&info_path);
                    continue;
                }
                if std::fs::rename(path, &landed).is_err() {
                    let _ = std::fs::remove_file(&info_path);
                    return None;
                }
                return Some(landed);
            }
            None
        }
    }
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn reap_later(name: &str, mut child: std::process::Child) {
    let reaped = crate::counted::thread_under(name, crate::counted::token(), move || {
        let _ = child.wait();
    });
    if let Err(problem) = reaped {
        log::debug!("a {name} helper wasn't watched: {problem}");
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::path::{Path, PathBuf};

    use super::Trashed;

    pub fn move_to_trash(path: &Path) -> Trashed {
        match path.to_str() {
            Some(text) => crate::native_ui::mac::move_to_trash(text),
            None => Trashed::NotMoved,
        }
    }

    pub fn open(path: &Path) -> bool {
        ardia_engine::macos::platform::open_path(path).unwrap_or_else(|problem| {
            log::warn!("couldn't open a file: {problem}");
            false
        })
    }

    pub fn reveal(path: &Path) -> bool {
        ardia_engine::macos::platform::reveal_in_finder(&[PathBuf::from(path)]).unwrap_or_else(
            |problem| {
                log::warn!("couldn't show a file in Finder: {problem}");
                false
            },
        )
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod os {
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use super::Trashed;

    const TOOL_FOLDERS: [&str; 4] = [
        "/usr/bin",
        "/bin",
        "/usr/local/bin",
        "/run/current-system/sw/bin",
    ];

    fn tool(name: &str) -> Option<PathBuf> {
        let searched = std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
            .unwrap_or_default();
        searched
            .into_iter()
            .filter(|folder| folder.is_absolute())
            .chain(TOOL_FOLDERS.iter().map(PathBuf::from))
            .map(|folder| folder.join(name))
            .find(|candidate| std::fs::metadata(candidate).is_ok_and(|meta| meta.is_file()))
    }

    fn quiet(program: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn gio_trash(path: &Path) -> Trashed {
        let Some(gio) = tool("gio") else {
            return Trashed::NotMoved;
        };
        let mut command = quiet(&gio);
        command.arg("trash").arg("--").arg(path);
        let finished = crate::spawn::spawn(&mut command).and_then(|mut child| child.wait());
        if finished.is_ok_and(|status| status.success()) && std::fs::symlink_metadata(path).is_err()
        {
            Trashed::Moved { landed: None }
        } else {
            Trashed::NotMoved
        }
    }

    pub fn move_to_trash(path: &Path) -> Trashed {
        if !path.is_absolute() || std::fs::symlink_metadata(path).is_err() {
            return Trashed::NotMoved;
        }
        let trash = super::freedesktop::home_trash(
            std::env::var_os("XDG_DATA_HOME"),
            std::env::var_os("HOME"),
        );
        let deleted = super::freedesktop::local_deletion_date();
        match trash.and_then(|trash| super::freedesktop::trash_into(path, &trash, &deleted)) {
            Some(landed) => Trashed::Moved {
                landed: Some(landed.to_string_lossy().into_owned()),
            },
            None => gio_trash(path),
        }
    }

    fn xdg_open(path: &Path) -> bool {
        let Some(opener) = tool("xdg-open") else {
            log::info!("xdg-open isn't installed, so a file couldn't be opened");
            return false;
        };
        let mut command = quiet(&opener);
        command.arg(path);
        match crate::spawn::spawn(&mut command) {
            Ok(child) => {
                super::reap_later("open-file", child);
                true
            }
            Err(problem) => {
                log::warn!("couldn't open a file: {problem}");
                false
            }
        }
    }

    pub fn open(path: &Path) -> bool {
        xdg_open(path)
    }

    fn show_items(path: &Path) -> bool {
        let Some(sender) = tool("dbus-send") else {
            return false;
        };
        let mut command = quiet(&sender);
        command
            .arg("--session")
            .arg("--print-reply")
            .arg("--dest=org.freedesktop.FileManager1")
            .arg("--type=method_call")
            .arg("/org/freedesktop/FileManager1")
            .arg("org.freedesktop.FileManager1.ShowItems")
            .arg(format!(
                "array:string:{}",
                super::freedesktop::file_uri(path.as_os_str().as_bytes())
            ))
            .arg("string:");
        crate::spawn::spawn(&mut command)
            .and_then(|mut child| child.wait())
            .is_ok_and(|status| status.success())
    }

    pub fn reveal(path: &Path) -> bool {
        if std::fs::symlink_metadata(path).is_err() {
            return path.parent().is_some_and(xdg_open);
        }
        let path = path.to_path_buf();
        let started =
            crate::counted::thread_under("reveal-file", crate::counted::token(), move || {
                if !show_items(&path)
                    && let Some(folder) = path.parent()
                {
                    xdg_open(folder);
                }
            });
        started.is_ok()
    }
}

#[cfg(windows)]
mod os {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
        SHFileOperationW, ShellExecuteW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    use super::Trashed;

    fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
        text.encode_wide().chain([0]).collect()
    }

    pub fn move_to_trash(path: &Path) -> Trashed {
        if !path.is_absolute() || std::fs::symlink_metadata(path).is_err() {
            return Trashed::NotMoved;
        }
        let mut from = wide(path.as_os_str());
        if from[..from.len() - 1].contains(&0) {
            return Trashed::NotMoved;
        }
        from.push(0);
        let mut operation = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: from.as_ptr(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16,
            ..Default::default()
        };
        let failed = unsafe { SHFileOperationW(&mut operation) };
        if failed == 0
            && operation.fAnyOperationsAborted == 0
            && std::fs::symlink_metadata(path).is_err()
        {
            Trashed::Moved { landed: None }
        } else {
            Trashed::NotMoved
        }
    }

    pub fn open(path: &Path) -> bool {
        let verb = wide(std::ffi::OsStr::new("open"));
        let file = wide(path.as_os_str());
        let opened = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        opened as isize > 32
    }

    fn explorer() -> PathBuf {
        std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|root| root.is_absolute())
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("explorer.exe")
    }

    pub fn reveal(path: &Path) -> bool {
        let Some(text) = path.to_str().filter(|text| !text.contains(['"', '\0'])) else {
            return false;
        };
        if std::fs::symlink_metadata(path).is_err() {
            return path.parent().is_some_and(open);
        }
        let mut command = Command::new(explorer());
        command.raw_arg(format!("/select,\"{text}\""));
        match crate::spawn::spawn(&mut command) {
            Ok(child) => {
                super::reap_later("reveal-file", child);
                true
            }
            Err(problem) => {
                log::warn!("couldn't show a file in Explorer: {problem}");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::freedesktop::{
        deletion_date, file_uri, home_trash, percent_encoded, trash_info, trash_name,
    };

    #[test]
    fn a_trash_path_keeps_slashes_and_plain_letters_and_escapes_the_rest() {
        assert_eq!(
            percent_encoded(b"/home/a/My File.txt"),
            "/home/a/My%20File.txt"
        );
        assert_eq!(
            percent_encoded("/tmp/café#1%".as_bytes()),
            "/tmp/caf%C3%A9%231%25"
        );
        assert_eq!(percent_encoded(b"a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(file_uri(b"/x/a b"), "file:///x/a%20b");
    }

    #[test]
    fn a_trash_info_names_where_the_item_came_from_and_when() {
        let date = deletion_date(2026, 3, 7, 9, 5, 1);
        assert_eq!(date, "2026-03-07T09:05:01");
        assert_eq!(
            trash_info(b"/home/a/b c", &date),
            "[Trash Info]\nPath=/home/a/b%20c\nDeletionDate=2026-03-07T09:05:01\n"
        );
    }

    #[test]
    fn a_taken_trash_name_gets_a_number_before_its_extension() {
        assert_eq!(trash_name("report.pdf", 0), "report.pdf");
        assert_eq!(trash_name("report.pdf", 1), "report.2.pdf");
        assert_eq!(trash_name("archive.tar.gz", 2), "archive.tar.3.gz");
        assert_eq!(trash_name(".bashrc", 1), ".bashrc.2");
        assert_eq!(trash_name("README", 4), "README.5");
    }

    #[test]
    fn the_home_trash_follows_xdg_data_home_then_home() {
        let absolute = if cfg!(windows) { r"C:\data" } else { "/data" };
        let home = if cfg!(windows) { r"C:\home" } else { "/home/a" };
        assert_eq!(
            home_trash(Some(OsString::from(absolute)), Some(OsString::from(home))),
            Some(PathBuf::from(absolute).join("Trash"))
        );
        assert_eq!(
            home_trash(Some(OsString::from("relative")), Some(OsString::from(home))),
            Some(PathBuf::from(home).join(".local/share").join("Trash"))
        );
        assert_eq!(home_trash(None, Some(OsString::from("relative"))), None);
        assert_eq!(home_trash(None, None), None);
    }

    #[test]
    fn a_relative_path_is_never_opened_revealed_or_trashed() {
        assert!(!super::open_file_path("relative/file.txt"));
        assert!(!super::reveal_path("relative/file.txt"));
        assert_eq!(
            super::move_to_trash("relative/file.txt"),
            super::Trashed::NotMoved
        );
    }

    #[cfg(unix)]
    mod freedesktop {
        use std::os::unix::fs::PermissionsExt;

        use super::super::freedesktop::{local_deletion_date, trash_into};

        #[test]
        fn the_deletion_date_is_local_seconds_without_a_zone() {
            let date = local_deletion_date();
            assert_eq!(date.len(), 19, "{date}");
            assert_eq!(&date[10..11], "T");
            assert!(date[..4].parse::<i32>().is_ok_and(|year| year >= 2024));
        }

        #[test]
        fn an_item_lands_in_files_with_its_info_beside_it() {
            let dir = tempfile::tempdir().expect("dir");
            let trash = dir.path().join("Trash");
            let item = dir.path().join("my report.pdf");
            std::fs::write(&item, b"pdf").expect("item");
            let landed =
                trash_into(&item, &trash, "2026-01-02T03:04:05").expect("moved to the trash");
            assert_eq!(landed, trash.join("files/my report.pdf"));
            assert!(!item.exists());
            assert_eq!(std::fs::read(&landed).expect("landed"), b"pdf");
            let info =
                std::fs::read_to_string(trash.join("info/my report.pdf.trashinfo")).expect("info");
            assert!(info.starts_with("[Trash Info]\nPath="));
            assert!(info.contains("my%20report.pdf\n"));
            assert!(info.ends_with("DeletionDate=2026-01-02T03:04:05\n"));
            for folder in ["files", "info"] {
                let mode = std::fs::metadata(trash.join(folder))
                    .expect("folder")
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o777, 0o700, "{folder} is private");
            }
        }

        #[test]
        fn a_second_item_with_the_same_name_gets_its_own_slot() {
            let dir = tempfile::tempdir().expect("dir");
            let trash = dir.path().join("Trash");
            for (folder, body) in [("a", "first"), ("b", "second")] {
                let parent = dir.path().join(folder);
                std::fs::create_dir(&parent).expect("parent");
                std::fs::write(parent.join("notes.txt"), body).expect("item");
            }
            let first = trash_into(&dir.path().join("a/notes.txt"), &trash, "d").expect("first");
            std::fs::remove_file(trash.join("info/notes.txt.trashinfo")).expect("orphan");
            let second = trash_into(&dir.path().join("b/notes.txt"), &trash, "d").expect("second");
            assert_eq!(first, trash.join("files/notes.txt"));
            assert_eq!(second, trash.join("files/notes.2.txt"));
            assert_eq!(std::fs::read_to_string(first).expect("first"), "first");
            assert_eq!(std::fs::read_to_string(second).expect("second"), "second");
            assert!(!trash.join("info/notes.txt.trashinfo").exists());
            assert!(trash.join("info/notes.2.txt.trashinfo").exists());
        }

        #[test]
        fn a_folder_moves_whole_and_a_missing_item_moves_nothing() {
            let dir = tempfile::tempdir().expect("dir");
            let trash = dir.path().join("Trash");
            let folder = dir.path().join("plugin-data");
            std::fs::create_dir_all(folder.join("inner")).expect("folder");
            std::fs::write(folder.join("inner/state.json"), "{}").expect("file");
            let landed = trash_into(&folder, &trash, "d").expect("moved");
            assert!(landed.join("inner/state.json").is_file());
            assert!(trash_into(&dir.path().join("gone"), &trash, "d").is_none());
            assert!(
                std::fs::read_dir(trash.join("info"))
                    .expect("info")
                    .flatten()
                    .all(|entry| entry.file_name() == "plugin-data.trashinfo")
            );
        }
    }
}
