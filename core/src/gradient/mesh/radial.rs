//! Radial gradient mesh generation (split from
//! `mesh.rs`, WP-19 pure move).

use super::*;

/// Dense polar mesh around the focal point for focal radials (F-061).
///
/// When the focal point is inside the shape every ray starts there and the
/// rings follow the monotone conic parameter `radial_t` at every stop, hard
/// seam, tiled period / mirror boundary and (for Decal) the t=1 cap. Vertex
/// colours sample their own band from inside so hard stops stay hard and the
/// focal-circle plateau stays flat.
///
/// When the focal point is outside the shape and the start circle is nested
/// inside the end circle (the well-behaved two-circle cone), the same ring
/// construction runs over the rays that cross the convex outline, using the
/// focal point itself as the ray origin. Other exterior focal configurations
/// fall back to a rect-centre fan (see [`radial_mesh_focal_fan`]).
fn radial_mesh_focal(
    rect: Rect,
    radii: [f32; 4],
    gradient: &RadialGradient,
) -> Vec<GradientVertex> {
    let outline = rounded_rect_outline(rect, radii);
    if outline.len() < 3 {
        return Vec::new();
    }
    let (fx, fy) = focal_point(gradient);
    let inside = point_in_convex(&outline, fx, fy);
    if inside {
        let origin = (fx, fy);
        let mut angles: Vec<f32> = (0..256)
            .map(|i| (i as f32 / 256.0) * std::f32::consts::TAU)
            .collect();
        for &(vx, vy) in &outline {
            let angle = (vy - origin.1)
                .atan2(vx - origin.0)
                .rem_euclid(std::f32::consts::TAU);
            if !angles.iter().any(|&a| {
                let delta = (a - angle).abs();
                delta.min(std::f32::consts::TAU - delta) < 1e-4
            }) {
                angles.push(angle);
            }
        }
        angles.sort_by(f32::total_cmp);
        let mut rays: Vec<(f32, f32, f32)> = Vec::with_capacity(angles.len());
        for angle in angles {
            let (sx, sy) = (angle.cos(), angle.sin());
            let distance = ray_outline_distance(&outline, origin, (sx, sy)).unwrap_or(0.0);
            rays.push((sx, sy, distance));
        }
        return radial_mesh_focal_inside(gradient, origin, &outline, &rays);
    }
    if focal_start_inside_end(gradient) {
        return radial_mesh_focal_outside_rings(gradient, &outline);
    }

    // Approximate fallback for the remaining two-circle configurations
    // (intersecting/disjoint circles, or a start circle larger than the end
    // circle): fan from the rect centre with the first period's stop rings.
    let origin = (rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
    let mut angles: Vec<f32> = (0..256)
        .map(|i| (i as f32 / 256.0) * std::f32::consts::TAU)
        .collect();
    for &(vx, vy) in &outline {
        let angle = (vy - origin.1)
            .atan2(vx - origin.0)
            .rem_euclid(std::f32::consts::TAU);
        if !angles.iter().any(|&a| {
            let delta = (a - angle).abs();
            delta.min(std::f32::consts::TAU - delta) < 1e-4
        }) {
            angles.push(angle);
        }
    }
    angles.sort_by(f32::total_cmp);
    let mut rays: Vec<(f32, f32, f32)> = Vec::with_capacity(angles.len());
    for angle in angles {
        let (sx, sy) = (angle.cos(), angle.sin());
        let distance = ray_outline_distance(&outline, origin, (sx, sy)).unwrap_or(0.0);
        rays.push((sx, sy, distance));
    }
    radial_mesh_focal_fan(gradient, origin, &rays)
}

/// True when the focal (start) circle is nested strictly inside the end
/// circle: `|center - focal_center| < radius - focal_radius`. This is the
/// well-behaved two-circle cone where every interpolated circle contains the
/// focal point, so `radial_t` increases monotonically outward along a ray
/// from it.
fn focal_start_inside_end(gradient: &RadialGradient) -> bool {
    let fr = gradient.focal_radius;
    if fr <= 0.0 || fr.is_nan() {
        return false;
    }
    let (fx, fy) = focal_point(gradient);
    let d = (gradient.center.0 - fx).hypot(gradient.center.1 - fy);
    let dr = gradient.radius - fr;
    dr > 0.0 && d < dr
}

/// Distance from `origin` along `dir` to the conic level circle at parameter
/// `t` (center `focal + t*(center-focal)`, radius `focal_radius + t*dr`).
/// Used only for the well-behaved nested case, where the focal point lies
/// inside every level circle and this positive root is unique.
fn focal_level_distance(
    gradient: &RadialGradient,
    origin: (f32, f32),
    dir: (f32, f32),
    t: f32,
) -> f32 {
    let dx = (gradient.center.0 - origin.0) as f64;
    let dy = (gradient.center.1 - origin.1) as f64;
    let d2 = dx * dx + dy * dy;
    let du = dir.0 as f64 * dx + dir.1 as f64 * dy;
    let tf = t as f64;
    let radius =
        gradient.focal_radius as f64 + tf * (gradient.radius - gradient.focal_radius) as f64;
    let disc = radius * radius - tf * tf * (d2 - du * du);
    let out = if disc.is_finite() && disc > 0.0 {
        tf * du + disc.sqrt()
    } else {
        tf * du
    };
    out.max(0.0) as f32
}

/// Band-aware focal mesh for an exterior focal point whose start circle is
/// nested inside the end circle. Rays start at the focal point and cross the
/// convex outline in a `(near, far)` chord; sectors between consecutive rays
/// are split at every critical conic level (stop, hard seam, period / mirror
/// boundary, focal-circle plateau and Decal cap), so strips follow the
/// gradient's own level circles instead of the rect centre.
fn radial_mesh_focal_outside_rings(
    gradient: &RadialGradient,
    outline: &[(f32, f32)],
) -> Vec<GradientVertex> {
    let origin = focal_point(gradient);
    let fr = gradient.focal_radius;
    let dr = gradient.radius - fr;
    let tau = std::f32::consts::TAU;
    let stops = &gradient.stops;
    let interp = gradient.interp;
    let spread = gradient.spread;

    let mut vertex_angles: Vec<f32> = outline
        .iter()
        .map(|&(vx, vy)| (vy - origin.1).atan2(vx - origin.0).rem_euclid(tau))
        .collect();
    vertex_angles.sort_by(f32::total_cmp);
    if vertex_angles.len() < 2 {
        return Vec::new();
    }
    let mut max_t = 0.0f32;
    let mut min_t = 0.0f32;
    for &(vx, vy) in outline {
        let t = radial_t(gradient, vx, vy);
        if t.is_finite() {
            max_t = max_t.max(t);
            min_t = min_t.min(t);
        }
    }

    let offsets = radial_subdivided_offsets(stops, interp);
    let mut levels: Vec<f32> = vec![0.0];
    match spread {
        GradientSpread::Pad | GradientSpread::Decal => {
            for &off in &offsets {
                if off > 1e-5 && off <= 1.0 {
                    levels.push(off);
                }
            }
            if spread == GradientSpread::Decal {
                levels.push(1.0);
            }
        }
        GradientSpread::Repeat | GradientSpread::Reflect => {
            let p = max_t.ceil();
            let periods: i64 = if p.is_finite() && p <= MAX_SPREAD_PERIODS {
                p.max(0.0) as i64
            } else {
                1
            };
            // B2#9: bound the negative period walk.
            let first_period = if min_t < 0.0 {
                (min_t.floor() as i64).max(-(MAX_SPREAD_PERIODS as i64))
            } else {
                0
            };
            for k in first_period..periods.max(first_period + 1) {
                let kf = k as f32;
                levels.push(kf + 1.0);
                for &off in &offsets {
                    if off > 1e-5 {
                        levels.push(kf + off);
                    }
                    if spread == GradientSpread::Reflect && off > 1e-5 && off < 1.0 - 1e-5 {
                        levels.push(kf + 1.0 - off);
                    }
                }
            }
        }
    }
    levels.retain(|t| t.is_finite() && *t >= min_t - 1e-3 && *t <= max_t + 1e-3);
    levels.sort_by(f32::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-5);

    // Angular samples: the covered wedge's outline vertices, every critical
    // level-circle / outline crossing, and uniform directions across the
    // wedge so long arcs keep the chord error small.
    let mut angles = vertex_angles.clone();
    for &t in &levels {
        let center = (
            origin.0 + (gradient.center.0 - origin.0) * t,
            origin.1 + (gradient.center.1 - origin.1) * t,
        );
        let radius = fr + dr * t;
        if radius.is_finite() && radius > 1e-4 && center.0.is_finite() && center.1.is_finite() {
            angles.extend(circle_outline_angles(outline, center, radius, origin));
        }
    }
    let n = vertex_angles.len();
    let mut gap_idx = n - 1;
    let mut max_gap = vertex_angles[0] + tau - vertex_angles[n - 1];
    for i in 0..n - 1 {
        let gap = vertex_angles[i + 1] - vertex_angles[i];
        if gap > max_gap {
            max_gap = gap;
            gap_idx = i;
        }
    }
    let span = tau - max_gap;
    if span.is_finite() && span > 1e-4 {
        let start = vertex_angles[(gap_idx + 1) % n];
        let target = tau / FOCAL_OUTSIDE_SEGMENTS as f32;
        let count = ((span / target).ceil() as usize).clamp(8, 512);
        for i in 0..=count {
            angles.push((start + span * (i as f32 / count as f32)).rem_euclid(tau));
        }
    }
    angles.sort_by(f32::total_cmp);
    angles.dedup_by(|a, b| {
        let delta = (*a - *b).abs();
        delta < 1e-5 || tau - delta < 1e-5
    });

    // Ray spans through the convex shape. `t_near`/`t_far` bound the conic
    // parameter on the ray; the nested start-inside-end cone makes it
    // monotone increasing outward.
    let mut rays: Vec<(f32, f32, f32, f32, f32, f32, f32)> = Vec::new();
    for angle in angles {
        let (sx, sy) = (angle.cos(), angle.sin());
        let Some((near0, far0)) = ray_outline_span(outline, origin, (sx, sy), false) else {
            continue;
        };
        let mut near = near0.max(0.0);
        let mut far = far0.max(near);
        let mut t_near = radial_t(gradient, origin.0 + sx * near, origin.1 + sy * near);
        let mut t_far = radial_t(gradient, origin.0 + sx * far, origin.1 + sy * far);
        // B2#5: masked (non-finite t) rays are transparent -- skip
        // them instead of measuring a band from a fake t=0.
        if !t_near.is_finite() || !t_far.is_finite() {
            continue;
        }
        if t_far < t_near {
            t_far = t_near;
        }
        if spread == GradientSpread::Decal {
            // Decal domain is [0, 1]: rays entirely inside the start
            // circle (t_far < 0) or beyond the t=1 end circle paint
            // nothing; the rest clip at both cap circles.
            if t_far < 0.0 || t_near >= 1.0 - 1e-5 {
                continue;
            }
            if t_near < 0.0 {
                let cap0 = focal_level_distance(gradient, origin, (sx, sy), 0.0);
                near = cap0.clamp(near, far);
                t_near = 0.0;
            }
            if t_far > 1.0 {
                let cap = focal_level_distance(gradient, origin, (sx, sy), 1.0);
                far = cap.clamp(near, far);
                t_far = 1.0;
            }
        }
        if far + 1e-5 < near {
            continue;
        }
        rays.push((angle, sx, sy, near, far, t_near, t_far));
    }
    if rays.len() < 2 {
        return Vec::new();
    }

    // Order the rays along the covered visual arc by cutting at the largest
    // angular gap (the outside of the convex shape always leaves a gap > pi).
    let n = rays.len();
    let mut gap_idx = n - 1;
    let mut max_gap = rays[0].0 + tau - rays[n - 1].0;
    for i in 0..n - 1 {
        let gap = rays[i + 1].0 - rays[i].0;
        if gap > max_gap {
            max_gap = gap;
            gap_idx = i;
        }
    }
    let mut ordered: Vec<&(f32, f32, f32, f32, f32, f32, f32)> = Vec::with_capacity(n);
    for k in 0..n {
        ordered.push(&rays[(gap_idx + 1 + k) % n]);
    }

    let eps_t = 1e-4f32;
    let mut out = Vec::new();
    for pair in ordered.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let (_, asx, asy, anear, afar, atn, atf) = *a;
        let (_, bsx, bsy, bnear, bfar, btn, btf) = *b;
        let lo_t = atn.max(btn);
        let hi_t = atf.min(btf);
        let inside: Vec<f32> = levels
            .iter()
            .copied()
            .filter(|&t| t >= lo_t - eps_t && t <= hi_t + eps_t)
            .collect();
        let mut ra: Vec<f32> = Vec::with_capacity(inside.len() + 2);
        let mut rb: Vec<f32> = Vec::with_capacity(inside.len() + 2);
        let mut row_t: Vec<Option<f32>> = Vec::with_capacity(inside.len() + 2);
        ra.push(anear);
        rb.push(bnear);
        row_t.push(None);
        for &t in &inside {
            ra.push(focal_level_distance(gradient, origin, (asx, asy), t).clamp(anear, afar));
            rb.push(focal_level_distance(gradient, origin, (bsx, bsy), t).clamp(bnear, bfar));
            row_t.push(Some(t));
        }
        ra.push(afar);
        rb.push(bfar);
        row_t.push(None);
        for m in 0..ra.len() - 1 {
            let t_lo = row_t[m].unwrap_or(atn.min(btn));
            let t_hi = row_t[m + 1].unwrap_or(atf.max(btf));
            let (t_lo, t_hi) = snap_focal_band(t_lo, t_hi, &levels);
            let color_at = |row: usize, dir: (f32, f32), distance: f32| -> Color {
                let px = origin.0 + dir.0 * distance;
                let py = origin.1 + dir.1 * distance;
                let t_raw = row_t[row].unwrap_or_else(|| {
                    let t = radial_t(gradient, px, py);
                    if t.is_finite() {
                        t
                    } else {
                        0.0
                    }
                });
                sample_band(stops, t_raw, t_lo, t_hi, spread, interp)
            };
            let c_ai = color_at(m, (asx, asy), ra[m]);
            let c_ao = color_at(m + 1, (asx, asy), ra[m + 1]);
            let c_bi = color_at(m, (bsx, bsy), rb[m]);
            let c_bo = color_at(m + 1, (bsx, bsy), rb[m + 1]);
            let p_ai = (origin.0 + asx * ra[m], origin.1 + asy * ra[m]);
            let p_ao = (origin.0 + asx * ra[m + 1], origin.1 + asy * ra[m + 1]);
            let p_bi = (origin.0 + bsx * rb[m], origin.1 + bsy * rb[m]);
            let p_bo = (origin.0 + bsx * rb[m + 1], origin.1 + bsy * rb[m + 1]);
            for (p, c) in [
                (p_ai, c_ai),
                (p_ao, c_ao),
                (p_bo, c_bo),
                (p_ai, c_ai),
                (p_bo, c_bo),
                (p_bi, c_bi),
            ] {
                out.push(GradientVertex {
                    x: p.0,
                    y: p.1,
                    color: c,
                });
            }
        }
    }
    out
}

