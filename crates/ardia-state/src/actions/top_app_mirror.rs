use super::pin_mirror::{GroupSpec, Item, Section, section_of, union};
use super::*;
use crate::closed::{ParkedPins, ParkedTab};
use crate::pin_share::is_top_app;

#[derive(Clone)]
struct Member {
    window: Option<WindowId>,
    profile: ProfileId,
}

pub(crate) fn top_app_circles(s: &BrowserState) -> Vec<Vec<ProfileId>> {
    let mut groups: Vec<(String, Vec<ProfileId>)> = Vec::new();
    for id in s.profile_order.iter() {
        let Some(p) = s.profiles.get(id) else {
            continue;
        };
        let data = p.data_id.clone().unwrap_or_else(|| p.id.to_string());
        let at = match groups.iter().position(|(d, _)| *d == data) {
            Some(at) => at,
            None => {
                groups.push((data, Vec::new()));
                groups.len() - 1
            }
        };
        if p.share_top_apps {
            groups[at].1.push(p.id.clone());
        }
    }
    groups
        .into_iter()
        .map(|(_, ids)| ids)
        .filter(|ids| ids.len() > 1)
        .collect()
}

fn circle_key(ids: &[ProfileId]) -> String {
    let mut keys: Vec<&str> = ids.iter().map(ProfileId::as_str).collect();
    keys.sort_unstable();
    keys.join(",")
}

pub(crate) fn circles_key(s: &BrowserState) -> String {
    let mut keys: Vec<String> = top_app_circles(s).iter().map(|c| circle_key(c)).collect();
    keys.sort();
    keys.join("|")
}

fn top_app_items(x: &Section) -> Vec<Item> {
    x.items
        .iter()
        .filter(|i| i.group.is_none() && is_top_app(&i.tab))
        .cloned()
        .collect()
}

fn tiles_sig(items: &[Item]) -> String {
    items
        .iter()
        .map(|i| super::pin_mirror::tile_sig(&i.tab))
        .collect::<Vec<_>>()
        .join("\n")
}

fn top_app_sig(x: &Section) -> String {
    tiles_sig(&top_app_items(x))
}

fn is_parked_tile(p: &ParkedTab) -> bool {
    p.group_id.is_none() && p.snapshot.pin != Some(TabPin::Row)
}

fn parked_tile_tab(p: &ParkedTab, profile: &ProfileId) -> Tab {
    let snap = &p.snapshot;
    let mut tab = Tab::new(
        TabId::from(p.id.as_str()),
        WindowId::from(""),
        profile.clone(),
        snap.url.clone(),
        snap.last_active_at.unwrap_or(0),
    );
    tab.title = snap.title.clone();
    tab.favicon = snap.favicon.clone();
    tab.pin = Some(snap.pin.clone().unwrap_or(TabPin::TILE));
    tab.custom_title = snap.custom_title.clone();
    tab.custom_icon = snap.custom_icon.clone();
    tab.tile_letters = snap.tile_letters.clone();
    tab.reopen_at_pinned_url = snap.reopen_at_pinned_url;
    tab.pinned_url = Some(
        snap.pinned_url
            .clone()
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| snap.url.clone()),
    );
    tab.pin_key = Some(p.id.clone());
    tab
}

fn parked_section(s: &BrowserState, profile: &ProfileId) -> Section {
    let items = s
        .persisted
        .parked_pins
        .get(profile)
        .map(|park| {
            park.tabs
                .iter()
                .filter(|p| is_parked_tile(p))
                .map(|p| Item {
                    tab: Arc::new(parked_tile_tab(p, profile)),
                    group: None,
                })
                .collect()
        })
        .unwrap_or_default();
    Section {
        items,
        ..Section::default()
    }
}

fn profiles_of(s: &BrowserState, w: &BrowserWindow) -> HashSet<ProfileId> {
    w.tab_ids
        .iter()
        .filter_map(|id| s.tabs.get(id))
        .map(|t| t.profile_id.clone())
        .filter(|p| !p.is_incognito())
        .collect()
}

fn regular(w: Option<&Arc<BrowserWindow>>) -> Option<&Arc<BrowserWindow>> {
    w.filter(|w| w.kind == WindowKind::Main)
}

fn shown_anywhere(s: &BrowserState, profile: &ProfileId) -> bool {
    s.windows
        .values()
        .any(|w| w.kind == WindowKind::Main && profiles_of(s, w).contains(profile))
}

