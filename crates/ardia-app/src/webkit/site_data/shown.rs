use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ardia_state::engines::tab_engine;
use ardia_state::model::PageEngine;
use ardia_state::{BrowserState, TabId};
use parking_lot::Mutex;

use super::{
    bare_domain, covered_by, domain_of_key, host_of_origin, knows_host, site_of_host, web_origin,
};

pub const LEFT_WEBKIT_GRACE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    profile: String,
    host: String,
    site: String,
}

#[derive(Clone, Debug)]
struct Left {
    host: String,
    site: String,
    at: Instant,
}

#[derive(Default)]
struct ShownState {
    shown: HashMap<TabId, Shown>,
    left: HashMap<String, Left>,
    loading: HashMap<String, usize>,
    generations: HashMap<String, u64>,
}

static SHOWN: Mutex<Option<ShownState>> = Mutex::new(None);

fn with_shown<T>(run: impl FnOnce(&mut ShownState) -> T) -> T {
    let mut guard = SHOWN.lock();
    run(guard.get_or_insert_with(ShownState::default))
}

fn resolved_site(host: &str, cached_site: &str) -> String {
    if knows_host(host) {
        site_of_host(host)
    } else if !cached_site.is_empty() {
        cached_site.to_owned()
    } else {
        bare_domain(host)
    }
}

fn leave(state: &mut ShownState, shown: Shown, now: Instant) {
    state
        .left
        .retain(|_, left| now.saturating_duration_since(left.at) < LEFT_WEBKIT_GRACE);
    let site = resolved_site(&shown.host, &shown.site);
    state.left.insert(
        format!("{}|{}", shown.profile, shown.host),
        Left {
            host: shown.host,
            site,
            at: now,
        },
    );
}

pub fn note_domain_resolved(host: &str, site: &str) {
    let bare = bare_domain(host);
    let resolved = bare_domain(site);
    if bare.is_empty() || resolved.is_empty() {
        return;
    }
    with_shown(|shown_state| {
        for shown in shown_state.shown.values_mut() {
            if bare_domain(&shown.host) == bare {
                shown.site = resolved.clone();
            }
        }
        for left in shown_state.left.values_mut() {
            if bare_domain(&left.host) == bare {
                left.site = resolved.clone();
            }
        }
    });
}

fn still_shown(state: &BrowserState, tab: &TabId, profile: &str) -> bool {
    let Some(listed) = state.tab(tab.as_str()) else {
        return false;
    };
    !listed.is_incognito()
        && tab_engine(state, tab.as_str()) == PageEngine::Webkit
        && listed.page.has_page()
        && state.engine_profile(&listed.profile_id) == profile
}

pub fn note_webkit_shown(state: &BrowserState, tab: &TabId, url: &str) {
    note_webkit_shown_at(state, tab, url, Instant::now());
}

pub fn note_webkit_shown_at(state: &BrowserState, tab: &TabId, url: &str, now: Instant) {
    let listed = state.tab(tab.as_str());
    let origin = listed
        .filter(|t| !t.is_incognito())
        .and_then(|_| web_origin(url));
    let host = origin
        .as_deref()
        .map(host_of_origin)
        .filter(|h| !h.is_empty());
    let profile = listed
        .map(|t| state.engine_profile(&t.profile_id))
        .unwrap_or_default();
    with_shown(|shown_state| {
        if let Some(host) = &host {
            let fresh_site = knows_host(host).then(|| site_of_host(host));
            if let Some(was) = shown_state.shown.get_mut(tab)
                && was.profile == profile
            {
                let prev_site = resolved_site(&was.host, &was.site);
                let next_site = match &fresh_site {
                    Some(site) => site.clone(),
                    None if bare_domain(&was.host) == bare_domain(host) => prev_site.clone(),
                    None => bare_domain(host),
                };
                if prev_site == next_site {
                    was.host = host.clone();
                    was.site = next_site;
                    return;
                }
            }
        }
        let was = shown_state.shown.remove(tab);
        if let Some(was) = was {
            leave(shown_state, was, now);
        }
        if let Some(host) = host {
            let site = site_of_host(&host);
            let already_live = shown_state.shown.iter().any(|(other_tab, shown)| {
                shown.profile == profile
                    && resolved_site(&shown.host, &shown.site) == site
                    && still_shown(state, other_tab, &profile)
            });
            if !already_live {
                *shown_state
                    .generations
                    .entry(format!("{profile}|{site}"))
                    .or_insert(0) += 1;
            }
            shown_state.shown.insert(
                tab.clone(),
                Shown {
                    profile,
                    host,
                    site,
                },
            );
        }
    });
}

