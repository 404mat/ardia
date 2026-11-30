use gpui::{
    App, Bounds, ContentMask, Corners, Element, ElementId, FadeEdge, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, Pixels, Style, Window, fill, linear_color_stop, linear_gradient,
    point, size,
};
use smallvec::SmallVec;

use crate::primitives::edge_fade::ramp_mask;
use crate::scale::px;

pub type GradientStop = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub from: f32,
    pub to: f32,
    pub from_alpha: f32,
    pub to_alpha: f32,
}

pub fn segments(stops: &[GradientStop]) -> SmallVec<[Segment; 6]> {
    let mut sorted: SmallVec<[GradientStop; 6]> = stops
        .iter()
        .filter(|(at, alpha)| at.is_finite() && alpha.is_finite())
        .map(|(at, alpha)| (at.clamp(0.0, 1.0), alpha.clamp(0.0, 1.0)))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (Some(first), Some(last)) = (sorted.first().copied(), sorted.last().copied()) else {
        return smallvec::smallvec![Segment {
            from: 0.0,
            to: 1.0,
            from_alpha: 1.0,
            to_alpha: 1.0,
        }];
    };
    let mut out = SmallVec::new();
    let mut push = |from: f32, to: f32, from_alpha: f32, to_alpha: f32| {
        if to > from {
            out.push(Segment {
                from,
                to,
                from_alpha,
                to_alpha,
            });
        }
    };
    push(0.0, first.0, first.1, first.1);
    for pair in sorted.windows(2) {
        push(pair[0].0, pair[1].0, pair[0].1, pair[1].1);
    }
    push(last.0, 1.0, last.1, last.1);
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundedClip {
    pub left: f32,
    pub width: f32,
    pub radius: f32,
}

impl RoundedClip {
    pub fn corner(&self, height: f32) -> f32 {
        self.radius
            .max(0.0)
            .min(self.width.max(0.0) / 2.0)
            .min(height.max(0.0) / 2.0)
    }
}

const EDGE_NUDGE: f32 = 1e-3;

pub fn device_edge(edge: Pixels, device: f32, nudge: f32) -> Pixels {
    if device <= 0.0 || !device.is_finite() {
        return edge;
    }
    gpui::px(((f32::from(edge) * device).round() + nudge) / device)
}

pub struct GradientFill {
    color: Hsla,
    stops: SmallVec<[Segment; 6]>,
    fade: SmallVec<[Segment; 6]>,
    clip: Option<RoundedClip>,
}

pub fn gradient_fill(color: impl Into<Hsla>, stops: &[GradientStop]) -> GradientFill {
    GradientFill {
        color: color.into(),
        stops: segments(stops),
        fade: segments(&[]),
        clip: None,
    }
}

impl GradientFill {
    pub fn fade(mut self, fade: &[GradientStop]) -> Self {
        self.fade = segments(fade);
        self
    }

    pub fn rounded_within(mut self, left: f32, width: f32, radius: f32) -> Self {
        self.clip = Some(RoundedClip {
            left,
            width,
            radius,
        });
        self
    }
}

impl Element for GradientFill {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            position: gpui::Position::Absolute,
            inset: gpui::Edges {
                top: px(0.).into(),
                right: px(0.).into(),
                bottom: px(0.).into(),
                left: px(0.).into(),
            },
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let scale = crate::scale::current();
        let device = window.scale_factor();
        let clip = self.clip.map(|clip| RoundedClip {
            left: clip.left * scale,
            width: clip.width * scale,
            radius: clip.radius * scale,
        });
        let field = clip.map(|clip| {
            Bounds::new(
                point(bounds.origin.x + gpui::px(clip.left), bounds.origin.y),
                size(gpui::px(clip.width.max(0.0)), bounds.size.height),
            )
        });
        for column in &self.fade {
            let peak = column.from_alpha.max(column.to_alpha);
            if peak <= 0.0 {
                continue;
            }
            let mut from = column.from * width;
            let mut to = column.to * width;
            if let Some(clip) = clip {
                from = from.max(clip.left);
                to = to.min(clip.left + clip.width);
            }
            if to <= from {
                continue;
            }
            let left = device_edge(bounds.origin.x + gpui::px(from), device, EDGE_NUDGE);
            let right = device_edge(bounds.origin.x + gpui::px(to), device, -EDGE_NUDGE);
            let column_left = bounds.origin.x + gpui::px(column.from * width);
            let column_right = bounds.origin.x + gpui::px(column.to * width);
            let ramp = Bounds::new(
                point(column_left, bounds.origin.y),
                size(column_right - column_left, bounds.size.height),
            );
            let low = column.from_alpha.min(column.to_alpha) / peak;
            let edge = if column.to_alpha < column.from_alpha {
                FadeEdge::Trailing
            } else {
                FadeEdge::Leading
            };
            let mask = ramp_mask(ramp, edge, f32::from(ramp.size.width), low);
            let (base, corner) = match (clip, field) {
                (Some(clip), Some(field)) => (field, clip.corner(height)),
                _ => (bounds, 0.0),
            };
            let color = self.color;
            let rows = self.stops.clone();
            let paint_rows = |window: &mut Window| {
                for row in &rows {
                    let ink = |alpha: f32| color.opacity(alpha * peak);
                    let top = device_edge(
                        bounds.origin.y + gpui::px(row.from * height),
                        device,
                        EDGE_NUDGE,
                    );
                    let bottom = device_edge(
                        bounds.origin.y + gpui::px(row.to * height),
                        device,
                        -EDGE_NUDGE,
                    );
                    let cell = Bounds::new(point(left, top), size(right - left, bottom - top));
                    window.with_content_mask(Some(ContentMask { bounds: cell }), |window| {
                        window.paint_quad(
                            fill(
                                base,
                                linear_gradient(
                                    180.,
                                    linear_color_stop(ink(row.from_alpha), row.from),
                                    linear_color_stop(ink(row.to_alpha), row.to),
                                ),
                            )
                            .corner_radii(Corners::all(gpui::px(corner))),
                        );
                    });
                }
            };
            match mask {
                Some(mask) => window.with_fade_mask(mask, paint_rows),
                None => paint_rows(window),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_extend_their_end_colours_to_the_edges() {
        let parts = segments(&[(0.25, 0.0), (0.75, 1.0)]);
        assert_eq!(parts.len(), 3);
        assert_eq!(
            parts[0],
            Segment {
                from: 0.0,
                to: 0.25,
                from_alpha: 0.0,
                to_alpha: 0.0
            }
        );
        assert_eq!(
            parts[1],
            Segment {
                from: 0.25,
                to: 0.75,
                from_alpha: 0.0,
                to_alpha: 1.0
            }
        );
        assert_eq!(
            parts[2],
            Segment {
                from: 0.75,
                to: 1.0,
                from_alpha: 1.0,
                to_alpha: 1.0
            }
        );
    }

    #[test]
    fn neighbouring_cells_meet_on_one_device_pixel_edge() {
        for device in [1.0_f32, 2.0, 3.0] {
            for raw in [10.3_f32, 10.5, 33.333, 7.0] {
                let edge = gpui::px(raw);
                let below = f32::from(device_edge(edge, device, -EDGE_NUDGE)) * device;
                let above = f32::from(device_edge(edge, device, EDGE_NUDGE)) * device;
                assert_eq!(below.ceil(), above.floor());
            }
        }
        assert_eq!(device_edge(gpui::px(4.2), 0.0, EDGE_NUDGE), gpui::px(4.2));
    }

    #[test]
    fn a_rounded_clip_never_rounds_past_half_the_field() {
        let clip = RoundedClip {
            left: 40.0,
            width: 200.0,
            radius: 10.0,
        };
        assert_eq!(clip.corner(30.0), 10.0);
        assert_eq!(clip.corner(12.0), 6.0);
        assert_eq!(RoundedClip { width: 8.0, ..clip }.corner(30.0), 4.0);
        assert_eq!(
            RoundedClip {
                radius: -3.0,
                ..clip
            }
            .corner(30.0),
            0.0
        );
    }

    #[test]
    fn no_stops_paint_solid_and_bad_stops_are_ignored() {
        let solid = segments(&[]);
        assert_eq!(solid.len(), 1);
        assert_eq!(solid[0].from_alpha, 1.0);
        let parts = segments(&[(1.0, 0.5), (f32::NAN, 1.0), (0.0, 2.0)]);
        assert_eq!(parts.len(), 1);
        assert_eq!(
            parts[0],
            Segment {
                from: 0.0,
                to: 1.0,
                from_alpha: 1.0,
                to_alpha: 0.5
            }
        );
    }
}