const EDITABLE: usize = 6;

fn editable(t: &Tab) -> [String; EDITABLE] {
    [
        t.pinned_url.clone().unwrap_or_default(),
        t.custom_title.clone().unwrap_or_default(),
        t.custom_icon.clone().unwrap_or_default(),
        t.tile_letters.clone().unwrap_or_default(),
        format!("{:?}", t.pin),
        format!("{:?}", t.reopen_at_pinned_url),
    ]
}

fn with_edits(target: &Tab, was: &Tab, now: &Tab) -> Option<Tab> {
    let before = editable(was);
    let after = editable(now);
    if before == after {
        return None;
    }
    let mut out = target.clone();
    if before[0] != after[0] {
        out.pinned_url = now.pinned_url.clone();
    }
    if before[1] != after[1] {
        out.custom_title = now.custom_title.clone();
    }
    if before[2] != after[2] {
        out.custom_icon = now.custom_icon.clone();
    }
    if before[3] != after[3] {
        out.tile_letters = now.tile_letters.clone();
    }
    if before[4] != after[4] {
        out.pin = now.pin.clone();
    }
    if before[5] != after[5] {
        out.reopen_at_pinned_url = now.reopen_at_pinned_url;
    }
    Some(out)
}

pub(crate) fn with_change(
    target: &[Item],
    before: &[Item],
    after: &[Item],
    blocked: &HashSet<String>,
) -> Vec<Item> {
    let key = |i: &Item| i.tab.pin_key().to_owned();
    let before_of: IndexMap<String, &Item> = before.iter().map(|i| (key(i), i)).collect();
    let after_keys: HashSet<String> = after.iter().map(key).collect();
    let held: HashSet<String> = target.iter().map(key).collect();
    let reentering: HashSet<String> = after
        .iter()
        .map(key)
        .filter(|k| !before_of.contains_key(k) && held.contains(k) && !blocked.contains(k))
        .collect();
    let mut out: Vec<Item> = target
        .iter()
        .filter(|i| after_keys.contains(&key(i)) || !before_of.contains_key(&key(i)))
        .map(|i| {
            let k = key(i);
            let Some(now) = after.iter().find(|a| key(a) == k) else {
                return i.clone();
            };
            if blocked.contains(&k) {
                return i.clone();
            }
            if reentering.contains(&k) {
                let mut tab = (*i.tab).clone();
                tab.pin = now.tab.pin.clone();
                return Item {
                    tab: Arc::new(tab),
                    group: i.group.clone(),
                };
            }
            let Some(was) = before_of.get(&k) else {
                return i.clone();
            };
            match with_edits(&i.tab, &was.tab, &now.tab) {
                Some(tab) => Item {
                    tab: Arc::new(tab),
                    group: i.group.clone(),
                },
                None => i.clone(),
            }
        })
        .collect();
    let shared = |keys: Vec<String>| -> Vec<String> {
        keys.into_iter()
            .filter(|k| {
                (before_of.contains_key(k) && after_keys.contains(k)) || reentering.contains(k)
            })
            .collect()
    };
    let source_order = shared(after.iter().map(key).collect());
    if !reentering.is_empty() || shared(before.iter().map(key).collect()) != source_order {
        let in_out: HashSet<String> = out.iter().map(key).collect();
        let order: Vec<String> = source_order
            .into_iter()
            .filter(|k| in_out.contains(k))
            .collect();
        let by_key: IndexMap<String, Item> = out.iter().map(|i| (key(i), i.clone())).collect();
        let mut n = 0;
        for slot in out.iter_mut() {
            if !order.contains(&key(slot)) {
                continue;
            }
            if let Some(item) = order.get(n).and_then(|k| by_key.get(k)) {
                *slot = item.clone();
            }
            n += 1;
        }
    }
    for (n, item) in after.iter().enumerate() {
        let k = key(item);
        if before_of.contains_key(&k) || blocked.contains(&k) || out.iter().any(|i| key(i) == k) {
            continue;
        }
        let mut anchor: Option<usize> = None;
        for m in (0..n).rev() {
            let earlier = key(&after[m]);
            if let Some(at) = out.iter().position(|i| key(i) == earlier) {
                anchor = Some(at);
                break;
            }
        }
        let place = anchor.map_or(0, |a| a + 1);
        out.insert(place, item.clone());
    }
    out
}

