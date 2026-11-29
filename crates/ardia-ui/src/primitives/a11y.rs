use gpui::{SharedString, StatefulInteractiveElement};

pub use gpui::accesskit::{Role, Toggled};

pub trait Accessible: StatefulInteractiveElement {
    fn a11y(self, role: Role, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        let element = self.role(role);
        if label.is_empty() {
            element
        } else {
            element.aria_label(label)
        }
    }

    fn a11y_button(self, label: impl Into<SharedString>) -> Self {
        self.a11y(Role::Button, label).aria_pressable()
    }

    fn a11y_maybe(self, role: Role, label: Option<SharedString>) -> Self {
        match label {
            Some(label) => self.a11y(role, label),
            None => self.role(role),
        }
        .aria_pressable()
    }

    fn a11y_toggled(self, on: bool) -> Self {
        self.aria_toggled(toggled(on))
    }
}

impl<E: StatefulInteractiveElement> Accessible for E {}

pub fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}
