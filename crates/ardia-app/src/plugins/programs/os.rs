pub use imp::*;

#[cfg(unix)]
mod imp {
    use std::fs::{File, Metadata};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    const SYSTEM_DIRS: [&str; 6] = [
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
        "/opt/homebrew/bin",
        "/usr/local/bin",
    ];

    fn me() -> u32 {
        unsafe { libc::geteuid() }
    }

    pub fn system_dirs() -> Vec<PathBuf> {
        SYSTEM_DIRS.iter().map(PathBuf::from).collect()
    }

    pub fn path_bytes(path: &Path) -> Vec<u8> {
        path.as_os_str().as_bytes().to_vec()
    }

    pub fn private_folder(meta: &Metadata) -> bool {
        meta.is_dir() && meta.uid() == me() && meta.mode() & 0o022 == 0
    }

    pub fn owned_folder(meta: &Metadata) -> bool {
        meta.is_dir() && meta.uid() == me()
    }

    pub fn others_can_write(meta: &Metadata) -> bool {
        meta.mode() & 0o022 != 0
    }

    pub fn trusted_ancestor(meta: &Metadata) -> bool {
        meta.is_dir()
            && (meta.uid() == me() || meta.uid() == 0)
            && (meta.mode() & 0o022 == 0 || meta.mode() & 0o1000 != 0)
    }

    pub fn launcher_file(name: &str) -> String {
        name.to_owned()
    }

    pub fn program_of(file: &str) -> Option<String> {
        Some(file.to_owned())
    }

    pub fn read_launcher(entry: &Path, _store: &Path) -> Option<Vec<u8>> {
        if !std::fs::symlink_metadata(entry)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
        std::fs::read_link(entry)
            .ok()
            .map(|target| target.as_os_str().as_bytes().to_vec())
    }

    pub fn write_launcher(entry: &Path, target: &[u8], _store: &Path) -> bool {
        std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(target), entry).is_ok()
    }

    pub fn launcher_runs(entry: &Path, _target: &[u8], _store: &Path) -> bool {
        std::fs::metadata(entry).is_ok()
    }

    pub fn same_file(entry: &Path, other: &Path) -> bool {
        match (std::fs::metadata(entry), std::fs::metadata(other)) {
            (Ok(here), Ok(there)) => here.dev() == there.dev() && here.ino() == there.ino(),
            _ => false,
        }
    }

    pub fn shadowed(dir: &Path, name: &str) -> Option<PathBuf> {
        let path = dir.join(name);
        std::fs::metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.mode() & 0o111 != 0)
            .then_some(path)
    }

    pub fn runnable_name(_path: &Path) -> bool {
        true
    }

    pub fn executable(meta: &Metadata) -> bool {
        meta.mode() & 0o111 != 0
    }

    pub fn plain_mode(meta: &Metadata) -> bool {
        meta.mode() & 0o7022 == 0
    }

    pub fn link_count(file: &File) -> Option<u64> {
        file.metadata().ok().map(|meta| meta.nlink())
    }
}

