use std::hash::{Hash, Hasher};
use std::sync::Arc;

use ardia_theme::RgbaColor;
use gpui::{
    App, Bounds, BoxShadow, Corners, Div, Element, ElementId, GlobalElementId, Hitbox, Hsla,
    InspectorElementId, InteractiveElement, Interactivity, LayoutId, LiquidGlassStyle,
    PaintLiquidGlass, PathBuilder, Pixels, Rgba, SharedString, Style, StyleRefinement, Styled,
    Window, black, div, fill, linear_color_stop, linear_gradient, point, prelude::*, size, white,
};

use crate::look::Look;
use crate::primitives::glass::{
    CONTROL_GLASS_STRENGTH, DARK_GLASS_LIFT, DARK_GLASS_LIFT_TINT, GLASS_SHADOW_CONTROL_SCALE,
    GLASS_SHADOW_LAYERS, GlassLook, GlassState, SURFACE_EDGE_GLOW, SURFACE_EDGE_GLOW_BLUR,
    SURFACE_EDGE_GLOW_OFFSET, SURFACE_GLASS_RIM, SURFACE_GLASS_RIM_DARK, SURFACE_GLASS_RIM_LIGHT,
    SURFACE_GLASS_SHEEN_DARK, SURFACE_GLASS_SHEEN_END, SURFACE_GLASS_SHEEN_LIGHT, control_glass,
    control_glass_on_surface, control_glass_tint_of,
};
use crate::primitives::theme_bridge::rgba;
use crate::scale::px;

pub const GLASS_CONTROL_GROUP: &str = "glass-control";

const LIT_MARKER: Hsla = Hsla {
    h: 0.25,
    s: 0.5,
    l: 0.5,
    a: 1.0,
};
const PRESSED_MARKER: Hsla = Hsla {
    h: 0.75,
    s: 0.5,
    l: 0.5,
    a: 1.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassBacking {
    Native,
    Surface,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlassStates {
    pub rest: Option<GlassState>,
    pub lit: GlassState,
    pub pressed: Option<GlassState>,
}

impl GlassStates {
    pub const TILE: GlassStates = GlassStates {
        rest: Some(GlassState::Rest),
        lit: GlassState::Lit,
        pressed: Some(GlassState::Pressed),
    };
    pub const ROW: GlassStates = GlassStates {
        rest: None,
        lit: GlassState::Lit,
        pressed: Some(GlassState::Pressed),
    };
    pub const HOVER_ONLY: GlassStates = GlassStates {
        rest: Some(GlassState::Rest),
        lit: GlassState::Lit,
        pressed: None,
    };
    pub const LIT_ROW: GlassStates = GlassStates {
        rest: None,
        lit: GlassState::Lit,
        pressed: None,
    };

    pub const fn held(state: GlassState) -> GlassStates {
        GlassStates {
            rest: Some(state),
            lit: state,
            pressed: None,
        }
    }
}

pub fn glass_layer(look: &Look, radius: f32, state: GlassState, backing: GlassBacking) -> Div {
    match backing {
        GlassBacking::Native => control_glass(look, radius, state),
        GlassBacking::Surface => control_glass_on_surface(look, radius, state),
    }
}

fn layer_id(name: &'static str) -> ElementId {
    ElementId::Name(SharedString::new_static(name))
}

#[derive(Clone, Copy)]
struct GlassSpec {
    rest_color: RgbaColor,
    accent: RgbaColor,
    tint: f32,
    dark: bool,
    radius: f32,
    states: GlassStates,
    backing: GlassBacking,
}

struct StatefulGlass {
    interactivity: Interactivity,
    spec: GlassSpec,
}

impl Styled for StatefulGlass {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.interactivity.base_style
    }
}

impl InteractiveElement for StatefulGlass {
    fn interactivity(&mut self) -> &mut Interactivity {
        &mut self.interactivity
    }
}

fn glass_id(global_id: Option<&GlobalElementId>) -> Option<u64> {
    let global_id = global_id?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (**global_id).hash(&mut hasher);
    Some(hasher.finish())
}

fn active_state(style: &Style, states: GlassStates) -> Option<GlassState> {
    if style.border_color == Some(PRESSED_MARKER) {
        states.pressed
    } else if style.border_color == Some(LIT_MARKER) {
        Some(states.lit)
    } else {
        states.rest
    }
}

impl Element for StatefulGlass {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        self.interactivity.element_id.clone()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.interactivity.source_location()
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout_id = self.interactivity.request_layout(
            global_id,
            inspector_id,
            window,
            cx,
            |style, window, cx| window.request_layout(style, [], cx),
        );
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.interactivity.prepaint(
            global_id,
            inspector_id,
            bounds,
            bounds.size,
            window,
            cx,
            |_, _, hitbox, _, _| hitbox,
        )
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let spec = self.spec;
        self.interactivity.paint(
            global_id,
            inspector_id,
            bounds,
            hitbox.as_ref(),
            window,
            cx,
            |style, window, _| {
                if let Some(state) = active_state(style, spec.states) {
                    paint_glass_state(global_id, bounds, spec, state, window);
                }
            },
        );
    }
}

