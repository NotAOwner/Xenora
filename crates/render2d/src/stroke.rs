// SPDX-License-Identifier: GPL-3.0-or-later

//! Stroke expansion by exact primitive decomposition. A stroked polyline is
//! the union of: one extruded rectangle per segment, one wedge per interior
//! vertex shaped by the join style, and one cap shape per open end. Every
//! piece is emitted as an independent closed contour wound in the same
//! direction, so filling the whole set with the non-zero winding rule
//! yields the exact union — overlaps never cancel. The pieces share the
//! coverage rasterizer with plain fills, giving strokes the exact same
//! antialiasing contract.

use crate::geom::{FLATTEN_TOLERANCE, Point};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineCap {
    Flat,
    Square,
    Round,
    Triangle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineJoin {
    Miter,
    Bevel,
    Round,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DashStyle {
    Solid,
    Dash,
    Dot,
}

#[derive(Clone, Copy, Debug)]
pub struct StrokeStyle {
    pub cap: LineCap,
    pub join: LineJoin,
    /// Joins whose miter length exceeds `miter_limit * width / 2` degrade
    /// to bevel, matching the public semantics.
    pub miter_limit: f64,
    pub dash: DashStyle,
    /// Dash phase offset in multiples of the stroke width.
    pub dash_offset: f64,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            cap: LineCap::Flat,
            join: LineJoin::Miter,
            miter_limit: 10.0,
            dash: DashStyle::Solid,
            dash_offset: 0.0,
        }
    }
}

/// Bound on emitted stroke pieces per polyline.
pub const MAX_STROKE_PIECES: usize = 4096;

fn unit(a: Point, b: Point) -> Option<Point> {
    let d = b.sub(a);
    let len = (d.x * d.x + d.y * d.y).sqrt();
    if len < 1e-12 {
        None
    } else {
        Some(Point::new(d.x / len, d.y / len))
    }
}

/// Left-hand normal of a direction in the y-down device convention.
fn normal(direction: Point) -> Point {
    Point::new(-direction.y, direction.x)
}

fn clean(points: &[Point]) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(points.len());
    for &p in points {
        match out.last() {
            Some(&last) if last.distance(p) < 1e-9 => {}
            _ => out.push(p),
        }
    }
    out
}

/// Counter-clockwise-in-y-down convex quad for segment [a, b] extruded by
/// `half` along the left normal; orientation is irrelevant because every
/// piece of a stroke shares the same winding direction.
fn segment_rectangle(a: Point, b: Point, direction: Point, half: f64) -> Vec<Point> {
    let n = normal(direction);
    vec![
        a + n * half,
        b + n * half,
        b - n * half,
        a - n * half,
    ]
}

/// Arc fan centered at `center` sweeping the shorter rotation from
/// direction `from` to direction `to`, both unit vectors. The fan includes
/// the center point as its first vertex so it is a closed pie slice.
fn pie_fan(center: Point, from: Point, to: Point, radius: f64) -> Vec<Point> {
    let mut out = vec![center];
    let a0 = from.y.atan2(from.x);
    let mut delta = to.y.atan2(to.x) - a0;
    while delta > std::f64::consts::PI {
        delta -= std::f64::consts::TAU;
    }
    while delta < -std::f64::consts::PI {
        delta += std::f64::consts::TAU;
    }
    let step = 2.0
        * (1.0 - FLATTEN_TOLERANCE / radius.max(FLATTEN_TOLERANCE * 2.0))
            .clamp(-1.0, 1.0)
            .acos();
    let steps = ((delta.abs() / step.max(0.05)).ceil() as usize).clamp(1, 64);
    for i in 0..=steps {
        let a = a0 + delta * (i as f64 / steps as f64);
        out.push(Point::new(
            center.x + radius * a.cos(),
            center.y + radius * a.sin(),
        ));
    }
    out
}

fn disc(center: Point, radius: f64) -> Vec<Point> {
    pie_fan(center, Point::new(1.0, 0.0), Point::new(1.0, -1e-12), radius)
}

