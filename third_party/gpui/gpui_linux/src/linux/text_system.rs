pub(crate) use gpui_wgpu::CosmicTextSystem;

use font_kit::family_name::FamilyName;
use font_kit::properties::Properties;
use font_kit::sources::fontconfig::FontconfigSource;

pub(crate) const LAST_RESORT_UI_FAMILY: &str = "IBM Plex Sans";

pub(crate) fn desktop_ui_family() -> String {
    ui_family_or_last_resort(fontconfig_sans_serif())
}

fn fontconfig_sans_serif() -> Option<String> {
    let source = FontconfigSource::new();
    let handle = source
        .select_best_match(&[FamilyName::SansSerif], &Properties::new())
        .ok()?;
    let font = handle.load().ok()?;
    Some(font.family_name())
}

fn ui_family_or_last_resort(desktop: Option<String>) -> String {
    desktop
        .map(|family| family.trim().to_owned())
        .filter(|family| !family.is_empty())
        .unwrap_or_else(|| LAST_RESORT_UI_FAMILY.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{PlatformTextSystem, font};

    #[test]
    fn the_desktop_sans_serif_family_wins_over_the_last_resort() {
        assert_eq!(
            ui_family_or_last_resort(Some("Cantarell".into())),
            "Cantarell"
        );
        assert_eq!(
            ui_family_or_last_resort(Some("  Noto Sans ".into())),
            "Noto Sans"
        );
    }

    #[test]
    fn a_desktop_without_a_sans_serif_family_keeps_the_last_resort() {
        assert_eq!(ui_family_or_last_resort(None), LAST_RESORT_UI_FAMILY);
        assert_eq!(
            ui_family_or_last_resort(Some("   ".into())),
            LAST_RESORT_UI_FAMILY
        );
    }

    #[test]
    fn the_system_ui_font_is_the_desktop_sans_serif_family() {
        let Some(desktop) = fontconfig_sans_serif() else {
            return;
        };
        let text_system = CosmicTextSystem::new(&desktop_ui_family());
        let system_ui = text_system
            .font_id(&font(".SystemUIFont"))
            .expect("the system UI font resolves to an installed family");
        let sans_serif = text_system
            .font_id(&font(desktop.clone()))
            .expect("fontconfig's sans-serif family is installed");
        assert_eq!(system_ui, sans_serif, "{desktop}");
    }
}
