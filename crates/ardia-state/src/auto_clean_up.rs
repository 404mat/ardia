use std::collections::{HashMap, HashSet};

use crate::groups::pinned_group_members;
use crate::model::Millis;
use crate::state::BrowserState;
use crate::tab_share::{family_key, shares_tabs};
use crate::tabs::Tab;
use crate::windows::WindowKind;
use crate::{ProfileId, TabId, WindowId};

pub const RECHECK_MS: Millis = 30 * 60 * 1000;
pub const RETRY_FLOOR_MS: Millis = 1000;
pub const MAX_CLEANED: usize = crate::closed::MAX_CLEANED;
const HIDDEN_REPLACES_CLEANED_AFTER_MS: Millis = 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, Default)]
pub struct Deselected {
    at: HashMap<String, Millis>,
}

impl Deselected {
    pub fn note(&mut self, s: &BrowserState, ids: &[TabId], at: Millis) {
        let open: HashSet<String> = s
            .tabs
            .values()
            .flat_map(|t| [t.id.as_str().to_owned(), family_key(t)])
            .collect();
        self.at.retain(|key, _| open.contains(key));
        let left: HashSet<String> = ids
            .iter()
            .filter_map(|id| s.tabs.get(id))
            .map(|t| family_key(t))
            .collect();
        if left.is_empty() {
            return;
        }
        for key in &left {
            self.at.insert(key.clone(), at);
        }
        for t in s.tabs.values() {
            if left.contains(&family_key(t)) {
                self.at.insert(t.id.as_str().to_owned(), at);
            }
        }
    }

    fn of(&self, key: &str) -> Millis {
        self.at.get(key).copied().unwrap_or(0)
    }
}

pub fn active_tab_in(
    s: &BrowserState,
    window: &WindowId,
    profile: Option<&ProfileId>,
) -> Option<TabId> {
    let w = s.windows.get(window)?;
    let id = w.active_tab_ids.get(profile.unwrap_or(&w.profile_id))?;
    s.tabs
        .get(id)
        .is_some_and(|t| t.window_id == *window)
        .then(|| id.clone())
}

pub fn deselected_tabs(s: &BrowserState, prev: &BrowserState) -> Vec<TabId> {
    let mut left = Vec::new();
    for (id, w) in s.windows.iter() {
        if prev
            .windows
            .get(id)
            .is_some_and(|was| std::sync::Arc::ptr_eq(was, w))
        {
            continue;
        }
        let was = active_tab_in(prev, id, None);
        if let Some(was) = was
            && Some(&was) != active_tab_in(s, id, None).as_ref()
        {
            left.push(was);
        }
    }
    left
}

fn regular(s: &BrowserState, window: &WindowId) -> bool {
    s.windows
        .get(window)
        .is_some_and(|w| w.kind == WindowKind::Main)
}

fn shared_latest(s: &BrowserState, at: impl Fn(&Tab) -> Millis) -> Option<HashMap<String, Millis>> {
    if !shares_tabs(s) {
        return None;
    }
    let pinned_members = pinned_group_members(&s.groups);
    let in_split: HashSet<TabId> = s.splits.values().flat_map(|v| v.tab_ids()).collect();
    let member = |t: &Tab| {
        t.pin.is_none()
            && !t.url.is_empty()
            && t.live_item.is_none()
            && !t.live.peek
            && !pinned_members.contains(&t.id)
            && !in_split.contains(&t.id)
    };
    let mut out = HashMap::new();
    for t in s.tabs.values() {
        if !regular(s, &t.window_id) || !member(t) {
            continue;
        }
        let latest = out.entry(family_key(t)).or_insert(0);
        *latest = (*latest).max(at(t));
    }
    Some(out)
}

struct LastUse<'a> {
    used: Option<HashMap<String, Millis>>,
    restored: Option<HashMap<String, Millis>>,
    deselected: &'a Deselected,
}

impl LastUse<'_> {
    fn of<'a>(s: &BrowserState, deselected: &'a Deselected) -> LastUse<'a> {
        LastUse {
            used: shared_latest(s, |t| t.last_active_at),
            restored: shared_latest(s, |t| t.restored_at.unwrap_or(0)),
            deselected,
        }
    }

    fn used(&self, t: &Tab) -> Millis {
        self.used
            .as_ref()
            .and_then(|m| m.get(&family_key(t)).copied())
            .unwrap_or(t.last_active_at)
    }

    fn restored(&self, t: &Tab) -> Millis {
        self.restored
            .as_ref()
            .and_then(|m| m.get(&family_key(t)).copied())
            .unwrap_or_else(|| t.restored_at.unwrap_or(0))
    }

    fn recency(&self, t: &Tab) -> Millis {
        self.used(t).max(self.restored(t))
    }

    fn last_used(&self, t: &Tab) -> Millis {
        self.used(t)
            .max(self.deselected.of(t.id.as_str()))
            .max(self.deselected.of(&family_key(t)))
            .max(self.restored(t))
    }
}