fn parked_entries(old: &[ParkedTab], tiles: &[Item], profile: &ProfileId) -> Vec<ParkedTab> {
    tiles
        .iter()
        .map(|item| {
            let tab = &item.tab;
            let id = tab.pin_key().to_owned();
            let home = super::pin_mirror::pin_home(tab).to_owned();
            let was = old.iter().find(|p| p.id == id && is_parked_tile(p));
            match was {
                Some(was)
                    if was
                        .snapshot
                        .pinned_url
                        .clone()
                        .filter(|u| !u.is_empty())
                        .unwrap_or_else(|| was.snapshot.url.clone())
                        == home =>
                {
                    let mut kept = was.clone();
                    kept.snapshot.pin = tab.pin.clone();
                    kept.snapshot.custom_title = tab.custom_title.clone();
                    kept.snapshot.custom_icon = tab.custom_icon.clone();
                    kept.snapshot.tile_letters = tab.tile_letters.clone();
                    kept.snapshot.reopen_at_pinned_url = tab.reopen_at_pinned_url;
                    kept.snapshot.pinned_url = tab.pinned_url.clone();
                    kept
                }
                _ => {
                    let mut snapshot = tab.snapshot();
                    snapshot.url = home;
                    snapshot.profile_id = profile.clone();
                    ParkedTab {
                        snapshot,
                        id,
                        group_id: None,
                        restore_from: None,
                    }
                }
            }
        })
        .collect()
}

