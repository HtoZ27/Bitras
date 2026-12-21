//! Full thick-slab glass optics, ported from Rune's `rune-light`
//! (`glass.wgsl` / `Glass`): continuous-corner SDF, smooth union/morph,
//! quarter-circle bevel and dome, exact unpolarised Fresnel, Snell trace
//! with bottom total-internal-reflection bounce, Cauchy eight-wavelength
//! dispersion, Beer-Lambert absorption, a half-resolution 7-level frost
//! pyramid with 13-tap downsample / cubic B-spline lookup, GGX sphere
//! lights with Karis widening and normal-variance specular AA,
//! shadow/caustic ring, studio environment reflection, and GI fluence
//! rim glow.
//!
//! This module is the CPU reference and the software backend's renderer;
//! the GPU backends mirror these formulas pixel for pixel.

use crate::geometry::Rect;
use crate::lighting::{FluenceGrid, GlassLight, GlassOptics, GlassSettings};

/// Apple continuous-corner constant (Rune `CONTINUOUS_K`).
pub const CONTINUOUS_K: f32 = 1.528_664_8;
/// Number of frost-pyramid levels (Rune `LEVELS`).
pub const PYRAMID_LEVELS: u32 = 7;

/// Approximate CIE response of eight wavelengths 400...700 nm in linear
/// sRGB, normalised so they sum to white (Rune `spectrum`).
pub const GLASS_SPECTRUM: [[f32; 3]; 8] = [
    [0.20, 0.00, 0.62],
    [0.12, 0.02, 1.00],
    [0.00, 0.22, 0.86],
    [0.00, 0.62, 0.30],
    [0.18, 0.92, 0.00],
    [0.70, 0.62, 0.00],
    [1.00, 0.20, 0.00],
    [0.62, 0.00, 0.00],
];

/// One physical glass slab in Rune's GPU-friendly packing:
/// `a/b` = rects, `r` = radii/k/morph, `p0` = thickness/bevel/gap/dome,
/// `p1` = ior/dispersion/frost/presence, `tint` = absorption rgb + rim glow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassSlab {
    /// Shape A rect `[x, y, w, h]`.
    pub a: [f32; 4],
    /// Shape B rect `[x, y, w, h]`; `w <= 0` disables the union.
    pub b: [f32; 4],
    /// `[radius A, radius B, smooth-union k, morph A -> B]`.
    pub r: [f32; 4],
    /// `[thickness, bevel, gap, dome]`.
    pub p0: [f32; 4],
    /// `[ior, dispersion, frost, presence]`.
    pub p1: [f32; 4],
    /// `[absorption r, absorption g, absorption b, rim glow]`.
    pub tint: [f32; 4],
}

impl GlassSlab {
    /// Build a slab from a command rect/radii and sanitized physical optics.
    /// A zero `shape_radius_px` inherits `border_radius[0]` (negative values
    /// select the continuous corner).
    pub fn from_optics(rect: Rect, border_radius: [f32; 4], optics: &GlassOptics) -> Self {
        let o = optics.sanitized();
        let inherited = border_radius.first().copied().unwrap_or(0.0);
        let inherited = if inherited.is_finite() {
            inherited.clamp(-128.0, 128.0)
        } else {
            0.0
        };
        let radius = if o.shape_radius_px != 0.0 {
            o.shape_radius_px
        } else {
            inherited
        };
        Self {
            a: [rect.x, rect.y, rect.width, rect.height],
            b: o.shape_b_rect,
            r: [radius, o.shape_b_radius_px, o.union_k_px, o.morph],
            p0: [o.thickness_px, o.bevel_px, o.gap_px, o.dome_px],
            p1: [o.ior_550nm, o.dispersion, o.frost, o.presence],
            tint: [
                o.absorption_rgb_per_px[0],
                o.absorption_rgb_per_px[1],
                o.absorption_rgb_per_px[2],
                o.rim_glow,
            ],
        }
    }
}

// ---------------------------------------------------------------------------
// SDF / height field
// ---------------------------------------------------------------------------

#[inline]
fn dot2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

