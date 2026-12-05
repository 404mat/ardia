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
        let level = |index: xkb::LevelIndex| match keymap.key_get_syms_by_level(key, layout, index)
        {
            [sym] => Some(*sym),
            _ => None,
        };
        let Some(base) = level(0) else {
            continue;
        };
        let shifted = if keymap.num_levels_for_key(key, layout) == 1 {
            Some(base)
        } else {
            level(1)
        };
        let Some(shifted) = shifted else {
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

    #[test]
    fn a_one_level_key_counts_and_a_level_of_several_keysyms_does_not() {
        let text = r#"xkb_keymap {
            xkb_keycodes "t" {
                minimum = 8;
                maximum = 255;
                <AE12> = 21;
                <PLUS> = 22;
                <AD11> = 34;
            };
            xkb_types "t" {
                type "ONE_LEVEL" {
                    modifiers = none;
                    level_name[Level1] = "Any";
                };
                type "TWO_LEVEL" {
                    modifiers = Shift;
                    map[Shift] = Level2;
                    level_name[Level1] = "Base";
                    level_name[Level2] = "Shift";
                };
            };
            xkb_compat "t" { };
            xkb_symbols "t" {
                key <AE12> { type = "TWO_LEVEL", [ equal, plus ] };
                key <PLUS> { type = "ONE_LEVEL", [ plus ] };
                key <AD11> { type = "TWO_LEVEL", [ bracketleft, { braceleft, braceright } ] };
            };
        };"#;
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_string(
            &context,
            text.to_owned(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("the keymap compiles");
        let pairs = shifted_symbols(&keymap, 0);
        assert!(pairs.contains(&('=', '+')), "{pairs:?}");
        assert!(
            pairs.contains(&('+', '+')),
            "a one-level + key types + without Shift: {pairs:?}"
        );
        assert!(
            !pairs.iter().any(|(base, _)| *base == '['),
            "a Shift level of two keysyms isn't one symbol: {pairs:?}"
        );
    }
}
