#![cfg(target_os = "linux")]

use std::borrow::Cow;

use gpui::{Pixels, PlatformTextSystem, px};
use gpui_wgpu::CosmicTextSystem;

#[test]
fn text_without_font_runs_draws_nothing_before_any_font_is_requested() {
    let system = CosmicTextSystem::new_without_system_fonts("Ardia Test Primary");
    system
        .add_fonts(vec![Cow::Borrowed(include_bytes!("fonts/Primary.ttf"))])
        .unwrap();
    for text in ["", "abc", "ab\ncd", "ab\u{001c}cd"] {
        let layout = system.layout_line(text, px(14.), &[]);
        assert_eq!(layout.len, text.len(), "{text:?}");
        assert_eq!(layout.font_size, px(14.), "{text:?}");
        assert!(layout.runs.is_empty(), "{text:?}");
        assert_eq!(layout.width, Pixels::ZERO, "{text:?}");
    }
}
