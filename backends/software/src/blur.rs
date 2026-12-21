//! Glass (backdrop blur) rendering for the software backend (T2).
//!
//! [`SoftwareBackend::draw_glass_impl`] samples the live backdrop behind a
//! rounded-rect panel, blurs it with the shared Kawase schedule from
//! [`bitras_core::blur`] (the same algorithm the OpenGL, WebGPU and
//! Vulkan backends use), tints it, keeps the panel transparent outside the
//! rounded mask, and adds a subtle fresnel edge light. Everything works on
//! the plain RGBA8 pixel buffer -- no extra tiny-skia surface needed.

use super::*;
use bitras_core::blur::{kawase_offsets, KAWASE_WEIGHTS, MAX_BLUR_RADIUS};
use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::lighting::{FluenceGrid, GlassLight, GlassOptics};

/// Signed distance (px) from a uniform-radius rounded rect, negative inside.
fn sd_rounded_rect(px: f32, py: f32, rect: Rect, radius: f32) -> f32 {
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + rect.height * 0.5;
    let hw = rect.width * 0.5 - radius;
    let hh = rect.height * 0.5 - radius;
    let qx = (px - cx).abs() - hw;
    let qy = (py - cy).abs() - hh;
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    // IQ's rounded-box SDF: the `- radius` term turns the inset box back
    // into the real outline. Without it the mask shrinks by `radius` on
    // every side and a rounded panel loses its outer ring.
    (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - radius
}

/// Signed distance from a rounded rect with per-corner radii in
/// `[TL, TR, BR, BL]` order. Each quadrant selects its corner radius; with
/// every radius clamped to half the shorter side the four arcs cannot cross
/// the centre lines, so the quadrant choice is exact. Matches the vec4 SDF
/// used by the Vulkan/WebGPU composite shader.
fn sd_rounded_rect_corners(px: f32, py: f32, rect: Rect, radii: [f32; 4]) -> f32 {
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

/// Apply one Kawase pass: a 9-tap 2D kernel (center + four diagonals +
/// four axes) with the shared weights, taps offset by `offset` texels and
/// clamped to the region bounds. Reads `src`, writes `dst`.
/// F-085 (#61): run `f` over disjoint row chunks of `dst`
/// (each chunk paired with its starting row) across scoped
/// threads when the image is large enough to amortize spawns;
/// otherwise run sequentially. Per-pixel passes are
/// deterministic, so parallel output is bit-identical.
pub(crate) fn for_each_row_chunk<F>(dst: &mut [u8], row_bytes: usize, total_rows: usize, f: F)
where
    F: Fn(&mut [u8], usize) + Sync,
{
    if row_bytes == 0 || total_rows == 0 {
        return;
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
    let pixels = total_rows * (row_bytes / 4);
    if threads <= 1 || pixels < 262_144 || total_rows < threads {
        f(dst, 0);
        return;
    }
    let rows_per = total_rows.div_ceil(threads);
    std::thread::scope(|s| {
        let mut rest = dst;
        let mut y0 = 0usize;
        while y0 < total_rows {
            let take = rows_per.min(total_rows - y0);
            let (chunk, tail) = rest.split_at_mut(take * row_bytes);
            rest = tail;
            let f_ref = &f;
            let y_start = y0;
            s.spawn(move || f_ref(chunk, y_start));
            y0 += take;
        }
    });
}

fn kawase_pass(src: &[u8], dst: &mut [u8], tw: i32, th: i32, offset: f32) {
    let w = tw;
    let h = th;
    let dx = offset.round() as i32;
    let dy = dx;
    let (cw, dw, aw) = (
        KAWASE_WEIGHTS.0 as f64,
        KAWASE_WEIGHTS.1 as f64,
        KAWASE_WEIGHTS.2 as f64,
    );
    let taps: [(i32, i32, f64); 9] = [
        (0, 0, cw),
        (dx, dy, dw),
        (-dx, dy, dw),
        (dx, -dy, dw),
        (-dx, -dy, dw),
        (dx, 0, aw),
        (-dx, 0, aw),
        (0, dy, aw),
        (0, -dy, aw),
    ];
    // F-085: rows are independent given the src snapshot.
    let row_bytes = (w as usize) * 4;
    for_each_row_chunk(dst, row_bytes, h.max(0) as usize, |chunk, y0| {
        let rows = chunk.len() / row_bytes;
        for ly in 0..rows {
            let y = y0 as i32 + ly as i32;
            for x in 0..w {
                let mut acc = [0.0f64; 4];
                for (tx, ty, wt) in taps {
                    let sx = x.saturating_add(tx).clamp(0, w - 1);
                    let sy = y.saturating_add(ty).clamp(0, h - 1);
                    let idx = (i64::from(sy) * i64::from(w) + i64::from(sx)) as usize * 4;
                    for c in 0..4 {
                        acc[c] += src[idx + c] as f64 * wt;
                    }
                }
                let o = (ly * w as usize + x as usize) * 4;
                for c in 0..4 {
                    chunk[o + c] = acc[c].round().min(255.0) as u8;
                }
            }
        }
    });
}

/// Apply the shared Kawase schedule (one pass per offset) to a premultiplied
/// RGBA8 region, ping-ponging between `data` and `scratch`. The final result
/// is left back in `data`.
pub(crate) fn kawase_blur_region(
    data: &mut Vec<u8>,
    scratch: &mut Vec<u8>,
    tw: i32,
    th: i32,
    offsets: &[f32],
) {
    let mut cur: &mut Vec<u8> = data;
    let mut other: &mut Vec<u8> = scratch;
    for &off in offsets {
        kawase_pass(cur, other, tw, th, off);
        std::mem::swap(&mut cur, &mut other);
    }
    if offsets.len() % 2 == 1 {
        data.copy_from_slice(&scratch[..]);
    }
}

/// Blend the blurred backdrop region with the tint and fresnel edge, masked to
/// the rounded panel. Sampled screen-space pixels must pass the panel's
/// per-corner radii `[TL, TR, BR, BL]` for the edge band.
///
/// `origin` is the screen-space coordinate of region pixel `(0, 0)`; the SDF
/// mask is evaluated at the true screen position `origin + (cx, cy)`. Without
/// this, a non-zero blur pad would shift the rounded cutout (and with it the
/// frame's transparent regions) by `pad` pixels.
fn blend_glass_region(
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
            // True screen-space pixel for this region sample.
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
            // De-premultiply the blurred backdrop.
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
            // Tint over blurred backdrop.
            let mut oa = ta + ba * (1.0 - ta);
            let mut or = tr * ta + br * (1.0 - ta);
            let mut og = tg * ta + bg * (1.0 - ta);
            let mut ob = tb * ta + bb * (1.0 - ta);
            // Fresnel edge: a soft 3px bevel just inside the rounded border
            // (Raven `1 + d/bevel`). The band is wider than the mask AA so the
            // first fully-covered inside pixel is lit on every backend.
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

/// Bilinear backdrop sample in straight RGBA from a premultiplied
/// region, with edge clamp. Used by the lit-glass refraction offset so
/// the panel samples a shifted backdrop without a second blur pass.
fn sample_region_straight(region: &[u8], tw: usize, th: usize, fx: f32, fy: f32) -> [f32; 4] {
    if tw == 0 || th == 0 {
        return [0.0; 4];
    }
    let clamp_ix = |v: f32, max: usize| -> (usize, usize, f32) {
        let max_f = (max - 1) as f32;
        let v = if v.is_finite() {
            v.clamp(0.0, max_f)
        } else {
            0.0
        };
        let lo = v.floor() as usize;
        let hi = (lo + 1).min(max - 1);
        (lo, hi, v - lo as f32)
    };
    let (x0, x1, tx) = clamp_ix(fx, tw);
    let (y0, y1, ty) = clamp_ix(fy, th);
    let px = |x: usize, y: usize| -> [f32; 4] {
        let o = (y * tw + x) * 4;
        let a = region.get(o + 3).copied().unwrap_or(0) as f32 / 255.0;
        if a <= 0.0 {
            return [0.0, 0.0, 0.0, 0.0];
        }
        [
            region.get(o).copied().unwrap_or(0) as f32 / (255.0 * a),
            region.get(o + 1).copied().unwrap_or(0) as f32 / (255.0 * a),
            region.get(o + 2).copied().unwrap_or(0) as f32 / (255.0 * a),
            a,
        ]
    };
    let mut out = [0.0f32; 4];
    for (x, y, wgt) in [
        (x0, y0, (1.0 - tx) * (1.0 - ty)),
        (x1, y0, tx * (1.0 - ty)),
        (x0, y1, (1.0 - tx) * ty),
        (x1, y1, tx * ty),
    ] {
        let p = px(x, y);
        for c in 0..4 {
            out[c] += p[c] * wgt;
        }
    }
    out
}

/// Lit-glass blend: like [`blend_glass_region`], but evaluates the
/// fluence grid, panel normal, Beer-Lambert absorption, and a
/// refraction offset through [`bitras_core::lighting::lit_glass_rgb`].
/// With default optics, no grid, and legacy mode the output matches
/// [`blend_glass_region`] except the rim also multiplies fluence=1.
#[allow(clippy::too_many_arguments)]
fn blend_lit_glass_region(
    data: &mut [u8],
    tw: usize,
    th: usize,
    origin: (f32, f32),
    panel: Rect,
    radii: [f32; 4],
    tint: (f32, f32, f32, f32),
    optics: &GlassOptics,
    fluence_grid: Option<&FluenceGrid>,
) {
    let s = optics.sanitized();
    let photometric = s.thickness_px > 0.0
        || s.bevel_px > 0.0
        || s.dispersion != 0.0
        || s.frost > 0.0
        || s.absorption_rgb_per_px != [0.0; 3]
        || s.normal_tilt_deg > 0.0;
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
            let panel_normal =
                bitras_core::lighting::glass_panel_normal(d, sx, sy, panel, radii, &s);
            let refract_px = if photometric {
                let edge = if s.bevel_px > 0.0 {
                    s.bevel_px * (1.0 + s.frost)
                } else {
                    3.0
                };
                let edge_factor = (1.0 + d / edge.max(1e-6)).clamp(0.0, 1.0);
                let strength = s.thickness_px * 0.08 * edge_factor;
                // Dispersion spreads the sample by channel in the
                // CPU reference; the GPU path does the same per tap.
                strength * (1.0 + s.dispersion)
            } else {
                0.0
            };
            let sample_at = |shift: f32| -> [f32; 4] {
                if shift == 0.0 {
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
                    [br, bg, bb, ba]
                } else {
                    let dirx = panel_normal[0];
                    let diry = panel_normal[1];
                    sample_region_straight(
                        data,
                        tw,
                        th,
                        cx as f32 + dirx * shift,
                        cy as f32 + diry * shift,
                    )
                }
            };
            let backdrop = if photometric && s.dispersion.abs() > 1e-6 {
                let spread = s.dispersion * 40.0;
                let b0 = sample_at(-spread);
                let b1 = sample_at(0.0);
                let b2 = sample_at(spread);
                [b0[0], b1[1], b2[2], b1[3]]
            } else {
                sample_at(refract_px)
            };
            let fluence = match fluence_grid {
                Some(grid) => {
                    let u = if panel.width > 0.0 {
                        (sx - panel.x) / panel.width
                    } else {
                        0.0
                    };
                    let v = if panel.height > 0.0 {
                        (sy - panel.y) / panel.height
                    } else {
                        0.0
                    };
                    grid.sample(u, v)
                }
                None => 1.0,
            };
            let [or, og, ob, oa] = bitras_core::lighting::lit_glass_rgb(
                backdrop,
                [tr, tg, tb, ta],
                d,
                fluence,
                panel_normal,
                &s,
                photometric,
            );
            let frost_mix = if photometric {
                s.frost * coverage * 0.25
            } else {
                0.0
            };
            let (or, og, ob) = if frost_mix > 0.0 {
                (
                    or + (1.0 - or) * frost_mix,
                    og + (1.0 - og) * frost_mix,
                    ob + (1.0 - ob) * frost_mix,
                )
            } else {
                (or, og, ob)
            };
            data[o] = (or * oa * 255.0 * coverage).round().min(255.0) as u8;
            data[o + 1] = (og * oa * 255.0 * coverage).round().min(255.0) as u8;
            data[o + 2] = (ob * oa * 255.0 * coverage).round().min(255.0) as u8;
            data[o + 3] = (oa * 255.0 * coverage).round().min(255.0) as u8;
        }
    }
}

impl SoftwareBackend {
    /// Render a frosted-glass panel (T2): samples the live backdrop behind
    /// `rect`, applies the shared Kawase blur, tints the result, masks it to
    /// the rounded corners, and adds the fresnel edge light. The panel stays
    /// fully transparent outside its rounded rect so the original backdrop
    /// remains visible there.
    /// General backdrop filter (F-064): blur the backdrop region in
    /// place -- no tint, no fresnel. Region/rounding/clip handling
    /// mirrors draw_glass_impl; outside the rounded rect the
    /// backdrop is preserved (region pixels there are zeroed and
    /// composited transparent).
    /// Kawase-blur `region` (premultiplied RGBA8, `tw`x`th`) with the
    /// F-080 content-hash cache: identical backdrop pixels at the
    /// same radius reuse the blurred result across frames.
    pub(crate) fn cached_blur_region(
        &mut self,
        region: &[u8],
        tw: i32,
        th: i32,
        blur_radius: f32,
    ) -> Vec<u8> {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        region.hash(&mut h);
        (tw, th, blur_radius.to_bits()).hash(&mut h);
        let hash = h.finish();
        // L3: structural verify on hash hit (region bytes compared),
        // so a hash collision can never serve wrong blurred pixels.
        let hit = self.backdrop_cache.iter().position(|(k, _)| {
            k.hash == hash
                && k.tw == tw
                && k.th == th
                && k.radius_bits == blur_radius.to_bits()
                && k.region == region
        });
        if let Some(idx) = hit {
            // LRU: a hit moves to the back so a hot region survives eviction.
            let entry = self.backdrop_cache.remove(idx);
            let hit = entry.1.clone();
            self.backdrop_cache.push(entry);
            self.backdrop_cache_hits += 1;
            return hit;
        }
        let mut out = region.to_vec();
        let mut scratch = out.clone();
        let offsets = kawase_offsets(blur_radius);
        kawase_blur_region(&mut out, &mut scratch, tw, th, &offsets);
        while self.backdrop_cache.len() >= 8 {
            self.backdrop_cache.remove(0);
        }
        if region.len() <= 16 * 1024 * 1024 {
            self.backdrop_cache.push((
                super::BackdropBlurKey {
                    hash,
                    region: region.to_vec(),
                    tw,
                    th,
                    radius_bits: blur_radius.to_bits(),
                },
                out.clone(),
            ));
        }
        out
    }

    pub(crate) fn backdrop_filter_impl(
        &mut self,
        rect: Rect,
        blur_radius: f32,
        border_radius: [f32; 4],
    ) {
        let radius = (blur_radius.ceil() as u32).min(MAX_BLUR_RADIUS);
        let pad = radius as i32;
        let pw = self.pixmap.width() as i32;
        let ph = self.pixmap.height() as i32;
        let ix = rect.x.floor() as i32;
        let iy = rect.y.floor() as i32;
        let iw = rect.width.ceil() as i32;
        let ih = rect.height.ceil() as i32;
        let sx = (ix.saturating_sub(pad)).max(0);
        let sy = (iy.saturating_sub(pad)).max(0);
        let ex = (ix.saturating_add(iw).saturating_add(pad)).min(pw);
        let ey = (iy.saturating_add(ih).saturating_add(pad)).min(ph);
        let tw = ex - sx;
        let th = ey - sy;
        if tw <= 0 || th <= 0 {
            return;
        }
        let twu = tw as usize;
        let thu = th as usize;
        let mut region = vec![0u8; twu * thu * 4];
        {
            let main = self.pixmap.data();
            for row in 0..thu {
                let src_off = ((sy as i64 + row as i64) * pw as i64 + sx as i64) as usize * 4;
                let dst_off = row * twu * 4;
                region[dst_off..dst_off + twu * 4]
                    .copy_from_slice(&main[src_off..src_off + twu * 4]);
            }
        }
        if radius > 0 {
            region = self.cached_blur_region(&region, tw, th, blur_radius);
        }
        // Zero everything outside the rounded rect (coverage from the
        // same SDF the glass path uses), keeping premultiplied
        // backdrop values inside (identity tint).
        let fit = rect.width.min(rect.height) * 0.5;
        let radii = border_radius.map(|r| r.max(0.0).min(fit));
        let panel = Rect::new(rect.x, rect.y, rect.width, rect.height);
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
                    // Edge AA: scale premultiplied channels by coverage
                    // so the composite blends toward the original.
                    for c in 0..4 {
                        region[o + c] = (region[o + c] as f32 * coverage).round() as u8;
                    }
                }
            }
        }
        let Some(size) = sk::IntSize::from_wh(twu as u32, thu as u32) else {
            return;
        };
        if let Some(pm) = sk::Pixmap::from_vec(region, size) {
            self.pixmap.draw_pixmap(
                sx,
                sy,
                pm.as_ref(),
                &sk::PixmapPaint::default(),
                sk::Transform::identity(),
                self.clip_mask.as_ref(),
            );
        }
    }

    pub(crate) fn draw_glass_impl(
        &mut self,
        rect: Rect,
        blur_radius: f32,
        tint: Color,
        border_radius: [f32; 4],
    ) {
        let radius = (blur_radius.ceil() as u32).min(MAX_BLUR_RADIUS);
        let pad = radius as i32;

        let pw = self.pixmap.width() as i32;
        let ph = self.pixmap.height() as i32;
        let ix = rect.x.floor() as i32;
        let iy = rect.y.floor() as i32;
        let iw = rect.width.ceil() as i32;
        let ih = rect.height.ceil() as i32;

        // Region to sample (clamped to the surface).
        let sx = (ix.saturating_sub(pad)).max(0);
        let sy = (iy.saturating_sub(pad)).max(0);
        let ex = (ix.saturating_add(iw).saturating_add(pad)).min(pw);
        let ey = (iy.saturating_add(ih).saturating_add(pad)).min(ph);
        let tw = ex - sx;
        let th = ey - sy;
        if tw <= 0 || th <= 0 {
            return;
        }
        let twu = tw as usize;
        let thu = th as usize;

        // Copy the backdrop region out of the premultiplied surface.
        let mut region = vec![0u8; twu * thu * 4];
        {
            let main = self.pixmap.data();
            for row in 0..thu {
                let src_off = ((sy as i64 + row as i64) * pw as i64 + sx as i64) as usize * 4;
                let dst_off = row * twu * 4;
                region[dst_off..dst_off + twu * 4]
                    .copy_from_slice(&main[src_off..src_off + twu * 4]);
            }
        }

        // Blur the region (backdrop only) when a blur radius is requested,
        // using the shared Kawase schedule from core (F-080 cache).
        if radius > 0 {
            region = self.cached_blur_region(&region, tw, th, blur_radius);
        }

        // Per-corner radii for the mask/fresnel band, clamped to fit the panel.
        // Mixed radii (e.g. `[16,16,0,0]`) are an API contract shared with the
        // Vulkan/WebGPU composite shader; a single max radius rounded corners
        // that must stay square.
        let fit = rect.width.min(rect.height) * 0.5;
        let radii = border_radius.map(|r| r.max(0.0).min(fit));
        let (tr, tg, tb, ta) = (
            tint.r.clamp(0.0, 1.0),
            tint.g.clamp(0.0, 1.0),
            tint.b.clamp(0.0, 1.0),
            tint.a.clamp(0.0, 1.0),
        );
        // The panel is in screen space; the region origin (sx, sy) lets the
        // SDF evaluate each sample at its true screen position.
        let panel = Rect::new(rect.x, rect.y, rect.width, rect.height);
        blend_glass_region(
            &mut region,
            twu,
            thu,
            (sx as f32, sy as f32),
            panel,
            radii,
            (tr, tg, tb, ta),
        );

        // Composite the region back; pixels outside the rounded mask are now
        // fully transparent, so the untouched backdrop is preserved. The active
        // clip mask (SetClipPath) still constrains the composite.
        let Some(size) = sk::IntSize::from_wh(twu as u32, thu as u32) else {
            return;
        };
        if let Some(pm) = sk::Pixmap::from_vec(region, size) {
            self.pixmap.draw_pixmap(
                sx,
                sy,
                pm.as_ref(),
                &sk::PixmapPaint::default(),
                sk::Transform::identity(),
                self.clip_mask.as_ref(),
            );
        }
    }

    /// Full physical slab (Rune `rune-light`): full-frame backdrop capture,
    /// 7-level frost pyramid, and `PhysicalGlass::render_pixel_at` over the
    /// expanded bounds (shadow/caustic reach + union shape B). Tint and the
    /// Kawase blur radius are not used in this mode -- frost is carried by
    /// the pyramid, exactly like the reference.
    pub(crate) fn draw_physical_glass_impl(
        &mut self,
        rect: Rect,
        _tint: Color,
        border_radius: [f32; 4],
        optics: &GlassOptics,
        fluence_grid: Option<&FluenceGrid>,
        glass_lights: &[GlassLight],
    ) {
        use bitras_core::physical_glass::{
            glass_sdf, reach_for, Backdrop, FluenceSource, FrostPyramid, GlassSlab, PhysicalGlass,
        };
        let pw = self.pixmap.width() as i32;
        let ph = self.pixmap.height() as i32;
        if pw <= 0 || ph <= 0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let sanitized = optics.sanitized();
        let slab = GlassSlab::from_optics(rect, border_radius, &sanitized);
        let reach = reach_for(&sanitized.settings).ceil();
        // Union of shape A and (optional) shape B, expanded by reach.
        let mut min_x = slab.a[0];
        let mut min_y = slab.a[1];
        let mut max_x = slab.a[0] + slab.a[2].max(0.0);
        let mut max_y = slab.a[1] + slab.a[3].max(0.0);
        if slab.b[2] > 0.0 {
            min_x = min_x.min(slab.b[0]);
            min_y = min_y.min(slab.b[1]);
            max_x = max_x.max(slab.b[0] + slab.b[2]);
            max_y = max_y.max(slab.b[1] + slab.b[3]);
        }
        let sx = ((min_x - reach).floor() as i32).max(0);
        let sy = ((min_y - reach).floor() as i32).max(0);
        let ex = ((max_x + reach).ceil() as i32).min(pw);
        let ey = ((max_y + reach).ceil() as i32).min(ph);
        let tw = ex - sx;
        let th = ey - sy;
        if tw <= 0 || th <= 0 {
            return;
        }
        // Backdrop + pyramid cache (content-hashed, LRU): a static
        // backdrop behind physical glass builds the 7-level pyramid
        // once per distinct frame content instead of per panel/frame.
        let entry = {
            use std::hash::{Hash, Hasher};
            let mut h = rustc_hash::FxHasher::default();
            pw.hash(&mut h);
            ph.hash(&mut h);
            self.pixmap.data().hash(&mut h);
            let key = h.finish();
            // L3: verify a hash hit against the cached backdrop
            // pixels before serving it (hash collisions must miss).
            let verified_hit = self
                .phys_backdrop_cache
                .iter()
                .position(|(k, _)| *k == key)
                .filter(|&idx| {
                    bitras_core::physical_glass::Backdrop::from_premultiplied_rgba8(
                        pw as u32,
                        ph as u32,
                        self.pixmap.data(),
                    ) == self.phys_backdrop_cache[idx].1 .0
                });
            match verified_hit {
                Some(idx) => {
                    let e = self.phys_backdrop_cache.remove(idx);
                    let arc = e.1.clone();
                    self.phys_backdrop_cache.push(e);
                    self.phys_backdrop_hits += 1;
                    arc
                }
                None => {
                    let backdrop = Backdrop::from_premultiplied_rgba8(
                        pw as u32,
                        ph as u32,
                        self.pixmap.data(),
                    );
                    let pyramid = FrostPyramid::build(&backdrop);
                    let arc = std::sync::Arc::new((backdrop, pyramid));
                    while self.phys_backdrop_cache.len() >= 4 {
                        self.phys_backdrop_cache.remove(0);
                    }
                    self.phys_backdrop_cache.push((key, arc.clone()));
                    arc
                }
            }
        };
        let (backdrop, pyramid) = &*entry;
        let fluence = FluenceSource::from_grid(fluence_grid, rect);
        let glass = PhysicalGlass::new(
            slab,
            sanitized.settings,
            glass_lights,
            backdrop,
            pyramid,
            fluence,
        );
        let raw_reach = reach_for(&sanitized.settings);
        let twu = tw as usize;
        let thu = th as usize;
        let mut region = vec![0u8; twu * thu * 4];
        for row in 0..thu {
            for col in 0..twu {
                let x = sx + col as i32;
                let y = sy + row as i32;
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                if glass_sdf(&slab, p) > raw_reach || slab.p1[3] <= 0.0 {
                    continue; // transparent: backdrop unchanged
                }
                let out = glass.render_pixel_at([x as f32, y as f32]);
                let o = (row * twu + col) * 4;
                // Destination is premultiplied; preserve its alpha.
                let src_off = ((y * pw + x) as usize) * 4;
                let a = self.pixmap.data()[src_off + 3];
                let alpha = a as f32 / 255.0;
                for c in 0..3 {
                    let v = out[c].clamp(0.0, 1.0) * alpha * 255.0;
                    region[o + c] = v.round().min(255.0) as u8;
                }
                region[o + 3] = a;
            }
        }
        let Some(size) = sk::IntSize::from_wh(twu as u32, thu as u32) else {
            return;
        };
        if let Some(pm) = sk::Pixmap::from_vec(region, size) {
            self.pixmap.draw_pixmap(
                sx,
                sy,
                pm.as_ref(),
                &sk::PixmapPaint::default(),
                sk::Transform::identity(),
                self.clip_mask.as_ref(),
            );
        }
    }

    /// Lit-glass panel: the frosted path plus fluence, panel-normal
    /// Fresnel, Beer-Lambert absorption, and an SDF-driven refraction
    /// offset (see [`blend_lit_glass_region`]). Region/blur/mask/clip
    /// handling mirrors [`Self::draw_glass_impl`] exactly so the two
    /// stay interchangeable at default optics.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_lit_glass_impl(
        &mut self,
        rect: Rect,
        blur_radius: f32,
        tint: Color,
        border_radius: [f32; 4],
        optics: &GlassOptics,
        fluence_grid: Option<&FluenceGrid>,
        glass_lights: &[GlassLight],
    ) {
        if optics.sanitized().physical {
            self.draw_physical_glass_impl(
                rect,
                tint,
                border_radius,
                optics,
                fluence_grid,
                glass_lights,
            );
            return;
        }
        let radius = (blur_radius.ceil() as u32).min(MAX_BLUR_RADIUS);
        let pad = radius as i32;
        let pw = self.pixmap.width() as i32;
        let ph = self.pixmap.height() as i32;
        let ix = rect.x.floor() as i32;
        let iy = rect.y.floor() as i32;
        let iw = rect.width.ceil() as i32;
        let ih = rect.height.ceil() as i32;
        let sx = (ix.saturating_sub(pad)).max(0);
        let sy = (iy.saturating_sub(pad)).max(0);
        let ex = (ix.saturating_add(iw).saturating_add(pad)).min(pw);
        let ey = (iy.saturating_add(ih).saturating_add(pad)).min(ph);
        let tw = ex - sx;
        let th = ey - sy;
        if tw <= 0 || th <= 0 {
            return;
        }
        let twu = tw as usize;
        let thu = th as usize;
        let mut region = vec![0u8; twu * thu * 4];
        {
            let main = self.pixmap.data();
            for row in 0..thu {
                let src_off = ((sy as i64 + row as i64) * pw as i64 + sx as i64) as usize * 4;
                let dst_off = row * twu * 4;
                region[dst_off..dst_off + twu * 4]
                    .copy_from_slice(&main[src_off..src_off + twu * 4]);
            }
        }
        if radius > 0 {
            region = self.cached_blur_region(&region, tw, th, blur_radius);
        }
        let fit = rect.width.min(rect.height) * 0.5;
        let radii = border_radius.map(|r| r.max(0.0).min(fit));
        let clamp01 = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let tint4 = (
            clamp01(tint.r),
            clamp01(tint.g),
            clamp01(tint.b),
            clamp01(tint.a),
        );
        let panel = Rect::new(rect.x, rect.y, rect.width, rect.height);
        blend_lit_glass_region(
            &mut region,
            twu,
            thu,
            (sx as f32, sy as f32),
            panel,
            radii,
            tint4,
            optics,
            fluence_grid,
        );
        let Some(size) = sk::IntSize::from_wh(twu as u32, thu as u32) else {
            return;
        };
        if let Some(pm) = sk::Pixmap::from_vec(region, size) {
            self.pixmap.draw_pixmap(
                sx,
                sy,
                pm.as_ref(),
                &sk::PixmapPaint::default(),
                sk::Transform::identity(),
                self.clip_mask.as_ref(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kawase_weights_conserve_energy() {
        let (cw, dw, aw) = KAWASE_WEIGHTS;
        let total = cw + 4.0 * dw + 4.0 * aw;
        assert!(
            (total - 1.0).abs() < 1e-6,
            "weights must sum to 1, got {total}"
        );
    }

    #[test]
    fn test_sd_rounded_rect_center_negative() {
        let r = Rect::new(10.0, 10.0, 100.0, 80.0);
        assert!(
            sd_rounded_rect(60.0, 50.0, r, 12.0) < 0.0,
            "center is inside"
        );
        assert!(
            sd_rounded_rect(5.0, 50.0, r, 12.0) > 0.0,
            "left of panel is outside"
        );
    }

    /// The mask must follow the real outline, not an inset box: without the
    /// `- radius` SDF term a rounded panel loses its outer `radius` ring.
    #[test]
    fn test_sd_rounded_rect_accounts_for_radius() {
        let r = Rect::new(20.0, 16.0, 56.0, 32.0);
        assert!(
            sd_rounded_rect(48.0, 16.0, r, 16.0).abs() < 1e-3,
            "top edge is d=0"
        );
        assert!(
            (sd_rounded_rect(48.0, 17.0, r, 16.0) + 1.0).abs() < 1e-3,
            "one pixel inside is d=-1"
        );
        assert!(
            (sd_rounded_rect(48.0, 32.0, r, 16.0) + 16.0).abs() < 1e-3,
            "centre is d=-half-height"
        );
        assert!(
            sd_rounded_rect(21.0, 17.0, r, 16.0) > 1.0,
            "outside the top-left arc stays outside"
        );
    }

    #[test]
    fn test_kawase_region_moves_pixels() {
        // A white pixel in a black field; after a single pass there must be
        // energy spreading into neighbours (not a flat copy).
        let mut data = vec![0u8; 5 * 5 * 4];
        data[2 * 5 * 4 + 2 * 4] = 255;
        data[2 * 5 * 4 + 2 * 4 + 1] = 255;
        data[2 * 5 * 4 + 2 * 4 + 2] = 255;
        data[2 * 5 * 4 + 2 * 4 + 3] = 255;
        let total_before: u64 = data.as_chunks::<4>().0.iter().map(|px| px[3] as u64).sum();
        let mut scratch = data.clone();
        kawase_pass(&data, &mut scratch, 5, 5, 1.0);
        let n = scratch[(3 * 5 + 3) * 4 + 3]; // neighbour down-right of center
        assert!(n > 0 && n < 255, "blur must spread energy, neighbour={n}");
        let total_after: u64 = scratch
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| px[3] as u64)
            .sum();
        // Kawase weights sum to 1.0, so total energy is conserved.
        let diff = total_before.abs_diff(total_after);
        assert!(
            diff <= 2,
            "energy must be conserved, before={total_before} after={total_after}"
        );
    }

    #[test]
    fn test_kawase_ping_pong_matches_core_schedule() {
        // Backdrop with a hard edge; after a 2-pass blur the energy must have
        // spread further than after a 1-pass blur (offsets grow per pass).
        let mut data = vec![0u8; 7 * 7 * 4];
        for e in data.as_chunks_mut::<4>().0.iter_mut().take(7) {
            e[3] = 255; // first column opaque
        }
        let mut scratch = data.clone();
        kawase_blur_region(&mut data, &mut scratch, 7, 7, &[1.0, 1.75]);
        let one_more = data[3 * 7 * 4 + 6 * 4 + 3];
        let mut data2 = vec![0u8; 7 * 7 * 4];
        for e in data2.as_chunks_mut::<4>().0.iter_mut().take(7) {
            e[3] = 255;
        }
        let mut scratch2 = data2.clone();
        kawase_blur_region(&mut data2, &mut scratch2, 7, 7, &[1.0]);
        assert!(
            one_more > data2[3 * 7 * 4 + 6 * 4 + 3],
            "extra pass must spread more"
        );
    }

    #[test]
    fn test_blend_glass_keeps_outside_transparent() {
        let mut data = vec![42u8; 8 * 8 * 4];
        let panel = Rect::new(1.0, 1.0, 6.0, 6.0);
        // Region origin coincides with screen origin here (no blur pad), so
        // region pixel (cx, cy) == screen (cx, cy); the panel spans x,y 1..7.
        blend_glass_region(
            &mut data,
            8,
            8,
            (0.0, 0.0),
            panel,
            [2.0; 4],
            (1.0, 1.0, 1.0, 1.0),
        );
        // Outside the panel: fully transparent.
        assert_eq!(data[3], 0, "outside-top-left must be transparent");
        // True panel centre (4,4) must be opaque.
        assert_eq!(
            data[(4 * 8 + 4) * 4 + 3],
            255,
            "panel centre must be opaque"
        );
        // A pixel straddling the top-left arc (distance 2.24 from the corner
        // centre at (3,3), radius 2) blends to partial coverage.
        let a = data[(2 * 8 + 1) * 4 + 3];
        assert!(
            a > 0 && a < 255,
            "rounded corner must be antialiased, got {a}"
        );
    }
}
