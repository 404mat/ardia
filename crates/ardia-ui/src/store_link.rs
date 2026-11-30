use ardia_state::{BrowserStore, ChangeSet, Interest, Subscription, TabId, Topics, WindowId};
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoreChange {
    pub topics: Topics,
    pub tabs: Vec<TabId>,
    pub windows: Vec<WindowId>,
    pub progress_only: bool,
}

impl StoreChange {
    pub fn everything() -> Self {
        StoreChange {
            topics: Topics::ALL,
            ..StoreChange::default()
        }
    }

    fn of(changes: &ChangeSet) -> Self {
        StoreChange {
            topics: changes.topics,
            tabs: changes.tabs.clone(),
            windows: changes.windows.clone(),
            progress_only: changes.progress_only,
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
            let _ = sender.unbounded_send(StoreChange::of(&update.changes));
        });
        let _ = first.unbounded_send(StoreChange::everything());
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
