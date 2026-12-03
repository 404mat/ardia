use std::path::{Path, PathBuf};

use ardia_engine::{EngineError, TabAction};
use ardia_state::actions::{Action, NewTab};
use ardia_state::model::PageEngine;
use ardia_state::windows::WindowKind;
use ardia_state::{TabId, WindowId};
use ardia_ui::PageCommand;

use crate::coordinator::AppCoordinator;
use crate::menu_bridge::{
    IDC_BASIC_PRINT, IDC_PRINT, IDC_SAVE_PAGE, IDC_VIEW_SOURCE, focused_window,
};
use crate::webkit::page_file;

pub const MAX_FILES_OPENED_AT_ONCE: usize = 20;

pub fn chrome_command_for(command: PageCommand) -> i32 {
    match command {
        PageCommand::Print => IDC_PRINT,
        PageCommand::PrintWithSystemDialog => IDC_BASIC_PRINT,
        PageCommand::SavePage => IDC_SAVE_PAGE,
        PageCommand::ViewSource => IDC_VIEW_SOURCE,
    }
}

pub fn file_url(path: &Path) -> Option<String> {
    path.is_absolute()
        .then(|| url::Url::from_file_path(path).ok())
        .flatten()
        .map(String::from)
}

impl AppCoordinator {
    pub fn run_page_command(&self, tab: &TabId, command: PageCommand) -> Result<(), String> {
        if self.internal_page_of(tab).is_some() {
            return Err("Ardia's own pages don't support this command".into());
        }
        if self.runs_in_webkit(tab) {
            return self.run_webkit_page_command(tab, command);
        }
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return Err("the page isn't open in the engine".into());
        };
        match engine.tab_action(
            engine_tab,
            TabAction::ExecuteChromeCommand {
                command: chrome_command_for(command),
            },
        ) {
            Ok(true) => Ok(()),
            Ok(false) => Err("the page can't do that right now".into()),
            Err(EngineError::Unsupported(_)) if command == PageCommand::ViewSource => {
                self.open_source_url(tab)
            }
            Err(problem) => Err(problem.to_string()),
        }
    }

    pub(crate) fn runs_in_webkit(&self, tab: &TabId) -> bool {
        self.page_engine_of(&self.store.snapshot(), tab) == PageEngine::Webkit
    }

    fn run_webkit_page_command(&self, tab: &TabId, command: PageCommand) -> Result<(), String> {
        let opened = match command {
            PageCommand::ViewSource => return self.open_source_url(tab),
            PageCommand::Print | PageCommand::PrintWithSystemDialog => page_file::print(tab),
            PageCommand::SavePage => self.save_webkit_page(tab)?,
        };
        opened
            .then_some(())
            .ok_or_else(|| "the page isn't open".into())
    }

    fn save_webkit_page(&self, tab: &TabId) -> Result<bool, String> {
        let state = self.store.snapshot();
        let page = state
            .tab(tab.as_str())
            .filter(|page| page_file::saves_page(&page.url))
            .ok_or("there's no web page to save")?;
        let name = page_file::page_file_name(&page.title, &page.url);
        let source = (!page.profile_id.is_incognito()).then(|| page.url.clone());
        let me = self.weak();
        let saving = tab.clone();
        let view = crate::webkit::page::generation(tab);
        Ok(page_file::web_archive(
            tab,
            Box::new(move |archive| match (me.upgrade(), archive) {
                (Some(me), Some(bytes)) => {
                    me.save_webkit_file(&saving, view, name, bytes, source, true)
                }
                _ => crate::webkit::telemetry::note_webkit_count("savePageFailure"),
            }),
        ))
    }

    pub(crate) fn save_webkit_file(
        &self,
        tab: &TabId,
        view: Option<u64>,
        name: String,
        bytes: Vec<u8>,
        source: Option<String>,
        whole_page: bool,
    ) {
        let Some(profile) = crate::webkit::page::profile_of(tab) else {
            return;
        };
        let tab = tab.clone();
        self.resolve_webkit_download_folder(
            &profile,
            Box::new(move |folder, _| {
                if view.is_none() || crate::webkit::page::generation(&tab) != view {
                    log::info!("[webkit] the page changed before it could be saved");
                    if whole_page {
                        crate::webkit::telemetry::note_webkit_count("savePageFailure");
                    }
                    return;
                }
                let folder = folder.unwrap_or_else(|| {
                    std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .unwrap_or_default()
                        .join("Downloads")
                });
                page_file::save(
                    &tab,
                    folder,
                    name,
                    bytes,
                    source,
                    Box::new(move |saved| {
                        if !whole_page {
                            return;
                        }
                        crate::webkit::telemetry::note_webkit_count(if saved {
                            "savePage"
                        } else {
                            "savePageFailure"
                        });
                    }),
                );
            }),
        );
    }

    fn open_source_url(&self, tab: &TabId) -> Result<(), String> {
        let state = self.store.snapshot();
        let page = state
            .tab(tab.as_str())
            .filter(|page| crate::history_sync::is_web_page_url(&page.url))
            .ok_or("there's no web page to show source for")?;
        self.dispatch_action(Action::NewTab {
            window: page.window_id.clone(),
            tab: NewTab {
                url: Some(format!("view-source:{}", page.url)),
                opener: Some(tab.clone()),
                profile: Some(page.profile_id.clone()),
                ..NewTab::default()
            },
        })
        .map(|_| ())
        .map_err(|problem| problem.to_string())
    }

    pub fn choose_files_to_open(&self, window: Option<WindowId>) -> Result<(), String> {
        let engine = self.engine().ok_or("there's no engine")?;
        let state = self.store.snapshot();
        let window = window.or_else(|| focused_window(&state));
        let private = window
            .as_ref()
            .and_then(|id| state.window(id.as_str()))
            .is_some_and(|shown| {
                shown.kind == WindowKind::Incognito || shown.profile_id.is_incognito()
            });
        let parent = window
            .as_ref()
            .filter(|_| self.config.hosts_native_windows)
            .and_then(|id| self.engine_window(id));
        let reply = engine.choose_files_to_open(parent);
        let me = self.weak();
        self.spawn(async move {
            match reply.await {
                Ok(paths) => {
                    if let Some(me) = me.upgrade() {
                        me.open_chosen_files(window.as_ref(), private, paths);
                    }
                }
                Err(problem) => log::debug!("the open panel didn't answer: {problem}"),
            }
        });
        Ok(())
    }

    fn files_window(&self, requested: Option<&WindowId>, private: bool) -> Option<WindowId> {
        let state = self.store.snapshot();
        if let Some(requested) = requested.filter(|id| state.window(id.as_str()).is_some()) {
            return Some(requested.clone());
        }
        if private {
            return None;
        }
        let main = |id: &&WindowId| {
            state
                .window(id.as_str())
                .is_some_and(|w| w.kind != WindowKind::LittleArdia && w.kind.has_tabs())
        };
        state
            .focus_order
            .iter()
            .find(main)
            .or_else(|| state.window_order.iter().find(main))
            .cloned()
    }

    pub fn open_chosen_files(
        &self,
        requested: Option<&WindowId>,
        private: bool,
        paths: Vec<PathBuf>,
    ) {
        let mut urls = paths
            .iter()
            .take(MAX_FILES_OPENED_AT_ONCE)
            .filter_map(|path| file_url(path))
            .peekable();
        if urls.peek().is_none() {
            return;
        }
        let (target, mut last) = match self.files_window(requested, private) {
            Some(target) => (target, None),
            None if private => {
                log::debug!("files chosen for a closed private window are dropped");
                return;
            }
            None => {
                let Some(first) = urls.next() else {
                    return;
                };
                match self.dispatch_action(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some(first),
                    frame: None,
                }) {
                    Ok(outcome) => match outcome.window {
                        Some(window) => {
                            let tab = outcome.tab.or_else(|| {
                                self.store
                                    .snapshot()
                                    .window(window.as_str())
                                    .and_then(|w| w.tab_ids.last().cloned())
                            });
                            (window, tab)
                        }
                        None => return,
                    },
                    Err(problem) => {
                        log::debug!("a chosen file didn't open: {problem}");
                        return;
                    }
                }
            }
        };
        for url in urls {
            match self.dispatch_action(Action::NewTab {
                window: target.clone(),
                tab: NewTab {
                    url: Some(url),
                    after: last.clone(),
                    ..NewTab::default()
                },
            }) {
                Ok(outcome) => last = outcome.tab.or(last),
                Err(problem) => log::debug!("a chosen file didn't open: {problem}"),
            }
        }
        if let Some(tab) = last {
            let _ = self.dispatch_action(Action::ActivateTab { tab });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn files_become_file_urls() {
        assert_eq!(
            file_url(Path::new("/tmp/a b/c#d.html")).as_deref(),
            Some("file:///tmp/a%20b/c%23d.html")
        );
        assert_eq!(file_url(Path::new("relative.html")), None);
        assert_eq!(chrome_command_for(PageCommand::SavePage), IDC_SAVE_PAGE);
    }
}
