#[cfg(test)]
use bitras_textlayout::attrs_for;
use bitras_textlayout::{shape_run, text_layout_key, ShapeParams};
use std::hash::{Hash, Hasher};

use cosmic_text::{CacheKey, SubpixelBin, SwashContent};
use tiny_skia as sk;

use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{
    TextAlign, TextDirection, TextHinting, TextSpan, TextWrap, VerticalAlign,
};

use crate::SoftwareBackend;
use crate::{GlyphEntry, RawGlyph};

#[allow(dead_code)] // test-helper return type
pub(crate) type CachedTextLayout = bitras_textlayout::ShapedRun;

/// Premultiplied source-over blend of one row pair (F-247).
/// Fully opaque source runs take a memcpy fast path.
fn blend_row_source_over(dst: &mut [u8], src: &[u8]) {
    // The SSE2 routine below is `unsafe` and relies on this length
    // invariant; check it in the safe wrapper (one compare per row).
    assert_eq!(dst.len(), src.len());
    #[cfg(target_arch = "x86_64")]
    {
        if sse_text_enabled() {
            // SAFETY: SSE2 is part of the x86_64 baseline; the routine
            // reads/writes only within the equal-length slices and keeps
            // a scalar path for partial groups containing alpha 0.
            unsafe { blend_row_source_over_sse2(dst, src) };
            return;
        }
    }
    blend_row_source_over_scalar(dst, src);
}

/// Runtime kill-switch for the SSE2 text blend (measurement A/B and
/// emergency fallback); cached once per process.
fn sse_text_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("BITRAS_NO_SSE_TEXT").is_none())
}

/// Scalar reference for the text row blend (byte-exact F-247 formula).
fn blend_row_source_over_scalar(dst: &mut [u8], src: &[u8]) {
    debug_assert_eq!(dst.len(), src.len());
    let mut i = 0usize;
    while i < src.len() {
        let sa = src[i + 3] as u32;
        if sa == 255 {
            let start = i;
            while i < src.len() && src[i + 3] == 255 {
                i += 4;
            }
            dst[start..i].copy_from_slice(&src[start..i]);
        } else if sa == 0 {
            i += 4;
        } else {
            let inv = 255 - sa;
            for c in 0..4 {
                dst[i + c] =
                    (src[i + c] as u32 + (dst[i + c] as u32 * inv + 127) / 255).min(255) as u8;
            }
            i += 4;
        }
    }
}

/// SSE2 text row blend, byte-identical to `blend_row_source_over_scalar`.
/// Partial-alpha groups of 4 pixels use the exact text division by 255:
///
/// `q = (n + (n >> 8) + 1) >> 8` with `n = dst*inv + 127` equals
/// `(dst*inv + 127) / 255` for every reachable n (0..=65407, verified
/// exhaustively; the intermediate fits u16) -- unlike the gradient
/// lowp `(v+255)>>8`, which differs in 28.6% of (dst,sa) pairs.
/// `packus_epi16` applies the scalar `min(255, ..)` saturation.
/// Any 4-pixel group containing alpha 0 falls back per pixel, because
/// the bare formula would blend invalid non-premultiplied src>0 at
/// sa==0 whereas the scalar path skips the pixel.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn blend_row_source_over_sse2(dst: &mut [u8], src: &[u8]) {
    use std::arch::x86_64::*;
    debug_assert_eq!(dst.len(), src.len());
    let pixels = dst.len() / 4;
    let c255 = _mm_set1_epi16(255);
    let c127 = _mm_set1_epi16(127);
    let cone = _mm_set1_epi16(1);
    let zero = _mm_setzero_si128();
    let mut p = 0usize;
    while p < pixels {
        let sa = src[p * 4 + 3];
        if sa == 255 {
            let start = p;
            while p < pixels && src[p * 4 + 3] == 255 {
                p += 1;
            }
            dst[start * 4..p * 4].copy_from_slice(&src[start * 4..p * 4]);
            continue;
        }
        if sa == 0 {
            p += 1;
            continue;
        }
        if p + 4 <= pixels
            && src[(p + 1) * 4 + 3] != 0
            && src[(p + 2) * 4 + 3] != 0
            && src[(p + 3) * 4 + 3] != 0
        {
            let s = _mm_loadu_si128(src.as_ptr().add(p * 4) as *const __m128i);
            let d = _mm_loadu_si128(dst.as_ptr().add(p * 4) as *const __m128i);
            let s_lo = _mm_unpacklo_epi8(s, zero);
            let s_hi = _mm_unpackhi_epi8(s, zero);
            let d_lo = _mm_unpacklo_epi8(d, zero);
            let d_hi = _mm_unpackhi_epi8(d, zero);
            // Broadcast alpha of pixels 0/1 (and 2/3) across channels.
            let a_lo = _mm_shufflehi_epi16::<0xFF>(_mm_shufflelo_epi16::<0xFF>(s_lo));
            let a_hi = _mm_shufflehi_epi16::<0xFF>(_mm_shufflelo_epi16::<0xFF>(s_hi));
            let inv_lo = _mm_sub_epi16(c255, a_lo);
            let inv_hi = _mm_sub_epi16(c255, a_hi);
            // Exact div255: n = dst*inv + 127; q = (n + (n>>8) + 1) >> 8.
            let n_lo = _mm_add_epi16(_mm_mullo_epi16(d_lo, inv_lo), c127);
            let n_hi = _mm_add_epi16(_mm_mullo_epi16(d_hi, inv_hi), c127);
            let q_lo = _mm_srli_epi16(
                _mm_add_epi16(_mm_add_epi16(n_lo, _mm_srli_epi16(n_lo, 8)), cone),
                8,
            );
            let q_hi = _mm_srli_epi16(
                _mm_add_epi16(_mm_add_epi16(n_hi, _mm_srli_epi16(n_hi, 8)), cone),
                8,
            );
            let r_lo = _mm_add_epi16(s_lo, q_lo);
            let r_hi = _mm_add_epi16(s_hi, q_hi);
            // packus saturates >255 to 255 == scalar min(255, ..).
            let packed = _mm_packus_epi16(r_lo, r_hi);
            _mm_storeu_si128(dst.as_mut_ptr().add(p * 4) as *mut __m128i, packed);
            p += 4;
            continue;
        }
        // Scalar single pixel (tail, or group containing alpha 0).
        let i = p * 4;
        let inv = 255 - sa as u32;
        for c in 0..4 {
            dst[i + c] = (src[i + c] as u32 + (dst[i + c] as u32 * inv + 127) / 255).min(255) as u8;
        }
        p += 1;
    }
}

