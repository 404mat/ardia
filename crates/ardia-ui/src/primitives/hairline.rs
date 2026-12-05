use gpui::{
    AnyElement, BorderStyle, Bounds, ContentMask, Hsla, IntoElement, Pixels, Rgba, Styled, Window,
    canvas, fill, linear_color_stop, linear_gradient, point, px, quad, size, transparent_black,
};

pub const MAX_HAIRLINE_BANDS: usize = 256;
const MAX_CAP_ARC_BANDS: usize = 2;

pub fn gradient_hairline(top: Hsla, bottom: Hsla, width: Pixels, radius: Pixels) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            paint_gradient_hairline(bounds, top, bottom, width, radius, window);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

fn snap_device(value: f32, scale: f32) -> f32 {
    (value * scale).round() / scale
}

fn color_delta(top: Hsla, bottom: Hsla) -> f32 {
    let a = Rgba::from(top);
    let b = Rgba::from(bottom);
    (a.r - b.r)
        .abs()
        .max((a.g - b.g).abs())
        .max((a.b - b.b).abs())
        .max((a.a - b.a).abs())
}

fn arc_band_count(arc_height: f32, total_height: f32, delta: f32, scale: f32) -> usize {
    if !(arc_height > 0.0 && total_height > 0.0 && scale > 0.0) {
        return 0;
    }
    let max_px = (arc_height * scale).ceil().max(1.0) as usize;
    let span_delta = delta * (arc_height / total_height);
    ((span_delta * 10.0).ceil() as usize).clamp(1, MAX_CAP_ARC_BANDS.min(max_px))
}

#[derive(Clone, Copy)]
struct HairlineSpec {
    bounds: Bounds<Pixels>,
    radius: Pixels,
    width: Pixels,
    top: Hsla,
    bottom: Hsla,
    scale: f32,
}

impl HairlineSpec {
    fn paint_masked_band(self, window: &mut Window, y0: f32, y1: f32, color: Hsla) {
        if y1 <= y0 {
            return;
        }
        let mask = Bounds::new(
            point(px(f32::from(self.bounds.origin.x) - 1.0), px(y0)),
            size(px(f32::from(self.bounds.size.width) + 2.0), px(y1 - y0)),
        );
        window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
            window.paint_quad(quad(
                self.bounds,
                self.radius,
                transparent_black(),
                self.width,
                color,
                BorderStyle::Solid,
            ));
        });
    }

    fn paint_arc_bands(self, window: &mut Window, start: f32, end: f32) {
        let height = f32::from(self.bounds.size.height);
        let y = f32::from(self.bounds.origin.y);
        let bands = arc_band_count(
            end - start,
            height,
            color_delta(self.top, self.bottom),
            self.scale,
        );
        if bands == 0 {
            return;
        }
        let step = (end - start) / bands as f32;
        let mut prev = start;
        for i in 0..bands {
            let next = if i + 1 == bands {
                end
            } else {
                snap_device(start + (i + 1) as f32 * step, self.scale).clamp(prev, end)
            };
            if next > prev {
                let t = ((prev + next) * 0.5 - y) / height;
                self.paint_masked_band(window, prev, next, mix(self.top, self.bottom, t));
                prev = next;
            }
        }
    }

    fn paint_vertical_sides(self, window: &mut Window, stroke: f32, y0: f32, y1: f32) {
        if y1 <= y0 {
            return;
        }
        let x = f32::from(self.bounds.origin.x);
        let w = f32::from(self.bounds.size.width);
        let y = f32::from(self.bounds.origin.y);
        let h = f32::from(self.bounds.size.height);
        let side_h = y1 - y0;
        let c0 = mix(self.top, self.bottom, (y0 - y) / h);
        let c1 = mix(self.top, self.bottom, (y1 - y) / h);
        let gradient = linear_gradient(180., linear_color_stop(c0, 0.), linear_color_stop(c1, 1.));
        if w <= stroke * 2.0 {
            window.paint_quad(fill(
                Bounds::new(point(px(x), px(y0)), size(px(w), px(side_h))),
                gradient,
            ));
        } else {
            window.paint_quad(fill(
                Bounds::new(point(px(x), px(y0)), size(px(stroke), px(side_h))),
                gradient,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(px(x + w - stroke), px(y0)),
                    size(px(stroke), px(side_h)),
                ),
                gradient,
            ));
        }
    }
}

