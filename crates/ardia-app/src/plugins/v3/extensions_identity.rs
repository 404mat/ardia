use std::path::Path;

use serde_json::Value;

use super::extensions::{ExtensionHost, Listed};
use super::provenance::{Installed, matches};
use super::staging::{Owned, Pending, valid_extension_id};

pub const OFF_STORE_PACKED: &str = "UNKNOWN";

pub fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn trimmed(text: &str) -> String {
    text.strip_prefix("/private")
        .filter(|rest| rest.starts_with("/var/") || rest.starts_with("/tmp/"))
        .unwrap_or(text)
        .to_owned()
}

pub fn under(base: &Path, loaded: &str) -> bool {
    !loaded.is_empty() && Path::new(&trimmed(loaded)).starts_with(trimmed(&path_text(base)))
}

pub fn same_path(loaded: &str, staged: &Path) -> bool {
    let staged = trimmed(&path_text(staged));
    !loaded.is_empty() && trimmed(loaded).trim_end_matches('/') == staged.trim_end_matches('/')
}

pub fn in_crx_store(loaded: &str, id: &str) -> bool {
    let parts: Vec<_> = Path::new(loaded)
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts
        .windows(2)
        .any(|pair| pair[0] == "Extensions" && pair[1] == id)
}

pub fn claim_of(owned: &Owned) -> Installed {
    Installed {
        version: owned.version.clone(),
        manifest: owned.manifest.clone(),
    }
}

pub fn pending_claim(entry: &Pending) -> Installed {
    if entry.crx {
        Installed {
            version: entry.version.clone(),
            manifest: entry.manifest.clone(),
        }
    } else {
        Installed::default()
    }
}

pub struct Claim<'a> {
    pub crx: bool,
    pub name: &'a str,
    pub proof: Installed,
}

impl Claim<'_> {
    pub fn owned(owned: &Owned) -> Claim<'_> {
        Claim {
            crx: owned.crx,
            name: &owned.name,
            proof: claim_of(owned),
        }
    }

    pub fn pending(entry: &Pending) -> Claim<'_> {
        Claim {
            crx: entry.crx,
            name: &entry.name,
            proof: pending_claim(entry),
        }
    }
}

fn stray_path(owned_root: &Path, item: &Listed) -> bool {
    !item.path.is_empty() && !in_crx_store(&item.path, &item.id) && !under(owned_root, &item.path)
}

pub fn taken_over(
    host: &dyn ExtensionHost,
    profile: &str,
    owned_root: &Path,
    claim: &Claim<'_>,
    item: &Listed,
) -> bool {
    if !claim.crx {
        return !same_path(&item.path, &owned_root.join(claim.name));
    }
    let located = item.location.is_empty() || item.location.eq_ignore_ascii_case(OFF_STORE_PACKED);
    let replaced = claim.proof.is_proven()
        && host
            .extension_store(profile)
            .is_some_and(|store| !matches(Some(store), &item.id, &claim.proof));
    !located || stray_path(owned_root, item) || replaced
}

pub fn may_touch(
    host: &dyn ExtensionHost,
    profile: &str,
    owned_root: &Path,
    claim: &Claim<'_>,
    item: &Listed,
) -> bool {
    if !claim.crx {
        return same_path(&item.path, &owned_root.join(claim.name));
    }
    item.location.eq_ignore_ascii_case(OFF_STORE_PACKED)
        && !stray_path(owned_root, item)
        && matches(host.extension_store(profile), &item.id, &claim.proof)
}

pub fn installed_id(reply: &Value) -> Result<String, String> {
    if reply.get("canceled").and_then(Value::as_bool) == Some(true) {
        return Err("the install was canceled".into());
    }
    reply
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_extension_id(id))
        .map(str::to_owned)
        .ok_or_else(|| "the extension didn't load".into())
}

pub fn now_ms() -> i64 {
    ardia_state::store::now_ms()
}