fn control_glass_shadows() -> [BoxShadow; 2] {
    GLASS_SHADOW_LAYERS.map(|(y, blur, alpha)| BoxShadow {
        color: black().opacity(alpha),
        offset: point(gpui::px(0.), px(y * GLASS_SHADOW_CONTROL_SCALE)),
        blur_radius: px(blur * GLASS_SHADOW_CONTROL_SCALE),
        spread_radius: gpui::px(0.),
        inset: false,
    })
}

fn surface_edge_glow_shadows() -> [BoxShadow; 2] {
    [SURFACE_EDGE_GLOW_OFFSET, -SURFACE_EDGE_GLOW_OFFSET].map(|dy| BoxShadow {
        color: white().opacity(SURFACE_EDGE_GLOW),
        offset: point(gpui::px(0.), px(dy)),
        blur_radius: px(SURFACE_EDGE_GLOW_BLUR),
        spread_radius: gpui::px(0.),
        inset: true,
    })
}

fn surface_rim_path(bounds: Bounds<Pixels>, corner: Pixels, stroke: Pixels) -> Option<gpui::Path> {
    let inset = stroke / 2.;
    let inner = Bounds::new(
        point(bounds.origin.x + inset, bounds.origin.y + inset),
        size(
            (bounds.size.width - stroke).max(Pixels::ZERO),
            (bounds.size.height - stroke).max(Pixels::ZERO),
        ),
    );
    let r = (corner - inset)
        .max(Pixels::ZERO)
        .min(inner.size.width / 2.)
        .min(inner.size.height / 2.);
    let (left, top) = (inner.origin.x, inner.origin.y);
    let (right, bottom) = (left + inner.size.width, top + inner.size.height);
    let mut path = PathBuilder::stroke(stroke);
    path.move_to(point(left + r, top));
    path.line_to(point(right - r, top));
    path.curve_to(point(right, top + r), point(right, top));
    path.line_to(point(right, bottom - r));
    path.curve_to(point(right - r, bottom), point(right, bottom));
    path.line_to(point(left + r, bottom));
    path.curve_to(point(left, bottom - r), point(left, bottom));
    path.line_to(point(left, top + r));
    path.curve_to(point(left + r, top), point(left, top));
    path.close();
    path.build().ok()
}

