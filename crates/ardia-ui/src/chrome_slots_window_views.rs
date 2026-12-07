use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, SharedString, Window, div,
};

use super::{Composition, Contribution, Portal, SlotId};

pub const MAX_WINDOW_VIEWS: usize = 64;

pub type MakeWindowView = Rc<dyn Fn(&str, &mut App) -> AnyView>;

type Views = Rc<RefCell<HashMap<SharedString, AnyView>>>;

pub fn window_view_contribution(
    owner: impl Into<SharedString>,
    slot: SlotId,
    mode: Composition,
    make: MakeWindowView,
) -> Contribution {
    let failed = Rc::new(Cell::new(false));
    let views: Views = Rc::default();
    Contribution::new(owner, slot, mode, move |context, inner| {
        if failed.get() {
            return inner.unwrap_or_else(|| div().into_any_element());
        }
        WindowView {
            window: SharedString::from(context.window.to_owned()),
            views: Rc::clone(&views),
            make: Rc::clone(&make),
            inner,
            failed: Rc::clone(&failed),
        }
        .into_any_element()
    })
}

struct WindowView {
    window: SharedString,
    views: Views,
    make: MakeWindowView,
    inner: Option<AnyElement>,
    failed: Rc<Cell<bool>>,
}

impl WindowView {
    fn view(&self, cx: &mut App) -> AnyView {
        if let Some(view) = self.views.borrow().get(&self.window) {
            return view.clone();
        }
        let view = (self.make)(&self.window, cx);
        let mut views = self.views.borrow_mut();
        if views.len() >= MAX_WINDOW_VIEWS {
            let evicted = views.keys().find(|window| **window != self.window).cloned();
            if let Some(evicted) = evicted {
                views.remove(&evicted);
            }
        }
        views.insert(self.window.clone(), view.clone());
        view
    }
}

impl Element for WindowView {
    type RequestLayoutState = AnyElement;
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
        let view = self.view(cx);
        let mut portal = Portal::new(view)
            .inner(self.inner.take())
            .failing(Rc::clone(&self.failed))
            .into_any_element();
        (portal.request_layout(window, cx), portal)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        portal: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        portal.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        portal: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        portal.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext, Context, InteractiveElement, Render, Styled, TestAppContext, point, px, size,
    };

    use super::super::{compose, register};
    use super::*;

    struct Named(String);

    impl Render for Named {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let selector = format!("window-view:{}", self.0);
            div().debug_selector(move || selector).size_full()
        }
    }

    #[gpui::test]
    fn each_browser_window_gets_its_own_view_made_for_it(cx: &mut TestAppContext) {
        let made: Rc<RefCell<Vec<String>>> = Rc::default();
        let log = Rc::clone(&made);
        let handle = cx.update(|cx| {
            register(
                window_view_contribution(
                    "plugin:zen",
                    SlotId::WindowRoot,
                    Composition::Replace,
                    Rc::new(move |window: &str, cx: &mut App| {
                        log.borrow_mut().push(window.to_owned());
                        cx.new(|_| Named(window.to_owned())).into()
                    }),
                ),
                cx,
            )
        });
        let visual = cx.add_empty_window();
        for window in ["w1", "w2", "w1", "w2"] {
            visual.draw(
                point(px(0.0), px(0.0)),
                size(px(400.0), px(300.0)),
                |_, _| {
                    compose(SlotId::WindowRoot, window, None, || {
                        div().into_any_element()
                    })
                },
            );
        }
        assert_eq!(
            *made.borrow(),
            vec!["w1".to_owned(), "w2".to_owned()],
            "one view per window, made once and kept"
        );
        cx.update(|cx| assert!(handle.dispose(cx)));
    }
}
