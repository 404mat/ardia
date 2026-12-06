use ardia_state::{BrowserState, TabId, WindowId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FreshTab {
    pub tab: TabId,
    pub previous: TabId,
}

impl FreshTab {
    pub fn opened(
        state: &BrowserState,
        window: &WindowId,
        previous: Option<TabId>,
    ) -> Option<Self> {
        let tab = state.active_tab(window.as_str())?.id.clone();
        let previous = previous.filter(|previous| *previous != tab)?;
        Some(FreshTab { tab, previous }).filter(|fresh| fresh.untouched(state, window))
    }

    pub fn untouched(&self, state: &BrowserState, window: &WindowId) -> bool {
        let Some(tab) = state.tab(self.tab.as_str()) else {
            return false;
        };
        state
            .active_tab(window.as_str())
            .is_some_and(|active| active.id == self.tab)
            && tab.window_id == *window
            && tab.url.is_empty()
            && tab.pin.is_none()
            && !tab.live.can_go_back
            && !tab.live.can_go_forward
            && state.split_of(self.tab.as_str()).is_none()
    }

    pub fn returns_to(&self, state: &BrowserState, window: &WindowId) -> Option<TabId> {
        if !self.untouched(state, window) {
            return None;
        }
        state
            .tab(self.previous.as_str())
            .filter(|previous| previous.window_id == *window)
            .map(|previous| previous.id.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::{Action, BrowserStore, NewTab};

    fn store_with_page() -> (BrowserStore, WindowId, TabId) {
        let store = BrowserStore::in_memory(
            crate::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("fresh"),
        );
        let outcome = store
            .dispatch(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: Some("https://example.com".to_owned()),
                frame: None,
            })
            .expect("a window");
        let window = outcome.window.expect("a window id");
        let page = store
            .snapshot()
            .active_tab(window.as_str())
            .map(|tab| tab.id.clone())
            .expect("a page");
        (store, window, page)
    }

    fn open_blank(store: &BrowserStore, window: &WindowId) -> TabId {
        store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab::default(),
            })
            .expect("a new tab")
            .tab
            .expect("a tab id")
    }

    #[test]
    fn a_blank_tab_opened_over_a_page_returns_to_that_page() {
        let (store, window, page) = store_with_page();
        let blank = open_blank(&store, &window);
        let fresh = FreshTab::opened(&store.snapshot(), &window, Some(page.clone()))
            .expect("the blank tab is fresh");
        assert_eq!(fresh.tab, blank);
        assert_eq!(fresh.returns_to(&store.snapshot(), &window), Some(page));
    }

    #[test]
    fn a_tab_with_nothing_before_it_is_never_fresh() {
        let (store, window, _) = store_with_page();
        open_blank(&store, &window);
        assert_eq!(FreshTab::opened(&store.snapshot(), &window, None), None);
    }

    #[test]
    fn a_fresh_tab_stops_being_fresh_once_it_has_somewhere_to_go_back_to() {
        let (store, window, page) = store_with_page();
        let blank = open_blank(&store, &window);
        let fresh = FreshTab::opened(&store.snapshot(), &window, Some(page.clone()))
            .expect("the blank tab is fresh");
        store
            .dispatch(Action::ActivateTab { tab: page.clone() })
            .expect("switch away");
        assert_eq!(fresh.returns_to(&store.snapshot(), &window), None);
        store
            .dispatch(Action::ActivateTab { tab: blank })
            .expect("switch back");
        store
            .dispatch(Action::ForgetTabs { tabs: vec![page] })
            .expect("close the page");
        assert_eq!(fresh.returns_to(&store.snapshot(), &window), None);
    }
}
