use std::path::{Component, Path, PathBuf};

const MAX_SYMLINK_DEPTH: usize = 40;

fn resolve_real_inner(path: &Path, depth: usize) -> Result<PathBuf, String> {
    if depth > MAX_SYMLINK_DEPTH {
        return Err("too many symbolic links in path".into());
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if let Ok(real) = std::fs::canonicalize(&current) {
                    current = real;
                }
                if !current.pop() && !current.has_root() {
                    current.push(component);
                }
            }
            other => {
                current.push(other);
                if let Ok(real) = std::fs::canonicalize(&current) {
                    current = real;
                } else if let Ok(target) = std::fs::read_link(&current) {
                    let linked = if target.is_absolute() {
                        target
                    } else {
                        current.parent().unwrap_or(Path::new("")).join(target)
                    };
                    current = resolve_real_inner(&linked, depth + 1)?;
                }
            }
        }
    }
    Ok(current)
}

pub fn resolve_real(path: &Path) -> Result<PathBuf, String> {
    resolve_real_inner(path, 0)
}

pub fn path_refusal(
    candidate: &Path,
    storage_dir: &Path,
    plugin_dir: &Path,
) -> Result<PathBuf, String> {
    let real = resolve_real(candidate)?;
    let storage_real = resolve_real(storage_dir)?;
    let plugin_real = resolve_real(plugin_dir)?;
    if real.starts_with(&plugin_real) {
        return Err("plugins can't access plugin installation folders".into());
    }
    if let Some(data_dir) = storage_dir.parent().and_then(Path::parent) {
        let data_real = resolve_real(data_dir)?;
        if real.starts_with(&data_real) && !real.starts_with(&storage_real) {
            return Err("plugins can't access Ardia's internal data folder".into());
        }
    }
    Ok(real)
}

pub fn mutation_refusal(
    candidate: &Path,
    storage_dir: &Path,
    plugin_dir: &Path,
) -> Result<PathBuf, String> {
    let real = path_refusal(candidate, storage_dir, plugin_dir)?;
    let plugin_real = resolve_real(plugin_dir)?;
    if plugin_real.starts_with(&real) {
        return Err("plugins can't modify folders containing plugin installations".into());
    }
    if let Some(data_dir) = storage_dir.parent().and_then(Path::parent) {
        let data_real = resolve_real(data_dir)?;
        if data_real.starts_with(&real) {
            return Err("plugins can't modify folders containing Ardia's internal data".into());
        }
    }
    Ok(real)
}

#[cfg(unix)]
struct ValidatedParent {
    dir: std::fs::File,
    name: std::ffi::CString,
}

