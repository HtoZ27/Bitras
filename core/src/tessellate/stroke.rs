//! Stroke tessellation and fill classification (split
//! from `tessellate.rs`, WP-19 pure move).

use super::*;

/// SVG-invalid miter limits (non-finite or below 1) fall back to 4.
pub(super) fn sanitize_miter_limit(limit: f32) -> f32 {
    if limit.is_finite() && limit >= 1.0 {
        limit
    } else {
        DEFAULT_MITER_LIMIT
    }
}

/// Tessellate a stroked path into a flat list of counter-clockwise
/// triangles (three points per triangle).
///
/// Each segment becomes a quad; joins are added at interior vertices and,
/// for open subpaths, caps at both ends. Closed subpaths get joins around
/// the ring and never caps. This is the SVG stroke path for the GPU
/// backends, which otherwise emit butt-ended, unjoined segment quads
/// (D18). A zero-length subpath follows the SVG marker rule: a dot for
/// round caps and an axis-aligned square for square caps.
///
/// `dash`, when set, splits the stroke into its visible on-runs before
/// tessellation; caps are applied at each dash boundary. A fully painted
/// closed loop stays a ring (joins, no caps) even with a dash pattern.
pub fn stroke_triangles(
    path: &Path2D,
    width: f32,
    cap_start: StrokeCap,
    cap_end: StrokeCap,
    join: StrokeJoin,
    miter_limit: f32,
    dash: Option<&DashPattern>,
) -> Vec<[f32; 2]> {
    let mut out = Vec::new();
    let miter_limit = sanitize_miter_limit(miter_limit);
    // F-043 (#16): width exactly 0 is a hairline -- a 1px stroke in
    // device space (skia/tiny-skia semantics; commands reach here
    // already scaled, and 0 scales to 0). Negative/non-finite widths
    // still emit nothing.
    let half = if width == 0.0 { 0.5 } else { width * 0.5 };
    if !half.is_finite() || half <= 0.0 {
        return out;
    }

    for subpath in flatten_subpaths(path) {
        let mut points = subpath.points;
        points.dedup_by(|a, b| near(*a, *b));
        if subpath.closed && points.len() > 1 && near(points[0], points[points.len() - 1]) {
            points.pop();
        }

        match points.len() {
            0 => {}
            1 => zero_length_marker(&mut out, points[0], half, cap_start),
            _ => {
                // Dash patterns split the subpath into painted runs; a solid
                // stroke is a single run. Zero-length dash runs become
                // marker dots.
                let runs: Vec<DashRun> = match dash {
                    Some(pattern) => dash_runs(&points, subpath.closed, pattern),
                    None => vec![DashRun {
                        points: points.clone(),
                        closed: subpath.closed,
                    }],
                };
                for run in runs {
                    let pts = &run.points;
                    match pts.len() {
                        0 => {}
                        1 => zero_length_marker(&mut out, pts[0], half, cap_start),
                        m => {
                            let segments = if run.closed { m } else { m - 1 };
                            for i in 0..segments {
                                segment_quad(&mut out, pts[i], pts[(i + 1) % m], half);
                            }
                            if run.closed {
                                for i in 0..m {
                                    join_triangles(
                                        &mut out,
                                        pts[(i + m - 1) % m],
                                        pts[i],
                                        pts[(i + 1) % m],
                                        half,
                                        join,
                                        miter_limit,
                                    );
                                }
                            } else {
                                for i in 1..m - 1 {
                                    join_triangles(
                                        &mut out,
                                        pts[i - 1],
                                        pts[i],
                                        pts[i + 1],
                                        half,
                                        join,
                                        miter_limit,
                                    );
                                }
                                cap_triangles(&mut out, pts[0], pts[1], half, cap_start, true);
                                cap_triangles(
                                    &mut out,
                                    pts[m - 1],
                                    pts[m - 2],
                                    half,
                                    cap_end,
                                    false,
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Build the filled outline of a stroke as a [`Path2D`] (the
/// tiny-skia pattern: convert the stroke to a filled path, then
/// paint the fill -- which makes gradient/pattern strokes
/// paintable with the existing fill machinery). Open runs become
/// a single ring (left side forward, end cap, right side back,
/// start cap); closed runs become two rings of opposite winding
/// so NonZero fill leaves the interior hollow. Dash splits into
/// runs first, mirroring [`stroke_triangles`]. Width 0 follows
/// the hairline rule (1px); negative/non-finite yields empty.
pub fn stroke_outline_path(
    path: &Path2D,
    width: f32,
    cap_start: StrokeCap,
    cap_end: StrokeCap,
    join: StrokeJoin,
    miter_limit: f32,
    dash: Option<&DashPattern>,
) -> Path2D {
    let mut out = Path2D::new();
    let miter_limit = sanitize_miter_limit(miter_limit);
    let half = if width == 0.0 { 0.5 } else { width * 0.5 };
    if !half.is_finite() || half <= 0.0 {
        return out;
    }
    for subpath in flatten_subpaths(path) {
        let mut points = subpath.points;
        points.dedup_by(|a, b| near(*a, *b));
        if subpath.closed && points.len() > 1 && near(points[0], points[points.len() - 1]) {
            points.pop();
        }
        match points.len() {
            0 => {}
            1 => zero_length_ring(&mut out, points[0], half, cap_start),
            _ => {
                let runs: Vec<DashRun> = match dash {
                    Some(pattern) => dash_runs(&points, subpath.closed, pattern),
                    None => vec![DashRun {
                        points: points.clone(),
                        closed: subpath.closed,
                    }],
                };
                for run in runs {
                    match run.points.len() {
                        0 => {}
                        1 => zero_length_ring(&mut out, run.points[0], half, cap_start),
                        _ => outline_run(
                            &mut out,
                            &run.points,
                            run.closed,
                            half,
                            cap_start,
                            cap_end,
                            join,
                            miter_limit,
                        ),
                    }
                }
            }
        }
    }
    out
}

pub(super) fn zero_length_ring(out: &mut Path2D, p: (f32, f32), half: f32, cap: StrokeCap) {
    match cap {
        StrokeCap::Round => {
            let steps = arc_steps(std::f32::consts::TAU, half).max(3);
            let ring: Vec<(f32, f32)> = (0..steps)
                .map(|k| {
                    let a = std::f32::consts::TAU * k as f32 / steps as f32;
                    (p.0 + half * a.cos(), p.1 + half * a.sin())
                })
                .collect();
            emit_ring(out, &ring);
        }
        StrokeCap::Square => emit_ring(
            out,
            &[
                (p.0 - half, p.1 - half),
                (p.0 + half, p.1 - half),
                (p.0 + half, p.1 + half),
                (p.0 - half, p.1 + half),
            ],
        ),
        StrokeCap::Butt => {}
    }
}

pub(super) fn emit_ring(out: &mut Path2D, pts: &[(f32, f32)]) {
    if pts.is_empty() {
        return;
    }
    out.move_to(pts[0].0, pts[0].1);
    for &(x, y) in &pts[1..] {
        out.line_to(x, y);
    }
    out.close();
}

#[allow(clippy::too_many_arguments)]
pub(super) fn outline_run(
    out: &mut Path2D,
    pts: &[(f32, f32)],
    closed: bool,
    half: f32,
    cap_start: StrokeCap,
    cap_end: StrokeCap,
    join: StrokeJoin,
    miter_limit: f32,
) {
    let (left, right) = offset_chains(pts, closed, half, join, miter_limit);
    if closed {
        emit_ring(out, &left);
        let reversed: Vec<(f32, f32)> = right.iter().rev().copied().collect();
        emit_ring(out, &reversed);
        return;
    }
    let m = pts.len();
    let mut ring = left;
    // End cap: from the left end point around to the right end point.
    let end_dir = direction(pts[m - 2], pts[m - 1]).unwrap_or((1.0, 0.0));
    ring.extend(cap_points(pts[m - 1], end_dir, half, cap_end));
    // Right side back toward the start.
    ring.extend(right.iter().rev().copied());
    // Start cap: from the right start point around to the left.
    let start_dir_in = direction(pts[0], pts[1]).unwrap_or((1.0, 0.0));
    let start_outward = (-start_dir_in.0, -start_dir_in.1);
    ring.extend(cap_points(pts[0], start_outward, half, cap_start));
    emit_ring(out, &ring);
}

/// Intermediate points between the two side offset points at an
/// open end, traversing from the left-normal-of-outward side to
/// the other (at the start cap the outward direction is reversed,
/// so its left normal is the path's right side -- the traversal
/// side the ring arrives from). Round caps sweep a semicircle
/// through the outward direction (rotating the from-normal by
/// -PI in y-down angle space); square caps add the two extended
/// corners; butt adds none.
pub(super) fn cap_points(
    p: (f32, f32),
    outward: (f32, f32),
    half: f32,
    cap: StrokeCap,
) -> Vec<(f32, f32)> {
    let from_n = (-outward.1, outward.0); // left normal of outward
    match cap {
        StrokeCap::Butt => Vec::new(),
        StrokeCap::Square => vec![
            (
                p.0 + from_n.0 * half + outward.0 * half,
                p.1 + from_n.1 * half + outward.1 * half,
            ),
            (
                p.0 - from_n.0 * half + outward.0 * half,
                p.1 - from_n.1 * half + outward.1 * half,
            ),
        ],
        StrokeCap::Round => {
            let a0 = from_n.1.atan2(from_n.0);
            let steps = arc_steps(std::f32::consts::PI, half).max(2);
            (1..steps)
                .map(|k| {
                    let a = a0 - std::f32::consts::PI * k as f32 / steps as f32;
                    (p.0 + half * a.cos(), p.1 + half * a.sin())
                })
                .collect()
        }
    }
}

/// Left/right offset chains for a polyline run, with join
/// subdivisions on the outer side of each interior vertex.
pub(super) fn offset_chains(
    pts: &[(f32, f32)],
    closed: bool,
    half: f32,
    join: StrokeJoin,
    miter_limit: f32,
) -> (ContourRing, ContourRing) {
    let m = pts.len();
    let mut left = Vec::new();
    let mut right = Vec::new();
    let dir_at = |i: usize, next: bool| -> (f32, f32) {
        if next {
            direction(pts[i], pts[(i + 1) % m]).unwrap_or((1.0, 0.0))
        } else {
            direction(pts[(i + m - 1) % m], pts[i]).unwrap_or((1.0, 0.0))
        }
    };
    for (i, &p) in pts.iter().enumerate() {
        let d_out = (i + 1 < m || closed).then(|| dir_at(i, true));
        let d_in = (i > 0 || closed).then(|| dir_at(i, false));
        match (d_in, d_out) {
            (None, Some(d)) => {
                let n = (-d.1, d.0);
                left.push((p.0 + n.0 * half, p.1 + n.1 * half));
                right.push((p.0 - n.0 * half, p.1 - n.1 * half));
            }
            (Some(d), None) => {
                let n = (-d.1, d.0);
                left.push((p.0 + n.0 * half, p.1 + n.1 * half));
                right.push((p.0 - n.0 * half, p.1 - n.1 * half));
            }
            (Some(d_in), Some(d_out)) => {
                let cross = d_in.0 * d_out.1 - d_in.1 * d_out.0;
                if cross.abs() < 1e-6 {
                    // Collinear (or reversal): one point per side.
                    let n = (-d_in.1, d_in.0);
                    left.push((p.0 + n.0 * half, p.1 + n.1 * half));
                    right.push((p.0 - n.0 * half, p.1 - n.1 * half));
                } else {
                    let outer_side = if cross > 0.0 { -1.0 } else { 1.0 };
                    for (chain, side) in [(&mut left, 1.0f32), (&mut right, -1.0f32)] {
                        chain.extend(side_points(
                            p,
                            d_in,
                            d_out,
                            half,
                            side,
                            side == outer_side,
                            join,
                            miter_limit,
                        ));
                    }
                }
            }
            (None, None) => {}
        }
    }
    (left, right)
}

#[allow(clippy::too_many_arguments)] // join style + side + outer flag is the call site's natural form
pub(super) fn side_points(
    p: (f32, f32),
    d_in: (f32, f32),
    d_out: (f32, f32),
    half: f32,
    side: f32,
    outer: bool,
    join: StrokeJoin,
    miter_limit: f32,
) -> Vec<(f32, f32)> {
    let n_in = (-d_in.1, d_in.0);
    let n_out = (-d_out.1, d_out.0);
    let q0 = (p.0 + n_in.0 * half * side, p.1 + n_in.1 * half * side);
    let q1 = (p.0 + n_out.0 * half * side, p.1 + n_out.1 * half * side);
    let intersect =
        |q0: (f32, f32), d0: (f32, f32), q1: (f32, f32), d1: (f32, f32)| -> Option<(f32, f32)> {
            let cross = d0.0 * d1.1 - d0.1 * d1.0;
            if cross.abs() < 1e-12 {
                return None;
            }
            let t = ((q1.0 - q0.0) * d1.1 - (q1.1 - q0.1) * d1.0) / cross;
            Some((q0.0 + d0.0 * t, q0.1 + d0.1 * t))
        };
    if !outer {
        return match intersect(q0, d_in, q1, d_out) {
            Some(m) => vec![m],
            None => vec![((q0.0 + q1.0) * 0.5, (q0.1 + q1.1) * 0.5)],
        };
    }
    match join {
        StrokeJoin::Bevel => vec![q0, q1],
        StrokeJoin::Round => {
            let a0 = (q0.1 - p.1).atan2(q0.0 - p.0);
            let mut delta = (q1.1 - p.1).atan2(q1.0 - p.0) - a0;
            while delta > std::f32::consts::PI {
                delta -= std::f32::consts::TAU;
            }
            while delta <= -std::f32::consts::PI {
                delta += std::f32::consts::TAU;
            }
            let steps = arc_steps(delta, half);
            (0..=steps)
                .map(|k| {
                    let a = a0 + delta * k as f32 / steps as f32;
                    (p.0 + half * a.cos(), p.1 + half * a.sin())
                })
                .collect()
        }
        StrokeJoin::Miter => match intersect(q0, d_in, q1, d_out) {
            Some(m) => {
                let ratio = (((m.0 - p.0).powi(2) + (m.1 - p.1).powi(2)).sqrt()) / half;
                if ratio <= miter_limit {
                    vec![m]
                } else {
                    vec![q0, q1]
                }
            }
            None => vec![q0, q1],
        },
    }
}

pub(super) fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() <= 1e-6 && (a.1 - b.1).abs() <= 1e-6
}

/// Unit direction and length of `from -> to`; `None` for a zero vector.
pub(super) fn direction(from: (f32, f32), to: (f32, f32)) -> Option<(f32, f32)> {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = (dx * dx + dy * dy).sqrt();
    (len >= 1e-6).then(|| (dx / len, dy / len))
}

pub(super) fn segment_quad(out: &mut Vec<[f32; 2]>, p0: (f32, f32), p1: (f32, f32), half: f32) {
    let Some((dx, dy)) = direction(p0, p1) else {
        return;
    };
    let nx = -dy * half;
    let ny = dx * half;
    let a = (p0.0 + nx, p0.1 + ny);
    let b = (p0.0 - nx, p0.1 - ny);
    let c = (p1.0 - nx, p1.1 - ny);
    let d = (p1.0 + nx, p1.1 + ny);
    push_tri(out, a, b, c);
    push_tri(out, a, c, d);
}

pub(super) fn join_triangles(
    out: &mut Vec<[f32; 2]>,
    prev: (f32, f32),
    p: (f32, f32),
    next: (f32, f32),
    half: f32,
    join: StrokeJoin,
    miter_limit: f32,
) {
    let (Some((d0x, d0y)), Some((d1x, d1y))) = (direction(prev, p), direction(p, next)) else {
        return;
    };
    let cross = d0x * d1y - d0y * d1x;
    let dot = d0x * d1x + d0y * d1y;

    // Collinear: no wedge to fill. A 180-degree reversal has no outer
    // side either; round joins cover it with a full dot, others leave the
    // two butt ends tangent (the segments themselves already overlap).
    if cross.abs() < 1e-6 {
        if dot < 0.0 && join == StrokeJoin::Round {
            full_circle(out, p, half);
        }
        return;
    }

    // Left normal of a direction is `(-dy, dx)`. The outer side of the
    // wedge is the right side for a left turn and vice versa.
    let side = if cross > 0.0 { -1.0 } else { 1.0 };
    let o0 = (p.0 + (-d0y) * half * side, p.1 + d0x * half * side);
    let o1 = (p.0 + (-d1y) * half * side, p.1 + d1x * half * side);

    match join {
        StrokeJoin::Bevel => push_tri(out, p, o0, o1),
        StrokeJoin::Round => {
            let a0 = (o0.1 - p.1).atan2(o0.0 - p.0);
            let a1 = (o1.1 - p.1).atan2(o1.0 - p.0);
            arc_triangles(out, p, half, a0, a1);
        }
        StrokeJoin::Miter => {
            // Intersect the two outer edge lines; fall back to a bevel
            // when the tip exceeds the stroke's miter limit (SVG initial 4).
            let t = ((o1.0 - o0.0) * d1y - (o1.1 - o0.1) * d1x) / cross;
            let m = (o0.0 + d0x * t, o0.1 + d0y * t);
            let ratio = ((m.0 - p.0).powi(2) + (m.1 - p.1).powi(2)).sqrt() / half;
            if ratio <= miter_limit {
                push_tri(out, p, o0, m);
                push_tri(out, p, m, o1);
            } else {
                push_tri(out, p, o0, o1);
            }
        }
    }
}

pub(super) fn cap_triangles(
    out: &mut Vec<[f32; 2]>,
    p: (f32, f32),
    neighbor: (f32, f32),
    half: f32,
    cap: StrokeCap,
    is_start: bool,
) {
    let _ = is_start;
    let Some((dx, dy)) = direction(p, neighbor) else {
        return;
    };
    // `direction` points from the endpoint into the line, so the cap
    // extends the opposite way regardless of which end it is.
    let (ox, oy) = (-dx, -dy);
    match cap {
        StrokeCap::Butt => {}
        StrokeCap::Square => {
            let nx = -dy * half;
            let ny = dx * half;
            let back = (p.0 + ox * half, p.1 + oy * half);
            let a = (p.0 + nx, p.1 + ny);
            let b = (p.0 - nx, p.1 - ny);
            let c = (back.0 - nx, back.1 - ny);
            let d = (back.0 + nx, back.1 + ny);
            push_tri(out, a, b, c);
            push_tri(out, a, c, d);
        }
        StrokeCap::Round => {
            let base = oy.atan2(ox);
            arc_triangles(
                out,
                p,
                half,
                base - std::f32::consts::FRAC_PI_2,
                base + std::f32::consts::FRAC_PI_2,
            );
        }
    }
}

pub(super) fn zero_length_marker(
    out: &mut Vec<[f32; 2]>,
    p: (f32, f32),
    half: f32,
    cap: StrokeCap,
) {
    match cap {
        StrokeCap::Butt => {}
        StrokeCap::Round => full_circle(out, p, half),
        StrokeCap::Square => {
            let a = (p.0 - half, p.1 - half);
            let b = (p.0 + half, p.1 - half);
            let c = (p.0 + half, p.1 + half);
            let d = (p.0 - half, p.1 + half);
            push_tri(out, a, b, c);
            push_tri(out, a, c, d);
        }
    }
}

/// Sagitta budget for round joins and caps, in path units (the same
/// ~0.25px error tiny-skia targets).
pub(super) const ARC_TOLERANCE: f32 = 0.25;

/// Segment count for a circular arc from its chord error (D-08):
/// `radius * (1 - cos(step/2)) <= ARC_TOLERANCE`. Thick round joins and
/// caps get more segments than the old fixed 15-degree step, while small
/// radii stay cheap; capped at 128 to bound the fan-out.
pub(super) fn arc_steps(sweep: f32, radius: f32) -> usize {
    let sweep = sweep.abs();
    if !sweep.is_finite() || sweep <= 0.0 || !radius.is_finite() || radius <= ARC_TOLERANCE {
        return 1;
    }
    let max_step = 2.0 * (1.0 - (ARC_TOLERANCE / radius).min(1.0)).acos();
    // R-039: the 512-step cap bounds work; tolerance is exceeded
    // only beyond it (huge radii), by design.
    ((sweep / max_step.max(1e-3)).ceil() as usize).clamp(1, 512)
}

pub(super) fn full_circle(out: &mut Vec<[f32; 2]>, center: (f32, f32), radius: f32) {
    let steps = arc_steps(std::f32::consts::TAU, radius);
    let mut prev = (center.0 + radius, center.1);
    for i in 1..=steps {
        let angle = std::f32::consts::TAU * i as f32 / steps as f32;
        let cur = (
            center.0 + radius * angle.cos(),
            center.1 + radius * angle.sin(),
        );
        push_tri(out, center, prev, cur);
        prev = cur;
    }
}

/// Fan `center` across the shorter sweep between `start` and `end`.
pub(super) fn arc_triangles(
    out: &mut Vec<[f32; 2]>,
    center: (f32, f32),
    radius: f32,
    start: f32,
    end: f32,
) {
    let mut delta = end - start;
    while delta > std::f32::consts::PI {
        delta -= std::f32::consts::TAU;
    }
    while delta <= -std::f32::consts::PI {
        delta += std::f32::consts::TAU;
    }
    let steps = arc_steps(delta, radius);
    let step = delta / steps as f32;
    let mut prev = (
        center.0 + radius * start.cos(),
        center.1 + radius * start.sin(),
    );
    for i in 1..=steps {
        let angle = start + step * i as f32;
        let cur = (
            center.0 + radius * angle.cos(),
            center.1 + radius * angle.sin(),
        );
        push_tri(out, center, prev, cur);
        prev = cur;
    }
}

/// Push one triangle, flipping the winding when needed so every emitted
/// triangle is counter-clockwise.
pub(super) fn push_tri(out: &mut Vec<[f32; 2]>, a: (f32, f32), b: (f32, f32), c: (f32, f32)) {
    let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    if !area.is_finite() || area.abs() < 1e-12 {
        return;
    }
    if area < 0.0 {
        out.extend_from_slice(&[[a.0, a.1], [c.0, c.1], [b.0, b.1]]);
    } else {
        out.extend_from_slice(&[[a.0, a.1], [b.0, b.1], [c.0, c.1]]);
    }
}

/// Split self-intersecting contours at their edge crossings into
/// simple lobes (audit: a bowtie's signed area cancels to zero, so
/// `classify_fill` dropped it entirely on the Vulkan/WebGPU paths
/// whose triangulator consumes classified groups; the GL stencil
/// path never needed this). Each proper crossing splits one ring
/// into two rings traversed in the original orientation, so the
/// union of lobes fills identically under both fill rules. Splits
/// are capped (128) to bound pathological inputs; contours without
/// crossings pass through unchanged (closing duplicate points are
/// normalized away only on contours that actually split).
pub fn split_self_intersecting(contours: &[Vec<(f32, f32)>]) -> Vec<Vec<(f32, f32)>> {
    let mut out: Vec<Vec<(f32, f32)>> = contours.to_vec();
    let mut splits = 0usize;
    // D-11: budget the O(m^2) crossing scans so a hostile, huge
    // self-intersecting contour cannot hang a frame. When the budget runs
    // out, unsplit contours stay as-is (the pre-split behaviour).
    let mut budget: usize = 1_000_000;
    'outer: while splits < 128 {
        for idx in 0..out.len() {
            if let Some((lobe_a, lobe_b)) = split_first_crossing(&out[idx], &mut budget) {
                out[idx] = lobe_a;
                out.push(lobe_b);
                splits += 1;
                continue 'outer;
            }
        }
        break;
    }
    out
}

/// If `contour` (a ring, optionally with a duplicated closing point)
/// has a proper self-crossing, return the two lobes split at the
/// first crossing found.
type ContourRing = Vec<(f32, f32)>;

pub(super) fn split_first_crossing(
    contour: &[(f32, f32)],
    budget: &mut usize,
) -> Option<(ContourRing, ContourRing)> {
    let mut pts: &[(f32, f32)] = contour;
    if pts.len() >= 2 && pts[0] == pts[pts.len() - 1] {
        pts = &pts[..pts.len() - 1];
    }
    let m = pts.len();
    if m < 4 {
        return None;
    }
    // B7-self-intersect: a repeated vertex (figure-eight touching at
    // a point) splits there even though no proper crossing exists.
    for i in 0..m {
        for j in (i + 2)..m {
            if i == 0 && j == m - 1 {
                continue;
            }
            if *budget == 0 {
                return None;
            }
            *budget -= 1;
            if near(pts[i], pts[j]) {
                let lobe_a: ContourRing = pts[i..j].to_vec();
                let mut lobe_b: ContourRing = pts[j..].to_vec();
                lobe_b.extend_from_slice(&pts[..i]);
                if lobe_a.len() >= 3 && lobe_b.len() >= 3 {
                    return Some((lobe_a, lobe_b));
                }
            }
        }
    }
    for i in 0..m {
        let (ax, ay) = (pts[i].0 as f64, pts[i].1 as f64);
        let (bx, by) = (pts[(i + 1) % m].0 as f64, pts[(i + 1) % m].1 as f64);
        for j in (i + 1)..m {
            // Skip adjacent edges (shared vertex / wrap adjacency).
            if j == i + 1 || (i == 0 && j == m - 1) {
                continue;
            }
            if *budget == 0 {
                return None;
            }
            *budget -= 1;
            let (cx, cy) = (pts[j].0 as f64, pts[j].1 as f64);
            let (dx, dy) = (pts[(j + 1) % m].0 as f64, pts[(j + 1) % m].1 as f64);
            // Cheap bbox reject before the exact test.
            if (ax.min(bx) > cx.max(dx))
                || (cx.min(dx) > ax.max(bx))
                || (ay.min(by) > cy.max(dy))
                || (cy.min(dy) > ay.max(by))
            {
                continue;
            }
            let (rx, ry) = (bx - ax, by - ay);
            let (sx, sy) = (dx - cx, dy - cy);
            let denom = rx * sy - ry * sx;
            if denom.abs() < 1e-30 {
                continue;
            }
            let qpx = cx - ax;
            let qpy = cy - ay;
            let t = (qpx * sy - qpy * sx) / denom;
            let u = (qpx * ry - qpy * rx) / denom;
            const EPS: f64 = 1e-9;
            if t <= EPS || t >= 1.0 - EPS || u <= EPS || u >= 1.0 - EPS {
                continue;
            }
            let x = ((ax + t * rx) as f32, (ay + t * ry) as f32);
            let mut lobe_a = vec![x];
            lobe_a.extend_from_slice(&pts[j + 1..]);
            lobe_a.extend_from_slice(&pts[..=i]);
            let mut lobe_b = vec![x];
            lobe_b.extend_from_slice(&pts[i + 1..=j]);
            if lobe_a.len() >= 3 && lobe_b.len() >= 3 {
                return Some((lobe_a, lobe_b));
            }
            return None;
        }
    }
    None
}

/// Group contours into filled regions according to `rule`.
///
/// A contour is a filled-region start when the winding just outside it is
/// zero and the winding just inside it is non-zero. It is a hole when the
/// transition is the other way. Contours that do not change zero/non-zero
/// status (same-winding nesting under non-zero) are neutral: their area is
/// already covered by the enclosing region, so they are not triangulated.
/// Point-on-segment test (collinear within tolerance).
fn point_on_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> bool {
    let cross = (p.0 - a.0) * (b.1 - a.1) - (p.1 - a.1) * (b.0 - a.0);
    let len2 = (b.0 - a.0) * (b.0 - a.0) + (b.1 - a.1) * (b.1 - a.1);
    if len2 <= 0.0 {
        return near(p, a);
    }
    cross.abs() <= 1e-9 * len2.sqrt()
        && p.0 >= a.0.min(b.0) - 1e-9
        && p.0 <= a.0.max(b.0) + 1e-9
        && p.1 >= a.1.min(b.1) - 1e-9
        && p.1 <= a.1.max(b.1) + 1e-9
}

/// B7-classify-contain: does `outer` contain `inner`? Boundary points
/// count as contained (shared edges / identical contours), and any
/// proper edge crossing between the rings vetoes containment.
fn contour_contains(outer: &[(f32, f32)], inner: &[(f32, f32)]) -> bool {
    let on_boundary = |p: (f32, f32)| {
        outer
            .iter()
            .zip(outer.iter().cycle().skip(1).take(outer.len()))
            .any(|(&a, &b)| point_on_segment(p, a, b))
    };
    // Proper crossings (strict orientation signs on both segments).
    let orient = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> f64 {
        (b.0 - a.0) as f64 * (c.1 - a.1) as f64 - (b.1 - a.1) as f64 * (c.0 - a.0) as f64
    };
    let proper_cross = |a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)| -> bool {
        let o1 = orient(a, b, c);
        let o2 = orient(a, b, d);
        let o3 = orient(c, d, a);
        let o4 = orient(c, d, b);
        ((o1 > 0.0) != (o2 > 0.0))
            && ((o3 > 0.0) != (o4 > 0.0))
            && o1 != 0.0
            && o2 != 0.0
            && o3 != 0.0
            && o4 != 0.0
    };
    for i in 0..inner.len() {
        let a = inner[i];
        let b = inner[(i + 1) % inner.len()];
        for j in 0..outer.len() {
            let c = outer[j];
            let d = outer[(j + 1) % outer.len()];
            if proper_cross(a, b, c, d) {
                return false;
            }
        }
    }
    // Probe points: vertices, vertex average, longest-edge midpoint.
    let mut probes: Vec<(f32, f32)> = inner.to_vec();
    if !inner.is_empty() {
        let (mut sx, mut sy) = (0.0f32, 0.0f32);
        for &(x, y) in inner {
            sx += x;
            sy += y;
        }
        probes.push((sx / inner.len() as f32, sy / inner.len() as f32));
    }
    // Contained iff some probe is strictly inside, or every inner
    // vertex lies on the outer boundary (identical/flush contours);
    // a lone touching point (bowtie lobes) is not containment.
    let strict_inside = probes
        .iter()
        .any(|&p| !on_boundary(p) && contains(outer, p));
    strict_inside || inner.iter().all(|&p| on_boundary(p))
}

pub fn classify_fill(contours: &[Vec<(f32, f32)>], rule: ClipRule) -> Vec<FillGroup> {
    let n = contours.len();
    let areas: Vec<f64> = contours.iter().map(|c| signed_area(c)).collect();
    // Per-contour bounding boxes: the parent search below rejects
    // most pairs without a point-in-polygon scan (audit: 300
    // contours cost milliseconds of ray casts per path per frame).
    let bboxes: Vec<(f64, f64, f64, f64)> = contours
        .iter()
        .map(|c| {
            let (mut minx, mut miny, mut maxx, mut maxy) = (
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            );
            for &(x, y) in c {
                minx = minx.min(x as f64);
                miny = miny.min(y as f64);
                maxx = maxx.max(x as f64);
                maxy = maxy.max(y as f64);
            }
            (minx, miny, maxx, maxy)
        })
        .collect();
    let point_in_bbox = |j: usize, p: (f32, f32)| {
        let (minx, miny, maxx, maxy) = bboxes[j];
        (p.0 as f64) >= minx && (p.0 as f64) <= maxx && (p.1 as f64) >= miny && (p.1 as f64) <= maxy
    };

    // Immediate parent: the smallest-area contour that contains this one.
    let mut parent: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        if contours[i].len() < 3 || areas[i].abs() < 1e-12 {
            continue;
        }
        let mut best: Option<usize> = None;
        for j in 0..n {
            // B7-classify-equal: equal-area contours parent by index
            // (identical outlines nest instead of both starting).
            let larger =
                areas[j].abs() > areas[i].abs() || (areas[j].abs() == areas[i].abs() && j < i);
            if i == j
                || contours[j].len() < 3
                || !larger
                || !point_in_bbox(j, contours[i][0])
                || !contour_contains(&contours[j], &contours[i])
            {
                continue;
            }
            match best {
                Some(b) if areas[b].abs() <= areas[j].abs() => {}
                _ => best = Some(j),
            }
        }
        parent[i] = best;
    }

    // Depth is the number of containing contours. Parents always
    // have strictly larger |area|, so processing contours in
    // decreasing |area| order memoizes depth (and NonZero winding
    // below) in O(1) per contour instead of re-walking chains.
    let mut by_area_desc: Vec<usize> = (0..n).collect();
    by_area_desc.sort_by(|&a, &b| areas[b].abs().total_cmp(&areas[a].abs()));
    let mut depth = vec![0usize; n];
    for &i in &by_area_desc {
        depth[i] = parent[i].map_or(0, |p| depth[p] + 1);
    }

    // Winding at the region just inside each contour. Even-odd counts the
    // parity of the number of containing contours (the root counts as one);
    // non-zero sums each contour's orientation along the ancestor chain.
    let mut winding = vec![0i32; n];
    // F-063: inverse rules classify by their base rule here; the
    // complement region is handled by callers (VK/WG emit an
    // inverted cover; GL stencil inverts its test).
    match rule.base() {
        ClipRule::EvenOdd => {
            for (i, w) in winding.iter_mut().enumerate() {
                *w = ((depth[i] + 1) % 2) as i32;
            }
        }
        ClipRule::NonZero => {
            for &i in &by_area_desc {
                let own = if areas[i] > 0.0 {
                    1
                } else if areas[i] < 0.0 {
                    -1
                } else {
                    0
                };
                winding[i] = own + parent[i].map_or(0, |p| winding[p]);
            }
        }
        _ => unreachable!("base() yields only forward rules"),
    }

    let mut is_start = vec![false; n];
    let mut is_hole = vec![false; n];
    for i in 0..n {
        if contours[i].len() < 3 || areas[i].abs() < 1e-12 {
            continue;
        }
        let outside = parent[i].map(|p| winding[p]).unwrap_or(0);
        if outside == 0 && winding[i] != 0 {
            is_start[i] = true;
        } else if outside != 0 && winding[i] == 0 {
            is_hole[i] = true;
        }
    }

    let mut groups: Vec<FillGroup> = Vec::new();
    let mut group_of_start: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        if is_start[i] {
            group_of_start[i] = Some(groups.len());
            groups.push(FillGroup {
                outer: i,
                holes: Vec::new(),
            });
        }
    }

    // Attach each hole to the nearest filled-region start above it. Neutral
    // contours in between (same-winding nesting) do not own a region.
    for i in 0..n {
        if !is_hole[i] {
            continue;
        }
        let mut p = parent[i];
        let mut guard = 0usize;
        while let Some(k) = p {
            if let Some(g) = group_of_start[k] {
                groups[g].holes.push(i);
                break;
            }
            p = parent[k];
            guard += 1;
            if guard > n {
                break;
            }
        }
    }

    groups
}

pub(super) fn signed_area(contour: &[(f32, f32)]) -> f64 {
    let mut area = 0.0f64;
    for i in 0..contour.len() {
        let (x0, y0) = contour[i];
        let (x1, y1) = contour[(i + 1) % contour.len()];
        area += x0 as f64 * y1 as f64 - x1 as f64 * y0 as f64;
    }
    area * 0.5
}

pub(super) fn contains(contour: &[(f32, f32)], p: (f32, f32)) -> bool {
    let px = p.0 as f64;
    let py = p.1 as f64;
    let mut inside = false;
    let mut j = contour.len() - 1;
    for i in 0..contour.len() {
        let xi = contour[i].0 as f64;
        let yi = contour[i].1 as f64;
        let xj = contour[j].0 as f64;
        let yj = contour[j].1 as f64;
        if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}
