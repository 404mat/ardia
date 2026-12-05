use gpui::{PlatformKeyboardLayout, SharedString};

#[derive(Clone)]
pub(crate) struct LinuxKeyboardLayout {
    name: SharedString,
    shifted: Vec<(char, char)>,
}

impl PlatformKeyboardLayout for LinuxKeyboardLayout {
    fn id(&self) -> &str {
        &self.name
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn shifted_symbols(&self) -> Vec<(char, char)> {
        self.shifted.clone()
    }
}

impl LinuxKeyboardLayout {
    pub(crate) fn new(name: SharedString) -> Self {
        Self {
            name,
            shifted: Vec::new(),
        }
    }

    #[cfg(any(feature = "wayland", feature = "x11"))]
    pub(crate) fn from_keymap(
        keymap: &xkbcommon::xkb::Keymap,
        layout: xkbcommon::xkb::LayoutIndex,
    ) -> Self {
        Self {
            name: keymap.layout_get_name(layout).to_string().into(),
            shifted: shifted_symbols(keymap, layout),
        }
    }
}

#[cfg(any(feature = "wayland", feature = "x11"))]
pub(crate) fn shifted_symbols(
    keymap: &xkbcommon::xkb::Keymap,
    layout: xkbcommon::xkb::LayoutIndex,
) -> Vec<(char, char)> {
    use xkbcommon::xkb;

    let single = |sym: xkb::Keysym| {
        let text = xkb::keysym_to_utf8(sym);
        let mut chars = text.trim_end_matches('\0').chars();
        let c = chars.next()?;
        chars.next().is_none().then_some(c)
    };
    let mut pairs = Vec::new();
    for raw in keymap.min_keycode().raw()..=keymap.max_keycode().raw() {
        let key = xkb::Keycode::new(raw);
        let level = |index: xkb::LevelIndex| {
            keymap
                .key_get_syms_by_level(key, layout, index)
                .first()
                .copied()
        };
        let (Some(base), Some(shifted)) = (level(0), level(1)) else {
            continue;
        };
        if base.is_keypad_key() || shifted.is_keypad_key() {
            continue;
        }
        if let (Some(base), Some(shifted)) = (single(base), single(shifted)) {
            pairs.push((base, shifted));
        }
    }
    pairs
}

#[cfg(all(test, any(feature = "wayland", feature = "x11")))]
mod tests {
    use super::*;
    use xkbcommon::xkb;

    fn keymap(layout: &str) -> xkb::Keymap {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        xkb::Keymap::new_from_names(
            &context,
            "",
            "pc105",
            layout,
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("the layout compiles")
    }

    #[test]
    fn a_layout_lists_what_its_main_keys_type_with_shift() {
        let us = LinuxKeyboardLayout::from_keymap(&keymap("us"), 0).shifted_symbols();
        for pair in [('[', '{'), (']', '}'), ('\\', '|'), ('=', '+'), ('7', '&')] {
            assert!(us.contains(&pair), "US types {pair:?}: {us:?}");
        }
        assert!(us.contains(&('a', 'A')));
        assert!(
            !us.iter().any(|(base, _)| *base == '+'),
            "the keypad + isn't a main key: {us:?}"
        );
        let norwegian = LinuxKeyboardLayout::from_keymap(&keymap("no"), 0).shifted_symbols();
        assert!(norwegian.contains(&('7', '/')), "{norwegian:?}");
        assert!(!norwegian.contains(&('7', '&')), "{norwegian:?}");
    }
}