/// Same, with a per-pixel coverage mask (0..=255) folded into the
/// source alpha before blending. Mirrors tiny-skia's highp pipeline
/// exactly (the pattern gather stage forces highp): source bytes are
/// normalized by 1/255, scaled by `mask / 255`, composited as
/// `dst * (1 - sa) + src`, then clamped and rounded back to u8. This
/// keeps masked glyph blits byte-identical to `draw_pixmap`.
fn blend_row_source_over_masked(dst: &mut [u8], src: &[u8], mask: &[u8]) {
    debug_assert_eq!(dst.len(), src.len());
    debug_assert_eq!(mask.len(), src.len() / 4);
    const F: f32 = 1.0 / 255.0;
    for (i, &m) in mask.iter().enumerate() {
        if m == 0 {
            continue;
        }
        let idx = i * 4;
        let mf = m as f32 / 255.0;
        let sr = src[idx] as f32 * F * mf;
        let sg = src[idx + 1] as f32 * F * mf;
        let sb = src[idx + 2] as f32 * F * mf;
        let sa = src[idx + 3] as f32 * F * mf;
        let inv = 1.0 - sa;
        let out = [
            (dst[idx] as f32 * F * inv + sr).clamp(0.0, 1.0) * 255.0,
            (dst[idx + 1] as f32 * F * inv + sg).clamp(0.0, 1.0) * 255.0,
            (dst[idx + 2] as f32 * F * inv + sb).clamp(0.0, 1.0) * 255.0,
            (dst[idx + 3] as f32 * F * inv + sa).clamp(0.0, 1.0) * 255.0,
        ];
        for c in 0..4 {
            dst[idx + c] = out[c].round() as u8;
        }
    }
}

fn tint_raw(data: &[u8], pixel_count: usize, fr: u8, fg: u8, fb: u8, fa: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixel_count * 4);
    for &alpha in data {
        let a = alpha as u32;
        out.push((fr as u32 * a / 255) as u8);
        out.push((fg as u32 * a / 255) as u8);
        out.push((fb as u32 * a / 255) as u8);
        out.push((fa as u32 * a / 255) as u8);
    }
    out
}

fn tint_from_data(
    data: &[u8],
    w: u32,
    h: u32,
    content: SwashContent,
    rgba: (u8, u8, u8, u8),
) -> Vec<u8> {
    let (fr, fg, fb, fa) = rgba;
    match content {
        SwashContent::Mask => tint_raw(data, (w * h) as usize, fr, fg, fb, fa),
        SwashContent::Color => data.to_vec(),
        SwashContent::SubpixelMask => {
            let pixel_count = (w * h) as usize;
            let mut rgba_out = Vec::with_capacity(pixel_count * 4);
            for chunk in data.chunks(4) {
                if chunk.len() == 4 {
                    let a = chunk[3] as u32;
                    rgba_out.push((fr as u32 * a / 255) as u8);
                    rgba_out.push((fg as u32 * a / 255) as u8);
                    rgba_out.push((fb as u32 * a / 255) as u8);
                    rgba_out.push(a as u8);
                }
            }
            rgba_out
        }
    }
}

