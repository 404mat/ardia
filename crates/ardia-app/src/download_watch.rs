use std::path::{Path, PathBuf};

use ardia_engine::{DownloadItem, Services};
use ardia_state::actions::Action;
use serde_json::Value;

use crate::coordinator::AppCoordinator;
use crate::events_pump::state_download;

pub const SCRATCH_DOWNLOADS: &str = "Downloads";

pub fn scratch_download_folder(
    scratch: bool,
    data_dir: Option<&Path>,
    home: Option<&Path>,
    current: &str,
) -> Option<PathBuf> {
    let data_dir = data_dir.filter(|_| scratch)?;
    let target = data_dir.join(SCRATCH_DOWNLOADS);
    if Path::new(current) == target {
        return None;
    }
    let users = home.map(|home| home.join("Downloads"));
    let unset = current.trim().is_empty();
    let in_users = users
        .as_ref()
        .is_some_and(|users| Path::new(current).starts_with(users));
    (unset || in_users).then_some(target)
}

pub fn listed_items(answer: &Value) -> Vec<DownloadItem> {
    answer
        .get("downloads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| row.is_object())
        .filter_map(|row| serde_json::from_value::<DownloadItem>(row.clone()).ok())
        .filter(|item| !item.id.is_empty())
        .collect()
}

async fn keep_downloads_in(
    engine: &dyn ardia_engine::BrowserEngine,
    dir: &str,
    data_dir: Option<&Path>,
) {
    let current = match Services::new(engine, dir).downloads().settings().await {
        Ok(settings) => settings
            .get("folder")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        Err(problem) => {
            log::warn!("a scratch profile's download folder wasn't read: {problem}");
            return;
        }
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(target) = scratch_download_folder(true, data_dir, home.as_deref(), &current) else {
        return;
    };
    if let Err(problem) = std::fs::create_dir_all(&target) {
        log::warn!("the scratch download folder wasn't made: {problem}");
        return;
    }
    let folder = target.to_string_lossy().into_owned();
    if let Err(problem) = Services::new(engine, dir)
        .downloads()
        .set_settings(Some(&folder), None)
        .await
    {
        log::warn!("a scratch profile's download folder wasn't set: {problem}");
    }
}

impl AppCoordinator {
    pub(crate) fn download_profile_key(&self, profile: Option<String>) -> Option<String> {
        let folder = profile?;
        if let Some(key) = self.bridge.lock().download_profile_keys.get(&folder) {
            return Some(key.clone());
        }
        let state = self.store().snapshot();
        let owner = state
            .profile_order
            .iter()
            .filter(|profile| !profile.is_incognito())
            .find(|profile| self.service_profile_dir(profile).as_deref() == Some(folder.as_str()));
        let Some(owner) = owner else {
            ardia_telemetry::counts::count("download_profile_folder_unmatched");
            return Some(folder);
        };
        let key = state.engine_profile(owner);
        self.remember_download_folder(folder, key.clone());
        Some(key)
    }

    fn remember_download_folder(&self, folder: String, key: String) {
        self.bridge.lock().download_profile_keys.insert(folder, key);
    }

    pub(crate) fn download_profile_dir(&self, profile: &str) -> String {
        let remembered = self
            .bridge
            .lock()
            .download_profile_keys
            .iter()
            .find(|(_, key)| key.as_str() == profile)
            .map(|(folder, _)| folder.clone());
        if let Some(folder) = remembered {
            return folder;
        }
        let state = self.store().snapshot();
        state
            .profile_order
            .iter()
            .filter(|owner| !owner.is_incognito() && state.engine_profile(owner) == profile)
            .find_map(|owner| self.service_profile_dir(owner))
            .unwrap_or_else(|| profile.to_owned())
    }

    fn rekey_saved_downloads(&self, folder: &str, key: &str) {
        let saved: Vec<_> = self
            .store()
            .snapshot()
            .downloads
            .items()
            .iter()
            .filter(|d| d.profile.as_deref() == Some(folder))
            .cloned()
            .collect();
        for mut download in saved {
            download.profile = Some(key.to_owned());
            self.dispatch_quietly(Action::UpsertDownload {
                download: Box::new(download),
            });
        }
    }

    pub(crate) fn engine_download_changed(&self, profile: Option<String>, item: DownloadItem) {
        let item = self.note_download_item(item);
        let mut download = state_download(self.download_profile_key(profile), &item);
        self.open_if_done(&download);
        let shown = self.store().snapshot().downloads.get(&item.id).cloned();
        self.note_downloaded_file(shown.as_ref(), &mut download);
        self.dispatch_quietly(Action::UpsertDownload {
            download: Box::new(download.clone()),
        });
        crate::library_actions::note_download_progress(
            shown.as_ref(),
            self.store().snapshot().downloads.get(&item.id),
        );
        self.note_download_for_hooks(&download);
    }

    pub(crate) fn watch_engine_downloads(&self) {
        let state = self.store.snapshot();
        for profile in state.profile_order.iter() {
            if profile.is_incognito() || self.engine_profile(profile).is_none() {
                continue;
            }
            let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(profile))
            else {
                continue;
            };
            if !self.bridge.lock().downloads_watched.insert(dir.clone()) {
                continue;
            }
            let key = state.engine_profile(profile);
            self.remember_download_folder(dir.clone(), key.clone());
            self.rekey_saved_downloads(&dir, &key);
            let scratch = self.config().scratch;
            let data_dir = self.config().data_dir.clone();
            let me = self.weak();
            self.spawn(async move {
                if scratch {
                    keep_downloads_in(engine.as_ref(), &dir, data_dir.as_deref()).await;
                }
                let answer = Services::new(engine.as_ref(), &dir)
                    .downloads()
                    .list()
                    .await;
                let Some(me) = me.upgrade() else {
                    return;
                };
                match answer {
                    Ok(answer) => {
                        for item in listed_items(&answer) {
                            me.engine_download_changed(Some(dir.clone()), item);
                        }
                    }
                    Err(problem) => {
                        log::warn!("the engine's downloads weren't listed: {problem}");
                        me.bridge.lock().downloads_watched.remove(&dir);
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_scratch_instance_keeps_downloads_in_its_data_dir() {
        let data = Path::new("/tmp/scratch-data");
        let home = Path::new("/Users/someone");
        let target = Some(data.join("Downloads"));
        let pick = |scratch, current: &str| {
            scratch_download_folder(scratch, Some(data), Some(home), current)
        };
        assert_eq!(pick(true, "/Users/someone/Downloads"), target);
        assert_eq!(pick(true, "/Users/someone/Downloads/sub"), target);
        assert_eq!(pick(true, ""), target);
        assert_eq!(pick(true, "/tmp/scratch-data/Downloads"), None);
        assert_eq!(
            pick(true, "/tmp/chosen"),
            None,
            "a folder the test chose stays"
        );
        assert_eq!(
            pick(false, "/Users/someone/Downloads"),
            None,
            "an installed app is untouched"
        );
        assert_eq!(
            scratch_download_folder(true, None, Some(home), "/Users/someone/Downloads"),
            None
        );
    }

    #[test]
    fn listed_rows_become_items_and_hostile_rows_are_skipped() {
        let items = listed_items(&json!({ "downloads": [
            { "id": "d1", "filename": "a.pdf", "state": "complete" },
            { "filename": "no id" },
            "not a row",
            null,
            { "id": 7 },
        ] }));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "d1");
        assert!(listed_items(&json!({ "downloads": "x" })).is_empty());
        assert!(listed_items(&json!(null)).is_empty());
        for value in crate::control_ops::tests::shared_hostile_values() {
            let _ = listed_items(&json!({ "downloads": [value] }));
        }
    }
}
