//! Gradient tessellation shared by the vertex-colour backends.
//!
//! The software backend evaluates gradients per pixel (tiny-skia shaders).
//! OpenGL, Vulkan and WebGPU share a vertex-colour pipeline, so a gradient
//! must arrive as triangles with per-vertex colours. This module produces
//! that mesh:
//!
//! - **Linear**: the rounded-rect outline is clipped at every stop offset,
//!   then each band is fan-triangulated. Inside a stop band the colour is
//!   affine in the band parameter, so the mesh tracks the sampled ramp up to
//!   interpolation-space subdivisions (premultiplied alpha / non-sRGB stops),
//!   rasterization and quantization rather than bit-exactly. The `t < 0` and
//!   `t > 1` regions are kept and painted with the clamped edge colours under
//!   Pad, matching tiny-skia's `SpreadMode::Pad` (an unclipped outline would
//!   leave the corners beyond the gradient vector transparent). Repeat and
//!   Reflect add bands at every stop offset, tile seam and mirror boundary in
//!   the periods the shape reaches; Decal drops the outer regions.
//! - **Radial**: rings sit on stop radii, hard-stop seams, tiled period /
//!   mirror boundaries, the Decal radius and the outline. Vertex colours
//!   sample each tessellation band from inside, so hard stops stay hard, but
//!   Cartesian triangle interpolation of the radial/conic ramp is an
//!   approximation: the concentric polar mesh has chord error, off-shape
//!   centres fall back to a mesh around the rect centre, and focal radials use
//!   dense polar meshes around the focal point (exact-period rings for the
//!   nested well-behaved cone; a rect-centre fan approximates the remaining
//!   two-circle configurations). The per-pixel parameter mirrors tiny-skia's
//!   two-point conical classification and stage formulas, including masked
//!   regions and negative parameters inside the start circle.
//!   Parity with the per-pixel samplers is therefore up to tessellation,
//!   rasterization and quantization error, not exact equality.
//!
//! Both paths honour per-corner radii `[TL, TR, BR, BL]`, matching the glass
//! SDF contract. Stops are assumed sorted by offset (the iced bridge, the SVG
//! parser and the existing backends all emit sorted stops); unsorted offsets
//! fall back to the first/last-stop clamp of [`sample_stops`].

use crate::color::{
    Color, Gradient, GradientSpread, GradientStop, LinearGradient, RadialGradient, SweepGradient,
};
use crate::geometry::{Path2D, Rect};
use crate::tessellate::flatten_contours;

/// Angular samples around the full circle for a focal point outside the
/// shape (the covered wedge gets a proportional share). Critical crossings
/// and outline vertices are added on top.
const FOCAL_OUTSIDE_SEGMENTS: usize = 512;

/// Base angular resolution of the concentric radial mesh. 64 uniform
/// directions plus the outline vertices, stop rings and tiled period rings
/// keep triangle counts bounded for typical UI radii; very large radii still
/// deviate from the per-pixel sampler.
const RADIAL_SEGMENTS: usize = 64;

/// A triangle-list vertex: screen-space position plus a straight RGBA colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientVertex {
    /// Screen-space x coordinate.
    pub x: f32,
    /// Screen-space y coordinate.
    pub y: f32,
    /// Straight (non-premultiplied) vertex colour.
    pub color: Color,
}

