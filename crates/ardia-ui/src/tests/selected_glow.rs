use std::time::{Duration, Instant};

use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{AppContext, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

use super::support::Browser;

const OLD_APP_GHOST_RADIUS: f32 = 10.0;
const OLD_APP_GLOW_RADIUS: f32 = 15.0;

fn selector(tab: &TabId) -> &'static str {
    Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str())
}

fn dark_green(cx: &mut TestAppContext) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", "dark"),
            from_sync: false,
        },
    );
    let profile = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    browser.act(
        cx,
        Action::UpdateProfile {
            profile,
            patch: ardia_state::ProfilePatch {
                color: Some(ardia_theme::ProfileColor::Green),
                ..Default::default()
            },
        },
    );
    let tabs = (0..9)
        .map(|i| browser.new_tab(cx, &format!("https://site{i}.example/")))
        .collect();
    (browser, tabs)
}

struct Painted {
    blur: f32,
    above: f32,
    below: f32,
    alpha: f32,
    white: bool,
}

fn shadows_around(
    cx: &mut TestAppContext,
    browser: &Browser,
    keep: impl Fn(&gpui::Shadow, f32) -> bool,
) -> Vec<Painted> {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        window
            .rendered_scene()
            .shadows
            .iter()
            .filter(|s| !s.inset.as_bool() && keep(s, scale))
            .map(|s| {
                let mask = s.content_mask.bounds;
                let shape = s.shape_bounds;
                Painted {
                    blur: s.blur_radius.0 / scale,
                    above: (shape.origin.y.0 - mask.origin.y.0) / scale,
                    below: (mask.bottom().0 - shape.bottom().0) / scale,
                    alpha: s.color.a,
                    white: s.color.l > 0.99,
                }
            })
            .collect()
    })
    .expect("the window is open")
}

#[gpui::test]
fn a_lifted_row_casts_the_old_apps_ghost_shadow_and_nothing_cuts_its_tail(cx: &mut TestAppContext) {
    let (browser, tabs) = dark_green(cx);
    let held = tabs[3].clone();
    browser.act(cx, Action::ActivateTab { tab: held.clone() });
    browser.redraw(cx);
    browser.settle_rows(cx);
    let row = browser.bounds(cx, selector(&held)).expect("the row");
    let from = row.center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let deadline = Instant::now() + Duration::from_millis(700);
    let mut step: f32 = 0.0;
    while Instant::now() < deadline {
        step += 1.0;
        visual.simulate_mouse_move(
            from + point(px(0.), px(10. + step.min(6.))),
            MouseButton::Left,
            Modifiers::none(),
        );
        visual.run_until_parked();
        visual.update(|window, _| window.refresh());
        std::thread::sleep(Duration::from_millis(16));
    }
    let row_height = f32::from(row.size.height);
    let ghost: Vec<Painted> = shadows_around(cx, &browser, |s, scale| {
        s.color.l < 0.01
            && s.color.a > 0.3
            && (s.shape_bounds.size.height.0 / scale - row_height).abs() < 1.0
    });
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(from, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(!ghost.is_empty(), "the lifted row casts a shadow");
    let offset = crate::sidebar::drag::DRAG_GHOST_SHADOW.3;
    let mut wrong = Vec::new();
    for shadow in &ghost {
        if (shadow.alpha - 0.45).abs() >= 0.02 {
            wrong.push(format!("dark ghost shadow alpha {}", shadow.alpha));
        }
        if shadow.blur != OLD_APP_GHOST_RADIUS {
            wrong.push(format!(
                "blur {} pt, but the old app's shadowRadius {OLD_APP_GHOST_RADIUS} is the sigma",
                shadow.blur
            ));
        }
        let tail = OLD_APP_GHOST_RADIUS * 3.0;
        if shadow.below < tail + offset {
            wrong.push(format!(
                "cut {} pt below the row, its tail reaches {} pt",
                shadow.below,
                tail + offset
            ));
        }
        if shadow.above < tail - offset {
            wrong.push(format!(
                "cut {} pt above the row, its tail reaches {} pt",
                shadow.above,
                tail - offset
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}

#[gpui::test]
fn the_resting_selected_glow_reaches_its_full_tail_over_a_folded_group(cx: &mut TestAppContext) {
    let (browser, tabs) = dark_green(cx);
    browser.act(
        cx,
        Action::CreateGroup {
            tabs: vec![tabs[4].clone(), tabs[5].clone()],
            name: String::new(),
        },
    );
    let group = browser
        .state()
        .group_of(tabs[4].as_str())
        .map(|g| g.id.clone())
        .expect("the group");
    browser.act(
        cx,
        Action::UpdateGroup {
            group,
            patch: ardia_state::actions::GroupPatch {
                collapsed: Some(true),
                ..Default::default()
            },
        },
    );
    let active = tabs[3].clone();
    browser.act(
        cx,
        Action::ActivateTab {
            tab: active.clone(),
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let row = browser.bounds(cx, selector(&active)).expect("the row");
    let glow = shadows_around(cx, &browser, |s, scale| {
        s.color.l > 0.99
            && (s.shape_bounds.origin.y.0 / scale - f32::from(row.origin.y)).abs() < 1.0
            && s.content_mask.bounds.size.height.0 > 2.0
    });
    let below: Vec<&Painted> = glow.iter().filter(|g| g.below > 0.0).collect();
    assert!(!below.is_empty(), "the selected row glows below itself");
    for g in &glow {
        assert!(g.white);
        assert!((g.alpha - 0.15).abs() < 1e-3, "glow alpha {}", g.alpha);
        assert_eq!(g.blur, OLD_APP_GLOW_RADIUS);
    }
    let reach = OLD_APP_GLOW_RADIUS * 3.0;
    assert!(
        below.iter().any(|g| g.below >= reach),
        "the glow under the row is cut before its {reach} pt tail"
    );
}
