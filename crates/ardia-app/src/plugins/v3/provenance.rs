use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::crx_manifest::{MAX_MANIFEST_BYTES, package_version};

pub const STORE_FOLDER: &str = "Extensions";
pub const INSTALLED_MANIFEST: &str = "manifest.json";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Installed {
    pub version: String,
    pub manifest: String,
}

impl Installed {
    pub fn is_proven(&self) -> bool {
        !self.version.is_empty() && !self.manifest.is_empty()
    }
}

pub fn store_of(profile_dir: &Path) -> PathBuf {
    profile_dir.join(STORE_FOLDER)
}

fn copy_folder(name: &str) -> Option<(&str, u32)> {
    let (version, copy) = name.rsplit_once('_')?;
    let numbered = !copy.is_empty() && copy.bytes().all(|byte| byte.is_ascii_digit());
    (numbered && !version.is_empty()).then_some((version, copy.parse().ok()?))
}

fn newest_copy(store: &Path, id: &str) -> Option<(PathBuf, String)> {
    std::fs::read_dir(store.join(id))
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            let (version, copy) = copy_folder(&name)?;
            let version = version.to_owned();
            let modified = entry
                .metadata()
                .ok()?
                .modified()
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((modified, copy, entry.path(), version))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, _, path, version)| (path, version))
}

pub fn digest_text(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn installed(store: &Path, id: &str) -> Option<Installed> {
    if !super::staging::valid_extension_id(id) {
        return None;
    }
    let (folder, named) = newest_copy(store, id)?;
    let text = crate::plugins::folders::read_regular_capped(
        &folder.join(INSTALLED_MANIFEST),
        MAX_MANIFEST_BYTES,
    )
    .ok()?;
    let version = package_version(&serde_json::from_str::<Value>(&text).ok()?)?;
    (version == named).then(|| Installed {
        version,
        manifest: digest_text(text.as_bytes()),
    })
}

pub fn proven(store: Option<PathBuf>, id: &str, version: &str) -> Installed {
    store
        .and_then(|store| installed(&store, id))
        .filter(|found| !version.is_empty() && found.version == version)
        .unwrap_or_else(|| Installed {
            version: version.to_owned(),
            manifest: String::new(),
        })
}

pub fn matches(store: Option<PathBuf>, id: &str, claimed: &Installed) -> bool {
    claimed.is_proven()
        && store
            .and_then(|store| installed(&store, id))
            .is_some_and(|found| found == *claimed)
}