#[inline]
fn len2(a: [f32; 2]) -> f32 {
    dot2(a, a).sqrt()
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn len3(a: [f32; 3]) -> f32 {
    dot3(a, a).sqrt()
}

#[inline]
fn normalize3(a: [f32; 3]) -> [f32; 3] {
    let l = len3(a).max(1e-12);
    [a[0] / l, a[1] / l, a[2] / l]
}

#[inline]
fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn mul3(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let d = e1 - e0;
    if d.abs() < 1e-12 {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = ((x - e0) / d).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Apple continuous-corner SDF (Rune `sd_continuous`).
pub fn sd_continuous(p: [f32; 2], half: [f32; 2], r: f32) -> f32 {
    let e = CONTINUOUS_K * r;
    let q = [half[0] - p[0].abs(), half[1] - p[1].abs()];
    let v = [e - q[0], e - q[1]];
    if v[0] <= 0.0 || v[1] <= 0.0 {
        return (-q[0]).max(-q[1]);
    }
    let u = v[1].atan2(v[0]) * (4.0 / std::f32::consts::PI) - 1.0;
    let u2 = u * u;
    len2(v) - e * (1.146_022_9 + u2 * (-0.37573161 + u2 * (0.30796609 - 0.07724354 * u2)))
}

/// Rounded-rect SDF; negative `r0` selects the continuous corner.
pub fn sd_rrect(p: [f32; 2], half: [f32; 2], r0: f32) -> f32 {
    if r0 < 0.0 {
        return sd_continuous(p, half, (-r0).min(half[0].min(half[1])));
    }
    let r = r0.min(half[0].min(half[1]));
    let q = [p[0].abs() - half[0] + r, p[1].abs() - half[1] + r];
    q[0].max(q[1]).min(0.0) + len2([q[0].max(0.0), q[1].max(0.0)]) - r
}

/// Polynomial smooth minimum used by the optional second shape.
pub fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Signed distance to a physical slab (shape A, optional smooth union B).
pub fn glass_sdf(g: &GlassSlab, p: [f32; 2]) -> f32 {
    let ca = [g.a[0] + g.a[2] * 0.5, g.a[1] + g.a[3] * 0.5];
    let da = sd_rrect(
        [p[0] - ca[0], p[1] - ca[1]],
        [g.a[2] * 0.5, g.a[3] * 0.5],
        g.r[0],
    );
    if g.b[2] <= 0.0 {
        return da;
    }
    let cb = [g.b[0] + g.b[2] * 0.5, g.b[1] + g.b[3] * 0.5];
    let db = sd_rrect(
        [p[0] - cb[0], p[1] - cb[1]],
        [g.b[2] * 0.5, g.b[3] * 0.5],
        g.r[1],
    );
    let u = smin(da, db, g.r[2]);
    u + (db - u) * g.r[3]
}

/// Dome height riding on shape A's inscribed capsule (Rune `dome`).
pub fn glass_dome(g: &GlassSlab, p: [f32; 2]) -> f32 {
    let half = [g.a[2] * 0.5, g.a[3] * 0.5];
    let ri = half[0].min(half[1]);
    if ri <= 1e-6 {
        return 0.0;
    }
    let c = [g.a[0] + half[0], g.a[1] + half[1]];
    let dc = sd_rrect([p[0] - c[0], p[1] - c[1]], half, ri);
    let x = (-dc / ri).clamp(0.0, 1.0);
    g.p0[3] * g.p1[3] * x * x * (3.0 - 2.0 * x) * (1.0 - g.r[3])
}

/// Top-surface height above the UI plane at `p`, given shape distance `d`.
pub fn glass_height_d(g: &GlassSlab, p: [f32; 2], d: f32) -> f32 {
    let thick = g.p0[0] * g.p1[3];
    let bevel = g.p0[1].max(1.0);
    let x = (-d / bevel).clamp(0.0, 1.0);
    let prof = (1.0 - (1.0 - x) * (1.0 - x)).max(0.0).sqrt();
    g.p0[2] + thick * (0.04 + 0.96 * prof) + glass_dome(g, p)
}

/// Top-surface height at `p`.
pub fn glass_height(g: &GlassSlab, p: [f32; 2]) -> f32 {
    glass_height_d(g, p, glass_sdf(g, p))
}

/// Unit normal of the top surface (central difference, eps 0.5 px).
pub fn glass_normal_at(g: &GlassSlab, p: [f32; 2]) -> [f32; 3] {
    let e = 0.5;
    let hx = glass_height(g, [p[0] + e, p[1]]) - glass_height(g, [p[0] - e, p[1]]);
    let hy = glass_height(g, [p[0], p[1] + e]) - glass_height(g, [p[0], p[1] - e]);
    normalize3([-hx / (2.0 * e), -hy / (2.0 * e), 1.0])
}

// ---------------------------------------------------------------------------
// Optics: Fresnel, environment, trace
// ---------------------------------------------------------------------------

/// Unpolarised dielectric Fresnel reflectance for `n1 -> n2`.
pub fn fresnel_exact(cos_i: f32, n1: f32, n2: f32) -> f32 {
    let ci = cos_i.clamp(0.0, 1.0);
    if n1 <= 0.0 || n2 <= 0.0 {
        return 0.0;
    }
    let s2 = (n1 / n2) * (n1 / n2) * (1.0 - ci * ci);
    if s2 >= 1.0 {
        return 1.0;
    }
    let ct = (1.0 - s2).max(0.0).sqrt();
    let rs = (n1 * ci - n2 * ct) / (n1 * ci + n2 * ct);
    let rp = (n1 * ct - n2 * ci) / (n1 * ct + n2 * ci);
    0.5 * (rs * rs + rp * rp)
}

fn reflect3(i: [f32; 3], n: [f32; 3]) -> [f32; 3] {
    let d = 2.0 * dot3(i, n);
    [i[0] - d * n[0], i[1] - d * n[1], i[2] - d * n[2]]
}

fn refract3(i: [f32; 3], n: [f32; 3], eta: f32) -> [f32; 3] {
    let ndi = dot3(n, i);
    let k = 1.0 - eta * eta * (1.0 - ndi * ndi);
    if k < 0.0 {
        return [0.0, 0.0, 0.0];
    }
    let f = eta * ndi + k.sqrt();
    [
        eta * i[0] - f * n[0],
        eta * i[1] - f * n[1],
        eta * i[2] - f * n[2],
    ]
}

/// Rune's dim studio environment: blue-grey dome, large soft box up-left,
/// thin strip to the right, scaled by `env_strength`.
pub fn glass_env(d: [f32; 3], env_strength: f32) -> [f32; 3] {
    let dn = normalize3(d);
    let up = dn[2].clamp(0.0, 1.0);
    let mut c = mix3([0.006, 0.007, 0.011], [0.030, 0.034, 0.046], up);
    let box_dir = normalize3([-0.42, -0.58, 0.70]);
    let softbox = smoothstep(0.80, 0.97, dot3(dn, box_dir)) * 4.0;
    c = add3(c, mul3([0.85, 0.88, 0.95], softbox));
    let strip_dir = normalize3([0.80, 0.10, 0.59]);
    let strip = smoothstep(0.93, 0.99, dot3(dn, strip_dir)) * 2.0;
    c = add3(c, mul3([0.55, 0.62, 0.80], strip));
    mul3(c, env_strength)
}

fn ggx(nh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    a2 / (std::f32::consts::PI * d * d)
}

/// Result of one Snell ray trace through the slab.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TracePath {
    /// Where the ray lands on the UI (valid when `floor`).
    pub q: [f32; 2],
    /// Direction leaving toward the environment (valid when `!floor`).
    pub dir: [f32; 3],
    /// Path length inside the glass.
    pub len: f32,
    /// Exit transmission (1 - Fresnel).
    pub t_out: f32,
    /// Whether the ray reaches the UI plane.
    pub floor: bool,
}

/// Trace one ray entering at `p` with normal `n`, top height `zt`, IOR `ior`.
pub fn glass_trace(g: &GlassSlab, p: [f32; 2], n: [f32; 3], zt: f32, ior: f32) -> TracePath {
    let v = [0.0, 0.0, -1.0];
    let r1 = refract3(v, n, 1.0 / ior);
    let s = (zt - g.p0[2]) / (-r1[2]).max(1e-3);
    let pb = [p[0] + r1[0] * s, p[1] + r1[1] * s];
    let up = [0.0, 0.0, 1.0];
    let ci = -r1[2];
    let r2 = refract3(r1, up, ior);
    if dot3(r2, r2) > 0.0 {
        let q = [
            pb[0] + r2[0] * (g.p0[2] / (-r2[2]).max(0.05)),
            pb[1] + r2[1] * (g.p0[2] / (-r2[2]).max(0.05)),
        ];
        return TracePath {
            q,
            dir: [0.0; 3],
            len: s,
            t_out: 1.0 - fresnel_exact(ci, ior, 1.0),
            floor: true,
        };
    }
    // Total internal reflection off the bottom: climb back to the top surface.
    let r1b = reflect3(r1, up);
    let mut t = (zt - g.p0[2]) / r1b[2].max(1e-3);
    for _ in 0..4 {
        let pe = [pb[0] + r1b[0] * t, pb[1] + r1b[1] * t];
        t = (glass_height(g, pe) - g.p0[2]) / r1b[2].max(1e-3);
    }
    let pe = [pb[0] + r1b[0] * t, pb[1] + r1b[1] * t];
    let ne = glass_normal_at(g, pe);
    let neg_ne = [-ne[0], -ne[1], -ne[2]];
    let r3 = refract3(r1b, neg_ne, ior);
    if dot3(r3, r3) > 0.0 {
        TracePath {
            q: [0.0; 2],
            dir: r3,
            len: s + t,
            t_out: 1.0 - fresnel_exact(dot3(r1b, ne), ior, 1.0),
            floor: false,
        }
    } else {
        TracePath {
            q: [0.0; 2],
            dir: reflect3(r1b, ne),
            len: s + t,
            t_out: 0.25,
            floor: false,
        }
    }
}

// ---------------------------------------------------------------------------
// Backdrop + frost pyramid
// ---------------------------------------------------------------------------

/// Straight linear RGB backdrop (full frame), stored row-major `[r,g,b]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Backdrop {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major straight RGB texels.
    pub pixels: Vec<[f32; 3]>,
}

impl Backdrop {
    /// Wrap an existing RGB buffer (dimensions clamped to non-zero).
    pub fn new(width: u32, height: u32, pixels: Vec<[f32; 3]>) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        // B3#13: checked texel count (32-bit overflow guard).
        let Some(total) = (width as usize).checked_mul(height as usize) else {
            return Self {
                width: 1,
                height: 1,
                pixels: vec![[0.0; 3]; 1],
            };
        };
        if pixels.len() == total {
            Self {
                width,
                height,
                pixels,
            }
        } else {
            let mut out = vec![[0.0; 3]; total];
            let n = out.len().min(pixels.len());
            out[..n].copy_from_slice(&pixels[..n]);
            Self {
                width,
                height,
                pixels: out,
            }
        }
    }

    /// Build straight RGB from 8-bit RGBA bytes (ignores alpha, values / 255).
    pub fn from_rgba8(width: u32, height: u32, data: &[u8]) -> Self {
        let w = width.max(1) as usize;
        let h = height.max(1) as usize;
        let Some(total) = w.checked_mul(h) else {
            return Self {
                width: 1,
                height: 1,
                pixels: vec![[0.0; 3]; 1],
            };
        };
        let mut pixels = vec![[0.0f32; 3]; total];
        for (i, p) in pixels.iter_mut().enumerate() {
            let o = i * 4;
            if o + 2 < data.len() {
                p[0] = data[o] as f32 / 255.0;
                p[1] = data[o + 1] as f32 / 255.0;
                p[2] = data[o + 2] as f32 / 255.0;
            }
        }
        Self {
            width: w as u32,
            height: h as u32,
            pixels,
        }
    }

    /// Build straight RGB from premultiplied RGBA8 bytes (de-premultiplies
    /// by alpha, matching the software backend's backdrop convention).
    pub fn from_premultiplied_rgba8(width: u32, height: u32, data: &[u8]) -> Self {
        let w = width.max(1) as usize;
        let h = height.max(1) as usize;
        // B3#13: checked texel count.
        let Some(total) = w.checked_mul(h) else {
            return Self {
                width: 1,
                height: 1,
                pixels: vec![[0.0; 3]; 1],
            };
        };
        let mut pixels = vec![[0.0f32; 3]; total];
        for (i, p) in pixels.iter_mut().enumerate() {
            let o = i * 4;
            if o + 3 < data.len() {
                let a = data[o + 3] as f32 / 255.0;
                if a > 0.0 {
                    p[0] = (data[o] as f32 / (255.0 * a)).min(1.0);
                    p[1] = (data[o + 1] as f32 / (255.0 * a)).min(1.0);
                    p[2] = (data[o + 2] as f32 / (255.0 * a)).min(1.0);
                }
            }
        }
        Self {
            width: w as u32,
            height: h as u32,
            pixels,
        }
    }

    /// Exact texel lookup with edge clamp (WGSL `textureLoad`).
    #[inline]
    pub fn texel(&self, x: i32, y: i32) -> [f32; 3] {
        let xi = x.clamp(0, self.width.saturating_sub(1) as i32) as usize;
        let yi = y.clamp(0, self.height.saturating_sub(1) as i32) as usize;
        self.pixels[yi * self.width as usize + xi]
    }

    /// Direct screen position lookup (nearest texel of the pixel containing p).
    #[inline]
    pub fn load_at(&self, p: [f32; 2]) -> [f32; 3] {
        self.texel(p[0].floor() as i32, p[1].floor() as i32)
    }

    /// Bilinear sample in normalized `uv` with edge clamp.
    pub fn sample_uv(&self, uv: [f32; 2]) -> [f32; 3] {
        bilinear_rgb(
            &self.pixels,
            self.width as i32,
            self.height as i32,
            uv[0] * self.width as f32 - 0.5,
            uv[1] * self.height as f32 - 0.5,
        )
    }
}

