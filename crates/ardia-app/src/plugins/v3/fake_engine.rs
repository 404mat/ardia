use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use parking_lot::Mutex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::extensions::{self, ExtensionHost};
use super::extensions_round::same_path;
use super::provenance::Installed;

pub fn fake_id(seed: &str) -> String {
    Sha256::digest(seed.as_bytes())
        .iter()
        .take(16)
        .flat_map(|byte| [byte >> 4, byte & 15])
        .map(|nibble| char::from(b'a' + nibble))
        .collect()
}

pub fn packed_manifest(version: &str) -> Value {
    json!({ "manifest_version": 3, "name": "T", "version": version })
}

pub fn packed_body(version: &str) -> Vec<u8> {
    super::crx_manifest::zipped(packed_manifest(version).to_string().as_bytes(), false)
}

#[derive(Default)]
pub struct FakeEngine {
    pub profiles: Mutex<Vec<String>>,
    pub installed: Mutex<BTreeMap<String, Vec<(String, String)>>>,
    pub calls: Mutex<Vec<(String, String)>>,
    pub reloaded: Mutex<Vec<String>>,
    pub disabled: Mutex<BTreeSet<(String, String)>>,
    pub locations: Mutex<BTreeMap<String, String>>,
    pub versions: Mutex<BTreeMap<String, String>>,
    pub held: Mutex<Option<Held>>,
    pub refused: Mutex<BTreeSet<String>>,
    pub store: Option<tempfile::TempDir>,
}

pub struct Held {
    pub service: String,
    pub entered: Sender<()>,
    pub release: Receiver<()>,
}

impl FakeEngine {
    pub fn with_profiles(profiles: &[&str]) -> Arc<FakeEngine> {
        let engine = FakeEngine {
            store: tempfile::tempdir().ok(),
            ..FakeEngine::default()
        };
        *engine.profiles.lock() = profiles.iter().map(|p| (*p).to_owned()).collect();
        Arc::new(engine)
    }

    pub fn ids(&self, profile: &str) -> Vec<String> {
        self.installed
            .lock()
            .get(profile)
            .map(|list| list.iter().map(|(id, _)| id.clone()).collect())
            .unwrap_or_default()
    }

    pub fn total(&self) -> usize {
        self.installed.lock().values().map(Vec::len).sum()
    }

    pub fn hold(&self, service: &str) -> (Receiver<()>, Sender<()>) {
        let (entered, busy) = channel();
        let (release, released) = channel();
        *self.held.lock() = Some(Held {
            service: service.to_owned(),
            entered,
            release: released,
        });
        (busy, release)
    }

    pub fn enabled(&self, profile: &str, id: &str) -> bool {
        !self
            .disabled
            .lock()
            .contains(&(profile.to_owned(), id.to_owned()))
    }

    pub fn calls_to(&self, service: &str) -> usize {
        self.calls
            .lock()
            .iter()
            .filter(|(_, called)| called == service)
            .count()
    }

