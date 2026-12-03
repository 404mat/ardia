use gpui::{
    Bounds, Hsla, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, Point, StrokeOptions, Window,
    point, px,
};

use crate::primitives::tokens::Curve;

pub const ARRIVE_MS: f32 = 240.0;
pub const ARRIVE_FADE_MS: f32 = 100.0;
pub const ARRIVE_DROP: f32 = 22.0;
pub const LEAVE_MS: i64 = 100;
pub const LEAVE_RISE: f32 = 22.0;

pub const COPIED_CIRCLE_AT: f32 = 180.0;
pub const COPIED_CIRCLE_MS: f32 = 120.0;
pub const COPIED_DOTS_AT: f32 = 380.0;
pub const COPIED_DOTS_MS: f32 = 220.0;
pub const COPIED_CHECK_AT: f32 = 430.0;
pub const COPIED_CHECK_MS: f32 = 170.0;
pub const COPIED_DOTS: usize = 8;
pub const COPIED_SETTLED: f32 = 640.0;

pub const NEW_TAB_OUTLINE_AT: f32 = 80.0;
pub const NEW_TAB_OUTLINE_MS: f32 = 230.0;
pub const NEW_TAB_BADGE_AT: f32 = 430.0;
pub const NEW_TAB_BADGE_MS: f32 = 80.0;
pub const NEW_TAB_SPARKLES: usize = 7;
pub const NEW_TAB_SPARKLE_MS: f32 = 290.0;
pub const NEW_TAB_SETTLED: f32 = 800.0;

pub const HANDOFF_MS: f32 = 40.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub opacity: f32,
    pub dy: f32,
}

impl Pose {
    pub const REST: Pose = Pose {
        opacity: 1.0,
        dy: 0.0,
    };
}

fn progress(ms: f32, from: f32, span: f32) -> f32 {
    ((ms - from) / span).clamp(0.0, 1.0)
}

fn ease_out_quart(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4)
}

fn ease_in_cubic(t: f32) -> f32 {
    t.clamp(0.0, 1.0).powi(3)
}

pub fn arrive(age_ms: f32) -> Pose {
    Pose {
        opacity: Curve::Enter.ease(progress(age_ms, 0.0, ARRIVE_FADE_MS)),
        dy: -ARRIVE_DROP * (1.0 - ease_out_quart(progress(age_ms, 0.0, ARRIVE_MS))),
    }
}