impl SoftwareBackend {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_text_run_impl(
        &mut self,
        text: &str,
        rect: Rect,
        font_desc: &FontDescriptor,
        font_size: f32,
        color: Color,
        horizontal_align: TextAlign,
        vertical_align: VerticalAlign,
        direction: TextDirection,
        line_height: Option<f32>,
        wrapping: TextWrap,
        letter_spacing: f32,
        ellipsize: bitras_core::scene::EllipsizeMode,
        spans: &[TextSpan],
        fill_gradient: Option<&bitras_core::color::Gradient>,
        sdf: bool,
        hinting: TextHinting,
        pattern_fill: Option<bitras_core::command::PatternTextFill>,
        text_path: Option<(&bitras_core::geometry::Path2D, f32, bool)>,
    ) {
        let (fr, fg, fb, fa) = color.to_rgba8();
        // D5: a non-identity node matrix disables the position-keyed L2
        // blit cache (the same glyph at the same local position maps to
        // different pixels under a different matrix).
        let active = self
            .transform_stack
            .last()
            .map(|m| sk::Transform::from_row(m[0], m[1], m[4], m[5], m[12], m[13]));

        let t_shape = self.profile_now();

        self.layout_cache
            .invalidate_stale_generation(bitras_fonts::version());

        let layout_key = text_layout_key(
            text,
            font_desc,
            font_size,
            color,
            horizontal_align,
            direction,
            rect,
            line_height,
            wrapping,
            letter_spacing,
            ellipsize,
            spans,
            hinting,
        );
        let (layout_glyphs, max_advance, line_count, highlights, decorations) =
            if let Some(cached) = self.layout_cache.get_touch(&layout_key) {
                self.frame_timing.layout_cache_hits += 1;
                (
                    cached.glyphs,
                    cached.max_advance,
                    cached.line_count,
                    cached.highlights,
                    cached.decorations,
                )
            } else {
                self.frame_timing.layout_cache_misses += 1;
                self.shape_calls += 1;
                let line_px = line_height
                    .filter(|h| h.is_finite() && *h > 0.0)
                    .unwrap_or(font_size * 1.2);
                let mut shared = crate::shared_font_system()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let shaped = shape_run(
                    &mut self.buffer,
                    &mut shared,
                    &ShapeParams {
                        text,
                        rect,
                        font_desc,
                        font_size,
                        line_px,
                        color,
                        h_align: horizontal_align,
                        direction,
                        wrapping,
                        letter_spacing,
                        ellipsize,
                        spans,
                        hinting,
                    },
                );
                drop(shared);
                let layout_entry = shaped.clone();
                let (glyphs, max_advance, line_count, highlights, decorations) = (
                    shaped.glyphs,
                    shaped.max_advance,
                    shaped.line_count,
                    shaped.highlights,
                    shaped.decorations,
                );
                self.cache_evictions += self.layout_cache.insert(&layout_key, layout_entry);
                (glyphs, max_advance, line_count, highlights, decorations)
            };

        self.text_shape_ns += Self::profile_ns(t_shape);
        let line_px = line_height
            .filter(|h| h.is_finite() && *h > 0.0)
            .unwrap_or(font_size * 1.2);
        let total_text_height = line_count as f32 * line_px;

        let x_offset = if wrapping != TextWrap::None
            || horizontal_align == TextAlign::Justified
            || ellipsize != bitras_core::scene::EllipsizeMode::Off
        {
            0.0
        } else {
            match horizontal_align {
                TextAlign::Left => 0.0,
                TextAlign::Center => (rect.width - max_advance) * 0.5,
                TextAlign::Right => rect.width - max_advance,
                // Full-width by construction (cosmic stretched the line).
                TextAlign::Justified => 0.0,
            }
        };

        // VerticalAlign::Center used to center the 1.2em line box, which
        // reserves the font's full ascender+descender (~1.13em) while the
        // actual letterforms (digits, Arabic-Indic numerals, shallow symbols)
        // cover far less -- so every shallow glyph rode above the geometric
        // center (measured -3.0px for '1'@28 in a 40px rect). Vertical
        // centering is now done against the *rasterized ink* below.
        let y_offset = match vertical_align {
            VerticalAlign::Top => 0.0,
            VerticalAlign::Center => 0.0,
            VerticalAlign::Baseline => 0.0,
            VerticalAlign::Bottom => {
                // A zero-height rect is an anchor (canvas text): the
                // block's bottom edge lands on `rect.y`.
                if rect.height == 0.0 {
                    -total_text_height
                } else {
                    (rect.height - total_text_height).max(0.0)
                }
            }
        };
        // F-030: Baseline anchoring -- rect.y is the first line's baseline,
        // so drop the first line's ascent offset (its line_y) from every
        // glyph/highlight/decoration Y.
        let baseline_shift = if matches!(vertical_align, VerticalAlign::Baseline) {
            layout_glyphs.first().map(|g| g.0).unwrap_or(0.0)
        } else {
            0.0
        };

        // Measure the ink extents of every shaped glyph. The L1 shape cache
        // serves warm glyphs for free; zero-cost resize is not possible here
        // because the whole block must move by one uniform shift.
        let mut ink_min = f32::INFINITY;
        let mut ink_max = f32::NEG_INFINITY;
        let mut has_ink = false;
        for &(line_y, ref glyph) in &layout_glyphs {
            let abs_x = rect.x + glyph.x + x_offset;
            let base_y = rect.y + line_y + glyph.y + y_offset - baseline_shift;
            let l1_key = Self::glyph_shape_key(glyph, abs_x, base_y);
            if let Some((_w, h, _left, top, _)) =
                self.resolve_glyph_shape(glyph, l1_key, abs_x, base_y)
            {
                let y0 = base_y + top as f32;
                let y1 = y0 + h as f32;
                if y1 > y0 {
                    ink_min = ink_min.min(y0);
                    ink_max = ink_max.max(y1);
                    has_ink = true;
                }
            }
        }

        let ink_shift = match (vertical_align, has_ink) {
            (VerticalAlign::Center, true) => rect.y + rect.height * 0.5 - (ink_min + ink_max) * 0.5,
            _ => 0.0,
        };

        // F-009: map highlight/decoration rects through the active matrix
        // (AABB, same model as the batcher's transformed rects).
        let map_rect = |r: Rect| -> Rect {
            let Some(m) = active else {
                return r;
            };
            let corners = [
                (r.x, r.y),
                (r.x + r.width, r.y),
                (r.x + r.width, r.y + r.height),
                (r.x, r.y + r.height),
            ];
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for (x, y) in corners {
                let px = m.sx * x + m.kx * y + m.tx;
                let py = m.ky * x + m.sy * y + m.ty;
                min_x = min_x.min(px);
                min_y = min_y.min(py);
                max_x = max_x.max(px);
                max_y = max_y.max(py);
            }
            Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
        };

        // F-009: highlight backgrounds behind the glyph ink.
        // (Suppressed on paths: F-131 decorations have no path coords.)
        // F-223: total path length for side="right" runs (once per run).
        let text_path_len = match text_path {
            Some((p, _, true)) => bitras_core::tessellate::path_length(p),
            _ => 0.0,
        };
        for h in highlights.iter().filter(|_| text_path.is_none()) {
            let r = map_rect(Rect::new(
                rect.x + h.x + x_offset,
                rect.y + h.line_top + y_offset + ink_shift - baseline_shift,
                h.w,
                h.line_height,
            ));
            self.fill_rect_impl(r, h.color, [0.0; 4]);
        }

        for &(line_y, ref glyph) in &layout_glyphs {
            self.glyph_count += 1;

            // F-131: on-path placement -- pen at arc
            // `start_offset + glyph.x`, rotated to the tangent
            // (composition: active o rotate-about-pen; the L2
            // position cache bypasses itself via `active`).
            let (abs_x, abs_y, active) = if let Some((path, start_offset, right_side)) = text_path {
                // F-223 (eval D-18): side="right" measures back from
                // the path end along the reversed tangent.
                let dist = if right_side {
                    text_path_len - start_offset - glyph.x
                } else {
                    start_offset + glyph.x
                };
                let Some(((px, py), (mut tx, mut ty))) =
                    bitras_core::tessellate::path_point_at(path, dist)
                else {
                    continue;
                };
                if right_side {
                    tx = -tx;
                    ty = -ty;
                }
                let rot = sk::Transform::from_rotate_at(ty.atan2(tx).to_degrees(), px, py);
                let glyph_active = Some(match active {
                    Some(a) => a.pre_concat(rot),
                    None => rot,
                });
                (px, py, glyph_active)
            } else {
                (
                    rect.x + glyph.x + x_offset,
                    rect.y + line_y + glyph.y + y_offset + ink_shift - baseline_shift,
                    active,
                )
            };

            // F-009: per-span color override (cosmic `color_opt`); falls
            // back to the run color when the span has none.
            let (fr, fg, fb, fa) = glyph
                .color_opt
                .map_or((fr, fg, fb, fa), |c| (c.r(), c.g(), c.b(), c.a()));

            // L2 key: position + color dependent (G9). The cached bitmap is
            // pre-tinted, so the color must be part of the key for the cache
            // to survive across frames (old all-color-less keys masked this
            // via clear-on-begin_frame). Keyed on the *final* shifted position
            // so warm frames hit without re-measuring anything.
            //
            // R-004 (resolved, no key change): shaping/align/wrap need no
            // separate key slots -- align/wrap/ink-shift flow into abs_x/abs_y
            // before hashing, and shaping outputs surface as (font_id,
            // glyph_id, font_size); the backend runs one deterministic shaping
            // configuration, so equal keys imply equal masks. Any future
            // second shaping path must extend this key.
            let l2_key = {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                glyph.font_id.hash(&mut hasher);
                glyph.glyph_id.hash(&mut hasher);
                glyph.font_size.to_bits().hash(&mut hasher);
                // D8: the pre-tinted mask differs by weight; without it a
                // weight change at the same position served a stale mask.
                glyph.font_weight.hash(&mut hasher);
                abs_x.to_bits().hash(&mut hasher);
                abs_y.to_bits().hash(&mut hasher);
                (fr as u32).hash(&mut hasher);
                (fg as u32).hash(&mut hasher);
                (fb as u32).hash(&mut hasher);
                (fa as u32).hash(&mut hasher);
                hasher.finish()
            };

            // L2 check: same glyph at same position -> fast path. Skipped
            // under an active matrix (see `active` above) and for
            // gradient fills (F-073: the tint depends on the glyph's
            // gradient sample, which the position key cannot express
            // without the bearing -- resolved below).
            if active.is_none() && (fill_gradient.is_none() && pattern_fill.is_none()) && !sdf {
                if let Some(entry) = self.glyph_cache.get(&l2_key).cloned() {
                    self.glyph_cache_seq += 1;
                    let seq = self.glyph_cache_seq;
                    self.glyph_cache_last_used.insert(l2_key, seq);
                    let t_blit = self.profile_now();
                    self.blit_glyph_entry(&entry, None);
                    self.blit_ns += Self::profile_ns(t_blit);
                    self.blit_calls += 1;
                    self.cache_hits += 1;
                    continue;
                }
            }

            // L1 key: position-independent + weight-sensitive (G33). The raw
            // Swash shape differs by weight (same font face can rasterise
            // differently per weight), so weight must participate in the key
            // or bold text would be served thin cache entries and vice versa.
            // D8: Swash also bins the fractional position; the key carries the
            // same 4-phase sub-pixel bin as `CacheKey`.
            let l1_key = Self::glyph_shape_key(glyph, abs_x, abs_y);

            self.unique_cache_keys += 1;

            let Some((gw, gh, gx, gy, content)) =
                self.resolve_glyph_shape(glyph, l1_key, abs_x, abs_y)
            else {
                continue;
            };
            // Fresh short-lived borrow: the mask bytes tinted here are consumed
            // before any further `self` mutation (blit/cache), so this is not
            // the classic return-a-reference-from-`&mut self` trap.
            let Some((_, _, _, _, _, mask)) = self.shape_cache.get(l1_key) else {
                continue;
            };
            // F-073: gradient tint sampled at the glyph center
            // (rect-local), overriding span/run colors.
            let (fr, fg, fb, fa) = if let Some(pat) = pattern_fill {
                // F-103: pattern tint at glyph center (rect-local);
                // overrides gradient/solid when set.
                {
                    let (lx, ly) = bitras_core::image_store::pattern_point(
                        pat.transform,
                        abs_x + gx as f32 + gw as f32 * 0.5 - rect.x,
                        abs_y + gy as f32 + gh as f32 * 0.5 - rect.y,
                    );
                    bitras_core::image_store::sample_pattern(
                        pat.handle.0,
                        pat.repeat,
                        pat.tile_scale,
                        lx,
                        ly,
                    )
                }
                .map_or((fr, fg, fb, fa), |c| {
                    let (r, g, b, a) = c.to_rgba8();
                    // sample_pattern returns straight-alpha colors; this
                    // row-tint/blend path expects premultiplied source rows.
                    let pm = |v: u8| ((v as u32 * a as u32 + 127) / 255) as u8;
                    (pm(r), pm(g), pm(b), a)
                })
            } else if let Some(g) = fill_gradient {
                bitras_core::gradient::sample(
                    g,
                    abs_x + gx as f32 + gw as f32 * 0.5 - rect.x,
                    abs_y + gy as f32 + gh as f32 * 0.5 - rect.y,
                )
                .to_rgba8()
            } else {
                (fr, fg, fb, fa)
            };
            // F-084: SDF coverage from the padded mask's signed
            // distance field (Mask content only; color/subpixel
            // glyphs keep their normal tint path).
            let (entry_w, entry_h, entry_x, entry_y, tinted) =
                if sdf && matches!(content, SwashContent::Mask) {
                    let pad = bitras_core::sdf::SDF_PADDING;
                    let (padded, pw, ph) = bitras_core::sdf::pad_mask(mask, gw, gh, pad);
                    let dist = bitras_core::sdf::signed_distance(&padded, pw, ph);
                    let mut rgba = vec![0u8; (pw * ph) as usize * 4];
                    for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let cov = bitras_core::sdf::coverage_from_distance(dist[i]);
                        px[0] = fr;
                        px[1] = fg;
                        px[2] = fb;
                        px[3] = (cov * fa as f32).round().clamp(0.0, 255.0) as u8;
                    }
                    (
                        pw,
                        ph,
                        abs_x + gx as f32 - pad as f32,
                        abs_y + gy as f32 - pad as f32,
                        rgba,
                    )
                } else {
                    (
                        gw,
                        gh,
                        abs_x + gx as f32,
                        abs_y + gy as f32,
                        tint_from_data(mask, gw, gh, content, (fr, fg, fb, fa)),
                    )
                };

            let entry = GlyphEntry {
                x: entry_x,
                y: entry_y,
                w: entry_w as f32,
                h: entry_h as f32,
                data: tinted,
            };

            let t_blit = self.profile_now();
            self.blit_glyph_entry(&entry, active);
            self.blit_ns += Self::profile_ns(t_blit);
            self.blit_calls += 1;
            // G9: survives across frames under a byte budget; flush-on-overflow
            // only costs a future re-tint, never correctness. Position-keyed
            // entries are only valid without an active matrix. Gradient/SDF
            // tints are excluded (their color/coverage is not in the key --
            // inserting them under the span-color key poisoned later runs).
            if active.is_none() && (fill_gradient.is_none() && pattern_fill.is_none()) && !sdf {
                self.insert_glyph_cache(l2_key, entry);
            }
        }

