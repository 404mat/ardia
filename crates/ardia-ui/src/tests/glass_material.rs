use std::time::Duration;

use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use gpui::AppContext as _;
use gpui::{TestAppContext, VisualTestContext};

use super::support::Browser;
use crate::msg::Msg;

const FRAME: Duration = Duration::from_micros(16_667);
const FRAMES: usize = 24;

#[derive(Clone, Debug)]
struct Frame {
    glass: Vec<(u64, f32, f32)>,
    paths: usize,
}

fn capture(browser: &Browser, cx: &mut TestAppContext) -> Frame {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scene = window.rendered_scene();
        Frame {
            glass: scene
                .liquid_glass_regions
                .iter()
                .map(|region| {
                    let size = region.bounds.size;
                    (region.id, region.alpha, size.width.0 * size.height.0)
                })
                .collect(),
            paths: scene.paths.len(),
        }
    })
    .expect("the window is open")
}

fn open_the_site_panel(cx: &mut TestAppContext, composites: bool) -> (Frame, Vec<Frame>) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://news.example/story");
    VisualTestContext::from_window(browser.handle.into(), cx)
        .set_composites_liquid_glass(composites);
    crate::look::note_liquid_glass_available(true);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("glassTintAmount", 0.5),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    let before = capture(&browser, cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::TogglePopover(Popover::SiteControls), window, cx)
        })
        .expect("the window is open");
    let mut frames = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        frames.push(capture(&browser, cx));
        std::thread::sleep(FRAME);
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
    }
    (before, frames)
}

fn opened_glass(before: &Frame, frame: &Frame) -> Vec<(u64, f32, f32)> {
    frame
        .glass
        .iter()
        .filter(|(id, _, _)| before.glass.iter().all(|(was, _, _)| was != id))
        .copied()
        .collect()
}

#[gpui::test]
fn a_fading_panel_stays_native_glass_on_every_frame(cx: &mut TestAppContext) {
    let (before, frames) = open_the_site_panel(cx, true);
    let rest = frames.last().expect("frames");
    let (panel, rest_alpha, _) = opened_glass(&before, rest)
        .into_iter()
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .expect("the open panel is glass");
    assert!((rest_alpha - 1.0).abs() < 1e-4, "{rest_alpha}");

    let panel_alpha = |frame: &Frame| {
        frame
            .glass
            .iter()
            .find(|(id, _, _)| *id == panel)
            .map(|(_, alpha, _)| *alpha)
    };
    let first = frames
        .iter()
        .position(|frame| panel_alpha(frame).is_some())
        .expect("the panel shows");
    let alphas = frames[first..]
        .iter()
        .map(|frame| panel_alpha(frame).expect("the panel stays native glass once shown"))
        .collect::<Vec<_>>();
    assert!(
        alphas.iter().filter(|alpha| **alpha < 1.0 - 1e-4).count() >= 2,
        "the panel fades in as native glass over several frames: {alphas:?}"
    );
    assert!(
        alphas.windows(2).all(|pair| pair[1] >= pair[0] - 1e-4),
        "its alpha follows the fade: {alphas:?}"
    );
    assert!(
        frames.iter().all(|frame| frame.paths <= rest.paths),
        "no frame paints the panel as frost: {frames:?}"
    );
}

#[gpui::test]
fn a_fading_panel_is_frost_where_the_window_cannot_composite_glass(cx: &mut TestAppContext) {
    let (before, frames) = open_the_site_panel(cx, false);
    assert!(frames.iter().all(|frame| frame.glass.is_empty()));
    let rest = frames.last().expect("frames");
    assert!(
        rest.paths > before.paths,
        "the open panel paints its frost rim: {} before, {} open",
        before.paths,
        rest.paths
    );
}

