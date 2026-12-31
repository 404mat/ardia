use std::hash::{Hash, Hasher};

use gpui::{App, Bounds, Pixels, Point, SceneSnapshot, SlidingLayer, Window, point, px};
use state::ProfileId;
use theme::layout::sidebar;

use super::with_pager;

fn key(window: &str, profile: &ProfileId) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    ("sidebar-page-layer", window, profile).hash(&mut hasher);
    hasher.finish()
}

pub(crate) fn layer(window: &str, profile: &ProfileId, slot: usize, width: f32) -> SlidingLayer {
    let width = f32::from(crate::scale::px(width));
    SlidingLayer {
        key: key(window, profile),
        motion: with_pager(window, |pager| pager.layer_motion(slot, width)),
    }
}

fn rest(page: Pixels, clip: Bounds<Pixels>, window: &Window) -> Option<Pixels> {
    let inset = crate::scale::px(sidebar::INSET);
    let whole = (clip.size.width - page - inset * 2.).abs() < px(1.);
    let scale = window.scale_factor();
    let left = f32::from(clip.left() + inset);
    whole.then(|| px((left * scale).round() / scale))
}

pub(crate) fn paint(
    layer: Option<&SlidingLayer>,
    snapshot: &SceneSnapshot,
    (page, captured_at): (Bounds<Pixels>, Point<Pixels>),
    clip: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    let moved = page.origin - captured_at;
    match layer.zip(rest(page.size.width, clip, window)) {
        Some((layer, left)) => {
            let rest = point(left - captured_at.x, moved.y);
            window.paint_sliding_layer(layer, snapshot, rest, clip, cx);
        }
        None => window.replay_scene_snapshot_translated(snapshot, moved, clip),
    }
}

pub(crate) fn follow(id: &str, order: &[ProfileId], width: f32, window: &mut Window) {
    if !window.supports_layer_motion() {
        return;
    }
    let position = with_pager(id, |pager| pager.swipe.last_position());
    for slot in crate::sidebar::visible_slots(position, order.len()) {
        window.move_sliding_layer(&layer(id, &order[slot], slot, width));
    }
}