impl Tx<'_> {
    fn park_tiles(&mut self, profile: &ProfileId, tiles: &[Item]) {
        let park = self
            .s
            .persisted
            .parked_pins
            .get(profile)
            .cloned()
            .unwrap_or(ParkedPins {
                tabs: Vec::new(),
                groups: Vec::new(),
                splits: None,
            });
        let entries = parked_entries(&park.tabs, tiles, profile);
        let ids: HashSet<String> = entries.iter().map(|p| p.id.clone()).collect();
        let rest: Vec<ParkedTab> = park
            .tabs
            .iter()
            .filter(|p| !is_parked_tile(p) && !ids.contains(&p.id))
            .cloned()
            .collect();
        let next = ParkedPins {
            tabs: entries.into_iter().chain(rest).collect(),
            ..park
        };
        Arc::make_mut(&mut self.s.persisted)
            .parked_pins
            .insert(profile.clone(), next);
        self.out.changes.note(Topics::PINS, false);
    }

    fn record_circles(&mut self, key: &str) {
        if self.s.persisted.top_apps_merged != key {
            Arc::make_mut(&mut self.s.persisted).top_apps_merged = key.to_owned();
            self.out.changes.note(Topics::PINS, false);
        }
    }

    pub(crate) fn mirror_top_apps(&mut self, prev: &BrowserState) {
        let key = circles_key(self.s);
        let merged_before = self.s.persisted.top_apps_merged.clone();
        let recorded = key != merged_before;
        self.record_circles(&key);
        if key.is_empty() {
            return;
        }
        let parks_moved = self.s.persisted.parked_pins != prev.persisted.parked_pins;
        let writing = crate::sync_writes::writing_from_sync();
        let may_differ = super::pin_mirror::pins_may_differ(self.s, prev);
        if !recorded && !parks_moved && (writing || !may_differ) {
            return;
        }
        let circles = top_app_circles(self.s);
        let merged: Vec<HashSet<String>> = merged_before
            .split('|')
            .map(|k| k.split(',').map(str::to_owned).collect())
            .collect();
        let joining: HashSet<String> = circles
            .iter()
            .filter(|c| {
                !merged
                    .iter()
                    .any(|m| c.iter().all(|id| m.contains(id.as_str())))
            })
            .map(|c| circle_key(c))
            .collect();
        let kept = writing && parks_moved && self.keep_emptied_parks(prev, &circles);
        if joining.is_empty() && (kept || writing) {
            return;
        }
        if joining.is_empty() && !may_differ && !parks_moved {
            return;
        }
        let mut tally = MirrorTally::default();
        let mut order: Vec<WindowId> = Vec::new();
        let mut seen_windows: std::collections::HashSet<&WindowId> =
            std::collections::HashSet::new();
        for id in self.s.focus_order.iter().chain(self.s.window_order.iter()) {
            if regular(self.s.windows.get(id)).is_some() && seen_windows.insert(id) {
                order.push(id.clone());
            }
        }
        let had_place = |p: &ProfileId| shown_anywhere(prev, p);
        for circle in &circles {
            let turned_on = joining.contains(&circle_key(circle));
            if !turned_on && writing {
                continue;
            }
            let members: Vec<Member> = circle
                .iter()
                .flat_map(|p| {
                    let windows: Vec<Member> = order
                        .iter()
                        .filter(|w| {
                            self.s
                                .windows
                                .get(*w)
                                .is_some_and(|w| profiles_of(self.s, w).contains(p))
                        })
                        .map(|w| Member {
                            window: Some(w.clone()),
                            profile: p.clone(),
                        })
                        .collect();
                    if windows.is_empty() {
                        vec![Member {
                            window: None,
                            profile: p.clone(),
                        }]
                    } else {
                        windows
                    }
                })
                .collect();
            if members.len() < 2 {
                continue;
            }
            let section_now = |s: &BrowserState, m: &Member| match &m.window {
                Some(w) => s
                    .windows
                    .get(w)
                    .map(|win| section_of(s, win, &m.profile))
                    .unwrap_or_default(),
                None => parked_section(s, &m.profile),
            };
            let sections: Vec<Section> = members.iter().map(|m| section_now(self.s, m)).collect();
            let sigs: Vec<String> = sections.iter().map(top_app_sig).collect();
            if sigs.iter().all(|s| *s == sigs[0]) {
                continue;
            }
            let section_before = |m: &Member| -> Section {
                match m.window.as_ref().and_then(|w| regular(prev.windows.get(w))) {
                    Some(before) if profiles_of(prev, before).contains(&m.profile) => {
                        section_of(prev, before, &m.profile)
                    }
                    _ => parked_section(prev, &m.profile),
                }
            };
            let was_parked = |p: &ProfileId| -> Option<String> {
                (!had_place(p) && prev.persisted.parked_pins.contains_key(p))
                    .then(|| top_app_sig(&parked_section(prev, p)))
            };
            let was = |m: &Member| -> Option<String> {
                match &m.window {
                    None => (!had_place(&m.profile)
                        && prev.persisted.parked_pins.contains_key(&m.profile))
                    .then(|| top_app_sig(&parked_section(prev, &m.profile))),
                    Some(w) => match regular(prev.windows.get(w)) {
                        Some(before) if profiles_of(prev, before).contains(&m.profile) => {
                            Some(top_app_sig(&section_of(prev, before, &m.profile)))
                        }
                        _ => was_parked(&m.profile),
                    },
                }
            };
            let source: Option<usize> = if turned_on {
                None
            } else {
                members
                    .iter()
                    .enumerate()
                    .position(|(i, m)| was(m).is_some_and(|b| b != sigs[i]))
            };
            let old: Vec<usize> = members
                .iter()
                .enumerate()
                .filter(|(_, m)| was(m).is_some())
                .map(|(i, _)| i)
                .collect();
            let receives =
                |i: usize| source.is_some() || turned_on || (!old.is_empty() && !old.contains(&i));
            let merged_items: Vec<Item> = if source.is_some() {
                Vec::new()
            } else {
                let picked: Vec<usize> = if old.is_empty() {
                    (0..members.len()).collect()
                } else {
                    old.clone()
                };
                let parts: Vec<Section> = picked
                    .iter()
                    .map(|i| Section {
                        items: top_app_items(&sections[*i]),
                        groups: sections[*i].groups.clone(),
                        own: sections[*i].own.clone(),
                        duplicate: false,
                        splits: None,
                    })
                    .collect();
                top_app_items(&union(&parts, true))
            };
            let (before_items, after_items) = match source {
                Some(src) => (
                    top_app_items(&section_before(&members[src])),
                    top_app_items(&sections[src]),
                ),
                None => (Vec::new(), Vec::new()),
            };
            for (i, member) in members.iter().enumerate() {
                if Some(i) == source || !receives(i) {
                    continue;
                }
                let mut blocked: HashSet<String> = sections[i]
                    .items
                    .iter()
                    .filter(|x| x.group.is_some() || !is_top_app(&x.tab))
                    .map(|x| x.tab.pin_key().to_owned())
                    .collect();
                if member.window.is_none()
                    && let Some(park) = self.s.persisted.parked_pins.get(&member.profile)
                {
                    for e in park.tabs.iter().filter(|e| !is_parked_tile(e)) {
                        blocked.insert(e.id.clone());
                    }
                }
                let own = top_app_items(&sections[i]);
                let tiles: Vec<Item> = if source.is_some() {
                    with_change(&own, &before_items, &after_items, &blocked)
                } else {
                    merged_items
                        .iter()
                        .filter(|x| !blocked.contains(x.tab.pin_key()))
                        .cloned()
                        .collect()
                };
                if tiles_sig(&tiles) == sigs[i] {
                    continue;
                }
                let Some(window) = member.window.clone() else {
                    tally.copied(circle, &member.profile, &own, &tiles);
                    self.park_tiles(&member.profile, &tiles);
                    continue;
                };
                let Some(w) = self.s.windows.get(&window).cloned() else {
                    continue;
                };
                let section = section_of(self.s, &w, &member.profile);
                tally.copied(circle, &member.profile, &own, &tiles);
                let items: Vec<Item> = section
                    .items
                    .iter()
                    .filter(|x| x.group.is_some() || !is_top_app(&x.tab))
                    .cloned()
                    .chain(tiles.into_iter().map(|t| Item {
                        tab: Arc::new(Tab {
                            profile_id: member.profile.clone(),
                            ..(*t.tab).clone()
                        }),
                        group: None,
                    }))
                    .collect();
                let groups: IndexMap<String, GroupSpec> = section.groups;
                let spec = Section {
                    items,
                    groups,
                    own: section.own,
                    duplicate: false,
                    splits: None,
                };
                self.conform(&window, &member.profile, &spec);
            }
        }
        tally.report(circles.len(), joining.len(), writing);
    }

    fn keep_emptied_parks(&mut self, prev: &BrowserState, circles: &[Vec<ProfileId>]) -> bool {
        let emptied: Vec<ProfileId> = circles
            .iter()
            .flatten()
            .filter(|p| {
                prev.persisted.parked_pins.contains_key(*p)
                    && !self.s.persisted.parked_pins.contains_key(*p)
                    && !shown_anywhere(self.s, p)
            })
            .cloned()
            .collect();
        if emptied.is_empty() {
            return false;
        }
        let persisted = Arc::make_mut(&mut self.s.persisted);
        for p in emptied {
            persisted.parked_pins.insert(
                p,
                ParkedPins {
                    tabs: Vec::new(),
                    groups: Vec::new(),
                    splits: None,
                },
            );
        }
        self.out.changes.note(Topics::PINS, false);
        true
    }
}