/// Wrap a raw gradient parameter into `[0, 1]` per `spread` (F-020):
/// Pad clamps, Repeat tiles with period 1, Reflect mirrors every period
/// (triangle wave). `NaN` maps to `0.0` for direct callers (the radial
/// sampler intercepts masked `NaN` parameters before reaching here and
/// paints transparent). `+inf` follows the clamp/tile limits
/// (Pad/Decal -> `1`, Repeat/Reflect -> `0`, matching tiny-skia's
/// `normalize` behaviour on overflowed distances); `-inf` maps to `0`.
pub fn apply_spread(spread: GradientSpread, t: f32) -> f32 {
    if t.is_nan() {
        return 0.0;
    }
    if t.is_infinite() {
        return match spread {
            GradientSpread::Pad | GradientSpread::Decal => {
                if t > 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
            GradientSpread::Repeat | GradientSpread::Reflect => 0.0,
        };
    }
    match spread {
        // Decal has no wrap: callers treat out-of-domain t as
        // transparent before reaching the sampler, so clamping here
        // only matters for direct apply_spread callers.
        GradientSpread::Pad | GradientSpread::Decal => t.clamp(0.0, 1.0),
        GradientSpread::Repeat => t.rem_euclid(1.0),
        GradientSpread::Reflect => {
            let m = t.rem_euclid(2.0);
            if m <= 1.0 {
                m
            } else {
                2.0 - m
            }
        }
    }
}

/// Sample the stop ramp at `t` with Pad spread (`t` clamped to `[0, 1]`).
///
/// Mirrors the software backend's `SpreadMode::Pad` and the previous OpenGL
/// sampler: before the first stop the first colour is used, after the last
/// stop the last colour, and the segment between two stops is interpolated
/// linearly in premultiplied-alpha space (F-059; CSS gradient
/// interpolation, matching tiny-skia).
pub fn sample_stops(stops: &[GradientStop], t: f32) -> Color {
    sample_stops_spread(stops, t, GradientSpread::Pad)
}

/// [`sample_stops`] with an explicit spread mode applied to `t` first.
pub fn sample_stops_spread(stops: &[GradientStop], t: f32, spread: GradientSpread) -> Color {
    sample_stops_interp(stops, t, spread, crate::color::InterpSpace::Srgb)
}

/// [`sample_stops_spread`] in an explicit interpolation space
/// (F-062). `Srgb` is bit-identical to the historical path.
/// Straight colours at zero alpha carry no premultiplied light; canonicalize
/// their RGB to zero so straight vertex-colour interpolation cannot bleed a
/// hidden hue from a fully transparent stop into a fading neighbour.
fn canonical_straight(color: Color) -> Color {
    if color.a <= 0.0 {
        Color::rgba(0.0, 0.0, 0.0, 0.0)
    } else {
        color
    }
}

pub fn sample_stops_interp(
    stops: &[GradientStop],
    t: f32,
    spread: GradientSpread,
    interp: crate::color::InterpSpace,
) -> Color {
    let count = stops.len();
    if count == 0 {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    }
    // B2#2: NaN/non-finite or decreasing stop offsets break every
    // comparison below (a NaN offset made the ramp fall through to
    // the last stop). Fix offsets up front on the slow path only:
    // non-finite -> clamp to the running offset, each offset clamped
    // to [0, 1] and forced non-decreasing (CSS stop fixup).
    let fixed_storage: Vec<GradientStop>;
    let stops: &[GradientStop] = if stops.iter().any(|s| !s.offset.is_finite())
        || stops.windows(2).any(|w| w[1].offset < w[0].offset)
    {
        let mut prev = 0.0f32;
        fixed_storage = stops
            .iter()
            .map(|st| {
                let o = if st.offset.is_finite() {
                    st.offset.clamp(0.0, 1.0).max(prev)
                } else {
                    prev
                };
                prev = o;
                GradientStop {
                    offset: o,
                    color: st.color,
                }
            })
            .collect();
        &fixed_storage
    } else {
        stops
    };
    // Decal (F-042): outside the domain the ramp is transparent
    // instead of clamping to the edge stops.
    if spread == GradientSpread::Decal && !(0.0..=1.0).contains(&t) {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    }
    let t = apply_spread(spread, t);
    if count == 1 || t <= stops[0].offset {
        return canonical_straight(stops[0].color);
    }
    if t >= stops[count - 1].offset {
        return canonical_straight(stops[count - 1].color);
    }
    for i in 0..count - 1 {
        let s0 = &stops[i];
        let s1 = &stops[i + 1];
        if t >= s0.offset && t <= s1.offset {
            let range = s1.offset - s0.offset;
            let local = if range > 1e-10 {
                (t - s0.offset) / range
            } else {
                0.0
            };
            return mix_stop_pair(s0, s1, local, interp);
        }
    }
    canonical_straight(stops[count - 1].color)
}

/// Interpolate one adjacent stop pair using the same premultiplied-sRGB or
/// color-space rules as [`sample_stops_interp`].
fn mix_stop_pair(
    s0: &GradientStop,
    s1: &GradientStop,
    local: f32,
    interp: crate::color::InterpSpace,
) -> Color {
    if interp == crate::color::InterpSpace::Srgb {
        // F-059/F-062: Srgb interpolates premultiplied channels
        // (historical bit-exact path); other spaces convert +
        // mix in their own space via color_space.
        let a = s0.color.a + (s1.color.a - s0.color.a) * local;
        let mix_pm = |c0: f32, c1: f32, a0: f32, a1: f32| {
            let p0 = c0 * a0;
            let p1 = c1 * a1;
            let pm = p0 + (p1 - p0) * local;
            if a > 1e-12 {
                pm / a
            } else {
                0.0
            }
        };
        Color::rgba(
            mix_pm(s0.color.r, s1.color.r, s0.color.a, s1.color.a),
            mix_pm(s0.color.g, s1.color.g, s0.color.a, s1.color.a),
            mix_pm(s0.color.b, s1.color.b, s0.color.a, s1.color.a),
            a,
        )
    } else {
        crate::color_space::mix_in_space(s0.color, s1.color, local, interp)
    }
}

/// Pad sample from the right of `t`: when several stops share the seam
/// offset (a hard stop), pick the last one -- the colour immediately after
/// the seam -- instead of the first. Everywhere else this matches the
/// regular Pad sampler.
fn sample_stops_right(stops: &[GradientStop], t: f32, interp: crate::color::InterpSpace) -> Color {
    let Some(last) = stops.last() else {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    };
    let Some(i) = stops.iter().rposition(|s| s.offset <= t) else {
        return canonical_straight(stops[0].color);
    };
    let s0 = &stops[i];
    let Some(s1) = stops.get(i + 1) else {
        return canonical_straight(last.color);
    };
    let range = s1.offset - s0.offset;
    if range <= 1e-10 {
        return canonical_straight(s0.color);
    }
    let local = ((t - s0.offset) / range).clamp(0.0, 1.0);
    mix_stop_pair(s0, s1, local, interp)
}

/// Pad sample from the left of `t`: at a hard stop this keeps the first
/// stop at the seam offset (the colour immediately before it), and at the
/// final stop it keeps the pre-clamp colour instead of the post-clamp one.
fn sample_stops_left(stops: &[GradientStop], t: f32, interp: crate::color::InterpSpace) -> Color {
    let Some(last) = stops.last() else {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    };
    let Some(i) = stops.iter().position(|s| s.offset >= t) else {
        return canonical_straight(last.color);
    };
    if i == 0 {
        return canonical_straight(stops[0].color);
    }
    let s0 = &stops[i - 1];
    let s1 = &stops[i];
    let range = s1.offset - s0.offset;
    if range <= 1e-10 || t >= s1.offset {
        return canonical_straight(s1.color);
    }
    let local = ((t - s0.offset) / range).clamp(0.0, 1.0);
    mix_stop_pair(s0, s1, local, interp)
}

/// Sample a single tessellation band `[lo, hi]` in Pad/local parameter
/// space. The low boundary takes the right-hand limit (so the band after a
/// hard stop starts with the second colour) and the high boundary takes the
/// left-hand limit (so the band before it ends with the first colour).
fn sample_stops_band(
    stops: &[GradientStop],
    local: f32,
    lo: f32,
    hi: f32,
    interp: crate::color::InterpSpace,
) -> Color {
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let tc = if local.is_finite() {
        local.clamp(lo, hi)
    } else {
        lo
    };
    if tc <= lo {
        sample_stops_right(stops, tc, interp)
    } else if tc >= hi {
        sample_stops_left(stops, tc, interp)
    } else {
        sample_stops_interp(stops, tc, GradientSpread::Pad, interp)
    }
}

/// Evaluate `gradient` at a screen-space point with Pad spread.
pub fn sample(gradient: &Gradient, x: f32, y: f32) -> Color {
    match gradient {
        Gradient::Linear(lg) => sample_linear(lg, x, y),
        Gradient::Radial(rg) => sample_radial(rg, x, y),
        Gradient::Sweep(sg) => sample_sweep(sg, x, y),
    }
}

fn sample_linear(lg: &LinearGradient, x: f32, y: f32) -> Color {
    if lg.stops.is_empty() {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    }
    let dx = lg.end.0 - lg.start.0;
    let dy = lg.end.1 - lg.start.1;
    let len_sq = dx * dx + dy * dy;
    // D-17: a zero-length linear gradient paints nothing (canvas
    // semantics, matching the radial zero-radius case below and
    // `linear_mesh`). It previously sampled t=0 -- the first stop --
    // in this path while the mesh path also flat-painted stop 0,
    // so degenerate bounds showed the wrong colour instead of
    // disappearing.
    if len_sq < 1e-10 {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    }
    let t = ((x - lg.start.0) * dx + (y - lg.start.1) * dy) / len_sq;
    sample_stops_interp(&lg.stops, t, lg.spread, lg.interp)
}

/// True for a strictly positive, finite length. NaN and infinities fail so a
/// malformed rect/radius emits nothing instead of panicking or tessellating.
fn positive_finite(v: f32) -> bool {
    v.is_finite() && v > 0.0
}

/// Focal point of a radial gradient (F-061): where the start
/// circle centers. With `fr <= 0` it is `center` (concentric) and the
/// focal fields are ignored, matching the software/OpenGL dispatch.
pub fn focal_point(rg: &RadialGradient) -> (f32, f32) {
    if rg.focal_radius > 0.0 {
        rg.focal_center
    } else {
        rg.center
    }
}

/// tiny-skia `DEGENERATE_THRESHOLD` (1/32768): the near-zero / near-equal
/// tolerance `RadialGradient::new` applies before delegating to `create`.
const SK_DEGENERATE: f64 = 1.0 / 32768.0;
/// tiny-skia `SCALAR_NEARLY_ZERO` (1/4096): the tolerance `create` and the
/// focal stage classification use for concentric/strip/on-circle tests.
const SK_NEARLY_ZERO: f64 = 1.0 / 4096.0;

/// Two-point-conical classification of a radial gradient, mirroring
/// tiny-skia 0.12's `RadialGradient::new` + `create` dispatch:
///
/// - `new`, centres within `1/32768`: equal radii (within `1/32768`)
///   are a hard ring under Pad (first colour inside the end radius,
///   last at/after it) and invalid otherwise; a near-zero start radius
///   is a simple radial around the start point; anything else falls
///   through to `create`.
/// - `create`, centres within `1/4096`: concentric around the *end*
///   centre (`t = (rho - r0) / (r1 - r0)`), degenerate when both radii
///   or their difference are within `1/4096`.
/// - `create`, radii within `1/4096` (centres apart): a strip
///   (`t = x + sqrt(scaled_r0^2 - y^2)` in unit-centre coordinates).
/// - otherwise a focal (two-point conical) gradient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RadialKind {
    Invalid,
    Simple,
    HardRing,
    Concentric,
    Strip,
    Focal,
}

