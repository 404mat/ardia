use std::cell::Cell;
use std::rc::Rc;

use gpui::{HitboxLayer, IntoElement, Pixels, Point, Styled, Window, canvas};

#[derive(Clone, Default)]
pub struct CoverProbe(Rc<Cell<Option<HitboxLayer>>>);

impl CoverProbe {
    pub fn marker(&self) -> impl IntoElement + use<> {
        let layer = self.0.clone();
        canvas(
            move |_, window, _| layer.set(Some(window.hitbox_layer())),
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    pub fn uncovered_at(&self, position: Point<Pixels>, window: &Window) -> bool {
        self.0
            .get()
            .is_none_or(|layer| layer.is_hovered_at(position, window))
    }
}