fn paint_glass_state(
    global_id: Option<&GlobalElementId>,
    bounds: Bounds<Pixels>,
    spec: GlassSpec,
    state: GlassState,
    window: &mut Window,
) {
    if bounds.size.width <= Pixels::ZERO || bounds.size.height <= Pixels::ZERO {
        return;
    }
    let radius = px(spec.radius);
    let corners = Corners::all(radius).clamp_radii_for_quad_size(bounds.size);
    match spec.backing {
        GlassBacking::Native => {
            let shadows = control_glass_shadows();
            window.paint_drop_shadows_outside(bounds, corners, &shadows);
            let corner_radius = corners
                .top_left
                .max(corners.top_right)
                .max(corners.bottom_right)
                .max(corners.bottom_left);
            let tint = rgba(control_glass_tint_of(
                spec.rest_color,
                spec.accent,
                state,
                spec.tint,
            ));
            window.paint_liquid_glass(PaintLiquidGlass {
                id: glass_id(global_id),
                bounds,
                corner_radius,
                tint: Some(tint),
                style: LiquidGlassStyle::Clear,
                group_id: None,
                alpha: CONTROL_GLASS_STRENGTH,
                triangle: None,
            });
        }
        GlassBacking::Surface => {
            let glass = control_glass_tint_of(spec.rest_color, spec.accent, state, spec.tint);
            let fill_color = Hsla::from(rgba(glass.with_alpha(glass.a * CONTROL_GLASS_STRENGTH)));
            if !fill_color.is_transparent() {
                window.paint_quad(fill(bounds, fill_color).corner_radii(corners));
            }
            if spec.dark {
                let lift = Hsla::from(Rgba {
                    r: DARK_GLASS_LIFT_TINT[0],
                    g: DARK_GLASS_LIFT_TINT[1],
                    b: DARK_GLASS_LIFT_TINT[2],
                    a: DARK_GLASS_LIFT,
                });
                window.paint_quad(fill(bounds, lift).corner_radii(corners));
                let edge_glow = surface_edge_glow_shadows();
                window.paint_inset_shadows(bounds, corners, &edge_glow);
            }
            let (rim, sheen) = if spec.dark {
                (SURFACE_GLASS_RIM_DARK, SURFACE_GLASS_SHEEN_DARK)
            } else {
                (SURFACE_GLASS_RIM_LIGHT, SURFACE_GLASS_SHEEN_LIGHT)
            };
            window.paint_quad(
                fill(
                    bounds,
                    linear_gradient(
                        180.,
                        linear_color_stop(white().opacity(sheen), 0.),
                        linear_color_stop(white().opacity(0.), SURFACE_GLASS_SHEEN_END),
                    ),
                )
                .corner_radii(corners),
            );
            let stroke = gpui::px(SURFACE_GLASS_RIM);
            if let Some(path) = surface_rim_path(bounds, radius, stroke) {
                if spec.dark {
                    window.paint_path(
                        path.clone(),
                        linear_gradient(
                            180.,
                            linear_color_stop(white().opacity(rim[0]), 0.),
                            linear_color_stop(white().opacity(0.), 0.5),
                        ),
                    );
                    window.paint_path(
                        path,
                        linear_gradient(
                            180.,
                            linear_color_stop(white().opacity(0.), 0.5),
                            linear_color_stop(white().opacity(rim[1]), 1.),
                        ),
                    );
                } else {
                    window.paint_path(
                        path,
                        linear_gradient(
                            180.,
                            linear_color_stop(white().opacity(rim[0]), 0.),
                            linear_color_stop(white().opacity(rim[1]), 1.),
                        ),
                    );
                }
            }
        }
    }
}

pub fn stateful_glass(look: &Look, radius: f32, states: GlassStates, backing: GlassBacking) -> Div {
    stateful_glass_in(
        SharedString::new_static(GLASS_CONTROL_GROUP),
        look,
        radius,
        states,
        backing,
    )
}

