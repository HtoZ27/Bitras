//! Surface/clip capture machinery and CPU filter effects
//! (split from `lib.rs`, WP-19 pure move).

use super::*;

pub(super) enum SurfaceEntry {
    Pool(u16),
    Temp(u16, Box<RenderContext>),
}

impl SurfaceEntry {
    pub(super) fn slot(&self) -> u16 {
        match self {
            SurfaceEntry::Pool(s) | SurfaceEntry::Temp(s, _) => *s,
        }
    }
}

pub(super) struct MaskCapture {
    pub(super) depth: usize,
    pub(super) opacity: f32,
    pub(super) alpha_mode: bool,
    pub(super) morphology: Option<Morphology>,
    pub(super) convolve: Option<Convolve>,
    pub(super) displacement: Option<Displacement>,
    pub(super) lighting: Option<Lighting>,
    pub(super) turbulence: Option<Turbulence>,
    /// F-296: arithmetic blend coefficients (k1, k2, k3, k4).
    pub(super) arith: Option<[f32; 4]>,
    /// F-302: layer blend for CPU composite captures.
    pub(super) blend: BlendMode,
    /// F-296: composite offset (layer offset).
    pub(super) arith_offset: [f32; 2],
    /// F-296: clip coverage alpha bytes at capture start.
    pub(super) clip_coverage: Option<Vec<u8>>,
    /// F-296: command index of the PushLayer (backdrop replay).
    pub(super) start_idx: usize,
    /// F-303: layer blur radius + mask style (CPU finish).
    pub(super) blur: f32,
    pub(super) mask_style: MaskStyle,
    /// F-305: outer context parked at capture start (swapped
    /// back at finish), element context parked during mask
    /// recording, rasterized mask, surface depth at entry.
    pub(super) parked_outer: RenderContext,
    pub(super) elem_parked: Option<RenderContext>,
    pub(super) mask_pm: Option<Arc<Pixmap>>,
    pub(super) surface_len: usize,
}

/// F-305: one active capture-clip region (outside-coverage
/// clip): parked outer context, rasterized coverage, and the
/// surface depth at entry (finish requires it restored).
pub(super) struct ClipCapture {
    pub(super) parked_outer: RenderContext,
    pub(super) coverage_pm: Arc<Pixmap>,
    pub(super) surface_len: usize,
}

/// F-287: does the layer starting at `start` contain a PushMask
/// at its own depth before its matching PopLayer?
pub(super) fn masked_layer_ahead(commands: &[RenderCommand], start: usize) -> Option<bool> {
    let mut depth = 1usize;
    for cmd in &commands[start + 1..] {
        match cmd {
            RenderCommand::PushLayer { .. } => depth += 1,
            RenderCommand::PopLayer => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return None;
                }
            }
            RenderCommand::PushMask { alpha } if depth == 1 => return Some(*alpha),
            _ => {}
        }
    }
    None
}

/// Ensure a pooled pixmap slot holds a unique pixmap of the
/// right size and return its mutable bytes target.
pub(super) fn acquire_ctx(pool: &mut Vec<RenderContext>, w: u16, h: u16) -> RenderContext {
    pool.pop().unwrap_or_else(|| {
        RenderContext::new_with(
            w,
            h,
            RenderSettings {
                num_threads: 0,
                ..Default::default()
            },
        )
    })
}

pub(super) fn release_ctx(pool: &mut Vec<RenderContext>, ctx: RenderContext) {
    if pool.len() < 16 {
        pool.push(ctx);
    }
}

pub(super) fn acquire_pm(pool: &mut Vec<Arc<Pixmap>>, w: u16, h: u16) -> Arc<Pixmap> {
    if let Some(pm) = pool.pop() {
        if pm.width() == w && pm.height() == h {
            return pm;
        }
    }
    Arc::new(Pixmap::new(w, h))
}

pub(super) fn release_pm(pool: &mut Vec<Arc<Pixmap>>, pm: Arc<Pixmap>) {
    if pool.len() < 16 {
        pool.push(pm);
    }
}

/// Rasterize `ctx` into a pooled pixmap arc (unique at render
/// time; shared arcs from live encodings are replaced fresh).
pub(super) fn rasterize_to_arc(
    ctx: &mut RenderContext,
    pm_pool: &mut Vec<Arc<Pixmap>>,
    resources: &mut Resources,
) -> Arc<Pixmap> {
    let (vw, vh) = (ctx.width(), ctx.height());
    let mut arc = acquire_pm(pm_pool, vw, vh);
    if Arc::get_mut(&mut arc).is_none() {
        arc = Arc::new(Pixmap::new(vw, vh));
    }
    ctx.flush();
    ctx.render_with(
        Arc::get_mut(&mut arc).expect("unique after freshen"),
        resources,
        RasterizerSettings::default(),
    );
    arc
}

/// Swap `ctx` with an acquired temp context (reset, inheriting
/// `ctx`'s transform); returns the parked previous context.
pub(super) fn swap_in_ctx(ctx: &mut RenderContext, mut tmp: RenderContext) -> RenderContext {
    let inherited = *ctx.transform();
    std::mem::swap(ctx, &mut tmp);
    ctx.reset();
    ctx.set_transform(inherited);
    tmp
}

pub(super) fn blit_pm(ctx: &mut RenderContext, pm: &Arc<Pixmap>) {
    let prev_transform = *ctx.transform();
    let prev_paint = *ctx.paint_transform();
    ctx.set_transform(Affine::IDENTITY);
    ctx.set_paint_transform(Affine::IDENTITY);
    ctx.set_paint(Brush::Image(VImage {
        image: ImageSource::Pixmap(pm.clone()),
        sampler: ImageSampler {
            x_extend: Extend::Pad,
            y_extend: Extend::Pad,
            quality: ImageQuality::Medium,
            alpha: 1.0,
        },
    }));
    ctx.fill_rect(&KRect::new(
        0.0,
        0.0,
        f64::from(ctx.width()),
        f64::from(ctx.height()),
    ));
    ctx.set_paint_transform(prev_paint);
    ctx.set_transform(prev_transform);
}

/// Swap `ctx` with a pooled capture context (created single-
/// threaded on first use: filters inside captured content then
/// work too), reset it, and inherit `ctx`'s current transform.
/// F-288: feMorphology on premultiplied bytes (software mirror:
/// per-channel min/max over the clamped (rx, ry) neighborhood,
/// radii capped at 32px).
pub(super) fn apply_morphology(dst: &mut [u8], w: u32, h: u32, morph: Morphology) {
    let (tw, th) = (w as i32, h as i32);
    let rx = (morph.radius[0].round() as i32).clamp(0, 32);
    let ry = (morph.radius[1].round() as i32).clamp(0, 32);
    if (rx == 0 && ry == 0) || tw <= 0 || th <= 0 {
        return;
    }
    let erode = morph.op == MorphOp::Erode;
    let src = dst.to_vec();
    for y in 0..th {
        for x in 0..tw {
            let mut acc = [255u8; 4];
            if !erode {
                acc = [0u8; 4];
            }
            for dy in -ry..=ry {
                let sy = (y + dy).clamp(0, th - 1) as usize;
                for dx in -rx..=rx {
                    let sx = (x + dx).clamp(0, tw - 1) as usize;
                    let si = (sy * tw as usize + sx) * 4;
                    for c in 0..4 {
                        acc[c] = if erode {
                            acc[c].min(src[si + c])
                        } else {
                            acc[c].max(src[si + c])
                        };
                    }
                }
            }
            let di = (y as usize * tw as usize + x as usize) * 4;
            dst[di..di + 4].copy_from_slice(&acc);
        }
    }
}

