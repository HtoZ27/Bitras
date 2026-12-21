//! SIMD flattening kernels (split from `tessellate.rs`,
//! WP-19 pure move).

/// SIMD level, detected once (feature `simd`, F-146/#71).
#[cfg(feature = "simd")]
pub(super) fn simd_level() -> fearless_simd::Level {
    static LEVEL: std::sync::OnceLock<fearless_simd::Level> = std::sync::OnceLock::new();
    *LEVEL.get_or_init(fearless_simd::Level::new)
}

#[cfg(feature = "simd")]
pub(super) fn quad_kernel<S: fearless_simd::Simd>(
    simd: S,
    p0: (f32, f32),
    c: (f32, f32),
    p1: (f32, f32),
    steps: usize,
    first: usize,
) -> ([f32; 8], [f32; 8]) {
    use fearless_simd::f32x8;
    use fearless_simd::prelude::*;
    let t = f32x8::from_fn(simd, |i| (first + i) as f32 / steps as f32);
    let it = f32x8::splat(simd, 1.0) - t;
    let w0 = it * it;
    let w1 = f32x8::splat(simd, 2.0) * it * t;
    let w2 = t * t;
    let px = w0 * f32x8::splat(simd, p0.0)
        + w1 * f32x8::splat(simd, c.0)
        + w2 * f32x8::splat(simd, p1.0);
    let py = w0 * f32x8::splat(simd, p0.1)
        + w1 * f32x8::splat(simd, c.1)
        + w2 * f32x8::splat(simd, p1.1);
    (px.into(), py.into())
}

#[cfg(feature = "simd")]
pub(super) fn cubic_kernel<S: fearless_simd::Simd>(
    simd: S,
    p0: (f32, f32),
    c1: (f32, f32),
    c2: (f32, f32),
    p1: (f32, f32),
    steps: usize,
    first: usize,
) -> ([f32; 8], [f32; 8]) {
    use fearless_simd::f32x8;
    use fearless_simd::prelude::*;
    let t = f32x8::from_fn(simd, |i| (first + i) as f32 / steps as f32);
    let it = f32x8::splat(simd, 1.0) - t;
    let w0 = it * it * it;
    let w1 = f32x8::splat(simd, 3.0) * it * it * t;
    let w2 = f32x8::splat(simd, 3.0) * it * t * t;
    let w3 = t * t * t;
    let px = w0 * f32x8::splat(simd, p0.0)
        + w1 * f32x8::splat(simd, c1.0)
        + w2 * f32x8::splat(simd, c2.0)
        + w3 * f32x8::splat(simd, p1.0);
    let py = w0 * f32x8::splat(simd, p0.1)
        + w1 * f32x8::splat(simd, c1.1)
        + w2 * f32x8::splat(simd, c2.1)
        + w3 * f32x8::splat(simd, p1.1);
    (px.into(), py.into())
}

#[cfg(feature = "simd")]
pub(super) fn conic_kernel<S: fearless_simd::Simd>(
    simd: S,
    p0: (f32, f32),
    c: (f32, f32),
    p1: (f32, f32),
    w_in: f32,
    steps: usize,
    first: usize,
) -> ([f32; 8], [f32; 8]) {
    use fearless_simd::f32x8;
    use fearless_simd::prelude::*;
    let w = if w_in.is_finite() && w_in >= 0.0 {
        w_in
    } else {
        0.0
    };
    let t = f32x8::from_fn(simd, |i| (first + i) as f32 / steps as f32);
    let it = f32x8::splat(simd, 1.0) - t;
    let cw = f32x8::splat(simd, 2.0) * f32x8::splat(simd, w);
    let denom = it * it + cw * it * t + t * t;
    let numx = it * it * f32x8::splat(simd, p0.0)
        + cw * it * t * f32x8::splat(simd, c.0)
        + t * t * f32x8::splat(simd, p1.0);
    let numy = it * it * f32x8::splat(simd, p0.1)
        + cw * it * t * f32x8::splat(simd, c.1)
        + t * t * f32x8::splat(simd, p1.1);
    ((numx / denom).into(), (numy / denom).into())
}

/// Pixel tolerance for adaptive curve flattening (F-150, audit
/// D-06; vello_common reference uses 0.25px). Replaces the fixed
/// 8/12 step counts, whose chord error grew unboundedly with
/// curve size (5.21px measured on a 1000px cubic).
pub const FLATTEN_TOLERANCE: f32 = 0.25;

/// Distance from `p` to the chord *segment* ab (projection clamped).
/// B7-adaptive: the infinite-line distance misses control points
/// past the chord ends (a loop out to x=100 over a 1px chord read
/// as flat), collapsing the curve to a straight line.
pub(super) fn dist_point_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    if len2 <= 0.0 {
        return (p.0 - a.0).hypot(p.1 - a.1);
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
    (p.0 - (a.0 + dx * t)).hypot(p.1 - (a.1 + dy * t))
}

pub(super) fn sanitize_tol(tol: f32) -> f32 {
    if tol.is_finite() && tol > 0.0 {
        tol
    } else {
        FLATTEN_TOLERANCE
    }
}

/// Adaptive step count for a quadratic segment: subdivision error
/// scales as (0.5 * |c - midpoint|) / n^2, so n from the tolerance.
pub fn adaptive_quad_steps(p0: (f32, f32), c: (f32, f32), p1: (f32, f32), tolerance: f32) -> usize {
    let tol = sanitize_tol(tolerance);
    let mid = ((p0.0 + p1.0) / 2.0, (p0.1 + p1.1) / 2.0);
    let d = ((c.0 - mid.0).powi(2) + (c.1 - mid.1).powi(2)).sqrt();
    (((0.5 * d / tol).sqrt()).ceil() as usize).clamp(1, 1024)
}