        // F-009: underline/strikethrough on top of the glyph ink, using
        // cosmic-text's font-derived decoration metrics.
        for d in decorations.iter().filter(|_| text_path.is_none()) {
            let r = map_rect(Rect::new(
                rect.x + d.x0 + x_offset,
                rect.y + d.baseline + y_offset + ink_shift - baseline_shift - d.offset,
                (d.x1 - d.x0).max(0.0),
                d.thickness,
            ));
            self.fill_rect_impl(r, d.color, [0.0; 4]);
        }
    }

    /// L1 shape-cache key: weight- and sub-pixel-phase-sensitive.
    ///
    /// Swash rasterizes at a 4-bin fractional offset derived from the
    /// absolute position (`SubpixelBin`), so the phase must participate in
    /// the key even though integer translations do not (D8). Weight is part
    /// of the key because the same face rasterises differently per weight.
    fn glyph_shape_key(glyph: &cosmic_text::LayoutGlyph, pos_x: f32, pos_y: f32) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        glyph.font_id.hash(&mut hasher);
        glyph.glyph_id.hash(&mut hasher);
        glyph.font_size.to_bits().hash(&mut hasher);
        glyph.font_weight.hash(&mut hasher);
        glyph.cache_key_flags.bits().hash(&mut hasher);
        glyph.variations.hash(&mut hasher);
        SubpixelBin::new(pos_x).1.hash(&mut hasher);
        SubpixelBin::new(pos_y).1.hash(&mut hasher);
        hasher.finish()
    }

    /// Resolve (rasterize on first use) the raw Swash shape of a glyph, keeping
    /// it in the L1 shape cache. Returns `(w, h, left, top, content)`; the
    /// `left`/`top` bearings mirror the old `placement.left`/`-placement.top`,
    /// and `content` lets the caller tint Mask/Color/SubpixelMask correctly.
    fn resolve_glyph_shape(
        &mut self,
        glyph: &cosmic_text::LayoutGlyph,
        l1_key: u64,
        pos_x: f32,
        pos_y: f32,
    ) -> Option<(u32, u32, i32, i32, cosmic_text::SwashContent)> {
        if let Some((w, h, left, top, content, _)) = self.shape_cache.get(l1_key) {
            self.l1_hits += 1;
            return Some((w, h, left, top, content));
        }

        self.l1_misses += 1;
        self.swash_calls += 1;
        let t_swash = self.profile_now();
        let ck = CacheKey::new(
            glyph.font_id,
            glyph.glyph_id,
            glyph.font_size,
            (pos_x, pos_y),
            glyph.font_weight,
            glyph.cache_key_flags,
        );
        // CacheKey encodes sub-pixel position internally for accurate
        // rasterization. The adj_x/adj_y returns are legacy truncations;
        // we use placement.left/top (bearing) for positioning instead.
        let (mut key, _subpixel_adj_x, _subpixel_adj_y) = ck;
        key.variations = glyph.variations;

        let img = {
            let mut shared = crate::shared_font_system()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            bitras_fonts::glyph_image(&mut self.swash, &mut shared, key)
        };
        let Some(img) = img else {
            self.swash_ns += Self::profile_ns(t_swash);
            self.cache_misses += 1;
            self.glyph_misses += 1;
            return None;
        };

        self.swash_ns += Self::profile_ns(t_swash);
        if img.placement.width == 0 || img.placement.height == 0 {
            self.cache_misses += 1;
            self.glyph_misses += 1;
            return None;
        }

        let (gw, gh) = (img.placement.width, img.placement.height);
        let gx = img.placement.left;
        let gy = -img.placement.top;
        let content = img.content;

        // Keep the swash content kind: treating a Color/SubpixelMask glyph as
        // an alpha mask silently corrupted emoji/subpixel text (the old path
        // only got this right on the very first use of each glyph).
        self.shape_cache.insert(
            l1_key,
            RawGlyph {
                w: gw,
                h: gh,
                left: gx,
                top: gy,
                content,
                data: img.data,
            },
        );
        Some((gw, gh, gx, gy, content))
    }

    /// F-247: direct row-span premultiplied source-over blend of a
    /// cached glyph entry at integer position `(x, y)`, honoring the
    /// surface bounds and the active clip mask. Source bytes are
    /// premultiplied (the glyph cache contract), matching
    /// `draw_pixmap` with the default (SourceOver, Linear) paint.
    /// Fully opaque source runs take a memcpy fast path.
    fn blit_glyph_rows(&mut self, entry: &GlyphEntry, x: i32, y: i32) {
        let (sw, sh) = (self.pixmap.width() as i32, self.pixmap.height() as i32);
        let gw = entry.w as i32;
        let gh = entry.h as i32;
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + gw).min(sw);
        let y1 = (y + gh).min(sh);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let src_stride = gw as usize * 4;
        let dst_stride = sw as usize * 4;
        let glyph_inside_damage =
            self.rect_inside_damage(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
        let data = self.pixmap.data_mut();
        // Inside a pure-damage interior the mask is opaque, so the
        // direct (unmasked) blend is pixel-identical and cheaper.
        let mask_data: Option<&[u8]> = if glyph_inside_damage {
            None
        } else {
            self.clip_mask.as_ref().map(|m| m.data())
        };
        for row in y0..y1 {
            let src_row = (row - y) as usize;
            let sx0 = (x0 - x) as usize;
            let sx1 = (x1 - x) as usize;
            let s_off = src_row * src_stride + sx0 * 4;
            let d_off = row as usize * dst_stride + x0 as usize * 4;
            let row_w = sx1 - sx0;
            let src = &entry.data[s_off..s_off + row_w * 4];
            let dst = &mut data[d_off..d_off + row_w * 4];
            match mask_data {
                None => blend_row_source_over(dst, src),
                Some(mask) => {
                    let m_off = row as usize * sw as usize + x0 as usize;
                    let mrow = &mask[m_off..m_off + row_w];
                    blend_row_source_over_masked(dst, src, mrow);
                }
            }
        }
    }

    pub(crate) fn blit_glyph_entry(
        &mut self,
        entry: &GlyphEntry,
        transform: Option<sk::Transform>,
    ) {
        let w = entry.w as u32;
        let h = entry.h as u32;
        if w == 0 || h == 0 {
            return;
        }

        // Honour the active clip mask (layer clips and SetClipPath
        // masks). Without it, text ignores every clip and glyphs spill
        // outside their container.
        // D5: transform the glyph about its own local origin; without a
        // matrix this is the legacy integer-position blit.
        let (x, y, transform) = match transform {
            // F-238 (eval D-29): a pure integer translation (band /
            // sized-layer offsets) must take the integer blit path
            // exactly like the direct render -- routing it through
            // the transform resampler shifts/blurs glyph edges by
            // the fractional entry offset. Floor commutes with the
            // integer shift, so this is pixel-identical.
            Some(t)
                if t.sx == 1.0
                    && t.sy == 1.0
                    && t.kx == 0.0
                    && t.ky == 0.0
                    && t.tx.fract() == 0.0
                    && t.ty.fract() == 0.0 =>
            {
                (
                    (entry.x + t.tx).floor() as i32,
                    (entry.y + t.ty).floor() as i32,
                    sk::Transform::identity(),
                )
            }
            Some(t) => (0, 0, t.pre_translate(entry.x, entry.y)),
            // F-112: floor (not trunc-toward-zero) so negative
            // positions (banded execution) place identically.
            None => (
                entry.x.floor() as i32,
                entry.y.floor() as i32,
                sk::Transform::identity(),
            ),
        };
        // F-247: the identity-position path blends rows directly
        // from the cached entry bytes (premultiplied source-over,
        // clip mask honored) instead of copying into a scratch
        // pixmap and running draw_pixmap's per-pixel shader
        // pipeline for every glyph. The transformed path above
        // keeps the resampling draw_pixmap.
        if transform.is_identity() {
            self.blit_glyph_rows(entry, x, y);
            return;
        }
        // Transformed path: lazily (re)size the scratch pixmap.
        let needs_realloc = match &self.scratch_pixmap {
            None => true,
            Some(p) => p.width() != w || p.height() != h,
        };
        if needs_realloc {
            let Some(size) = sk::IntSize::from_wh(w, h) else {
                return;
            };
            self.scratch_pixmap = sk::Pixmap::new(size.width(), size.height());
        }
        if let Some(ref mut glyph_pixmap) = self.scratch_pixmap {
            let dst = glyph_pixmap.data_mut();
            dst.copy_from_slice(&entry.data);
            self.pixmap.draw_pixmap(
                x,
                y,
                glyph_pixmap.as_ref(),
                &sk::PixmapPaint::default(),
                transform,
                self.clip_mask.as_ref(),
            );
        }
    }
}

