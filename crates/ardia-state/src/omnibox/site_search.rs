use super::engines::{SearchEngine, normalize_brand_color, valid_search_template, web_prefix};
use super::url::{host_of, search_url_for};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteSearch {
    pub host: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub keyword: Option<&'static str>,
}

const fn site(host: &'static str, name: &'static str, url: &'static str) -> SiteSearch {
    SiteSearch {
        host,
        name,
        url,
        keyword: None,
    }
}

const fn keyed(
    host: &'static str,
    name: &'static str,
    url: &'static str,
    keyword: &'static str,
) -> SiteSearch {
    SiteSearch {
        host,
        name,
        url,
        keyword: Some(keyword),
    }
}

pub const POPULAR_SITE_SEARCHES: &[SiteSearch] = &[
    site(
        "youtube.com",
        "YouTube",
        "https://www.youtube.com/results?search_query=%s",
    ),
    site(
        "wikipedia.org",
        "Wikipedia",
        "https://en.wikipedia.org/w/index.php?search=%s",
    ),
    site("github.com", "GitHub", "https://github.com/search?q=%s"),
    site("amazon.com", "Amazon", "https://www.amazon.com/s?k=%s"),
    site(
        "reddit.com",
        "Reddit",
        "https://www.reddit.com/search/?q=%s",
    ),
    site("x.com", "X", "https://x.com/search?q=%s"),
    site("twitter.com", "X", "https://x.com/search?q=%s"),
    site(
        "stackoverflow.com",
        "Stack Overflow",
        "https://stackoverflow.com/search?q=%s",
    ),
    site("npmjs.com", "npm", "https://www.npmjs.com/search?q=%s"),
    keyed(
        "maps.google.com",
        "Google Maps",
        "https://www.google.com/maps/search/%s",
        "maps",
    ),
    keyed(
        "drive.google.com",
        "Google Drive",
        "https://drive.google.com/drive/search?q=%s",
        "drive",
    ),
    keyed(
        "mail.google.com",
        "Gmail",
        "https://mail.google.com/mail/u/0/#search/%s",
        "gmail",
    ),
    site("imdb.com", "IMDb", "https://www.imdb.com/find/?q=%s"),
    site(
        "open.spotify.com",
        "Spotify",
        "https://open.spotify.com/search/%s",
    ),
    site(
        "linkedin.com",
        "LinkedIn",
        "https://www.linkedin.com/search/results/all/?keywords=%s",
    ),
    site(
        "ebay.com",
        "eBay",
        "https://www.ebay.com/sch/i.html?_nkw=%s",
    ),
    site(
        "pinterest.com",
        "Pinterest",
        "https://www.pinterest.com/search/pins/?q=%s",
    ),
    site(
        "news.ycombinator.com",
        "Hacker News",
        "https://hn.algolia.com/?q=%s",
    ),
    site(
        "developer.mozilla.org",
        "MDN",
        "https://developer.mozilla.org/en-US/search?q=%s",
    ),
    site(
        "figma.com",
        "Figma",
        "https://www.figma.com/files/search?q=%s",
    ),
    site("notion.so", "Notion", "https://www.notion.so/search?q=%s"),
    site(
        "apps.apple.com",
        "App Store",
        "https://www.apple.com/us/search/%s?src=serp",
    ),
    keyed(
        "translate.google.com",
        "Google Translate",
        "https://translate.google.com/?text=%s",
        "translate",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeKind {
    Engine,
    Site,
    History,
    Provider,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomSiteSearch {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand_color: Option<String>,
}

impl CustomSiteSearch {
    pub fn host(&self) -> String {
        host_of(&self.url.replace("%s", "q"))
    }
}

pub fn custom_site_searches_from(sites: &[CustomSiteSearch]) -> Vec<CustomSiteSearch> {
    sites
        .iter()
        .filter(|s| {
            !s.id.trim().is_empty()
                && !s.name.trim().is_empty()
                && !s.keyword.trim().is_empty()
                && !s.keyword.trim().chars().any(char::is_whitespace)
                && valid_search_template(&s.url)
        })
        .map(|s| CustomSiteSearch {
            id: s.id.clone(),
            name: s.name.trim().to_owned(),
            keyword: s.keyword.trim().to_lowercase(),
            url: s.url.trim().to_owned(),
            brand_color: s
                .brand_color
                .as_deref()
                .and_then(|c| normalize_brand_color(c).ok().flatten()),
        })
        .collect()
}

pub fn validate_site_search(
    name: &str,
    keyword: &str,
    url: &str,
    brand_color: &str,
    sites: &[CustomSiteSearch],
    engines: &[SearchEngine],
    ignore_id: Option<&str>,
) -> Result<CustomSiteSearch, String> {
    let name = name.trim();
    let keyword = keyword.trim().to_lowercase();
    let url = url.trim();
    if name.is_empty() {
        return Err("Enter a name.".into());
    }
    if keyword.is_empty() {
        return Err("Enter a shortcut.".into());
    }
    if keyword.chars().any(char::is_whitespace) {
        return Err("The shortcut can't contain spaces.".into());
    }
    if !web_prefix(url) {
        return Err("Enter a URL that starts with http:// or https://.".into());
    }
    if !url.contains("%s") {
        return Err("The URL must contain %s where the search terms go.".into());
    }
    let brand_color = normalize_brand_color(brand_color)?;
    if sites
        .iter()
        .any(|s| Some(s.id.as_str()) != ignore_id && s.keyword.trim().to_lowercase() == keyword)
    {
        return Err(format!(
            "“{keyword}” is already used by another site search."
        ));
    }
    if engines
        .iter()
        .any(|e| e.custom && e.keyword.trim().to_lowercase() == keyword)
    {
        return Err(format!(
            "“{keyword}” is already used by another search engine."
        ));
    }
    Ok(CustomSiteSearch {
        id: String::new(),
        name: name.into(),
        keyword,
        url: url.into(),
        brand_color,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchScope {
    pub kind: ScopeKind,
    pub name: String,
    pub host: String,
    pub url: String,
    pub engine_id: Option<String>,
    pub provider_id: Option<String>,
    pub brand_color: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeywordProvider {
    pub id: String,
    pub title: String,
    pub keyword: String,
    pub host: String,
    pub url: String,
}

pub struct ScopeSources<'a> {
    pub engines: &'a [SearchEngine],
    pub custom_sites: &'a [CustomSiteSearch],
    pub hosts: &'a [String],
    pub providers: &'a [KeywordProvider],
    pub hosts_sorted: bool,
}

pub fn provider_scope(text: &str, providers: &[KeywordProvider]) -> Option<SearchScope> {
    let t = text.trim().to_lowercase();
    if t.is_empty() || t.chars().any(char::is_whitespace) {
        return None;
    }
    providers
        .iter()
        .find(|p| p.keyword.to_lowercase() == t)
        .map(|p| SearchScope {
            kind: ScopeKind::Provider,
            name: p.title.clone(),
            host: p.host.clone(),
            url: p.url.clone(),
            engine_id: None,
            provider_id: Some(p.id.clone()),
            brand_color: None,
        })
}

fn normalize(text: &str) -> String {
    let lower = text.trim().to_lowercase();
    let without_scheme = match lower.find("://") {
        Some(at) if lower[..at].chars().all(|c| c.is_ascii_lowercase()) && at > 0 => {
            lower[at + 3..].to_owned()
        }
        _ => lower,
    };
    let without_www = without_scheme
        .strip_prefix("www.")
        .map(str::to_owned)
        .unwrap_or(without_scheme);
    without_www
        .strip_suffix('/')
        .map(str::to_owned)
        .unwrap_or(without_www)
}

fn site_label(host: &str) -> &str {
    let mut parts = host.rsplit('.');
    parts.next();
    parts.next().unwrap_or(host)
}

fn engine_scope(engine: &SearchEngine) -> SearchScope {
    SearchScope {
        kind: ScopeKind::Engine,
        name: engine.name.clone(),
        host: engine.host(),
        url: engine.url.clone(),
        engine_id: Some(engine.id.clone()),
        provider_id: None,
        brand_color: engine.brand_color.clone(),
    }
}

fn custom_site_scope(site: &CustomSiteSearch) -> SearchScope {
    SearchScope {
        kind: ScopeKind::Site,
        name: site.name.clone(),
        host: site.host(),
        url: site.url.clone(),
        engine_id: None,
        provider_id: None,
        brand_color: site.brand_color.clone(),
    }
}

fn find_custom_keyword_scope(
    text: &str,
    normalized: &str,
    sources: &ScopeSources<'_>,
) -> Option<SearchScope> {
    let exact = text.trim().to_lowercase();
    if let Some(site) = sources
        .custom_sites
        .iter()
        .find(|s| s.keyword.trim().to_lowercase() == exact)
    {
        return Some(custom_site_scope(site));
    }
    if let Some(engine) = sources
        .engines
        .iter()
        .find(|e| e.custom && e.keyword.trim().to_lowercase() == exact)
    {
        return Some(engine_scope(engine));
    }
    if let Some(site) = sources
        .custom_sites
        .iter()
        .find(|s| normalize(&s.keyword) == normalized)
    {
        return Some(custom_site_scope(site));
    }
    sources
        .engines
        .iter()
        .find(|e| e.custom && normalize(&e.keyword) == normalized)
        .map(engine_scope)
}

fn find_custom_host_scope(host: &str, sources: &ScopeSources<'_>) -> Option<SearchScope> {
    if let Some(site) = sources.custom_sites.iter().find(|s| {
        let site_host = s.host();
        !site_host.is_empty() && site_host == host
    }) {
        return Some(custom_site_scope(site));
    }
    sources
        .engines
        .iter()
        .find(|e| {
            if !e.custom {
                return false;
            }
            let engine_host = e.host();
            !engine_host.is_empty() && engine_host == host
        })
        .map(engine_scope)
}

fn find_custom_label_scope(t: &str, host: &str, sources: &ScopeSources<'_>) -> Option<SearchScope> {
    if t != host || t.chars().count() < 3 {
        return None;
    }
    if let Some(site) = sources.custom_sites.iter().find(|s| {
        let site_host = s.host();
        site_host.split('.').count() == 2 && site_label(&site_host) == t
    }) {
        return Some(custom_site_scope(site));
    }
    sources
        .engines
        .iter()
        .find(|e| {
            if !e.custom {
                return false;
            }
            let engine_host = e.host();
            engine_host.split('.').count() == 2 && site_label(&engine_host) == t
        })
        .map(engine_scope)
}

pub fn find_scope(text: &str, sources: &ScopeSources<'_>) -> Option<SearchScope> {
    if let Some(provider) = provider_scope(text, sources.providers) {
        return Some(provider);
    }
    let t = normalize(text);
    if t.is_empty() || t.chars().any(char::is_whitespace) {
        return None;
    }
    let parsed = host_of(&format!("https://{t}"));
    let host = if parsed.is_empty() { t.clone() } else { parsed };
    if let Some(scope) = find_custom_keyword_scope(text, &t, sources) {
        return Some(scope);
    }
    if let Some(scope) = find_custom_host_scope(&host, sources) {
        return Some(scope);
    }
    for engine in sources.engines.iter().filter(|e| !e.custom) {
        let engine_host = engine.host();
        if engine.keyword.to_lowercase() == host
            || engine_host == host
            || (t.chars().count() >= 3 && t == site_label(&engine_host))
        {
            return Some(engine_scope(engine));
        }
    }
    for s in POPULAR_SITE_SEARCHES {
        let by_label = t == host
            && t.chars().count() >= 3
            && s.host.split('.').count() == 2
            && site_label(s.host) == t;
        let subdomain = host
            .strip_suffix(s.host)
            .is_some_and(|prefix| prefix.ends_with('.'));
        if s.host == host || subdomain || s.keyword == Some(t.as_str()) || by_label {
            return Some(SearchScope {
                kind: ScopeKind::Site,
                name: s.name.to_owned(),
                host: s.host.to_owned(),
                url: s.url.to_owned(),
                engine_id: None,
                provider_id: None,
                brand_color: None,
            });
        }
    }
    if let Some(scope) = find_custom_label_scope(&t, &host, sources) {
        return Some(scope);
    }
    if host.contains('.')
        && if sources.hosts_sorted {
            sources.hosts.binary_search(&host).is_ok()
        } else {
            sources.hosts.contains(&host)
        }
    {
        return Some(SearchScope {
            kind: ScopeKind::History,
            name: host.clone(),
            host,
            url: String::new(),
            engine_id: None,
            provider_id: None,
            brand_color: None,
        });
    }
    None
}

pub fn scoped_search_url(
    scope: &SearchScope,
    query: &str,
    default_engine: &SearchEngine,
) -> String {
    match scope.kind {
        ScopeKind::History => {
            default_engine.search_url(&format!("site:{} {}", scope.host, query.trim()))
        }
        ScopeKind::Provider if scope.url.is_empty() => default_engine.search_url(query),
        _ => search_url_for(&scope.url, query),
    }
}

pub fn offered_site_search(
    typed: &str,
    completion: &str,
    sources: &ScopeSources<'_>,
) -> Option<SearchScope> {
    let t = typed.trim();
    if t.is_empty() || t.chars().any(char::is_whitespace) {
        return None;
    }
    if let Some(provider) = provider_scope(typed, sources.providers) {
        return Some(provider);
    }
    let normalized = normalize(typed);
    if let Some(scope) = find_custom_keyword_scope(typed, &normalized, sources) {
        return Some(scope);
    }
    let completed = find_scope(&format!("{typed}{completion}"), sources);
    if let Some(direct) = find_scope(typed, sources)
        && direct.kind != ScopeKind::History
        && completed
            .as_ref()
            .is_none_or(|scope| scope.kind == ScopeKind::History)
    {
        return Some(direct);
    }
    completed
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeywordBySpace {
    pub keyword: String,
    pub from: String,
}

pub fn keyword_by_space(typed: &str, next: &str) -> Option<KeywordBySpace> {
    if typed.trim().is_empty()
        || typed.ends_with(char::is_whitespace)
        || next != format!("{typed} ")
    {
        return None;
    }
    Some(KeywordBySpace {
        keyword: typed.to_owned(),
        from: next.to_owned(),
    })
}

pub fn keyword_scope(text: &str, sources: &ScopeSources<'_>) -> Option<SearchScope> {
    let trimmed = text.trim();
    let bare = match trimmed.find("://") {
        Some(at) if at > 0 && trimmed[..at].chars().all(|c| c.is_ascii_alphabetic()) => {
            &trimmed[at + 3..]
        }
        _ => trimmed,
    };
    let bare = bare.strip_suffix('/').unwrap_or(bare);
    if bare.contains(['/', '?', '#', ':', '@']) {
        return None;
    }
    let scope = find_scope(text, sources)?;
    if scope.kind == ScopeKind::Provider || bare.contains('.') {
        return Some(scope);
    }
    if scope.kind == ScopeKind::Site {
        let lower = text.trim().to_lowercase();
        let norm = normalize(text);
        let matches_custom_keyword = sources
            .custom_sites
            .iter()
            .any(|s| s.keyword.trim().to_lowercase() == lower || normalize(&s.keyword) == norm);
        return matches_custom_keyword.then_some(scope);
    }
    if scope.kind != ScopeKind::Engine {
        return None;
    }
    let engine = sources
        .engines
        .iter()
        .find(|e| Some(&e.id) == scope.engine_id.as_ref())?;
    (engine.keyword.trim().to_lowercase() == text.trim().to_lowercase()
        || normalize(&engine.keyword) == normalize(text))
    .then_some(scope)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeKey {
    Tab,
    Backspace,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub ctrl: bool,
}

pub struct SiteSearchKeyState<'a> {
    pub typed: &'a str,
    pub completion: &'a str,
    pub scope: Option<&'a SearchScope>,
    pub offered: Option<&'a SearchScope>,
    pub scope_from: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteSearchKey {
    Enter { scope: SearchScope, from: String },
    Leave { text: String },
    Accept { text: String },
}

pub fn site_search_key(
    key: ScopeKey,
    modifiers: KeyModifiers,
    state: &SiteSearchKeyState<'_>,
) -> Option<SiteSearchKey> {
    match key {
        ScopeKey::Tab if !modifiers.shift && !modifiers.ctrl => {
            if let (None, Some(offered)) = (state.scope, state.offered) {
                return Some(SiteSearchKey::Enter {
                    scope: offered.clone(),
                    from: format!("{}{}", state.typed, state.completion),
                });
            }
            (!state.completion.is_empty()).then(|| SiteSearchKey::Accept {
                text: format!("{}{}", state.typed, state.completion),
            })
        }
        ScopeKey::Backspace if modifiers == KeyModifiers::default() && state.scope.is_some() => {
            Some(SiteSearchKey::Leave {
                text: state.scope_from.to_owned(),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::omnibox::engines::built_in_engines;

    fn sources<'a>(engines: &'a [SearchEngine], hosts: &'a [String]) -> ScopeSources<'a> {
        ScopeSources {
            engines,
            custom_sites: &[],
            hosts,
            providers: &[],
            hosts_sorted: false,
        }
    }

    fn sources_with_sites<'a>(
        engines: &'a [SearchEngine],
        custom_sites: &'a [CustomSiteSearch],
        hosts: &'a [String],
    ) -> ScopeSources<'a> {
        ScopeSources {
            engines,
            custom_sites,
            hosts,
            providers: &[],
            hosts_sorted: false,
        }
    }

    #[test]
    fn popular_sites_and_engines_offer_their_own_search() {
        let engines = built_in_engines();
        let hosts = vec!["docs.rs".to_owned()];
        let s = sources(&engines, &hosts);
        let youtube = find_scope("youtube.com", &s).expect("youtube");
        assert_eq!(youtube.kind, ScopeKind::Site);
        assert_eq!(youtube.name, "YouTube");
        assert_eq!(
            find_scope("youtube", &s).map(|s| s.name),
            Some("YouTube".into())
        );
        assert_eq!(
            find_scope("maps", &s).map(|s| s.name),
            Some("Google Maps".into())
        );
        assert_eq!(find_scope("you", &s), None);
        assert_eq!(find_scope("you tube", &s), None);
        let docs = find_scope("docs.rs", &s).expect("history host");
        assert_eq!(docs.kind, ScopeKind::History);
        assert!(find_scope("bing.com", &s).is_some_and(|s| s.kind == ScopeKind::Engine));
    }

    #[test]
    fn scoped_urls_fill_the_site_template_or_search_the_host() {
        let engines = built_in_engines();
        let s = sources(&engines, &[]);
        let youtube = find_scope("youtube.com", &s).expect("youtube");
        assert_eq!(
            scoped_search_url(&youtube, "cats", &engines[0]),
            "https://www.youtube.com/results?search_query=cats"
        );
        let history = SearchScope {
            kind: ScopeKind::History,
            name: "docs.rs".into(),
            host: "docs.rs".into(),
            url: String::new(),
            engine_id: None,
            provider_id: None,
            brand_color: None,
        };
        assert!(scoped_search_url(&history, "serde", &engines[0]).contains("site%3Adocs.rs"));
    }

    #[test]
    fn space_enters_a_scope_only_after_a_host_or_an_engine_keyword() {
        let engines = built_in_engines();
        let s = sources(&engines, &[]);
        assert_eq!(
            keyword_by_space("youtube.com", "youtube.com "),
            Some(KeywordBySpace {
                keyword: "youtube.com".into(),
                from: "youtube.com ".into()
            })
        );
        assert_eq!(keyword_by_space("youtube.com ", "youtube.com  "), None);
        assert!(keyword_scope("youtube.com", &s).is_some());
        assert!(keyword_scope("youtube", &s).is_none());
        assert!(keyword_scope("youtube.com/watch", &s).is_none());
    }

    #[test]
    fn tab_to_search_on_claude_ai_opens_a_prompt_on_claude() {
        let engines = built_in_engines();
        let hosts = vec!["claude.ai".to_owned()];
        let with_history = sources(&engines, &hosts);
        let scope = find_scope("claude.ai", &with_history).expect("claude scope");
        assert_eq!(
            scope,
            SearchScope {
                kind: ScopeKind::Engine,
                name: "Claude".into(),
                host: "claude.ai".into(),
                url: "https://claude.ai/new?q=%s".into(),
                engine_id: Some("claude".into()),
                provider_id: None,
                brand_color: None,
            }
        );
        assert_eq!(
            scoped_search_url(&scope, "hello world", &engines[0]),
            "https://claude.ai/new?q=hello%20world"
        );
        let plain = sources(&engines, &[]);
        let offered = offered_site_search("cla", "ude.ai", &plain);
        let state = SiteSearchKeyState {
            typed: "cla",
            completion: "ude.ai",
            scope: None,
            offered: offered.as_ref(),
            scope_from: "",
        };
        assert!(matches!(
            site_search_key(ScopeKey::Tab, KeyModifiers::default(), &state),
            Some(SiteSearchKey::Enter { scope, from })
                if scope.kind == ScopeKind::Engine && scope.name == "Claude" && from == "claude.ai"
        ));
        assert_eq!(
            find_scope("claude", &plain).and_then(|s| s.engine_id),
            Some("claude".into())
        );
    }

    #[test]
    fn tab_enters_the_offered_scope_and_backspace_leaves_it() {
        let engines = built_in_engines();
        let s = sources(&engines, &[]);
        let offered = offered_site_search("you", "tube.com", &s);
        assert!(offered.is_some());
        let state = SiteSearchKeyState {
            typed: "you",
            completion: "tube.com",
            scope: None,
            offered: offered.as_ref(),
            scope_from: "",
        };
        assert!(matches!(
            site_search_key(ScopeKey::Tab, KeyModifiers::default(), &state),
            Some(SiteSearchKey::Enter { from, .. }) if from == "youtube.com"
        ));
        let scope = offered.expect("scope");
        let inside = SiteSearchKeyState {
            typed: "",
            completion: "",
            scope: Some(&scope),
            offered: None,
            scope_from: "youtube.com",
        };
        assert_eq!(
            site_search_key(ScopeKey::Backspace, KeyModifiers::default(), &inside),
            Some(SiteSearchKey::Leave {
                text: "youtube.com".into()
            })
        );
        let plain = SiteSearchKeyState {
            typed: "gi",
            completion: "thub.com",
            scope: None,
            offered: None,
            scope_from: "",
        };
        assert_eq!(
            site_search_key(ScopeKey::Tab, KeyModifiers::default(), &plain),
            Some(SiteSearchKey::Accept {
                text: "github.com".into()
            })
        );
    }

    #[test]
    fn custom_and_builtin_site_search_beat_history_inline_completion() {
        let mut engines = built_in_engines();
        let hosts = vec!["maps.app.goo.gl".to_owned(), "docs.rs".to_owned()];
        let builtin_sources = sources(&engines, &hosts);
        let offered_builtin =
            offered_site_search("maps", ".app.goo.gl", &builtin_sources).expect("built-in maps");
        assert_eq!(offered_builtin.kind, ScopeKind::Site);
        assert_eq!(offered_builtin.name, "Google Maps");
        assert_eq!(
            offered_site_search("docs", ".rs", &builtin_sources).map(|s| (s.kind, s.host)),
            Some((ScopeKind::History, "docs.rs".into()))
        );

        engines.push(SearchEngine {
            id: "custom-maps".into(),
            name: "My Maps".into(),
            keyword: "maps".into(),
            url: "https://www.google.com/maps/search/%s".into(),
            suggest_url: None,
            custom: true,
            extension: None,
            brand_color: None,
        });
        let custom_sources = sources(&engines, &hosts);
        let offered_custom =
            offered_site_search("maps", ".app.goo.gl", &custom_sources).expect("custom maps");
        assert_eq!(offered_custom.kind, ScopeKind::Engine);
        assert_eq!(offered_custom.name, "My Maps");
        assert_eq!(offered_custom.engine_id.as_deref(), Some("custom-maps"));
        assert_eq!(
            scoped_search_url(&offered_custom, "coffee", &engines[0]),
            "https://www.google.com/maps/search/coffee"
        );
    }

    #[test]
    fn exact_custom_keyword_beats_earlier_normalized_custom_keyword() {
        let mut engines = built_in_engines();
        engines.push(SearchEngine {
            id: "www-docs".into(),
            name: "WWW Docs".into(),
            keyword: "www.docs.rs".into(),
            url: "https://www.docs.rs/search?q=%s".into(),
            suggest_url: None,
            custom: true,
            extension: None,
            brand_color: None,
        });
        engines.push(SearchEngine {
            id: "exact-docs".into(),
            name: "Exact Docs".into(),
            keyword: "docs.rs".into(),
            url: "https://docs.rs/releases/search?query=%s".into(),
            suggest_url: None,
            custom: true,
            extension: None,
            brand_color: None,
        });
        let s = sources(&engines, &[]);
        assert_eq!(
            find_scope("docs.rs", &s).and_then(|scope| scope.engine_id),
            Some("exact-docs".into())
        );
        assert_eq!(
            offered_site_search("docs.rs", "/serde", &s).and_then(|scope| scope.engine_id),
            Some("exact-docs".into())
        );
        assert_eq!(
            find_scope("www.docs.rs", &s).and_then(|scope| scope.engine_id),
            Some("www-docs".into())
        );
        assert_eq!(
            offered_site_search("www.docs.rs", "/serde", &s).and_then(|scope| scope.engine_id),
            Some("www-docs".into())
        );
        assert_eq!(
            find_scope("https://docs.rs/", &s).and_then(|scope| scope.engine_id),
            Some("www-docs".into())
        );
    }

    #[test]
    fn custom_engine_host_beats_history_site_fallback() {
        let mut engines = built_in_engines();
        engines.push(SearchEngine {
            id: "custom-prshv".into(),
            name: "Prshv".into(),
            keyword: "prshv".into(),
            url: "https://prshv.com/search?q=%s".into(),
            suggest_url: None,
            custom: true,
            extension: None,
            brand_color: Some("#6366F1".into()),
        });
        let hosts = vec!["prshv.com".to_owned()];
        let s = sources(&engines, &hosts);
        let scope = find_scope("prshv.com", &s).expect("prshv.com scope");
        assert_eq!(scope.brand_color.as_deref(), Some("#6366F1"));
        assert_eq!(
            scoped_search_url(&scope, "test xyz", &engines[0]),
            "https://prshv.com/search?q=test%20xyz"
        );
    }

    #[test]
    fn custom_site_search_resolves_by_keyword_host_completion_and_space() {
        let engines = built_in_engines();
        let custom_sites = vec![CustomSiteSearch {
            id: "site-prshv".into(),
            name: "Prshv".into(),
            keyword: "p".into(),
            url: "https://prshv.com/search?q=%s".into(),
            brand_color: Some("#6366F1".into()),
        }];
        let hosts = vec!["prshv.com".to_owned()];
        let s = sources_with_sites(&engines, &custom_sites, &hosts);

        let by_host = find_scope("prshv.com", &s).expect("host scope");
        assert_eq!(by_host.kind, ScopeKind::Site);
        assert_eq!(by_host.name, "Prshv");
        assert_eq!(by_host.host, "prshv.com");
        assert_eq!(by_host.brand_color.as_deref(), Some("#6366F1"));
        assert_eq!(
            scoped_search_url(&by_host, "test xyz", &engines[0]),
            "https://prshv.com/search?q=test%20xyz"
        );

        let by_keyword = find_scope("p", &s).expect("keyword scope");
        assert_eq!(by_keyword, by_host);

        let by_www = find_scope("www.prshv.com", &s).expect("www host");
        assert_eq!(by_www, by_host);

        let by_completion = offered_site_search("prsh", "v.com", &s).expect("completion");
        assert_eq!(by_completion, by_host);

        let by_label = find_scope("prshv", &s).expect("label scope");
        assert_eq!(by_label, by_host);

        assert_eq!(keyword_scope("p", &s), Some(by_host.clone()));
        assert_eq!(keyword_scope("prshv.com", &s), Some(by_host));
        assert_eq!(keyword_scope("prshv", &s), None);
    }

    #[test]
    fn validate_site_search_checks_fields_brand_color_and_duplicates() {
        let mut engines = built_in_engines();
        engines.push(SearchEngine {
            id: "e1".into(),
            name: "Custom Docs".into(),
            keyword: "docs".into(),
            url: "https://docs.rs/?q=%s".into(),
            suggest_url: None,
            custom: true,
            extension: None,
            brand_color: None,
        });
        let existing = vec![CustomSiteSearch {
            id: "s1".into(),
            name: "Prshv".into(),
            keyword: "prshv".into(),
            url: "https://prshv.com/search?q=%s".into(),
            brand_color: None,
        }];
        let created = validate_site_search(
            "Phind",
            "ph",
            "https://www.phind.com/search?q=%s",
            "#20808d",
            &existing,
            &engines,
            None,
        )
        .expect("valid");
        assert_eq!(created.brand_color.as_deref(), Some("#20808D"));

        let short_hex = validate_site_search(
            "Short",
            "sh",
            "https://short.example/?q=%s",
            "f0a",
            &existing,
            &engines,
            None,
        )
        .expect("short hex");
        assert_eq!(short_hex.brand_color.as_deref(), Some("#FF00AA"));

        assert!(
            validate_site_search(
                "Bad Color",
                "bc",
                "https://bad.example/?q=%s",
                "#12345",
                &existing,
                &engines,
                None
            )
            .is_err()
        );
        assert!(
            validate_site_search(
                "Dup Site",
                "prshv",
                "https://other.example/?q=%s",
                "",
                &existing,
                &engines,
                None
            )
            .unwrap_err()
            .contains("site search")
        );
        assert!(
            validate_site_search(
                "Self Edit",
                "prshv",
                "https://prshv.com/search?q=%s",
                "",
                &existing,
                &engines,
                Some("s1")
            )
            .is_ok()
        );
        assert!(
            validate_site_search(
                "Dup Custom Engine",
                "docs",
                "https://docs.example/?q=%s",
                "",
                &existing,
                &engines,
                None
            )
            .unwrap_err()
            .contains("search engine")
        );
        assert!(
            validate_site_search(
                "Custom GitHub",
                "github.com",
                "https://github.com/search?q=%s&type=code",
                "#24292F",
                &existing,
                &engines,
                None
            )
            .is_ok()
        );
    }
}
