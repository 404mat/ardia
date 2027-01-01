use std::rc::Rc;

use gpui::{
    AbsoluteLength, App, Div, ElementId, Hsla, IntoElement, ParentElement, RenderOnce,
    SharedString, Stateful, StyleRefinement, Styled, Window, div, prelude::*,
};
use smallvec::SmallVec;
use theme::tokens::radius;

use super::forms::keyboard_selection;
use super::{FOCUS_RING_WIDTH, focus_ring, keyboard_focus, keyboard_only};
use crate::look::Palette;
use crate::primitives::a11y::{Accessible, Role};
use crate::scale::px;

type Choose = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct RovingRadios {
    id: ElementId,
    root: Stateful<Div>,
    options: SmallVec<[(Stateful<Div>, Choose); 4]>,
    selected: Option<usize>,
    corner: f32,
    ring_height: Option<f32>,
    accent: Hsla,
}

impl RovingRadios {
    pub(crate) fn new(id: impl Into<ElementId>, selected: Option<usize>, p: &Palette) -> Self {
        let id = id.into();
        RovingRadios {
            root: div().id(id.clone()).role(Role::RadioGroup),
            id,
            options: SmallVec::new(),
            selected,
            corner: radius::card(),
            ring_height: None,
            accent: p.form_accent,
        }
    }

    pub(crate) fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.root = self.root.a11y(Role::RadioGroup, label);
        self
    }

    pub(crate) fn corner(mut self, corner: f32) -> Self {
        self.corner = corner;
        self
    }

    pub(crate) fn ring_height(mut self, height: f32) -> Self {
        self.ring_height = Some(height);
        self
    }

    pub(crate) fn option(
        mut self,
        face: Stateful<Div>,
        choose: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.options.push((face, Rc::new(choose)));
        self
    }
}

impl Styled for RovingRadios {
    fn style(&mut self) -> &mut StyleRefinement {
        self.root.style()
    }
}

impl RenderOnce for RovingRadios {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.options.len();
        let focus = keyboard_focus(&self.id, count > 0, window, cx);
        let stop = self.selected.filter(|at| *at < count).unwrap_or(0);
        let choices: Rc<[Choose]> = self
            .options
            .iter()
            .map(|(_, choose)| choose.clone())
            .collect();
        let (corner, height) = (self.corner, self.ring_height);
        let mut ring = focus
            .is_focused(window)
            .then(|| focus_ring(self.accent, corner, false));
        let selected = self.selected;
        let options = self.options.into_iter().enumerate();
        self.root
            .children(options.map(move |(index, (face, choose))| {
                let mut face = face.on_click(move |_, window, cx| choose(window, cx));
                if index != stop {
                    return face;
                }
                let edge = match face.style().border_widths.left {
                    Some(AbsoluteLength::Pixels(edge)) => edge,
                    _ => px(0.),
                };
                let ring = ring.take().map(|ring| {
                    let outset = -(edge + px(FOCUS_RING_WIDTH));
                    let ring = ring.top(outset).left(outset).right(outset).bottom(outset);
                    ring.when_some(height, |ring, height| {
                        ring.bottom_auto().h(px(height + 2. * FOCUS_RING_WIDTH))
                    })
                });
                let choices = choices.clone();
                keyboard_only(face, &focus)
                    .on_key_down(move |event, window, cx| {
                        let Some(next) = keyboard_selection(&event.keystroke, stop, count) else {
                            return;
                        };
                        cx.stop_propagation();
                        window.prevent_default();
                        if selected != Some(next) {
                            choices[next](window, cx);
                        }
                    })
                    .children(ring)
            }))
    }
}
