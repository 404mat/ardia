use ardia_state::{BrowserState, TabId};
use serde_json::json;

use super::super::workspace::minimized_url;
use super::{PluginService, State};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageContext {
    pub tab_id: TabId,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandedContext {
    pub plugin: String,
    pub approved: String,
    pub page_url: String,
    pub context: PageContext,
}

pub fn plugin_page_name(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("ardia://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(&rest[..end]).filter(|name| !name.is_empty())
}

fn is_plugin_page(state: &State, url: &str) -> bool {
    plugin_page_name(url).is_some_and(|name| {
        let name = name.to_ascii_lowercase();
        state.records.contains_key(&name)
            || state
                .listings
                .get(&name)
                .and_then(|l| l.read.manifest.as_ref())
                .is_some_and(|m| m.page.is_some() || !m.contributes.panels.is_empty())
    })
}

fn page_path_ok(path: &str) -> bool {
    let (segments, query) = path
        .split_once('?')
        .map_or((path, None), |(s, q)| (s, Some(q)));
    let segment_char = |c: char| c.is_ascii_alphanumeric() || "._~!$&'()*+,;=:@%-/".contains(c);
    path.chars().count() <= 512
        && (segments.is_empty() || segments.starts_with('/'))
        && segments.chars().all(segment_char)
        && query.is_none_or(|q| !q.chars().any(|c| c == '#' || c.is_whitespace()))
        && !path.split(['/', '?']).any(|part| part == "..")
}

pub fn tab_page_path(url: &str) -> String {
    let rest = url
        .get(..8)
        .filter(|s| s.eq_ignore_ascii_case("ardia://"))
        .map_or("", |_| &url[8..]);
    let rest = rest.split('#').next().unwrap_or_default();
    let after_name = rest.find(['/', '?']).map_or("", |at| &rest[at..]);
    let (folders, query) = after_name
        .split_once('?')
        .map_or((after_name, String::new()), |(f, q)| (f, format!("?{q}")));
    let folders = if folders == "/" { "" } else { folders };
    let path = format!("{folders}{query}");
    if page_path_ok(&path) {
        path
    } else {
        String::new()
    }
}

fn with_param(url: &str, key: &str, value: &str) -> String {
    let (head, fragment) = url
        .split_once('#')
        .map_or((url, String::new()), |(h, f)| (h, format!("#{f}")));
    let joiner = if head.contains('?') { '&' } else { '?' };
    format!(
        "{head}{joiner}{key}={}{fragment}",
        ardia_state::omnibox::url::encode_uri_component(value)
    )
}

pub fn page_file_url(
    manifest: &super::super::manifest::PluginManifest,
    name: &str,
    tab_url: &str,
) -> Option<String> {
    use super::super::manifest::PanelMode;
    let path = tab_page_path(tab_url);
    let wanted = path
        .split_once('?')
        .and_then(|(_, q)| q.split('&').find_map(|kv| kv.strip_prefix("ardiaPanel=")));
    let pages = || {
        manifest
            .contributes
            .panels
            .iter()
            .filter(|p| matches!(p.mode, PanelMode::Tab | PanelMode::Split))
    };
    let panel = match wanted {
        Some(id) => pages().find(|p| p.id == id),
        None => super::super::manifest::page_panel_of(&manifest.contributes.panels),
    }?;
    let file = ardia_ui::plugins::nodes::plugin_file_url(name, panel.file.as_deref())?;
    Some(if path.is_empty() {
        file
    } else {
        with_param(&file, "ardiaPath", &path)
    })
}

pub fn shown_context(full_urls: bool, context: &PageContext) -> String {
    let url = if full_urls {
        context.url.clone()
    } else {
        minimized_url(&context.url)
    };
    json!({ "tabId": context.tab_id.to_string(), "url": url, "title": context.title }).to_string()
}

impl PluginService {
    pub fn app_page_title(&self, url: &str) -> Option<String> {
        let name = ardia_ui::plugins::overlays::plugin_page_name(url)?;
        let state = self.state.lock();
        if !is_plugin_page(&state, url) {
            return None;
        }
        let page_title =
            |m: &super::super::manifest::PluginManifest| m.page.as_ref().map(|p| p.title.clone());
        Some(
            state
                .active(&name)
                .and_then(page_title)
                .or_else(|| {
                    state
                        .listings
                        .get(&name)
                        .and_then(|l| l.read.manifest.as_ref())
                        .and_then(page_title)
                })
                .unwrap_or(name),
        )
    }

    pub(super) fn context_of(
        state: &State,
        browser: &BrowserState,
        name: &str,
        tab: Option<&TabId>,
        window_eligible: bool,
    ) -> Option<PageContext> {
        let manifest = state.active(name)?;
        manifest.permissions.tabs.as_ref()?;
        let tab = browser.tab(tab?.as_str())?;
        let eligible = window_eligible && !tab.profile_id.is_incognito();
        if !eligible || is_plugin_page(state, &tab.url) {
            return None;
        }
        Some(PageContext {
            tab_id: tab.id.clone(),
            url: tab.url.clone(),
            title: tab
                .custom_title
                .clone()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| tab.title.clone()),
        })
    }

    pub(super) fn hand_context(
        &self,
        tab: &TabId,
        name: &str,
        page_url: &str,
        context: Option<PageContext>,
    ) {
        let mut state = self.state.lock();
        let approved = state
            .records
            .get(name)
            .and_then(|r| r.approved.clone())
            .unwrap_or_default();
        match context {
            Some(context) => {
                state.page_contexts.insert(
                    tab.clone(),
                    HandedContext {
                        plugin: name.to_owned(),
                        approved,
                        page_url: page_url.to_owned(),
                        context,
                    },
                );
            }
            None => {
                state.page_contexts.remove(tab);
            }
        }
    }

    fn live(state: &State, url: Option<&str>, handed: &HandedContext) -> bool {
        url == Some(handed.page_url.as_str())
            && state
                .active(&handed.plugin)
                .is_some_and(|m| m.permissions.tabs.is_some())
            && state
                .records
                .get(&handed.plugin)
                .and_then(|r| r.approved.as_deref())
                == Some(handed.approved.as_str())
    }

    pub fn shown_page_context(&self, tab: &TabId, name: &str) -> Option<String> {
        let handed = self.state.lock().page_contexts.get(tab).cloned()?;
        let url = self.env.tab_url(tab);
        let mut state = self.state.lock();
        if !Self::live(&state, url.as_deref(), &handed) {
            if state.page_contexts.get(tab) == Some(&handed) {
                state.page_contexts.remove(tab);
            }
            return None;
        }
        if handed.plugin != name {
            return None;
        }
        let full_urls = state.active(name)?.permissions.full_urls;
        Some(shown_context(full_urls, &handed.context))
    }

    pub(super) fn drop_stale_page_contexts(&self) {
        let handed: Vec<(TabId, HandedContext)> = self
            .state
            .lock()
            .page_contexts
            .iter()
            .map(|(tab, handed)| (tab.clone(), handed.clone()))
            .collect();
        if handed.is_empty() {
            return;
        }
        let urls: Vec<Option<String>> = handed
            .iter()
            .map(|(tab, _)| self.env.tab_url(tab))
            .collect();
        let mut state = self.state.lock();
        for ((tab, was), url) in handed.into_iter().zip(urls) {
            if !Self::live(&state, url.as_deref(), &was)
                && state.page_contexts.get(&tab) == Some(&was)
            {
                state.page_contexts.remove(&tab);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_page_names_come_from_ardia_urls_only() {
        assert_eq!(plugin_page_name("ardia://inbox"), Some("inbox"));
        assert_eq!(
            plugin_page_name("ardia://inbox/x?ardiaPanel=a"),
            Some("inbox")
        );
        assert_eq!(plugin_page_name("ardia://"), None);
        assert_eq!(plugin_page_name("https://inbox"), None);
    }

    #[test]
    fn the_shown_context_minimizes_urls_without_full_url_access() {
        let context = PageContext {
            tab_id: TabId::new("t1"),
            url: "https://example.com/private/path?token=1".into(),
            title: "Example".into(),
        };
        let full: serde_json::Value = serde_json::from_str(&shown_context(true, &context)).unwrap();
        assert_eq!(full["url"], "https://example.com/private/path?token=1");
        assert_eq!(full["tabId"], "t1");
        assert_eq!(full["title"], "Example");
        let short: serde_json::Value =
            serde_json::from_str(&shown_context(false, &context)).unwrap();
        assert_eq!(short["url"], minimized_url(&context.url));
        assert!(!short["url"].as_str().unwrap_or_default().contains("token"));
    }
}