pub fn stateful_glass_in(
    group: SharedString,
    look: &Look,
    radius: f32,
    states: GlassStates,
    backing: GlassBacking,
) -> Div {
    let pressable = states.pressed.is_some();
    if states.rest == Some(states.lit) && !pressable {
        return div()
            .absolute()
            .inset_0()
            .child(glass_layer(look, radius, states.lit, backing));
    }
    let spec = GlassSpec {
        rest_color: look.theme.roles.pinned_resting,
        accent: look.theme.roles.accent,
        tint: GlassLook::of_look(look).tint,
        dark: look.dark,
        radius,
        states,
        backing,
    };
    let element_id = ElementId::NamedChild(Arc::new(layer_id("glass-state")), group.clone());
    let element = StatefulGlass {
        interactivity: Interactivity::new(),
        spec,
    }
    .id(element_id)
    .absolute()
    .inset_0()
    .group_hover(group.clone(), |s| s.border_color(LIT_MARKER))
    .when(pressable, |this| {
        this.group_active(group, |s| s.border_color(PRESSED_MARKER))
    });
    div().absolute().inset_0().child(element)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_shows_rest_lit_and_pressed_glass() {
        let tile = GlassStates::TILE;
        assert_eq!(tile.rest, Some(GlassState::Rest));
        assert_eq!(tile.lit, GlassState::Lit);
        assert_eq!(tile.pressed, Some(GlassState::Pressed));
    }

    #[test]
    fn a_row_has_no_glass_until_it_is_lit() {
        assert_eq!(GlassStates::ROW.rest, None);
        assert_eq!(GlassStates::LIT_ROW.pressed, None);
    }

    #[test]
    fn an_open_control_holds_one_state() {
        let held = GlassStates::held(GlassState::Pressed);
        assert_eq!(held.rest, Some(GlassState::Pressed));
        assert_eq!(held.lit, GlassState::Pressed);
        assert_eq!(held.pressed, None);
    }

    struct ControlHarness {
        look: Look,
        states: GlassStates,
        backing: GlassBacking,
        clicks: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl gpui::Render for ControlHarness {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            use crate::primitives::a11y::Accessible;
            let clicks = std::rc::Rc::clone(&self.clicks);
            div().size_full().child(
                div()
                    .id("test-glass-btn")
                    .a11y_button("Glass Action")
                    .group(GLASS_CONTROL_GROUP)
                    .absolute()
                    .left(gpui::px(40.))
                    .top(gpui::px(40.))
                    .w(gpui::px(120.))
                    .h(gpui::px(36.))
                    .child(stateful_glass(&self.look, 8., self.states, self.backing))
                    .on_click(move |_, _, _| {
                        clicks.set(clicks.get() + 1);
                    })
                    .child("Glass Action"),
            )
        }
    }

    fn test_look() -> Look {
        use ardia_state::BrowserState;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        Look::new(&state, "missing", gpui::WindowAppearance::Dark)
    }

    #[gpui::test]
    fn stateful_glass_row_emits_zero_primitives_at_rest_and_paints_active_state_only(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::primitives::glass::control_glass_tint;
        use crate::tests::support::MacGlass;

        let look = test_look();
        let tint = GlassLook::of_look(&look).tint;
        let expected_lit = rgba(control_glass_tint(&look.theme, GlassState::Lit, tint));
        let expected_pressed = rgba(control_glass_tint(&look.theme, GlassState::Pressed, tint));
        let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
        let (window, vcx) = cx.add_window_view({
            let clicks = std::rc::Rc::clone(&clicks);
            move |_, _| ControlHarness {
                look,
                states: GlassStates::ROW,
                backing: GlassBacking::Native,
                clicks,
            }
        });
        let _ = window;
        vcx.composite_mac_glass(true);
        vcx.update(|window, cx| {
            window.activate_a11y_for_tests();
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert!(scene.liquid_glass_regions.is_empty());
            assert!(scene.shadows.is_empty());
            assert!(scene.paths.is_empty());
        });

        let center = point(gpui::px(100.), gpui::px(58.));
        vcx.simulate_mouse_move(center, None, gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert_eq!(scene.liquid_glass_regions.len(), 1);
            assert_eq!(scene.liquid_glass_regions[0].tint, Some(expected_lit));
            assert_eq!(scene.shadows.len(), GLASS_SHADOW_LAYERS.len());
        });

        vcx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert_eq!(scene.liquid_glass_regions.len(), 1);
            assert_eq!(scene.liquid_glass_regions[0].tint, Some(expected_pressed));
            assert_eq!(scene.shadows.len(), GLASS_SHADOW_LAYERS.len());
        });

        vcx.simulate_mouse_up(center, gpui::MouseButton::Left, gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(clicks.get(), 1);
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert_eq!(scene.liquid_glass_regions.len(), 1);
            assert_eq!(scene.liquid_glass_regions[0].tint, Some(expected_lit));
        });

        vcx.simulate_mouse_move(
            point(gpui::px(400.), gpui::px(400.)),
            None,
            gpui::Modifiers::none(),
        );
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert!(scene.liquid_glass_regions.is_empty());
            assert!(scene.shadows.is_empty());
            let tree = window.a11y_tree_for_tests().expect("a11y tree active");
            let button = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.role() == gpui::accesskit::Role::Button
                        && node.label() == Some("Glass Action")
                })
                .map(|(id, _)| *id)
                .expect("a11y button present");
            window.perform_a11y_action_for_tests(button, gpui::accesskit::Action::Click, cx);
        });
        vcx.run_until_parked();
        assert_eq!(clicks.get(), 2);
    }

    #[gpui::test]
    fn stateful_glass_tile_and_surface_backing_mount_only_one_layer(cx: &mut gpui::TestAppContext) {
        use crate::primitives::glass::control_glass_tint;
        use crate::tests::support::MacGlass;

        let look = test_look();
        let tint = GlassLook::of_look(&look).tint;
        let expected_rest = rgba(control_glass_tint(&look.theme, GlassState::Rest, tint));
        let expected_lit = rgba(control_glass_tint(&look.theme, GlassState::Lit, tint));
        let expected_pressed = rgba(control_glass_tint(&look.theme, GlassState::Pressed, tint));

        let (_, vcx) = cx.add_window_view({
            let look = look.clone();
            move |_, _| ControlHarness {
                look,
                states: GlassStates::TILE,
                backing: GlassBacking::Native,
                clicks: std::rc::Rc::new(std::cell::Cell::new(0)),
            }
        });
        vcx.composite_mac_glass(true);
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert_eq!(scene.liquid_glass_regions.len(), 1);
            assert_eq!(scene.liquid_glass_regions[0].tint, Some(expected_rest));
            assert_eq!(scene.shadows.len(), GLASS_SHADOW_LAYERS.len());
        });

        let center = point(gpui::px(100.), gpui::px(58.));
        vcx.simulate_mouse_move(center, None, gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert_eq!(scene.liquid_glass_regions.len(), 1);
            assert_eq!(scene.liquid_glass_regions[0].tint, Some(expected_lit));
            assert_eq!(scene.shadows.len(), GLASS_SHADOW_LAYERS.len());
        });

        vcx.simulate_mouse_down(center, gpui::MouseButton::Left, gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert_eq!(scene.liquid_glass_regions.len(), 1);
            assert_eq!(scene.liquid_glass_regions[0].tint, Some(expected_pressed));
            assert_eq!(scene.shadows.len(), GLASS_SHADOW_LAYERS.len());
        });

        let (_, surface_vcx) = cx.add_window_view(move |_, _| ControlHarness {
            look,
            states: GlassStates::ROW,
            backing: GlassBacking::Surface,
            clicks: std::rc::Rc::new(std::cell::Cell::new(0)),
        });
        surface_vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert!(scene.paths.is_empty());
            assert!(scene.shadows.is_empty());
        });
        surface_vcx.simulate_mouse_move(center, None, gpui::Modifiers::none());
        surface_vcx.run_until_parked();
        surface_vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert_eq!(scene.paths.len(), 2);
            assert_eq!(scene.shadows.len(), 2);
        });
    }
}