/// Classify `rg` and return its kind plus the effective start point F,
/// start radius r0, end centre C and end radius r1 in `f64`.
/// Negative/non-finite radii and non-finite centres/distances are
/// invalid (tiny-skia returns `None`, which paints nothing).
fn radial_geom(rg: &RadialGradient) -> (RadialKind, f64, f64, f64, f64, f64, f64) {
    let (fx, fy) = focal_point(rg);
    let r0 = if rg.focal_radius.is_finite() {
        if rg.focal_radius > 0.0 {
            rg.focal_radius as f64
        } else {
            0.0
        }
    } else {
        // Infinite/NaN focal radius is invalid, never a silent concentric 0.
        f64::NAN
    };
    let (fx, fy, cx, cy, r1) = (
        fx as f64,
        fy as f64,
        rg.center.0 as f64,
        rg.center.1 as f64,
        rg.radius as f64,
    );
    let invalid = (RadialKind::Invalid, fx, fy, r0, cx, cy, r1);
    if !r0.is_finite()
        || !cx.is_finite()
        || !cy.is_finite()
        || !r1.is_finite()
        || r1 < 0.0
        || (r0 > 0.0 && (!fx.is_finite() || !fy.is_finite()))
    {
        return invalid;
    }
    let dlen = (cx - fx).hypot(cy - fy);
    if !dlen.is_finite() {
        return invalid;
    }
    let kind = if dlen <= SK_DEGENERATE {
        if (r0 - r1).abs() <= SK_DEGENERATE {
            if rg.spread == GradientSpread::Pad && r1 > SK_DEGENERATE {
                RadialKind::HardRing
            } else {
                RadialKind::Invalid
            }
        } else if r0 <= SK_DEGENERATE {
            RadialKind::Simple
        } else if r0.max(r1) <= SK_NEARLY_ZERO || (r0 - r1).abs() <= SK_NEARLY_ZERO {
            RadialKind::Invalid
        } else {
            RadialKind::Concentric
        }
    } else if dlen <= SK_NEARLY_ZERO {
        if r0.max(r1) <= SK_NEARLY_ZERO || (r0 - r1).abs() <= SK_NEARLY_ZERO {
            RadialKind::Invalid
        } else {
            RadialKind::Concentric
        }
    } else if (r0 - r1).abs() <= SK_NEARLY_ZERO {
        RadialKind::Strip
    } else {
        RadialKind::Focal
    };
    (kind, fx, fy, r0, cx, cy, r1)
}