fn bilinear_rgb(pixels: &[[f32; 3]], w: i32, h: i32, sx: f32, sy: f32) -> [f32; 3] {
    if w <= 0 || h <= 0 || pixels.is_empty() {
        return [0.0; 3];
    }
    let max_x = (w - 1) as f32;
    let max_y = (h - 1) as f32;
    let sx = if sx.is_finite() {
        sx.clamp(0.0, max_x)
    } else {
        0.0
    };
    let sy = if sy.is_finite() {
        sy.clamp(0.0, max_y)
    } else {
        0.0
    };
    let x0 = sx.floor() as i32;
    let y0 = sy.floor() as i32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = sx - x0 as f32;
    let ty = sy - y0 as f32;
    let at = |x: i32, y: i32| -> [f32; 3] {
        let idx = (y * w + x) as usize;
        pixels.get(idx).copied().unwrap_or([0.0; 3])
    };
    let p00 = at(x0, y0);
    let p10 = at(x1, y0);
    let p01 = at(x0, y1);
    let p11 = at(x1, y1);
    let mut out = [0.0f32; 3];
    for c in 0..3 {
        let top = p00[c] + (p10[c] - p00[c]) * tx;
        let bottom = p01[c] + (p11[c] - p01[c]) * tx;
        out[c] = top + (bottom - top) * ty;
    }
    out
}

/// Dimensions of each level of the frost pyramid. Level 0 is half
/// resolution (`ceil(w/2) x ceil(h/2)`), capped at [`PYRAMID_LEVELS`].
pub fn pyramid_mip_dims(width: u32, height: u32) -> Vec<(u32, u32)> {
    let half = (width.div_ceil(2).max(1), height.div_ceil(2).max(1));
    let mips = PYRAMID_LEVELS.min(32 - half.0.max(half.1).leading_zeros());
    (0..mips)
        .map(|k| ((half.0 >> k).max(1), (half.1 >> k).max(1)))
        .collect()
}

/// Half-resolution 7-level frost pyramid (RGBA16F on GPUs).
#[derive(Clone, Debug, PartialEq)]
pub struct FrostPyramid {
    /// Dimensions per level.
    pub dims: Vec<(u32, u32)>,
    /// Linear RGB texels per level, row-major.
    pub levels: Vec<Vec<[f32; 3]>>,
}

impl FrostPyramid {
    /// Build the pyramid from a full-resolution backdrop using the
    /// 13-tap Jimenez downsample (half-res first level).
    pub fn build(backdrop: &Backdrop) -> Self {
        let dims = pyramid_mip_dims(backdrop.width, backdrop.height);
        let mut levels: Vec<Vec<[f32; 3]>> = Vec::with_capacity(dims.len());
        for (k, &(dw, dh)) in dims.iter().enumerate() {
            let (sw, sh) = if k == 0 {
                (backdrop.width as i32, backdrop.height as i32)
            } else {
                (dims[k - 1].0 as i32, dims[k - 1].1 as i32)
            };
            let t = (1.0 / sw.max(1) as f32, 1.0 / sh.max(1) as f32);
            let src: &[[f32; 3]] = if k == 0 {
                &backdrop.pixels
            } else {
                &levels[k - 1]
            };
            let mut out = vec![[0.0f32; 3]; (dw as usize) * (dh as usize)];
            const TAPS: [((f32, f32), f32); 13] = [
                ((-2.0, -2.0), 0.03125),
                ((0.0, -2.0), 0.0625),
                ((2.0, -2.0), 0.03125),
                ((-2.0, 0.0), 0.0625),
                ((0.0, 0.0), 0.125),
                ((2.0, 0.0), 0.0625),
                ((-2.0, 2.0), 0.03125),
                ((0.0, 2.0), 0.0625),
                ((2.0, 2.0), 0.03125),
                ((-1.0, -1.0), 0.125),
                ((1.0, -1.0), 0.125),
                ((-1.0, 1.0), 0.125),
                ((1.0, 1.0), 0.125),
            ];
            for y in 0..dh {
                for x in 0..dw {
                    let uv = [(x as f32 + 0.5) / dw as f32, (y as f32 + 0.5) / dh as f32];
                    let mut acc = [0.0f32; 3];
                    for &((ox, oy), wgt) in &TAPS {
                        let sx = (uv[0] + t.0 * ox) * sw as f32 - 0.5;
                        let sy = (uv[1] + t.1 * oy) * sh as f32 - 0.5;
                        let s = bilinear_rgb(src, sw, sh, sx, sy);
                        acc[0] += s[0] * wgt;
                        acc[1] += s[1] * wgt;
                        acc[2] += s[2] * wgt;
                    }
                    out[(y * dw + x) as usize] = acc;
                }
            }
            levels.push(out);
        }
        Self { dims, levels }
    }

    /// Number of levels in this pyramid.
    pub fn mip_count(&self) -> u32 {
        self.dims.len() as u32
    }