/// Split an open polyline into dash sub-paths. Dash units are multiples of
/// the stroke width: `Dash` is on-2/off-2, `Dot` is on-0/off-2, matching
/// the public D2D1 dash semantics for the built-in styles.
fn dash_split(points: &[Point], width: f64, style: DashStyle, offset: f64) -> Vec<Vec<Point>> {
    let (on, off) = match style {
        DashStyle::Solid => return vec![points.to_vec()],
        DashStyle::Dash => (2.0 * width, 2.0 * width),
        DashStyle::Dot => (0.0, 2.0 * width),
    };
    let period = (on + off).max(1e-9);
    let mut position = (offset * width).rem_euclid(period);
    let mut in_dash = position < on;
    let mut out: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    if in_dash {
        current.push(points[0]);
    }
    let mut index = 0usize;
    let mut seg_t = 0.0f64;
    while index + 1 < points.len() {
        if out.len() >= MAX_STROKE_PIECES {
            break;
        }
        let a = points[index];
        let b = points[index + 1];
        let seg_len = a.distance(b);
        if seg_len < 1e-12 {
            index += 1;
            continue;
        }
        let budget = if in_dash { on - position } else { period - position };
        let remaining = (1.0 - seg_t) * seg_len;
        if budget >= remaining - 1e-12 {
            if in_dash {
                current.push(b);
            }
            position += remaining;
            index += 1;
            seg_t = 0.0;
            continue;
        }
        let cut_t = seg_t + budget / seg_len;
        let cut = a.lerp(b, cut_t);
        if in_dash {
            current.push(cut);
            if current.len() >= 2 {
                out.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            in_dash = false;
        } else {
            in_dash = true;
            current.push(cut);
        }
        position = 0.0;
        seg_t = cut_t;
    }
    if current.len() >= 2 {
        out.push(current);
    }
    out
}

/// Expand one polyline into closed fill contours. `closed` treats the
/// polyline as a ring (no caps, joins at every vertex including the
/// wraparound).
pub fn stroke_polyline(
    points: &[Point],
    width: f64,
    closed: bool,
    style: &StrokeStyle,
) -> Vec<Vec<Point>> {
    if width <= 0.0 {
        return Vec::new();
    }
    let half = width / 2.0;
    let cleaned = clean(points);
    let mut out: Vec<Vec<Point>> = Vec::new();
    let emit = |out: &mut Vec<Vec<Point>>, piece: Vec<Point>| {
        if out.len() < MAX_STROKE_PIECES && piece.len() >= 3 {
            out.push(piece);
        }
    };
    if closed {
        stroke_ring(&cleaned, half, style, &mut out, &emit);
        return out;
    }
    let paths = match style.dash {
        DashStyle::Solid => vec![cleaned],
        dash => {
            if cleaned.len() < 2 {
                Vec::new()
            } else {
                dash_split(&cleaned, width, dash, style.dash_offset)
            }
        }
    };
    for path in paths {
        if matches!(style.dash, DashStyle::Dot) {
            for &p in &path {
                emit(&mut out, disc(p, half));
            }
            continue;
        }
        stroke_open_path(&path, half, style, &mut out, &emit);
    }
    out
}

fn stroke_ring(
    points: &[Point],
    half: f64,
    style: &StrokeStyle,
    out: &mut Vec<Vec<Point>>,
    emit: &dyn Fn(&mut Vec<Vec<Point>>, Vec<Point>),
) {
    let n = points.len();
    if n < 3 {
        return;
    }
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        if let Some(d) = unit(a, b) {
            emit(out, segment_rectangle(a, b, d, half));
        }
    }
    for i in 0..n {
        let prev = points[(i + n - 1) % n];
        let cur = points[i];
        let next = points[(i + 1) % n];
        let (Some(d0), Some(d1)) = (unit(prev, cur), unit(cur, next)) else {
            continue;
        };
        join_pieces(cur, d0, d1, half, style, out, emit);
    }
}