/// Conical parameter `t` of `(x, y)` in a (possibly focal) radial
/// gradient, mirroring tiny-skia's two-point conical shader:
///
/// - simple/concentric cases reduce to distance ratios (the
///   concentric-from-`create` case is `(rho_end - r0) / (r1 - r0)`);
/// - strip gradients use `x + sqrt(scaled_r0^2 - y^2)` in the
///   unit-centre frame (F at the origin, C at `(1, 0)`);
/// - focal gradients use tiny-skia's on-circle / well-behaved /
///   smaller / greater stage formulas with its swap, negate and
///   focal-compensation adjustments. Inside the start circle of a
///   well-behaved (nested) focal gradient `t` is *negative* (zero on
///   the start circle), so Pad shows the first stop while
///   Repeat/Reflect wrap and Decal is transparent there.
///
/// Masked/undefined geometry (strip radicand negative, focal raw
/// parameter `<= 0` or `NaN` outside the well-behaved case, invalid
/// radii/centres) returns `NaN`; [`sample_radial`] paints those
/// transparent. `+inf` (overflowed distances) is preserved so the
/// spread rules see it.
pub fn radial_t(rg: &RadialGradient, x: f32, y: f32) -> f32 {
    let (kind, fx, fy, r0, cx, cy, r1) = radial_geom(rg);
    let (px, py) = (x as f64, y as f64);
    match kind {
        RadialKind::Invalid => f32::NAN,
        RadialKind::Simple | RadialKind::HardRing => ((px - fx).hypot(py - fy) / r1) as f32,
        RadialKind::Concentric => (((px - cx).hypot(py - cy) - r0) / (r1 - r0)) as f32,
        RadialKind::Strip => {
            let dx = cx - fx;
            let dy = cy - fy;
            let dlen = dx.hypot(dy);
            let vx = px - fx;
            let vy = py - fy;
            let xu = (vx * dx + vy * dy) / (dlen * dlen);
            let yu = (dx * vy - dy * vx) / (dlen * dlen);
            let scaled_r0 = r0 / dlen;
            let rad = scaled_r0 * scaled_r0 - yu * yu;
            if rad < 0.0 {
                f32::NAN
            } else {
                (xu + rad.sqrt()) as f32
            }
        }
        RadialKind::Focal => {
            let dx = cx - fx;
            let dy = cy - fy;
            let dlen = dx.hypot(dy);
            let vx = px - fx;
            let vy = py - fy;
            let mut xu = (vx * dx + vy * dy) / (dlen * dlen);
            let yu = (dx * vy - dy * vx) / (dlen * dlen);
            let mut r0n = r0 / dlen;
            let mut r1n = r1 / dlen;
            let mut f = r0n / (r0n - r1n);
            let mut swapped = false;
            if (f - 1.0).abs() <= SK_NEARLY_ZERO {
                // tiny-skia reflects x -> 1 - x, swaps the radii and
                // resets f to 0 (the swapped start radius is the old
                // end radius, which the reflection maps to 0).
                xu = 1.0 - xu;
                std::mem::swap(&mut r0n, &mut r1n);
                f = 0.0;
                swapped = true;
            }
            let denom = 1.0 - f;
            if denom == 0.0 || !denom.is_finite() || !f.is_finite() {
                return f32::NAN;
            }
            let rr1 = r1n / denom.abs();
            let sign = if denom < 0.0 { -1.0 } else { 1.0 };
            let on_circle = (1.0 - rr1).abs() <= SK_NEARLY_ZERO;
            let well_behaved = !on_circle && rr1 > 1.0;
            let p0 = 1.0 / rr1;
            let raw = if on_circle {
                let xs = 0.5 * sign * (xu - f);
                let ys = 0.5 * sign * yu;
                // B2#8: xs == 0 with ys != 0 divided by zero to +Inf,
                // which slipped past the degenerate mask below; mask
                // it like the NaN case instead.
                if xs == 0.0 {
                    if ys == 0.0 {
                        0.0
                    } else {
                        f64::NAN
                    }
                } else {
                    xs + ys * ys / xs
                }
            } else {
                let d1 = rr1 * rr1 - 1.0;
                let xs = rr1 / d1 * sign * (xu - f);
                let ys = sign * yu / d1.abs().sqrt();
                let disc = xs * xs - ys * ys;
                if well_behaved {
                    (xs * xs + ys * ys).sqrt() - xs * p0
                } else if swapped || denom < 0.0 {
                    -disc.sqrt() - xs * p0
                } else {
                    disc.sqrt() - xs * p0
                }
            };
            // Mask2PtConicalDegenerates: non-well-behaved stages mask
            // raw <= 0 and NaN (only +inf passes through).
            if !well_behaved && (raw <= 0.0 || raw.is_nan()) {
                return f32::NAN;
            }
            let mut t = raw;
            if denom < 0.0 {
                t = -t;
            }
            if f.abs() > SK_NEARLY_ZERO {
                t += f;
            }
            if swapped {
                t = 1.0 - t;
            }
            t as f32
        }
    }
}