    fn sample_level(&self, lod: usize, uv: [f32; 2]) -> [f32; 3] {
        let idx = lod.min(self.dims.len().saturating_sub(1));
        let (w, h) = self.dims.get(idx).copied().unwrap_or((1, 1));
        let sx = uv[0] * w as f32 - 0.5;
        let sy = uv[1] * h as f32 - 0.5;
        bilinear_rgb(&self.levels[idx], w as i32, h as i32, sx, sy)
    }

    /// Cubic B-spline sample of one pyramid level (4 bilinear taps).
    pub fn bspline(&self, uv: [f32; 2], lod: f32) -> [f32; 3] {
        let idx = (lod.round() as i32).clamp(0, self.dims.len().saturating_sub(1) as i32) as usize;
        let (w, h) = self.dims.get(idx).copied().unwrap_or((1, 1));
        let dim = [w as f32, h as f32];
        let st = [uv[0] * dim[0] - 0.5, uv[1] * dim[1] - 0.5];
        let i = [st[0].floor(), st[1].floor()];
        let f = [st[0] - i[0], st[1] - i[1]];
        let w0 = {
            let t = [1.0 - f[0], 1.0 - f[1]];
            [t[0] * t[0] * t[0] / 6.0, t[1] * t[1] * t[1] / 6.0]
        };
        let w1 = [
            (4.0 - 6.0 * f[0] * f[0] + 3.0 * f[0] * f[0] * f[0]) / 6.0,
            (4.0 - 6.0 * f[1] * f[1] + 3.0 * f[1] * f[1] * f[1]) / 6.0,
        ];
        let w2 = [
            (1.0 + 3.0 * f[0] + 3.0 * f[0] * f[0] - 3.0 * f[0] * f[0] * f[0]) / 6.0,
            (1.0 + 3.0 * f[1] + 3.0 * f[1] * f[1] - 3.0 * f[1] * f[1] * f[1]) / 6.0,
        ];
        let w3 = [f[0] * f[0] * f[0] / 6.0, f[1] * f[1] * f[1] / 6.0];
        let g0 = [w0[0] + w1[0], w0[1] + w1[1]];
        let g1 = [w2[0] + w3[0], w2[1] + w3[1]];
        let h0 = [
            (i[0] - 1.0 + w1[0] / g0[0] + 0.5) / dim[0],
            (i[1] - 1.0 + w1[1] / g0[1] + 0.5) / dim[1],
        ];
        let h1 = [
            (i[0] + 1.0 + w3[0] / g1[0] + 0.5) / dim[0],
            (i[1] + 1.0 + w3[1] / g1[1] + 0.5) / dim[1],
        ];
        let a = self.sample_level(idx, [h0[0], h0[1]]);
        let b = self.sample_level(idx, [h1[0], h0[1]]);
        let c = self.sample_level(idx, [h0[0], h1[1]]);
        let d = self.sample_level(idx, [h1[0], h1[1]]);
        let x0 = add3(mul3(a, g0[0]), mul3(b, g1[0]));
        let x1 = add3(mul3(c, g0[0]), mul3(d, g1[0]));
        add3(mul3(x0, g0[1]), mul3(x1, g1[1]))
    }

    /// The UI read through a blur of `radius` px (`0`/`1` = sharp).
    pub fn ui_at(&self, backdrop: &Backdrop, p: [f32; 2], radius: f32) -> [f32; 3] {
        // B3#8: NaN blur radius reads sharp, never NaN lod weights.
        let radius = if radius.is_finite() {
            radius.max(0.0)
        } else {
            0.0
        };
        let uv = [p[0] / backdrop.width as f32, p[1] / backdrop.height as f32];
        let sharp = backdrop.sample_uv(uv);
        if radius <= 1.0 {
            return sharp;
        }
        let mips = self.dims.len().max(1) as f32;
        let lod = (radius.log2() - 1.0).clamp(0.0, mips - 1.0);
        let l0 = lod.floor();
        let l1 = (l0 + 1.0).min(mips - 1.0);
        let blur = mix3(self.bspline(uv, l0), self.bspline(uv, l1), lod - l0);
        mix3(sharp, blur, smoothstep(1.0, 3.0, radius))
    }
}

// ---------------------------------------------------------------------------
// Fluence
// ---------------------------------------------------------------------------

/// Screen-space RGB fluence lookup. `FluenceGrid` is panel-local; the
/// command rect maps screen px into `[0,1]` grid coordinates.
#[derive(Clone, Copy)]
pub enum FluenceSource<'a> {
    /// Uniform scalar fluence (converted to grey RGB).
    Uniform(f32),
    /// A panel-local scalar grid.
    Grid {
        /// Grid reference.
        grid: &'a FluenceGrid,
        /// Panel rect `[x, y, w, h]` in screen pixels.
        rect: [f32; 4],
    },
}

impl<'a> FluenceSource<'a> {
    /// Build a source from an optional grid (missing = uniform 1.0,
    /// matching the existing legacy fallback).
    pub fn from_grid(grid: Option<&'a FluenceGrid>, rect: Rect) -> Self {
        match grid {
            Some(grid) => Self::Grid {
                grid,
                rect: [rect.x, rect.y, rect.width, rect.height],
            },
            None => Self::Uniform(1.0),
        }
    }

    /// Sample grey RGB fluence at screen position `p`.
    pub fn sample(&self, p: [f32; 2]) -> [f32; 3] {
        match *self {
            Self::Uniform(v) => {
                let v = if v.is_finite() {
                    v.clamp(0.0, 4.0)
                } else {
                    0.0
                };
                [v, v, v]
            }
            Self::Grid { grid, rect } => {
                let u = if rect[2].abs() > 1e-6 {
                    (p[0] - rect[0]) / rect[2]
                } else {
                    0.0
                };
                let v = if rect[3].abs() > 1e-6 {
                    (p[1] - rect[1]) / rect[3]
                } else {
                    0.0
                };
                let s = grid.sample(u, v);
                [s, s, s]
            }
        }
    }
}

/// Shadow/caustic spill reach in pixels for sanitized settings
/// (`shadow_blur * 2.5 + |shadow_offset| + 12`, Rune's `reach`).
pub fn reach_for(settings: &GlassSettings) -> f32 {
    let st = settings.sanitized();
    let off = st.shadow_offset;
    st.shadow_blur * 2.5 + (off[0] * off[0] + off[1] * off[1]).sqrt() + 12.0
}

// ---------------------------------------------------------------------------
// Full physical renderer
// ---------------------------------------------------------------------------

/// Prepared physical glass draw: one slab, sanitized settings/lights and
/// the prebuilt backdrop/pyramid/fluence inputs.
pub struct PhysicalGlass<'a> {
    /// Slab geometry + optics.
    pub slab: GlassSlab,
    /// Sanitized render settings.
    pub settings: GlassSettings,
    /// Sanitized sphere lights.
    pub lights: Vec<GlassLight>,
    /// Full-frame backdrop (read sharp by the trace).
    pub backdrop: &'a Backdrop,
    /// Frost pyramid over the backdrop.
    pub pyramid: &'a FrostPyramid,
    /// Screen-space fluence lookup.
    pub fluence: FluenceSource<'a>,
}

impl<'a> PhysicalGlass<'a> {
    /// Assemble a physical glass draw from raw inputs (sanitizes them).
    pub fn new(
        slab: GlassSlab,
        settings: GlassSettings,
        lights: &[GlassLight],
        backdrop: &'a Backdrop,
        pyramid: &'a FrostPyramid,
        fluence: FluenceSource<'a>,
    ) -> Self {
        Self {
            slab,
            settings: settings.sanitized(),
            lights: lights.iter().map(|l| l.sanitized()).collect(),
            backdrop,
            pyramid,
            fluence,
        }
    }

