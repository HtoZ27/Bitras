//! Alpha-heightmap lighting math (F-076, audit #41 remainder):
//! shared by the software backend's CPU pass; the GPU shaders
//! mirror these formulas (see `filtered()` lighting branches).
//!
//! Normals follow the SVG model: with alpha gradients estimated
//! over `kernel_unit_length` pixels,
//! `N = normalize(-dA/dx * surfaceScale, -dA/dy * surfaceScale, 1)`.
//! The view vector is (0,0,1) (viewer at infinity along z).
//! Point/spot positions are in surface pixels (z toward viewer).

use crate::scene::{LightSource, Lighting};

#[allow(clippy::manual_clamp)]
fn sanitized_f64(v: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn sanitized_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

/// Dielectric index of refraction at 550 nm. Non-finite input falls
/// back to water-like 1.33; finite values clamp to `[1.0, 2.5]`.
pub fn sanitized_ior(ior_550nm: f32) -> f32 {
    sanitized_f32(ior_550nm, 1.33).clamp(1.0, 2.5)
}

/// Beer-Lambert absorption coefficient in RGB channel order, clamped
/// so one pixel cannot amplify a backdrop sample. Non-finite channels
/// become 0 before clamping.
pub fn sanitized_absorption(absorption_rgb_per_px: [f32; 3]) -> [f32; 3] {
    absorption_rgb_per_px.map(|v| {
        let v = if v.is_finite() { v } else { 0.0 };
        v.clamp(0.0, 0.25)
    })
}

/// Resolution cap for the CPU fluence grid: at most 256 cells per
/// axis (65,536 evaluations per lit-glass panel, one frame-local grid).
pub const MAX_FLUENCE_RESOLUTION: usize = 256;

/// Legacy Bitras fresnel rim coefficient. The lit-glass path keeps
/// this value as its default rim strength for backward parity.
pub const LEGACY_GLASS_EDGE: f64 = 0.35;

/// Render-wide settings for the physical glass slab model (Rune's
/// `GlassSettings`): environment reflection strength, drop-shadow
/// strength/offset/blur, and caustic ring strength. Only consumed by
/// [`GlassOptics::physical`] mode; the stylized/default path ignores it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassSettings {
    /// Environment (studio) reflection strength.
    pub env: f32,
    /// Drop shadow strength on the UI around the glass.
    pub shadow: f32,
    /// Shadow offset in device pixels (x, y).
    pub shadow_offset: [f32; 2],
    /// Shadow blur radius in device pixels.
    pub shadow_blur: f32,
    /// Caustic ring strength where the bevel focuses light.
    pub caustic: f32,
}

impl Default for GlassSettings {
    fn default() -> Self {
        Self {
            env: 1.0,
            shadow: 0.35,
            shadow_offset: [8.0, 22.0],
            shadow_blur: 30.0,
            caustic: 0.6,
        }
    }
}

impl GlassSettings {
    /// Clamp every field deterministically; non-finite values fall back
    /// to the corresponding [`GlassSettings::default`] value.
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        let offset = [
            sanitized_f32(self.shadow_offset[0], d.shadow_offset[0]).clamp(-512.0, 512.0),
            sanitized_f32(self.shadow_offset[1], d.shadow_offset[1]).clamp(-512.0, 512.0),
        ];
        Self {
            env: sanitized_f32(self.env, d.env).clamp(0.0, 4.0),
            shadow: sanitized_f32(self.shadow, d.shadow).clamp(0.0, 1.0),
            shadow_offset: offset,
            shadow_blur: sanitized_f32(self.shadow_blur, d.shadow_blur).clamp(0.0, 256.0),
            caustic: sanitized_f32(self.caustic, d.caustic).clamp(0.0, 4.0),
        }
    }
}

/// A glowing UI element approximated as a sphere light for the physical
/// glass's GGX highlights. `pos = [x, y, z, radius]`, `color = [r, g, b, _]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassLight {
    /// Center (x, y) in screen pixels, height `z` above the UI, and sphere radius.
    pub pos: [f32; 4],
    /// RGB intensity (linear, unbounded).
    pub color: [f32; 4],
}

impl GlassLight {
    /// Construct a finite sphere light; non-finite inputs clamp to zero.
    pub fn sanitized(&self) -> Self {
        Self {
            pos: [
                sanitized_f32(self.pos[0], 0.0),
                sanitized_f32(self.pos[1], 0.0),
                sanitized_f32(self.pos[2], 0.0),
                sanitized_f32(self.pos[3], 0.0).max(0.0),
            ],
            color: [
                sanitized_f32(self.color[0], 0.0),
                sanitized_f32(self.color[1], 0.0),
                sanitized_f32(self.color[2], 0.0),
                sanitized_f32(self.color[3], 0.0),
            ],
        }
    }
}