fn protected_families(s: &BrowserState) -> HashSet<String> {
    let showing: HashSet<&ProfileId> = s.windows.values().map(|w| &w.profile_id).collect();
    let mut out = HashSet::new();
    for w in s.windows.values() {
        for (profile, id) in &w.active_tab_ids {
            if *profile != w.profile_id && showing.contains(profile) {
                continue;
            }
            if let Some(t) = s.tabs.get(id).filter(|t| t.window_id == w.id) {
                out.insert(family_key(t));
            }
        }
    }
    out
}

struct Inactivity<'a> {
    last: LastUse<'a>,
    active: Option<TabId>,
    grouped: HashSet<TabId>,
    in_split: HashSet<TabId>,
    kept: HashSet<String>,
}

impl<'a> Inactivity<'a> {
    fn of(
        s: &BrowserState,
        window: &WindowId,
        profile: Option<&ProfileId>,
        deselected: &'a Deselected,
    ) -> Inactivity<'a> {
        Inactivity {
            last: LastUse::of(s, deselected),
            active: active_tab_in(s, window, profile),
            grouped: s
                .groups
                .values()
                .flat_map(|g| g.tab_ids.iter().cloned())
                .collect(),
            in_split: s.splits.values().flat_map(|v| v.tab_ids()).collect(),
            kept: protected_families(s),
        }
    }

    fn keep(&self, s: &BrowserState, t: &Tab) -> bool {
        Some(&t.id) == self.active.as_ref()
            || self.kept.contains(&family_key(t))
            || s.in_pinned_container(t.id.as_str())
            || t.live.audible
    }

    fn expires(&self, s: &BrowserState, t: &Tab) -> bool {
        !self.keep(s, t) && !self.grouped.contains(&t.id) && !self.in_split.contains(&t.id)
    }
}

fn swept_view(s: &BrowserState, window: &WindowId, profile: Option<&ProfileId>) -> Vec<TabId> {
    let view: Vec<TabId> = s
        .view_tabs(window.as_str(), profile)
        .into_iter()
        .map(|t| t.id.clone())
        .collect();
    let shown = s.windows.get(window).map(|w| &w.profile_id);
    if profile.is_none() || profile == shown {
        return view;
    }
    let on_screen: HashSet<String> = s
        .windows
        .values()
        .flat_map(|w| s.view_tabs(w.id.as_str(), None))
        .map(|t| family_key(t))
        .collect();
    view.into_iter()
        .filter(|id| {
            s.tabs
                .get(id)
                .is_some_and(|t| !on_screen.contains(&family_key(t)))
        })
        .collect()
}

fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(page, _)| page)
}

pub fn candidates(
    s: &BrowserState,
    window: &WindowId,
    inactive_for: Millis,
    now: Millis,
    profile: Option<&ProfileId>,
    deselected: &Deselected,
) -> Vec<TabId> {
    let view = swept_view(s, window, profile);
    let why = Inactivity::of(s, window, profile, deselected);
    let tabs: Vec<&Tab> = view
        .iter()
        .filter_map(|id| s.tabs.get(id).map(|t| t.as_ref()))
        .collect();
    let mut out: HashSet<TabId> = HashSet::new();
    let mut by_page: Vec<(&str, Vec<&Tab>)> = Vec::new();
    for t in &tabs {
        if t.url.is_empty() {
            continue;
        }
        let key = without_fragment(&t.url);
        match by_page.iter_mut().find(|(k, _)| *k == key) {
            Some((_, same)) => same.push(t),
            None => by_page.push((key, vec![t])),
        }
    }
    for (_, same) in &by_page {
        if same.len() < 2 {
            continue;
        }
        let keeper = same
            .iter()
            .find(|t| t.pin.is_some())
            .or_else(|| same.iter().find(|t| Some(&t.id) == why.active.as_ref()))
            .or_else(|| {
                let mut newest: Option<&&Tab> = None;
                for t in same {
                    if newest.is_none_or(|n| why.last.recency(t) > why.last.recency(n)) {
                        newest = Some(t);
                    }
                }
                newest
            })
            .map(|t| t.id.clone());
        for t in same {
            if Some(&t.id) != keeper.as_ref() && !why.keep(s, t) && !why.in_split.contains(&t.id) {
                out.insert(t.id.clone());
            }
        }
    }
    for t in &tabs {
        if why.expires(s, t) && now - why.last.last_used(t) >= inactive_for {
            out.insert(t.id.clone());
        }
    }
    view.into_iter().filter(|id| out.contains(id)).collect()
}

pub fn hidden_profile_ids_in(s: &BrowserState, window: &WindowId) -> Vec<ProfileId> {
    let Some(w) = s.windows.get(window) else {
        return Vec::new();
    };
    let mut out: Vec<ProfileId> = Vec::new();
    for id in &w.tab_ids {
        if let Some(t) = s.tabs.get(id)
            && t.profile_id != w.profile_id
            && !out.contains(&t.profile_id)
        {
            out.push(t.profile_id.clone());
        }
    }
    out
}

