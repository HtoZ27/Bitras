use bitras_textlayout::{shape_run, text_layout_key, LayoutCache, ShapeParams};
use std::collections::HashMap;

use cosmic_text::{Buffer, CacheKey, Metrics, SwashCache, SwashContent};

use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{TextAlign, TextDirection, TextSpan, TextWrap, VerticalAlign};

/// (x, y, w, h, u0, v0, u1, v1) + per-glyph RGBA (F-010 span colors).
type TextQuad = (
    f32,
    f32,
    f32,
    f32,
    f32,
    f32,
    f32,
    f32,
    u8,
    u8,
    u8,
    u8,
    f32,
    f32,
    f32,
    f32,
    bool,
);

pub use bitras_textlayout::{AtlasState, GlyphEntry};

// ---------------------------------------------------------------------------

/// F-010: solid rect in the text batch (reserved white texel UV).
#[allow(clippy::too_many_arguments)]
fn push_solid_quad(
    verts: &mut Vec<f32>,
    transform: &Option<[f32; 16]>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    u: f32,
    v: f32,
    color: Color,
) {
    let (r, g, b, a) = color.to_rgba8();
    let (rf, gf, bf, af) = (
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    );
    let dt = 3.0f32;
    let (tl_x, tl_y, tr_x, tr_y, br_x, br_y, bl_x, bl_y) = match transform {
        Some(m) => {
            let p = |x: f32, y: f32| {
                let w = m[3] * x + m[7] * y + m[15];
                let w = if w.abs() < 1e-6 { 1.0 } else { w };
                (
                    (m[0] * x + m[4] * y + m[12]) / w,
                    (m[1] * x + m[5] * y + m[13]) / w,
                )
            };
            let (ax, ay) = p(x0, y0);
            let (bx, by) = p(x1, y0);
            let (cx, cy) = p(x1, y1);
            let (dx, dy) = p(x0, y1);
            (ax, ay, bx, by, cx, cy, dx, dy)
        }
        None => (x0, y0, x1, y0, x1, y1, x0, y1),
    };
    verts.extend_from_slice(&[
        tl_x, tl_y, rf, gf, bf, af, u, v, dt, tr_x, tr_y, rf, gf, bf, af, u, v, dt, br_x, br_y, rf,
        gf, bf, af, u, v, dt, tl_x, tl_y, rf, gf, bf, af, u, v, dt, br_x, br_y, rf, gf, bf, af, u,
        v, dt, bl_x, bl_y, rf, gf, bf, af, u, v, dt,
    ]);
}

#[allow(dead_code)] // test-helper return type (empty_layout)
pub type CachedTextLayout = bitras_textlayout::ShapedRun;

/// TextState does not own a `FontSystem`: all shaping and swash rasterization
/// lock the single process-wide font system (M1 box, `bitras-fonts`).
/// Each render run takes exactly ONE lock, held across shape + swash.
pub struct TextState {
    pub swash_cache: SwashCache,
    pub buffer: Buffer,
    pub atlas: AtlasState,
    /// Separate RGBA atlas for colour glyphs (straight alpha,
    /// sampled untinted) -- see the OpenGL backend for rationale.
    pub color_atlas: AtlasState,
    pub color_glyph_cache: HashMap<CacheKey, GlyphEntry>,
    /// (first_vertex_rel_to_run, count, is_color) segments of the
    /// most recent run, merged from contiguous same-kind quads.
    pub text_color_segments: Vec<(u32, u32, bool)>,
    /// Keyed by cosmic-text's [`CacheKey`]: font, glyph, size, weight, flags
    /// and the quantized subpixel bin. Everything that changes the bitmap is
    /// part of the key.
    pub glyph_cache: HashMap<CacheKey, GlyphEntry>,
    /// F-084: SDF-encoded twin cache (same atlas texture, cells
    /// hold distance alpha instead of coverage; segregated by map
    /// because cosmic `CacheKey` has no SDF dimension).
    pub glyph_cache_sdf: HashMap<CacheKey, GlyphEntry>,
    /// D11/B-014: shaped-layout cache (shared `LayoutCache`).
    pub layout_cache: LayoutCache,
    /// D11: shaped-run cache counters (per frame).
    pub layout_cache_hits: u64,
    pub layout_cache_misses: u64,
    /// A packing failure was seen; the atlas is reset at the next frame
    /// boundary, when no recorded quad can still reference the old layout.
    pub atlas_full: bool,
    /// 9-float vulkan vertices: pos(2) + color(4) + uv(2) + type(1).
    pub text_vertices: Vec<f32>,
}

