use std::path::Path;

use serde_json::Value;

use super::extensions::Listed;
use super::staging::{Pending, valid_extension_id};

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

pub fn installed_like_ours(location: &str) -> bool {
    location.is_empty() || location.eq_ignore_ascii_case(OFF_STORE_PACKED)
}

pub fn taken_over(owned_root: &Path, crx: bool, name: &str, version: &str, item: &Listed) -> bool {
    if crx {
        let stray_path = !item.path.is_empty()
            && !in_crx_store(&item.path, &item.id)
            && !under(owned_root, &item.path);
        let other_version =
            !version.is_empty() && !item.version.is_empty() && item.version != version;
        !installed_like_ours(&item.location) || stray_path || other_version
    } else {
        !same_path(&item.path, &owned_root.join(name))
    }
}

pub fn landed_version(entry: &Pending, item: &Listed) -> String {
    if entry.crx {
        item.version.clone()
    } else {
        String::new()
    }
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