pub fn forget_webkit_shown_tab(tab: &TabId) {
    forget_webkit_shown_tab_at(tab, Instant::now());
}

pub fn forget_webkit_shown_tab_at(tab: &TabId, now: Instant) {
    with_shown(|shown_state| {
        if let Some(was) = shown_state.shown.remove(tab) {
            leave(shown_state, was, now);
        }
    });
}

pub fn forget_hidden_webkit_tabs(state: &BrowserState) {
    forget_hidden_webkit_tabs_at(state, Instant::now());
}

pub fn forget_hidden_webkit_tabs_at(state: &BrowserState, now: Instant) {
    let known_profiles: HashSet<String> = state
        .profiles
        .values()
        .map(|p| p.engine_profile())
        .collect();
    with_shown(|shown_state| {
        let gone: Vec<TabId> = shown_state
            .shown
            .iter()
            .filter(|(tab, shown)| {
                known_profiles.contains(&shown.profile) && !still_shown(state, tab, &shown.profile)
            })
            .map(|(tab, _)| tab.clone())
            .collect();
        for tab in gone {
            if let Some(was) = shown_state.shown.remove(&tab) {
                leave(shown_state, was, now);
            }
        }
    });
}

pub fn shown_now(state: &BrowserState, profile: &str, site: &str) -> bool {
    with_shown(|shown_state| {
        shown_state.shown.iter().any(|(tab, shown)| {
            shown.profile == profile
                && resolved_site(&shown.host, &shown.site) == site
                && still_shown(state, tab, profile)
        })
    })
}

pub fn loading_and_live_sites(state: &BrowserState, profile: &str) -> Vec<String> {
    with_shown(|shown_state| {
        let prefix = format!("{profile}|");
        let mut sites = HashSet::new();
        for (tab, shown) in &shown_state.shown {
            if shown.profile == profile && still_shown(state, tab, profile) {
                let site = resolved_site(&shown.host, &shown.site);
                if shown_state.loading.contains_key(&format!("{prefix}{site}")) {
                    sites.insert(site);
                }
            }
        }
        sites.into_iter().collect()
    })
}

pub fn reverse_blocked_sites(state: &BrowserState, profile: &str) -> Vec<String> {
    reverse_blocked_sites_at(state, profile, Instant::now())
}

pub fn reverse_blocked_sites_at(state: &BrowserState, profile: &str, now: Instant) -> Vec<String> {
    with_shown(|shown_state| {
        let mut live = HashSet::new();
        for (tab, shown) in &shown_state.shown {
            if shown.profile == profile && still_shown(state, tab, profile) {
                live.insert(resolved_site(&shown.host, &shown.site));
            }
        }
        let prefix = format!("{profile}|");
        let mut blocked = HashSet::new();
        for (key, left) in &shown_state.left {
            if now.saturating_duration_since(left.at) < LEFT_WEBKIT_GRACE
                && key.starts_with(&prefix)
            {
                let site = resolved_site(&left.host, &left.site);
                if !live.contains(&site) {
                    blocked.insert(site);
                }
            }
        }
        for key in shown_state.loading.keys() {
            if let Some(site) = key.strip_prefix(&prefix)
                && live.contains(site)
            {
                blocked.insert(site.to_owned());
            }
        }
        blocked.into_iter().collect()
    })
}

pub fn recently_left(profile: &str, site: &str) -> bool {
    recently_left_at(profile, site, Instant::now())
}

pub fn recently_left_at(profile: &str, site: &str, now: Instant) -> bool {
    with_shown(|shown_state| {
        let prefix = format!("{profile}|");
        shown_state.left.iter().any(|(key, left)| {
            now.saturating_duration_since(left.at) < LEFT_WEBKIT_GRACE
                && key.starts_with(&prefix)
                && resolved_site(&left.host, &left.site) == site
        })
    })
}