fn sample_radial(rg: &RadialGradient, x: f32, y: f32) -> Color {
    if rg.stops.is_empty() {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    }
    let (kind, fx, fy, _r0, _cx, _cy, r1) = radial_geom(rg);
    match kind {
        RadialKind::Invalid => Color::rgba(0.0, 0.0, 0.0, 0.0),
        RadialKind::HardRing => {
            // tiny-skia Pad hard ring: first colour strictly inside
            // the end radius, last colour at/after it (synthetic stops
            // [(0,first),(1,first),(1,last)] on a simple radial);
            // NaN falls to the first stop like the gradient stage.
            let t = (x as f64 - fx).hypot(y as f64 - fy) / r1;
            if t.is_nan() || t < 1.0 {
                canonical_straight(rg.stops[0].color)
            } else {
                canonical_straight(rg.stops[rg.stops.len() - 1].color)
            }
        }
        _ => {
            let t = radial_t(rg, x, y);
            if t.is_nan() {
                // Masked two-point-conical region (strip/focal
                // degenerates): tiny-skia clears every channel.
                return Color::rgba(0.0, 0.0, 0.0, 0.0);
            }
            sample_stops_interp(&rg.stops, t, rg.spread, rg.interp)
        }
    }
}

/// Normalized sweep position for an angle in `[0, TAU]`.
///
/// This is the reference formula shared by peniko/vello and tiny-skia:
/// `t = (angle - start) / (end - start)`, with Pad clamping the result to
/// `[0, 1]`. Angles are the shader-local `atan2(y, x)` mapped into
/// `[0, TAU)`; they are deliberately **not** wrapped relative to
/// `start_angle`, because both references use the same unwrapped formula.
/// A sweep that must cross the +X seam is expressed by rotating the paint
/// transform, not by passing `end_angle > TAU`.
///
/// A degenerate sweep (`end_angle - start_angle <= MIN_SWEEP_ARC`) has no
/// angular domain: the reference field returns the first stop (vello's
/// encoder does the same), so `0.0` is the only defined position.
pub fn sweep_position(gradient: &SweepGradient, angle: f32) -> f32 {
    let delta = gradient.end_angle - gradient.start_angle;
    if !delta.is_finite() || delta <= MIN_SWEEP_ARC {
        0.0
    } else if delta >= std::f32::consts::TAU {
        // B2#1: full-turn sweeps wrap relative to the start angle so
        // mesh rays (absolute atan2 angles in [0, TAU)) and stop
        // boundaries agree with the sampled field.
        (angle - gradient.start_angle).rem_euclid(std::f32::consts::TAU) / delta
    } else {
        (angle - gradient.start_angle) / delta
    }
}