pub fn leave(since_deadline_ms: f32) -> Pose {
    let t = progress(since_deadline_ms, 0.0, LEAVE_MS as f32);
    Pose {
        opacity: 1.0 - t,
        dy: -LEAVE_RISE * ease_in_cubic(t),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconMotion {
    Copied,
    NewTab,
}

impl IconMotion {
    pub fn settled_ms(self) -> f32 {
        match self {
            IconMotion::Copied => COPIED_SETTLED,
            IconMotion::NewTab => NEW_TAB_SETTLED,
        }
    }

    pub fn static_opacity(self, age_ms: f32) -> f32 {
        let settled = self.settled_ms();
        progress(age_ms, settled - HANDOFF_MS, HANDOFF_MS)
    }

    pub fn drawn_opacity(self, age_ms: f32) -> f32 {
        if self.running(age_ms) { 1.0 } else { 0.0 }
    }

    pub fn running(self, age_ms: f32) -> bool {
        age_ms < self.settled_ms()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CopiedFrame {
    pub circle: f32,
    pub check: f32,
    pub dots_out: f32,
    pub dots_alpha: f32,
}

pub fn copied_frame(age_ms: f32) -> CopiedFrame {
    let circle = ease_out_quart(progress(age_ms, COPIED_CIRCLE_AT, COPIED_CIRCLE_MS));
    let check = Curve::Move.ease(progress(age_ms, COPIED_CHECK_AT, COPIED_CHECK_MS));
    let burst = progress(age_ms, COPIED_DOTS_AT, COPIED_DOTS_MS);
    CopiedFrame {
        circle,
        check,
        dots_out: Curve::Enter.ease(burst),
        dots_alpha: burst_alpha(burst),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NewTabFrame {
    pub outline: f32,
    pub badge: f32,
    pub sparkles_out: f32,
    pub sparkles_alpha: f32,
}

pub fn new_tab_frame(age_ms: f32) -> NewTabFrame {
    let sparkle = progress(
        age_ms,
        NEW_TAB_BADGE_AT + NEW_TAB_BADGE_MS,
        NEW_TAB_SPARKLE_MS,
    );
    NewTabFrame {
        outline: Curve::Move.ease(progress(age_ms, NEW_TAB_OUTLINE_AT, NEW_TAB_OUTLINE_MS)),
        badge: ease_out_quart(progress(age_ms, NEW_TAB_BADGE_AT, NEW_TAB_BADGE_MS)),
        sparkles_out: Curve::Enter.ease(sparkle),
        sparkles_alpha: burst_alpha(sparkle),
    }
}

fn burst_alpha(t: f32) -> f32 {
    if t <= 0.0 || t >= 1.0 {
        return 0.0;
    }
    (1.0 - Curve::Exit.ease(t)) * (t * 6.0).min(1.0)
}

pub type Polyline = Vec<(f32, f32)>;

pub fn partial(points: &[(f32, f32)], fraction: f32) -> Polyline {
    let lengths: Vec<f32> = points
        .windows(2)
        .map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1))
        .collect();
    let total: f32 = lengths.iter().sum();
    let mut left = total * fraction.clamp(0.0, 1.0);
    let mut out = Vec::with_capacity(points.len());
    let Some(first) = points.first() else {
        return out;
    };
    out.push(*first);
    for (pair, length) in points.windows(2).zip(lengths) {
        if left <= 0.0 {
            break;
        }
        if length <= left {
            out.push(pair[1]);
            left -= length;
        } else {
            let t = left / length;
            out.push((
                pair[0].0 + (pair[1].0 - pair[0].0) * t,
                pair[0].1 + (pair[1].1 - pair[0].1) * t,
            ));
            break;
        }
    }
    out
}

pub fn rounded_square(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
) -> (Polyline, Polyline) {
    let corner = |cx: f32, cy: f32, from: f32| -> Polyline {
        (0..=6)
            .map(|step| {
                let angle = from + std::f32::consts::FRAC_PI_2 * step as f32 / 6.0;
                (cx + radius * angle.cos(), cy + radius * angle.sin())
            })
            .collect()
    };
    let mid = (left + right) / 2.0;
    let quarter = std::f32::consts::FRAC_PI_2;
    let mut clockwise = vec![(mid, bottom)];
    clockwise.extend(
        corner(right - radius, bottom - radius, 0.0)
            .into_iter()
            .rev(),
    );
    clockwise.extend(
        corner(right - radius, top + radius, -quarter)
            .into_iter()
            .rev()
            .take(4),
    );
    let mut counter = vec![(mid, bottom)];
    counter.extend(corner(left + radius, bottom - radius, quarter));
    counter.extend(corner(left + radius, top + radius, 2.0 * quarter));
    counter.extend(
        corner(right - radius, top + radius, 3.0 * quarter)
            .into_iter()
            .take(4),
    );
    (clockwise, counter)
}

pub const CHECK: [(f32, f32); 3] = [(-0.193, 0.02), (-0.053, 0.18), (0.193, -0.193)];
pub const CHECK_STROKE: f32 = 0.077;
pub const CIRCLE_RADIUS: f32 = 0.5;
pub const GLYPH_STROKE: f32 = 0.08;
pub const FRONT: (f32, f32, f32, f32) = (-0.237, -0.227, 0.497, 0.46);
pub const FRONT_RADIUS: f32 = 0.09;
pub const BACK: (f32, f32, f32, f32) = (-0.47, -0.46, 0.23, 0.227);
pub const PLUS_CENTRE: (f32, f32) = (0.13, 0.117);
pub const PLUS_ARM: f32 = 0.18;
pub const GLYPH_CENTRE: (f32, f32) = (0.0, 0.0);

pub struct Canvas {
    pub centre: Point<Pixels>,
    pub unit: f32,
}

impl Canvas {
    pub fn new(bounds: Bounds<Pixels>, point_size: f32, box_size: f32) -> Self {
        let scale = f32::from(bounds.size.width) / box_size;
        Canvas {
            centre: bounds.center(),
            unit: point_size * scale,
        }
    }

    fn at(&self, (x, y): (f32, f32)) -> Point<Pixels> {
        point(
            self.centre.x + px(x * self.unit),
            self.centre.y + px(y * self.unit),
        )
    }

    fn stroke(&self, window: &mut Window, points: &[(f32, f32)], width: f32, color: Hsla) {
        if points.len() < 2 {
            return;
        }
        let mut path = PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
            line_width: width * self.unit,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..StrokeOptions::default()
        }));
        path.move_to(self.at(points[0]));
        for next in &points[1..] {
            path.line_to(self.at(*next));
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }

    fn disc(&self, window: &mut Window, centre: (f32, f32), radius: f32, color: Hsla) {
        if radius <= 0.0 || color.a <= 0.0 {
            return;
        }
        let r = radius * self.unit;
        let middle = self.at(centre);
        let mut path = PathBuilder::fill();
        path.move_to(point(middle.x + px(r), middle.y));
        path.arc_to(
            point(px(r), px(r)),
            px(0.0),
            false,
            true,
            point(middle.x - px(r), middle.y),
        );
        path.arc_to(
            point(px(r), px(r)),
            px(0.0),
            false,
            true,
            point(middle.x + px(r), middle.y),
        );
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }

    fn ring(&self, window: &mut Window, centre: (f32, f32), count: usize, at: Ring, color: Hsla) {
        if at.alpha <= 0.0 {
            return;
        }
        for index in 0..count {
            let angle = at.from_angle
                + (at.to_angle - at.from_angle) * index as f32 / (count.max(2) - 1) as f32;
            self.disc(
                window,
                (
                    centre.0 + at.radius * angle.cos(),
                    centre.1 + at.radius * angle.sin(),
                ),
                at.dot,
                color.opacity(at.alpha),
            );
        }
    }
}

#[derive(Clone, Copy)]
struct Ring {
    radius: f32,
    dot: f32,
    alpha: f32,
    from_angle: f32,
    to_angle: f32,
}

pub fn paint_copied(window: &mut Window, canvas: &Canvas, age_ms: f32, ink: Hsla, cutout: Hsla) {
    let frame = copied_frame(age_ms);
    let fade = IconMotion::Copied.drawn_opacity(age_ms);
    if fade <= 0.0 {
        return;
    }
    let ink = ink.opacity(fade);
    canvas.disc(window, GLYPH_CENTRE, CIRCLE_RADIUS * frame.circle, ink);
    if frame.check > 0.0 {
        canvas.stroke(
            window,
            &partial(&CHECK, frame.check),
            CHECK_STROKE,
            cutout.opacity(fade),
        );
    }
    let full = std::f32::consts::TAU;
    canvas.ring(
        window,
        GLYPH_CENTRE,
        COPIED_DOTS,
        Ring {
            radius: CIRCLE_RADIUS + 0.12 + 0.22 * frame.dots_out,
            dot: 0.045,
            alpha: frame.dots_alpha * fade,
            from_angle: -std::f32::consts::FRAC_PI_2,
            to_angle: -std::f32::consts::FRAC_PI_2
                + full * (COPIED_DOTS - 1) as f32 / COPIED_DOTS as f32,
        },
        ink,
    );
}

pub fn paint_new_tab(window: &mut Window, canvas: &Canvas, age_ms: f32, ink: Hsla) {
    let frame = new_tab_frame(age_ms);
    let fade = IconMotion::NewTab.drawn_opacity(age_ms);
    if fade <= 0.0 {
        return;
    }
    let ink = ink.opacity(fade);
    let (left, top, right, bottom) = FRONT;
    let (clockwise, counter) = rounded_square(left, top, right, bottom, FRONT_RADIUS);
    canvas.stroke(
        window,
        &partial(&clockwise, frame.outline),
        GLYPH_STROKE,
        ink,
    );
    canvas.stroke(window, &partial(&counter, frame.outline), GLYPH_STROKE, ink);
    if frame.badge > 0.0 {
        let badge = ink.opacity(frame.badge.min(1.0));
        let arm = PLUS_ARM * frame.badge;
        let (plus_x, plus_y) = PLUS_CENTRE;
        canvas.stroke(
            window,
            &[(plus_x - arm, plus_y), (plus_x + arm, plus_y)],
            GLYPH_STROKE,
            badge,
        );
        canvas.stroke(
            window,
            &[(plus_x, plus_y - arm), (plus_x, plus_y + arm)],
            GLYPH_STROKE,
            badge,
        );
        let (b_left, b_top, b_right, b_bottom) = BACK;
        let gap = GLYPH_STROKE * 1.6;
        let grow = |from: (f32, f32), to: (f32, f32)| {
            (
                from.0 + (to.0 - from.0) * frame.badge,
                from.1 + (to.1 - from.1) * frame.badge,
            )
        };
        let corner = (b_left, b_top);
        let back = [
            grow(corner, (b_left, b_bottom)),
            corner,
            grow(corner, (b_right, b_top)),
        ];
        canvas.stroke(window, &back[..2], GLYPH_STROKE, badge);
        canvas.stroke(window, &back[1..], GLYPH_STROKE, badge);
        if frame.badge >= 1.0 {
            canvas.stroke(
                window,
                &[(b_right, b_top), (b_right, top - gap)],
                GLYPH_STROKE,
                badge,
            );
            canvas.stroke(
                window,
                &[(b_left, b_bottom), (left - gap, b_bottom)],
                GLYPH_STROKE,
                badge,
            );
        }
    }
    canvas.ring(
        window,
        (right, top),
        NEW_TAB_SPARKLES,
        Ring {
            radius: 0.12 + 0.3 * frame.sparkles_out,
            dot: 0.045,
            alpha: frame.sparkles_alpha * fade,
            from_angle: -std::f32::consts::PI * 1.1,
            to_angle: std::f32::consts::PI * 0.35,
        },
        ink,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toast_drops_into_place_without_passing_it() {
        assert_eq!(arrive(0.0).opacity, 0.0);
        assert_eq!(arrive(0.0).dy, -ARRIVE_DROP);
        assert_eq!(arrive(ARRIVE_FADE_MS).opacity, 1.0);
        assert!(
            arrive(ARRIVE_FADE_MS).dy > -4.0,
            "near its slot by 100 ms, as Dia"
        );
        assert_eq!(arrive(ARRIVE_MS), Pose::REST);
        let mut previous = -ARRIVE_DROP;
        for ms in (0..=300).step_by(5) {
            let dy = arrive(ms as f32).dy;
            assert!(dy <= 0.0, "never past its slot at {ms} ms");
            assert!(dy >= previous, "never moves back up at {ms} ms");
            previous = dy;
        }
    }

    #[test]
    fn a_toast_rises_and_fades_out_in_a_hundred_milliseconds() {
        assert_eq!(leave(0.0), Pose::REST);
        let half = leave(50.0);
        assert!(half.opacity > 0.4 && half.opacity < 0.6);
        assert!(half.dy > -LEAVE_RISE / 2.0, "it speeds up as it goes");
        assert_eq!(
            leave(LEAVE_MS as f32),
            Pose {
                opacity: 0.0,
                dy: -LEAVE_RISE
            }
        );
    }

    #[test]
    fn the_copied_check_follows_dias_timing_and_hands_off_to_the_glyph() {
        assert_eq!(copied_frame(COPIED_CIRCLE_AT).circle, 0.0);
        assert_eq!(
            copied_frame(COPIED_CIRCLE_AT + COPIED_CIRCLE_MS).circle,
            1.0
        );
        assert_eq!(copied_frame(COPIED_CHECK_AT).check, 0.0);
        assert!(copied_frame(COPIED_DOTS_AT + 60.0).dots_alpha > 0.0);
        assert_eq!(
            copied_frame(COPIED_DOTS_AT + COPIED_DOTS_MS).dots_alpha,
            0.0
        );
        assert_eq!(copied_frame(COPIED_CHECK_AT + COPIED_CHECK_MS).check, 1.0);
        assert_eq!(
            IconMotion::Copied.drawn_opacity(COPIED_SETTLED - 1.0),
            1.0,
            "the drawn icon stays whole under the glyph fading in, so the icon never dims"
        );
        assert_eq!(IconMotion::Copied.drawn_opacity(COPIED_SETTLED), 0.0);
        assert_eq!(
            IconMotion::Copied.static_opacity(COPIED_SETTLED - HANDOFF_MS),
            0.0
        );
        assert_eq!(IconMotion::Copied.static_opacity(COPIED_SETTLED), 1.0);
        assert!(!IconMotion::Copied.running(COPIED_SETTLED));
        let mut previous = 0.0;
        for ms in (0..=700).step_by(5) {
            let circle = copied_frame(ms as f32).circle;
            assert!(
                circle <= 1.0 && circle >= previous,
                "no overshoot at {ms} ms"
            );
            previous = circle;
        }
    }

    #[test]
    fn the_new_tab_square_draws_on_then_its_plus_and_sparkles_arrive() {
        assert_eq!(new_tab_frame(NEW_TAB_OUTLINE_AT).outline, 0.0);
        assert_eq!(
            new_tab_frame(NEW_TAB_OUTLINE_AT + NEW_TAB_OUTLINE_MS).outline,
            1.0
        );
        assert_eq!(new_tab_frame(NEW_TAB_BADGE_AT - 1.0).badge, 0.0);
        assert_eq!(
            new_tab_frame(NEW_TAB_BADGE_AT + NEW_TAB_BADGE_MS).badge,
            1.0
        );
        assert!(new_tab_frame(NEW_TAB_BADGE_AT + NEW_TAB_BADGE_MS + 60.0).sparkles_alpha > 0.0);
        assert_eq!(new_tab_frame(NEW_TAB_SETTLED).sparkles_alpha, 0.0);
        assert!(!IconMotion::NewTab.running(NEW_TAB_SETTLED));
    }

    #[test]
    fn a_partial_stroke_stops_part_way_along_its_line() {
        let line = [(0.0, 0.0), (3.0, 0.0), (3.0, 4.0)];
        assert_eq!(partial(&line, 0.0), vec![(0.0, 0.0)]);
        assert_eq!(partial(&line, 1.0), line.to_vec());
        assert_eq!(
            partial(&line, 0.5),
            vec![(0.0, 0.0), (3.0, 0.0), (3.0, 0.5)]
        );
        let (clockwise, counter) = rounded_square(-1.0, -1.0, 1.0, 1.0, 0.25);
        let end = |points: &Polyline| *points.last().expect("points");
        let (a, b) = (end(&clockwise), end(&counter));
        assert!(
            (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01,
            "both halves meet at the top right: {a:?} {b:?}"
        );
    }
}