/// F-288: feConvolveMatrix on premultiplied bytes (software
/// mirror: edge-clamped taps, divisor divides, bias added,
/// preserveAlpha keeps the center alpha).
pub(super) fn apply_convolve(dst: &mut [u8], w: u32, h: u32, conv: Convolve) {
    let (tw, th) = (w as i32, h as i32);
    let (kw, kh) = (conv.order.0 as i32, conv.order.1 as i32);
    if tw <= 0 || th <= 0 || !(1..=7).contains(&kw) || !(1..=7).contains(&kh) {
        return;
    }
    let (tx, ty) = (
        conv.target.0.clamp(0, kw - 1),
        conv.target.1.clamp(0, kh - 1),
    );
    let src = dst.to_vec();
    let divisor = if conv.divisor != 0.0 {
        conv.divisor
    } else {
        1.0
    };
    for y in 0..th {
        for x in 0..tw {
            let di = (y as usize * tw as usize + x as usize) * 4;
            let center_a = src[di + 3];
            let mut acc = [0.0f32; 4];
            for ky in 0..kh {
                for kx in 0..kw {
                    let kv = conv.kernel[ky as usize * kw as usize + kx as usize];
                    if kv == 0.0 {
                        continue;
                    }
                    let sx = (x + kx - tx).clamp(0, tw - 1) as usize;
                    let sy = (y + ky - ty).clamp(0, th - 1) as usize;
                    let si = (sy * tw as usize + sx) * 4;
                    for c in 0..4 {
                        acc[c] += kv * src[si + c] as f32 / 255.0;
                    }
                }
            }
            for c in 0..4 {
                dst[di + c] =
                    ((acc[c] / divisor + conv.bias).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            if conv.preserve_alpha {
                dst[di + 3] = center_a;
            }
        }
    }
}

/// F-291: feDisplacementMap on premultiplied bytes (software
/// mirror: bilinear resample at (x + scale*(XC-0.5), ...),
/// edge-clamped; channels from a rendered surface slot when the
/// map names one (length mismatch falls back to own channels,
/// software parity). Turbulence-generated maps stay gated.
pub(super) fn apply_displacement(
    dst: &mut [u8],
    w: u32,
    h: u32,
    disp: Displacement,
    surface_map: Option<&[u8]>,
) {
    let disp = disp.sanitized();
    let (tw, th) = (w as i32, h as i32);
    if tw <= 0 || th <= 0 {
        return;
    }
    let src = dst.to_vec();
    let sample = |fx: f32, fy: f32| -> [f32; 4] {
        let x0 = fx.floor();
        let y0 = fy.floor();
        let tx = fx - x0;
        let ty = fy - y0;
        let mut out = [0.0f32; 4];
        for (dx, dy, wt) in [
            (0i32, 0i32, (1.0 - tx) * (1.0 - ty)),
            (1i32, 0i32, tx * (1.0 - ty)),
            (0i32, 1i32, (1.0 - tx) * ty),
            (1i32, 1i32, tx * ty),
        ] {
            let sx = (x0 as i32 + dx).clamp(0, tw - 1) as usize;
            let sy = (y0 as i32 + dy).clamp(0, th - 1) as usize;
            let si = (sy * tw as usize + sx) * 4;
            for c in 0..4 {
                out[c] += wt * src[si + c] as f32;
            }
        }
        out
    };
    for y in 0..th {
        for x in 0..tw {
            let gdi = (y as usize * tw as usize + x as usize) * 4;
            let (xc, yc) = match disp.map {
                Some(DisplacementMap::Surface(_)) => match surface_map {
                    Some(map) if map.len() == src.len() => (
                        map[gdi + disp.x_channel as usize] as f32 / 255.0,
                        map[gdi + disp.y_channel as usize] as f32 / 255.0,
                    ),
                    _ => (
                        src[gdi + disp.x_channel as usize] as f32 / 255.0,
                        src[gdi + disp.y_channel as usize] as f32 / 255.0,
                    ),
                },
                Some(DisplacementMap::Turbulence(t)) => (
                    turb_value(&t, x, y, u32::from(disp.x_channel)),
                    turb_value(&t, x, y, u32::from(disp.y_channel)),
                ),
                _ => (
                    src[gdi + disp.x_channel as usize] as f32 / 255.0,
                    src[gdi + disp.y_channel as usize] as f32 / 255.0,
                ),
            };
            let sx = x as f32 + disp.scale * (xc - 0.5);
            let sy = y as f32 + disp.scale * (yc - 0.5);
            let v = sample(sx, sy);
            for c in 0..4 {
                dst[gdi + c] = v[c].round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// F-291: feDiffuse/feSpecularLighting on premultiplied bytes
/// (software mirror over shared `core::lighting` math; output
/// alpha = src alpha x color alpha).
pub(super) fn apply_lighting(dst: &mut [u8], w: u32, h: u32, lit: Lighting) {
    let (tw, th) = (w as i32, h as i32);
    if tw <= 0 || th <= 0 {
        return;
    }
    let src = dst.to_vec();
    let ku = lit.kernel_unit_length.clamp(1.0, 64.0).round() as i32;
    let alpha_at = |x: i32, y: i32| -> f32 {
        let sx = x.clamp(0, tw - 1) as usize;
        let sy = y.clamp(0, th - 1) as usize;
        src[(sy * tw as usize + sx) * 4 + 3] as f32 / 255.0
    };
    for y in 0..th {
        for x in 0..tw {
            let gdi = (y as usize * tw as usize + x as usize) * 4;
            let dax = (alpha_at(x + ku, y) - alpha_at(x - ku, y)) / (2.0 * ku as f32);
            let day = (alpha_at(x, y + ku) - alpha_at(x, y - ku)) / (2.0 * ku as f32);
            let n = bitras_core::lighting::surface_normal(dax, day, lit.surface_scale);
            let (l, att) = bitras_core::lighting::light_vector(&lit.light, x as f32, y as f32);
            let (r, g, b) = bitras_core::lighting::shade(&lit, n, l, att);
            let a_out = src[gdi + 3] as f32 / 255.0 * lit.color.a;
            dst[gdi] = (r * a_out * 255.0).round().clamp(0.0, 255.0) as u8;
            dst[gdi + 1] = (g * a_out * 255.0).round().clamp(0.0, 255.0) as u8;
            dst[gdi + 2] = (b * a_out * 255.0).round().clamp(0.0, 255.0) as u8;
            dst[gdi + 3] = (a_out * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// F-292: turbulence value noise (verbatim mirror of the
/// software backend's hash/lattice math -- also the math the GPU
/// shaders mirror, so all backends agree bit-exactly).
pub(super) fn turb_hash2(ix: i32, iy: i32, seed: u32, ch: u32) -> f32 {
    let mut h = seed ^ ch.wrapping_mul(0x9E37_79B9);
    h ^= (ix as u32).wrapping_mul(0x85EB_CA6B);
    h ^= (iy as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 13;
    h = h.wrapping_mul(0x27D4_EB2F);
    h ^= h >> 15;
    h as f32 / 4294967296.0
}

pub(super) fn turb_vnoise(px: f32, py: f32, seed: u32, ch: u32) -> f32 {
    let ix = px.floor() as i32;
    let iy = py.floor() as i32;
    let fx = px - ix as f32;
    let fy = py - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = turb_hash2(ix, iy, seed, ch);
    let b = turb_hash2(ix + 1, iy, seed, ch);
    let c = turb_hash2(ix, iy + 1, seed, ch);
    let d = turb_hash2(ix + 1, iy + 1, seed, ch);
    a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy
}

pub(super) fn turb_value(turb: &Turbulence, x: i32, y: i32, ch: u32) -> f32 {
    let (mut fractal, mut ridged, mut norm) = (0.0f32, 0.0f32, 0.0f32);
    let (mut fx, mut fy, mut amp) = (turb.base_frequency.0, turb.base_frequency.1, 0.5f32);
    for oct in 0..turb.octaves.min(16) {
        let n = turb_vnoise(
            x as f32 * fx,
            y as f32 * fy,
            turb.seed.wrapping_add(oct.wrapping_mul(101)),
            ch,
        );
        fractal += amp * n;
        ridged += amp * (2.0 * n - 1.0).abs();
        norm += amp;
        fx *= 2.0;
        fy *= 2.0;
        amp *= 0.5;
    }
    if norm > 0.0 {
        match turb.turb_type {
            TurbType::Turbulence => ridged / norm,
            TurbType::FractalNoise => fractal / norm,
        }
    } else {
        0.0
    }
}

/// F-292: feTurbulence replaces the layer surface with the noise
/// field (software mirror).
pub(super) fn apply_turbulence(dst: &mut [u8], w: u32, h: u32, turb: Turbulence) {
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let di = (y as usize * w as usize + x as usize) * 4;
            for ch in 0..4u32 {
                let v = turb_value(&turb, x, y, ch);
                dst[di + ch as usize] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
}

/// F-294/F-296: intersected coverage (premultiplied-white
/// alpha bytes) of the tracked clip stack, rasterized under
/// the current transform. Caller guarantees coverage pooling
/// is free (not inside mask recording).
pub(super) fn compute_clip_coverage(
    ctx: &mut RenderContext,
    clip_stack: &[(Path2D, ClipRule)],
    mask_ctx_pool: &mut Vec<RenderContext>,
    mask_pm_pool: &mut Vec<Arc<Pixmap>>,
    resources: &mut Resources,
) -> Option<Vec<u8>> {
    let (vw, vh) = (ctx.width(), ctx.height());
    let mut cov = vec![255u8; vw as usize * vh as usize * 4];
    for (cpath, crule) in clip_stack {
        let cbez = path_to_bez(cpath)?;
        let mut parked = swap_in_ctx(ctx, acquire_ctx(mask_ctx_pool, vw, vh));
        ctx.set_paint(vello_color(Color::rgba(1.0, 1.0, 1.0, 1.0)));
        ctx.set_fill_rule(match crule {
            ClipRule::EvenOdd => Fill::EvenOdd,
            _ => Fill::NonZero,
        });
        ctx.fill_path(&cbez);
        ctx.set_fill_rule(Fill::NonZero);
        let one_arc = rasterize_to_arc(ctx, mask_pm_pool, resources);
        std::mem::swap(ctx, &mut parked);
        release_ctx(mask_ctx_pool, parked);
        let one_bytes = one_arc.data_as_u8_slice();
        if one_bytes.len() == cov.len() {
            for (c, o) in cov
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(one_bytes.as_chunks::<4>().0.iter())
            {
                let f = u16::from(o[3]);
                for ch in c.iter_mut() {
                    *ch = ((*ch as u16 * f + 127) / 255) as u8;
                }
            }
        }
        release_pm(mask_pm_pool, one_arc);
    }
    Some(cov)
}

/// F-298: signed distance from a uniform-radius rounded rect
/// (software mirror, IQ rounded-box SDF).
pub(super) fn sd_rounded_rect(px: f32, py: f32, rect: Rect, radius: f32) -> f32 {
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + rect.height * 0.5;
    let hw = rect.width * 0.5 - radius;
    let hh = rect.height * 0.5 - radius;
    let qx = (px - cx).abs() - hw;
    let qy = (py - cy).abs() - hh;
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - radius
}

/// F-298: per-corner radii SDF (quadrant selection, software mirror).
pub(super) fn sd_rounded_rect_corners(px: f32, py: f32, rect: Rect, radii: [f32; 4]) -> f32 {
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + rect.height * 0.5;
    let radius = if px < cx {
        if py < cy {
            radii[0]
        } else {
            radii[3]
        }
    } else if py < cy {
        radii[1]
    } else {
        radii[2]
    };
    sd_rounded_rect(px, py, rect, radius)
}

/// F-298: one Kawase pass (9-tap, shared weights, edge-clamped).
pub(super) fn kawase_pass(src: &[u8], dst: &mut [u8], tw: i32, th: i32, offset: f32) {
    let dx = offset.round() as i32;
    let (cw, dw, aw) = (
        bitras_core::blur::KAWASE_WEIGHTS.0 as f64,
        bitras_core::blur::KAWASE_WEIGHTS.1 as f64,
        bitras_core::blur::KAWASE_WEIGHTS.2 as f64,
    );
    let taps: [(i32, i32, f64); 9] = [
        (0, 0, cw),
        (dx, dx, dw),
        (-dx, dx, dw),
        (dx, -dx, dw),
        (-dx, -dx, dw),
        (dx, 0, aw),
        (-dx, 0, aw),
        (0, dx, aw),
        (0, -dx, aw),
    ];
    for y in 0..th {
        for x in 0..tw {
            let mut acc = [0.0f64; 4];
            for (tx, ty, wt) in taps {
                let sx = (x + tx).clamp(0, tw - 1);
                let sy = (y + ty).clamp(0, th - 1);
                let idx = (sy * tw + sx) as usize * 4;
                for c in 0..4 {
                    acc[c] += src[idx + c] as f64 * wt;
                }
            }
            let o = (y as usize * tw as usize + x as usize) * 4;
            for c in 0..4 {
                dst[o + c] = acc[c].round().min(255.0) as u8;
            }
        }
    }
}

/// F-298: shared Kawase schedule over a premultiplied region.
pub(super) fn kawase_blur_region(data: &mut Vec<u8>, tw: i32, th: i32, blur_radius: f32) {
    let offsets = bitras_core::blur::kawase_offsets(blur_radius);
    let mut scratch = data.clone();
    let mut cur: &mut Vec<u8> = data;
    let mut other: &mut Vec<u8> = &mut scratch;
    for &off in &offsets {
        kawase_pass(cur, other, tw, th, off);
        std::mem::swap(&mut cur, &mut other);
    }
    if offsets.len() % 2 == 1 {
        data.copy_from_slice(&scratch[..]);
    }
}

/// F-298: tint + fresnel blend over the blurred region
/// (software `blend_glass_region` mirror).
pub(super) fn blend_glass_region(
    data: &mut [u8],
    tw: usize,
    th: usize,
    origin: (f32, f32),
    panel: Rect,
    radii: [f32; 4],
    tint: (f32, f32, f32, f32),
) {
    let (tr, tg, tb, ta) = tint;
    for cy in 0..th {
        for cx in 0..tw {
            let o = (cy * tw + cx) * 4;
            let sx = origin.0 + cx as f32;
            let sy = origin.1 + cy as f32;
            let d = sd_rounded_rect_corners(sx, sy, panel, radii);
            let coverage = (0.5 - d).clamp(0.0, 1.0);
            if coverage <= 0.0 {
                data[o] = 0;
                data[o + 1] = 0;
                data[o + 2] = 0;
                data[o + 3] = 0;
                continue;
            }
            let ba = data[o + 3] as f32 / 255.0;
            let (br, bg, bb) = if ba > 0.0 {
                (
                    data[o] as f32 / (255.0 * ba),
                    data[o + 1] as f32 / (255.0 * ba),
                    data[o + 2] as f32 / (255.0 * ba),
                )
            } else {
                (0.0, 0.0, 0.0)
            };
            let mut oa = ta + ba * (1.0 - ta);
            let mut or = tr * ta + br * (1.0 - ta);
            let mut og = tg * ta + bg * (1.0 - ta);
            let mut ob = tb * ta + bb * (1.0 - ta);
            let line = (1.0 + d / 3.0).clamp(0.0, 1.0);
            let e = 0.35 * coverage * line;
            if e > 0.0 {
                or += (1.0 - or) * e;
                og += (1.0 - og) * e;
                ob += (1.0 - ob) * e;
                oa += (1.0 - oa) * e;
            }
            data[o] = (or * oa * 255.0 * coverage).round().min(255.0) as u8;
            data[o + 1] = (og * oa * 255.0 * coverage).round().min(255.0) as u8;
            data[o + 2] = (ob * oa * 255.0 * coverage).round().min(255.0) as u8;
            data[o + 3] = (oa * 255.0 * coverage).round().min(255.0) as u8;
        }
    }
}

/// F-298: glass/backdrop composite over a backdrop raster:
/// extract the padded region, Kawase-blur it, tint/fresnel
/// (glass) or SDF-mask (backdrop filter), and splice it back
/// into a full-frame result (transparent outside the panel, so
/// the identity blit preserves the untouched backdrop).
pub(super) fn apply_glass_backdrop(
    backdrop: &[u8],
    vw: u32,
    vh: u32,
    rect: Rect,
    blur_radius: f32,
    border_radius: [f32; 4],
    tint: Option<Color>,
) -> Vec<u8> {
    let mut result = backdrop.to_vec();
    let radius = (blur_radius.ceil() as u32).min(bitras_core::blur::MAX_BLUR_RADIUS);
    let pad = radius as i32;
    let (pw, ph) = (vw as i32, vh as i32);
    let ix = rect.x.floor() as i32;
    let iy = rect.y.floor() as i32;
    let iw = rect.width.ceil() as i32;
    let ih = rect.height.ceil() as i32;
    let sx = (ix.saturating_sub(pad)).max(0);
    let sy = (iy.saturating_sub(pad)).max(0);
    let ex = (ix.saturating_add(iw).saturating_add(pad)).min(pw);
    let ey = (iy.saturating_add(ih).saturating_add(pad)).min(ph);
    let (tw, th) = (ex - sx, ey - sy);
    if tw <= 0 || th <= 0 {
        return result;
    }
    let (twu, thu) = (tw as usize, th as usize);
    let mut region = vec![0u8; twu * thu * 4];
    for row in 0..thu {
        let src_off = ((sy as i64 + row as i64) * pw as i64 + sx as i64) as usize * 4;
        let dst_off = row * twu * 4;
        region[dst_off..dst_off + twu * 4].copy_from_slice(&backdrop[src_off..src_off + twu * 4]);
    }
    if radius > 0 {
        kawase_blur_region(&mut region, tw, th, blur_radius);
    }
    let fit = rect.width.min(rect.height) * 0.5;
    let radii = border_radius.map(|r| r.max(0.0).min(fit));
    let panel = Rect::new(rect.x, rect.y, rect.width, rect.height);
    match tint {
        Some(t) => {
            let tc = (
                t.r.clamp(0.0, 1.0),
                t.g.clamp(0.0, 1.0),
                t.b.clamp(0.0, 1.0),
                t.a.clamp(0.0, 1.0),
            );
            blend_glass_region(
                &mut region,
                twu,
                thu,
                (sx as f32, sy as f32),
                panel,
                radii,
                tc,
            );
        }
        None => {
            for cy in 0..thu {
                for cx in 0..twu {
                    let o = (cy * twu + cx) * 4;
                    let px = sx as f32 + cx as f32;
                    let py = sy as f32 + cy as f32;
                    let d = sd_rounded_rect_corners(px, py, panel, radii);
                    let coverage = (0.5 - d).clamp(0.0, 1.0);
                    if coverage <= 0.0 {
                        region[o] = 0;
                        region[o + 1] = 0;
                        region[o + 2] = 0;
                        region[o + 3] = 0;
                    } else if coverage < 1.0 {
                        for c in 0..4 {
                            region[o + c] = (region[o + c] as f32 * coverage).round() as u8;
                        }
                    }
                }
            }
        }
    }
    for row in 0..thu {
        let dst_off = ((sy + row as i32) * pw + sx) as usize * 4;
        let src_off = row * twu * 4;
        result[dst_off..dst_off + twu * 4].copy_from_slice(&region[src_off..src_off + twu * 4]);
    }
    result
}

/// F-298: DrawGlass/BackdropFilter via prefix-replay backdrop
/// (same replay mechanism as arithmetic): rasterize everything
/// before this command, run the CPU glass composite, blit.
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_glass(
    ctx: &mut RenderContext,
    commands: &[RenderCommand],
    idx: usize,
    rect: Rect,
    blur_radius: f32,
    tint: Option<Color>,
    border_radius: [f32; 4],
    fs: Option<&mut cosmic_text::FontSystem>,
    swash_cache: &mut SwashCache,
    scale_ctx: &mut swash::scale::ScaleContext,
    layout_cache: &mut LayoutCache,
    glyph_outline_cache: &mut GlyphOutlineCache,
    buffer: &mut Buffer,
    image_cache: &mut HashMap<u64, Arc<Pixmap>>,
    resources: &mut Resources,
    surface_pool: &mut HashMap<u16, RenderContext>,
    surface_pixmaps: &mut HashMap<u16, Arc<Pixmap>>,
    capture_ctx_pool: &mut Vec<RenderContext>,
    capture_mask_pool: &mut Vec<RenderContext>,
    capture_elem_pm_pool: &mut Vec<Arc<Pixmap>>,
    capture_mask_pm_pool: &mut Vec<Arc<Pixmap>>,
    glyph_pm_cache: &mut HashMap<CacheKey, Arc<Pixmap>>,
    sdf_pm_cache: &mut HashMap<(CacheKey, [u8; 4]), Arc<Pixmap>>,
    replay_depth: u8,
) -> bool {
    if replay_depth > 0 {
        return false;
    }
    let (vw, vh) = (ctx.width(), ctx.height());
    let mut replay_ctx = RenderContext::new_with(
        vw,
        vh,
        RenderSettings {
            num_threads: 0,
            ..Default::default()
        },
    );
    let ok = translate(
        &mut replay_ctx,
        &commands[..idx],
        &mut TranslateCtx {
            fs,
            swash_cache,
            scale_ctx,
            layout_cache,
            glyph_outline_cache,
            buffer,
            image_cache,
            resources,
            surface_pool,
            surface_pixmaps,
            capture_ctx_pool,
            capture_mask_pool,
            capture_elem_pm_pool,
            capture_mask_pm_pool,
            glyph_pm_cache,
            sdf_pm_cache,
            replay_depth: replay_depth + 1,
            transform_stack: Vec::new(),
            layer_prev_transforms: Vec::new(),
            surface_stack: Vec::new(),
            clip_depth: 0,
            layer_depth: 0,
            captures: Vec::new(),
            clip_captures: Vec::new(),
            clip_stack: Vec::new(),
            surface_coverages: Vec::new(),
        },
    );
    if !ok {
        return false;
    }
    let back_arc = rasterize_to_arc(&mut replay_ctx, capture_mask_pm_pool, resources);
    let backdrop: Vec<u8> = back_arc.data_as_u8_slice().to_vec();
    release_pm(capture_mask_pm_pool, back_arc);
    if backdrop.len() != vw as usize * vh as usize * 4 {
        return false;
    }
    let result = apply_glass_backdrop(
        &backdrop,
        u32::from(vw),
        u32::from(vh),
        rect,
        blur_radius,
        border_radius,
        tint,
    );
    let mut arc = acquire_pm(capture_elem_pm_pool, vw, vh);
    if Arc::get_mut(&mut arc).is_none() {
        arc = Arc::new(Pixmap::new(vw, vh));
    }
    Arc::get_mut(&mut arc)
        .expect("unique result pm")
        .data_as_u8_slice_mut()
        .copy_from_slice(&result);
    blit_pm(ctx, &arc);
    release_pm(capture_elem_pm_pool, arc);
    true
}

/// F-302: W3C separable blend function B(Cb, Cs) on straight
/// rgb triples.
pub(super) fn separable_blend(mode: BlendMode, cb: [f32; 3], cs: [f32; 3]) -> [f32; 3] {
    let per = |b: f32, s: f32| -> f32 {
        match mode {
            BlendMode::Multiply => b * s,
            BlendMode::Screen => 1.0 - (1.0 - b) * (1.0 - s),
            BlendMode::Overlay => {
                if b <= 0.5 {
                    2.0 * b * s
                } else {
                    1.0 - 2.0 * (1.0 - b) * (1.0 - s)
                }
            }
            BlendMode::Darken => b.min(s),
            BlendMode::Lighten => b.max(s),
            BlendMode::ColorDodge => {
                if s >= 1.0 {
                    1.0
                } else {
                    (b / (1.0 - s)).min(1.0)
                }
            }
            BlendMode::ColorBurn => {
                if s <= 0.0 {
                    0.0
                } else {
                    (1.0 - (1.0 - b) / s).max(0.0)
                }
            }
            BlendMode::HardLight => {
                if s <= 0.5 {
                    2.0 * b * s
                } else {
                    1.0 - 2.0 * (1.0 - b) * (1.0 - s)
                }
            }
            BlendMode::SoftLight => {
                if s <= 0.5 {
                    b - (1.0 - 2.0 * s) * b * (1.0 - b)
                } else {
                    let d = ((16.0 * b - 12.0) * b + 4.0) * b;
                    let g = if b <= 0.25 { d } else { b.sqrt() };
                    b + (2.0 * s - 1.0) * (g - b)
                }
            }
            BlendMode::Difference => (b - s).abs(),
            BlendMode::Exclusion => b + s - 2.0 * b * s,
            _ => b,
        }
    };
    [per(cb[0], cs[0]), per(cb[1], cs[1]), per(cb[2], cs[2])]
}

pub(super) fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

pub(super) fn sat(c: [f32; 3]) -> f32 {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    mx - mn
}

pub(super) fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    if mx > mn {
        let mid = (c[0] + c[1] + c[2]) - mx - mn;
        let map = |v: f32| -> f32 {
            if v == mx {
                s
            } else if v == mn {
                0.0
            } else {
                (v - mn) * s / (mx - mn)
            }
        };
        // Preserve the mid channel's ordering value.
        let _ = mid;
        [map(c[0]), map(c[1]), map(c[2])]
    } else {
        [0.0, 0.0, 0.0]
    }
}

pub(super) fn clip_color(c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let mn = c[0].min(c[1]).min(c[2]);
    let mx = c[0].max(c[1]).max(c[2]);
    let mut out = c;
    if mn < 0.0 {
        let f = l / (l - mn);
        for v in out.iter_mut() {
            *v = l + (*v - l) * f;
        }
    }
    if mx > 1.0 {
        let f = (1.0 - l) / (mx - l);
        for v in out.iter_mut() {
            *v = l + (*v - l) * f;
        }
    }
    out
}

pub(super) fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

/// F-302: one premultiplied pixel of a capture composite:
/// `cs`/`cb` are premultiplied byte quads (src already has
/// opacity applied); returns the composited premultiplied
/// float quad in [0,1]. Arithmetic handled by the caller.
pub(super) fn composite_pixel(blend: BlendMode, cs: [f32; 4], cb: [f32; 4]) -> [f32; 4] {
    let (sa, ba) = (cs[3], cb[3]);
    // Porter-Duff modes: (Fs, Fd) factor pairs.
    let pd: Option<(f32, f32)> = match blend {
        BlendMode::SourceOver => Some((1.0, 1.0 - sa)),
        BlendMode::Src => Some((1.0, 0.0)),
        BlendMode::Dst => Some((0.0, 1.0)),
        BlendMode::SrcIn => Some((ba, 0.0)),
        BlendMode::DstIn => Some((0.0, sa)),
        BlendMode::SrcOut => Some((1.0 - ba, 0.0)),
        BlendMode::DstOut => Some((0.0, 1.0 - sa)),
        BlendMode::SrcAtop => Some((ba, 1.0 - sa)),
        BlendMode::DstAtop => Some((1.0 - ba, sa)),
        BlendMode::Xor => Some((1.0 - ba, 1.0 - sa)),
        BlendMode::Plus => Some((1.0, 1.0)),
        _ => None,
    };
    if let Some((fs, fd)) = pd {
        return [
            (fs * cs[0] + fd * cb[0]).clamp(0.0, 1.0),
            (fs * cs[1] + fd * cb[1]).clamp(0.0, 1.0),
            (fs * cs[2] + fd * cb[2]).clamp(0.0, 1.0),
            (fs * cs[3] + fd * cb[3]).clamp(0.0, 1.0),
        ];
    }
    let un = |c: [f32; 4], a: f32| -> [f32; 3] {
        if a > 0.0 {
            [c[0] / a, c[1] / a, c[2] / a]
        } else {
            [0.0, 0.0, 0.0]
        }
    };
    let (cs3, cb3) = (un(cs, sa), un(cb, ba));
    let b = match blend {
        BlendMode::Hue => set_lum(set_sat(cs3, sat(cb3)), lum(cb3)),
        BlendMode::Saturation => set_lum(set_sat(cb3, sat(cs3)), lum(cb3)),
        BlendMode::Color => set_lum(cs3, lum(cb3)),
        BlendMode::Luminosity => set_lum(cb3, lum(cs3)),
        _ => separable_blend(blend, cb3, cs3),
    };
    let ao = sa + ba - sa * ba;
    let mut out = [0.0f32; 4];
    for i in 0..3 {
        out[i] =
            (sa * (1.0 - ba) * cs3[i] + sa * ba * b[i] + (1.0 - sa) * ba * cb3[i]).clamp(0.0, 1.0);
    }
    out[3] = ao.clamp(0.0, 1.0);
    out
}
/// PushSurface arm of `translate` (split out, WP-19 pure move):
/// swap in the slot's pooled context, rasterizing active-clip
/// coverage for the pop-time multiply.
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_push_surface(
    ctx: &mut RenderContext,
    slot: u16,
    t: &mut TranslateCtx<'_>,
) -> bool {
    // F-286/F-294: swap in the slot's pooled context.
    // Active clips cannot transplant between contexts,
    // so their combined coverage is rasterized here
    // and multiplied into the surface at PopSurface
    // (software inherits its clip mask the same way).
    let nested_same_slot = t.surface_stack.iter().any(|e| e.slot() == slot);
    let (vw, vh) = (ctx.width(), ctx.height());
    let inherited = *ctx.transform();
    let coverage: Option<Vec<u8>> = if t.clip_stack.is_empty() {
        None
    } else {
        match compute_clip_coverage(
            ctx,
            &t.clip_stack,
            t.capture_mask_pool,
            t.capture_mask_pm_pool,
            t.resources,
        ) {
            Some(c) => Some(c),
            None => return false,
        }
    };
    t.surface_coverages.push(coverage);
    if nested_same_slot {
        // F-297: nest the same slot on a fresh temp
        // context; the parked outer surface context
        // travels in the stack entry.
        let mut tmp = RenderContext::new_with(
            vw,
            vh,
            RenderSettings {
                num_threads: 0,
                ..Default::default()
            },
        );
        std::mem::swap(ctx, &mut tmp);
        ctx.reset();
        ctx.set_transform(inherited);
        t.surface_stack
            .push(SurfaceEntry::Temp(slot, Box::new(tmp)));
    } else {
        // WP-05b: bound pooled surface contexts (each
        // holds a wxh tile buffer); evict an arbitrary
        // parked slot when a new one would exceed the
        // cap. Parked contexts are never live here.
        if !t.surface_pool.contains_key(&slot) {
            while t.surface_pool.len() >= MAX_SURFACE_POOL_ENTRIES {
                let victim = *t.surface_pool.keys().next().expect("non-empty at cap");
                t.surface_pool.remove(&victim);
            }
        }
        let surf = t.surface_pool.entry(slot).or_insert_with(|| {
            RenderContext::new_with(
                vw,
                vh,
                RenderSettings {
                    num_threads: 0,
                    ..Default::default()
                },
            )
        });
        std::mem::swap(ctx, surf);
        ctx.reset();
        ctx.set_transform(inherited);
        t.surface_stack.push(SurfaceEntry::Pool(slot));
    }
    true
}

/// PopSurface arm of `translate` (split out, WP-19 pure move):
/// rasterize the finished surface, swap the parked context back
/// and apply the push-time clip coverage. Returns false only on
/// the (caller-guarded) empty-stack path via `true` continue.
pub(super) fn translate_pop_surface(ctx: &mut RenderContext, t: &mut TranslateCtx<'_>) -> bool {
    let Some(entry) = t.surface_stack.pop() else {
        return true;
    };
    let slot = entry.slot();
    // Rasterize the finished surface into its pool
    // pixmap, then swap the parked outer context back.
    let (vw, vh) = (ctx.width(), ctx.height());
    let pm = t
        .surface_pixmaps
        .entry(slot)
        .or_insert_with(|| Arc::new(Pixmap::new(vw, vh)));
    if pm.width() != vw || pm.height() != vh || Arc::get_mut(pm).is_none() {
        // Stale size, or a previous encoding still
        // holds a clone: allocate a fresh pixmap.
        *pm = Arc::new(Pixmap::new(vw, vh));
    }
    let pm_mut = Arc::get_mut(pm).expect("fresh pixmap unique");
    ctx.flush();
    ctx.render_with(pm_mut, t.resources, RasterizerSettings::default());
    match entry {
        SurfaceEntry::Pool(_) => {
            let stash = t.surface_pool.get_mut(&slot).expect("active slot pooled");
            std::mem::swap(ctx, stash);
        }
        SurfaceEntry::Temp(_, mut parked) => {
            std::mem::swap(ctx, &mut *parked);
        }
    }
    // F-294: apply the push-time clip coverage.
    if let Some(Some(cov)) = t.surface_coverages.pop() {
        if let Some(mut arc) = t.surface_pixmaps.remove(&slot) {
            if let Some(pm_mut) = Arc::get_mut(&mut arc) {
                let dst = pm_mut.data_as_u8_slice_mut();
                if dst.len() == cov.len() {
                    for (d, m) in dst
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(cov.as_chunks::<4>().0.iter())
                    {
                        let f = u16::from(m[3]);
                        for c in d.iter_mut() {
                            *c = ((*c as u16 * f + 127) / 255) as u8;
                        }
                    }
                }
            }
            t.surface_pixmaps.insert(slot, arc);
        }
    }
    true
}

/// PushLayer arm of `translate` (split out, WP-19 pure move):
/// capture-context routing for masked/filter layers, plain
/// vello layer push otherwise. Returns `(handled, layer_depth)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_push_layer(
    ctx: &mut RenderContext,
    opacity: &f32,
    blend: &BlendMode,
    blur: &f32,
    offset: &[f32; 2],
    mask_style: &MaskStyle,
    morphology: &Option<Morphology>,
    convolve: &Option<Convolve>,
    displacement: &Option<Displacement>,
    lighting: &Option<Lighting>,
    turbulence: &Option<Turbulence>,
    commands: &[RenderCommand],
    idx: usize,
    t: &mut TranslateCtx<'_>,
) -> (bool, usize) {
    let TranslateCtx {
        ref mut captures,
        ref mut clip_captures,
        ref mut capture_ctx_pool,
        ref mut capture_mask_pool,
        ref mut capture_mask_pm_pool,
        ref mut surface_stack,
        ref mut clip_stack,
        ref mut layer_prev_transforms,
        ref mut resources,
        replay_depth,
        layer_depth,
        ..
    } = &mut *t;
    let replay_depth = *replay_depth;
    *layer_depth += 1;
    let layer_depth = *layer_depth;
    // F-287/F-305: layers whose stream carries a
    // PushMask at this depth (or a CPU filter) cannot
    // use vello's push-time parameters, so capture
    // them on the capture-context stack: record into
    // pooled temp contexts, finish on the CPU at
    // PopLayer (blur, mask style, morphology,
    // convolve, displacement, lighting, turbulence,
    // mask, opacity -- software order), composite or
    // blit. Captures nest (F-305); composites
    // (non-SourceOver) stay outermost-only.
    {
        let alpha_mode = masked_layer_ahead(commands, idx);
        let arith = match blend {
            BlendMode::Arithmetic { k1, k2, k3, k4 } => Some([*k1, *k2, *k3, *k4]),
            _ => None,
        };
        let wants_capture = alpha_mode.is_some()
            || morphology.is_some()
            || convolve.is_some()
            || displacement.is_some()
            || lighting.is_some()
            || turbulence.is_some()
            || arith.is_some();
        if wants_capture {
            let needs_composite = arith.is_some() || !matches!(blend, BlendMode::SourceOver);
            let capturable = if needs_composite {
                replay_depth == 0
                    && layer_depth == 1
                    && surface_stack.is_empty()
                    && clip_captures.is_empty()
                    && captures.is_empty()
            } else {
                matches!(blend, BlendMode::SourceOver) && *offset == [0.0, 0.0]
            };
            if !capturable {
                return (false, layer_depth);
            }
            let clip_coverage = if needs_composite && !clip_stack.is_empty() {
                match compute_clip_coverage(
                    ctx,
                    clip_stack,
                    capture_mask_pool,
                    capture_mask_pm_pool,
                    resources,
                ) {
                    Some(c) => Some(c),
                    None => return (false, layer_depth),
                }
            } else {
                None
            };
            let (vw, vh) = (ctx.width(), ctx.height());
            let parked_outer = swap_in_ctx(ctx, acquire_ctx(capture_ctx_pool, vw, vh));
            captures.push(MaskCapture {
                depth: layer_depth,
                opacity: *opacity,
                alpha_mode: alpha_mode.unwrap_or(true),
                morphology: *morphology,
                convolve: *convolve,
                displacement: *displacement,
                lighting: *lighting,
                turbulence: *turbulence,
                arith,
                blend: *blend,
                arith_offset: *offset,
                clip_coverage,
                start_idx: idx,
                blur: *blur,
                mask_style: *mask_style,
                parked_outer,
                elem_parked: None,
                mask_pm: None,
                surface_len: surface_stack.len(),
            });
            return (true, layer_depth);
        }
    }
    if !matches!(mask_style, MaskStyle::Normal) {
        // F-303: mask styles only exist on the capture
        // finish path; plain layers fall back whole.
        return (false, layer_depth);
    }
    // F-279: Gaussian blur layer filter. Sigma mapping
    // mirrors the software backend (radius * 0.5);
    // cross-backend blur radii are approximate by
    // design (Kawase schedules elsewhere).
    let filter =
        (*blur > 0.0).then(|| Filter::from_function(FilterFunction::Blur { radius: blur * 0.5 }));
    ctx.push_layer(None, peniko_blend(*blend), Some(*opacity), None, filter);
    // F-280: pre-shift recording by the layer offset;
    // restored at PopLayer before compositing. The
    // stack entry exists for every layer so pops stay
    // balanced on plain layers too.
    let prev = *ctx.transform();
    layer_prev_transforms.push(prev);
    if *offset != [0.0, 0.0] {
        ctx.set_transform(prev * Affine::translate((offset[0] as f64, offset[1] as f64)));
    }
    (true, layer_depth)
}

/// PopLayer arm of `translate` (split out, WP-19 pure move):
/// finish capture layers (mask/blur/filter composite) or pop
/// the vello layer stack. Returns `(handled, layer_depth)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_pop_layer(
    ctx: &mut RenderContext,
    commands: &[RenderCommand],
    t: &mut TranslateCtx<'_>,
) -> (bool, usize) {
    let TranslateCtx {
        ref mut fs,
        ref mut swash_cache,
        ref mut scale_ctx,
        ref mut layout_cache,
        ref mut glyph_outline_cache,
        ref mut buffer,
        ref mut image_cache,
        ref mut resources,
        ref mut surface_pixmaps,
        ref mut surface_pool,
        ref mut capture_ctx_pool,
        ref mut capture_mask_pool,
        ref mut capture_elem_pm_pool,
        ref mut capture_mask_pm_pool,
        ref mut glyph_pm_cache,
        ref mut sdf_pm_cache,
        ref mut captures,
        ref mut surface_stack,
        ref mut layer_prev_transforms,
        ref mut layer_depth,
        replay_depth,
        ..
    } = &mut *t;
    // (layer_prev_transforms stays a reference: the plain path below
    // only peeks/pops it, matching the pre-bundle behavior.)
    let replay_depth = *replay_depth;
    if captures.last().is_some_and(|c| c.depth == *layer_depth) {
        // F-287: finish the capture -- rasterize the
        // element, multiply by mask (luminancexalpha
        // on premultiplied bytes, software parity),
        // scale by layer opacity, blit source-over.
        let mut cap = captures.pop().expect("checked above");
        if surface_stack.len() != cap.surface_len {
            return (false, *layer_depth);
        }
        let (vw, vh) = (ctx.width(), ctx.height());
        let mut elem_arc = rasterize_to_arc(ctx, capture_elem_pm_pool, resources);
        std::mem::swap(ctx, &mut cap.parked_outer);
        release_ctx(capture_ctx_pool, cap.parked_outer);
        let mask_bytes: Vec<u8> = cap
            .mask_pm
            .as_ref()
            .map(|pm| pm.data_as_u8_slice().to_vec())
            .unwrap_or_default();
        if let Some(mpm) = cap.mask_pm.take() {
            release_pm(capture_mask_pm_pool, mpm);
        }
        {
            // Nothing else clones this pixmap yet, so
            // the arc is uniquely ours to mutate.
            let elem = Arc::get_mut(&mut elem_arc).expect("pooled arc unique after take");
            let op = cap.opacity.clamp(0.0, 1.0);
            let dst = elem.data_as_u8_slice_mut();
            // F-303: sharp-alpha snapshot, Kawase blur,
            // mask-style restyle (software order).
            let sharp_alpha: Option<Vec<u8>> = if cap.mask_style != MaskStyle::Normal {
                Some(
                    dst.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|px| px[3])
                        .collect::<Vec<u8>>(),
                )
            } else {
                None
            };
            if cap.blur > 0.0 {
                let mut v = dst.to_vec();
                kawase_blur_region(&mut v, u32::from(vw) as i32, u32::from(vh) as i32, cap.blur);
                dst.copy_from_slice(&v);
            }
            if let Some(sharp) = &sharp_alpha {
                for (px, &s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(sharp.iter()) {
                    let b = px[3];
                    let styled = match cap.mask_style {
                        MaskStyle::Outer | MaskStyle::Solid => {
                            if s > 0 {
                                255
                            } else {
                                b
                            }
                        }
                        MaskStyle::Inner => {
                            if s > 0 {
                                b
                            } else {
                                0
                            }
                        }
                        MaskStyle::Normal => b,
                    };
                    if styled == b {
                        continue;
                    }
                    if b == 0 {
                        px[0] = 0;
                        px[1] = 0;
                        px[2] = 0;
                    } else {
                        let ratio = styled as f32 / b as f32;
                        for ch in &mut px[0..3] {
                            *ch = ((*ch as f32 * ratio).round().clamp(0.0, 255.0)) as u8;
                        }
                    }
                    px[3] = styled;
                }
            }
            // Software pop order (F-288): morphology,
            // then convolve, then mask multiply, then
            // opacity at composite.
            if let Some(m) = cap.morphology {
                apply_morphology(dst, u32::from(vw), u32::from(vh), m);
            }
            if let Some(c) = cap.convolve {
                apply_convolve(dst, u32::from(vw), u32::from(vh), c);
            }
            if let Some(disp) = cap.displacement {
                // F-124: rendered map surface snapshot
                // (length mismatch falls back to the
                // layer's own channels in the mirror).
                let surface_map = match disp.map {
                    Some(DisplacementMap::Surface(slot)) => surface_pixmaps
                        .get(&slot)
                        .map(|pm| pm.data_as_u8_slice().to_vec()),
                    _ => None,
                };
                apply_displacement(
                    dst,
                    u32::from(vw),
                    u32::from(vh),
                    disp,
                    surface_map.as_deref(),
                );
            }
            if let Some(lit) = cap.lighting {
                apply_lighting(dst, u32::from(vw), u32::from(vh), lit);
            }
            if let Some(turb) = cap.turbulence {
                apply_turbulence(dst, u32::from(vw), u32::from(vh), turb);
            }
            if dst.len() == mask_bytes.len() && !mask_bytes.is_empty() {
                for (d, m) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(mask_bytes.as_chunks::<4>().0.iter())
                {
                    let f: u16 = if cap.alpha_mode {
                        u16::from(m[3])
                    } else {
                        ((2125 * u32::from(m[0]) + 7154 * u32::from(m[1]) + 721 * u32::from(m[2]))
                            / 10000) as u16
                    };
                    for c in d.iter_mut() {
                        let v = (u16::from(*c) * f + 127) / 255;
                        *c = (f32::from(v as u8) * op).round() as u8;
                    }
                }
            } else {
                for c in dst.iter_mut() {
                    *c = (f32::from(*c) * op).round() as u8;
                }
            }
        }
        // F-296: arithmetic composite over the
        // backdrop, rasterized by replaying the
        // command prefix into a scratch context
        // (outermost layer only -- see capture entry).
        let mut back_holder: Option<Arc<Pixmap>> = None;
        let composite_blend = cap.arith.is_some() || !matches!(cap.blend, BlendMode::SourceOver);
        if composite_blend {
            let [k1, k2, k3, k4] = cap.arith.unwrap_or([0.0; 4]);
            let (vw_s, vh_s) = (ctx.width(), ctx.height());
            let mut replay_ctx = RenderContext::new_with(
                vw_s,
                vh_s,
                RenderSettings {
                    num_threads: 0,
                    ..Default::default()
                },
            );
            let ok = translate(
                &mut replay_ctx,
                &commands[..cap.start_idx],
                &mut TranslateCtx {
                    fs: fs.as_deref_mut(),
                    swash_cache,
                    scale_ctx,
                    layout_cache,
                    glyph_outline_cache,
                    buffer,
                    image_cache,
                    resources,
                    surface_pool,
                    surface_pixmaps,
                    capture_ctx_pool,
                    capture_mask_pool,
                    capture_elem_pm_pool,
                    capture_mask_pm_pool,
                    glyph_pm_cache,
                    sdf_pm_cache,
                    replay_depth: replay_depth + 1,
                    transform_stack: Vec::new(),
                    layer_prev_transforms: Vec::new(),
                    surface_stack: Vec::new(),
                    clip_depth: 0,
                    layer_depth: 0,
                    captures: Vec::new(),
                    clip_captures: Vec::new(),
                    clip_stack: Vec::new(),
                    surface_coverages: Vec::new(),
                },
            );
            if !ok {
                return (false, *layer_depth);
            }
            let mut back_arc = rasterize_to_arc(&mut replay_ctx, capture_mask_pm_pool, resources);
            let back = Arc::get_mut(&mut back_arc).expect("unique backdrop");
            if let Some(elem) = Arc::get_mut(&mut elem_arc) {
                let src = elem.data_as_u8_slice();
                let dst = back.data_as_u8_slice_mut();
                let (tw, th) = (i32::from(vw_s), i32::from(vh_s));
                let ox = cap.arith_offset[0].round() as i32;
                let oy = cap.arith_offset[1].round() as i32;
                for y in 0..th {
                    for x in 0..tw {
                        let (sx, sy) = (x - ox, y - oy);
                        if sx < 0 || sy < 0 || sx >= tw || sy >= th {
                            continue;
                        }
                        let si = (sy as usize * tw as usize + sx as usize) * 4;
                        let di = (y as usize * tw as usize + x as usize) * 4;
                        let clip_f = match &cap.clip_coverage {
                            Some(cov) => f32::from(cov[di + 3]) / 255.0,
                            None => 1.0,
                        };
                        if clip_f <= 0.0 {
                            continue;
                        }
                        let csq = [
                            src[si] as f32 / 255.0,
                            src[si + 1] as f32 / 255.0,
                            src[si + 2] as f32 / 255.0,
                            src[si + 3] as f32 / 255.0,
                        ];
                        let cbq = [
                            dst[di] as f32 / 255.0,
                            dst[di + 1] as f32 / 255.0,
                            dst[di + 2] as f32 / 255.0,
                            dst[di + 3] as f32 / 255.0,
                        ];
                        let comp = if cap.arith.is_some() {
                            let mut o = [0.0f32; 4];
                            for c in 0..4 {
                                o[c] = (k1 * csq[c] * cbq[c] + k2 * csq[c] + k3 * cbq[c] + k4)
                                    .clamp(0.0, 1.0);
                            }
                            o
                        } else {
                            composite_pixel(cap.blend, csq, cbq)
                        };
                        for c in 0..4 {
                            dst[di + c] = ((cbq[c] + (comp[c] - cbq[c]) * clip_f).clamp(0.0, 1.0)
                                * 255.0)
                                .round() as u8;
                        }
                    }
                }
            }
            back_holder = Some(back_arc);
        }
        if let Some(arc) = back_holder {
            blit_pm(ctx, &arc);
            release_pm(capture_mask_pm_pool, arc);
            release_pm(capture_elem_pm_pool, elem_arc);
        } else {
            blit_pm(ctx, &elem_arc);
            release_pm(capture_elem_pm_pool, elem_arc);
        }
    } else {
        if let Some(prev) = layer_prev_transforms.pop() {
            ctx.set_transform(prev);
        }
        ctx.pop_layer();
    }
    *layer_depth = (*layer_depth).saturating_sub(1);
    (true, *layer_depth)
}

/// SetClipPath arm of `translate` (split out, WP-19 pure move).
/// Returns `(handled, clip_depth)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_set_clip(
    ctx: &mut RenderContext,
    path: &Path2D,
    rule: &ClipRule,
    op: &ClipCombine,
    t: &mut TranslateCtx<'_>,
) -> (bool, usize) {
    let TranslateCtx {
        ref mut clip_depth,
        ref mut clip_stack,
        ref mut clip_captures,
        ref mut captures,
        ref mut capture_ctx_pool,
        ref mut capture_mask_pool,
        ref mut capture_mask_pm_pool,
        ref mut surface_stack,
        ref mut resources,
        ..
    } = &mut *t;
    let Some(bez) = path_to_bez(path) else {
        return (false, *clip_depth);
    };
    // F-290: outside-EvenOdd coverage (Intersect+
    // InverseEvenOdd, Difference+EvenOdd) cannot be a
    // vello clip layer. Capture the clipped region:
    // rasterize inverted coverage, record content into
    // the pooled temp context, and multiply at the
    // matching ResetClipPath. Unclipped, uncaptured,
    // off-surface contexts only.
    let outside_evenodd = matches!(
        (op, rule),
        (ClipCombine::Intersect, ClipRule::InverseEvenOdd)
            | (ClipCombine::Difference, ClipRule::EvenOdd)
    );
    // F-295: outside-NonZero coverage (Intersect+
    // InverseNonZero, Difference+NonZero) rasterizes
    // the NZ coverage and inverts its alpha.
    let outside_nonzero = matches!(
        (op, rule),
        (ClipCombine::Intersect, ClipRule::InverseNonZero)
            | (ClipCombine::Difference, ClipRule::NonZero)
    );
    if outside_evenodd || outside_nonzero {
        // F-305: clip captures stack -- allowed inside
        // captures/surfaces/clips (depths recorded);
        // only mask-recording phase is excluded (the
        // parked element context would be swapped
        // under the recording mask context).
        if captures.last().is_some_and(|c| c.elem_parked.is_some()) {
            return (false, *clip_depth);
        }
        let (vw, vh) = (ctx.width(), ctx.height());
        let mut parked = swap_in_ctx(ctx, acquire_ctx(capture_mask_pool, vw, vh));
        if outside_evenodd {
            if !fill_inverse_evenodd(ctx, &bez, Color::rgba(1.0, 1.0, 1.0, 1.0)) {
                return (false, *clip_depth);
            }
        } else {
            ctx.set_paint(vello_color(Color::rgba(1.0, 1.0, 1.0, 1.0)));
            ctx.set_fill_rule(Fill::NonZero);
            ctx.fill_path(&bez);
            ctx.set_fill_rule(Fill::NonZero);
        }
        let mut cov_arc = rasterize_to_arc(ctx, capture_mask_pm_pool, resources);
        std::mem::swap(ctx, &mut parked);
        release_ctx(capture_mask_pool, parked);
        if outside_nonzero {
            if let Some(pm) = Arc::get_mut(&mut cov_arc) {
                invert_pm_alpha(pm);
            }
        }
        let parked_outer = swap_in_ctx(ctx, acquire_ctx(capture_ctx_pool, vw, vh));
        clip_captures.push(ClipCapture {
            parked_outer,
            coverage_pm: cov_arc,
            surface_len: surface_stack.len(),
        });
    } else {
        *clip_depth += 1;
        // F-294: remember the effective clip for
        // surface coverage (Difference+Inverse*
        // reduces to the base rule).
        let eff_rule = match (op, rule) {
            (ClipCombine::Difference, ClipRule::InverseEvenOdd) => ClipRule::EvenOdd,
            (ClipCombine::Difference, ClipRule::InverseNonZero) => ClipRule::NonZero,
            _ => *rule,
        };
        clip_stack.push((path.clone(), eff_rule));
        // F-282: clip layers honor the current fill rule.
        ctx.set_fill_rule(match rule {
            ClipRule::EvenOdd | ClipRule::InverseEvenOdd => Fill::EvenOdd,
            _ => Fill::NonZero,
        });
        ctx.push_clip_layer(&bez);
        ctx.set_fill_rule(Fill::NonZero);
    }
    (true, *clip_depth)
}

/// ResetClipPath arm of `translate` (split out, WP-19 pure move).
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_reset_clip(ctx: &mut RenderContext, t: &mut TranslateCtx<'_>) -> bool {
    let TranslateCtx {
        clip_depth,
        ref mut clip_stack,
        ref mut clip_captures,
        ref mut captures,
        ref mut surface_stack,
        ref mut capture_ctx_pool,
        ref mut capture_elem_pm_pool,
        ref mut capture_mask_pm_pool,
        ref mut resources,
        ..
    } = &mut *t;
    if *clip_depth == 0 && !clip_captures.is_empty() {
        // F-290/F-305: finish the innermost
        // capture-clip region -- rasterize content,
        // multiply premultiplied bytes by inverted
        // coverage alpha, blit.
        if captures.last().is_some_and(|c| c.elem_parked.is_some()) {
            return false;
        }
        let mut cap = clip_captures.pop().expect("checked above");
        if surface_stack.len() != cap.surface_len {
            return false;
        }
        let mut elem_arc = rasterize_to_arc(ctx, capture_elem_pm_pool, resources);
        std::mem::swap(ctx, &mut cap.parked_outer);
        release_ctx(capture_ctx_pool, cap.parked_outer);
        let cov_bytes: Vec<u8> = cap.coverage_pm.data_as_u8_slice().to_vec();
        if let Some(elem) = Arc::get_mut(&mut elem_arc) {
            let dst = elem.data_as_u8_slice_mut();
            if dst.len() == cov_bytes.len() {
                for (d, m) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(cov_bytes.as_chunks::<4>().0.iter())
                {
                    let f = u16::from(m[3]);
                    for c in d.iter_mut() {
                        *c = ((*c as u16 * f + 127) / 255) as u8;
                    }
                }
            }
        }
        blit_pm(ctx, &elem_arc);
        release_pm(capture_elem_pm_pool, elem_arc);
        release_pm(capture_mask_pm_pool, cap.coverage_pm);
    } else {
        for _ in 0..*clip_depth {
            ctx.pop_layer();
        }
        *clip_depth = 0;
        clip_stack.clear();
    };
    true
}