#[cfg(test)]
mod stretch_tests {
    use super::*;

    /// D21: the width class must reach cosmic-text's face matcher, and an
    /// invalid class must degrade to normal instead of breaking the run.
    #[test]
    fn test_d21_attrs_carry_condensed_and_expanded_stretch() {
        let normal = FontDescriptor::new("sans-serif", 400, 0);
        let condensed = normal.clone().with_stretch(3);
        let expanded = normal.clone().with_stretch(7);
        assert_eq!(
            attrs_for(&condensed, 0.0, TextHinting::Default).stretch,
            cosmic_text::Stretch::Condensed
        );
        assert_eq!(
            attrs_for(&expanded, 0.0, TextHinting::Default).stretch,
            cosmic_text::Stretch::Expanded
        );
        assert_eq!(
            attrs_for(&normal, 0.0, TextHinting::Default).stretch,
            cosmic_text::Stretch::Normal
        );
        let bogus = normal.with_stretch(42);
        assert_eq!(
            attrs_for(&bogus, 0.0, TextHinting::Default).stretch,
            cosmic_text::Stretch::Normal
        );
    }
}

#[cfg(test)]
mod glyph_blit_tests {
    use super::*;

    /// F-247: the direct row-span blitters must stay byte-identical to
    /// tiny-skia's `draw_pixmap` (the path they replace). Locks both the
    /// unmasked premultiplied source-over integer formula and the masked
    /// highp float formula against the real engine on varied inputs.
    #[test]
    fn test_f247_row_blend_matches_tiny_skia() {
        let (w, h) = (16u32, 4u32);
        // Premultiplied source patch: opaque white glyph interior,
        // partial AA edges, arbitrary premultiplied colours and zeros.
        let mut src = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let a = ((x * 17 + y * 53 + 7) % 256) as u8;
                let (r, g, b) = match (x + y) % 3 {
                    0 => (a, a, a), // white glyph AA (premultiplied)
                    1 => ((a as u32 * 200 / 255) as u8, (a as u32 * 80 / 255) as u8, a),
                    _ => (a, (a / 2).max(1), 0),
                };
                src[i..i + 4].copy_from_slice(&[r, g, b, a]);
            }
        }
        // Gradient-ish destination so d != s everywhere.
        let mut base = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                base[i..i + 4].copy_from_slice(&[
                    (x * 13 + 5) as u8,
                    (y * 40 + 20) as u8,
                    (x * y + 90) as u8,
                    255,
                ]);
            }
        }
        // Mask with zeros, full coverage, and partial AA coverage.
        let mut mask = vec![0u8; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                mask[(y * w + x) as usize] = match x {
                    0 => 0,
                    1 => 255,
                    _ => ((x * 31 + y * 17) % 254 + 1) as u8,
                };
            }
        }

        let size = sk::IntSize::from_wh(w, h).unwrap();
        let glyph = sk::Pixmap::from_vec(src.clone(), size).unwrap();
        let mask_obj = {
            let mut m = sk::Mask::new(w, h).unwrap();
            m.data_mut().copy_from_slice(&mask);
            m
        };

        for use_mask in [false, true] {
            let mut reference = sk::Pixmap::from_vec(base.clone(), size).unwrap();
            reference.draw_pixmap(
                0,
                0,
                glyph.as_ref(),
                &sk::PixmapPaint::default(),
                sk::Transform::identity(),
                use_mask.then_some(&mask_obj),
            );
            let mut ours = base.clone();
            for row in 0..h as usize {
                let r = row * w as usize * 4;
                let m_row = row * w as usize;
                let dst_row = &mut ours[r..r + w as usize * 4];
                let src_row = &src[r..r + w as usize * 4];
                if use_mask {
                    blend_row_source_over_masked(
                        dst_row,
                        src_row,
                        &mask[m_row..m_row + w as usize],
                    );
                } else {
                    blend_row_source_over(dst_row, src_row);
                }
            }
            assert_eq!(
                ours,
                reference.data(),
                "row blit diverges from tiny-skia draw_pixmap (mask={use_mask})"
            );
        }
    }

    /// S4 gate: the dispatched row blend (SSE2 on x86_64) must match the
    /// scalar reference for every (dst, sa) pair. Each row holds 4 pixels
    /// so the SIMD grouping, the alpha-0 fallback and the memcpy path
    /// all engage. src values deliberately exceed sa (invalid
    /// premultiplied) to lock the sa==0 skip semantics.
    #[test]
    fn test_s4_row_blend_exhaustive_matches_scalar() {
        for sa in 0u32..=255 {
            for dst_v in 0u32..=255 {
                for src_sel in 0u32..4 {
                    let src_c = match src_sel {
                        0 => 0,
                        1 => sa / 2,
                        2 => sa,
                        _ => 255,
                    } as u8;
                    let mut src = vec![0u8; 16];
                    let mut fast = vec![0u8; 16];
                    let mut reference = vec![0u8; 16];
                    for px in 0..4 {
                        let i = px * 4;
                        // Vary channels slightly so packing order is exercised.
                        src[i] = src_c;
                        src[i + 1] = src_c.rotate_left(1) | (px as u8);
                        src[i + 2] = 255 - src_c.rotate_left(2);
                        src[i + 3] = sa as u8;
                        let d = (dst_v + px as u32 * 37) % 256;
                        fast[i..i + 4].copy_from_slice(&[d as u8, d as u8, d as u8, d as u8]);
                    }
                    reference.copy_from_slice(&fast);
                    blend_row_source_over_scalar(&mut reference, &src);
                    blend_row_source_over(&mut fast, &src);
                    assert_eq!(
                        fast, reference,
                        "S4 mismatch sa={sa} dst={dst_v} src_sel={src_sel} src={src:?}"
                    );
                }
            }
        }
    }

    /// Mixed-alpha rows (including 0/255 neighbours) and short tails:
    /// deterministic pseudo-random rows compared against scalar.
    #[test]
    fn test_s4_row_blend_mixed_matches_scalar() {
        let mut state = 0x2545_f491u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        for _ in 0..2000 {
            let pixels = (next() % 33) as usize;
            let len = pixels * 4;
            let mut src = vec![0u8; len];
            let mut fast = vec![0u8; len];
            for i in 0..len {
                src[i] = (next() & 0xFF) as u8;
                fast[i] = (next() & 0xFF) as u8;
            }
            // Force alpha patterns across groups.
            for px in 0..pixels {
                if px % 5 == 0 {
                    src[px * 4 + 3] = 0;
                } else if px % 5 == 1 {
                    src[px * 4 + 3] = 255;
                }
            }
            let mut reference = fast.clone();
            blend_row_source_over_scalar(&mut reference, &src);
            blend_row_source_over(&mut fast, &src);
            assert_eq!(fast, reference, "mixed S4 row pixels={pixels}");
        }
    }
}