impl TextState {
    pub fn new() -> Self {
        let swash_cache = SwashCache::new();
        let buffer = {
            let mut fs = bitras_fonts::font_system()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            Buffer::new(&mut fs, Metrics::new(14.0, 18.0))
        };
        Self {
            swash_cache,
            buffer,
            atlas: AtlasState::new(),
            color_atlas: AtlasState::new(),
            color_glyph_cache: HashMap::new(),
            text_color_segments: Vec::new(),
            glyph_cache: HashMap::new(),
            glyph_cache_sdf: HashMap::new(),
            layout_cache: LayoutCache::new(),
            layout_cache_hits: 0,
            layout_cache_misses: 0,
            atlas_full: false,
            text_vertices: Vec::new(),
        }
    }

    /// Drop every cached glyph after a packing failure. Called at the start
    /// of a frame, never mid-frame: quads recorded earlier reference the old
    /// atlas and have already been uploaded.
    pub fn reset_atlas_if_full(&mut self) {
        if !self.atlas_full {
            return;
        }
        self.atlas.reset();
        self.color_atlas.reset();
        self.glyph_cache.clear();
        self.glyph_cache_sdf.clear();
        self.color_glyph_cache.clear();
        self.atlas_full = false;
    }

    /// Re-upload only the rectangles the cache still points at. Used after a
    /// frame/atlas image rebuild: the CPU image survived, but the GPU image is
    /// fresh. A full 4 MiB upload would starve the staging buffer and could
    /// drop the very glyph rects this frame needs.
    pub fn mark_cached_glyphs_dirty(&mut self) {
        self.atlas.dirty.clear();
        for entry in self.glyph_cache.values() {
            self.atlas.dirty.push(entry.atlas);
        }
        for entry in self.glyph_cache_sdf.values() {
            self.atlas.dirty.push(entry.atlas);
        }
        self.color_atlas.dirty.clear();
        for entry in self.color_glyph_cache.values() {
            self.color_atlas.dirty.push(entry.atlas);
        }
    }

    /// Record a same-kind vertex segment (relative to `run_start`)
    /// after a quad batch was appended to `text_vertices`.
    fn push_segment(&mut self, run_start: u32, before: u32, color: bool) {
        let after = (self.text_vertices.len() / 9) as u32;
        if after <= before {
            return;
        }
        let first = before - run_start;
        if let Some(last) = self.text_color_segments.last_mut() {
            if last.2 == color && last.0 + last.1 == first {
                last.1 += after - before;
                return;
            }
        }
        self.text_color_segments
            .push((first, after - before, color));
    }