fn stroke_open_path(
    points: &[Point],
    half: f64,
    style: &StrokeStyle,
    out: &mut Vec<Vec<Point>>,
    emit: &dyn Fn(&mut Vec<Vec<Point>>, Vec<Point>),
) {
    let n = points.len();
    if n < 2 {
        return;
    }
    for i in 0..n - 1 {
        if let Some(d) = unit(points[i], points[i + 1]) {
            emit(out, segment_rectangle(points[i], points[i + 1], d, half));
        }
    }
    for i in 1..n - 1 {
        let (Some(d0), Some(d1)) = (unit(points[i - 1], points[i]), unit(points[i], points[i + 1]))
        else {
            continue;
        };
        join_pieces(points[i], d0, d1, half, style, out, emit);
    }
    // End caps.
    if let Some(d) = unit(points[0], points[1]) {
        cap_piece(points[0], d, half, style.cap, false, out, emit);
    }
    if let Some(d) = unit(points[n - 2], points[n - 1]) {
        cap_piece(points[n - 1], d, half, style.cap, true, out, emit);
    }
}

/// Wedge pieces at vertex `center` joining incoming direction `d0` to
/// outgoing `d1`. The wedge is the region bounded by the two perpendicular
/// planes through the vertex; overlapping the segment rectangles is
/// harmless under the winding union.
fn join_pieces(
    center: Point,
    d0: Point,
    d1: Point,
    half: f64,
    style: &StrokeStyle,
    out: &mut Vec<Vec<Point>>,
    emit: &dyn Fn(&mut Vec<Vec<Point>>, Vec<Point>),
) {
    let n0 = normal(d0);
    let n1 = normal(d1);
    let cross = d0.x * d1.y - d0.y * d1.x;
    if cross.abs() < 1e-12 {
        return; // straight or reversing: rectangles already cover the joint
    }
    // Exterior side: with the left-normal convention the exterior is the
    // left side for a right turn (cross < 0 in y-down) and vice versa.
    let sign = if cross < 0.0 { 1.0 } else { -1.0 };
    let ext_in = center + n0 * (half * sign);
    let ext_out = center + n1 * (half * sign);
    match style.join {
        LineJoin::Bevel => {
            emit(out, vec![center, ext_in, ext_out]);
        }
        LineJoin::Round => {
            emit(
                out,
                pie_fan(center, ext_in.sub(center), ext_out.sub(center), half),
            );
        }
        LineJoin::Miter => {
            // Intersection of the two exterior offset lines.
            let dx = (n1.x - n0.x) * half * sign;
            let dy = (n1.y - n0.y) * half * sign;
            let t = (dx * d1.y - dy * d1.x) / cross;
            let miter = Point::new(
                center.x + n0.x * half * sign + d0.x * t,
                center.y + n0.y * half * sign + d0.y * t,
            );
            if miter.distance(center) > half * style.miter_limit.max(1.0) {
                emit(out, vec![center, ext_in, ext_out]);
            } else {
                emit(out, vec![center, ext_in, miter]);
                emit(out, vec![center, miter, ext_out]);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn cap_piece(
    endpoint: Point,
    direction: Point,
    half: f64,
    cap: LineCap,
    forward: bool,
    out: &mut Vec<Vec<Point>>,
    emit: &dyn Fn(&mut Vec<Vec<Point>>, Vec<Point>),
) {
    // `direction` always points along the path; at the start cap the
    // outward direction is reversed.
    let outward = if forward {
        direction
    } else {
        Point::new(-direction.x, -direction.y)
    };
    let n = normal(outward);
    let left = endpoint + n * half;
    let right = endpoint - n * half;
    match cap {
        LineCap::Flat => {}
        LineCap::Square => {
            let ext_left = left + outward * half;
            let ext_right = right + outward * half;
            emit(out, vec![left, ext_left, ext_right, right]);
        }
        LineCap::Round => {
            // Semicircle fan on the outward side.
            emit(
                out,
                pie_fan(endpoint, n, Point::new(-n.x, -n.y), half),
            );
        }
        LineCap::Triangle => {
            let apex = endpoint + outward * half;
            emit(out, vec![left, apex, right]);
        }
    }
}