/// Snap a band's endpoint parameters onto a nearby critical level when the
/// band actually extends past it. This keeps `floor`/spread classification
/// and hard-stop limits on the correct side of period and mirror boundaries
/// despite float rounding at outline crossings.
fn snap_focal_band(mut t_a: f32, mut t_b: f32, levels: &[f32]) -> (f32, f32) {
    if t_a > t_b {
        std::mem::swap(&mut t_a, &mut t_b);
    }
    let tol = 1e-4f32;
    for &c in levels {
        if c > t_a && c - t_a <= tol && t_b > c {
            t_a = c;
        }
        if c < t_b && t_b - c <= tol && t_a < c {
            t_b = c;
        }
    }
    (t_a, t_b)
}

/// Approximate focal mesh for a focal point outside the shape: rays start at
/// the rect centre and ring vertices follow the first period's stop offsets,
/// with colours sampled per vertex. Without period or mirror rings, tiled
/// spreads alias across triangles; the nested start-inside-end path is the
/// accurate one.
fn radial_mesh_focal_fan(
    gradient: &RadialGradient,
    origin: (f32, f32),
    rays: &[(f32, f32, f32)],
) -> Vec<GradientVertex> {
    let samples = rays.len();
    let mut stop_ts: Vec<f32> = radial_subdivided_offsets(&gradient.stops, gradient.interp)
        .into_iter()
        .filter(|&t| t > 1e-4)
        .collect();
    stop_ts.sort_by(f32::total_cmp);
    stop_ts.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let max_outline_t = rays
        .iter()
        .map(|&(sx, sy, limit)| radial_t(gradient, origin.0 + sx * limit, origin.1 + sy * limit))
        .fold(0.0f32, f32::max);
    stop_ts.retain(|&t| t < max_outline_t);

    let mut rings: Vec<Vec<(f32, f32)>> = Vec::with_capacity(stop_ts.len() + 2);
    rings.push(vec![origin; samples]);
    for &off in &stop_ts {
        let ring = rays
            .iter()
            .map(|&(sx, sy, limit)| {
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..10 {
                    let mid = (lo + hi) * 0.5;
                    let px = origin.0 + sx * limit * mid;
                    let py = origin.1 + sy * limit * mid;
                    if radial_t(gradient, px, py) < off {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let u = (lo + hi) * 0.5;
                (origin.0 + sx * limit * u, origin.1 + sy * limit * u)
            })
            .collect();
        rings.push(ring);
    }
    rings.push(
        rays.iter()
            .map(|&(sx, sy, r)| (origin.0 + sx * r, origin.1 + sy * r))
            .collect(),
    );
    let mut out = Vec::new();
    for pair in rings.windows(2) {
        let (inner, outer) = (&pair[0], &pair[1]);
        for i in 0..samples {
            let j = (i + 1) % samples;
            let p00 = inner[i];
            let p01 = inner[j];
            let p10 = outer[i];
            let p11 = outer[j];
            for (x, y) in [p00, p10, p11, p00, p11, p01] {
                out.push(GradientVertex {
                    x,
                    y,
                    color: sample_radial(gradient, x, y),
                });
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn radial_mesh_focal_inside(
    gradient: &RadialGradient,
    origin: (f32, f32),
    outline: &[(f32, f32)],
    rays: &[(f32, f32, f32)],
) -> Vec<GradientVertex> {
    // Entry: direction (sx, sy), ray length limit, and the raw parameter at
    // the outline end of the ray (after any Decal t=1 clip).
    let mut entries: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(rays.len());
    let clip_to_circle_limit = |limit: f32, sx: f32, sy: f32| -> f32 {
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..16 {
            let mid = (lo + hi) * 0.5;
            let px = origin.0 + sx * limit * mid;
            let py = origin.1 + sy * limit * mid;
            if radial_t(gradient, px, py) < 1.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        limit * (lo + hi) * 0.5
    };
    for &(sx, sy, limit) in rays {
        let mut limit = limit;
        let mut outline_t = radial_t(gradient, origin.0 + sx * limit, origin.1 + sy * limit);
        if !outline_t.is_finite() {
            outline_t = 0.0;
        }
        // Decal: clip every ray at the t=1 end circle, like the concentric
        // mesh stops at the gradient radius. Rays that stay inside the
        // domain end on the outline instead.
        if gradient.spread == GradientSpread::Decal && outline_t > 1.0 {
            limit = clip_to_circle_limit(limit, sx, sy);
            outline_t = 1.0;
        }
        entries.push((sx, sy, limit, outline_t));
    }
    let max_outline_t = entries.iter().map(|e| e.3).fold(0.0f32, f32::max);
    // Well-behaved focal parameters are negative inside the start
    // circle (zero on it), reaching `t_origin` at the focal point.
    // Repeat/Reflect wrap that range, so period levels extend below 0
    // and the origin band needs its own subdivision rings.
    let t_origin = radial_t(gradient, origin.0, origin.1);
    let t_origin = if t_origin.is_finite() { t_origin } else { 0.0 };
    let min_t = entries
        .iter()
        .map(|e| e.3)
        .fold(t_origin, f32::min)
        .min(t_origin);

    let offsets = radial_subdivided_offsets(&gradient.stops, gradient.interp);
    let mut critical: Vec<f32> = Vec::new();
    match gradient.spread {
        GradientSpread::Pad | GradientSpread::Decal => {
            for off in offsets {
                if off > 1e-5 && off < max_outline_t - 1e-5 {
                    critical.push(off);
                }
            }
        }
        GradientSpread::Repeat | GradientSpread::Reflect => {
            let periods = if max_outline_t.is_finite() {
                let p = max_outline_t.ceil();
                if p <= MAX_SPREAD_PERIODS {
                    p as i64
                } else {
                    1
                }
            } else {
                1
            };
            // B2#9: bound the negative period walk.
            let first_period = if min_t < 0.0 {
                (min_t.floor() as i64).max(-(MAX_SPREAD_PERIODS as i64))
            } else {
                0
            };
            for k in first_period..periods {
                let kf = k as f32;
                critical.push(kf + 1.0);
                for &off in &offsets {
                    if off > 1e-5 {
                        critical.push(kf + off);
                    }
                    if gradient.spread == GradientSpread::Reflect && off > 1e-5 && off < 1.0 - 1e-5
                    {
                        critical.push(kf + 1.0 - off);
                    }
                }
            }
            if t_origin < -1e-5 {
                // t(s) is flat near the focal point then steepens
                // toward the start circle, so the origin band needs
                // fine parameter subdivisions (16ths) to keep triangle
                // interpolation within tolerance there.
                for i in 1..16 {
                    critical.push(t_origin * (i as f32 / 16.0));
                }
            }
        }
    }
    critical.sort_by(f32::total_cmp);
    critical.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
    critical
        .retain(|&t| t > min_t + 1e-5 && t < max_outline_t - 1e-5 && (t > 1e-5 || min_t < -1e-5));

    // When the first stop sits at t=0 the focal circle (radial_t == 0) is
    // the hard boundary between the flat t<=0 plateau (Pad) and the ramp.
    // Without this ring triangles fan from the focal point straight to
    // the next ring and paint a false ramp across the plateau. Decal
    // always gets the ring: its t<0 interior is transparent and the
    // origin band is skipped entirely below.
    let first_off = gradient
        .stops
        .first()
        .map(|s| {
            if s.offset.is_finite() {
                s.offset.clamp(0.0, 1.0)
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);
    let need_plateau = first_off <= 1e-6 || gradient.spread == GradientSpread::Decal;

    // A critical ring that meets an outline edge between two rays gets
    // clamped to the outline on the outside ray; without a ray exactly at
    // the crossing the band triangle would cut across the ring and paint a
    // wedge of the wrong band. Add every level-circle / outline-edge
    // intersection angle as its own ray.
    let mut level_ts: Vec<f32> = critical.clone();
    if need_plateau {
        level_ts.push(0.0);
    }
    for t in level_ts {
        let dist = gradient.radius - gradient.focal_radius;
        let center = (
            origin.0 + (gradient.center.0 - origin.0) * t,
            origin.1 + (gradient.center.1 - origin.1) * t,
        );
        let radius = gradient.focal_radius + dist * t;
        if !radius.is_finite() || radius <= 1e-4 || !center.0.is_finite() || !center.1.is_finite() {
            continue;
        }
        for angle in circle_outline_angles(outline, center, radius, origin) {
            let duplicate = entries.iter().any(|&(sx, sy, _, _)| {
                let existing = sy.atan2(sx).rem_euclid(std::f32::consts::TAU);
                let delta = (existing - angle).abs();
                delta.min(std::f32::consts::TAU - delta) < 1e-4
            });
            if duplicate {
                continue;
            }
            let (sx, sy) = (angle.cos(), angle.sin());
            let Some(limit) = ray_outline_distance(outline, origin, (sx, sy)) else {
                continue;
            };
            let mut limit = limit;
            let mut outline_t = radial_t(gradient, origin.0 + sx * limit, origin.1 + sy * limit);
            if !outline_t.is_finite() {
                outline_t = 0.0;
            }
            if gradient.spread == GradientSpread::Decal && outline_t > 1.0 {
                limit = clip_to_circle_limit(limit, sx, sy);
                outline_t = 1.0;
            }
            entries.push((sx, sy, limit, outline_t));
        }
    }
    entries.sort_by(|a, b| {
        a.1.atan2(a.0)
            .rem_euclid(std::f32::consts::TAU)
            .total_cmp(&b.1.atan2(b.0).rem_euclid(std::f32::consts::TAU))
    });
    let samples = entries.len();
    let rays: Vec<(f32, f32, f32)> = entries
        .iter()
        .map(|&(sx, sy, limit, _)| (sx, sy, limit))
        .collect();
    let limits: Vec<f32> = entries.iter().map(|&(_, _, limit, _)| limit).collect();
    let outline_ts: Vec<f32> = entries.iter().map(|&(_, _, _, t)| t).collect();

    let mut rings: Vec<Vec<(f32, f32)>> = Vec::with_capacity(critical.len() + 3);
    let mut ring_ts: Vec<f32> = Vec::with_capacity(critical.len() + 3);
    let mut outline_ring: Vec<bool> = Vec::with_capacity(critical.len() + 3);
    rings.push(vec![origin; samples]);
    ring_ts.push(t_origin);
    outline_ring.push(false);
    // Rings must follow the parameter along each ray: negative
    // Repeat/Reflect levels (inside the start circle) come before the
    // t=0 plateau ring, positive critical levels after it.
    let level_ring = |t: f32| -> Vec<(f32, f32)> {
        let mut ring = Vec::with_capacity(samples);
        for (i, &(sx, sy, _)) in rays.iter().enumerate() {
            let limit = limits[i];
            if outline_ts[i] + 1e-4 >= t {
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..16 {
                    let mid = (lo + hi) * 0.5;
                    let px = origin.0 + sx * limit * mid;
                    let py = origin.1 + sy * limit * mid;
                    if radial_t(gradient, px, py) < t {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let u = (lo + hi) * 0.5;
                ring.push((origin.0 + sx * limit * u, origin.1 + sy * limit * u));
            } else {
                ring.push((origin.0 + sx * limit, origin.1 + sy * limit));
            }
        }
        ring
    };
    for &t in &critical {
        if t < -1e-5 {
            rings.push(level_ring(t));
            ring_ts.push(t);
            outline_ring.push(false);
        }
    }
    if need_plateau {
        let fr = gradient.focal_radius.max(0.0);
        rings.push(
            rays.iter()
                .enumerate()
                .map(|(i, &(sx, sy, _))| {
                    let r = fr.min(limits[i]);
                    (origin.0 + sx * r, origin.1 + sy * r)
                })
                .collect(),
        );
        ring_ts.push(0.0);
        outline_ring.push(false);
    }
    for &t in &critical {
        if t > 1e-5 || (!need_plateau && t >= -1e-5) {
            rings.push(level_ring(t));
            ring_ts.push(t);
            outline_ring.push(false);
        }
    }
    rings.push(
        rays.iter()
            .enumerate()
            .map(|(i, &(sx, sy, _))| {
                let limit = limits[i];
                (origin.0 + sx * limit, origin.1 + sy * limit)
            })
            .collect(),
    );
    ring_ts.push(f32::INFINITY);
    outline_ring.push(true);

    let stops = &gradient.stops;
    let interp = gradient.interp;
    let spread = gradient.spread;
    let mut out = Vec::new();
    for idx in 0..rings.len() - 1 {
        if spread == GradientSpread::Decal && need_plateau && idx == 0 {
            // Decal origin band (t_origin..0) is outside the [0, 1]
            // domain: skip it so no faded triangles cover the start
            // circle interior. The plateau ring starts the mesh.
            continue;
        }
        let lo = ring_ts[idx];
        let hi = ring_ts[idx + 1];
        let vertex_color = |ring_idx: usize, ray_idx: usize| -> Color {
            let (x, y) = rings[ring_idx][ray_idx];
            if outline_ring[ring_idx] && outline_ts[ray_idx] + 1e-4 < lo {
                // Outline vertex beyond a clamped ring: its true parameter
                // belongs to an earlier band (the triangle is degenerate).
                return sample_radial(gradient, x, y);
            }
            let t_raw = radial_t(gradient, x, y);
            if t_raw.is_nan() || (spread == GradientSpread::Decal && t_raw < -1e-6) {
                return Color::rgba(0.0, 0.0, 0.0, 0.0);
            }
            sample_band(stops, t_raw, lo, hi, spread, interp)
        };
        let inner_colors: Vec<Color> = (0..samples).map(|i| vertex_color(idx, i)).collect();
        let outer_colors: Vec<Color> = (0..samples).map(|i| vertex_color(idx + 1, i)).collect();
        let inner = &rings[idx];
        let outer = &rings[idx + 1];
        for i in 0..samples {
            let j = (i + 1) % samples;
            let (p00, p01) = (inner[i], inner[j]);
            let (p10, p11) = (outer[i], outer[j]);
            for ((x, y), color) in [
                (p00, inner_colors[i]),
                (p10, outer_colors[i]),
                (p11, outer_colors[j]),
                (p00, inner_colors[i]),
                (p11, outer_colors[j]),
                (p01, inner_colors[j]),
            ] {
                out.push(GradientVertex { x, y, color });
            }
        }
    }
    out
}

/// Build the concentric radial mesh when the gradient centre lies outside the
/// shape. Rays start at the true centre and cross the convex outline in a
/// `(near, far)` chord; sectors between consecutive rays are split at every
/// critical radius (stop offset, hard seam, period / mirror boundary, Decal
/// cap) so bands stay aligned with the gradient's own circles instead of the
/// rect centre, and each strip samples its band from inside.
fn radial_mesh_off_center(
    gradient: &RadialGradient,
    outline: &[(f32, f32)],
) -> Vec<GradientVertex> {
    let origin = gradient.center;
    let radius = gradient.radius;
    let stops = &gradient.stops;
    let interp = gradient.interp;
    let spread = gradient.spread;
    let tau = std::f32::consts::TAU;

    let mut max_dist = 0.0f32;
    for &(x, y) in outline {
        max_dist = max_dist.max((x - origin.0).hypot(y - origin.1));
    }
    let mut min_dist = f32::INFINITY;
    for i in 0..outline.len() {
        let a = outline[i];
        let b = outline[(i + 1) % outline.len()];
        min_dist = min_dist.min(point_segment_distance(origin, a, b));
    }
    if !min_dist.is_finite() || !max_dist.is_finite() || max_dist <= 0.0 {
        return Vec::new();
    }

    let offsets = radial_subdivided_offsets(stops, interp);
    let mut levels: Vec<f32> = Vec::new();
    match spread {
        GradientSpread::Pad | GradientSpread::Decal => {
            for &off in &offsets {
                if off > 1e-5 && off <= 1.0 {
                    levels.push(off * radius);
                }
            }
            if spread == GradientSpread::Decal {
                levels.push(radius);
            }
        }
        GradientSpread::Repeat | GradientSpread::Reflect => {
            let p = (max_dist / radius).ceil();
            let periods: i64 = if p.is_finite() && p <= MAX_SPREAD_PERIODS {
                p as i64
            } else {
                1
            };
            for k in 0..periods {
                let kf = k as f32;
                levels.push((kf + 1.0) * radius);
                for &off in &offsets {
                    if off > 1e-5 {
                        levels.push((kf + off) * radius);
                    }
                    if spread == GradientSpread::Reflect && off > 1e-5 && off < 1.0 - 1e-5 {
                        levels.push((kf + 1.0 - off) * radius);
                    }
                }
            }
        }
    }
    levels.retain(|r| r.is_finite() && *r > 1e-4 && *r >= min_dist && *r <= max_dist);
    levels.sort_by(f32::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    // Angular samples: uniform directions, every outline vertex (so each
    // sector edge lies on one outline edge) and every critical circle /
    // outline crossing (so a level ring starts or ends exactly at the
    // outline instead of cutting across a sector).
    let mut angles: Vec<f32> = (0..RADIAL_SEGMENTS)
        .map(|i| (i as f32 / RADIAL_SEGMENTS as f32) * tau)
        .collect();
    for &(vx, vy) in outline {
        angles.push((vy - origin.1).atan2(vx - origin.0).rem_euclid(tau));
    }
    for &level in &levels {
        for angle in circle_outline_angles(outline, origin, level, origin) {
            angles.push(angle);
        }
    }
    angles.sort_by(f32::total_cmp);
    angles.dedup_by(|a, b| {
        let delta = (*a - *b).abs();
        delta < 1e-5 || tau - delta < 1e-5
    });

    // Keep only rays that actually meet the convex shape (tangent rays
    // included so the silhouette closes); Decal clips the span at the end
    // radius.
    let mut rays: Vec<(f32, f32, f32, f32, f32)> = Vec::new(); // angle, dir, near, far
    for angle in angles {
        let (sx, sy) = (angle.cos(), angle.sin());
        let Some((near, orig_far)) = ray_outline_span(outline, origin, (sx, sy), false) else {
            continue;
        };
        let (mut near, mut far) = (near, orig_far);
        if spread == GradientSpread::Decal {
            // Keep the closing rays that meet the Decal cap (near == radius)
            // so the cap outline is not left open; only drop rays whose entry
            // lies outside the cap circle.
            if near > radius + 1e-4 {
                continue;
            }
            far = far.min(radius);
            if near > far {
                near = far;
            }
        }
        if far + 1e-5 < near {
            continue;
        }
        if near < 0.0 {
            near = 0.0;
        }
        rays.push((angle, sx, sy, near, far));
    }
    if rays.len() < 2 {
        return Vec::new();
    }

    // Order the rays along the covered visual arc by cutting at the largest
    // angular gap (the outside of the convex shape always leaves a gap > pi).
    let n = rays.len();
    let mut gap_idx = n - 1;
    let mut max_gap = rays[0].0 + tau - rays[n - 1].0;
    for i in 0..n - 1 {
        let gap = rays[i + 1].0 - rays[i].0;
        if gap > max_gap {
            max_gap = gap;
            gap_idx = i;
        }
    }
    let mut ordered: Vec<&(f32, f32, f32, f32, f32)> = Vec::with_capacity(n);
    for k in 0..n {
        ordered.push(&rays[(gap_idx + 1 + k) % n]);
    }

    let eps = 1e-3f32;
    let crit_ts: Vec<f32> = levels.iter().map(|&r| r / radius).collect();
    let snap_tol = eps / radius;
    let snap_ts = |mut t_a: f32, mut t_b: f32| -> (f32, f32) {
        if t_a > t_b {
            std::mem::swap(&mut t_a, &mut t_b);
        }
        for &c in &crit_ts {
            // A band's outline endpoint can land a rounding error on the
            // wrong side of a critical circle (e.g. period seam or hard
            // stop). Snap the endpoint to the circle when the band actually
            // extends past it, so floor/spread classification and hard-stop
            // limits stay on the correct side.
            if c > t_a && c - t_a <= snap_tol && t_b > c {
                t_a = c;
            }
            if c < t_b && t_b - c <= snap_tol && t_a < c {
                t_b = c;
            }
        }
        (t_a, t_b)
    };
    let mut out = Vec::new();
    for pair in ordered.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let (_, asx, asy, anear, afar) = *a;
        let (_, bsx, bsy, bnear, bfar) = *b;
        let max_near = anear.max(bnear);
        let min_far = afar.min(bfar);
        let inside: Vec<f32> = levels
            .iter()
            .copied()
            .filter(|&r| r >= max_near - eps && r <= min_far + eps)
            .collect();
        let mut ra: Vec<f32> = Vec::with_capacity(inside.len() + 2);
        let mut rb: Vec<f32> = Vec::with_capacity(inside.len() + 2);
        ra.push(anear);
        rb.push(bnear);
        for &r in &inside {
            ra.push(r.clamp(anear, afar));
            rb.push(r.clamp(bnear, bfar));
        }
        ra.push(afar);
        rb.push(bfar);
        for m in 0..ra.len() - 1 {
            let (t_a, t_b) = snap_ts(ra[m].min(rb[m]) / radius, ra[m + 1].max(rb[m + 1]) / radius);
            let color = |r: f32| sample_band(stops, r / radius, t_a, t_b, spread, interp);
            let p_ai = (origin.0 + asx * ra[m], origin.1 + asy * ra[m]);
            let p_ao = (origin.0 + asx * ra[m + 1], origin.1 + asy * ra[m + 1]);
            let p_bi = (origin.0 + bsx * rb[m], origin.1 + bsy * rb[m]);
            let p_bo = (origin.0 + bsx * rb[m + 1], origin.1 + bsy * rb[m + 1]);
            let c_ai = color(ra[m]);
            let c_ao = color(ra[m + 1]);
            let c_bi = color(rb[m]);
            let c_bo = color(rb[m + 1]);
            for (p, c) in [
                (p_ai, c_ai),
                (p_ao, c_ao),
                (p_bo, c_bo),
                (p_ai, c_ai),
                (p_bo, c_bo),
                (p_bi, c_bi),
            ] {
                out.push(GradientVertex {
                    x: p.0,
                    y: p.1,
                    color: c,
                });
            }
        }
    }
    out
}

/// Nearest distance from `p` to the segment `a..b`.
fn point_segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-12 {
        return (p.0 - a.0).hypot(p.1 - a.1);
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
    (p.0 - (a.0 + dx * t)).hypot(p.1 - (a.1 + dy * t))
}

/// Build a triangle list for a radial gradient clipped to `rect` with
/// per-corner radii `[TL, TR, BR, BL]`.
///
/// Concentric radials build polar rings at stop radii, hard-stop seams,
/// tiled period/mirror boundaries, the Decal cap and the outline; focal
/// radials dispatch to the dense focal mesh. See the module docs for the
/// approximations involved.
pub fn radial_mesh(rect: Rect, radii: [f32; 4], gradient: &RadialGradient) -> Vec<GradientVertex> {
    if !positive_finite(rect.width)
        || !positive_finite(rect.height)
        || gradient.stops.is_empty()
        || !gradient.radius.is_finite()
        || gradient.radius < 0.0
    {
        return Vec::new();
    }
    // tiny-skia classification gates degenerate geometries (near-equal
    // radii at coincident centres, sub-threshold radii, ...); a valid
    // focal gradient may legitimately have end radius 0.
    match radial_geom(gradient).0 {
        RadialKind::Invalid => return Vec::new(),
        RadialKind::HardRing => {
            // Rebuild as a simple radial with tiny-skia's synthetic
            // hard-ring stops so the concentric mesh emits the hard
            // edge at the end radius.
            let first = gradient.stops[0];
            let last = gradient.stops[gradient.stops.len() - 1];
            let synthetic = RadialGradient {
                center: focal_point(gradient),
                radius: gradient.radius,
                focal_radius: 0.0,
                focal_center: focal_point(gradient),
                spread: GradientSpread::Pad,
                interp: gradient.interp,
                stops: vec![
                    GradientStop {
                        offset: 0.0,
                        color: first.color,
                    },
                    GradientStop {
                        offset: 1.0,
                        color: first.color,
                    },
                    GradientStop {
                        offset: 1.0,
                        color: last.color,
                    },
                ],
                dither: gradient.dither,
            };
            return radial_mesh(rect, radii, &synthetic);
        }
        _ => {}
    }
    if !positive_finite(gradient.radius) && gradient.focal_radius <= 0.0 {
        return Vec::new();
    }
    // F-061: focal radials don't factor around the end center, so the
    // concentric ring mesh would skew. Build a dense polar mesh around the
    // focal point instead: when the focal point is inside the shape rings
    // sit on every stop, hard seam, tiled period/mirror boundary and the
    // Decal cap, so colours come from the band-aware sampler; an outside
    // focal point with a nested start circle uses focal-origin rings,
    // and only the remaining configurations fall back to a rect-centre fan.
    if gradient.focal_radius > 0.0 {
        return radial_mesh_focal(rect, radii, gradient);
    }
    let outline = rounded_rect_outline(rect, radii);
    if outline.len() < 3 {
        return Vec::new();
    }

    // Off-shape centre: build the polar mesh around the true gradient centre
    // so rings sit on the gradient's own circles and chords clip to the
    // convex outline.
    let origin = gradient.center;
    if !point_in_convex(&outline, origin.0, origin.1) {
        return radial_mesh_off_center(gradient, &outline);
    }

    // Critical radii: rings at every stop radius, hard seam, tiled period /
    // mirror boundary and the Decal cap. Pad spread reaches the outline so
    // the outline ring reuses the last stop colour beyond the gradient
    // radius. Repeat/Reflect add the critical radii of every period the
    // outline reaches. Rings at or beyond the farthest outline hit collapse
    // onto the final outline ring (zero-area bands) and are dropped; Decal
    // likewise stops at the gradient radius, so rings beyond that cap are dead.
    let offsets = radial_subdivided_offsets(&gradient.stops, gradient.interp);
    let max_dist = outline
        .iter()
        .map(|&(vx, vy)| (vx - origin.0).hypot(vy - origin.1))
        .fold(0.0f32, f32::max);
    let periods: i64 = if matches!(gradient.spread, GradientSpread::Pad | GradientSpread::Decal) {
        1
    } else {
        let p = (max_dist / gradient.radius).ceil();
        if p.is_finite() && p <= MAX_SPREAD_PERIODS {
            p as i64
        } else {
            // Pathological ratio: fall back to one period of rings (the
            // wrapped per-vertex colours still alias, but bounded).
            1
        }
    };
    let mut all_radii: Vec<(f32, f32)> = Vec::new();
    for k in 0..periods {
        let kf = k as f32;
        if matches!(
            gradient.spread,
            GradientSpread::Repeat | GradientSpread::Reflect
        ) {
            // A period boundary must be a ring even when no stop sits at
            // t=1; otherwise one band straddles two periods and the band's
            // spread mapping is wrong (or loses the hard tile seam).
            all_radii.push(((kf + 1.0) * gradient.radius, kf + 1.0));
        }
        for &off in &offsets {
            if off > 0.0 {
                all_radii.push(((kf + off) * gradient.radius, kf + off));
            }
            if gradient.spread == GradientSpread::Reflect && off > 0.0 && off < 1.0 {
                let mirror_t = kf + 1.0 - off;
                all_radii.push((mirror_t * gradient.radius, mirror_t));
            }
        }
    }
    if gradient.spread == GradientSpread::Decal {
        all_radii.push((gradient.radius, 1.0));
    }
    all_radii.sort_by(|a, b| a.0.total_cmp(&b.0));
    let keep_radius = if gradient.spread == GradientSpread::Decal {
        max_dist.min(gradient.radius)
    } else {
        max_dist
    };
    let mut stop_radii: Vec<(f32, f32)> = Vec::with_capacity(all_radii.len());
    for (radius, t) in all_radii {
        if radius > 1e-4
            && radius <= keep_radius
            && stop_radii
                .last()
                .is_none_or(|&(x, _)| (radius - x).abs() >= 1e-4)
        {
            stop_radii.push((radius, t));
        }
    }

    // Uniform angular samples, every outline vertex (so the boundary ring
    // is the exact outline polyline) and every critical circle / outline
    // crossing: a stop or period ring that meets an outline edge gets a ray
    // right at the crossing so its clamped vertex never straddles a hard
    // seam across a sector.
    let mut angles: Vec<f32> = (0..RADIAL_SEGMENTS)
        .map(|i| (i as f32 / RADIAL_SEGMENTS as f32) * std::f32::consts::TAU)
        .collect();
    for &(vx, vy) in &outline {
        angles.push(
            (vy - origin.1)
                .atan2(vx - origin.0)
                .rem_euclid(std::f32::consts::TAU),
        );
    }
    for &(radius, _) in &stop_radii {
        for angle in circle_outline_angles(&outline, origin, radius, origin) {
            angles.push(angle);
        }
    }
    angles.sort_by(f32::total_cmp);
    angles.dedup_by(|a, b| {
        let delta = (*a - *b).abs();
        delta < 1e-5 || std::f32::consts::TAU - delta < 1e-5
    });

    let mut rays: Vec<(f32, f32, f32)> = Vec::with_capacity(angles.len());
    for angle in angles {
        let (sx, sy) = (angle.cos(), angle.sin());
        let distance = ray_outline_distance(&outline, origin, (sx, sy)).unwrap_or(0.0);
        rays.push((sx, sy, distance));
    }

    let samples = rays.len();
    let mut rings: Vec<Vec<(f32, f32)>> = Vec::with_capacity(stop_radii.len() + 2);
    let mut ring_ts: Vec<f32> = Vec::with_capacity(stop_radii.len() + 2);
    rings.push(vec![origin; samples]);
    ring_ts
        .push((origin.0 - gradient.center.0).hypot(origin.1 - gradient.center.1) / gradient.radius);
    for &(radius, t) in &stop_radii {
        rings.push(
            rays.iter()
                .map(|&(sx, sy, limit)| {
                    let r = radius.min(limit);
                    (origin.0 + sx * r, origin.1 + sy * r)
                })
                .collect(),
        );
        ring_ts.push(t);
    }
    // Decal (F-042): geometry stops at the gradient radius (hard
    // edge); Pad/Repeat/Reflect extend to the outline.
    let outline_cap = if gradient.spread == GradientSpread::Decal {
        gradient.radius
    } else {
        f32::INFINITY
    };
    rings.push(
        rays.iter()
            .map(|&(sx, sy, r)| {
                let r = r.min(outline_cap);
                (origin.0 + sx * r, origin.1 + sy * r)
            })
            .collect(),
    );
    // The final outline ring spans (possibly) several stops, so it has no
    // stop-side boundary of its own. `INFINITY` keeps interior sampling on
    // the plain Pad ramp; low-side seam limiting still applies at ring_ts.
    ring_ts.push(f32::INFINITY);

    let stops = &gradient.stops;
    let interp = gradient.interp;
    let spread = gradient.spread;
    let mut out = Vec::new();
    for (idx, pair) in rings.windows(2).enumerate() {
        let (inner, outer) = (&pair[0], &pair[1]);
        let (lo, hi) = (ring_ts[idx], ring_ts[idx + 1]);
        let color_at = |x: f32, y: f32| {
            let t_raw = (x - gradient.center.0).hypot(y - gradient.center.1) / gradient.radius;
            if t_raw < lo - 1e-4 || (hi.is_finite() && t_raw > hi + 1e-4) {
                // A clamped ring can fold past a band where the gradient
                // circle crosses the outline; sample such vertices at
                // their true parameter instead of clamping them.
                sample_stops_interp(stops, t_raw, spread, interp)
            } else {
                sample_band(stops, t_raw, lo, hi, spread, interp)
            }
        };
        for i in 0..samples {
            let j = (i + 1) % samples;
            let p00 = inner[i];
            let p01 = inner[j];
            let p10 = outer[i];
            let p11 = outer[j];
            for (x, y) in [p00, p10, p11, p00, p11, p01] {
                out.push(GradientVertex {
                    x,
                    y,
                    color: color_at(x, y),
                });
            }
        }
    }
    out
}