    pub fn answer(&self, profile: &str, service: &str, args: &Value) -> Result<Value, String> {
        let held = self.held.lock().take_if(|held| held.service == service);
        if let Some(held) = held {
            let _ = held.entered.send(());
            let _ = held.release.recv();
        }
        self.calls
            .lock()
            .push((profile.to_owned(), service.to_owned()));
        if self.refused.lock().contains(service) {
            return Err(format!("the engine refused {service}"));
        }
        let mut installed = self.installed.lock();
        let list = installed.entry(profile.to_owned()).or_default();
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        match service {
            extensions::LIST => Ok(json!({
                "extensions": list.iter().map(|(id, path)| json!({
                    "id": id,
                    "path": path,
                    "location": self.locations.lock().get(id).cloned().unwrap_or_default(),
                    "enabled": self.enabled(profile, id),
                    "version": self.versions.lock().get(id).cloned().unwrap_or_default(),
                })).collect::<Vec<_>>()
            })),
            extensions::INSTALL | extensions::INSTALL_CRX => {
                let path = text("path");
                let id = if service == extensions::INSTALL_CRX {
                    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                    let id = super::crx::id_from_bytes(&bytes)
                        .unwrap_or_else(|_| fake_id(&String::from_utf8_lossy(&bytes)));
                    self.unpack(profile, &id, &bytes);
                    id
                } else {
                    super::crx::unpacked_id(Path::new(&path), Path::new(&path))
                        .unwrap_or_else(|_| fake_id(&path))
                };
                if !list.iter().any(|(known, _)| *known == id) {
                    list.push((id.clone(), path));
                }
                Ok(json!({ "id": id }))
            }
            extensions::RELOAD => {
                self.reloaded.lock().push(text("id"));
                let (_, at) = list
                    .iter()
                    .find(|(id, _)| *id == text("id"))
                    .ok_or_else(|| extensions::NOT_INSTALLED.to_owned())?;
                let expected = text("path");
                (expected.is_empty() || same_path(at, Path::new(&expected)))
                    .then(|| json!({}))
                    .ok_or_else(|| extensions::MOVED_FOLDER.into())
            }
            extensions::UNINSTALL => {
                let before = list.len();
                list.retain(|(id, _)| *id != text("id"));
                if let Some(store) = self.extension_store(profile) {
                    let _ = std::fs::remove_dir_all(store.join(text("id")));
                }
                (before != list.len())
                    .then(|| json!({}))
                    .ok_or_else(|| "No such extension".into())
            }
            super::suspension::SET_ENABLED => {
                let id = text("id");
                if !list.iter().any(|(known, _)| *known == id) {
                    return Err("No such extension".into());
                }
                let key = (profile.to_owned(), id);
                if args.get("enabled").and_then(Value::as_bool) == Some(true) {
                    self.disabled.lock().remove(&key);
                } else {
                    self.disabled.lock().insert(key);
                }
                Ok(json!({}))
            }
            other => Err(format!("{other} isn't faked")),
        }
    }
}

impl FakeEngine {
    pub fn unpack(&self, profile: &str, id: &str, package: &[u8]) {
        let Some(mut manifest) = super::crx_manifest::manifest_from_bytes(package)
            .and_then(|text| serde_json::from_slice::<Value>(&text).ok())
        else {
            return;
        };
        manifest["key"] = json!(format!("installed-{id}"));
        if self.lay_copy(profile, id, &manifest).is_some() {
            self.locations
                .lock()
                .entry(id.to_owned())
                .or_insert_with(|| super::extensions_identity::OFF_STORE_PACKED.to_owned());
        }
    }

    pub fn land_packed(&self, profile: &str, id: &str, version: &str) -> Installed {
        let mut manifest = packed_manifest(version);
        manifest["key"] = json!(format!("installed-{id}"));
        let laid = self.lay_copy(profile, id, &manifest).unwrap_or_default();
        self.locations.lock().insert(
            id.to_owned(),
            super::extensions_identity::OFF_STORE_PACKED.to_owned(),
        );
        laid
    }

    pub fn lay_copy(&self, profile: &str, id: &str, manifest: &Value) -> Option<Installed> {
        let store = self.extension_store(profile)?;
        let version = super::crx_manifest::package_version(manifest)?;
        let shown = manifest
            .get("version_name")
            .and_then(Value::as_str)
            .map_or_else(|| version.clone(), str::to_owned);
        let root = store.join(id);
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join(format!("{version}_0"));
        std::fs::create_dir_all(&folder).ok()?;
        let text = manifest.to_string();
        std::fs::write(folder.join("manifest.json"), &text).ok()?;
        self.versions.lock().insert(id.to_owned(), shown);
        Some(Installed {
            version,
            manifest: super::provenance::digest_text(text.as_bytes()),
        })
    }
}

impl ExtensionHost for FakeEngine {
    fn profiles(&self) -> Vec<String> {
        self.profiles.lock().clone()
    }

    fn extension_store(&self, profile: &str) -> Option<std::path::PathBuf> {
        self.store.as_ref().map(|store| store.path().join(profile))
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        self.answer(profile, service, &args)
    }
}
