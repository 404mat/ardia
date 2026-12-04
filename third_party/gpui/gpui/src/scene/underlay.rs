use super::group::GroupNative;
use super::{
    DrawOrder, LiquidGlassRegion, PaintOperation, PaintedPath, Primitive, Quad, Scene, Shadow,
    SpriteAnimationId, VisualEffectRegion,
};
use crate::{BackgroundTag, Bounds, Corners, Point, Rgba, ScaledPixels, point};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Layer {
    Paint { covers: bool },
    Native { alpha: f32, covers: bool },
}

impl Scene {
    #[allow(missing_docs)]
    pub fn native_underlay(
        &self,
        below: Option<DrawOrder>,
        visible: Bounds<ScaledPixels>,
    ) -> Option<f32> {
        if visible.is_empty() || self.natives_beneath(below, visible).is_empty() {
            return Some(0.);
        }
        fold_underlay(
            Some(0.),
            self.underlay_steps(below, visible)
                .into_iter()
                .map(|(_, layer)| layer),
        )
    }

    #[allow(missing_docs)]
    pub fn native_underlay_over(
        &self,
        window_base: f32,
        below: Option<DrawOrder>,
        visible: Bounds<ScaledPixels>,
    ) -> Option<f32> {
        if visible.is_empty() {
            return Some(0.);
        }
        let window_base = if window_base.is_finite() {
            window_base.clamp(0., 1.)
        } else {
            0.
        };
        if window_base <= 0. {
            return self.native_underlay(below, visible);
        }
        fold_underlay(
            Some(window_base),
            self.underlay_steps(below, visible)
                .into_iter()
                .map(|(_, layer)| layer),
        )
    }

    /// The solid colour of the paint beneath a region drawn at `below`, and
    /// the bounds of the opaque quad it starts from, when an opaque quad
    /// covers the whole region and no native view is shown above that quad.
    /// Solid fills over the quad that cover the region are blended in. A quad
    /// painted as pieces, each clipped to part of it, counts once.
    pub fn paint_beneath(
        &self,
        below: DrawOrder,
        visible: Bounds<ScaledPixels>,
    ) -> Option<(Rgba, Bounds<ScaledPixels>)> {
        if visible.is_empty() {
            return None;
        }
        let mut fills: Vec<Fill> = Vec::new();
        for quad in self.quads.iter().filter(|quad| {
            quad.order <= below
                && !is_invisible(quad)
                && clipped(quad.bounds, quad.content_mask.bounds).intersects(&visible)
        }) {
            match fills.iter_mut().find(|fill| {
                fill.order == quad.order
                    && fill.quad.bounds == quad.bounds
                    && fill.quad.background == quad.background
            }) {
                Some(fill) => {
                    fill.masks.push(quad.content_mask.bounds);
                    fill.radii = widest(fill.radii, quad.corner_radii);
                }
                None => fills.push(Fill {
                    order: quad.order,
                    quad,
                    radii: quad.corner_radii,
                    masks: vec![quad.content_mask.bounds],
                }),
            }
        }
        fills.retain(|fill| {
            rounded_contains(fill.quad.bounds, fill.radii, visible)
                && covered_by(visible, &fill.masks)
        });
        fills.sort_by_key(|fill| fill.order);
        let base = fills.iter().rposition(|fill| {
            fill.quad.background.tag == BackgroundTag::Solid && fill.quad.background.solid.a >= 1.
        })?;
        let Fill {
            order: start_order,
            quad: start,
            masks,
            ..
        } = &fills[base];
        let shown_over = self
            .natives_beneath(Some(below), visible)
            .iter()
            .any(|(order, _)| order >= start_order);
        if shown_over {
            return None;
        }
        let mut color = Rgba::from(start.background.as_solid()?);
        for fill in &fills[base + 1..] {
            color = color.blend(Rgba::from(fill.quad.background.as_solid()?));
        }
        color.a = 1.;
        let shown = masks
            .iter()
            .fold(None::<Bounds<ScaledPixels>>, |union, mask| {
                Some(union.map_or(*mask, |union| union.union(mask)))
            })
            .map_or(start.bounds, |union| clipped(start.bounds, union));
        Some((color, shown))
    }

    pub(super) fn underlay_steps(
        &self,
        below: Option<DrawOrder>,
        visible: Bounds<ScaledPixels>,
    ) -> Vec<(DrawOrder, Layer)> {
        let mut layers = self.natives_beneath(below, visible);
        let paints_beneath = |order: DrawOrder| below.is_none_or(|below| order <= below);
        let mut paint = |order: DrawOrder, bounds: Bounds<ScaledPixels>, covers: bool| {
            if paints_beneath(order) && bounds.intersects(&visible) {
                layers.push((order, Layer::Paint { covers }));
            }
        };
        for quad in &self.quads {
            if !is_invisible(quad) {
                paint(
                    quad.order,
                    clipped(quad.bounds, quad.content_mask.bounds),
                    covers(quad, visible),
                );
            }
        }
        for shadow in self
            .shadows
            .iter()
            .filter(|shadow| !paints_only_a_tail(shadow))
        {
            paint(
                shadow.order,
                clipped(shadow.bounds, shadow.content_mask.bounds),
                false,
            );
        }
        for path in &self.paths {
            paint(
                path.order,
                clipped(path.bounds, path.paint.content_mask.bounds),
                false,
            );
        }
        for underline in &self.underlines {
            paint(
                underline.order,
                clipped(underline.bounds, underline.content_mask.bounds),
                false,
            );
        }
        for sprite in &self.monochrome_sprites {
            let bounds = sprite.transformation.transform_bounds(sprite.bounds);
            paint(
                sprite.order,
                clipped(bounds, sprite.content_mask.bounds),
                false,
            );
        }
        for sprite in &self.subpixel_sprites {
            let bounds = sprite.transformation.transform_bounds(sprite.bounds);
            paint(
                sprite.order,
                clipped(bounds, sprite.content_mask.bounds),
                false,
            );
        }
        for sprite in &self.polychrome_sprites {
            paint(
                sprite.order,
                clipped(sprite.bounds, sprite.content_mask.bounds),
                false,
            );
        }
        for surface in &self.surfaces {
            paint(
                surface.order,
                clipped(surface.bounds, surface.content_mask.bounds),
                false,
            );
        }
        for group in self.groups.iter().filter(|group| group.alpha > 0.) {
            if group.content.borrow().paints_within(visible) {
                paint(group.order, group.bounds, false);
            }
        }
        layers.sort_by_key(|(order, layer)| (*order, matches!(layer, Layer::Native { .. })));
        layers
    }

