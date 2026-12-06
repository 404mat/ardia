use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use ardia_state::TabId;
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId,
    IntoElement, LayoutId, NativeView, ParentElement, Pixels, SharedString, Styled, Window, div,
    prelude::*,
};

use crate::content::web_slot::PageSlots;

pub const MAX_MOUNTED_VIEWPORTS: usize = 16;

#[derive(Default)]
struct Mounts {
    declared: Vec<(TabId, f32)>,
    previous: Vec<(TabId, f32)>,
    views: HashMap<TabId, NativeView>,
    drawn: HashMap<TabId, AnyElement>,
    drawn_ids: HashSet<TabId>,
    allowed: HashSet<TabId>,
    taken: Vec<TabId>,
    background: Option<Hsla>,
    private: bool,
    bounds: HashMap<TabId, Bounds<Pixels>>,
    measured: HashMap<TabId, Bounds<Pixels>>,
    duplicates: u64,
    foreign: u64,
}

thread_local! {
    static MOUNTS: RefCell<HashMap<gpui::WindowId, Mounts>> = RefCell::new(HashMap::new());
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewportReport {
    pub mounted: Vec<TabId>,
    pub live: Vec<TabId>,
    pub duplicates: u64,
    pub foreign: u64,
}

pub(crate) struct Frame {
    pub mounted: Vec<(TabId, f32)>,
    pub unmounted: Vec<TabId>,
}

pub(crate) fn begin_frame(
    window: gpui::WindowId,
    allowed: impl IntoIterator<Item = TabId>,
    taken: Vec<TabId>,
    background: Hsla,
    private: bool,
) -> Frame {
    MOUNTS.with_borrow_mut(|all| {
        let Some(mounts) = all.get_mut(&window) else {
            return Frame {
                mounted: Vec::new(),
                unmounted: Vec::new(),
            };
        };
        let next_allowed: HashSet<TabId> = allowed.into_iter().collect();
        let mut declared = std::mem::take(&mut mounts.declared);
        declared.retain(|(tab, _)| next_allowed.contains(tab));
        if !mounts.bounds.is_empty() {
            mounts.measured = std::mem::take(&mut mounts.bounds);
        }
        mounts
            .measured
            .retain(|tab, _| declared.iter().any(|(kept, _)| kept == tab));
        let unmounted = mounts
            .previous
            .iter()
            .filter(|(tab, _)| !declared.iter().any(|(kept, _)| kept == tab))
            .map(|(tab, _)| tab.clone())
            .collect();
        mounts.previous = declared;
        mounts.allowed = next_allowed;
        mounts.taken = taken;
        mounts.background = Some(background);
        mounts.private = private;
        mounts.drawn.clear();
        mounts.drawn_ids.clear();
        Frame {
            mounted: mounts.previous.clone(),
            unmounted,
        }
    })
}

pub(crate) fn idle(window: gpui::WindowId) -> bool {
    MOUNTS.with_borrow(|all| {
        all.get(&window)
            .is_none_or(|mounts| mounts.declared.is_empty() && mounts.previous.is_empty())
    })
}

pub(crate) fn open(window: gpui::WindowId) {
    MOUNTS.with_borrow_mut(|all| {
        all.entry(window).or_default();
    });
}

pub(crate) fn publish(window: gpui::WindowId, views: HashMap<TabId, NativeView>) {
    MOUNTS.with_borrow_mut(|all| {
        if let Some(mounts) = all.get_mut(&window) {
            mounts.views = views;
        }
    });
}

pub(crate) fn publish_drawn(window: gpui::WindowId, drawn: HashMap<TabId, AnyElement>) {
    MOUNTS.with_borrow_mut(|all| {
        if let Some(mounts) = all.get_mut(&window) {
            mounts.drawn_ids = drawn.keys().cloned().collect();
            mounts.drawn = drawn;
        }
    });
}

pub(crate) fn measured(window: gpui::WindowId, tab: &TabId) -> Option<Bounds<Pixels>> {
    MOUNTS.with_borrow(|all| {
        let mounts = all.get(&window)?;
        mounts
            .measured
            .get(tab)
            .or_else(|| mounts.bounds.get(tab))
            .copied()
    })
}

fn record_bounds(window: gpui::WindowId, tab: &TabId, bounds: Bounds<Pixels>) -> bool {
    MOUNTS.with_borrow_mut(|all| {
        let Some(mounts) = all.get_mut(&window) else {
            return false;
        };
        let moved = mounts
            .measured
            .get(tab)
            .is_none_or(|known| *known != bounds);
        mounts.bounds.insert(tab.clone(), bounds);
        moved
    })
}

fn redeclare(window: gpui::WindowId, tab: &TabId, radius: f32) {
    MOUNTS.with_borrow_mut(|all| {
        if let Some(mounts) = all.get_mut(&window)
            && mounts.allowed.contains(tab)
            && mounts.declared.len() < MAX_MOUNTED_VIEWPORTS
            && !mounts.declared.iter().any(|(kept, _)| kept == tab)
        {
            mounts.declared.push((tab.clone(), radius));
        }
    });
}

pub(crate) fn lost_since_begin(window: gpui::WindowId) -> bool {
    MOUNTS.with_borrow(|all| {
        all.get(&window).is_some_and(|mounts| {
            mounts
                .previous
                .iter()
                .any(|(tab, _)| !mounts.declared.iter().any(|(kept, _)| kept == tab))
        })
    })
}

pub(crate) fn sweep() -> impl IntoElement {
    gpui::canvas(
        |_, window, cx| {
            let id = window.window_handle().window_id();
            if lost_since_begin(id) {
                ardia_telemetry::counts::count("tab_viewports_swept_after_layout");
                window.defer(cx, |window, _| window.refresh());
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_0()
}

pub(crate) fn forget(window: gpui::WindowId) {
    MOUNTS.with_borrow_mut(|all| all.remove(&window));
}

pub fn report(window: gpui::WindowId) -> ViewportReport {
    MOUNTS.with_borrow(|all| {
        all.get(&window)
            .map(|mounts| ViewportReport {
                mounted: mounts.previous.iter().map(|(tab, _)| tab.clone()).collect(),
                live: mounts
                    .previous
                    .iter()
                    .filter(|(tab, _)| {
                        mounts.views.contains_key(tab) || mounts.drawn_ids.contains(tab)
                    })
                    .map(|(tab, _)| tab.clone())
                    .collect(),
                duplicates: mounts.duplicates,
                foreign: mounts.foreign,
            })
            .unwrap_or_default()
    })
}

enum Placement {
    Live {
        view: Option<NativeView>,
        drawn: Option<AnyElement>,
        fresh: bool,
        background: Option<Hsla>,
    },
    Duplicate,
    Foreign,
}

fn place(window: gpui::WindowId, tab: &TabId, radius: f32) -> Placement {
    MOUNTS.with_borrow_mut(|all| {
        let Some(mounts) = all.get_mut(&window) else {
            return Placement::Foreign;
        };
        if mounts.private || !mounts.allowed.contains(tab) {
            mounts.foreign += 1;
            return Placement::Foreign;
        }
        if mounts.taken.contains(tab) || mounts.declared.iter().any(|(mounted, _)| mounted == tab) {
            mounts.duplicates += 1;
            return Placement::Duplicate;
        }
        if mounts.declared.len() >= MAX_MOUNTED_VIEWPORTS {
            mounts.foreign += 1;
            return Placement::Foreign;
        }
        mounts.declared.push((tab.clone(), radius));
        Placement::Live {
            view: mounts.views.get(tab).cloned(),
            drawn: mounts.drawn.remove(tab),
            fresh: !mounts.previous.iter().any(|(mounted, _)| mounted == tab),
            background: mounts.background,
        }
    })
}

pub struct TabViewport {
    tab: TabId,
    radius: f32,
    child: Option<AnyElement>,
    live: bool,
    pane: Option<gpui::EntityId>,
    parts: Vec<gpui::EntityId>,
}

pub fn tab_viewport(tab: TabId) -> TabViewport {
    TabViewport {
        tab,
        radius: 0.0,
        child: None,
        live: false,
        pane: crate::window::panes::drawing_pane(),
        parts: crate::window::parts::enclosing_parts(),
    }
}

impl TabViewport {
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = if radius.is_finite() {
            radius.clamp(0.0, 64.0)
        } else {
            0.0
        };
        self
    }

    fn keep_across_reuse(&self, window: gpui::WindowId) {
        crate::window::panes::note_hole_in(self.pane);
        crate::window::parts::note_hole_in(&self.parts);
        let tab = self.tab.clone();
        let radius = self.radius;
        crate::window::parts::on_reuse(|| {
            Rc::new(move |_: &mut Window, _: &mut App| redeclare(window, &tab, radius))
        });
    }

    fn build(&mut self, window: &mut Window) -> AnyElement {
        let id = window.window_handle().window_id();
        let placement = place(id, &self.tab, self.radius);
        self.live = matches!(placement, Placement::Live { .. });
        if self.live {
            self.keep_across_reuse(id);
        }
        let kind = match placement {
            Placement::Live { .. } => "tab-viewport",
            Placement::Duplicate => "tab-viewport-duplicate",
            Placement::Foreign => "tab-viewport-unavailable",
        };
        let selector = format!("{kind}:{}", self.tab);
        let shell = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .size_full()
            .relative()
            .overflow_hidden()
            .rounded(crate::scale::px(self.radius));
        match placement {
            Placement::Live {
                view,
                drawn,
                fresh,
                background,
            } => {
                if fresh {
                    window.request_animation_frame();
                }
                let shell = shell.when_some(background, |shell, fill| shell.bg(fill));
                match drawn {
                    Some(drawn) => shell.child(drawn).into_any_element(),
                    None => shell
                        .when_some(PageSlots::current(window), |shell, slots| {
                            shell.child(slots.measure(&self.tab))
                        })
                        .when_some(view, |shell, view| {
                            shell.child(div().size_full().child(view))
                        })
                        .into_any_element(),
                }
            }
            Placement::Duplicate | Placement::Foreign => shell.into_any_element(),
        }
    }
}

impl Element for TabViewport {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut element = self.build(window);
        let layout = element.request_layout(window, cx);
        self.child = Some(element);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if self.live && record_bounds(window.window_handle().window_id(), &self.tab, bounds) {
            window.defer(cx, |window, _| window.refresh());
        }
        if let Some(child) = self.child.as_mut() {
            child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = self.child.as_mut() {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_caps_live_mounts_per_window() {
        let window = gpui::WindowId::from(9101u64);
        let tabs: Vec<TabId> = (0..(MAX_MOUNTED_VIEWPORTS + 4))
            .map(|ix| TabId::new(format!("tab-{ix}")))
            .collect();
        MOUNTS.with_borrow_mut(|all| {
            all.insert(window, Mounts::default());
        });
        let _ = begin_frame(
            window,
            tabs.iter().cloned(),
            Vec::new(),
            gpui::hsla(0.0, 0.0, 0.0, 1.0),
            false,
        );
        let mut live = 0;
        let mut refused = 0;
        for tab in &tabs {
            match place(window, tab, 0.0) {
                Placement::Live { .. } => live += 1,
                Placement::Foreign => refused += 1,
                Placement::Duplicate => panic!("distinct tabs should not be duplicates"),
            }
        }
        assert_eq!(live, MAX_MOUNTED_VIEWPORTS);
        assert_eq!(refused, 4);
        let extra = TabId::new(format!("tab-{}", MAX_MOUNTED_VIEWPORTS + 1));
        redeclare(window, &extra, 0.0);
        let frame = begin_frame(
            window,
            tabs.iter().cloned(),
            Vec::new(),
            gpui::hsla(0.0, 0.0, 0.0, 1.0),
            false,
        );
        assert_eq!(frame.mounted.len(), MAX_MOUNTED_VIEWPORTS);
        assert_eq!(report(window).foreign, 4);
        forget(window);
    }
}