#[gpui::test]
fn an_open_glass_panel_casts_a_soft_shadow_around_its_glass(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://news.example/story");
    VisualTestContext::from_window(browser.handle.into(), cx).set_composites_liquid_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("glassTintAmount", 0.5),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    let before = capture(&browser, cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::TogglePopover(Popover::SiteControls), window, cx)
        })
        .expect("the window is open");
    for _ in 0..FRAMES {
        std::thread::sleep(FRAME);
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
    }
    let rest = capture(&browser, cx);
    let (panel, _, _) = opened_glass(&before, &rest)
        .into_iter()
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .expect("the open panel is glass");
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        let region = scene
            .liquid_glass_regions
            .iter()
            .find(|region| region.id == panel)
            .expect("the panel's glass region");
        let around: Vec<(f32, f32)> = scene
            .shadows
            .iter()
            .filter(|shadow| {
                !shadow.inset.as_bool()
                    && shadow.shape_bounds.size.width == region.bounds.size.width
                    && (shadow.shape_bounds.size.height.0 - region.bounds.size.height.0).abs() <= 1.
                    && shadow.shape_bounds.origin.x == region.bounds.origin.x
                    && shadow.shape_bounds.origin.y > region.bounds.origin.y
            })
            .map(|shadow| (shadow.blur_radius.0 / scale, shadow.color.a))
            .collect();
        let expected: Vec<(f32, f32)> = crate::primitives::glass::GLASS_SHADOW_LAYERS
            .iter()
            .map(|&(_, blur, alpha)| {
                (
                    blur * crate::primitives::glass::GLASS_SHADOW_PANEL_SCALE,
                    alpha,
                )
            })
            .collect();
        assert_eq!(around.len(), expected.len(), "{around:?}");
        for ((blur, alpha), (want_blur, want_alpha)) in around.iter().zip(&expected) {
            assert!((blur - want_blur).abs() < 0.01, "{around:?}");
            assert!((alpha - want_alpha).abs() < 0.01, "{around:?}");
        }
    })
    .expect("the window is open");
}

fn pinned_tiles(cx: &mut TestAppContext, count: usize) -> Browser {
    let browser = Browser::open(cx);
    VisualTestContext::from_window(browser.handle.into(), cx).set_composites_liquid_glass(true);
    crate::look::note_liquid_glass_available(true);
    for index in 0..count {
        let tab = browser.new_tab(cx, &format!("https://tile{index}.example/"));
        browser.act(
            cx,
            Action::SetPin {
                tab,
                pin: Some(ardia_state::model::TabPin::TILE),
            },
        );
    }
    browser.new_tab(cx, "https://page.example/");
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("glassTintAmount", 0.5),
            from_sync: false,
        },
    );
    browser.settle_rows(cx);
    browser.redraw(cx);
    browser
}

#[gpui::test]
fn pinned_tiles_are_one_native_glass_group_at_the_old_apps_strength(cx: &mut TestAppContext) {
    let browser = pinned_tiles(cx, 4);
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scene = window.rendered_scene();
        let tiles: Vec<_> = scene
            .liquid_glass_regions
            .iter()
            .filter(|region| {
                region.group_id == Some(crate::primitives::glass::PINNED_GRID_GLASS_GROUP)
            })
            .collect();
        assert_eq!(tiles.len(), 4, "every tile is native glass");
        for tile in &tiles {
            assert!(
                (tile.alpha - crate::primitives::glass::CONTROL_GLASS_STRENGTH).abs() < 1e-6,
                "{}",
                tile.alpha
            );
            assert_eq!(tile.style, gpui::LiquidGlassStyle::Clear);
            assert!(tile.tint.is_some_and(|tint| tint.a > 0.0));
            let around: Vec<_> = scene
                .shadows
                .iter()
                .filter(|shadow| {
                    shadow
                        .knocked_out_box()
                        .is_some_and(|hole| hole == tile.bounds)
                })
                .collect();
            assert_eq!(
                around.len(),
                crate::primitives::glass::GLASS_SHADOW_LAYERS.len(),
                "each soft shadow layer is knocked out under its tile"
            );
            for shadow in around {
                let hole = shadow.knocked_out_box().expect("knocked out");
                assert!(shadow.bounds.size.width.0 > hole.size.width.0);
            }
        }
        assert!(scene.paths.is_empty(), "no tile paints frost");
    })
    .expect("the window is open");
}