fn paint_gradient_hairline(
    bounds: Bounds<Pixels>,
    top: Hsla,
    bottom: Hsla,
    width: Pixels,
    radius: Pixels,
    window: &mut Window,
) {
    let x = f32::from(bounds.origin.x);
    let y = f32::from(bounds.origin.y);
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let stroke = f32::from(width);
    let scale = window.scale_factor();
    if !(x.is_finite()
        && y.is_finite()
        && w.is_finite()
        && h.is_finite()
        && stroke.is_finite()
        && scale.is_finite()
        && w > 0.0
        && h > 0.0
        && stroke > 0.0
        && scale > 0.0)
    {
        return;
    }
    let radius_f = if f32::from(radius).is_finite() {
        f32::from(radius).clamp(0.0, (w * 0.5).min(h * 0.5))
    } else {
        0.0
    };
    let radius = px(radius_f);
    if top == bottom {
        window.paint_quad(quad(
            bounds,
            radius,
            transparent_black(),
            width,
            top,
            BorderStyle::Solid,
        ));
        return;
    }
    if stroke >= h || stroke >= w {
        let background = linear_gradient(
            180.,
            linear_color_stop(top, 0.),
            linear_color_stop(bottom, 1.),
        );
        window.paint_quad(fill(bounds, background).corner_radii(radius));
        return;
    }
    let spec = HairlineSpec {
        bounds,
        radius,
        width,
        top,
        bottom,
        scale,
    };
    let device_px = 1.0 / scale;
    let y_top = snap_device(y, scale);
    let y_bot = snap_device(y + h, scale);
    if y_bot <= y_top {
        return;
    }
    let stroke_snapped = snap_device(stroke, scale).max(device_px);
    let y_top_bar = (y_top + stroke_snapped).min(y_bot);
    let y_bot_bar = (y_bot - stroke_snapped).max(y_top_bar);
    if radius_f <= 0.0 {
        let top_color = mix(top, bottom, ((y_top + y_top_bar) * 0.5 - y) / h);
        let bot_color = mix(top, bottom, ((y_bot_bar + y_bot) * 0.5 - y) / h);
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(y_top)), size(px(w), px(y_top_bar - y_top))),
            top_color,
        ));
        if y_bot > y_bot_bar {
            window.paint_quad(fill(
                Bounds::new(
                    point(px(x), px(y_bot_bar)),
                    size(px(w), px(y_bot - y_bot_bar)),
                ),
                bot_color,
            ));
        }
        spec.paint_vertical_sides(window, stroke_snapped, y_top_bar, y_bot_bar);
        return;
    }
    let y_top_cap = snap_device(y + radius_f, scale).clamp(y_top_bar, y_bot_bar);
    let y_bot_cap = snap_device(y + h - radius_f, scale).clamp(y_top_cap, y_bot_bar);
    let top_color = mix(top, bottom, ((y_top + y_top_bar) * 0.5 - y) / h);
    spec.paint_masked_band(window, y_top, y_top_bar, top_color);
    spec.paint_arc_bands(window, y_top_bar, y_top_cap);
    spec.paint_vertical_sides(window, stroke_snapped, y_top_cap, y_bot_cap);
    spec.paint_arc_bands(window, y_bot_cap, y_bot_bar);
    let bot_color = mix(top, bottom, ((y_bot_bar + y_bot) * 0.5 - y) / h);
    spec.paint_masked_band(window, y_bot_bar, y_bot, bot_color);
}

pub fn hairline_bands(height: f32, scale_factor: f32) -> usize {
    if !(height.is_finite() && scale_factor.is_finite() && height > 0.0 && scale_factor > 0.0) {
        return 0;
    }
    ((height * scale_factor).ceil() as usize).clamp(1, MAX_HAIRLINE_BANDS)
}

pub fn mix(top: Hsla, bottom: Hsla, t: f32) -> Hsla {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let a = Rgba::from(top);
    let b = Rgba::from(bottom);
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    Hsla::from(Rgba {
        r: lerp(a.r, b.r),
        g: lerp(a.g, b.g),
        b: lerp(a.b, b.b),
        a: lerp(a.a, b.a),
    })
}

