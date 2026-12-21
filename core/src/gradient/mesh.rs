//! Gradient mesh generation and projective helpers, split
//! from `gradient.rs` (WP-19 pure move). Sampling lives in
//! the parent module.

use super::*;

mod radial;

pub use radial::radial_mesh;

/// Sample one mesh band `[t_a, t_b]` of a spread (Repeat/Reflect) gradient
/// at raw parameter `t_raw` (F-020 seam rule): the parameter is clamped to
/// the band, then unwrapped into that band's own period -- so a vertex on
/// a period boundary carries the *left* band's last colour in the left
/// band and the *right* band's first colour in the right band, and a hard
/// tile seam stays hard. Inside one band the local parameter is affine,
/// so vertex interpolation is exact.
/// Stop offsets plus quarter subdivisions inside segments whose
/// endpoint alphas differ (F-059): mesh vertex interpolation is
/// straight between vertices, so subdividing alpha-varying bands
/// keeps the GPU-interpolated color near the premultiplied ramp
/// (exact at stops and at subdivision points). Opaque ramps return
/// the plain offsets (premul == straight there).
fn alpha_subdivided_offsets(stops: &[GradientStop], interp: crate::color::InterpSpace) -> Vec<f32> {
    let subdivide_all = interp != crate::color::InterpSpace::Srgb;
    let mut out = Vec::with_capacity(stops.len());
    for (i, s) in stops.iter().enumerate() {
        let off = if s.offset.is_finite() {
            s.offset.clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(off);
        if let Some(next) = stops.get(i + 1) {
            if subdivide_all || (s.color.a - next.color.a).abs() > 1e-6 {
                let noff = if next.offset.is_finite() {
                    next.offset.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                for f in [0.25f32, 0.5, 0.75] {
                    out.push(off + (noff - off) * f);
                }
            }
        }
    }
    out
}

/// Stop offsets with quarter subdivisions inside every stop segment,
/// regardless of alpha or interpolation space. Radial and focal ramps run
/// through `dist/radius` or the conic parameter, which is nonlinear in
/// Cartesian space, so extra rings keep triangle interpolation close to the
/// per-pixel ramp even for fully opaque stops. (Linear bands are affine in
/// the parameter and only need the alpha subdivisions from
/// [`alpha_subdivided_offsets`].)
fn radial_subdivided_offsets(
    stops: &[GradientStop],
    interp: crate::color::InterpSpace,
) -> Vec<f32> {
    let mut out = alpha_subdivided_offsets(stops, interp);
    for i in 0..stops.len().saturating_sub(1) {
        let a = if stops[i].offset.is_finite() {
            stops[i].offset.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let b = if stops[i + 1].offset.is_finite() {
            stops[i + 1].offset.clamp(0.0, 1.0)
        } else {
            0.0
        };
        for f in [0.25f32, 0.5, 0.75] {
            out.push(a + (b - a) * f);
        }
    }
    out
}

fn sample_band(
    stops: &[GradientStop],
    t_raw: f32,
    t_a: f32,
    t_b: f32,
    spread: GradientSpread,
    interp: crate::color::InterpSpace,
) -> Color {
    if stops.is_empty() {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    }
    let (t_a, t_b) = if t_a <= t_b { (t_a, t_b) } else { (t_b, t_a) };
    // Non-finite positions fall back to the band's low edge, keeping the
    // output deterministic instead of letting a NaN leak through `clamp`.
    let tc = if t_raw.is_finite() {
        t_raw.clamp(t_a, t_b)
    } else {
        t_a
    };
    let k = t_a.floor();
    let (local, increasing) = match spread {
        // Decal geometry is clipped to the [0, 1] cap before reaching a
        // band, so its bands stay inside the domain and clamp like Pad at
        // the cap instead of painting past the gradient radius.
        GradientSpread::Pad | GradientSpread::Decal => (tc, true),
        GradientSpread::Repeat => (tc - k, true),
        GradientSpread::Reflect => {
            if k.rem_euclid(2.0) == 0.0 {
                (tc - k, true)
            } else {
                ((k + 1.0) - tc, false)
            }
        }
    };
    // At a tessellation band edge, evaluate the limit from *inside* the
    // band. A hard stop sits at the shared edge; without this, both bands
    // sample the seam's first stop and smear its colour across the
    // following band. Reflect's odd periods run the local ramp backwards,
    // so their edge side swaps.
    if tc <= t_a {
        if increasing {
            sample_stops_right(stops, local, interp)
        } else {
            sample_stops_left(stops, local, interp)
        }
    } else if tc >= t_b {
        if increasing {
            sample_stops_left(stops, local, interp)
        } else {
            sample_stops_right(stops, local, interp)
        }
    } else {
        sample_stops_interp(stops, local, GradientSpread::Pad, interp)
    }
}

/// Spread-aware linear mesh (Repeat/Reflect): clip the outline into bands
/// at every period boundary `k`, `k + offset` (and `k + 1 - offset` for
/// Reflect, where the wrapped parameter runs backwards in odd periods).
/// Vertex colours come from [`sample_band`] (see its seam rule).
fn linear_mesh_spread(
    base: &[(f32, f32)],
    gradient: &LinearGradient,
    dx: f32,
    dy: f32,
    len_sq: f32,
) -> Vec<GradientVertex> {
    let mut out = Vec::new();
    let mut t_min = f32::INFINITY;
    let mut t_max = f32::NEG_INFINITY;
    for &(x, y) in base {
        let t = ((x - gradient.start.0) * dx + (y - gradient.start.1) * dy) / len_sq;
        if t < t_min {
            t_min = t;
        }
        if t > t_max {
            t_max = t;
        }
    }
    // B2#3: absolute t matters too -- at |t| ~ 1e12 the f32 period
    // bounds lose all precision even though the span is small.
    if !t_min.is_finite()
        || !t_max.is_finite()
        || t_max - t_min > MAX_SPREAD_PERIODS
        || t_min.abs() > MAX_SPREAD_PERIODS
        || t_max.abs() > MAX_SPREAD_PERIODS
    {
        push_fan(&mut out, base, |x, y| sample_linear(gradient, x, y));
        return out;
    }

    let offsets = alpha_subdivided_offsets(&gradient.stops, gradient.interp);

    let mut bounds: Vec<f32> = Vec::new();
    let (k_min, k_max) = (t_min.floor() as i64, t_max.ceil() as i64);
    for k in k_min..=k_max {
        let kf = k as f32;
        bounds.push(kf);
        for &off in &offsets {
            if off > 0.0 && off < 1.0 {
                bounds.push(kf + off);
                if gradient.spread == GradientSpread::Reflect {
                    bounds.push(kf + 1.0 - off);
                }
            }
        }
        bounds.push(kf + 1.0);
    }
    bounds.sort_by(f32::total_cmp);

    let start_dot = gradient.start.0 * dx + gradient.start.1 * dy;
    for band in bounds.windows(2) {
        let (t0, t1) = (band[0], band[1]);
        if t1 - t0 <= 1e-6 {
            continue;
        }
        let mut poly = clip_half_plane(base, dx, dy, start_dot + t0 * len_sq);
        poly = clip_half_plane(&poly, -dx, -dy, -(start_dot + t1 * len_sq));
        if poly.len() < 3 {
            continue;
        }
        let (stops, spread) = (&gradient.stops, gradient.spread);
        push_fan(&mut out, &poly, |x, y| {
            let t_raw = ((x - gradient.start.0) * dx + (y - gradient.start.1) * dy) / len_sq;
            sample_band(stops, t_raw, t0, t1, spread, gradient.interp)
        });
    }
    out
}

/// Build a triangle list for a linear gradient clipped to `rect` with
/// per-corner radii `[TL, TR, BR, BL]`.
pub fn linear_mesh(rect: Rect, radii: [f32; 4], gradient: &LinearGradient) -> Vec<GradientVertex> {
    if !positive_finite(rect.width) || !positive_finite(rect.height) || gradient.stops.is_empty() {
        return Vec::new();
    }
    let base = rounded_rect_outline(rect, radii);
    if base.len() < 3 {
        return Vec::new();
    }

    let dx = gradient.end.0 - gradient.start.0;
    let dy = gradient.end.1 - gradient.start.1;
    let len_sq = dx * dx + dy * dy;
    let mut out = Vec::new();

    if len_sq < 1e-10 {
        // D-17: zero-length gradient (start == end) paints nothing,
        // like a zero-radius radial. Previously this flat-painted
        // stops[0] (array order, not even offset order).
        return Vec::new();
    }

    // Repeat/Reflect tile the ramp beyond [0, 1]: bands are clipped at
    // every period boundary and stop offset in the shape's parameter
    // extent, and vertex colours come from the spread-aware sampler.
    if matches!(
        gradient.spread,
        GradientSpread::Repeat | GradientSpread::Reflect
    ) {
        return linear_mesh_spread(&base, gradient, dx, dy, len_sq);
    }

    // Interior stop boundaries split the ramp into affine bands. Duplicate
    // offsets collapse into one boundary (hard stop keeps the first colour at
    // the seam, matching `sample_stops`).
    let mut bounds: Vec<f32> = Vec::with_capacity(gradient.stops.len() + 2);
    bounds.push(0.0);
    for stop in &gradient.stops {
        let offset = if stop.offset.is_finite() {
            stop.offset.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if offset > 0.0 && offset < 1.0 && !bounds.iter().any(|&b| (b - offset).abs() < 1e-6) {
            bounds.push(offset);
        }
    }
    // F-059: subdivide alpha-varying segments so straight vertex
    // interpolation tracks the premultiplied ramp.
    for off in alpha_subdivided_offsets(&gradient.stops, gradient.interp) {
        if off > 0.0 && off < 1.0 && !bounds.iter().any(|&b| (b - off).abs() < 1e-6) {
            bounds.push(off);
        }
    }
    bounds.push(1.0);
    bounds.sort_by(f32::total_cmp);

    let start_dot = gradient.start.0 * dx + gradient.start.1 * dy;
    for band in bounds.windows(2) {
        let (t0, t1) = (band[0], band[1]);
        if t1 - t0 <= 1e-6 {
            continue;
        }
        // t >= t0 and t <= t1 are two half-planes perpendicular to d.
        let mut poly = clip_half_plane(&base, dx, dy, start_dot + t0 * len_sq);
        poly = clip_half_plane(&poly, -dx, -dy, -(start_dot + t1 * len_sq));
        if poly.len() < 3 {
            continue;
        }
        let stops = &gradient.stops;
        let interp = gradient.interp;
        push_fan(&mut out, &poly, |x, y| {
            let t_raw = ((x - gradient.start.0) * dx + (y - gradient.start.1) * dy) / len_sq;
            sample_stops_band(stops, t_raw, t0, t1, interp)
        });
    }
    // Pad spread: the regions before the first stop and after the last stop
    // keep their edge colour instead of staying unpainted (tiny-skia's
    // `SpreadMode::Pad`). `sample_linear` clamps, so reusing it paints the
    // clamped colour everywhere outside [0, 1]. Decal (F-042) drops
    // these outer regions entirely -- nothing paints outside [0, 1].
    if gradient.spread == GradientSpread::Pad {
        let after = clip_half_plane(&base, dx, dy, start_dot + len_sq);
        if after.len() >= 3 {
            push_fan(&mut out, &after, |x, y| sample_linear(gradient, x, y));
        }
        let before = clip_half_plane(&base, -dx, -dy, -start_dot);
        if before.len() >= 3 {
            push_fan(&mut out, &before, |x, y| sample_linear(gradient, x, y));
        }
    }
    out
}

/// Build a triangle list for a sweep (conic) gradient clipped to `rect`.
///
/// Sweep colour is affine in the **angle**, not in position, so a plain
/// vertex-colour triangle cannot be exact. The mesh is therefore built in
/// polar space: rays are emitted at every stop boundary and at a fixed
/// angular resolution, and the region between the near/far outline hits of
/// consecutive rays is triangulated. Stop boundaries land exactly on mesh
/// edges, and the colour on each side is sampled just inside its own band so
/// hard stops stay hard.
pub fn sweep_mesh(rect: Rect, radii: [f32; 4], gradient: &SweepGradient) -> Vec<GradientVertex> {
    if !positive_finite(rect.width)
        || !positive_finite(rect.height)
        || gradient.stops.is_empty()
        || !gradient.center.0.is_finite()
        || !gradient.center.1.is_finite()
        || !gradient.start_angle.is_finite()
        || !gradient.end_angle.is_finite()
    {
        return Vec::new();
    }
    let outline = rounded_rect_outline(rect, radii);
    if outline.len() < 3 {
        return Vec::new();
    }

    let delta = gradient.end_angle - gradient.start_angle;
    if !delta.is_finite() {
        return Vec::new();
    }
    // A non-positive or sub-epsilon sweep has no angular domain: the
    // reference field paints the first stop (vello's degenerate handling),
    // so emit a solid fan.
    if delta <= MIN_SWEEP_ARC {
        let color = super::canonical_straight(gradient.stops[0].color);
        let mut out = Vec::new();
        push_fan(&mut out, &outline, |_, _| color);
        return out;
    }

    let origin = gradient.center;
    let inside = point_in_convex(&outline, origin.0, origin.1);

    let mut angles: Vec<f32> = (0..SWEEP_SEGMENTS)
        .map(|i| (i as f32 / SWEEP_SEGMENTS as f32) * std::f32::consts::TAU)
        .collect();
    for &(vx, vy) in &outline {
        angles.push(
            (vy - origin.1)
                .atan2(vx - origin.0)
                .rem_euclid(std::f32::consts::TAU),
        );
    }
    // Stop boundaries and the sweep seam must be mesh edges, otherwise a
    // hard stop would be smeared across one angular sector.
    angles.push(0.0);
    angles.push(std::f32::consts::TAU);
    for stop in &gradient.stops {
        let offset = if stop.offset.is_finite() {
            stop.offset.clamp(0.0, 1.0)
        } else {
            0.0
        };
        angles.push((gradient.start_angle + offset * delta).rem_euclid(std::f32::consts::TAU));
    }
    angles.sort_by(f32::total_cmp);
    angles.dedup_by(|a, b| (*a - *b).abs() < 1e-6);

    let mut rays: Vec<(f32, f32, f32)> = Vec::with_capacity(angles.len());
    for angle in angles {
        let (sx, sy) = (angle.cos(), angle.sin());
        if let Some((near, far)) = ray_outline_span(&outline, origin, (sx, sy), inside) {
            if far > near + 1e-6 {
                rays.push((angle, near, far));
            }
        }
    }
    if rays.len() < 2 {
        return Vec::new();
    }

    let mut out = Vec::new();
    for pair in rays.windows(2) {
        let (a0, n0, f0) = pair[0];
        let (a1, n1, f1) = pair[1];
        // Angular sector width in t-space; keep the inward nudge smaller
        // than the sector so a one-pixel stop band cannot be skipped.
        let width = (a1 - a0) / delta;
        let eps = (width * 0.25).min(1e-5);
        let t0 = sweep_position(gradient, a0) + eps;
        let t1 = sweep_position(gradient, a1) - eps;
        let c0 = sample_stops_interp(&gradient.stops, t0, GradientSpread::Pad, gradient.interp);
        let c1 = sample_stops_interp(&gradient.stops, t1, GradientSpread::Pad, gradient.interp);

        let p00 = (origin.0 + a0.cos() * n0, origin.1 + a0.sin() * n0);
        let p01 = (origin.0 + a0.cos() * f0, origin.1 + a0.sin() * f0);
        let p10 = (origin.0 + a1.cos() * n1, origin.1 + a1.sin() * n1);
        let p11 = (origin.0 + a1.cos() * f1, origin.1 + a1.sin() * f1);

        if n0 <= 1e-6 && n1 <= 1e-6 {
            // Interior centre: the quad degenerates to a triangle.
            out.push(GradientVertex {
                x: p00.0,
                y: p00.1,
                color: c0,
            });
            out.push(GradientVertex {
                x: p01.0,
                y: p01.1,
                color: c0,
            });
            out.push(GradientVertex {
                x: p11.0,
                y: p11.1,
                color: c1,
            });
        } else {
            out.push(GradientVertex {
                x: p00.0,
                y: p00.1,
                color: c0,
            });
            out.push(GradientVertex {
                x: p01.0,
                y: p01.1,
                color: c0,
            });
            out.push(GradientVertex {
                x: p11.0,
                y: p11.1,
                color: c1,
            });
            out.push(GradientVertex {
                x: p00.0,
                y: p00.1,
                color: c0,
            });
            out.push(GradientVertex {
                x: p11.0,
                y: p11.1,
                color: c1,
            });
            out.push(GradientVertex {
                x: p10.0,
                y: p10.1,
                color: c1,
            });
        }
    }
    out
}

/// Angular resolution of the sweep mesh. 192 rays keep the chord error below
/// a tenth of a pixel at 4K radii and give each hard-stop band several
/// triangles without exploding the vertex count.
const SWEEP_SEGMENTS: usize = 192;

/// Sweeps narrower than this are treated as degenerate. It sits just above
/// tiny-skia's own degree-based degenerate threshold (< 6e-5 deg), so the
/// software backend can substitute a solid first-stop shader instead of
/// letting tiny-skia's special hard-stop fallback diverge from the mesh.
pub const MIN_SWEEP_ARC: f32 = 1e-6;

/// Clamp per-corner radii to the panel, matching the glass SDF contract.
fn clamped_radii(rect: Rect, radii: [f32; 4]) -> [f32; 4] {
    let fit = rect.width.min(rect.height).abs() * 0.5;
    radii.map(|r| {
        if r.is_finite() {
            r.max(0.0).min(fit)
        } else {
            0.0
        }
    })
}

/// Smallest homogeneous `w` a projected mesh keeps. Values at or below the
/// horizon have no finite screen image; the batcher uses the same constant.
pub const MIN_PROJECTED_W: f32 = 1e-4;

/// Cap on projected coordinates, matching the batcher's path projection.
const MAX_PROJECTED_COORD: f32 = 1e7;

/// Affine coefficients of a 4x4 transform restricted to the `z = 0` plane.
///
/// Returns `[sx, ky, kx, sy, tx, ty]` in the same row order as
/// `tiny_skia::Transform::from_row`:
/// `x' = sx*x + kx*y + tx`, `y' = ky*x + sy*y + ty`.
/// `None` means the transform has no finite affine image at `z = 0`
/// (projective term present, or `w == 0`).
pub fn affine_row_transform(transform: &[f32; 16]) -> Option<[f32; 6]> {
    // B2#11: NaN entries compare false against the epsilon tests
    // below and would leak NaN vertices.
    if !transform.iter().all(|v| v.is_finite()) {
        return None;
    }
    if transform[3].abs() > 1e-6 || transform[7].abs() > 1e-6 {
        return None;
    }
    let w = transform[15];
    if !w.is_finite() || w.abs() <= 1e-6 {
        return None;
    }
    let inv_w = 1.0 / w;
    Some([
        transform[0] * inv_w,
        transform[1] * inv_w,
        transform[4] * inv_w,
        transform[5] * inv_w,
        transform[12] * inv_w,
        transform[13] * inv_w,
    ])
}

/// Homography of the `z = 0` plane, in column-major 4x4 order.
pub fn plane_homography(transform: &[f32; 16]) -> [[f32; 3]; 3] {
    [
        [transform[0], transform[4], transform[12]],
        [transform[1], transform[5], transform[13]],
        [transform[3], transform[7], transform[15]],
    ]
}

/// Inverse of [`plane_homography`], if it is invertible.
///
/// Software uses this to evaluate analytical gradients per pixel under a
/// true projective transform (the path mask supplies coverage, the inverse
/// homography supplies local paint coordinates).
pub fn inverse_homography(transform: &[f32; 16]) -> Option<[[f32; 3]; 3]> {
    let h = plane_homography(transform);
    // f64 keeps the per-pixel inverse stable for large canvases.
    let a = h[0][0] as f64;
    let b = h[0][1] as f64;
    let c = h[0][2] as f64;
    let d = h[1][0] as f64;
    let e = h[1][1] as f64;
    let f = h[1][2] as f64;
    let g = h[2][0] as f64;
    let i = h[2][1] as f64;
    let j = h[2][2] as f64;

    let det = a * (e * j - f * i) - b * (d * j - f * g) + c * (d * i - e * g);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let out = [
        [
            (e * j - f * i) * inv,
            (c * i - b * j) * inv,
            (b * f - c * e) * inv,
        ],
        [
            (f * g - d * j) * inv,
            (a * j - c * g) * inv,
            (c * d - a * f) * inv,
        ],
        [
            (d * i - e * g) * inv,
            (b * g - a * i) * inv,
            (a * e - b * d) * inv,
        ],
    ];
    Some(out.map(|row| row.map(|v| v as f32)))
}

/// Map a screen point back to local paint coordinates through `inverse`.
pub fn inverse_project(inverse: &[[f32; 3]; 3], x: f32, y: f32) -> Option<(f32, f32)> {
    let hx = inverse[0][0] * x + inverse[0][1] * y + inverse[0][2];
    let hy = inverse[1][0] * x + inverse[1][1] * y + inverse[1][2];
    let w = inverse[2][0] * x + inverse[2][1] * y + inverse[2][2];
    if !hx.is_finite() || !hy.is_finite() || !w.is_finite() || w.abs() < 1e-9 {
        return None;
    }
    Some((hx / w, hy / w))
}

/// Project a convex local outline (closed polygon) through `transform`.
///
/// Edges that cross the horizon are clipped in homogeneous space before the
/// perspective divide, so the result never wraps around the screen. Returns
/// an empty polygon when the whole shape is behind the camera.
pub fn project_outline(points: &[(f32, f32)], transform: &[f32; 16]) -> Vec<(f32, f32)> {
    if points.len() < 3 {
        return Vec::new();
    }
    let mut hom = Vec::with_capacity(points.len());
    for &(x, y) in points {
        let hx = transform[0] * x + transform[4] * y + transform[12];
        let hy = transform[1] * x + transform[5] * y + transform[13];
        let w = transform[3] * x + transform[7] * y + transform[15];
        if !hx.is_finite() || !hy.is_finite() || !w.is_finite() {
            return Vec::new();
        }
        hom.push((hx, hy, w));
    }

    const EPS: f32 = MIN_PROJECTED_W;
    let mut clipped = Vec::with_capacity(hom.len() + 4);
    for i in 0..hom.len() {
        let cur = hom[i];
        let prev = hom[(i + hom.len() - 1) % hom.len()];
        let cur_in = cur.2 >= EPS;
        let prev_in = prev.2 >= EPS;
        if cur_in != prev_in {
            let t = (EPS - prev.2) / (cur.2 - prev.2);
            clipped.push((
                prev.0 + (cur.0 - prev.0) * t,
                prev.1 + (cur.1 - prev.1) * t,
                EPS,
            ));
        }
        if cur_in {
            clipped.push(cur);
        }
    }

    clipped
        .into_iter()
        .map(|(hx, hy, w)| {
            let inv = 1.0 / w;
            (
                (hx * inv).clamp(-MAX_PROJECTED_COORD, MAX_PROJECTED_COORD),
                (hy * inv).clamp(-MAX_PROJECTED_COORD, MAX_PROJECTED_COORD),
            )
        })
        .collect()
}

/// Project a local point through `transform`; `None` when it has no finite
/// image (behind/at the horizon, or non-finite input).
pub fn project_point(transform: &[f32; 16], x: f32, y: f32) -> Option<(f32, f32)> {
    let hx = transform[0] * x + transform[4] * y + transform[12];
    let hy = transform[1] * x + transform[5] * y + transform[13];
    let w = transform[3] * x + transform[7] * y + transform[15];
    if !hx.is_finite() || !hy.is_finite() || !w.is_finite() || w < MIN_PROJECTED_W {
        return None;
    }
    let inv = 1.0 / w;
    Some((
        (hx * inv).clamp(-MAX_PROJECTED_COORD, MAX_PROJECTED_COORD),
        (hy * inv).clamp(-MAX_PROJECTED_COORD, MAX_PROJECTED_COORD),
    ))
}

/// Build a triangle list for a gradient whose local mesh is mapped by a node
/// transform.
///
/// Affine transforms are applied vertex-by-vertex: affine maps preserve
/// barycentric interpolation, so the banded mesh stays exact. Projective
/// transforms subdivide the local triangles first (colour is affine in local
/// space, not in screen space), then clip every homogeneous triangle against
/// the horizon and divide by `w`.
pub fn transformed_mesh(
    rect: Rect,
    radii: [f32; 4],
    gradient: &Gradient,
    transform: &[f32; 16],
) -> Vec<GradientVertex> {
    let mesh = match gradient {
        Gradient::Linear(lg) => linear_mesh(rect, radii, lg),
        Gradient::Radial(rg) => radial_mesh(rect, radii, rg),
        Gradient::Sweep(sg) => sweep_mesh(rect, radii, sg),
    };
    if mesh.is_empty() {
        return Vec::new();
    }

    if let Some([sx, ky, kx, sy, tx, ty]) = affine_row_transform(transform) {
        return mesh
            .into_iter()
            .map(|v| GradientVertex {
                x: sx * v.x + kx * v.y + tx,
                y: ky * v.x + sy * v.y + ty,
                color: v.color,
            })
            .collect();
    }

    // Projective: subdivide only where `w` varies enough to bend the colour
    // ramp. Interior triangles keep their affine colour; near-horizon
    // triangles are clipped, not extrapolated.
    let mut out = Vec::new();
    let mut split = Vec::new();
    for tri in mesh.as_chunks::<3>().0 {
        // B2#10: reuse one scratch buffer across triangles.
        split.clear();
        subdivide_projective(
            tri[0],
            tri[1],
            tri[2],
            PROJECTIVE_DEPTH,
            transform,
            &mut split,
        );
        for [a, b, c] in split.drain(..) {
            clip_project_triangle(a, b, c, transform, &mut out);
        }
    }
    out
}

/// Maximum local subdivision depth for a projective gradient. Each level
/// splits a triangle into four; the `w` test below stops early for mild
/// perspective, so common tilts stay cheap.
const PROJECTIVE_DEPTH: u8 = 3;

fn lerp_vertex(a: GradientVertex, b: GradientVertex, t: f32) -> GradientVertex {
    let mix = |x: f32, y: f32| x + (y - x) * t;
    GradientVertex {
        x: mix(a.x, b.x),
        y: mix(a.y, b.y),
        color: Color::rgba(
            mix(a.color.r, b.color.r),
            mix(a.color.g, b.color.g),
            mix(a.color.b, b.color.b),
            mix(a.color.a, b.color.a),
        ),
    }
}

fn homogeneous(transform: &[f32; 16], v: GradientVertex) -> (f32, f32, f32, Color) {
    (
        transform[0] * v.x + transform[4] * v.y + transform[12],
        transform[1] * v.x + transform[5] * v.y + transform[13],
        transform[3] * v.x + transform[7] * v.y + transform[15],
        v.color,
    )
}

fn subdivide_projective(
    a: GradientVertex,
    b: GradientVertex,
    c: GradientVertex,
    depth: u8,
    transform: &[f32; 16],
    out: &mut Vec<[GradientVertex; 3]>,
) {
    if depth == 0 || !needs_subdivision(a, b, c, transform) {
        out.push([a, b, c]);
        return;
    }
    let ab = lerp_vertex(a, b, 0.5);
    let bc = lerp_vertex(b, c, 0.5);
    let ca = lerp_vertex(c, a, 0.5);
    subdivide_projective(a, ab, ca, depth - 1, transform, out);
    subdivide_projective(ab, b, bc, depth - 1, transform, out);
    subdivide_projective(ca, bc, c, depth - 1, transform, out);
    subdivide_projective(ab, bc, ca, depth - 1, transform, out);
}

fn needs_subdivision(
    a: GradientVertex,
    b: GradientVertex,
    c: GradientVertex,
    transform: &[f32; 16],
) -> bool {
    let w = [
        homogeneous(transform, a).2,
        homogeneous(transform, b).2,
        homogeneous(transform, c).2,
    ];
    let w_min = w[0].min(w[1]).min(w[2]);
    let w_max = w[0].max(w[1]).max(w[2]);
    if !w_min.is_finite() || !w_max.is_finite() {
        return false;
    }
    // A triangle crossing/behind the horizon is handled by the clip below;
    // subdividing it cannot make it finite.
    if w_min < MIN_PROJECTED_W {
        return false;
    }
    // Colour is affine in local space, so the interpolation error is driven
    // by the relative change of `w` across the triangle (~5% per level).
    (w_max - w_min) > 0.05 * w_min
}

fn clip_project_triangle(
    a: GradientVertex,
    b: GradientVertex,
    c: GradientVertex,
    transform: &[f32; 16],
    out: &mut Vec<GradientVertex>,
) {
    let hom = [
        homogeneous(transform, a),
        homogeneous(transform, b),
        homogeneous(transform, c),
    ];

    // Sutherland-Hodgman against `w >= MIN_PROJECTED_W`.
    let mut clipped: Vec<(f32, f32, f32, Color)> = Vec::with_capacity(4);
    for i in 0..3 {
        let cur = hom[i];
        let prev = hom[(i + 2) % 3];
        let cur_in = cur.2 >= MIN_PROJECTED_W;
        let prev_in = prev.2 >= MIN_PROJECTED_W;
        if cur_in != prev_in {
            let t = (MIN_PROJECTED_W - prev.2) / (cur.2 - prev.2);
            let mix = |x: f32, y: f32| x + (y - x) * t;
            clipped.push((
                mix(prev.0, cur.0),
                mix(prev.1, cur.1),
                MIN_PROJECTED_W,
                Color::rgba(
                    mix(prev.3.r, cur.3.r),
                    mix(prev.3.g, cur.3.g),
                    mix(prev.3.b, cur.3.b),
                    mix(prev.3.a, cur.3.a),
                ),
            ));
        }
        if cur_in {
            clipped.push(cur);
        }
    }

    let projected: Vec<GradientVertex> = clipped
        .into_iter()
        .map(|(hx, hy, w, color)| {
            let inv = 1.0 / w;
            GradientVertex {
                x: (hx * inv).clamp(-MAX_PROJECTED_COORD, MAX_PROJECTED_COORD),
                y: (hy * inv).clamp(-MAX_PROJECTED_COORD, MAX_PROJECTED_COORD),
                color,
            }
        })
        .collect();
    for i in 1..projected.len().saturating_sub(1) {
        out.push(projected[0]);
        out.push(projected[i]);
        out.push(projected[i + 1]);
    }
}

/// Outline polygon of a rect with per-corner radii, in path order.
pub fn rounded_rect_outline(rect: Rect, radii: [f32; 4]) -> Vec<(f32, f32)> {
    let radii = clamped_radii(rect, radii);
    if radii.iter().all(|&r| r <= 0.5) {
        return vec![
            (rect.x, rect.y),
            (rect.x + rect.width, rect.y),
            (rect.x + rect.width, rect.y + rect.height),
            (rect.x, rect.y + rect.height),
        ];
    }
    let mut path = Path2D::new();
    path.add_rounded_rect(rect, radii);
    flatten_contours(&path)
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// Sutherland-Hodgman clip against the half-plane `nx*x + ny*y >= c`.
/// The input is convex (rounded rect / previous half-plane clip), so the
/// output stays convex and is safe to fan-triangulate.
fn clip_half_plane(poly: &[(f32, f32)], nx: f32, ny: f32, c: f32) -> Vec<(f32, f32)> {
    if poly.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(poly.len() + 2);
    // B2#12: NaN distances count as on-plane (inside) instead of
    // poisoning the interpolation ratio.
    let dist = |p: (f32, f32)| {
        let d = nx * p.0 + ny * p.1 - c;
        if d.is_nan() {
            0.0
        } else {
            d
        }
    };
    let mut prev = poly[poly.len() - 1];
    let mut prev_d = dist(prev);
    for &cur in poly {
        let cur_d = dist(cur);
        let prev_in = prev_d >= 0.0;
        let cur_in = cur_d >= 0.0;
        if prev_in != cur_in {
            let denom = prev_d - cur_d;
            let t = if denom.abs() > 1e-12 {
                prev_d / denom
            } else {
                0.0
            };
            out.push((prev.0 + (cur.0 - prev.0) * t, prev.1 + (cur.1 - prev.1) * t));
        }
        if cur_in {
            out.push(cur);
        }
        prev = cur;
        prev_d = cur_d;
    }
    out
}

/// Fan-triangulate a convex polygon with per-vertex colours.
fn push_fan(out: &mut Vec<GradientVertex>, poly: &[(f32, f32)], color: impl Fn(f32, f32) -> Color) {
    if poly.len() < 3 {
        return;
    }
    let first = poly[0];
    let first_color = color(first.0, first.1);
    for i in 1..poly.len() - 1 {
        let (x1, y1) = poly[i];
        let (x2, y2) = poly[i + 1];
        out.push(GradientVertex {
            x: first.0,
            y: first.1,
            color: first_color,
        });
        out.push(GradientVertex {
            x: x1,
            y: y1,
            color: color(x1, y1),
        });
        out.push(GradientVertex {
            x: x2,
            y: y2,
            color: color(x2, y2),
        });
    }
}

/// True when `(x, y)` is inside (or on) the convex polygon `poly`.
fn point_in_convex(poly: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut sign = 0.0f32;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let cross = (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
        if cross.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

/// Distance from `origin` along `dir` to the convex outline, if it hits.
pub(crate) fn ray_outline_distance(
    poly: &[(f32, f32)],
    origin: (f32, f32),
    dir: (f32, f32),
) -> Option<f32> {
    let mut best: Option<f32> = None;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let ex = b.0 - a.0;
        let ey = b.1 - a.1;
        let det = ex * dir.1 - dir.0 * ey;
        if det.abs() < 1e-12 {
            continue;
        }
        let qx = a.0 - origin.0;
        let qy = a.1 - origin.1;
        let t = (ex * qy - ey * qx) / det;
        let u = (dir.0 * qy - dir.1 * qx) / det;
        if t > 0.0 && (-1e-6..=1.0 + 1e-6).contains(&u) {
            best = Some(best.map_or(t, |b| b.max(t)));
        }
    }
    best
}

/// Ray directions from `origin` to every intersection of the level circle
/// (`center`, `radius`) with the convex outline. These angles become extra
/// mesh rays so a critical ring that crosses an outline edge gets a vertex
/// exactly at the crossing instead of clamping across a chord.
fn circle_outline_angles(
    outline: &[(f32, f32)],
    center: (f32, f32),
    radius: f32,
    origin: (f32, f32),
) -> Vec<f32> {
    let mut out = Vec::new();
    let r2 = (radius as f64) * (radius as f64);
    for i in 0..outline.len() {
        let a = outline[i];
        let b = outline[(i + 1) % outline.len()];
        let dx = (b.0 - a.0) as f64;
        let dy = (b.1 - a.1) as f64;
        let fx = (a.0 - center.0) as f64;
        let fy = (a.1 - center.1) as f64;
        let aa = dx * dx + dy * dy;
        if aa <= 1e-18 {
            continue;
        }
        let bb = 2.0 * (fx * dx + fy * dy);
        let cc = fx * fx + fy * fy - r2;
        let disc = bb * bb - 4.0 * aa * cc;
        if disc < 0.0 {
            continue;
        }
        let sq = disc.sqrt();
        for u in [(-bb - sq) / (2.0 * aa), (-bb + sq) / (2.0 * aa)] {
            if (-1e-6..=1.0 + 1e-6).contains(&u) {
                let px = a.0 + (b.0 - a.0) * u as f32;
                let py = a.1 + (b.1 - a.1) * u as f32;
                let (vx, vy) = (px - origin.0, py - origin.1);
                if vx.abs() > 1e-7 || vy.abs() > 1e-7 {
                    out.push(vy.atan2(vx).rem_euclid(std::f32::consts::TAU));
                }
            }
        }
    }
    out.sort_by(f32::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
    out
}

/// Near/far distances from `origin` along `dir` to the convex outline.
///
/// An interior origin sees the far wall (`near = 0`). An exterior origin
/// sees the shape as a chord between the two silhouette hits, which is what
/// a sweep centred outside the panel needs in order to cover it.
fn ray_outline_span(
    poly: &[(f32, f32)],
    origin: (f32, f32),
    dir: (f32, f32),
    inside: bool,
) -> Option<(f32, f32)> {
    let mut near = f32::INFINITY;
    let mut far = f32::NEG_INFINITY;
    let mut hits = 0usize;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let ex = b.0 - a.0;
        let ey = b.1 - a.1;
        let det = ex * dir.1 - dir.0 * ey;
        if det.abs() < 1e-12 {
            continue;
        }
        let qx = a.0 - origin.0;
        let qy = a.1 - origin.1;
        let t = (ex * qy - ey * qx) / det;
        let u = (dir.0 * qy - dir.1 * qx) / det;
        if t >= -1e-6 && (-1e-6..=1.0 + 1e-6).contains(&u) {
            hits += 1;
            near = near.min(t.max(0.0));
            far = far.max(t.max(0.0));
        }
    }
    if inside {
        if hits >= 1 && far.is_finite() {
            return Some((0.0, far));
        }
        None
    } else if hits >= 1 && far.is_finite() && near.is_finite() {
        Some((near, far))
    } else {
        None
    }
}
