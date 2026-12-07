use gpui::WindowKind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ToplevelRole {
    pub(crate) parented: bool,
    pub(crate) dialog: bool,
    pub(crate) modal: bool,
}

impl ToplevelRole {
    pub(crate) fn of(kind: &WindowKind) -> Self {
        match kind {
            WindowKind::Floating => Self {
                parented: true,
                dialog: true,
                modal: false,
            },
            WindowKind::Dialog => Self {
                parented: true,
                dialog: true,
                modal: true,
            },
            _ => Self::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ToplevelRole;
    use gpui::WindowKind;

    #[test]
    fn a_floating_window_is_a_parented_dialog_that_leaves_its_parent_usable() {
        assert_eq!(
            ToplevelRole::of(&WindowKind::Floating),
            ToplevelRole {
                parented: true,
                dialog: true,
                modal: false,
            }
        );
    }

    #[test]
    fn a_dialog_window_is_a_parented_modal_dialog() {
        assert_eq!(
            ToplevelRole::of(&WindowKind::Dialog),
            ToplevelRole {
                parented: true,
                dialog: true,
                modal: true,
            }
        );
    }

    #[test]
    fn a_normal_window_is_an_unparented_toplevel() {
        assert_eq!(
            ToplevelRole::of(&WindowKind::Normal),
            ToplevelRole::default()
        );
        assert_eq!(
            ToplevelRole::of(&WindowKind::PopUp),
            ToplevelRole::default()
        );
    }
}