fn sample_sweep(sg: &SweepGradient, x: f32, y: f32) -> Color {
    if sg.stops.is_empty()
        || !sg.center.0.is_finite()
        || !sg.center.1.is_finite()
        || !sg.start_angle.is_finite()
        || !sg.end_angle.is_finite()
    {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    }
    let dx = x - sg.center.0;
    let dy = y - sg.center.1;
    if !dx.is_finite() || !dy.is_finite() {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    }
    if sg.end_angle - sg.start_angle <= MIN_SWEEP_ARC {
        // Degenerate sweep: the reference field paints the first stop
        // (canonicalized like every other stop return, B2#1).
        return canonical_straight(sg.stops[0].color);
    }
    let angle = dy.atan2(dx).rem_euclid(std::f32::consts::TAU);
    sample_stops_interp(
        &sg.stops,
        sweep_position(sg, angle),
        GradientSpread::Pad,
        sg.interp,
    )
}

/// Upper bound on tiled periods linear/radial/focal meshes will generate
/// bands for. Beyond this (a microscopic gradient vector on a huge shape)
/// the linear mesh falls back to a per-vertex fan and the radial meshes keep
/// one period of rings: banding aliases either way at that ratio, but the
/// vertex count stays bounded. The software backend has no such cap
/// (tiny-skia wraps per pixel).
const MAX_SPREAD_PERIODS: f32 = 512.0;

mod mesh;

pub(crate) use mesh::ray_outline_distance;
pub use mesh::{
    affine_row_transform, inverse_homography, inverse_project, linear_mesh, plane_homography,
    project_outline, project_point, radial_mesh, rounded_rect_outline, sweep_mesh,
    transformed_mesh, MIN_SWEEP_ARC,
};

#[cfg(test)]
mod tests;
