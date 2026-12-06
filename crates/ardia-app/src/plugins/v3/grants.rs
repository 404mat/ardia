use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ardia_ui::plugins::disclosure::{AccessItem, AccessToggle, Blast, ToggleState};
use serde::{Deserialize, Serialize};

use super::manifest::ManifestV3;

pub const GRANTS_FOLDER: &str = "PluginsV3";
pub const GRANTS_FILE: &str = "grants.json";
pub const MAX_GRANTS_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Grants {
    pub approved: String,
    pub enabled: bool,
    pub private_windows: bool,
    pub subprocesses: bool,
    pub ui_overrides: bool,
    pub window_root: bool,
    pub tab_viewport: bool,
    pub webview_origins: bool,
}

impl Grants {
    pub fn get(&self, toggle: AccessToggle) -> bool {
        match toggle {
            AccessToggle::Enabled => self.enabled,
            AccessToggle::PrivateWindows => self.private_windows,
            AccessToggle::Subprocesses => self.subprocesses,
            AccessToggle::UiOverrides => self.ui_overrides,
            AccessToggle::WindowRoot => self.window_root,
            AccessToggle::TabViewport => self.tab_viewport,
            AccessToggle::WebViewOrigins => self.webview_origins,
        }
    }

    fn set(&mut self, toggle: AccessToggle, on: bool) {
        match toggle {
            AccessToggle::Enabled => self.enabled = on,
            AccessToggle::PrivateWindows => self.private_windows = on,
            AccessToggle::Subprocesses => self.subprocesses = on,
            AccessToggle::UiOverrides => self.ui_overrides = on,
            AccessToggle::WindowRoot => self.window_root = on,
            AccessToggle::TabViewport => self.tab_viewport = on,
            AccessToggle::WebViewOrigins => self.webview_origins = on,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effective {
    pub enabled: bool,
    pub private_windows: bool,
    pub subprocesses: bool,
    pub ui_overrides: bool,
    pub window_root: bool,
    pub tab_viewport: bool,
    pub webview_origins: bool,
}

pub fn available(manifest: &ManifestV3, toggle: AccessToggle) -> bool {
    let caps = &manifest.capabilities;
    match toggle {
        AccessToggle::Enabled => true,
        AccessToggle::PrivateWindows => caps.private_windows,
        AccessToggle::Subprocesses => caps.process.is_some(),
        AccessToggle::UiOverrides => manifest.needs_ui_overrides(),
        AccessToggle::WindowRoot => caps.window_root,
        AccessToggle::TabViewport => caps.tab_viewport,
        AccessToggle::WebViewOrigins => !caps.webview.is_empty(),
    }
}

pub fn effective(manifest: &ManifestV3, grants: &Grants) -> Effective {
    let approved = grants.approved == manifest.capability_hash();
    let on = |toggle: AccessToggle| approved && available(manifest, toggle) && grants.get(toggle);
    Effective {
        enabled: approved && grants.enabled,
        private_windows: on(AccessToggle::PrivateWindows),
        subprocesses: on(AccessToggle::Subprocesses),
        ui_overrides: on(AccessToggle::UiOverrides),
        window_root: on(AccessToggle::WindowRoot),
        tab_viewport: on(AccessToggle::TabViewport),
        webview_origins: on(AccessToggle::WebViewOrigins),
    }
}

pub fn needs_review(manifest: &ManifestV3, grants: Option<&Grants>) -> bool {
    grants.is_some_and(|grants| {
        !grants.approved.is_empty() && grants.approved != manifest.capability_hash()
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    version: u32,
    plugins: BTreeMap<String, Grants>,
}

pub struct GrantBook {
    path: Option<PathBuf>,
    plugins: BTreeMap<String, Grants>,
}

impl GrantBook {
    pub fn in_memory() -> Self {
        GrantBook {
            path: None,
            plugins: BTreeMap::new(),
        }
    }

    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(GRANTS_FOLDER).join(GRANTS_FILE);
        let plugins = crate::plugins::folders::read_regular_capped(&path, MAX_GRANTS_BYTES)
            .ok()
            .and_then(|text| serde_json::from_str::<Stored>(&text).ok())
            .map(|stored| stored.plugins)
            .unwrap_or_default()
            .into_iter()
            .filter(|(id, _)| super::manifest::valid_id(id))
            .collect();
        GrantBook {
            path: Some(path),
            plugins,
        }
    }

    pub fn get(&self, id: &str) -> Option<&Grants> {
        self.plugins.get(id)
    }

    pub fn set(&mut self, manifest: &ManifestV3, toggle: AccessToggle, on: bool) -> bool {
        if !available(manifest, toggle) {
            return false;
        }
        let hash = manifest.capability_hash();
        let grants = self.plugins.entry(manifest.id.clone()).or_default();
        if toggle == AccessToggle::Enabled && on {
            if grants.approved != hash {
                let previous = std::mem::take(grants);
                grants.approved = hash;
                grants.private_windows = false;
                grants.window_root = false;
                grants.tab_viewport = false;
                grants.webview_origins = false;
                let first = previous.approved.is_empty();
                grants.subprocesses = available(manifest, AccessToggle::Subprocesses)
                    && (first || previous.subprocesses);
                grants.ui_overrides = available(manifest, AccessToggle::UiOverrides)
                    && (first || previous.ui_overrides);
            }
        } else if grants.approved != hash {
            return false;
        }
        if grants.get(toggle) == on {
            return false;
        }
        grants.set(toggle, on);
        self.save();
        true
    }

    pub fn forget(&mut self, id: &str) {
        if self.plugins.remove(id).is_some() {
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = self.path.as_ref() else {
            return;
        };
        let stored = Stored {
            version: 1,
            plugins: self.plugins.clone(),
        };
        let Ok(bytes) = serde_json::to_vec_pretty(&stored) else {
            return;
        };
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                let staged = path.with_extension("json.tmp");
                std::fs::write(&staged, bytes).and_then(|()| std::fs::rename(&staged, path))
            });
        if let Err(error) = written {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't save plugin grants: {error}");
            ardia_telemetry::plugins_v3::failed(ardia_telemetry::plugins_v3::Failure::Grant);
        }
    }
}

fn detail_items(blast: Blast, details: Option<&Vec<String>>, fallback: &str) -> Vec<AccessItem> {
    match details {
        None => Vec::new(),
        Some(list) if list.is_empty() => vec![AccessItem {
            blast,
            detail: fallback.to_owned(),
        }],
        Some(list) => list
            .iter()
            .map(|detail| AccessItem {
                blast,
                detail: detail.clone(),
            })
            .collect(),
    }
}

pub fn access_items(manifest: &ManifestV3) -> Vec<AccessItem> {
    let caps = &manifest.capabilities;
    let mut items = Vec::new();
    items.extend(detail_items(
        Blast::Subprocesses,
        caps.process.as_ref(),
        "any program",
    ));
    items.extend(detail_items(
        Blast::Filesystem,
        caps.fs.as_ref(),
        "any file",
    ));
    items.extend(detail_items(
        Blast::Network,
        caps.net.as_ref(),
        "any server",
    ));
    let mut flagged = |on: bool, blast: Blast, detail: &str| {
        if on {
            items.push(AccessItem {
                blast,
                detail: detail.to_owned(),
            });
        }
    };
    flagged(
        caps.cdp,
        Blast::Cdp,
        "DevTools sessions and page contents on tabs",
    );
    flagged(caps.tabs, Blast::BrowserTabs, "active tab and tab events");
    flagged(
        caps.browser,
        Blast::BrowserTabs,
        "windows, tabs, bookmarks and history",
    );
    flagged(
        caps.chrome,
        Blast::ChromeOverrides,
        "panels and toolbar items",
    );
    flagged(
        manifest.needs_ui_overrides(),
        Blast::ChromeOverrides,
        "wraps or replaces parts of the window",
    );
    flagged(caps.window_root, Blast::ChromeOverrides, "the whole window");
    flagged(
        caps.tab_viewport,
        Blast::ChromeOverrides,
        "live tabs in its panels",
    );
    flagged(caps.shortcuts, Blast::ChromeOverrides, "keyboard shortcuts");
    flagged(caps.secrets, Blast::SecretsClipboard, "its own secrets");
    flagged(caps.clipboard, Blast::SecretsClipboard, "the clipboard");
    for origin in &caps.webview {
        items.push(AccessItem {
            blast: Blast::WebViewOrigins,
            detail: origin.clone(),
        });
    }
    items
}

pub fn toggles(manifest: &ManifestV3, grants: Option<&Grants>) -> Vec<ToggleState> {
    let empty = Grants::default();
    let grants = grants.unwrap_or(&empty);
    let fresh = grants.approved == manifest.capability_hash();
    AccessToggle::ALL
        .into_iter()
        .map(|toggle| ToggleState {
            toggle,
            on: fresh && grants.get(toggle),
            available: available(manifest, toggle) && (toggle == AccessToggle::Enabled || fresh),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::manifest::parse;
    use super::*;

    fn manifest(caps: &str) -> ManifestV3 {
        parse(&format!(
            r#"{{"manifest":3,"id":"p","name":"P","main":"m.ts","capabilities":{caps}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn root_viewport_and_webview_grants_need_both_a_declaration_and_an_explicit_grant() {
        let declared = manifest(
            r#"{"chrome":true,"windowRoot":true,"tabViewport":true,"webview":["https://example.com"]}"#,
        );
        let mut book = GrantBook::in_memory();
        assert!(
            !book.set(&declared, AccessToggle::WindowRoot, true),
            "nothing before approval"
        );
        assert!(book.set(&declared, AccessToggle::Enabled, true));
        let now = effective(&declared, book.get("p").unwrap());
        assert!(now.enabled);
        assert!(!now.window_root && !now.tab_viewport && !now.webview_origins);
        assert!(book.set(&declared, AccessToggle::WindowRoot, true));
        assert!(book.set(&declared, AccessToggle::TabViewport, true));
        assert!(book.set(&declared, AccessToggle::WebViewOrigins, true));
        let now = effective(&declared, book.get("p").unwrap());
        assert!(now.window_root && now.tab_viewport && now.webview_origins);

        let undeclared = manifest(r#"{"chrome":true}"#);
        let mut book = GrantBook::in_memory();
        assert!(book.set(&undeclared, AccessToggle::Enabled, true));
        for toggle in [
            AccessToggle::WindowRoot,
            AccessToggle::TabViewport,
            AccessToggle::WebViewOrigins,
        ] {
            assert!(!book.set(&undeclared, toggle, true), "{toggle:?}");
        }
        let now = effective(&undeclared, book.get("p").unwrap());
        assert!(!now.window_root && !now.tab_viewport && !now.webview_origins);
    }

    #[test]
    fn grown_capabilities_turn_the_plugin_off_until_reviewed() {
        let first = manifest(r#"{"tabs":true}"#);
        let mut book = GrantBook::in_memory();
        assert!(book.set(&first, AccessToggle::Enabled, true));
        assert!(effective(&first, book.get("p").unwrap()).enabled);
        let grown = manifest(r#"{"tabs":true,"process":["git"]}"#);
        assert!(needs_review(&grown, book.get("p")));
        assert!(!effective(&grown, book.get("p").unwrap()).enabled);
        assert!(toggles(&grown, book.get("p")).iter().all(|state| !state.on));
        assert!(book.set(&grown, AccessToggle::Enabled, true));
        assert!(!needs_review(&grown, book.get("p")));
        assert!(effective(&grown, book.get("p").unwrap()).enabled);
    }

    #[test]
    fn grants_persist_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let declared = manifest(r#"{"process":true,"privateWindows":true}"#);
        let mut book = GrantBook::load(dir.path());
        assert!(book.set(&declared, AccessToggle::Enabled, true));
        assert!(book.set(&declared, AccessToggle::PrivateWindows, true));
        let again = GrantBook::load(dir.path());
        let now = effective(&declared, again.get("p").unwrap());
        assert!(now.enabled && now.private_windows && now.subprocesses);
    }

    #[test]
    fn access_items_cover_every_declared_capability() {
        let declared = manifest(
            r#"{"process":["opencode"],"fs":true,"net":["api.example.com"],"cdp":true,"tabs":true,"secrets":true,"clipboard":true,"webview":["https://*.example.com"]}"#,
        );
        let blasts: std::collections::BTreeSet<Blast> = access_items(&declared)
            .into_iter()
            .map(|item| item.blast)
            .collect();
        for blast in [
            Blast::Subprocesses,
            Blast::Filesystem,
            Blast::Network,
            Blast::Cdp,
            Blast::BrowserTabs,
            Blast::WebViewOrigins,
            Blast::SecretsClipboard,
        ] {
            assert!(blasts.contains(&blast), "{blast:?}");
        }
    }
}