#[cfg(unix)]
fn open_validated_parent(
    real: &Path,
    storage_dir: &Path,
    plugin_dir: &Path,
) -> Result<ValidatedParent, String> {
    use std::os::fd::{FromRawFd as _, OwnedFd};
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::MetadataExt as _;

    let parent = real
        .parent()
        .ok_or_else(|| format!("{} has no parent folder", real.display()))?;
    let file_name = real
        .file_name()
        .ok_or_else(|| format!("{} has no file name", real.display()))?;
    let expected =
        std::fs::metadata(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let parent_c = std::ffi::CString::new(parent.as_os_str().as_bytes())
        .map_err(|_| "path holds a null byte".to_owned())?;
    let name_c = std::ffi::CString::new(file_name.as_os_str().as_bytes())
        .map_err(|_| "path holds a null byte".to_owned())?;
    let raw_dir = unsafe {
        libc::open(
            parent_c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if raw_dir < 0 {
        return Err(format!(
            "{}: {}",
            parent.display(),
            std::io::Error::last_os_error()
        ));
    }
    let dir = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(raw_dir) });
    let actual = dir
        .metadata()
        .map_err(|error| format!("{}: {error}", parent.display()))?;
    if actual.dev() != expected.dev() || actual.ino() != expected.ino() {
        return Err(format!("{} changed while opening", parent.display()));
    }
    let _ = path_refusal(&parent.join(file_name), storage_dir, plugin_dir)?;
    Ok(ValidatedParent { dir, name: name_c })
}

#[cfg(unix)]
pub fn open_read(
    real: &Path,
    storage_dir: &Path,
    plugin_dir: &Path,
) -> Result<std::fs::File, String> {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    let parent = open_validated_parent(real, storage_dir, plugin_dir)?;
    let raw = unsafe {
        libc::openat(
            parent.dir.as_raw_fd(),
            parent.name.as_ptr(),
            libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        return Err(format!(
            "{}: {}",
            real.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(std::fs::File::from(unsafe { OwnedFd::from_raw_fd(raw) }))
}

#[cfg(not(unix))]
pub fn open_read(
    real: &Path,
    storage_dir: &Path,
    plugin_dir: &Path,
) -> Result<std::fs::File, String> {
    use crate::fs_modes::OpenFlags as _;
    let real = path_refusal(real, storage_dir, plugin_dir)?;
    let meta =
        std::fs::symlink_metadata(&real).map_err(|error| format!("{}: {error}", real.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("{} changed while opening", real.display()));
    }
    std::fs::OpenOptions::new()
        .read(true)
        .open_flags(crate::fs_modes::NO_WAIT)
        .open(&real)
        .map_err(|error| format!("{}: {error}", real.display()))
}

#[cfg(unix)]
pub fn open_write(
    real: &Path,
    storage_dir: &Path,
    plugin_dir: &Path,
    append: bool,
) -> Result<std::fs::File, String> {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    let parent = open_validated_parent(real, storage_dir, plugin_dir)?;
    let mode_flag = if append {
        libc::O_APPEND
    } else {
        libc::O_TRUNC
    };
    let raw = unsafe {
        libc::openat(
            parent.dir.as_raw_fd(),
            parent.name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | mode_flag | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o666 as libc::c_uint,
        )
    };
    if raw < 0 {
        return Err(format!(
            "{}: {}",
            real.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(std::fs::File::from(unsafe { OwnedFd::from_raw_fd(raw) }))
}

#[cfg(not(unix))]
pub fn open_write(
    real: &Path,
    storage_dir: &Path,
    plugin_dir: &Path,
    append: bool,
) -> Result<std::fs::File, String> {
    let real = path_refusal(real, storage_dir, plugin_dir)?;
    if let Ok(meta) = std::fs::symlink_metadata(&real)
        && meta.file_type().is_symlink()
    {
        return Err(format!("{} changed while opening", real.display()));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(&real)
        .map_err(|error| format!("{}: {error}", real.display()))
}

#[cfg(unix)]
pub fn rename_validated(
    from: &Path,
    to: &Path,
    storage_dir: &Path,
    plugin_dir: &Path,
) -> Result<(), String> {
    use std::os::fd::AsRawFd as _;
    let from = mutation_refusal(from, storage_dir, plugin_dir)?;
    let to = mutation_refusal(to, storage_dir, plugin_dir)?;
    let from_parent = open_validated_parent(&from, storage_dir, plugin_dir)?;
    let to_parent = open_validated_parent(&to, storage_dir, plugin_dir)?;
    let rc = unsafe {
        libc::renameat(
            from_parent.dir.as_raw_fd(),
            from_parent.name.as_ptr(),
            to_parent.dir.as_raw_fd(),
            to_parent.name.as_ptr(),
        )
    };
    if rc < 0 {
        return Err(format!(
            "{}: {}",
            from.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn rename_validated(
    from: &Path,
    to: &Path,
    storage_dir: &Path,
    plugin_dir: &Path,
) -> Result<(), String> {
    let from = mutation_refusal(from, storage_dir, plugin_dir)?;
    let to = mutation_refusal(to, storage_dir, plugin_dir)?;
    std::fs::rename(&from, &to).map_err(|error| format!("{}: {error}", from.display()))
}

#[cfg(unix)]
pub fn remove_validated(
    target: &Path,
    recursive: bool,
    storage_dir: &Path,
    plugin_dir: &Path,
) -> Result<(), String> {
    use std::os::fd::AsRawFd as _;
    let real = mutation_refusal(target, storage_dir, plugin_dir)?;
    let meta =
        std::fs::symlink_metadata(&real).map_err(|error| format!("{}: {error}", real.display()))?;
    if meta.is_dir() && recursive {
        return std::fs::remove_dir_all(&real)
            .map_err(|error| format!("{}: {error}", real.display()));
    }
    let parent = open_validated_parent(&real, storage_dir, plugin_dir)?;
    let flags = if meta.is_dir() { libc::AT_REMOVEDIR } else { 0 };
    let rc = unsafe { libc::unlinkat(parent.dir.as_raw_fd(), parent.name.as_ptr(), flags) };
    if rc < 0 {
        return Err(format!(
            "{}: {}",
            real.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn remove_validated(
    target: &Path,
    recursive: bool,
    storage_dir: &Path,
    plugin_dir: &Path,
) -> Result<(), String> {
    let real = mutation_refusal(target, storage_dir, plugin_dir)?;
    let meta =
        std::fs::symlink_metadata(&real).map_err(|error| format!("{}: {error}", real.display()))?;
    let removed = match (meta.is_dir(), recursive) {
        (true, true) => std::fs::remove_dir_all(&real),
        (true, false) => std::fs::remove_dir(&real),
        (false, _) => std::fs::remove_file(&real),
    };
    removed.map_err(|error| format!("{}: {error}", real.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_blocks_data_dir_symlinks_with_parent_traversal_and_ancestor_mutations() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let grants_dir = data_dir.join("PluginsV3");
        let other_plugin = data_dir.join("Plugins").join("victim");
        let own_plugin = data_dir.join("Plugins").join("mine");
        let own_storage = data_dir.join("PluginStorage").join("mine");
        let other_storage = data_dir.join("PluginStorage").join("victim");
        let outside = dir.path().join("workspace");
        for path in [
            &grants_dir,
            &other_plugin,
            &own_plugin,
            &own_storage,
            &other_storage,
            &outside,
        ] {
            std::fs::create_dir_all(path).unwrap();
        }
        let grants_file = grants_dir.join("grants.json");
        std::fs::write(&grants_file, "{}").unwrap();
        assert!(path_refusal(&grants_file, &own_storage, &own_plugin).is_err());
        assert!(
            path_refusal(
                &grants_dir.join("grants.json.tmp"),
                &own_storage,
                &own_plugin
            )
            .is_err()
        );
        assert!(path_refusal(&other_plugin.join("main.ts"), &own_storage, &own_plugin).is_err());
        assert!(path_refusal(&own_plugin.join("main.ts"), &own_storage, &own_plugin).is_err());
        assert!(path_refusal(&other_storage.join("kv.json"), &own_storage, &own_plugin).is_err());
        assert!(
            path_refusal(
                &own_storage.join("../../PluginsV3/grants.json"),
                &own_storage,
                &own_plugin
            )
            .is_err()
        );
        assert!(
            mutation_refusal(dir.path(), &own_storage, &own_plugin).is_err(),
            "ancestor of data_dir cannot be removed or renamed"
        );
        assert!(
            mutation_refusal(&data_dir, &own_storage, &own_plugin).is_err(),
            "data_dir itself cannot be removed or renamed"
        );
        #[cfg(unix)]
        {
            let link_to_grants_dir = outside.join("hop");
            std::os::unix::fs::symlink(&grants_dir, &link_to_grants_dir).unwrap();
            assert!(
                path_refusal(
                    &link_to_grants_dir.join("../Plugins/victim/main.ts"),
                    &own_storage,
                    &own_plugin
                )
                .is_err(),
                "symlink followed by .. must resolve in filesystem order"
            );
            let dangling = outside.join("dangling");
            std::os::unix::fs::symlink(grants_dir.join("grants.json.tmp"), &dangling).unwrap();
            assert!(
                path_refusal(&dangling, &own_storage, &own_plugin).is_err(),
                "dangling symlink to protected file is refused"
            );
            let inner_link = own_storage.join("escape");
            std::os::unix::fs::symlink(&grants_dir, &inner_link).unwrap();
            assert!(
                path_refusal(&inner_link.join("grants.json"), &own_storage, &own_plugin).is_err()
            );
        }
        assert!(path_refusal(&own_storage.join("notes.txt"), &own_storage, &own_plugin).is_ok());
        assert!(
            mutation_refusal(&own_storage.join("notes.txt"), &own_storage, &own_plugin).is_ok()
        );
        assert!(path_refusal(&outside.join("readme.md"), &own_storage, &own_plugin).is_ok());
        assert!(mutation_refusal(&outside, &own_storage, &own_plugin).is_ok());
    }
}