pub fn hairline_strips(
    bounds: Bounds<Pixels>,
    top: Hsla,
    bottom: Hsla,
    bands: usize,
) -> Vec<(Bounds<Pixels>, Hsla)> {
    let left = f32::from(bounds.origin.x) - 1.0;
    let width = f32::from(bounds.size.width) + 2.0;
    let y = f32::from(bounds.origin.y);
    let height = f32::from(bounds.size.height);
    if bands == 0 || height.is_nan() || height <= 0.0 {
        return Vec::new();
    }
    let step = height / bands as f32;
    (0..bands)
        .map(|i| {
            let y0 = y + i as f32 * step;
            let t = (i as f32 + 0.5) / bands as f32;
            (
                Bounds::new(point(px(left), px(y0)), size(px(width), px(step))),
                mix(top, bottom, t),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hairline_runs_from_its_top_colour_to_its_bottom_colour_down_the_row() {
        let white = Hsla::from(Rgba {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.98,
        });
        let black = Hsla::from(Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.06,
        });
        let bounds = Bounds::new(point(px(9.0), px(100.0)), size(px(200.0), px(34.0)));
        let strips = hairline_strips(bounds, white, black, hairline_bands(34.0, 2.0));
        assert_eq!(strips.len(), 68);
        let first = Rgba::from(strips[0].1);
        let last = Rgba::from(strips[67].1);
        assert!(first.r > 0.99 && (first.a - 0.973).abs() < 0.01);
        assert!(last.r < 0.01 && (last.a - 0.067).abs() < 0.01);
        let covered: f32 = strips.iter().map(|(b, _)| f32::from(b.size.height)).sum();
        assert!((covered - 34.0).abs() < 0.001);
        assert!(f32::from(strips[0].0.origin.x) < 9.0);
    }

    #[test]
    fn a_broken_size_draws_nothing() {
        assert_eq!(hairline_bands(f32::NAN, 2.0), 0);
        assert_eq!(hairline_bands(34.0, 0.0), 0);
        assert_eq!(hairline_bands(5000.0, 2.0), MAX_HAIRLINE_BANDS);
        let empty = Bounds::new(point(px(0.0), px(0.0)), size(px(10.0), px(0.0)));
        assert!(hairline_strips(empty, Hsla::white(), Hsla::black(), 4).is_empty());
    }

    struct HairlineBox {
        width: f32,
        height: f32,
        stroke: f32,
        radius: f32,
        top: Hsla,
        bottom: Hsla,
    }

    impl gpui::Render for HairlineBox {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            gpui::ParentElement::child(
                gpui::div().relative().w(px(self.width)).h(px(self.height)),
                gradient_hairline(self.top, self.bottom, px(self.stroke), px(self.radius)),
            )
        }
    }

    #[gpui::test]
    fn gradient_hairline_slashes_quad_and_mask_counts_without_emitting_paths(
        cx: &mut gpui::TestAppContext,
    ) {
        let top = Hsla::from(Rgba {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.98,
        });
        let bottom = Hsla::from(Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.06,
        });
        for (height, radius, max_quads, expected_legacy_bands) in [
            (34.0, 8.0, 26usize, 68usize),
            (400.0, 8.0, 18usize, MAX_HAIRLINE_BANDS),
            (34.0, 0.0, 4usize, 68usize),
        ] {
            assert_eq!(hairline_bands(height, 2.0), expected_legacy_bands);
            let (_, vcx) = cx.add_window_view(move |_, _| HairlineBox {
                width: 200.0,
                height,
                stroke: 0.5,
                radius,
                top,
                bottom,
            });
            vcx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let scene = window.rendered_scene();
                assert!(scene.paths.is_empty());
                assert!(!scene.quads.is_empty());
                assert!(
                    scene.quads.len() <= max_quads,
                    "height={height} radius={radius}: got {} quads (max {max_quads})",
                    scene.quads.len()
                );
            });
        }

        let (_, solid_vcx) = cx.add_window_view(move |_, _| HairlineBox {
            width: 200.0,
            height: 34.0,
            stroke: 0.5,
            radius: 8.0,
            top,
            bottom: top,
        });
        solid_vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert!(scene.paths.is_empty());
            assert!((1..=4).contains(&scene.quads.len()));
        });

        let (_, zero_vcx) = cx.add_window_view(move |_, _| HairlineBox {
            width: 200.0,
            height: 0.0,
            stroke: 0.5,
            radius: 8.0,
            top,
            bottom,
        });
        zero_vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert!(scene.paths.is_empty());
            assert!(scene.quads.is_empty());
        });

        let (_, thick_vcx) = cx.add_window_view(move |_, _| HairlineBox {
            width: 20.0,
            height: 2.0,
            stroke: 4.0,
            radius: 1.0,
            top,
            bottom,
        });
        thick_vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scene = window.rendered_scene();
            assert!(scene.paths.is_empty());
            assert!(!scene.quads.is_empty() && scene.quads.len() <= 5);
        });
    }
}