/// Stylized glass optics derived from Rune's `rune-light::Glass`
/// parameters, reduced to the terms a flat 2D panel can evaluate
/// honestly: dielectric IOR, RGB dispersion, frost, Beer-Lambert
/// absorption, bevel width, and normal-based Fresnel shading.
///
/// Zero values are meaningful defaults, not "unset": thickness 0
/// disables refraction, frost 0 with bevel 0 recovers the legacy
/// 3px distance rim, and `rim_strength` defaults to a modest
/// `0.35` only when constructed through [`GlassOptics::default`].
///
/// Setting [`GlassOptics::physical`] opts into Rune's full thick-slab
/// model (Snell/Fresnel/TIR trace, Cauchy dispersion, frost pyramid,
/// GGX lights, shadow/caustic, studio environment). It is opt-in so the
/// default and stylized paths keep their existing pixels unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassOptics {
    /// Glass slab thickness in device pixels (0 = flat panel).
    pub thickness_px: f32,
    /// Bevel/dome width in pixels; 0 selects the legacy 3px rim.
    pub bevel_px: f32,
    /// Dielectric IOR at 550 nm.
    pub ior_550nm: f32,
    /// Dispersion `n(400nm) - n(700nm)`; 0 = achromatic.
    pub dispersion: f32,
    /// Frost amount `0..=1`: widens the apparent bevel and mixes the
    /// refracted backdrop toward white.
    pub frost: f32,
    /// Beer-Lambert absorption per travelled pixel, RGB order.
    pub absorption_rgb_per_px: [f32; 3],
    /// Rim/Fresnel contribution strength. Default 0.35 via
    /// [`GlassOptics::default`]; the lit shader multiplies it by
    /// normalized fluence.
    pub rim_strength: f32,
    /// Normal tilt across the bevel in degrees, `0..=30`. 0 keeps the
    /// legacy distance-only rim.
    pub normal_tilt_deg: f32,
    /// Opt into the full physical slab model. Default `false` keeps the
    /// legacy/stylized path byte-identical.
    pub physical: bool,
    /// Bottom face height above the UI (gap) in pixels.
    pub gap_px: f32,
    /// Extra convex top height in pixels (magnifying dome).
    pub dome_px: f32,
    /// Presence `0..=1`: scales thickness, dome and shadow (Rune's curve).
    pub presence: f32,
    /// GI rim glow strength fed by fluence (Rune `Glass.tint.w`).
    pub rim_glow: f32,
    /// Physical SDF corner radius in pixels: 0 inherits the command's
    /// `border_radius[0]`, negative selects Apple's continuous corner
    /// with `|radius|` (Rune's `r < 0` convention).
    pub shape_radius_px: f32,
    /// Optional second shape `[x, y, w, h]` for smooth union/morph
    /// (`w <= 0` disables it, matching Rune's `Glass::union`).
    pub shape_b_rect: [f32; 4],
    /// Corner radius of the second shape (negative = continuous).
    pub shape_b_radius_px: f32,
    /// Smooth-union blend radius `k` in pixels.
    pub union_k_px: f32,
    /// Morph from union(A, B) (0) to B (1).
    pub morph: f32,
    /// Render-wide physical settings (env, shadow, caustic).
    pub settings: GlassSettings,
}

impl Default for GlassOptics {
    fn default() -> Self {
        Self {
            thickness_px: 0.0,
            bevel_px: 0.0,
            ior_550nm: 1.52,
            dispersion: 0.0,
            frost: 0.0,
            absorption_rgb_per_px: [0.0; 3],
            rim_strength: 0.35,
            normal_tilt_deg: 0.0,
            physical: false,
            gap_px: 0.0,
            dome_px: 0.0,
            presence: 1.0,
            rim_glow: 0.0,
            shape_radius_px: 0.0,
            shape_b_rect: [0.0; 4],
            shape_b_radius_px: 0.0,
            union_k_px: 0.0,
            morph: 0.0,
            settings: GlassSettings::default(),
        }
    }
}