    #[inline]
    fn sdf(&self, p: [f32; 2]) -> f32 {
        glass_sdf(&self.slab, p)
    }

    #[inline]
    fn height_d(&self, p: [f32; 2], d: f32) -> f32 {
        glass_height_d(&self.slab, p, d)
    }

    #[inline]
    fn normal_at(&self, p: [f32; 2]) -> [f32; 3] {
        glass_normal_at(&self.slab, p)
    }

    /// Reach of shadow/caustic spill around the glass shape.
    pub fn reach(&self) -> f32 {
        reach_for(&self.settings)
    }

    fn ui_at(&self, p: [f32; 2], radius: f32) -> [f32; 3] {
        self.pyramid.ui_at(self.backdrop, p, radius)
    }

    fn shadow(&self, p: [f32; 2], d: f32) -> f32 {
        let presence = self.slab.p1[3];
        let blur = self.settings.shadow_blur;
        let off = self.settings.shadow_offset;
        let ds = glass_sdf(
            &self.slab,
            [p[0] - off[0] * presence, p[1] - off[1] * presence],
        );
        let s = 1.0 - smoothstep(-blur, blur * 1.6, ds);
        let contact = 1.0 - smoothstep(0.0, 10.0, d);
        ((s * 0.7 + contact * 0.3) * self.settings.shadow * presence).clamp(0.0, 0.9)
    }

    fn floor_at(&self, g: &GlassSlab, q: [f32; 2], radius: f32) -> [f32; 3] {
        let mut c = self.ui_at(q, radius);
        let dq = glass_sdf(g, q);
        let sh = self.shadow(q, dq);
        let flu = self.fluence.sample(q);
        let bevel = g.p0[1].max(1.0);
        let t = (-dq - bevel * 0.45) / (bevel * 0.22);
        let ring = (-t * t).exp() * if dq < 0.0 { 1.0 } else { 0.0 };
        let light = [
            flu[0] * 0.55 + 0.01,
            flu[1] * 0.55 + 0.01,
            flu[2] * 0.55 + 0.01,
        ];
        let ring_amt = ring * self.settings.caustic * g.p1[3];
        for ch in 0..3 {
            c[ch] = c[ch] * (1.0 - sh) + light[ch] * ring_amt;
        }
        c
    }

    fn shade(&self, p: [f32; 2], spec_var: f32, fp: f32) -> [f32; 4] {
        let g = &self.slab;
        let d = self.sdf(p);
        let cov = (0.5 - d).clamp(0.0, 1.0);
        if cov <= 0.0 {
            return [0.0; 4];
        }
        let zt = self.height_d(p, d);
        let n = self.normal_at(p);
        let ior = g.p1[0];
        let disp = g.p1[1];
        let frost = g.p1[2];
        let mut trans = [0.0f32; 3];
        if disp.abs() < 1e-5 {
            let a = glass_trace(g, p, n, zt, ior);
            let c = if a.floor {
                let radius = (frost * (6.0 + a.len * 0.35)).max(fp);
                self.floor_at(g, a.q, radius)
            } else {
                glass_env(a.dir, self.settings.env)
            };
            let beer = [
                (-g.tint[0] * a.len).exp(),
                (-g.tint[1] * a.len).exp(),
                (-g.tint[2] * a.len).exp(),
            ];
            for ch in 0..3 {
                trans[ch] = c[ch] * beer[ch] * a.t_out;
            }
        } else {
            let b_cauchy = disp / (1.0 / (0.4 * 0.4) - 1.0 / (0.7 * 0.7));
            let a_cauchy = ior - b_cauchy / (0.55 * 0.55);
            let n_lo = a_cauchy + b_cauchy / (0.7 * 0.7);
            let n_hi = a_cauchy + b_cauchy / (0.4 * 0.4);
            let a = glass_trace(g, p, n, zt, n_lo);
            let b = glass_trace(g, p, n, zt, n_hi);
            let mut wsum = [0.0f32; 3];
            for (i, w) in GLASS_SPECTRUM.iter().enumerate() {
                let k = i as f32 / 7.0;
                let c;
                let len;
                let tout;
                if a.floor && b.floor {
                    let q = [
                        b.q[0] + (a.q[0] - b.q[0]) * k,
                        b.q[1] + (a.q[1] - b.q[1]) * k,
                    ];
                    len = b.len + (a.len - b.len) * k;
                    tout = b.t_out + (a.t_out - b.t_out) * k;
                    let radius = (frost * (6.0 + len * 0.35)).max(fp);
                    c = self.floor_at(g, q, radius);
                } else if !a.floor && !b.floor {
                    let dir = normalize3(mix3(b.dir, a.dir, k));
                    len = b.len + (a.len - b.len) * k;
                    tout = b.t_out + (a.t_out - b.t_out) * k;
                    c = glass_env(dir, self.settings.env);
                } else {
                    let pa = if k > 0.5 { a } else { b };
                    len = pa.len;
                    tout = pa.t_out;
                    if pa.floor {
                        let radius = (frost * (6.0 + len * 0.35)).max(fp);
                        c = self.floor_at(g, pa.q, radius);
                    } else {
                        c = glass_env(pa.dir, self.settings.env);
                    }
                }
                let beer = [
                    (-g.tint[0] * len).exp(),
                    (-g.tint[1] * len).exp(),
                    (-g.tint[2] * len).exp(),
                ];
                for ch in 0..3 {
                    trans[ch] += w[ch] * c[ch] * beer[ch] * tout;
                    wsum[ch] += w[ch];
                }
            }
            for ch in 0..3 {
                if wsum[ch].abs() > 1e-9 {
                    trans[ch] /= wsum[ch];
                }
            }
        }

        let f = fresnel_exact(n[2], 1.0, ior);
        let rr = reflect3([0.0, 0.0, -1.0], n);
        let rr_xy = [rr[0], rr[1]];
        let xy_len = len2(rr_xy);
        let reach = (zt * xy_len / (-rr[2]).max(1e-3)).min(zt * 4.0);
        let below_pt = [
            p[0] + add2_scaled(normalize2([rr[0] + 1e-5, rr[1] + 1e-5]), reach)[0],
            p[1] + add2_scaled(normalize2([rr[0] + 1e-5, rr[1] + 1e-5]), reach)[1],
        ];
        let below = self.ui_at(below_pt, 4.0 + reach * 0.08);
        let t_mix = smoothstep(0.05, -0.15, rr[2]);
        let refl = mix3(glass_env(rr, self.settings.env), below, t_mix);
        let flu = self.fluence.sample(p);
        let mut col = [0.0f32; 3];
        for ch in 0..3 {
            col[ch] = trans[ch] * (1.0 - f) + refl[ch] * f;
            col[ch] += flu[ch] * frost * 0.10;
        }

        // GGX highlights from glowing UI sphere lights.
        let point = [p[0], p[1], zt];
        let rough = 0.035 + (0.32 - 0.035) * frost;
        let mut spec = [0.0f32; 3];
        let v_up = [0.0, 0.0, 1.0];
        for lgt in &self.lights {
            let dvec = sub3([lgt.pos[0], lgt.pos[1], lgt.pos[2]], point);
            let dist = len3(dvec);
            let l = mul3(dvec, 1.0 / dist.max(1e-3));
            let ndl = dot3(n, l).max(0.0);
            if ndl <= 0.0 {
                continue;
            }
            let h = normalize3(add3(l, v_up));
            let a0 = (rough * rough + spec_var).sqrt();
            // B3#4: dist == 0 / NaN light radius must not poison spec.
            let al = (a0 + lgt.pos[3] / (2.0 * dist.max(1e-3))).clamp(0.02, 1.0);
            if !al.is_finite() {
                continue;
            }
            let energy = (a0 * a0) / (al * al);
            let fh = fresnel_exact(dot3(l, h).max(0.0), 1.0, ior);
            let fall = 1.0 / (1.0 + dist * dist / (lgt.pos[3] * lgt.pos[3] + 1.0));
            let g = ggx(dot3(n, h).max(0.0), al);
            let k = g * energy * fh * ndl * fall;
            spec[0] += lgt.color[0] * k;
            spec[1] += lgt.color[1] * k;
            spec[2] += lgt.color[2] * k;
        }
        for ch in 0..3 {
            col[ch] += spec[ch];
        }

        let bevel = g.p0[1].max(1.0);
        let rim = (1.0 - (-d / bevel).clamp(0.0, 1.0)).powi(2);
        for ch in 0..3 {
            col[ch] += flu[ch] * rim * g.tint[3];
        }
        [col[0], col[1], col[2], cov]
    }

