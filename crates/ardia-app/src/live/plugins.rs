use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ardia_state::live::{
    CompletionState, FolderError, FolderState, LiveFolder, LiveFolderKind, LiveItem, LiveSourceId,
    PluginFolder, PluginFolderSection, PluginFolderType,
};

use super::{LiveHub, Timer, now_ms};

pub struct PluginFetch {
    pub sections: Vec<PluginFolderSection>,
    pub items: Vec<LiveItem>,
    pub completed: HashMap<String, CompletionState>,
}

pub type PluginRefresh = dyn Fn(&LiveFolder) -> Result<PluginFetch, String> + Send + Sync;

pub struct PluginProvider {
    pub declaration: PluginFolderType,
    pub refresh: Box<PluginRefresh>,
}

impl LiveHub {
    pub fn register_plugin(&self, key: String, provider: Arc<PluginProvider>) {
        let declaration = provider.declaration.clone();
        self.plugin_providers.lock().insert(key.clone(), provider);
        self.update(true, |s| {
            for plugin in s
                .folders
                .values_mut()
                .filter_map(|folder| folder.plugin.as_mut())
                .filter(|plugin| plugin.provider == key)
            {
                plugin.options = declaration
                    .options
                    .iter()
                    .map(|option| {
                        (
                            option.id.clone(),
                            plugin
                                .options
                                .get(&option.id)
                                .copied()
                                .unwrap_or(option.default),
                        )
                    })
                    .collect();
            }
            s.plugin_types.insert(key.clone(), declaration);
        });
        let folders: Vec<String> = self
            .snapshot()
            .folders
            .values()
            .filter(|f| f.plugin.as_ref().is_some_and(|p| p.provider == key))
            .map(|f| f.id.clone())
            .collect();
        for folder in folders {
            self.ask_refresh(folder, false);
        }
    }

    pub fn unregister_plugin(&self, key: &str) {
        self.plugin_providers.lock().remove(key);
        self.update(false, |s| {
            s.plugin_types.remove(key);
            let folders: Vec<String> = s
                .folders
                .values()
                .filter(|f| f.plugin.as_ref().is_some_and(|p| p.provider == key))
                .map(|f| f.id.clone())
                .collect();
            for folder in folders {
                s.set_status(&folder, |st| {
                    st.state = FolderState::Error;
                    st.error = Some(FolderError {
                        kind: ardia_state::live::LiveErrorKind::NotConfigured,
                        message: "Enable this folder's plugin in Settings › Plugins.".into(),
                        source: LiveSourceId::Notion,
                    });
                });
            }
        });
    }

    pub fn create_plugin_folder(&self, profile: &str, key: &str) -> Result<String, String> {
        let declaration = self
            .snapshot()
            .plugin_types
            .get(key)
            .cloned()
            .ok_or("This live folder's plugin isn't enabled")?;
        let id = self.new_folder_id();
        self.update(true, |s| {
            s.create_folder(
                id.clone(),
                profile,
                LiveFolderKind::Documents,
                Some(Vec::new()),
                now_ms(),
            );
            s.update_folder(&id, |f| {
                f.name = declaration.title;
                f.icon = declaration.icon;
                f.plugin = Some(PluginFolder {
                    provider: key.to_owned(),
                    options: declaration
                        .options
                        .iter()
                        .map(|o| (o.id.clone(), o.default))
                        .collect(),
                    sections: Vec::new(),
                });
            });
        });
        self.ask_refresh(id.clone(), true);
        Ok(id)
    }

    pub(super) fn run_plugin(&self, folder: &LiveFolder) {
        let Some(plugin) = &folder.plugin else { return };
        let provider = self.plugin_providers.lock().get(&plugin.provider).cloned();
        let Some(provider) = provider else {
            self.unregister_plugin(&plugin.provider);
            return;
        };
        self.update(false, |s| {
            s.set_status(&folder.id, |st| {
                st.state = if st.last_fetch.is_some() {
                    FolderState::Updating
                } else {
                    FolderState::Initializing
                };
            })
        });
        ardia_telemetry::counts::count("live_plugin_refreshes");
        let outcome = (provider.refresh)(folder);
        let current_provider = self.plugin_providers.lock();
        if !current_provider
            .get(&plugin.provider)
            .is_some_and(|p| Arc::ptr_eq(p, &provider))
        {
            return;
        }
        let mut guard = self.state.lock();
        let Some(current) = guard.folders.get(&folder.id) else {
            return;
        };
        if current.plugin.as_ref().map(|p| (&p.provider, &p.options))
            != Some((&plugin.provider, &plugin.options))
        {
            drop(guard);
            drop(current_provider);
            self.ask_refresh(folder.id.clone(), false);
            return;
        }
        let state = Arc::make_mut(&mut guard);
        let (leaving, completed, fetched) = match outcome {
            Ok(result) => {
                let fetched: HashSet<String> =
                    result.items.iter().map(|it| it.id.clone()).collect();
                if let Some(completing) = state.completing.get_mut(&folder.id) {
                    completing.retain(|id| !fetched.contains(id));
                }
                for (_, timer) in self.timers.lock().iter_mut() {
                    if let Timer::Finish {
                        folder: completing_folder,
                        ids,
                        ..
                    } = timer.get_mut()
                        && completing_folder == &folder.id
                    {
                        ids.retain(|id| !fetched.contains(id));
                    }
                }
                let leaving = state.apply_fetch(
                    &folder.id,
                    result.items,
                    &result.completed,
                    now_ms(),
                    &HashSet::new(),
                    &HashSet::new(),
                );
                let completing: HashSet<&String> = state
                    .completing
                    .get(&folder.id)
                    .into_iter()
                    .flatten()
                    .collect();
                let mut sections = result.sections;
                for previous in &plugin.sections {
                    let retained: Vec<String> = previous
                        .items
                        .iter()
                        .filter(|id| completing.contains(id))
                        .cloned()
                        .collect();
                    if retained.is_empty() {
                        continue;
                    }
                    if let Some(section) = sections.iter_mut().find(|s| s.id == previous.id) {
                        section.items.extend(retained);
                    } else {
                        sections.push(PluginFolderSection {
                            id: previous.id.clone(),
                            title: previous.title.clone(),
                            items: retained,
                        });
                    }
                }
                if let Some(p) = state
                    .folders
                    .get_mut(&folder.id)
                    .and_then(|f| f.plugin.as_mut())
                {
                    p.sections = sections;
                }
                (leaving, result.completed, fetched)
            }
            Err(message) => {
                ardia_telemetry::counts::count("live_plugin_refresh_errors");
                state.set_status(&folder.id, |st| {
                    st.state = FolderState::Error;
                    st.error = Some(FolderError {
                        kind: ardia_state::live::LiveErrorKind::Other,
                        message,
                        source: LiveSourceId::Notion,
                    });
                });
                self.next_auto_at.lock().insert(
                    folder.id.clone(),
                    now_ms().saturating_add(provider.declaration.interval_ms),
                );
                drop(guard);
                drop(current_provider);
                self.changed(false);
                return;
            }
        };
        self.next_auto_at.lock().remove(&folder.id);
        drop(guard);
        drop(current_provider);
        self.changed(true);
        let id = folder.id.clone();
        self.on_main(Box::new(move |hub| {
            hub.mark_completed_tabs_for(&id, &completed, &fetched, None);
            hub.sync_tabs();
        }));
        if !leaving.is_empty() {
            self.schedule(
                now_ms() + ardia_state::live::COMPLETION_MS,
                Timer::Finish {
                    folder: folder.id.clone(),
                    ids: leaving,
                    github_gen: None,
                },
            );
        }
    }
}