impl GlassOptics {
    /// Sanitize every field deterministically. Non-finite values fall
    /// back field-by-field (`thickness`/`bevel`/channels to 0, dispersion
    /// to 0, IOR to 1.33, rim to 0.35, tilt to 0), then clamp to their
    /// documented ranges. This is the only normalization backends use;
    /// the raw struct stays a plain authoring bag.
    pub fn sanitized(&self) -> Self {
        let thickness_px = sanitized_f32(self.thickness_px, 0.0).clamp(0.0, 512.0);
        let bevel_px = sanitized_f32(self.bevel_px, 0.0).clamp(0.0, 128.0);
        let frost = sanitized_f32(self.frost, 0.0).clamp(0.0, 1.0);
        let dispersion = sanitized_f32(self.dispersion, 0.0).clamp(-0.05, 0.05);
        let rim_strength = sanitized_f32(self.rim_strength, 0.35).clamp(0.0, 4.0);
        let normal_tilt_deg = sanitized_f32(self.normal_tilt_deg, 0.0).clamp(0.0, 30.0);
        let gap_px = sanitized_f32(self.gap_px, 0.0).clamp(0.0, 512.0);
        let dome_px = sanitized_f32(self.dome_px, 0.0).clamp(0.0, 512.0);
        let presence = sanitized_f32(self.presence, 1.0).clamp(0.0, 1.0);
        let rim_glow = sanitized_f32(self.rim_glow, 0.0).clamp(0.0, 4.0);
        let shape_radius_px = sanitized_f32(self.shape_radius_px, 0.0).clamp(-128.0, 128.0);
        let shape_b_rect = self.shape_b_rect.map(|v| sanitized_f32(v, 0.0));
        let shape_b_radius_px = sanitized_f32(self.shape_b_radius_px, 0.0).clamp(-128.0, 128.0);
        let union_k_px = sanitized_f32(self.union_k_px, 0.0).clamp(0.0, 256.0);
        let morph = sanitized_f32(self.morph, 0.0).clamp(0.0, 1.0);
        Self {
            thickness_px,
            bevel_px,
            ior_550nm: sanitized_ior(self.ior_550nm),
            dispersion,
            frost,
            absorption_rgb_per_px: sanitized_absorption(self.absorption_rgb_per_px),
            rim_strength,
            normal_tilt_deg,
            physical: self.physical,
            gap_px,
            dome_px,
            presence,
            rim_glow,
            shape_radius_px,
            shape_b_rect,
            shape_b_radius_px,
            union_k_px,
            morph,
            settings: self.settings.sanitized(),
        }
    }

    /// Rune-style crown-glass defaults (n = 1.5, visible dispersion,
    /// faint green absorption in depth) in physical mode, with `rect`
    /// mapped by the caller's command border radius unless overridden.
    /// Callers still control gap/dome/union/morph through fields.
    pub fn physical_default() -> Self {
        Self {
            physical: true,
            thickness_px: 40.0,
            bevel_px: 30.0,
            ior_550nm: 1.5,
            dispersion: 0.03,
            frost: 0.0,
            absorption_rgb_per_px: [0.0016, 0.00045, 0.0011],
            rim_strength: 0.35,
            normal_tilt_deg: 0.0,
            gap_px: 12.0,
            dome_px: 0.0,
            presence: 1.0,
            rim_glow: 0.35,
            shape_radius_px: 0.0,
            shape_b_rect: [0.0; 4],
            shape_b_radius_px: 0.0,
            union_k_px: 0.0,
            morph: 0.0,
            settings: GlassSettings::default(),
        }
    }

    /// Effective rim width after frost widens a finite bevel. A zero
    /// bevel stays zero here; callers substitute the legacy 3px width.
    pub fn effective_bevel_px(&self) -> f64 {
        let sanitized = self.sanitized();
        sanitized_f64(
            sanitized.bevel_px as f64 * (1.0 + sanitized.frost as f64),
            0.0,
        )
    }

    /// Packed opt0: (thickness, bevel, ior, dispersion).
    pub fn pack_opt0(&self) -> [f32; 4] {
        let s = self.sanitized();
        [s.thickness_px, s.bevel_px, s.ior_550nm, s.dispersion]
    }

    /// Packed opt1: (frost, rim_strength, normal_tilt_deg, 0).
    pub fn pack_opt1(&self) -> [f32; 4] {
        let s = self.sanitized();
        [s.frost, s.rim_strength, s.normal_tilt_deg, 0.0]
    }

    /// Packed opt2: absorption RGB + reserved zero.
    pub fn pack_opt2(&self) -> [f32; 4] {
        let s = self.sanitized();
        [
            s.absorption_rgb_per_px[0],
            s.absorption_rgb_per_px[1],
            s.absorption_rgb_per_px[2],
            0.0,
        ]
    }
}

/// Scalar fluence (incident light estimate) at a panel pixel. The
/// lit-glass shader consumes the grid value directly; `FluenceGrid`
/// precomputes the raw grid only, while normal/Fresnel evaluation
/// stays per-pixel in the backend shaders and CPU reference.
pub type FluenceSample = f32;

/// A small incident-light ("fluence") grid over one glass panel.
///
/// The grid is authored on the CPU from [`LightSource`]s with the
/// existing [`light_vector`] attenuation model -- there is no global
/// illumination solver. Values clamp to `[0, 4]` and are always
/// finite, so a malformed light degrades to a dark panel instead of
/// poisoning the composite.
#[derive(Clone, Debug, PartialEq)]
pub struct FluenceGrid {
    /// Grid resolution along x (cells across the panel width).
    pub width: u32,
    /// Grid resolution along y (cells across the panel height).
    pub height: u32,
    /// Row-major cell values, `width * height` entries.
    pub values: Vec<f32>,
}