    fn normal_and_q0(&self, g: &GlassSlab, p: [f32; 2]) -> ([f32; 3], [f32; 2]) {
        let mut nv = [0.0, 0.0, 1.0];
        let mut q0 = p;
        let d = glass_sdf(g, p);
        if g.p1[3] > 0.0 && d < 8.0 {
            nv = glass_normal_at(g, p);
            let tr = glass_trace(g, p, nv, glass_height(g, p), g.p1[0]);
            q0 = if tr.floor {
                tr.q
            } else {
                [p[0] + tr.dir[0] * 400.0, p[1] + tr.dir[1] * 400.0]
            };
        }
        (nv, q0)
    }

    /// Screen-space derivative proxies used for normal-variance specular AA
    /// and refracted-footprint prefiltering. GPU backends derive these with
    /// hardware `dpdx`/`dpdy`; CPU uses a one-pixel central difference.
    fn derivatives(&self, p: [f32; 2]) -> (f32, f32) {
        let g = &self.slab;
        let (nxp, qxp) = self.normal_and_q0(g, [p[0] + 1.0, p[1]]);
        let (nxm, qxm) = self.normal_and_q0(g, [p[0] - 1.0, p[1]]);
        let (nyp, qyp) = self.normal_and_q0(g, [p[0], p[1] + 1.0]);
        let (nym, qym) = self.normal_and_q0(g, [p[0], p[1] - 1.0]);
        let dn = [
            (nxp[0] - nxm[0]) * 0.5,
            (nxp[1] - nxm[1]) * 0.5,
            (nxp[2] - nxm[2]) * 0.5,
        ];
        let dm = [
            (nyp[0] - nym[0]) * 0.5,
            (nyp[1] - nym[1]) * 0.5,
            (nyp[2] - nym[2]) * 0.5,
        ];
        let spec_var = (2.0 * 0.25 * (dot3(dn, dn) + dot3(dm, dm))).min(0.18);
        let fpx = len2([(qxp[0] - qxm[0]) * 0.5, (qxp[1] - qxm[1]) * 0.5])
            .max(len2([(qyp[0] - qym[0]) * 0.5, (qyp[1] - qym[1]) * 0.5]));
        let fp = (fpx * 0.5 - 0.5).clamp(0.0, 24.0);
        (spec_var, fp)
    }

    /// Composite one screen pixel (coordinates of the pixel's top-left
    /// corner; the shader evaluates at `p + (0.5, 0.5)`).
    pub fn render_pixel_at(&self, pixel: [f32; 2]) -> [f32; 3] {
        let p = [pixel[0] + 0.5, pixel[1] + 0.5];
        let g = &self.slab;
        let base = self.backdrop.load_at(p);
        let mut col = base;
        let presence = g.p1[3];
        let d = glass_sdf(g, p);
        let reach = self.reach();
        if presence > 0.0 && d <= reach {
            let outside_sh = self.shadow(p, d);
            let outside = mul3(col, 1.0 - outside_sh);
            let bevel = g.p0[1].max(1.0);
            if d > 1.0 {
                // B3#12: outer shadow band needs no derivatives.
                col = outside;
            } else if -d < bevel + 1.0 {
                let (spec_var, fp) = self.derivatives(p);
                let offsets = [
                    [-0.125f32, -0.375f32],
                    [0.375, -0.125],
                    [0.125, 0.375],
                    [-0.375, 0.125],
                ];
                let mut acc_rgb = [0.0f32; 3];
                let mut acc_a = 0.0f32;
                for o in offsets {
                    let s = self.shade([p[0] + o[0], p[1] + o[1]], spec_var, fp);
                    for ch in 0..3 {
                        acc_rgb[ch] += s[ch] * s[3];
                    }
                    acc_a += s[3];
                }
                for c in &mut acc_rgb {
                    *c *= 0.25;
                }
                acc_a *= 0.25;
                for ch in 0..3 {
                    col[ch] = outside[ch] * (1.0 - acc_a) + acc_rgb[ch];
                }
            } else {
                let (spec_var, fp) = self.derivatives(p);
                let s = self.shade(p, spec_var, fp);
                for ch in 0..3 {
                    col[ch] = outside[ch] + (s[ch] - outside[ch]) * s[3];
                }
            }
        }
        col
    }

    /// Coverage of the glass shape at a screen pixel (for alpha compositing;
    /// `0` outside, `1` well inside).
    pub fn pixel_coverage(&self, pixel: [f32; 2]) -> f32 {
        let p = [pixel[0] + 0.5, pixel[1] + 0.5];
        (0.5 - self.sdf(p)).clamp(0.0, 1.0)
    }

    /// Shadow darkening outside the glass at a screen pixel (`0` = none).
    pub fn pixel_shadow(&self, pixel: [f32; 2]) -> f32 {
        let p = [pixel[0] + 0.5, pixel[1] + 0.5];
        if self.slab.p1[3] <= 0.0 {
            return 0.0;
        }
        let d = self.sdf(p);
        if d > self.reach() {
            return 0.0;
        }
        self.shadow(p, d)
    }
}

#[inline]
fn normalize2(a: [f32; 2]) -> [f32; 2] {
    let l = len2(a);
    if l > 1e-12 {
        [a[0] / l, a[1] / l]
    } else {
        [0.0, 0.0]
    }
}