    /// Shape text and emit 9-float vulkan glyph quads into text_vertices.
    /// Ink-centering for VerticalAlign::Center matches the software/opengl
    /// backends (G11b): the ink bbox of the run is centered, not the 1.2em
    /// line box.
    #[allow(clippy::too_many_arguments)]
    pub fn render_text_run(
        &mut self,
        text: &str,
        rect: Rect,
        font_desc: &FontDescriptor,
        font_size: f32,
        color: Color,
        h_align: TextAlign,
        v_align: VerticalAlign,
        direction: TextDirection,
        line_height: Option<f32>,
        wrapping: TextWrap,
        letter_spacing: f32,
        ellipsize: bitras_core::scene::EllipsizeMode,
        spans: &[TextSpan],
        transform: Option<[f32; 16]>,
        fill_gradient: Option<&bitras_core::color::Gradient>,
        sdf: bool,
        hinting: bitras_core::scene::TextHinting,
        pattern_fill: Option<bitras_core::command::PatternTextFill>,
        text_path: Option<(&bitras_core::geometry::Path2D, f32, bool)>,
    ) {
        let (cr, cg, cb, ca) = color.to_rgba8();
        let run_start = (self.text_vertices.len() / 9) as u32;
        self.text_color_segments.clear();

        // D11: cache the shaped run across frames, keyed by content and
        // layout inputs. Position/colour are applied after lookup.
        let line_px = line_height
            .filter(|h| h.is_finite() && *h > 0.0)
            .unwrap_or(font_size * 1.2);
        self.layout_cache
            .invalidate_stale_generation(bitras_fonts::version());
        let layout_key = text_layout_key(
            text,
            font_desc,
            font_size,
            color,
            h_align,
            direction,
            rect,
            line_height,
            wrapping,
            letter_spacing,
            ellipsize,
            spans,
            hinting,
        );

        // Single font-system lock for the whole run (M1 box).
        let mut fs = bitras_fonts::font_system()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (layout_glyphs, max_advance, line_count, highlights, decorations) =
            if let Some(cached) = self.layout_cache.get_touch(&layout_key) {
                self.layout_cache_hits += 1;
                (
                    cached.glyphs,
                    cached.max_advance,
                    cached.line_count,
                    cached.highlights,
                    cached.decorations,
                )
            } else {
                self.layout_cache_misses += 1;
                let shaped = shape_run(
                    &mut self.buffer,
                    &mut fs,
                    &ShapeParams {
                        text,
                        rect,
                        font_desc,
                        font_size,
                        line_px,
                        color,
                        h_align,
                        direction,
                        wrapping,
                        letter_spacing,
                        ellipsize,
                        spans,
                        hinting,
                    },
                );
                self.layout_cache.insert(&layout_key, shaped.clone());
                (
                    shaped.glyphs,
                    shaped.max_advance,
                    shaped.line_count,
                    shaped.highlights,
                    shaped.decorations,
                )
            };
        let total_h = line_count as f32 * line_px;

        let x_off = if wrapping != TextWrap::None
            || h_align == TextAlign::Justified
            || ellipsize != bitras_core::scene::EllipsizeMode::Off
        {
            0.0
        } else {
            match h_align {
                TextAlign::Left => 0.0,
                TextAlign::Center => (rect.width - max_advance) * 0.5,
                TextAlign::Right => rect.width - max_advance,
                // Full-width by construction (cosmic stretched the line).
                TextAlign::Justified => 0.0,
            }
        };
        let y_off = match v_align {
            VerticalAlign::Top => 0.0,
            VerticalAlign::Center => 0.0,
            VerticalAlign::Baseline => 0.0,
            VerticalAlign::Bottom => {
                // A zero-height rect is an anchor (canvas text): the
                // block's bottom edge lands on `rect.y`.
                if rect.height == 0.0 {
                    -total_h
                } else {
                    (rect.height - total_h).max(0.0)
                }
            }
        };
        // F-030: Baseline anchoring -- rect.y is the first line's baseline,
        // so drop the first line's ascent offset (its line_y) from every
        // glyph/highlight/decoration Y.
        let baseline_shift = if matches!(v_align, VerticalAlign::Baseline) {
            layout_glyphs.first().map(|g| g.0).unwrap_or(0.0)
        } else {
            0.0
        };

        let mut ink_min = f32::INFINITY;
        let mut ink_max = f32::NEG_INFINITY;
        let mut has_ink = false;
        let mut quads: Vec<TextQuad> = Vec::new();

        // F-223: total path length for side="right" runs (once per run).
        let text_path_len = match text_path {
            Some((p, _, true)) => bitras_core::tessellate::path_length(p),
            _ => 0.0,
        };
        for &(line_y, ref glyph) in &layout_glyphs {
            // F-131: on-path pen position + tangent rotation.
            let (abs_x, abs_y, glyph_rot) =
                if let Some((path, start_offset, right_side)) = text_path {
                    // F-223 (eval D-18): side="right" measures back from
                    // the path end along the reversed tangent.
                    let dist = if right_side {
                        text_path_len - start_offset - glyph.x
                    } else {
                        start_offset + glyph.x
                    };
                    let Some(((pen_x, pen_y), (mut tx, mut ty))) =
                        bitras_core::tessellate::path_point_at(path, dist)
                    else {
                        continue;
                    };
                    if right_side {
                        tx = -tx;
                        ty = -ty;
                    }
                    let (sn, cs) = ty.atan2(tx).sin_cos();
                    (pen_x, pen_y, Some((cs, sn, pen_x, pen_y)))
                } else {
                    (
                        rect.x + glyph.x + x_off,
                        rect.y + line_y + glyph.y + y_off - baseline_shift,
                        None,
                    )
                };

            // cosmic-text quantizes the pen position into four subpixel bins
            // and returns the integer origin for that bin. The rasterized
            // mask already carries the fractional phase, so the quad must be
            // placed at the integer origin plus the mask's own bearing --
            // adding `abs_x` again would apply the fraction twice.
            let (mut cache_key, pen_x, pen_y) = CacheKey::new(
                glyph.font_id,
                glyph.glyph_id,
                glyph.font_size,
                (abs_x, abs_y),
                glyph.font_weight,
                glyph.cache_key_flags,
            );
            cache_key.variations = glyph.variations;

            // F-084: SDF glyphs live in the twin cache (same atlas
            // texture, distance-encoded cells).
            let cached_color = if sdf {
                None
            } else {
                self.color_glyph_cache.get(&cache_key).copied()
            };
            let mut is_color = cached_color.is_some();
            let cached = cached_color.or_else(|| {
                if sdf {
                    self.glyph_cache_sdf.get(&cache_key).copied()
                } else {
                    self.glyph_cache.get(&cache_key).copied()
                }
            });
            let entry = if let Some(entry) = cached {
                entry
            } else {
                let Some(img) =
                    bitras_fonts::glyph_image(&mut self.swash_cache, &mut fs, cache_key)
                else {
                    continue;
                };
                let gw = img.placement.width;
                let gh = img.placement.height;
                if gw == 0 || gh == 0 {
                    continue;
                }

                if matches!(img.content, SwashContent::Color) {
                    is_color = true;
                    let atlas = match self.color_atlas.pack_color_glyph(gw, gh, &img.data) {
                        Some(pos) => pos,
                        None => {
                            self.atlas_full = true;
                            bitras_core::bitras_warn!(
                                "[bitras/vulkan] color atlas {}x{} full; dropping {gw}x{gh}px glyph until reset",
                                self.color_atlas.w, self.color_atlas.h
                            );
                            continue;
                        }
                    };
                    let entry = GlyphEntry {
                        atlas,
                        left: img.placement.left,
                        top: img.placement.top,
                    };
                    self.color_glyph_cache.insert(cache_key, entry);
                    entry
                } else {
                    let Some(pixel_count) = (gw as usize).checked_mul(gh as usize) else {
                        continue;
                    };
                    let mask = match img.content {
                        SwashContent::Mask => img.data.to_vec(),
                        SwashContent::Color => (0..pixel_count)
                            .map(|i| {
                                let base = i * 4;
                                if base + 3 < img.data.len() {
                                    img.data[base + 3]
                                } else {
                                    0
                                }
                            })
                            .collect(),
                        SwashContent::SubpixelMask => (0..pixel_count)
                            .map(|i| {
                                let base = i * 4;
                                if base + 3 < img.data.len() {
                                    img.data[base + 3]
                                } else {
                                    0
                                }
                            })
                            .collect(),
                    };
                    // F-084: SDF-encode Mask glyphs into the twin cache.
                    let sdf_applied = sdf && matches!(img.content, SwashContent::Mask);
                    let (mask, gw, gh) = if sdf_applied {
                        let pad = bitras_core::sdf::SDF_PADDING;
                        let (padded, pw, ph) = bitras_core::sdf::pad_mask(&mask, gw, gh, pad);
                        let dist = bitras_core::sdf::signed_distance(&padded, pw, ph);
                        let encoded: Vec<u8> = dist
                            .iter()
                            .map(|d| bitras_core::sdf::distance_to_alpha(*d, pad as f32))
                            .collect();
                        (encoded, pw, ph)
                    } else {
                        (mask, gw, gh)
                    };

                    let atlas = match self.atlas.pack_glyph(gw, gh, &mask) {
                        Some(pos) => pos,
                        None => {
                            self.atlas_full = true;
                            bitras_core::bitras_warn!(
                            "[bitras/vulkan] atlas {}x{} full; dropping {gw}x{gh}px glyph until reset",
                            self.atlas.w, self.atlas.h
                        );
                            continue;
                        }
                    };
                    let entry = GlyphEntry {
                        atlas,
                        // F-084: padded SDF cells shift bearings by the pad.
                        left: img.placement.left
                            - if sdf_applied {
                                bitras_core::sdf::SDF_PADDING as i32
                            } else {
                                0
                            },
                        top: img.placement.top
                            + if sdf_applied {
                                bitras_core::sdf::SDF_PADDING as i32
                            } else {
                                0
                            },
                    };
                    if sdf {
                        self.glyph_cache_sdf.insert(cache_key, entry);
                    } else {
                        self.glyph_cache.insert(cache_key, entry);
                    }
                    entry
                }
            };

            let (atlas_x, atlas_y, gw, gh) = entry.atlas;
            if gw == 0 || gh == 0 {
                continue;
            }
            let px = pen_x as f32 + entry.left as f32;
            let py = pen_y as f32 - entry.top as f32;

            let (aw, ah) = if is_color {
                (self.color_atlas.w, self.color_atlas.h)
            } else {
                (self.atlas.w, self.atlas.h)
            };
            let u0 = atlas_x as f32 / aw as f32;
            let v0 = atlas_y as f32 / ah as f32;
            let u1 = (atlas_x + gw) as f32 / aw as f32;
            let v1 = (atlas_y + gh) as f32 / ah as f32;

            ink_min = ink_min.min(py);
            ink_max = ink_max.max(py + gh as f32);
            has_ink = true;
            // F-010: per-span color override (cosmic `color_opt`).
            // F-073: gradient fill overrides, sampled at glyph center.
            let (mut gr, mut gg, mut gb, ga) = if let Some(pat) = pattern_fill {
                {
                    let (lx, ly) = bitras_core::image_store::pattern_point(
                        pat.transform,
                        px + gw as f32 * 0.5 - rect.x,
                        py + gh as f32 * 0.5 - rect.y,
                    );
                    bitras_core::image_store::sample_pattern(
                        pat.handle.0,
                        pat.repeat,
                        pat.tile_scale,
                        lx,
                        ly,
                    )
                }
                .map_or((cr, cg, cb, ca), |c| c.to_rgba8())
            } else if let Some(g) = fill_gradient {
                bitras_core::gradient::sample(
                    g,
                    px + gw as f32 * 0.5 - rect.x,
                    py + gh as f32 * 0.5 - rect.y,
                )
                .to_rgba8()
            } else {
                glyph
                    .color_opt
                    .map_or((cr, cg, cb, ca), |c| (c.r(), c.g(), c.b(), c.a()))
            };
            if is_color {
                gr = 255;
                gg = 255;
                gb = 255;
            }
            let (rcs, rsn, rpx, rpy) = glyph_rot.unwrap_or((0.0, 0.0, 0.0, 0.0));
            quads.push((
                px, py, gw as f32, gh as f32, u0, v0, u1, v1, gr, gg, gb, ga, rcs, rsn, rpx, rpy,
                is_color,
            ));
        }

        let ink_shift = match (v_align, has_ink) {
            (VerticalAlign::Center, true) => rect.y + rect.height * 0.5 - (ink_min + ink_max) * 0.5,
            _ => 0.0,
        };

        // F-010: highlight backgrounds first (white-texel solid quads).
        let (wu, wv) = (0.5 / self.atlas.w as f32, 0.5 / self.atlas.h as f32);
        for h in &highlights {
            let seg_before = (self.text_vertices.len() / 9) as u32;
            push_solid_quad(
                &mut self.text_vertices,
                &transform,
                rect.x + h.x + x_off,
                rect.y + h.line_top + y_off + ink_shift - baseline_shift,
                rect.x + h.x + x_off + h.w,
                rect.y + h.line_top + y_off + ink_shift - baseline_shift + h.line_height,
                wu,
                wv,
                h.color,
            );
            self.push_segment(run_start, seg_before, false);
        }

        for (qx, qy, qw, qh, u0, v0, u1, v1, gr, gg, gb, ga, rcs, rsn, rpx, rpy, is_color) in quads
        {
            let dst_y = qy + ink_shift;
            let rf = gr as f32 / 255.0;
            let gf = gg as f32 / 255.0;
            let bf = gb as f32 / 255.0;
            let af = ga as f32 / 255.0;
            let dt = 3.0f32;
            // D5: rotate/scale the quad's four corners. UVs stay attached
            // to the same corners, so the glyph bitmap rotates with it.
            let (tl_x, tl_y, tr_x, tr_y, br_x, br_y, bl_x, bl_y) = match &transform {
                Some(m) => {
                    let p = |x: f32, y: f32| {
                        let w = m[3] * x + m[7] * y + m[15];
                        let w = if w.abs() < 1e-6 { 1.0 } else { w };
                        (
                            (m[0] * x + m[4] * y + m[12]) / w,
                            (m[1] * x + m[5] * y + m[13]) / w,
                        )
                    };
                    let (ax, ay) = p(qx, dst_y);
                    let (bx, by) = p(qx + qw, dst_y);
                    let (cx2, cy2) = p(qx + qw, dst_y + qh);
                    let (dx, dy) = p(qx, dst_y + qh);
                    (ax, ay, bx, by, cx2, cy2, dx, dy)
                }
                None => (
                    qx,
                    dst_y,
                    qx + qw,
                    dst_y,
                    qx + qw,
                    dst_y + qh,
                    qx,
                    dst_y + qh,
                ),
            };
            // F-131: rotate corners about the path pen point.
            let (tl_x, tl_y, tr_x, tr_y, br_x, br_y, bl_x, bl_y) = if rcs != 0.0 || rsn != 0.0 {
                let rot = |x: f32, y: f32| {
                    let dx = x - rpx;
                    let dy = y - (rpy + ink_shift);
                    (
                        rpx + rcs * dx - rsn * dy,
                        rpy + ink_shift + rsn * dx + rcs * dy,
                    )
                };
                let (a, b) = rot(tl_x, tl_y);
                let (c, d) = rot(tr_x, tr_y);
                let (e, f) = rot(br_x, br_y);
                let (g, h) = rot(bl_x, bl_y);
                (a, b, c, d, e, f, g, h)
            } else {
                (tl_x, tl_y, tr_x, tr_y, br_x, br_y, bl_x, bl_y)
            };
            // 6 vertices (2 triangles): vulkan layout x,y,r,g,b,a,u,v,type
            let seg_before = (self.text_vertices.len() / 9) as u32;
            self.text_vertices.extend_from_slice(&[
                tl_x, tl_y, rf, gf, bf, af, u0, v0, dt, tr_x, tr_y, rf, gf, bf, af, u1, v0, dt,
                br_x, br_y, rf, gf, bf, af, u1, v1, dt, tl_x, tl_y, rf, gf, bf, af, u0, v0, dt,
                br_x, br_y, rf, gf, bf, af, u1, v1, dt, bl_x, bl_y, rf, gf, bf, af, u0, v1, dt,
            ]);
            self.push_segment(run_start, seg_before, is_color);
        }

        // F-010: underline/strikethrough on top of the glyph ink.
        for d in &decorations {
            let seg_before = (self.text_vertices.len() / 9) as u32;
            push_solid_quad(
                &mut self.text_vertices,
                &transform,
                rect.x + d.x0 + x_off,
                rect.y + d.baseline + y_off + ink_shift - baseline_shift - d.offset,
                rect.x + d.x1 + x_off,
                rect.y + d.baseline + y_off + ink_shift - baseline_shift - d.offset + d.thickness,
                wu,
                wv,
                d.color,
            );
            self.push_segment(run_start, seg_before, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_layout() -> CachedTextLayout {
        CachedTextLayout {
            glyphs: Vec::new(),
            max_advance: 0.0,
            line_count: 1,
            highlights: Vec::new(),
            decorations: Vec::new(),
        }
    }

    fn test_layout_key<'a>(
        text: &'a str,
        fd: &'a FontDescriptor,
    ) -> bitras_textlayout::TextLayoutKey<'a> {
        text_layout_key(
            text,
            fd,
            16.0,
            Color::rgba(1.0, 1.0, 1.0, 1.0),
            TextAlign::Left,
            TextDirection::Ltr,
            Rect::new(0.0, 0.0, 100.0, 32.0),
            None,
            TextWrap::Word,
            0.0,
            bitras_core::scene::EllipsizeMode::Off,
            &[],
            bitras_core::scene::TextHinting::Default,
        )
    }

    /// B-014: the shaped-run cache keeps its count bound by evicting exactly
    /// the least-recently-used entry, instead of clearing all 1024 layouts.
    #[test]
    fn test_layout_eviction_is_incremental_and_lru() {
        let fd = FontDescriptor::default();
        let mut cache = LayoutCache::new();
        for i in 0..1024u64 {
            let text = format!("run-{i}");
            let key = test_layout_key(&text, &fd);
            cache.insert(&key, empty_layout());
        }
        assert_eq!(cache.entries.len(), 1024);

        // Touch key 0; key 1 is now the coldest entry.
        let keep = test_layout_key("run-0", &fd);
        assert!(cache.get_touch(&keep).is_some());
        let new_key = test_layout_key("run-1024", &fd);
        cache.insert(&new_key, empty_layout());
        assert_eq!(cache.entries.len(), 1024);
        assert!(cache.get_touch(&keep).is_some(), "touched entry survives");
        let cold = test_layout_key("run-1", &fd);
        assert!(
            cache.get_touch(&cold).is_none(),
            "coldest entry is the only victim"
        );
    }

    #[test]
    fn atlas_fill_grow_stays_capped() {
        let mut a = AtlasState::new();
        a.w = 256;
        a.h = 256;
        let mask = vec![255u8; 16 * 32];
        let mut packed = 0u32;
        loop {
            match a.pack_glyph(16, 32, &mask) {
                Some((ax, ay, gw, gh)) => {
                    assert!(ax + gw <= a.w && ay + gh <= a.h);
                    packed += 1;
                }
                None => {
                    if !a.grow() {
                        break;
                    }
                }
            }
            assert!(packed < 1_000_000);
        }
        assert!(packed > 0);
        assert_eq!((a.w, a.h), (2048, 2048));
        assert!(!a.grow());
        assert!(a.pack_glyph(2048, 2048, &[0u8; 16]).is_none());
    }

    fn key_at(x: f32, y: f32, weight: u16) -> CacheKey {
        let (key, _, _) = CacheKey::new(
            cosmic_text::fontdb::ID::dummy(),
            42,
            16.0,
            (x, y),
            cosmic_text::Weight(weight),
            cosmic_text::CacheKeyFlags::empty(),
        );
        key
    }

    /// The atlas key must cover every input that changes the rasterized
    /// bitmap. Weight and both subpixel bins used to be missing, so a bold
    /// glyph could reuse the regular mask and fractional positions folded
    /// onto one entry.
    #[test]
    fn glyph_key_includes_weight_and_subpixel_bins() {
        assert_ne!(key_at(10.0, 20.0, 400), key_at(10.0, 20.0, 700));
        assert_ne!(key_at(10.0, 20.0, 400), key_at(10.25, 20.0, 400));
        assert_eq!(key_at(10.25, 20.0, 400), key_at(10.30, 20.0, 400));
        // F-121: variation settings are part of the cache identity.
        let mut varied = key_at(10.25, 20.0, 400);
        assert_eq!(varied, key_at(10.25, 20.0, 400));
        varied.variations[0] = cosmic_text::VariationSetting::new(*b"wght", 900.0);
        assert_ne!(
            varied,
            key_at(10.25, 20.0, 400),
            "wght=900 must not reuse the default glyph"
        );
        assert_ne!(key_at(10.25, 20.0, 400), key_at(10.75, 20.0, 400));
        assert_ne!(key_at(10.25, 20.0, 400), key_at(10.25, 20.25, 400));

        let (_, pen_x, _) = CacheKey::new(
            cosmic_text::fontdb::ID::dummy(),
            42,
            16.0,
            (10.75, 20.0),
            cosmic_text::Weight(400),
            cosmic_text::CacheKeyFlags::empty(),
        );
        assert_eq!(pen_x, 10, "the mask phase belongs to the integer pen");
    }

    #[test]
    fn atlas_reset_reclaims_a_full_atlas() {
        let mut a = AtlasState::new();
        a.w = 64;
        a.h = 64;
        let mask = vec![255u8; 16 * 16];
        while a.pack_glyph(16, 16, &mask).is_some() {}
        assert!(a.pack_glyph(16, 16, &mask).is_none(), "atlas must be full");

        a.reset();
        assert_eq!(
            a.x, 1,
            "reset restores the packing origin past the guard texel"
        );
        assert_eq!(a.row_y, 0);
        assert_eq!(
            &a.data[..4],
            &[255, 255, 255, 255],
            "reset must restore the opaque-white guard texel"
        );
        assert!(
            a.data[4..].iter().all(|b| *b == 0),
            "reset must zero the rest of the CPU image"
        );
        assert_eq!(
            a.dirty,
            vec![(0, 0, 1, 1)],
            "reset must re-upload only the guard texel"
        );
        assert!(
            a.pack_glyph(16, 16, &mask).is_some(),
            "reset must make room"
        );
        assert_eq!(a.dirty.len(), 2, "the guard rect plus the repacked glyph");
    }

    #[test]
    fn cached_glyphs_reupload_only_their_rects() {
        let mut state = TextState::new();
        state.glyph_cache.insert(
            key_at(0.0, 0.0, 400),
            GlyphEntry {
                atlas: (4, 8, 10, 12),
                left: 0,
                top: 0,
            },
        );
        state.glyph_cache.insert(
            key_at(0.0, 0.0, 700),
            GlyphEntry {
                atlas: (20, 8, 6, 10),
                left: 0,
                top: 0,
            },
        );
        state.atlas.dirty.push((0, 0, 1024, 1024));

        state.mark_cached_glyphs_dirty();
        assert_eq!(state.atlas.dirty.len(), 2, "one rect per cached glyph");
        assert!(state.atlas.dirty.contains(&(4, 8, 10, 12)));
        assert!(state.atlas.dirty.contains(&(20, 8, 6, 10)));
        assert!(
            !state.atlas.dirty.contains(&(0, 0, 1024, 1024)),
            "a full-atlas upload would exhaust the staging buffer"
        );
    }

    #[test]
    fn reset_atlas_if_full_clears_the_entry_cache() {
        let mut state = TextState::new();
        state.atlas_full = true;
        state.glyph_cache.insert(
            key_at(0.0, 0.0, 400),
            GlyphEntry {
                atlas: (0, 0, 1, 1),
                left: 0,
                top: 0,
            },
        );

        state.reset_atlas_if_full();
        assert!(!state.atlas_full);
        assert!(state.glyph_cache.is_empty());
        assert!(state.atlas.pack_glyph(8, 8, &[255; 64]).is_some());
    }
}