impl FluenceGrid {
    /// Uniform fluence (the no-light fallback leaves panels at the
    /// legacy rim only when `value` is chosen accordingly).
    pub fn uniform(width: u32, height: u32, value: f32) -> Self {
        let width = width.clamp(1, MAX_FLUENCE_RESOLUTION as u32);
        let height = height.clamp(1, MAX_FLUENCE_RESOLUTION as u32);
        let value = if value.is_finite() {
            value.clamp(0.0, 4.0)
        } else {
            0.0
        };
        Self {
            width,
            height,
            values: vec![value; width as usize * height as usize],
        }
    }

    /// Build a fluence grid over `rect` (surface pixels, origin at
    /// its top-left, width/height in pixels) from `lights`. Cell
    /// centers sample each light's direction/attenuation; a distant
    /// source contributes a constant diffuse term, point/spot sources
    /// fall off through their existing cone attenuation. Resolution
    /// clamps to [`MAX_FLUENCE_RESOLUTION`] per axis.
    pub fn from_lights(
        rect: crate::geometry::Rect,
        lights: &[LightSource],
        resolution: (u32, u32),
    ) -> Self {
        let width = resolution.0.clamp(1, MAX_FLUENCE_RESOLUTION as u32);
        let height = resolution.1.clamp(1, MAX_FLUENCE_RESOLUTION as u32);
        let mut values = vec![0.0f32; width as usize * height as usize];
        if !rect.width.is_finite()
            || !rect.height.is_finite()
            || rect.width <= 0.0
            || rect.height <= 0.0
            || lights.is_empty()
        {
            return Self {
                width,
                height,
                values,
            };
        }
        let weight = 1.0 / lights.len() as f32;
        for gy in 0..height {
            for gx in 0..width {
                let u = (gx as f32 + 0.5) / width as f32;
                let v = (gy as f32 + 0.5) / height as f32;
                let px = rect.x + u * rect.width;
                let py = rect.y + v * rect.height;
                let mut sum = 0.0f32;
                for light in lights {
                    let (dir, attenuation) = light_vector(light, px, py);
                    let diffuse = dir.2.max(0.0) * attenuation;
                    let value = if diffuse.is_finite() {
                        diffuse.clamp(0.0, 4.0)
                    } else {
                        0.0
                    };
                    sum += value;
                }
                values[(gy * width + gx) as usize] = (sum * weight).clamp(0.0, 4.0);
            }
        }
        Self {
            width,
            height,
            values,
        }
    }

