use ardia_engine::{DownloadItem, Services};
use ardia_state::actions::Action;
use serde_json::Value;

use crate::coordinator::AppCoordinator;
use crate::events_pump::state_download;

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

impl AppCoordinator {
    pub(crate) fn engine_download_changed(&self, profile: Option<String>, item: DownloadItem) {
        let item = self.note_download_item(item);
        let mut download = state_download(profile, &item);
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
            let listed = Services::new(engine.as_ref(), &dir).downloads().list();
            let me = self.weak();
            self.spawn(async move {
                let answer = listed.await;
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