    pub(super) fn queued_underlay_steps(&self, visible: Bounds<ScaledPixels>) -> Vec<Layer> {
        let mut steps = Vec::new();
        let beneath_open = self.layer_stack.last().map_or(0, |open| open + 1);
        let ranges = self
            .layers
            .iter()
            .take(beneath_open)
            .flat_map(|layer| layer.primitives.iter().cloned().flatten());
        for index in ranges {
            match &self.paint_operations[index] {
                PaintOperation::Primitive(Primitive::Quad(quad)) => {
                    if !is_invisible(quad)
                        && clipped(quad.bounds, quad.content_mask.bounds).intersects(&visible)
                    {
                        steps.push(Layer::Paint {
                            covers: covers(quad, visible),
                        });
                    }
                }
                PaintOperation::Primitive(Primitive::NativeView(view)) => {
                    let shown = clipped(view.bounds, view.content_mask.bounds);
                    if unit(view.opacity) > 0. && shown.intersects(&visible) {
                        steps.push(Layer::Native {
                            alpha: unit(view.opacity),
                            covers: encloses(shown, visible),
                        });
                    }
                }
                PaintOperation::Primitive(Primitive::Group(group)) => {
                    if group.alpha > 0. {
                        steps.extend(group_native_steps(&group.natives, visible));
                        if group.content.borrow().paints_within(visible) {
                            steps.push(Layer::Paint { covers: false });
                        }
                    }
                }
                PaintOperation::Primitive(Primitive::Shadow(shadow))
                    if paints_only_a_tail(shadow) => {}
                PaintOperation::Primitive(primitive) => {
                    if primitive.clipped_bounds().intersects(&visible) {
                        steps.push(Layer::Paint { covers: false });
                    }
                }
                PaintOperation::LiquidGlass(region) => {
                    if unit(region.alpha) > 0. && region.visible_bounds().intersects(&visible) {
                        steps.push(Layer::Native {
                            alpha: unit(region.alpha),
                            covers: region.shape_encloses(visible),
                        });
                    }
                }
                PaintOperation::VisualEffect(region) => {
                    if unit(region.alpha) > 0. && region.visible_bounds().intersects(&visible) {
                        steps.push(Layer::Native {
                            alpha: unit(region.alpha),
                            covers: region.shape_encloses(visible),
                        });
                    }
                }
                PaintOperation::StartLayer
                | PaintOperation::EndLayer
                | PaintOperation::StartGroup(_)
                | PaintOperation::EndGroup => {}
            }
        }
        steps
    }
}

impl Scene {
    pub(super) fn paints_within(&self, visible: Bounds<ScaledPixels>) -> bool {
        let shows = |bounds: Bounds<ScaledPixels>, mask: Bounds<ScaledPixels>| {
            clipped(bounds, mask).intersects(&visible)
        };
        self.quads
            .iter()
            .any(|quad| !is_invisible(quad) && shows(quad.bounds, quad.content_mask.bounds))
            || self
                .shadows
                .iter()
                .any(|shadow| shows(shadow.bounds, shadow.content_mask.bounds))
            || self
                .paths
                .iter()
                .any(|path| shows(path.bounds, path.paint.content_mask.bounds))
            || self
                .underlines
                .iter()
                .any(|underline| shows(underline.bounds, underline.content_mask.bounds))
            || self.monochrome_sprites.iter().any(|sprite| {
                let drawn = if sprite.animation == super::SpriteAnimationId::NONE {
                    sprite.transformation.transform_bounds(sprite.bounds)
                } else {
                    sprite.content_mask.bounds
                };
                shows(drawn, sprite.content_mask.bounds)
            })
            || self.subpixel_sprites.iter().any(|sprite| {
                shows(
                    sprite.transformation.transform_bounds(sprite.bounds),
                    sprite.content_mask.bounds,
                )
            })
            || self
                .polychrome_sprites
                .iter()
                .any(|sprite| shows(sprite.bounds, sprite.content_mask.bounds))
            || self
                .surfaces
                .iter()
                .any(|surface| shows(surface.bounds, surface.content_mask.bounds))
            || self
                .groups
                .iter()
                .any(|group| group.alpha > 0. && group.content.borrow().paints_within(visible))
    }
}