    /// Bilinear sample at panel-local `(u, v)` in `[0, 1]` (clamped).
    /// A single-cell axis collapses to that cell's value.
    pub fn sample(&self, u: f32, v: f32) -> FluenceSample {
        if self.values.is_empty() || self.width == 0 || self.height == 0 {
            return 0.0;
        }
        let u = if u.is_finite() {
            u.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let w = self.width as usize;
        let h = self.height as usize;
        let at = |x: usize, y: usize| -> f32 {
            let idx = y.min(h - 1) * w + x.min(w - 1);
            let value = self.values.get(idx).copied().unwrap_or(0.0);
            if value.is_finite() {
                value.clamp(0.0, 4.0)
            } else {
                0.0
            }
        };
        if w == 1 && h == 1 {
            return at(0, 0);
        }
        let fx = u * (w.saturating_sub(1) as f32);
        let fy = v * (h.saturating_sub(1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
        let bottom = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
        top * (1.0 - ty) + bottom * ty
    }
}

/// Beer-Lambert transmittance `exp(-absorption * distance_px)` per
/// RGB channel. Distance and absorption are sanitized first, so the
/// result is always finite in `[0, 1]`.
pub fn beer_lambert_transmittance(absorption_rgb_per_px: [f32; 3], distance_px: f32) -> [f32; 3] {
    let distance = sanitized_f32(distance_px, 0.0).clamp(0.0, 4096.0) as f64;
    sanitized_absorption(absorption_rgb_per_px).map(|a| {
        let t = (-(a as f64) * distance).exp();
        if t.is_finite() {
            t.clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    })
}

/// Normal-incidence dielectric reflectance `((n-1)/(n+1))^2` for the
/// sanitized IOR. Returns `0` for air (`n = 1`).
pub fn fresnel_normal_reflectance(ior_550nm: f32) -> f32 {
    let n = sanitized_ior(ior_550nm) as f64;
    let r0 = ((n - 1.0) / (n + 1.0)).powi(2);
    if r0.is_finite() {
        r0.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// Schlick Fresnel factor for view angle cosine `cos_theta` in
/// `[0, 1]` (1 = facing the viewer). Uses the sanitized IOR's normal
/// reflectance; non-finite input degrades to facing the viewer.
pub fn fresnel_schlick(ior_550nm: f32, cos_theta: f32) -> f32 {
    let f0 = fresnel_normal_reflectance(ior_550nm) as f64;
    let c = sanitized_f32(cos_theta, 1.0).clamp(0.0, 1.0) as f64;
    let value = f0 + (1.0 - f0) * (1.0 - c).powi(5);
    if value.is_finite() {
        value.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// Stylized panel normal at SDF distance `d` (negative inside) and
/// panel-space position. A zero bevel returns the flat view normal;
/// otherwise the normal tilts from the view axis toward the nearest
/// edge gradient by `normal_tilt_deg` across the bevel width, so the
/// rim light in [`lit_glass_rgb`] is a genuine normal evaluation
/// rather than a second distance ramp.
pub fn glass_panel_normal(
    d: f32,
    px: f32,
    py: f32,
    rect: crate::geometry::Rect,
    _radii: [f32; 4],
    optics: &GlassOptics,
) -> [f32; 3] {
    let sanitized = optics.sanitized();
    let bevel = sanitized.bevel_px as f64;
    if bevel <= 0.0 || !d.is_finite() || d < -(bevel as f32) {
        return [0.0, 0.0, 1.0];
    }
    // Nearest-edge gradient: direction from panel center toward the
    // sample, normalized in the panel plane (0 at the center).
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + rect.height * 0.5;
    let gx = sanitized_f32(px - cx, 0.0) as f64;
    let gy = sanitized_f32(py - cy, 0.0) as f64;
    let glen = (gx * gx + gy * gy).sqrt();
    let (ux, uy) = if glen > 1e-9 {
        (gx / glen, gy / glen)
    } else {
        (0.0, 0.0)
    };
    let edge_t = ((d as f64) / bevel).clamp(-1.0, 0.0);
    let tilt = (sanitized.normal_tilt_deg as f64).to_radians() * (1.0 + edge_t);
    let sin_tilt = tilt.sin();
    let nx = ux * sin_tilt;
    let ny = uy * sin_tilt;
    let nz = tilt.cos().max(0.0);
    let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-12);
    [(nx / len) as f32, (ny / len) as f32, (nz / len) as f32]
}

/// Reference lit-glass composite for one straight-alpha pixel.
///
/// `backdrop` is the blurred backdrop in straight RGBA, `tint` the
/// legacy glass tint, `d` the panel SDF (negative inside), `fluence`
/// the incident-light estimate at this pixel, and `coverage` the
/// SDF mask coverage already applied by the caller. The result is
/// straight RGBA *before* the caller's coverage premultiply.
///
/// With [`GlassOptics::default`] optics, no lights (`photometric =
/// false`), and `fluence = 1` this reproduces the legacy software
/// path exactly: tint-over-backdrop plus the 0.35 distance rim
/// lifting both RGB and alpha. The `photometric` path instead
/// attenuates the refracted backdrop by Beer-Lambert absorption and
/// scales the rim by the Schlick Fresnel factor of the panel normal
/// times fluence. `backdrop` is assumed already refracted/shifted
/// by the backend; this helper only does absorption + compositing.
pub fn lit_glass_rgb(
    backdrop: [f32; 4],
    tint: [f32; 4],
    d: f32,
    fluence: FluenceSample,
    panel_normal: [f32; 3],
    optics: &GlassOptics,
    photometric: bool,
) -> [f32; 4] {
    let s = optics.sanitized();
    let clamp01 = |v: f32| {
        let v = if v.is_finite() { v } else { 0.0 };
        v.clamp(0.0, 1.0)
    };
    let (br, bg, bb, ba) = (
        clamp01(backdrop[0]),
        clamp01(backdrop[1]),
        clamp01(backdrop[2]),
        clamp01(backdrop[3]),
    );
    let (tr, tg, tb, ta) = (
        clamp01(tint[0]),
        clamp01(tint[1]),
        clamp01(tint[2]),
        clamp01(tint[3]),
    );
    let fluence = if fluence.is_finite() {
        fluence.clamp(0.0, 4.0)
    } else {
        0.0
    };
    let (mut sr, mut sg, mut sb) = (br, bg, bb);
    if photometric {
        let travel = s.thickness_px as f64 * (1.0 + 0.5 * s.frost as f64);
        let transmittance = beer_lambert_transmittance(s.absorption_rgb_per_px, travel as f32);
        sr *= transmittance[0];
        sg *= transmittance[1];
        sb *= transmittance[2];
    }
    let mut oa = ta + ba * (1.0 - ta);
    let mut or = tr * ta + sr * (1.0 - ta);
    let mut og = tg * ta + sg * (1.0 - ta);
    let mut ob = tb * ta + sb * (1.0 - ta);

    let rim = if photometric {
        let nlen = panel_normal
            .iter()
            .map(|v| {
                let v = if v.is_finite() { *v } else { 0.0 };
                v as f64
            })
            .fold(0.0f64, |acc, v| acc + v * v)
            .sqrt();
        let nz = if nlen > 1e-12 {
            (panel_normal[2] as f64 / nlen).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let fresnel = fresnel_schlick(s.ior_550nm, nz as f32) as f64;
        (s.rim_strength as f64 * fluence as f64 * fresnel * 4.0).clamp(0.0, 1.0)
    } else {
        let bevel = if s.bevel_px > 0.0 {
            s.bevel_px as f64 * (1.0 + s.frost as f64)
        } else {
            3.0
        };
        let d = sanitized_f32(d, 0.0) as f64;
        let line = (1.0 + d / bevel).clamp(0.0, 1.0);
        (s.rim_strength as f64 * fluence as f64 * line).clamp(0.0, 1.0)
    };
    if rim > 0.0 {
        or += (1.0 - or) * rim as f32;
        og += (1.0 - og) * rim as f32;
        ob += (1.0 - ob) * rim as f32;
        oa += (1.0 - oa) * rim as f32;
    }
    [or, og, ob, oa]
}

/// Unit normal from alpha differences across +/-`kernel_unit_length`.
pub fn surface_normal(dax: f32, day: f32, surface_scale: f32) -> (f32, f32, f32) {
    let (x, y, z) = (-dax * surface_scale, -day * surface_scale, 1.0);
    let len = (x * x + y * y + z * z).sqrt().max(1e-12);
    (x / len, y / len, z / len)
}

/// Light direction (surface -> light, unit) and attenuation at
/// surface pixel `(px, py)` (origin top-left, y down).
pub fn light_vector(light: &LightSource, px: f32, py: f32) -> ((f32, f32, f32), f32) {
    match *light {
        LightSource::Distant { azimuth, elevation } => {
            let (az, el) = (azimuth.to_radians(), elevation.to_radians());
            ((el.cos() * az.cos(), el.cos() * az.sin(), el.sin()), 1.0)
        }
        LightSource::Point { x, y, z } => {
            let v = (x - px, y - py, z);
            let len = (v.0 * v.0 + v.1 * v.1 + v.2 * v.2).sqrt().max(1e-12);
            ((v.0 / len, v.1 / len, v.2 / len), 1.0)
        }
        LightSource::Spot {
            x,
            y,
            z,
            points_at_x,
            points_at_y,
            points_at_z,
            exponent,
            limiting_cone_angle,
        } => {
            let l = light_vector(&LightSource::Point { x, y, z }, px, py).0;
            // Direction from the light toward pointsAt.
            let s = (points_at_x - x, points_at_y - y, points_at_z - z);
            let slen = (s.0 * s.0 + s.1 * s.1 + s.2 * s.2).sqrt().max(1e-12);
            let s = (s.0 / slen, s.1 / slen, s.2 / slen);
            // View direction light->point is -L.
            let cosang = -(l.0 * s.0 + l.1 * s.1 + l.2 * s.2);
            let limit = limiting_cone_angle.to_radians().cos();
            let atten = if cosang < limit {
                0.0
            } else {
                cosang.max(0.0).powf(exponent.max(0.0))
            };
            (l, atten)
        }
    }
}

/// Straight (non-premultiplied) lit RGB for one pixel:
/// `color.rgb * intensity`. Intensity clamps at 0 (negative
/// constants light nothing, per anyrender's skia reference test).
pub fn shade(
    spec: &Lighting,
    normal: (f32, f32, f32),
    light: (f32, f32, f32),
    attenuation: f32,
) -> (f32, f32, f32) {
    let intensity = if spec.specular {
        // H = normalize(L + V), V = (0,0,1).
        let (hx, hy, hz) = (light.0 + 0.0, light.1 + 0.0, light.2 + 1.0);
        let hl = (hx * hx + hy * hy + hz * hz).sqrt().max(1e-12);
        let ndh = (normal.0 * hx + normal.1 * hy + normal.2 * hz) / hl;
        spec.constant * ndh.max(0.0).powf(spec.exponent.max(0.0)) * attenuation
    } else {
        let ndl = normal.0 * light.0 + normal.1 * light.1 + normal.2 * light.2;
        spec.constant * ndl.max(0.0) * attenuation
    };
    let i = intensity.max(0.0);
    (spec.color.r * i, spec.color.g * i, spec.color.b * i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::scene::LightSource;

    fn spec(light: LightSource) -> Lighting {
        Lighting {
            specular: false,
            surface_scale: 1.0,
            constant: 1.0,
            exponent: 1.0,
            kernel_unit_length: 1.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            light,
        }
    }

    #[test]
    fn flat_surface_normal_is_z() {
        assert_eq!(surface_normal(0.0, 0.0, 3.0), (0.0, 0.0, 1.0));
    }

    #[test]
    fn distant_light_from_above_lights_flat() {
        let s = spec(LightSource::Distant {
            azimuth: 0.0,
            elevation: 90.0,
        });
        let (l, a) = light_vector(&s.light, 5.0, 5.0);
        assert_eq!(a, 1.0);
        let rgb = shade(&s, (0.0, 0.0, 1.0), l, a);
        assert!((rgb.0 - 1.0).abs() < 1e-6, "zenith light on flat: {rgb:?}");
    }

    #[test]
    fn negative_constant_lights_nothing() {
        let mut s = spec(LightSource::Distant {
            azimuth: 45.0,
            elevation: 45.0,
        });
        s.constant = -1.0;
        let (l, a) = light_vector(&s.light, 0.0, 0.0);
        assert_eq!(shade(&s, (0.0, 0.0, 1.0), l, a), (0.0, 0.0, 0.0));
    }

    #[test]
    fn glass_optics_sanitize_deterministically() {
        let dirty = GlassOptics {
            thickness_px: f32::NAN,
            bevel_px: -4.0,
            ior_550nm: f32::INFINITY,
            dispersion: 1.0,
            frost: 2.0,
            absorption_rgb_per_px: [f32::NAN, -1.0, 1.0],
            rim_strength: f32::NEG_INFINITY,
            normal_tilt_deg: 99.0,
            ..GlassOptics::default()
        };
        let s = dirty.sanitized();
        assert_eq!(s.thickness_px, 0.0);
        assert_eq!(s.bevel_px, 0.0);
        assert_eq!(s.ior_550nm, 1.33);
        assert_eq!(s.dispersion, 0.05);
        assert_eq!(s.frost, 1.0);
        assert_eq!(s.absorption_rgb_per_px, [0.0, 0.0, 0.25]);
        assert_eq!(s.rim_strength, 0.35);
        assert_eq!(s.normal_tilt_deg, 30.0);
        assert_eq!(s.pack_opt0(), [0.0, 0.0, 1.33, 0.05]);
        assert_eq!(s.pack_opt1()[0], 1.0);
        assert_eq!(s.pack_opt2(), [0.0, 0.0, 0.25, 0.0]);
        assert_eq!(sanitized_ior(0.5), 1.0);
        assert_eq!(sanitized_ior(9.0), 2.5);
    }

    #[test]
    fn glass_optics_default_is_legacy() {
        let optics = GlassOptics::default();
        assert_eq!(optics.rim_strength, LEGACY_GLASS_EDGE as f32);
        assert_eq!(optics.pack_opt0(), [0.0, 0.0, 1.52, 0.0]);
        assert_eq!(optics.pack_opt1(), [0.0, 0.35, 0.0, 0.0]);
        assert_eq!(optics.pack_opt2(), [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(optics.effective_bevel_px(), 0.0);
    }

    #[test]
    fn beer_lambert_and_fresnel_are_finite_and_clamped() {
        assert_eq!(
            beer_lambert_transmittance([0.0, 0.0, 0.0], 100.0),
            [1.0, 1.0, 1.0]
        );
        let t = beer_lambert_transmittance([f32::NAN, 0.1, 9.0], f32::INFINITY);
        assert!(t.iter().all(|v| v.is_finite() && *v >= 0.0 && *v <= 1.0));
        assert_eq!(t[0], 1.0);
        assert!(fresnel_normal_reflectance(1.0) < 1e-6);
        let f0 = fresnel_normal_reflectance(1.52);
        assert!(f0 > 0.03 && f0 < 0.06, "glass f0={f0}");
        assert!((fresnel_schlick(1.52, 1.0) - f0).abs() < 1e-6);
        assert!(fresnel_schlick(1.52, 0.0) > 0.99);
        assert!(fresnel_schlick(f32::NAN, f32::NAN).is_finite());
    }

    #[test]
    fn lit_glass_rgb_legacy_parity_at_default_optics() {
        let optics = GlassOptics::default();
        let tint = [0.2, 0.4, 0.6, 0.5];
        let backdrop = [0.8, 0.7, 0.6, 0.9];
        // Interior (d << -3): no rim lift; pure tint-over-backdrop.
        let inside = lit_glass_rgb(backdrop, tint, -10.0, 1.0, [0.0, 0.0, 1.0], &optics, false);
        assert!(
            (inside[0] - (0.2 * 0.5 + 0.8 * 0.5)).abs() < 1e-6,
            "{inside:?}"
        );
        assert!((inside[3] - (0.5 + 0.9 * 0.5)).abs() < 1e-6, "{inside:?}");
        // Edge (d = 0, fluence 1): legacy 0.35*f*lift with l=1.
        let edge = lit_glass_rgb(backdrop, tint, 0.0, 1.0, [0.0, 0.0, 1.0], &optics, false);
        let expect = |base: f64| (base + (1.0 - base) * 0.35) as f32;
        assert!((edge[0] - expect(0.5)).abs() < 1e-6, "{edge:?}");
        // Fluence scales the legacy rim linearly.
        let dim = lit_glass_rgb(backdrop, tint, 0.0, 0.25, [0.0, 0.0, 1.0], &optics, false);
        assert!(dim[0] < edge[0] && dim[0] > inside[0], "{dim:?}");
    }

    #[test]
    fn lit_glass_rgb_photometric_attenuates_and_uses_normal() {
        let optics = GlassOptics {
            thickness_px: 20.0,
            absorption_rgb_per_px: [0.05, 0.02, 0.0],
            rim_strength: 1.0,
            normal_tilt_deg: 15.0,
            ..GlassOptics::default()
        };
        let tint = [0.0, 0.0, 0.0, 0.0];
        let backdrop = [1.0, 1.0, 1.0, 1.0];
        let flat = lit_glass_rgb(backdrop, tint, -100.0, 2.0, [0.0, 0.0, 1.0], &optics, true);
        // Beer-Lambert over 20px: R exp(-1) ~ 0.37, B untouched then rim.
        assert!(flat[0] < 0.8 && flat[2] > flat[0], "{flat:?}");
        let tilted = lit_glass_rgb(
            backdrop,
            tint,
            -100.0,
            2.0,
            [
                std::f32::consts::FRAC_1_SQRT_2,
                0.0,
                std::f32::consts::FRAC_1_SQRT_2,
            ],
            &optics,
            true,
        );
        assert!(
            tilted[0] > flat[0],
            "tilted normal must raise Fresnel rim: {tilted:?} vs {flat:?}"
        );
        // Zero fluence leaves the absorbed backdrop with no rim lift.
        let dark = lit_glass_rgb(backdrop, tint, 0.0, 0.0, [0.0, 0.0, 1.0], &optics, true);
        assert!((dark[2] - 1.0).abs() < 1e-6, "{dark:?}");
    }

    #[test]
    fn fluence_grid_from_lights_and_sampling() {
        use crate::geometry::Rect;
        let rect = Rect::new(0.0, 0.0, 100.0, 80.0);
        let grid = FluenceGrid::from_lights(
            rect,
            &[LightSource::Distant {
                azimuth: 0.0,
                elevation: 90.0,
            }],
            (8, 8),
        );
        assert_eq!(grid.width, 8);
        assert_eq!(grid.values.len(), 64);
        assert!(
            grid.values.iter().all(|v| (v - 1.0).abs() < 1e-6),
            "{:?}",
            grid.values
        );
        assert!((grid.sample(0.5, 0.5) - 1.0).abs() < 1e-6);
        assert_eq!(grid.sample(f32::NAN, f32::NAN), grid.values[0]);

        let empty = FluenceGrid::from_lights(rect, &[], (999, 0));
        assert_eq!((empty.width, empty.height), (256, 1));
        assert!(empty.values.iter().all(|v| *v == 0.0));
        let uniform = FluenceGrid::uniform(4, 4, f32::INFINITY);
        assert!(uniform.values.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn glass_panel_normal_tilts_at_bevel() {
        use crate::geometry::Rect;
        let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
        let radii = [8.0; 4];
        let optics = GlassOptics {
            bevel_px: 20.0,
            normal_tilt_deg: 20.0,
            ..GlassOptics::default()
        };
        let flat = glass_panel_normal(-30.0, 50.0, 50.0, rect, radii, &optics);
        assert_eq!(flat, [0.0, 0.0, 1.0]);
        let edge = glass_panel_normal(0.0, 99.0, 50.0, rect, radii, &optics);
        let len = (edge[0] * edge[0] + edge[1] * edge[1] + edge[2] * edge[2]).sqrt();
        assert!((len - 1.0).abs() < 1e-5, "unit normal {edge:?}");
        assert!(
            edge[0] > 0.2 && edge[2] < 1.0,
            "right-edge normal tilts +x: {edge:?}"
        );
        let legacy = glass_panel_normal(0.0, 99.0, 50.0, rect, radii, &GlassOptics::default());
        assert_eq!(legacy, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn spot_cone_attenuates_outside() {
        let s = spec(LightSource::Spot {
            x: 50.0,
            y: 50.0,
            z: 50.0,
            points_at_x: 50.0,
            points_at_y: 50.0,
            points_at_z: 0.0,
            exponent: 2.0,
            limiting_cone_angle: 30.0,
        });
        let (_, inside) = light_vector(&s.light, 50.0, 50.0);
        assert!(inside > 0.9, "center of cone: {inside}");
        let (_, outside) = light_vector(&s.light, 0.0, 0.0);
        assert_eq!(outside, 0.0, "outside limiting cone");
    }
}