pub fn is_loading_into_webkit(profile: &str, site: &str) -> bool {
    let key = format!("{profile}|{site}");
    with_shown(|shown_state| shown_state.loading.contains_key(&key))
}

pub struct LoadingIntoWebKit {
    key: String,
}

impl Drop for LoadingIntoWebKit {
    fn drop(&mut self) {
        with_shown(|shown_state| {
            if let Some(count) = shown_state.loading.get_mut(&self.key) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    shown_state.loading.remove(&self.key);
                }
            }
        });
    }
}

pub fn begin_loading_into_webkit(profile: &str, site: &str) -> LoadingIntoWebKit {
    let key = format!("{profile}|{site}");
    with_shown(|shown_state| {
        let count = shown_state.loading.entry(key.clone()).or_insert(0);
        if *count == 0 {
            *shown_state.generations.entry(key.clone()).or_insert(0) += 1;
        }
        *count += 1;
    });
    LoadingIntoWebKit { key }
}

pub fn sites_in_webkit(state: &BrowserState, profile: &str) -> Vec<String> {
    sites_in_webkit_at(state, profile, Instant::now())
}

pub fn sites_in_webkit_at(state: &BrowserState, profile: &str, now: Instant) -> Vec<String> {
    sites_in_webkit_with_generations_at(state, profile, now)
        .into_iter()
        .map(|(site, _)| site)
        .collect()
}

pub fn sites_in_webkit_with_generations(state: &BrowserState, profile: &str) -> Vec<(String, u64)> {
    sites_in_webkit_with_generations_at(state, profile, Instant::now())
}

pub fn sites_in_webkit_with_generations_at(
    state: &BrowserState,
    profile: &str,
    now: Instant,
) -> Vec<(String, u64)> {
    with_shown(|shown_state| {
        let gone: Vec<TabId> = shown_state
            .shown
            .iter()
            .filter(|(tab, shown)| shown.profile == profile && !still_shown(state, tab, profile))
            .map(|(tab, _)| tab.clone())
            .collect();
        for tab in gone {
            if let Some(was) = shown_state.shown.remove(&tab) {
                leave(shown_state, was, now);
            }
        }
        let mut sites = HashSet::new();
        for (tab, shown) in &shown_state.shown {
            if shown.profile == profile && still_shown(state, tab, profile) {
                sites.insert(resolved_site(&shown.host, &shown.site));
            }
        }
        let prefix = format!("{profile}|");
        for (key, left) in &shown_state.left {
            if now.saturating_duration_since(left.at) < LEFT_WEBKIT_GRACE
                && key.starts_with(&prefix)
            {
                sites.insert(resolved_site(&left.host, &left.site));
            }
        }
        sites
            .into_iter()
            .filter_map(|site| {
                let key = format!("{profile}|{site}");
                if shown_state.loading.contains_key(&key) {
                    None
                } else {
                    let generation = shown_state.generations.get(&key).copied().unwrap_or(0);
                    Some((site, generation))
                }
            })
            .collect()
    })
}

fn cookie_reaches(cookie_domain: &str, site: &str) -> bool {
    let bare = bare_domain(cookie_domain);
    covered_by(cookie_domain, &[site.to_owned()])
        || (cookie_domain.starts_with('.') && covered_by(site, &[bare]))
}

fn cookie_matches_site(domain: &str, site: &str) -> bool {
    if knows_host(domain) {
        site_of_host(domain) == site
    } else {
        cookie_reaches(domain, site)
    }
}

fn cookie_blocks_site(domain: &str, site: &str) -> bool {
    cookie_matches_site(domain, site)
        || (!knows_host(site) && domain.starts_with('.') && cookie_reaches(domain, site))
}

pub fn cookie_matches_any_site(key: &str, fallback: &str, sites: &[String]) -> bool {
    let domain = domain_of_key(key);
    let target = if domain.is_empty() { fallback } else { domain };
    sites.iter().any(|site| cookie_blocks_site(target, site))
}

pub fn webkit_drops_count_for(sites: Vec<String>) -> impl Fn(&str) -> bool {
    move |key: &str| {
        let domain = domain_of_key(key);
        sites.iter().any(|site| cookie_matches_site(domain, site))
    }
}