fn group_native_steps(natives: &[GroupNative], visible: Bounds<ScaledPixels>) -> Vec<Layer> {
    natives
        .iter()
        .filter_map(|native| {
            let (alpha, shown, covers) = match native {
                GroupNative::Glass(region) => (
                    region.alpha,
                    region.visible_bounds(),
                    region.shape_encloses(visible),
                ),
                GroupNative::Effect(region) => (
                    region.alpha,
                    region.visible_bounds(),
                    region.shape_encloses(visible),
                ),
                GroupNative::View(view) => {
                    let shown = clipped(view.bounds, view.content_mask.bounds);
                    (view.opacity, shown, encloses(shown, visible))
                }
            };
            (unit(alpha) > 0. && shown.intersects(&visible)).then_some(Layer::Native {
                alpha: unit(alpha),
                covers,
            })
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub(super) struct GlassShape {
    visible: Bounds<ScaledPixels>,
    outline: GlassOutline,
}

#[derive(Clone, Copy, Debug)]
enum GlassOutline {
    Rounded {
        bounds: Bounds<ScaledPixels>,
        radius: ScaledPixels,
    },
    Triangle([Point<f32>; 3]),
}

impl GlassShape {
    pub(super) fn of(region: &LiquidGlassRegion) -> Self {
        let bounds = region.bounds;
        let outline = match region.triangle {
            Some(corners) => GlassOutline::Triangle(corners.map(|[u, v]| {
                point(
                    bounds.origin.x.0 + bounds.size.width.0 * u,
                    bounds.origin.y.0 + bounds.size.height.0 * v,
                )
            })),
            None => GlassOutline::Rounded {
                bounds,
                radius: region.corner_radius,
            },
        };
        Self {
            visible: region.visible_bounds(),
            outline,
        }
    }

    fn boxed(&self) -> Bounds<ScaledPixels> {
        let outline = match self.outline {
            GlassOutline::Rounded { bounds, .. } => bounds,
            GlassOutline::Triangle(points) => {
                let xs = points.map(|p| p.x);
                let ys = points.map(|p| p.y);
                let min = |values: [f32; 3]| values.into_iter().fold(f32::INFINITY, f32::min);
                let max = |values: [f32; 3]| values.into_iter().fold(f32::NEG_INFINITY, f32::max);
                Bounds::from_corners(
                    point(ScaledPixels(min(xs)), ScaledPixels(min(ys))),
                    point(ScaledPixels(max(xs)), ScaledPixels(max(ys))),
                )
            }
        };
        outline.intersect(&self.visible)
    }

    fn touches(&self, area: Bounds<ScaledPixels>) -> bool {
        let area = area.intersect(&self.visible);
        if area.is_empty() {
            return false;
        }
        match self.outline {
            GlassOutline::Rounded { bounds, radius } => {
                rounded_touches(bounds, Corners::all(radius), area)
            }
            GlassOutline::Triangle(points) => triangle_touches(points, area),
        }
    }

    fn extent_between(&self, top: f32, bottom: f32) -> Option<(f32, f32)> {
        let top = top.max(self.visible.top().0);
        let bottom = bottom.min(self.visible.bottom().0);
        let (from, to) = match self.outline {
            GlassOutline::Rounded { bounds, radius } => {
                let (shape_top, shape_bottom) = (bounds.top().0, bounds.bottom().0);
                let (top, bottom) = (top.max(shape_top), bottom.min(shape_bottom));
                if !(top < bottom) {
                    return None;
                }
                let [radius, ..] = clamped_radii(bounds, Corners::all(radius));
                let middle = ((shape_top + shape_bottom) / 2.).clamp(top, bottom);
                let depth = (middle - shape_top).min(shape_bottom - middle);
                let inset = corner_inset(radius, depth);
                (bounds.left().0 + inset, bounds.right().0 - inset)
            }
            GlassOutline::Triangle(points) => {
                if !(top < bottom) {
                    return None;
                }
                let mut xs = Vec::with_capacity(9);
                for index in 0..3 {
                    let (a, b) = (points[index], points[(index + 1) % 3]);
                    if top <= a.y && a.y <= bottom {
                        xs.push(a.x);
                    }
                    if a.y != b.y {
                        for y in [top, bottom] {
                            let t = (y - a.y) / (b.y - a.y);
                            if (0. ..=1.).contains(&t) {
                                xs.push(a.x + t * (b.x - a.x));
                            }
                        }
                    }
                }
                let from = xs.iter().copied().fold(f32::INFINITY, f32::min);
                let to = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                (from, to)
            }
        };
        let (from, to) = (
            from.max(self.visible.left().0),
            to.min(self.visible.right().0),
        );
        (from < to).then_some((from, to))
    }

    fn pixel_rows(&self, centers_in: Bounds<ScaledPixels>) -> impl Iterator<Item = PixelRow> {
        let area = self.boxed();
        let first = area.top().0.floor();
        let count = if area.is_empty() || !(area.bottom().0 - first).is_finite() {
            0
        } else {
            (area.bottom().0.ceil() - first).max(0.) as usize
        };
        (0..count).filter_map(move |row| {
            let top = first + row as f32;
            let center_y = top + 0.5;
            if center_y < centers_in.top().0 || center_y >= centers_in.bottom().0 {
                return None;
            }
            let (from, to) = self.extent_between(top, top + 1.)?;
            let first_column = from.floor().max((centers_in.left().0 - 0.5).ceil());
            let last_column = (to.ceil() - 1.).min((centers_in.right().0 - 0.5).ceil() - 1.);
            (first_column <= last_column).then_some(PixelRow {
                top,
                first_column,
                last_column,
            })
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct PixelRow {
    top: f32,
    first_column: f32,
    last_column: f32,
}

impl PixelRow {
    fn columns(self) -> impl Iterator<Item = f32> {
        let count = (self.last_column - self.first_column + 1.).max(0.) as usize;
        (0..count).map(move |column| self.first_column + column as f32)
    }
}

fn clamped_radii(shape: Bounds<ScaledPixels>, radii: Corners<ScaledPixels>) -> [f32; 4] {
    let half = (shape.size.width.0.min(shape.size.height.0) / 2.).max(0.);
    [
        radii.top_left,
        radii.top_right,
        radii.bottom_right,
        radii.bottom_left,
    ]
    .map(|radius| {
        if radius.0.is_finite() {
            radius.0.clamp(0., half)
        } else {
            0.
        }
    })
}

fn corner_squares(
    shape: Bounds<ScaledPixels>,
    radii: [f32; 4],
) -> [(f32, Point<f32>, [f32; 4]); 4] {
    let (l, t, r, b) = (
        shape.left().0,
        shape.top().0,
        shape.right().0,
        shape.bottom().0,
    );
    let [tl, tr, br, bl] = radii;
    [
        (tl, point(l + tl, t + tl), [l, t, l + tl, t + tl]),
        (tr, point(r - tr, t + tr), [r - tr, t, r, t + tr]),
        (br, point(r - br, b - br), [r - br, b - br, r, b]),
        (bl, point(l + bl, b - bl), [l, b - bl, l + bl, b]),
    ]
}

fn rounded_touches(
    shape: Bounds<ScaledPixels>,
    radii: Corners<ScaledPixels>,
    area: Bounds<ScaledPixels>,
) -> bool {
    if !shape.intersects(&area) {
        return false;
    }
    let clipped = shape.intersect(&area);
    let (l, t, r, b) = (
        clipped.left().0,
        clipped.top().0,
        clipped.right().0,
        clipped.bottom().0,
    );
    for (radius, center, [sl, st, sr, sb]) in corner_squares(shape, clamped_radii(shape, radii)) {
        if radius > 0. && sl <= l && st <= t && r <= sr && b <= sb {
            let dx = center.x.clamp(l, r) - center.x;
            let dy = center.y.clamp(t, b) - center.y;
            return dx * dx + dy * dy < radius * radius;
        }
    }
    true
}

fn triangle_touches(points: [Point<f32>; 3], area: Bounds<ScaledPixels>) -> bool {
    let corners = [
        point(area.left().0, area.top().0),
        point(area.right().0, area.top().0),
        point(area.right().0, area.bottom().0),
        point(area.left().0, area.bottom().0),
    ];
    let edges = [0, 1, 2].map(|index| {
        let from = points[index];
        let to = points[(index + 1) % 3];
        point(from.y - to.y, to.x - from.x)
    });
    [point(1., 0.), point(0., 1.)]
        .into_iter()
        .chain(edges)
        .all(|axis: Point<f32>| {
            let project = |p: &Point<f32>| p.x * axis.x + p.y * axis.y;
            let range = |values: &mut dyn Iterator<Item = f32>| {
                values.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v), hi.max(v))
                })
            };
            let (glass_lo, glass_hi) = range(&mut points.iter().map(project));
            let (area_lo, area_hi) = range(&mut corners.iter().map(project));
            glass_lo.max(area_lo) < glass_hi.min(area_hi)
        })
}

fn corner_inset(radius: f32, depth: f32) -> f32 {
    if radius <= 0. || depth >= radius {
        return 0.;
    }
    let from_center = radius - depth.max(0.);
    radius - (radius * radius - from_center * from_center).max(0.).sqrt()
}

const ANTIALIAS_THRESHOLD: f32 = 0.5;

fn quad_paints_pixel(quad: &Quad, x: f32, y: f32) -> bool {
    let shaped = [
        quad.corner_radii.top_left,
        quad.corner_radii.top_right,
        quad.corner_radii.bottom_right,
        quad.corner_radii.bottom_left,
    ]
    .iter()
    .chain([
        &quad.border_widths.top,
        &quad.border_widths.right,
        &quad.border_widths.bottom,
        &quad.border_widths.left,
    ])
    .any(|value| value.0 != 0.);
    let background = !quad.background.is_transparent();
    if !shaped {
        return background;
    }
    let aa = ANTIALIAS_THRESHOLD;
    let half = point(
        quad.bounds.size.width.0 / 2.,
        quad.bounds.size.height.0 / 2.,
    );
    let center_to_point = point(
        x - quad.bounds.origin.x.0 - half.x,
        y - quad.bounds.origin.y.0 - half.y,
    );
    let corner_radius = match (center_to_point.x < 0., center_to_point.y < 0.) {
        (true, true) => quad.corner_radii.top_left.0,
        (true, false) => quad.corner_radii.bottom_left.0,
        (false, true) => quad.corner_radii.top_right.0,
        (false, false) => quad.corner_radii.bottom_right.0,
    };
    let border = point(
        if center_to_point.x < 0. {
            quad.border_widths.left.0
        } else {
            quad.border_widths.right.0
        },
        if center_to_point.y < 0. {
            quad.border_widths.top.0
        } else {
            quad.border_widths.bottom.0
        },
    );
    let reduced = point(
        if border.x == 0. { -aa } else { border.x },
        if border.y == 0. { -aa } else { border.y },
    );
    let corner_to_point = point(
        center_to_point.x.abs() - half.x,
        center_to_point.y.abs() - half.y,
    );
    let corner_center_to_point = point(
        corner_to_point.x + corner_radius,
        corner_to_point.y + corner_radius,
    );
    let outer = if corner_radius == 0. {
        corner_center_to_point.x.max(corner_center_to_point.y)
    } else {
        let outside = point(
            corner_center_to_point.x.max(0.),
            corner_center_to_point.y.max(0.),
        );
        (outside.x * outside.x + outside.y * outside.y).sqrt()
            + corner_center_to_point
                .x
                .max(corner_center_to_point.y)
                .min(0.)
            - corner_radius
    };
    if !(outer < aa) {
        return false;
    }
    let near_rounded_corner = corner_center_to_point.x >= 0. && corner_center_to_point.y >= 0.;
    let straight = point(corner_to_point.x + reduced.x, corner_to_point.y + reduced.y);
    let beyond_straight = straight.x > 0. || straight.y > 0.;
    let within_straight = straight.x < -aa && straight.y < -aa;
    if within_straight && !near_rounded_corner {
        return background;
    }
    let inner = if corner_center_to_point.x <= 0. || corner_center_to_point.y <= 0. {
        -straight.x.max(straight.y)
    } else if beyond_straight {
        -1.
    } else if reduced.x == reduced.y {
        -(outer + reduced.x)
    } else {
        let radii = point(
            (corner_radius - reduced.x).max(0.),
            (corner_radius - reduced.y).max(0.),
        );
        let scaled = point(
            corner_center_to_point.x / radii.x,
            corner_center_to_point.y / radii.y,
        );
        ((scaled.x * scaled.x + scaled.y * scaled.y).sqrt() - 1.) * (radii.x + radii.y) * -0.5
    };
    let border_paints = !quad.border_color.is_transparent() && inner.max(outer) < aa && inner < aa;
    background || border_paints
}

fn quad_shows_on(quad: &Quad, glass: &GlassShape) -> bool {
    if is_invisible(quad) {
        return false;
    }
    let centers_in = quad.bounds.intersect(&quad.content_mask.bounds);
    glass.pixel_rows(centers_in).any(|row| {
        row.columns()
            .any(|column| quad_paints_pixel(quad, column + 0.5, row.top + 0.5))
    })
}

fn path_shows_on(path: &PaintedPath, glass: &GlassShape) -> bool {
    let centers_in = path.paint.content_mask.bounds;
    let Some(curves) = path.outline.as_deref() else {
        return glass.touches(path.bounds.intersect(&centers_in));
    };
    let even_odd = path.paint.even_odd.as_bool();
    glass.pixel_rows(centers_in).any(|row| {
        let (from, to) = (row.first_column, row.last_column + 1.);
        crate::covered_spans(curves, even_odd, row.top, row.top + 1.)
            .into_iter()
            .any(|(start, end)| start < to && end > from)
    })
}

impl Scene {
    pub(super) fn shows_paint_on(&self, glass: &GlassShape) -> bool {
        self.paint_operations
            .iter()
            .any(|operation| match operation {
                PaintOperation::Primitive(primitive) => shows_on(primitive, glass),
                _ => false,
            })
    }
}

fn shows_on(primitive: &Primitive, glass: &GlassShape) -> bool {
    let on_glass = || glass.touches(primitive.clipped_bounds());
    match primitive {
        Primitive::Quad(quad) => on_glass() && quad_shows_on(quad, glass),
        Primitive::Shadow(shadow) => {
            !shadow.color.is_transparent() && !paints_only_a_tail(shadow) && on_glass()
        }
        Primitive::Path(path) => {
            !path.paint.color.is_transparent() && on_glass() && path_shows_on(path, glass)
        }
        Primitive::Underline(underline) => !underline.color.is_transparent() && on_glass(),
        Primitive::MonochromeSprite(sprite) if sprite.animation != SpriteAnimationId::NONE => {
            glass.touches(sprite.content_mask.bounds)
        }
        Primitive::MonochromeSprite(sprite) => !sprite.color.is_transparent() && on_glass(),
        Primitive::SubpixelSprite(sprite) => !sprite.color.is_transparent() && on_glass(),
        Primitive::PolychromeSprite(sprite) => sprite.opacity > 0. && on_glass(),
        Primitive::Surface(_) => on_glass(),
        Primitive::NativeView(_) => false,
        Primitive::Group(group) => {
            group.alpha > 0. && on_glass() && group.content.borrow().shows_paint_on(glass)
        }
    }
}

pub(super) fn fold_underlay(
    start: Option<f32>,
    steps: impl IntoIterator<Item = Layer>,
) -> Option<f32> {
    steps
        .into_iter()
        .fold(start, |beneath: Option<f32>, layer| {
            match (layer, beneath) {
                (Layer::Paint { covers: true }, _) => Some(0.),
                (
                    Layer::Native {
                        alpha,
                        covers: true,
                    },
                    Some(beneath),
                ) => Some(alpha + beneath * (1. - alpha)),
                (
                    Layer::Native {
                        alpha,
                        covers: true,
                    },
                    None,
                ) if alpha >= 1. => Some(1.),
                (Layer::Paint { covers: false }, Some(beneath)) if beneath <= 0. => Some(0.),
                _ => None,
            }
        })
}

impl Scene {
    fn natives_beneath(
        &self,
        below: Option<DrawOrder>,
        visible: Bounds<ScaledPixels>,
    ) -> Vec<(DrawOrder, Layer)> {
        let beneath = |order: DrawOrder| below.is_none_or(|below| order < below);
        let attached = self.attached_native_views().map(|view| {
            let shown = clipped(view.bounds, view.content_mask.bounds);
            (view.order, view.opacity, shown, encloses(shown, visible))
        });
        let glass = self.liquid_glass_regions.iter().map(|region| {
            let covers = region.shape_encloses(visible);
            (region.order, region.alpha, region.visible_bounds(), covers)
        });
        let effects = self.visual_effect_regions.iter().map(|region| {
            let covers = region.shape_encloses(visible);
            (region.order, region.alpha, region.visible_bounds(), covers)
        });
        attached
            .chain(glass)
            .chain(effects)
            .filter(|(order, alpha, shown, _)| {
                beneath(*order) && unit(*alpha) > 0. && shown.intersects(&visible)
            })
            .map(|(order, alpha, _, covers)| {
                (
                    order,
                    Layer::Native {
                        alpha: unit(alpha),
                        covers,
                    },
                )
            })
            .collect()
    }
}

impl LiquidGlassRegion {
    fn shape_encloses(&self, visible: Bounds<ScaledPixels>) -> bool {
        self.triangle.is_none()
            && encloses(self.content_mask, visible)
            && rounded_contains(self.bounds, Corners::all(self.corner_radius), visible)
    }
}

impl VisualEffectRegion {
    fn shape_encloses(&self, visible: Bounds<ScaledPixels>) -> bool {
        self.triangle.is_none()
            && encloses(self.content_mask, visible)
            && rounded_contains(self.bounds, self.corner_radii, visible)
    }
}

fn encloses(outer: Bounds<ScaledPixels>, inner: Bounds<ScaledPixels>) -> bool {
    outer.left() <= inner.left()
        && outer.top() <= inner.top()
        && inner.right() <= outer.right()
        && inner.bottom() <= outer.bottom()
}

struct Fill<'a> {
    order: DrawOrder,
    quad: &'a Quad,
    radii: Corners<ScaledPixels>,
    masks: Vec<Bounds<ScaledPixels>>,
}

fn widest(a: Corners<ScaledPixels>, b: Corners<ScaledPixels>) -> Corners<ScaledPixels> {
    Corners {
        top_left: a.top_left.max(b.top_left),
        top_right: a.top_right.max(b.top_right),
        bottom_right: a.bottom_right.max(b.bottom_right),
        bottom_left: a.bottom_left.max(b.bottom_left),
    }
}

fn covered_by(target: Bounds<ScaledPixels>, pieces: &[Bounds<ScaledPixels>]) -> bool {
    let mut left = vec![target];
    for piece in pieces {
        left = left
            .into_iter()
            .flat_map(|rest| outside(rest, *piece))
            .collect();
        if left.is_empty() {
            return true;
        }
    }
    left.iter()
        .all(|rest| rest.size.width.0 < 0.5 || rest.size.height.0 < 0.5)
}

fn outside(rest: Bounds<ScaledPixels>, cut: Bounds<ScaledPixels>) -> Vec<Bounds<ScaledPixels>> {
    let overlap = rest.intersect(&cut);
    if overlap.is_empty() {
        return vec![rest];
    }
    let (left, top, right, bottom) = (rest.left(), rest.top(), rest.right(), rest.bottom());
    let side = |x0: ScaledPixels, y0: ScaledPixels, x1: ScaledPixels, y1: ScaledPixels| {
        Bounds::from_corners(point(x0, y0), point(x1, y1))
    };
    [
        side(left, top, right, overlap.top()),
        side(left, overlap.bottom(), right, bottom),
        side(left, overlap.top(), overlap.left(), overlap.bottom()),
        side(overlap.right(), overlap.top(), right, overlap.bottom()),
    ]
    .into_iter()
    .filter(|piece| !piece.is_empty())
    .collect()
}

fn paints_only_a_tail(shadow: &Shadow) -> bool {
    shadow.knocked_out_box().is_some()
}

fn clipped(bounds: Bounds<ScaledPixels>, mask: Bounds<ScaledPixels>) -> Bounds<ScaledPixels> {
    bounds.intersect(&mask)
}

fn is_invisible(quad: &Quad) -> bool {
    let border = quad.border_widths;
    let no_border = quad.border_color.is_transparent()
        || [border.top, border.right, border.bottom, border.left]
            .iter()
            .all(|width| width.0 <= 0.);
    quad.background.is_transparent() && no_border
}

fn covers(quad: &Quad, visible: Bounds<ScaledPixels>) -> bool {
    quad.background.tag == BackgroundTag::Solid
        && quad.background.solid.a >= 1.
        && encloses(quad.content_mask.bounds, visible)
        && rounded_contains(quad.bounds, quad.corner_radii, visible)
}

fn rounded_contains(
    shape: Bounds<ScaledPixels>,
    radii: Corners<ScaledPixels>,
    inner: Bounds<ScaledPixels>,
) -> bool {
    encloses(shape, inner)
        && [
            inner.origin,
            point(inner.right(), inner.top()),
            point(inner.right(), inner.bottom()),
            point(inner.left(), inner.bottom()),
        ]
        .into_iter()
        .all(|corner| rounded_contains_point(shape, radii, corner))
}

fn rounded_contains_point(
    shape: Bounds<ScaledPixels>,
    radii: Corners<ScaledPixels>,
    at: Point<ScaledPixels>,
) -> bool {
    let (left, top, right, bottom) = (
        shape.left().0,
        shape.top().0,
        shape.right().0,
        shape.bottom().0,
    );
    let (x, y) = (at.x.0, at.y.0);
    [
        (
            radii.top_left.0,
            left + radii.top_left.0,
            top + radii.top_left.0,
            x < left + radii.top_left.0 && y < top + radii.top_left.0,
        ),
        (
            radii.top_right.0,
            right - radii.top_right.0,
            top + radii.top_right.0,
            x > right - radii.top_right.0 && y < top + radii.top_right.0,
        ),
        (
            radii.bottom_right.0,
            right - radii.bottom_right.0,
            bottom - radii.bottom_right.0,
            x > right - radii.bottom_right.0 && y > bottom - radii.bottom_right.0,
        ),
        (
            radii.bottom_left.0,
            left + radii.bottom_left.0,
            bottom - radii.bottom_left.0,
            x < left + radii.bottom_left.0 && y > bottom - radii.bottom_left.0,
        ),
    ]
    .into_iter()
    .all(|(radius, center_x, center_y, in_corner)| {
        !in_corner || (x - center_x).powi(2) + (y - center_y).powi(2) <= radius * radius
    })
}

fn unit(value: f32) -> f32 {
    if value.is_nan() {
        1.
    } else {
        value.clamp(0., 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BorderStyle, ContentMask, Edges, Hsla, LiquidGlassRegion, LiquidGlassStyle, hsla, size,
        transparent_black,
    };

    fn bounds(x: f32, width: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(0.)),
            size: size(ScaledPixels(width), ScaledPixels(100.)),
        }
    }

    fn quad(at: Bounds<ScaledPixels>, color: Hsla) -> Quad {
        Quad {
            order: 0,
            border_style: BorderStyle::Solid,
            bounds: at,
            content_mask: ContentMask {
                bounds: bounds(-1000., 4000.),
            },
            background: color.into(),
            border_color: transparent_black(),
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
        }
    }

    fn glass(id: u64, at: Bounds<ScaledPixels>, alpha: f32) -> LiquidGlassRegion {
        LiquidGlassRegion {
            id,
            order: 0,
            bounds: at,
            content_mask: bounds(-1000., 4000.),
            corner_radius: ScaledPixels(0.),
            tint: None,
            style: LiquidGlassStyle::Regular,
            group_id: None,
            alpha,
            triangle: None,
        }
    }

    fn underlay_of_last(scene: &Scene) -> Option<f32> {
        let region = scene.liquid_glass_regions.last().unwrap();
        scene.native_underlay(Some(region.order), region.visible_bounds())
    }

    #[test]
    fn an_opaque_quad_hides_an_earlier_partial_material_in_a_layer_and_on_replay() {
        let mut scene = Scene::default();
        let target = bounds(60., 100.);
        let first = glass(1, bounds(0., 80.), 1.);
        scene.insert_liquid_glass(first);
        scene.insert_primitive(quad(target, hsla(0., 0., 0., 1.)));
        let begin = scene.len();
        scene.push_layer();
        scene.insert_liquid_glass_with_fallback(
            glass(2, target, 0.5),
            vec![quad(target, hsla(0., 0., 1., 0.5)).into()],
        );
        scene.pop_layer();
        let mut replayed = Scene::default();
        replayed.insert_liquid_glass(first);
        replayed.insert_primitive(quad(target, hsla(0., 0., 0., 1.)));
        replayed.replay(begin..scene.len(), &scene);
        assert_eq!(underlay_of_last(&scene), Some(0.));
        assert_eq!(underlay_of_last(&replayed), Some(0.));
        assert_eq!(scene.liquid_glass_regions.len(), 2);
        assert_eq!(replayed.liquid_glass_regions.len(), 2);
        assert_eq!(scene.quads.len(), 1);
        assert_eq!(replayed.quads.len(), 1);
    }

    #[test]
    fn replay_weighs_the_underlay_again_and_uses_the_stored_frost() {
        let mut scene = Scene::default();
        let target = bounds(60., 100.);
        let first = glass(1, bounds(0., 80.), 1.);
        scene.insert_liquid_glass(first);
        let begin = scene.len();
        scene.push_layer();
        scene.insert_liquid_glass_with_fallback(
            glass(2, target, 0.5),
            vec![quad(target, hsla(0., 0., 1., 0.5)).into()],
        );
        scene.pop_layer();
        assert_eq!(scene.liquid_glass_regions.len(), 1);
        assert_eq!(scene.quads.len(), 1);
        let mut uncovered = Scene::default();
        uncovered.replay(begin..scene.len(), &scene);
        assert_eq!(uncovered.liquid_glass_regions.len(), 1);
        assert!(uncovered.quads.is_empty());
        let mut covered = Scene::default();
        covered.insert_liquid_glass(first);
        covered.replay(0..uncovered.len(), &uncovered);
        assert_eq!(covered.liquid_glass_regions.len(), 1);
        assert_eq!(covered.quads.len(), 1);
    }

    fn shadow_around(at: Bounds<ScaledPixels>, knocked_out: bool) -> Shadow {
        Shadow {
            order: 0,
            blur_radius: ScaledPixels(8.),
            bounds: Bounds {
                origin: point(
                    at.origin.x - ScaledPixels(24.),
                    at.origin.y - ScaledPixels(24.),
                ),
                size: size(
                    at.size.width + ScaledPixels(48.),
                    at.size.height + ScaledPixels(48.),
                ),
            },
            corner_radii: Corners::default(),
            content_mask: ContentMask {
                bounds: bounds(-1000., 4000.),
            },
            color: hsla(0., 0., 0., 0.2),
            shape_bounds: at,
            shape_corner_radii: Corners::default(),
            inset: false.into(),
            knockout: if knocked_out {
                Shadow::knockout_from_shape(point(ScaledPixels(0.), ScaledPixels(0.)))
            } else {
                0
            },
        }
    }

    #[test]
    fn an_outside_only_shadow_leaves_glass_over_a_material_native() {
        for (knocked_out, expected) in [(true, Some(1.)), (false, None)] {
            let mut scene = Scene::default();
            scene.insert_liquid_glass(glass(1, bounds(0., 400.), 1.));
            let left = bounds(20., 100.);
            let right = bounds(130., 100.);
            scene.insert_primitive(shadow_around(left, knocked_out));
            scene.insert_primitive(shadow_around(right, knocked_out));
            let alpha = 0.5;
            scene.insert_liquid_glass_with_fallback(
                glass(2, left, alpha),
                vec![quad(left, hsla(0., 0., 1., 0.5)).into()],
            );
            scene.insert_liquid_glass_with_fallback(
                glass(3, right, alpha),
                vec![quad(right, hsla(0., 0., 1., 0.5)).into()],
            );
            scene.finish();
            let native = scene.liquid_glass_regions.len() - 1;
            if knocked_out {
                assert_eq!(native, 2, "both tiles stay native glass");
                assert!(scene.quads.is_empty(), "no frost is painted");
            } else {
                assert_eq!(native, 0, "a shadow under the box mixes the coverage");
            }
            let left_order = scene
                .liquid_glass_regions
                .iter()
                .find(|region| region.id == 2)
                .map(|region| region.order);
            if let Some(order) = left_order {
                assert_eq!(scene.native_underlay(Some(order), left), expected);
            }
        }
    }

    #[test]
    fn glass_on_an_opaque_card_reads_the_card_colour_beneath_it() {
        let card = hsla(0., 0., 0.17, 1.);
        let card_bounds = bounds(0., 400.);
        let chip = bounds(40., 100.);
        let mut scene = Scene::default();
        scene.insert_primitive(quad(card_bounds, card));
        scene.insert_primitive(quad(chip, hsla(0., 0., 1., 0.)));
        scene.insert_liquid_glass(glass(1, chip, 0.5));
        let off_card = bounds(500., 100.);
        scene.insert_liquid_glass(glass(2, off_card, 0.5));
        scene.finish();
        let order = |id: u64| {
            scene
                .liquid_glass_regions
                .iter()
                .find(|region| region.id == id)
                .unwrap()
                .order
        };
        let (color, under) = scene.paint_beneath(order(1), chip).expect("the card");
        let expected = Rgba::from(card);
        assert!((color.r - expected.r).abs() < 1e-4 && (color.g - expected.g).abs() < 1e-4);
        assert_eq!(color.a, 1.);
        assert_eq!(under, card_bounds);
        assert_eq!(scene.paint_beneath(order(2), off_card), None);

        let mut tinted = Scene::default();
        tinted.insert_primitive(quad(card_bounds, card));
        tinted.insert_primitive(quad(bounds(20., 200.), hsla(0., 0., 1., 0.5)));
        tinted.insert_liquid_glass(glass(1, chip, 0.5));
        tinted.finish();
        let order = tinted.liquid_glass_regions[0].order;
        let (color, _) = tinted.paint_beneath(order, chip).expect("the card");
        let blended = Rgba::from(card).blend(Rgba::from(hsla(0., 0., 1., 0.5)));
        assert!((color.r - blended.r).abs() < 1e-4);

        let mut lifted = Scene::default();
        lifted.insert_primitive(quad(card_bounds, card));
        lifted.insert_liquid_glass(glass(1, bounds(0., 400.), 1.));
        lifted.insert_liquid_glass(glass(2, chip, 0.5));
        lifted.finish();
        let order = lifted
            .liquid_glass_regions
            .iter()
            .find(|region| region.id == 2)
            .unwrap()
            .order;
        assert_eq!(lifted.paint_beneath(order, chip), None);
    }

    #[test]
    fn a_fully_opaque_material_over_unknown_coverage_is_known_again() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_liquid_glass(glass(2, bounds(60., 100.), 1.));
        scene.insert_liquid_glass(glass(3, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(1.));
    }

    #[test]
    fn a_triangle_never_counts_as_covering_the_region_above_it() {
        let mut scene = Scene::default();
        let mut caret = glass(1, bounds(0., 400.), 1.);
        caret.triangle = Some([[0., 1.], [0.5, 0.], [1., 1.]]);
        scene.insert_liquid_glass(caret);
        scene.insert_liquid_glass(glass(2, bounds(0., 40.), 0.5));
        scene.finish();
        assert_eq!(
            underlay_of_last(&scene),
            None,
            "the corner above lies outside the triangle beneath it"
        );
    }

    #[test]
    fn coverage_beneath_is_exact_when_every_material_beneath_covers_the_region() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(bounds(0., 400.), hsla(0., 0., 0., 1.)));
        scene.insert_liquid_glass(glass(1, bounds(0., 400.), 0.4));
        scene.insert_liquid_glass(glass(2, bounds(100., 200.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(0.4));
    }

    #[test]
    fn coverage_beneath_is_unknown_for_a_material_that_partly_overlaps() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_liquid_glass(glass(2, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), None);
    }

    #[test]
    fn opaque_paint_between_hides_the_materials_beneath_and_other_paint_mixes() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_primitive(quad(bounds(0., 80.), hsla(0., 0., 0., 1.)));
        scene.insert_liquid_glass(glass(2, bounds(0., 80.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(0.));

        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_primitive(quad(bounds(10., 20.), hsla(0., 0., 0., 1.)));
        scene.insert_liquid_glass(glass(2, bounds(0., 80.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), None);
    }

    #[test]
    fn paint_and_materials_beside_or_under_nothing_leave_the_coverage_alone() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(bounds(0., 30.), hsla(0., 0., 0., 0.5)));
        scene.insert_liquid_glass(glass(1, bounds(500., 80.), 1.));
        scene.insert_liquid_glass(glass(2, bounds(0., 80.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(0.));
    }

    #[test]
    fn a_rounded_material_covers_only_what_its_corners_leave() {
        let shape = bounds(0., 100.);
        let radii = Corners::all(ScaledPixels(20.));
        assert!(rounded_contains(
            shape,
            radii,
            Bounds {
                origin: point(ScaledPixels(10.), ScaledPixels(10.)),
                size: size(ScaledPixels(80.), ScaledPixels(80.)),
            }
        ));
        assert!(!rounded_contains(
            shape,
            radii,
            Bounds {
                origin: point(ScaledPixels(1.), ScaledPixels(1.)),
                size: size(ScaledPixels(98.), ScaledPixels(98.)),
            }
        ));
    }

    fn over_window_beneath_last(scene: &Scene, window_base: f32) -> Option<f32> {
        let region = scene.liquid_glass_regions.last().unwrap();
        scene.native_underlay_over(window_base, Some(region.order), region.visible_bounds())
    }

    #[test]
    fn a_bare_transparent_window_counts_as_native_beneath_its_glass() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(underlay_of_last(&scene), Some(0.));
        assert_eq!(over_window_beneath_last(&scene, 0.), Some(0.));
        assert_eq!(over_window_beneath_last(&scene, 1.), Some(1.));
        assert_eq!(over_window_beneath_last(&scene, f32::NAN), Some(0.));
    }

    #[test]
    fn opaque_paint_over_a_transparent_window_hides_the_window_beneath_glass() {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(bounds(0., 400.), hsla(0., 0., 0., 1.)));
        scene.insert_liquid_glass(glass(1, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(over_window_beneath_last(&scene, 1.), Some(0.));
        assert_eq!(
            over_window_beneath_last(&scene, 0.),
            underlay_of_last(&scene)
        );
    }

    #[test]
    fn a_window_base_of_zero_matches_native_underlay_everywhere() {
        let mut scene = Scene::default();
        scene.insert_liquid_glass(glass(1, bounds(0., 80.), 1.));
        scene.insert_primitive(quad(bounds(40., 60.), hsla(0., 0., 0., 0.4)));
        scene.insert_liquid_glass(glass(2, bounds(60., 100.), 0.5));
        scene.finish();
        assert_eq!(
            over_window_beneath_last(&scene, 0.),
            underlay_of_last(&scene)
        );
    }
}