#[cfg(windows)]
mod imp {
    use std::fs::{File, Metadata, OpenOptions};
    use std::io::{Read, Write};
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};

    use windows_sys::Win32::Storage::FileSystem as fs;

    use super::super::{CURRENT, launcher_owner};
    use crate::fs_modes::{NO_FOLLOW, OpenFlags};
    use crate::plugins::os_fs::{is_reparse, pointer};

    const MARKER: &str = "@set \"ARDIA_LAUNCHER=";
    const LAUNCHER_LIMIT: u64 = 8192;
    const RUNNABLE: [&str; 4] = ["exe", "com", "cmd", "bat"];
    const UNSAFE_IN_CMD: [char; 10] = ['%', '"', '^', '&', '|', '<', '>', '!', '\r', '\n'];

    pub fn system_dirs() -> Vec<PathBuf> {
        let root = std::env::var_os("SYSTEMROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        vec![
            root.join("System32"),
            root.clone(),
            root.join(r"System32\Wbem"),
            root.join(r"System32\WindowsPowerShell\v1.0"),
            root.join(r"System32\OpenSSH"),
        ]
    }

    pub fn path_bytes(path: &Path) -> Vec<u8> {
        crate::plugins::process::strip_verbatim_str(&path.to_string_lossy())
            .replace('\\', "/")
            .into_bytes()
    }

    pub fn private_folder(meta: &Metadata) -> bool {
        meta.is_dir() && !is_reparse(meta)
    }

    pub fn owned_folder(meta: &Metadata) -> bool {
        meta.is_dir()
    }

    pub fn others_can_write(_meta: &Metadata) -> bool {
        false
    }

    pub fn trusted_ancestor(meta: &Metadata) -> bool {
        meta.is_dir()
    }

    pub fn launcher_file(name: &str) -> String {
        format!("{name}.cmd")
    }

    pub fn program_of(file: &str) -> Option<String> {
        file.strip_suffix(".cmd").map(str::to_owned)
    }

    struct Launcher {
        plugin_dir: String,
        rest: String,
    }

    fn parse(target: &[u8], store: &Path) -> Option<Launcher> {
        let owner = launcher_owner(target, store)?;
        let text = std::str::from_utf8(target).ok()?;
        if text.contains(UNSAFE_IN_CMD) {
            return None;
        }
        let base = String::from_utf8(path_bytes(store)).ok()?;
        let base = base.trim_end_matches('/');
        let rest = text
            .strip_prefix(base)?
            .strip_prefix('/')?
            .strip_prefix(owner.as_str())?
            .strip_prefix('/')?
            .strip_prefix(CURRENT)?
            .strip_prefix('/')?;
        Some(Launcher {
            plugin_dir: format!("{base}/{owner}").replace('/', "\\"),
            rest: rest.replace('/', "\\"),
        })
    }

    pub fn launcher_text(target: &[u8], store: &Path) -> Option<String> {
        let launcher = parse(target, store)?;
        let target = std::str::from_utf8(target).ok()?;
        let Launcher { plugin_dir, rest } = launcher;
        Some(format!(
            "@setlocal\r\n{MARKER}{target}\"\r\n@set /p ARDIA_VERSION=<\"{plugin_dir}\\{CURRENT}\"\r\n@\"{plugin_dir}\\%ARDIA_VERSION%\\{rest}\" %*\r\n"
        ))
    }

    pub fn read_launcher(entry: &Path, store: &Path) -> Option<Vec<u8>> {
        let file = OpenOptions::new()
            .read(true)
            .open_flags(NO_FOLLOW)
            .open(entry)
            .ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut text = String::new();
        file.take(LAUNCHER_LIMIT).read_to_string(&mut text).ok()?;
        let target = text
            .lines()
            .find_map(|line| line.strip_prefix(MARKER))?
            .strip_suffix('"')?
            .as_bytes()
            .to_vec();
        (launcher_text(&target, store)? == text).then_some(target)
    }

    pub fn write_launcher(entry: &Path, target: &[u8], store: &Path) -> bool {
        let Some(text) = launcher_text(target, store) else {
            return false;
        };
        let written = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open_flags(NO_FOLLOW)
            .open(entry)
            .and_then(|mut file| file.write_all(text.as_bytes()));
        if written.is_err() {
            let _ = std::fs::remove_file(entry);
        }
        written.is_ok()
    }

    pub fn launcher_runs(_entry: &Path, target: &[u8], store: &Path) -> bool {
        let Some(Launcher { plugin_dir, rest }) = parse(target, store) else {
            return false;
        };
        let plugin_dir = PathBuf::from(plugin_dir);
        pointer::read(&plugin_dir, CURRENT)
            .is_some_and(|version| plugin_dir.join(version).join(rest).is_file())
    }

    pub fn same_file(_entry: &Path, _other: &Path) -> bool {
        false
    }

    pub fn shadowed(dir: &Path, name: &str) -> Option<PathBuf> {
        RUNNABLE
            .iter()
            .map(|extension| dir.join(format!("{name}.{extension}")))
            .find(|path| path.is_file())
    }

    pub fn runnable_name(path: &Path) -> bool {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                RUNNABLE
                    .iter()
                    .any(|runnable| runnable.eq_ignore_ascii_case(extension))
            })
    }

    pub fn executable(_meta: &Metadata) -> bool {
        true
    }

    pub fn plain_mode(_meta: &Metadata) -> bool {
        true
    }

    pub fn link_count(file: &File) -> Option<u64> {
        let mut info: fs::FILE_STANDARD_INFO = unsafe { std::mem::zeroed() };
        let read = unsafe {
            fs::GetFileInformationByHandleEx(
                file.as_raw_handle(),
                fs::FileStandardInfo,
                (&raw mut info).cast(),
                std::mem::size_of::<fs::FILE_STANDARD_INFO>() as u32,
            )
        };
        (read != 0).then_some(u64::from(info.NumberOfLinks))
    }
}
