use super::*;
use crate::closed::{LostOpener, Opened};

impl Tx<'_> {
    pub(super) fn keep_lost_openers(&mut self, gone: &HashSet<TabId>) {
        let tabs = self.s.tabs.values().filter_map(|t| {
            let opener = t.opener_id.as_ref().or(t.link_opener_id.as_ref())?;
            (gone.contains(&t.id) || gone.contains(opener)).then(|| LostOpener {
                opened: Opened::Tab(t.id.clone()),
                opener: opener.clone(),
                window: t.window_id.clone(),
                profile: t.profile_id.clone(),
                follows: t.opener_id.is_some(),
                pinned: false,
            })
        });
        let groups = self.s.groups.values().filter_map(|g| {
            let opener = g.pinned_opener_id.as_ref()?;
            let all_gone = g.tab_ids.iter().all(|t| gone.contains(t));
            (all_gone || gone.contains(opener)).then(|| LostOpener {
                opened: Opened::Group(g.id.clone()),
                opener: opener.clone(),
                window: g.window_id.clone(),
                profile: g.profile_id.clone(),
                follows: true,
                pinned: false,
            })
        });
        let lost: Vec<LostOpener> = tabs.chain(groups).collect();
        if lost.is_empty() {
            return;
        }
        let kept = &mut self.closed_mut().lost_openers;
        for lost in lost {
            kept.keep(lost);
        }
    }

    pub(super) fn keep_lost_openers_of_window(&mut self, w: &BrowserWindow) {
        self.keep_lost_openers(&w.tab_ids.iter().cloned().collect());
        if self.s.closed.lost_openers.is_empty() {
            return;
        }
        let mut keys = HashMap::new();
        let mut pins = HashMap::new();
        for t in w.tab_ids.iter().filter_map(|id| self.s.tabs.get(id)) {
            if self.s.in_pinned_container(t.id.as_str()) {
                pins.insert(t.id.clone(), TabId::new(t.pin_key()));
            } else {
                keys.insert(t.id.clone(), t.history_key());
            }
        }
        let kept = &mut self.closed_mut().lost_openers;
        kept.rename(&w.id, &keys, &HashMap::new());
        for lost in kept.iter_mut().filter(|lost| !lost.pinned) {
            if let Some(key) = pins.get(&lost.opener) {
                lost.opener = key.clone();
                lost.pinned = true;
            }
        }
    }

    pub(super) fn give_pinned_openers_back(&mut self) {
        if !self.s.closed.lost_openers.awaits_a_pin() {
            return;
        }
        let mut lost_openers = self.s.closed.lost_openers.clone();
        let mut found = false;
        for lost in lost_openers.iter_mut().filter(|lost| lost.pinned) {
            let Some(w) = self.s.windows.get(&lost.window) else {
                continue;
            };
            let pin = w.tab_ids.iter().find(|id| {
                self.s.in_pinned_container(id.as_str())
                    && self.s.tabs[*id].pin_key() == lost.opener.as_str()
                    && self.s.tabs[*id].profile_id == lost.profile
            });
            if let Some(pin) = pin {
                lost.opener = pin.clone();
                lost.pinned = false;
                found = true;
            }
        }
        if found {
            self.closed_mut().lost_openers = lost_openers;
            self.give_back_open_openers();
        }
    }

    pub(super) fn leave_lost_family(&mut self, tab: &TabId) {
        if self.s.closed.lost_openers.opener_of(tab).is_some() {
            self.closed_mut().lost_openers.leave_family(tab);
        }
    }

    pub(super) fn give_openers_back(
        &mut self,
        window: &WindowId,
        tabs: &HashMap<TabId, TabId>,
        groups: &HashMap<GroupId, GroupId>,
    ) {
        if self.s.closed.lost_openers.is_empty() {
            return;
        }
        self.closed_mut().lost_openers.rename(window, tabs, groups);
        self.give_back_open_openers();
    }

    fn give_back_open_openers(&mut self) {
        let state = Arc::clone(&self.s.tabs);
        let open_groups = Arc::clone(&self.s.groups);
        let open = |lost: &LostOpener| {
            !lost.pinned
                && state.contains_key(&lost.opener)
                && match &lost.opened {
                    Opened::Tab(id) => state.contains_key(id),
                    Opened::Group(id) => open_groups.contains_key(id),
                }
        };
        let back = self.closed_mut().lost_openers.take_open(open);
        for lost in back {
            let opener = &state[&lost.opener];
            let beside = |window: &WindowId, profile: &ProfileId| {
                opener.window_id == *window && opener.profile_id == *profile
            };
            match &lost.opened {
                Opened::Tab(id) => {
                    if beside(&state[id].window_id, &state[id].profile_id)
                        && state[id].opener_id.is_none()
                        && let Some(t) = self.tab_mut(id)
                    {
                        t.opener_id = lost.follows.then(|| lost.opener.clone());
                        t.link_opener_id = Some(lost.opener.clone());
                    }
                }
                Opened::Group(id) => {
                    if beside(&open_groups[id].window_id, &open_groups[id].profile_id)
                        && open_groups[id]
                            .pinned_opener_id
                            .as_ref()
                            .is_none_or(|now| !state.contains_key(now))
                        && let Some(g) = self.group_mut(id)
                    {
                        g.pinned_opener_id = Some(lost.opener.clone());
                    }
                }
            }
        }
    }
}
