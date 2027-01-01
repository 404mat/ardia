use gpui::StatefulInteractiveElement;

pub trait InSet: StatefulInteractiveElement {
    fn a11y_set_size(self, items: usize) -> Self {
        self.aria_size_of_set(items)
    }

    fn a11y_set_item(self, index: usize) -> Self {
        self.aria_position_in_set(index)
    }
}

impl<E: StatefulInteractiveElement> InSet for E {}