#[derive(Default)]
struct MirrorTally {
    profiles: HashSet<ProfileId>,
    circles: HashSet<String>,
    tiles: usize,
    removed: usize,
}

impl MirrorTally {
    fn copied(&mut self, circle: &[ProfileId], profile: &ProfileId, own: &[Item], tiles: &[Item]) {
        self.circles.insert(circle_key(circle));
        if !self.profiles.insert(profile.clone()) {
            return;
        }
        let had: HashSet<&str> = own.iter().map(|x| x.tab.pin_key()).collect();
        let has: HashSet<&str> = tiles.iter().map(|x| x.tab.pin_key()).collect();
        self.tiles += has.difference(&had).count();
        self.removed += had.difference(&has).count();
    }

    fn report(&self, circles: usize, joining: usize, writing: bool) {
        if self.profiles.is_empty() {
            return;
        }
        let mut props = serde_json::Map::new();
        props.insert("circles".into(), serde_json::json!(circles));
        props.insert("joining_circles".into(), serde_json::json!(joining));
        props.insert(
            "circles_changed".into(),
            serde_json::json!(self.circles.len()),
        );
        props.insert(
            "profiles_changed".into(),
            serde_json::json!(self.profiles.len()),
        );
        props.insert("tiles".into(), serde_json::json!(self.tiles));
        props.insert("tiles_removed".into(), serde_json::json!(self.removed));
        props.insert(
            "from_sync".into(),
            serde_json::json!(writing || crate::sync_writes::sharing_started_by_sync()),
        );
        crate::telemetry_hooks::note_top_apps_sharing("top_apps_mirrored", props);
    }
}