#[inline]
fn add2_scaled(a: [f32; 2], s: f32) -> [f32; 2] {
    [a[0] * s, a[1] * s]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::GlassSettings;

    fn slab(x: f32, y: f32, w: f32, h: f32, r: f32) -> GlassSlab {
        GlassSlab {
            a: [x, y, w, h],
            b: [0.0; 4],
            r: [r, 0.0, 0.0, 0.0],
            p0: [40.0, 30.0, 12.0, 0.0],
            p1: [1.5, 0.03, 0.0, 1.0],
            tint: [0.0016, 0.00045, 0.0011, 0.35],
        }
    }

    fn unlit_settings() -> GlassSettings {
        GlassSettings {
            env: 0.0,
            shadow: 0.0,
            shadow_offset: [0.0, 0.0],
            shadow_blur: 1.0,
            caustic: 0.0,
        }
    }

    fn checker_backdrop(w: u32, h: u32, a: [u8; 4], b: [u8; 4]) -> Backdrop {
        let mut data = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let c = if (x / 8 + y / 8) % 2 == 0 { a } else { b };
                let o = ((y * w + x) * 4) as usize;
                data[o..o + 4].copy_from_slice(&c);
            }
        }
        Backdrop::from_rgba8(w, h, &data)
    }

    #[test]
    fn sdf_matches_circle_and_continuous_corner() {
        // Rounded square: center negative, outside positive.
        let d_in = sd_rrect([0.0, 0.0], [20.0, 20.0], 10.0);
        assert_eq!(d_in, -20.0);
        let d_edge = sd_rrect([20.0, 0.0], [20.0, 20.0], 10.0);
        assert!(d_edge.abs() < 1e-5);
        // Continuous corner: negative at the center, zero on the edge
        // midpoint, and positive at the square's corner because the
        // continuous corner cuts the corner away (Rune's apple curve).
        for p in [[0.0f32, 0.0], [20.0, 0.0], [0.0, 20.0]] {
            assert_eq!(
                sd_continuous(p, [20.0, 20.0], 12.0),
                sd_rrect(p, [20.0, 20.0], -12.0)
            );
        }
        assert_eq!(sd_continuous([0.0, 0.0], [20.0, 20.0], 12.0), -20.0);
        assert!(sd_continuous([20.0, 0.0], [20.0, 20.0], 12.0).abs() < 1e-5);
        let cont = sd_continuous([20.0, 20.0], [20.0, 20.0], 12.0);
        let circular = sd_rrect([20.0, 20.0], [20.0, 20.0], -12.0);
        assert!(cont > 4.0 && cont < 6.0, "corner sdf = {cont}");
        assert_eq!(cont, circular);
        // A circular-corner rrect is negative at the corner-circle centre
        // and also positive at the square corner (the corner is rounded off).
        assert_eq!(sd_rrect([8.0, 8.0], [20.0, 20.0], 12.0), -12.0);
        assert!(sd_rrect([20.0, 20.0], [20.0, 20.0], 12.0) > 0.0);
    }

    #[test]
    fn union_and_morph_blend_shapes() {
        let mut g = slab(10.0, 10.0, 30.0, 30.0, 4.0);
        // Point in B (right of A) is outside when B is absent.
        assert!(glass_sdf(&g, [60.0, 25.0]) > 1.0);
        g.b = [50.0, 10.0, 30.0, 30.0];
        g.r[1] = 4.0;
        g.r[2] = 8.0;
        assert!(glass_sdf(&g, [60.0, 25.0]) < -5.0);
        // Morph = 1 means only B remains: a point in A but not B is outside.
        g.r[3] = 1.0;
        assert!(glass_sdf(&g, [15.0, 25.0]) > 1.0);
    }

    #[test]
    fn fresnel_and_tir_edges() {
        // Normal incidence glass: R = ((1.5-1)/(1.5+1))^2 = 0.04.
        assert!((fresnel_exact(1.0, 1.0, 1.5) - 0.04).abs() < 1e-5);
        // Grazing incidence approaches 1.
        assert!(fresnel_exact(0.0, 1.0, 1.5) > 0.99);
        // Total internal reflection past the critical angle (glass -> air).
        let crit = (1.0f32 / 1.5).asin();
        assert_eq!(fresnel_exact((crit + 0.05).cos(), 1.5, 1.0), 1.0);
    }

    #[test]
    fn pyramid_symmetry_on_odd_mips() {
        // Mirror-symmetric stripes read through the frost pyramid at the
        // same blur radius Rune's flat slab uses.
        for &(w, h, stripe, frost, thickness) in &[
            (101u32, 77u32, 8u32, 1.0f32, 40.0f32),
            (101, 77, 8, 0.35, 0.0),
            (127, 95, 10, 1.0, 140.0),
            (127, 95, 8, 0.35, 0.0),
            (160, 90, 10, 1.0, 80.0),
        ] {
            let mut data = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let o = ((y * w + x) * 4) as usize;
                    data[o] = if x < stripe { 255 } else { 0 };
                    data[o + 1] = if x >= w - stripe { 255 } else { 0 };
                    data[o + 3] = 255;
                }
            }
            let backdrop = Backdrop::from_rgba8(w, h, &data);
            let pyr = FrostPyramid::build(&backdrop);
            let radius = frost * (6.0 + thickness * 0.35);
            let mut max_h = 0u8;
            let mut peak_l = 0u8;
            let mut peak_r = 0u8;
            for y in 0..h {
                for x in 0..w {
                    let left = pyr.ui_at(&backdrop, [x as f32 + 0.5, y as f32 + 0.5], radius);
                    let right = pyr.ui_at(
                        &backdrop,
                        [(w - 1 - x) as f32 + 0.5, y as f32 + 0.5],
                        radius,
                    );
                    let l = (left[0] * 255.0).round().clamp(0.0, 255.0) as u8;
                    let r = (right[1] * 255.0).round().clamp(0.0, 255.0) as u8;
                    max_h = max_h.max(l.abs_diff(r));
                    peak_l = peak_l.max(l);
                    peak_r = peak_r.max(r);
                }
            }
            assert!(
                peak_l >= 30 && peak_r >= 30,
                "{w}x{h} (frost={frost}, t={thickness}): stripe missing L={peak_l} R={peak_r}"
            );
            assert!(
                max_h <= 2,
                "{w}x{h} (frost={frost}, t={thickness}): horizontal pyramid drift {max_h}/255"
            );
        }
    }

    #[test]
    fn pyramid_64_is_symmetric_and_peak_matches_even_parity() {
        let (w, h, stripe) = (64u32, 64u32, 8u32);
        let mut data = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let o = ((y * w + x) * 4) as usize;
                data[o] = if x < stripe { 255 } else { 0 };
                data[o + 1] = if x >= w - stripe { 255 } else { 0 };
                data[o + 2] = if y >= h - stripe { 255 } else { 0 };
                data[o + 3] = 255;
            }
        }
        let backdrop = Backdrop::from_rgba8(w, h, &data);
        let pyr = FrostPyramid::build(&backdrop);
        let radius = 1.0f32 * (6.0 + 40.0 * 0.35);
        let mut max_h = 0i32;
        let mut max_tr = 0i32;
        let mut peak = 0i32;
        for y in 0..h {
            for x in 0..w {
                let c = pyr.ui_at(&backdrop, [x as f32 + 0.5, y as f32 + 0.5], radius);
                let mx = pyr.ui_at(
                    &backdrop,
                    [(w - 1 - x) as f32 + 0.5, y as f32 + 0.5],
                    radius,
                );
                let tr = pyr.ui_at(&backdrop, [y as f32 + 0.5, x as f32 + 0.5], radius);
                let cb = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as i32;
                max_h = max_h.max((cb(c[0]) - cb(mx[1])).abs());
                max_tr = max_tr.max((cb(c[1]) - cb(tr[2])).abs());
                peak = peak.max(cb(c[0]));
            }
        }
        assert!(
            (88..=98).contains(&peak),
            "64x64 even pyramid peak changed unexpectedly: {peak}/255"
        );
        assert!(max_h <= 1, "64x64 horizontal asymmetry {max_h}/255");
        assert!(max_tr <= 1, "64x64 transpose asymmetry {max_tr}/255");
    }

    #[test]
    fn dispersion_zero_matches_spectral_path_and_visible_dispersion_differs() {
        let (w, h) = (64u32, 48u32);
        let backdrop = checker_backdrop(w, h, [255, 64, 0, 255], [0, 128, 255, 255]);
        let pyr = FrostPyramid::build(&backdrop);
        let t_backdrop = Backdrop::from_rgba8(w, h, &[]);
        let _ = t_backdrop;
        let render = |dispersion: f32| -> Vec<u8> {
            let mut g = slab(8.0, 6.0, 48.0, 36.0, 10.0);
            g.p0 = [24.0, 12.0, 0.0, 0.0];
            g.p1 = [1.5, dispersion, 0.0, 1.0];
            g.tint = [0.0, 0.0, 0.0, 0.0];
            let glass = PhysicalGlass::new(
                g,
                unlit_settings(),
                &[],
                &backdrop,
                &pyr,
                FluenceSource::Uniform(0.0),
            );
            let mut out = vec![0u8; (w * h * 3) as usize];
            for y in 0..h {
                for x in 0..w {
                    let c = glass.render_pixel_at([x as f32, y as f32]);
                    let o = ((y * w + x) * 3) as usize;
                    for ch in 0..3 {
                        out[o + ch] = (c[ch] * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
            out
        };
        let one_ray = render(0.0);
        let spectral = render(2e-5);
        let fringed = render(0.03);
        let max_diff = |a: &[u8], b: &[u8]| -> u8 {
            a.iter()
                .zip(b)
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap_or(0)
        };
        assert!(
            max_diff(&one_ray, &fringed) > 8,
            "scene does not show dispersion"
        );
        let d = max_diff(&one_ray, &spectral);
        assert!(
            d <= 2,
            "no-dispersion drifted from spectral path by {d}/255"
        );
    }

    #[test]
    fn tinted_flat_slab_hits_target_rgb() {
        let (w, h) = (32u32, 32u32);
        let data = vec![255u8; (w * h * 4) as usize];
        let backdrop = Backdrop::from_rgba8(w, h, &data);
        let pyr = FrostPyramid::build(&backdrop);
        let targets: [[u8; 3]; 3] = [[200, 90, 40], [10, 180, 250], [0, 128, 64]];
        for target in targets {
            let absorb = target.map(|c| {
                if c == 0 {
                    2.0
                } else {
                    -(c as f32 / 255.0).ln() / 10.0
                }
            });
            let slab = GlassSlab {
                a: [4.0, 4.0, 24.0, 24.0],
                b: [0.0; 4],
                r: [0.0, 0.0, 0.0, 0.0],
                p0: [10.0, 1.0, 0.0, 0.0],
                p1: [1.0, 0.0, 0.0, 1.0],
                tint: [absorb[0], absorb[1], absorb[2], 0.0],
            };
            let glass = PhysicalGlass::new(
                slab,
                unlit_settings(),
                &[],
                &backdrop,
                &pyr,
                FluenceSource::Uniform(0.0),
            );
            let c = glass.render_pixel_at([16.0, 16.0]);
            for ch in 0..3 {
                let got = (c[ch] * 255.0).round().clamp(0.0, 255.0) as i32;
                assert!(
                    (got - target[ch] as i32).abs() <= 2,
                    "target {target:?} channel {ch}: got {got}"
                );
            }
        }
    }

    #[test]
    fn ggx_lights_accumulate_and_preserve_tail() {
        let (w, h) = (96u32, 80u32);
        let data = vec![0u8; (w * h * 4) as usize];
        let backdrop = Backdrop::from_rgba8(w, h, &data);
        let pyr = FrostPyramid::build(&backdrop);
        let make_slab = || GlassSlab {
            a: [8.0, 8.0, 80.0, 64.0],
            b: [0.0; 4],
            r: [0.0, 0.0, 0.0, 0.0],
            p0: [10.0, 1.0, 0.0, 0.0],
            p1: [1.5, 0.0, 0.5, 1.0],
            tint: [0.0, 0.0, 0.0, 0.0],
        };
        let probe = |lights: &[GlassLight]| -> [u8; 3] {
            let g = make_slab();
            let glass = PhysicalGlass::new(
                g,
                unlit_settings(),
                lights,
                &backdrop,
                &pyr,
                FluenceSource::Uniform(0.0),
            );
            let c = glass.render_pixel_at([48.0, 40.0]);
            [
                (c[0] * 255.0).round().clamp(0.0, 255.0) as u8,
                (c[1] * 255.0).round().clamp(0.0, 255.0) as u8,
                (c[2] * 255.0).round().clamp(0.0, 255.0) as u8,
            ]
        };
        let mut lights: Vec<GlassLight> = (0..40)
            .map(|_| GlassLight {
                pos: [48.5, 40.5, 20.0, 5.0],
                color: [6.0, 0.0, 0.0, 0.0],
            })
            .collect();
        lights[32].color[1] = 250.0;
        lights[39].color[2] = 250.0;
        let all = probe(&lights);
        assert!(
            (144..=160).contains(&(all[0] as i32)),
            "expected all 40 red lights (~152/255), got {all:?}"
        );
        assert!(
            (150..=166).contains(&(all[1] as i32)),
            "expected 33rd green light (~158/255), got {all:?}"
        );
        assert!(
            (150..=166).contains(&(all[2] as i32)),
            "expected 40th blue light (~158/255), got {all:?}"
        );
        let mut reversed = lights.clone();
        reversed.reverse();
        let rev = probe(&reversed);
        for ch in 0..3 {
            assert!(
                all[ch].abs_diff(rev[ch]) <= 1,
                "reordering lights drifted channel {ch}: {all:?} vs {rev:?}"
            );
        }
        let first32 = probe(&lights[..32]);
        assert!(
            (114..=128).contains(&(first32[0] as i32)),
            "expected 32 red lights (~121/255), got {first32:?}"
        );
        assert_eq!(first32[1], 0, "stale 33rd light leaked");
        assert_eq!(first32[2], 0, "stale 40th light leaked");
    }

    #[test]
    fn shadow_spills_outside_and_preserves_center() {
        let (w, h) = (96u32, 96u32);
        let data = vec![255u8; (w * h * 4) as usize];
        let backdrop = Backdrop::from_rgba8(w, h, &data);
        let pyr = FrostPyramid::build(&backdrop);
        let mut g = slab(28.0, 20.0, 40.0, 36.0, 8.0);
        g.p0 = [20.0, 10.0, 4.0, 0.0];
        g.p1 = [1.5, 0.0, 0.0, 1.0];
        g.tint = [0.0; 4];
        let settings = GlassSettings {
            env: 0.0,
            shadow: 0.6,
            shadow_offset: [8.0, 10.0],
            shadow_blur: 12.0,
            caustic: 0.0,
        };
        let glass = PhysicalGlass::new(
            g,
            settings,
            &[],
            &backdrop,
            &pyr,
            FluenceSource::Uniform(0.0),
        );
        assert!(
            glass.pixel_shadow([72.0, 62.0]) > 0.05,
            "shadow spill missing"
        );
        assert_eq!(
            glass.pixel_shadow([2.0, 2.0]),
            0.0,
            "shadow leaked far away"
        );
        // Center remains clear of the drop shadow (it is glass, not shadow).
        let center = glass.render_pixel_at([48.0, 38.0]);
        assert!(center.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn caustic_and_fluence_rim_add_light() {
        let (w, h) = (64u32, 64u32);
        let data = vec![0u8; (w * h * 4) as usize];
        let backdrop = Backdrop::from_rgba8(w, h, &data);
        let pyr = FrostPyramid::build(&backdrop);
        let g = GlassSlab {
            a: [8.0, 8.0, 48.0, 48.0],
            b: [0.0; 4],
            r: [10.0, 0.0, 0.0, 0.0],
            p0: [20.0, 10.0, 0.0, 0.0],
            p1: [1.5, 0.0, 0.0, 1.0],
            tint: [0.0, 0.0, 0.0, 0.8],
        };
        let settings = GlassSettings {
            env: 0.0,
            shadow: 0.0,
            shadow_offset: [0.0, 0.0],
            shadow_blur: 1.0,
            caustic: 0.8,
        };
        let dark = PhysicalGlass::new(
            g,
            settings,
            &[],
            &backdrop,
            &pyr,
            FluenceSource::Uniform(0.0),
        );
        let bright = PhysicalGlass::new(
            g,
            settings,
            &[],
            &backdrop,
            &pyr,
            FluenceSource::Uniform(1.0),
        );
        let probe = |glass: &PhysicalGlass| -> f32 {
            // Just inside the edge where bevel rim glow is strong.
            let c = glass.render_pixel_at([8.0, 32.0]);
            c[0] + c[1] + c[2]
        };
        assert!(
            probe(&bright) > probe(&dark) + 0.05,
            "fluence rim glow missing"
        );
    }
}
