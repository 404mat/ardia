use std::sync::Arc;

use ardia_state::store::Update;
use ardia_state::{BrowserState, BrowserStore, Interest, Subscription, TabId, Topics, WindowId};
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{Context, Task, Window};

pub struct StoreLink {
    _subscription: Subscription,
    _task: Task<()>,
}

impl StoreLink {
    pub fn new<V: 'static>(
        store: &BrowserStore,
        interest: Interest,
        window: &Window,
        cx: &mut Context<V>,
        on_change: fn(&mut V, Topics, &mut Window, &mut Context<V>),
    ) -> Self {
        let (sender, mut receiver) = mpsc::unbounded::<Topics>();
        let first = sender.clone();
        let subscription = store.subscribe(interest, move |update| {
            let _ = sender.unbounded_send(update.changes.topics);
        });
        let _ = first.unbounded_send(Topics::ALL);
        let task = cx.spawn_in(window, async move |view, cx| {
            while let Some(mut topics) = receiver.next().await {
                while let Ok(more) = receiver.try_recv() {
                    topics = topics | more;
                }
                if view
                    .update_in(cx, |view, window, cx| on_change(view, topics, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        StoreLink {
            _subscription: subscription,
            _task: task,
        }
    }
}

#[derive(Clone, Debug)]
pub struct StoreChange {
    pub topics: Topics,
    pub tabs: Vec<TabId>,
    pub windows: Vec<WindowId>,
    pub progress_only: bool,
    pub revision: u64,
    pub state: Arc<BrowserState>,
}

impl StoreChange {
    pub fn everything(store: &BrowserStore) -> Self {
        let (revision, state) = store.current();
        StoreChange {
            topics: Topics::ALL,
            tabs: Vec::new(),
            windows: Vec::new(),
            progress_only: false,
            revision,
            state,
        }
    }

    pub(crate) fn of(update: &Update) -> Self {
        let changes = &update.changes;
        StoreChange {
            topics: changes.topics,
            tabs: changes.tabs.clone(),
            windows: changes.windows.clone(),
            progress_only: changes.progress_only,
            revision: update.revision,
            state: Arc::clone(&update.state),
        }
    }

    fn merge(&mut self, other: StoreChange) {
        self.progress_only &= other.progress_only;
        self.topics = self.topics | other.topics;
        for tab in other.tabs {
            if !self.tabs.contains(&tab) {
                self.tabs.push(tab);
            }
        }
        for window in other.windows {
            if !self.windows.contains(&window) {
                self.windows.push(window);
            }
        }
        if other.revision >= self.revision {
            self.revision = other.revision;
            self.state = other.state;
        }
    }

    pub fn only_tab_details(&self) -> bool {
        !self.tabs.is_empty()
            && self.windows.is_empty()
            && (Topics::TABS | Topics::LIVE).contains(self.topics)
    }
}

impl StoreLink {
    pub fn scoped<V: 'static>(
        store: &BrowserStore,
        interest: Interest,
        window: &Window,
        cx: &mut Context<V>,
        on_change: fn(&mut V, StoreChange, &mut Window, &mut Context<V>),
    ) -> Self {
        let (sender, mut receiver) = mpsc::unbounded::<StoreChange>();
        let first = sender.clone();
        let subscription = store.subscribe(interest, move |update| {
            let _ = sender.unbounded_send(StoreChange::of(update));
        });
        let _ = first.unbounded_send(StoreChange::everything(store));
        let task = cx.spawn_in(window, async move |view, cx| {
            while let Some(mut change) = receiver.next().await {
                while let Ok(more) = receiver.try_recv() {
                    change.merge(more);
                }
                if view
                    .update_in(cx, |view, window, cx| on_change(view, change, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        StoreLink {
            _subscription: subscription,
            _task: task,
        }
    }
}