/// Adaptive step count for a cubic segment (kurbo-style flatness:
/// max control-point distance to the chord; error ~ 0.75x/n^2).
pub fn adaptive_cubic_steps(
    p0: (f32, f32),
    c1: (f32, f32),
    c2: (f32, f32),
    p1: (f32, f32),
    tolerance: f32,
) -> usize {
    let tol = sanitize_tol(tolerance);
    let flatness = dist_point_segment(c1, p0, p1).max(dist_point_segment(c2, p0, p1));
    // R-039: step caps bound work per segment; tolerance is
    // exceeded only beyond the cap (documented, not silent).
    (((0.75 * flatness / tol).sqrt()).ceil() as usize).clamp(1, 1024)
}

/// Adaptive step count for a conic (rational quadratic) segment.
/// The curve's deviation from its chord peaks near
/// `(w / (1 + w)) * |c - midpoint|` (the t=0.5 factor; `w = 1`
/// matches the quadratic rule's deviation), but the true maximum
/// sits off-centre for `w != 1`, so a safety factor of 2 is applied
/// (measured: w=0.25 otherwise lands ~1.6x over tolerance). Chord
/// error scales as deviation over `n^2` -- same form as
/// [`adaptive_quad_steps`]. Invalid weights fall back to the legacy
/// fixed count of 12.
pub fn adaptive_conic_steps(
    p0: (f32, f32),
    c: (f32, f32),
    p1: (f32, f32),
    w: f32,
    tolerance: f32,
) -> usize {
    if !w.is_finite() || w <= 0.0 {
        return 12;
    }
    let tol = sanitize_tol(tolerance);
    let mid = ((p0.0 + p1.0) / 2.0, (p0.1 + p1.1) / 2.0);
    let d = ((c.0 - mid.0).powi(2) + (c.1 - mid.1).powi(2)).sqrt();
    let dev = 2.0 * (w / (1.0 + w)) * d;
    (((dev / tol).sqrt()).ceil() as usize).clamp(1, 1024)
}

/// Eight consecutive flatten points of a quadratic Bezier segment.
/// SIMD path (feature `simd`) replicates the scalar operation
/// order lane-wise with separate mul/add (no FMA), so results are
/// bit-identical to the scalar loop.
pub(super) fn quad_block8(
    p0: (f32, f32),
    c: (f32, f32),
    p1: (f32, f32),
    steps: usize,
    first: usize,
) -> [(f32, f32); 8] {
    #[cfg(feature = "simd")]
    {
        let (xs, ys) = fearless_simd::dispatch!(simd_level(), simd => quad_kernel(simd, p0, c, p1, steps, first));
        std::array::from_fn(|i| (xs[i], ys[i]))
    }
    #[cfg(not(feature = "simd"))]
    {
        let mut out = [(0.0, 0.0); 8];
        for (i, slot) in out.iter_mut().enumerate() {
            let t = (first + i) as f32 / steps as f32;
            let it = 1.0 - t;
            *slot = (
                it * it * p0.0 + 2.0 * it * t * c.0 + t * t * p1.0,
                it * it * p0.1 + 2.0 * it * t * c.1 + t * t * p1.1,
            );
        }
        out
    }
}

pub(super) fn cubic_block8(
    p0: (f32, f32),
    c1: (f32, f32),
    c2: (f32, f32),
    p1: (f32, f32),
    steps: usize,
    first: usize,
) -> [(f32, f32); 8] {
    #[cfg(feature = "simd")]
    {
        let (xs, ys) = fearless_simd::dispatch!(simd_level(), simd => cubic_kernel(simd, p0, c1, c2, p1, steps, first));
        std::array::from_fn(|i| (xs[i], ys[i]))
    }
    #[cfg(not(feature = "simd"))]
    {
        let mut out = [(0.0, 0.0); 8];
        for (i, slot) in out.iter_mut().enumerate() {
            let t = (first + i) as f32 / steps as f32;
            let it = 1.0 - t;
            *slot = (
                it * it * it * p0.0
                    + 3.0 * it * it * t * c1.0
                    + 3.0 * it * t * t * c2.0
                    + t * t * t * p1.0,
                it * it * it * p0.1
                    + 3.0 * it * it * t * c1.1
                    + 3.0 * it * t * t * c2.1
                    + t * t * t * p1.1,
            );
        }
        out
    }
}

pub(super) fn conic_block8(
    p0: (f32, f32),
    c: (f32, f32),
    p1: (f32, f32),
    w: f32,
    steps: usize,
    first: usize,
) -> [(f32, f32); 8] {
    #[cfg(feature = "simd")]
    {
        let (xs, ys) = fearless_simd::dispatch!(simd_level(), simd => conic_kernel(simd, p0, c, p1, w, steps, first));
        std::array::from_fn(|i| (xs[i], ys[i]))
    }
    #[cfg(not(feature = "simd"))]
    {
        let mut out = [(0.0, 0.0); 8];
        for (i, slot) in out.iter_mut().enumerate() {
            let t = (first + i) as f32 / steps as f32;
            *slot = crate::geometry::conic_point(p0, c, p1, w, t);
        }
        out
    }
}