fn hidden_cleaned_room(s: &BrowserState, now: Millis) -> usize {
    let list = &s.closed.cleaned_tabs;
    let young = list
        .iter()
        .position(|c| now - c.closed_at < HIDDEN_REPLACES_CLEANED_AFTER_MS)
        .unwrap_or(list.len());
    (MAX_CLEANED + young).saturating_sub(list.len())
}

fn hidden_candidates(
    s: &BrowserState,
    window: &WindowId,
    inactive_for: Millis,
    now: Millis,
    deselected: &Deselected,
) -> Vec<TabId> {
    let last = LastUse::of(s, deselected);
    let mut ids: Vec<TabId> = hidden_profile_ids_in(s, window)
        .iter()
        .flat_map(|profile| candidates(s, window, inactive_for, now, Some(profile), deselected))
        .collect();
    ids.sort_by_key(|id| s.tabs.get(id).map_or(0, |t| last.last_used(t)));
    ids
}

pub fn hidden_sweep_limits(
    s: &BrowserState,
    inactive_for: Millis,
    now: Millis,
    deselected: &Deselected,
) -> Vec<(WindowId, usize)> {
    let last = LastUse::of(s, deselected);
    let mut queue: Vec<(WindowId, &Tab)> = s
        .window_order
        .iter()
        .flat_map(|window| {
            hidden_candidates(s, window, inactive_for, now, deselected)
                .into_iter()
                .filter_map(|id| s.tabs.get(&id).map(|t| (window.clone(), t.as_ref())))
        })
        .collect();
    queue.sort_by_key(|(_, t)| last.last_used(t));
    let mut room: HashMap<String, usize> = HashMap::new();
    let mut limits: Vec<(WindowId, usize)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (window, tab) in queue {
        if !seen.insert(family_key(tab)) {
            continue;
        }
        let list = if s
            .windows
            .get(&window)
            .is_some_and(|w| w.kind == WindowKind::Incognito)
        {
            window.as_str().to_owned()
        } else {
            String::new()
        };
        let left = *room
            .entry(list.clone())
            .or_insert_with(|| hidden_cleaned_room(s, now));
        if left == 0 {
            continue;
        }
        room.insert(list, left - 1);
        match limits.iter_mut().find(|(w, _)| *w == window) {
            Some((_, n)) => *n += 1,
            None => limits.push((window, 1)),
        }
    }
    limits
}

pub fn next_clean_up_at(
    s: &BrowserState,
    window: &WindowId,
    inactive_for: Millis,
    profile: Option<&ProfileId>,
    after: Option<Millis>,
    deselected: &Deselected,
) -> Option<Millis> {
    let why = Inactivity::of(s, window, profile, deselected);
    swept_view(s, window, profile)
        .iter()
        .filter_map(|id| s.tabs.get(id))
        .filter(|t| why.expires(s, t))
        .map(|t| why.last.last_used(t) + inactive_for)
        .filter(|at| after.is_none_or(|after| *at > after))
        .min()
}

pub fn inactive_for(s: &BrowserState) -> Option<Millis> {
    s.settings
        .clean_up_inactive_tabs_after_minutes
        .map(|minutes| (minutes * 60_000.0) as Millis)
}

pub fn next_auto_clean_up_at(
    s: &BrowserState,
    now: Millis,
    swept_at: Option<Millis>,
    deselected: &Deselected,
) -> Option<Millis> {
    let after = inactive_for(s)?;
    let mut next = now + after.min(RECHECK_MS);
    for window in s.window_order.iter() {
        let hidden = hidden_profile_ids_in(s, window);
        for profile in std::iter::once(None).chain(hidden.iter().map(Some)) {
            if let Some(at) = next_clean_up_at(s, window, after, profile, swept_at, deselected) {
                next = next.min(at);
            }
        }
    }
    Some(next)
}

pub fn timer_delay(at: Millis, now: Millis, swept: bool) -> Millis {
    (at - now).max(if swept { RETRY_FLOOR_MS } else { 0 })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sweep {
    pub tabs: Vec<TabId>,
    pub hidden_profile_tabs: usize,
}

pub fn window_sweep(
    s: &BrowserState,
    window: &WindowId,
    inactive_for: Millis,
    hidden_up_to: Option<usize>,
    now: Millis,
    deselected: &Deselected,
) -> Sweep {
    let shown = match hidden_up_to {
        Some(_) => Vec::new(),
        None => candidates(s, window, inactive_for, now, None, deselected),
    };
    let hidden = match hidden_up_to {
        Some(limit) => {
            let mut ids = hidden_candidates(s, window, inactive_for, now, deselected);
            ids.truncate(limit);
            ids
        }
        None => Vec::new(),
    };
    let showing = s.windows.get(window).map(|w| w.profile_id.clone());
    let tabs: Vec<TabId> = shown.into_iter().chain(hidden).collect();
    let hidden_profile_tabs = tabs
        .iter()
        .filter(|id| {
            s.tabs
                .get(*id)
                .is_some_and(|t| Some(&t.profile_id) != showing.as_ref())
        })
        .count();
    Sweep {
        tabs,
        hidden_profile_tabs,
    }
}
