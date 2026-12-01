use ardia_state::windows::WindowKind;
use ardia_ui::UtilityWindowKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TilingRole {
    Tiles,
    Dialog,
    Floats,
}

impl TilingRole {
    pub const fn of_window(kind: WindowKind) -> Self {
        match kind {
            WindowKind::Main | WindowKind::Incognito => Self::Tiles,
            WindowKind::LittleArdia => Self::Floats,
            WindowKind::Settings | WindowKind::Import | WindowKind::Onboarding => Self::Dialog,
        }
    }

    pub const fn of_utility(kind: UtilityWindowKind) -> Self {
        match kind {
            UtilityWindowKind::Settings
            | UtilityWindowKind::Import
            | UtilityWindowKind::Onboarding
            | UtilityWindowKind::Intro => Self::Dialog,
        }
    }

    pub const fn subrole(self) -> Option<&'static str> {
        match self {
            Self::Tiles => None,
            Self::Dialog => Some("AXDialog"),
            Self::Floats => Some("AXSystemFloatingWindow"),
        }
    }
}

pub fn apply(window: &mut gpui::Window, role: TilingRole) {
    let Some(subrole) = role.subrole() else {
        return;
    };
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        use objc2_foundation::NSString;
        let Some(native) = crate::window_frames::utility_native(window) else {
            log::warn!("no native window to mark {subrole} for window managers");
            return;
        };
        let native = native.0.cast::<AnyObject>();
        let subrole = NSString::from_str(subrole);
        unsafe {
            let () = msg_send![native, setAccessibilitySubrole: &*subrole];
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, subrole);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn little_ardia_floats_and_utilities_are_dialogs_while_browser_windows_tile() {
        assert_eq!(TilingRole::of_window(WindowKind::Main).subrole(), None);
        assert_eq!(TilingRole::of_window(WindowKind::Incognito).subrole(), None);
        assert_eq!(
            TilingRole::of_window(WindowKind::LittleArdia).subrole(),
            Some("AXSystemFloatingWindow")
        );
        for kind in [
            UtilityWindowKind::Settings,
            UtilityWindowKind::Import,
            UtilityWindowKind::Onboarding,
            UtilityWindowKind::Intro,
        ] {
            assert_eq!(
                TilingRole::of_utility(kind).subrole(),
                Some("AXDialog"),
                "{kind:?}"
            );
        }
    }
}
