//! Text rendering state -- glyph atlas management and text layout.

use bitras_textlayout::{shape_run, text_layout_key, LayoutCache, ShapeParams};
use glow::HasContext;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use cosmic_text::{Buffer, CacheKey, Metrics, SwashCache, SwashContent};

use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{TextAlign, TextDirection, TextSpan, TextWrap, VerticalAlign};

use crate::shaders::{ortho_projection_offset, push_textured_quad, push_textured_quad_transformed};

// One deferred glyph quad: (x, y, w, h, u0, v0, u1, v1) + per-glyph RGBA
// (F-010 span colors). Collected during the glyph loop so Center can apply
// a uniform ink shift before pushing.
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

// ---------------------------------------------------------------------------
// AtlasState -- glyph atlas packing (extracted for disjoint borrowing)
// ---------------------------------------------------------------------------

pub struct AtlasState {
    pub tex: Option<glow::Texture>,
    pub data: Vec<u8>,
    pub w: u32,
    pub h: u32,
    pub x: u32,
    pub row_y: u32,
    pub row_h: u32,
}

impl AtlasState {
    /// Ensure the atlas texture exists and is initialised to zero.
    ///
    /// Degrades silently on GL allocation failure (G5): the atlas stays `None`
    /// and text rendering skips gracefully instead of panicking.
    pub fn ensure(&mut self, gl: &glow::Context) {
        if self.tex.is_some() {
            return;
        }
        // SAFETY: gl is the live Glow context; the Ok handle is stored in self.tex and deleted exactly once on replace/drop.
        let tex = match unsafe { gl.create_texture() } {
            Ok(t) => t,
            Err(e) => {
                bitras_core::bitras_warn!("bitras opengl: atlas texture creation failed: {e}");
                return;
            }
        };
        let Some(size) = (self.w as usize)
            .checked_mul(self.h as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return;
        };
        self.data = vec![0u8; size];
        // F-010: reserve texel (0,0) as opaque white so solid-color quads
        // (highlight/underline/strikethrough) share the text batch in the
        // correct painter order; glyph packing starts at x = 1.
        if self.data.len() >= 4 {
            self.data[0] = 255;
            self.data[1] = 255;
            self.data[2] = 255;
            self.data[3] = 255;
        }
        self.x = 1;
        // SAFETY: gl is the live Glow context; tex is owned by self (just created or stored) and the upload lengths match the texture extents.
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA as i32,
                self.w as i32,
                self.h as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&self.data)),
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
        self.tex = Some(tex);
    }

    /// Byte length of the full atlas (`w * h * 4`) when it fits in `usize`.
    fn expected_len(&self) -> Option<usize> {
        (self.w as usize)
            .checked_mul(self.h as usize)
            .and_then(|n| n.checked_mul(4))
    }

    /// Advance to the next shelf when the current one cannot fit `gw`.
    /// Returns `false` if the atlas has no room for a glyph of height `gh`.
    fn next_slot(&mut self, gw: u32, gh: u32) -> bool {
        if self.x.checked_add(gw).is_none_or(|v| v > self.w) {
            self.x = 0;
            let Some(next_y) = self
                .row_y
                .checked_add(self.row_h)
                .and_then(|v| v.checked_add(1))
            else {
                return false;
            };
            self.row_y = next_y;
            self.row_h = 0;
        }
        self.row_y.checked_add(gh).is_some_and(|v| v <= self.h)
    }

    /// Pack a glyph image into the atlas (shelf packing). Returns (ax, ay, w, h)
    /// or None if the atlas is full.
    pub fn pack_glyph(&mut self, gw: u32, gh: u32, data: &[u8]) -> Option<(u32, u32, u32, u32)> {
        if gw == 0 || gh == 0 || gw > self.w || gh > self.h {
            return None;
        }
        let pixels = (gw as usize).checked_mul(gh as usize)?;
        if data.len() < pixels || self.data.len() < self.expected_len()? {
            return None;
        }
        // Next row if current shelf can't fit this glyph
        if !self.next_slot(gw, gh) {
            return None;
        } // atlas full

        let ax = self.x;
        let ay = self.row_y;

        // Blit glyph mask into atlas data as white-with-alpha
        for row in 0..gh {
            let src_off = (row as usize) * (gw as usize);
            let dst_off =
                ((ay as usize + row as usize) * self.w as usize + ax as usize).checked_mul(4)?;
            for col in 0..gw {
                let alpha = data[src_off + col as usize];
                let di = dst_off + col as usize * 4;
                if di + 3 < self.data.len() {
                    self.data[di] = 255;
                    self.data[di + 1] = 255;
                    self.data[di + 2] = 255;
                    self.data[di + 3] = alpha;
                }
            }
        }

        self.x = self.x.saturating_add(gw).saturating_add(1);
        if gh > self.row_h {
            self.row_h = gh;
        }
        Some((ax, ay, gw, gh))
    }

    /// Pack a straight-RGBA colour glyph into the atlas (same
    /// shelf packing). Returns (ax, ay, w, h) or None if full.
    pub fn pack_color_glyph(
        &mut self,
        gw: u32,
        gh: u32,
        rgba: &[u8],
    ) -> Option<(u32, u32, u32, u32)> {
        if gw == 0 || gh == 0 || gw > self.w || gh > self.h {
            return None;
        }
        let row_bytes = (gw as usize).checked_mul(4)?;
        let total = row_bytes.checked_mul(gh as usize)?;
        if rgba.len() < total || self.data.len() < self.expected_len()? {
            return None;
        }
        if !self.next_slot(gw, gh) {
            return None;
        } // atlas full
        let ax = self.x;
        let ay = self.row_y;
        for row in 0..gh {
            let src_off = (row as usize) * row_bytes;
            let dst_off =
                ((ay as usize + row as usize) * self.w as usize + ax as usize).checked_mul(4)?;
            if let (Some(src), Some(dst)) = (
                rgba.get(src_off..src_off + row_bytes),
                self.data.get_mut(dst_off..dst_off + row_bytes),
            ) {
                dst.copy_from_slice(src);
            }
        }
        self.x = self.x.saturating_add(gw).saturating_add(1);
        if gh > self.row_h {
            self.row_h = gh;
        }
        Some((ax, ay, gw, gh))
    }

    /// Resize the atlas to a larger size, preserving existing content.
    /// Returns true if resize succeeded, false if already at max size.
    pub fn resize(&mut self, gl: &glow::Context, new_w: u32, new_h: u32) -> bool {
        if new_w == 0 || new_h == 0 || (new_w <= self.w && new_h <= self.h) {
            return false;
        }
        let Some(new_size) = (new_w as usize)
            .checked_mul(new_h as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return false;
        };

        // Build the new buffer before dropping the old texture, preserving
        // the old content in the top-left. Row copies are bounds-checked
        // against the actual buffer lengths (a failed allocation may have
        // left `data` empty).
        let mut new_data = vec![0u8; new_size];
        for y in 0..self.h.min(new_h) {
            let src_start = (y as usize) * (self.w as usize) * 4;
            let src_end = src_start + (self.w as usize) * 4;
            let dst_start = (y as usize) * (new_w as usize) * 4;
            let dst_end = dst_start + (self.w as usize) * 4;
            if let (Some(src_row), Some(dst_row)) = (
                self.data.get(src_start..src_end),
                new_data.get_mut(dst_start..dst_end),
            ) {
                dst_row.copy_from_slice(src_row);
            }
        }

        // Delete old texture now that the replacement buffer exists.
        if let Some(old_tex) = self.tex.take() {
            // SAFETY: old_tex was taken out of self.tex (the only owner) above; deleting it here is exact-once and no dangling name is retained.
            unsafe {
                gl.delete_texture(old_tex);
            }
        }

        self.w = new_w;
        self.h = new_h;
        self.data = new_data;

        self.ensure(gl);
        true
    }

    /// Reset packing: zero the atlas, restore the reserved texel,
    /// re-upload. Caller must clear `glyph_cache` and must not run
    /// mid-frame with unflushed quads referencing old positions
    /// (deferred to frame boundaries, F-145b).
    pub fn reset(&mut self, gl: &glow::Context) {
        for b in &mut self.data {
            *b = 0;
        }
        if self.data.len() >= 4 {
            self.data[0] = 255;
            self.data[1] = 255;
            self.data[2] = 255;
            self.data[3] = 255;
        }
        self.x = 1;
        self.row_y = 0;
        self.row_h = 0;
        if let Some(tex) = self.tex {
            // SAFETY: gl is the live Glow context; tex is owned by self (just created or stored) and the upload lengths match the texture extents.
            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA as i32,
                    self.w as i32,
                    self.h as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&self.data)),
                );
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
        }
    }

    /// Upload only the sub-rect occupied by a single packed glyph.
    ///
    /// Phase-1 root fix: uploading the whole atlas per new glyph is
    /// O(atlas) work during the first frame. This uploads a tight
    /// gwxgh RGBA copy of the glyph's own region only.
    pub fn upload_rect(&self, gl: &glow::Context, ax: u32, ay: u32, gw: u32, gh: u32) {
        let tex = match self.tex {
            Some(t) => t,
            None => return,
        };
        if gw == 0 || gh == 0 {
            return;
        }
        // Reject rects outside the atlas instead of slicing past a row/
        // buffer end (also covers a data buffer left short by a failed
        // texture initialization).
        if ax.checked_add(gw).is_none_or(|v| v > self.w)
            || ay.checked_add(gh).is_none_or(|v| v > self.h)
            || self.data.len() < self.expected_len().unwrap_or(usize::MAX)
        {
            return;
        }
        let row_bytes = match (gw as usize).checked_mul(4) {
            Some(v) => v,
            None => return,
        };
        let dense_len = match row_bytes.checked_mul(gh as usize) {
            Some(v) => v,
            None => return,
        };

        // Copy the tightly-packed [ax..ax+gw) x [ay..ay+gh) region out of the
        // row-major data (stride = self.w * 4) into a dense RGBA buffer.
        let mut dense = vec![0u8; dense_len];
        for row in 0..gh {
            let src = ((ay as usize + row as usize) * self.w as usize + ax as usize) * 4;
            let dst = (row as usize) * row_bytes;
            let Some(src_slice) = self.data.get(src..src + row_bytes) else {
                return;
            };
            dense[dst..dst + row_bytes].copy_from_slice(src_slice);
        }

        // SAFETY: gl is the live Glow context; tex is owned by self (just created or stored) and the upload lengths match the texture extents.
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                ax as i32,
                ay as i32,
                gw as i32,
                gh as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&dense)),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }
}

// ---------------------------------------------------------------------------
// TextState -- shared font system, shaping, glyph cache
// ---------------------------------------------------------------------------

/// TextState does not own a `FontSystem`: all shaping and swash rasterization
/// lock the single process-wide font system (M1 box, `bitras-fonts`).
/// Each render run takes exactly ONE lock, held across shape + swash, so no
/// double-locking or cross-backend divergence is possible.
pub struct TextState {
    pub swash_cache: SwashCache,
    pub buffer: Buffer,
    pub atlas: AtlasState,
    pub glyph_cache: HashMap<u64, (u32, u32, u32, u32)>,
    /// Separate RGBA atlas for colour glyphs (COLRv1/CBDT/PNG):
    /// stored straight (unpremultiplied), sampled without tint.
    /// Previously colour glyphs were alpha-extracted into the
    /// mask atlas and tinted by the run colour (monochrome).
    pub color_atlas: AtlasState,
    pub color_glyph_cache: HashMap<u64, (u32, u32, u32, u32)>,
    pub text_vertices_color: Vec<f32>,
    /// D11/B-014: shaped-layout cache (shared `LayoutCache`).
    pub layout_cache: LayoutCache,
    /// D11: shaped-run cache counters (per frame).
    pub layout_cache_hits: u64,
    pub layout_cache_misses: u64,
    /// Dedicated per-frame glyph geometry (Phase-1 root fix). Kept separate
    /// from the fill/gradient geometry so glyph quads are ALWAYS drawn with
    /// the atlas texture bound -- never mixed into the `white_tex` fill batch.
    pub text_vertices: Vec<f32>,
    /// F-084: SDF mode of the currently accumulated quads (the
    /// wrapper flushes on mode change so batches stay homogeneous).
    pub vertices_sdf: bool,

    // Phase-3 per-frame text timing/counters (reset from the backend).
    pub swash_us: u64,
    pub blit_us: u64,
    pub swash_calls: usize,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub glyph_count: usize,
    /// Perf-plan counters (F-145b): per-frame shaping/blit calls and
    /// atlas drops; repack deferred to frame boundary.
    pub shape_calls: u64,
    pub blit_calls: u64,
    pub atlas_drops: u64,
    pub atlas_drop_warned: bool,
    pub atlas_repack_pending: bool,
    pub cache_evictions: u64,
}

impl TextState {
    /// Create a new TextState. The Buffer is built against the single shared
    /// font system; system fonts + deferred data are loaded by the box on its
    /// first initialization (not per backend).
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
            atlas: AtlasState {
                tex: None,
                data: Vec::new(),
                w: 1024,
                h: 1024,
                x: 0,
                row_y: 0,
                row_h: 0,
            },
            glyph_cache: HashMap::new(),
            color_atlas: AtlasState {
                tex: None,
                data: Vec::new(),
                w: 1024,
                h: 1024,
                x: 0,
                row_y: 0,
                row_h: 0,
            },
            color_glyph_cache: HashMap::new(),
            text_vertices_color: Vec::new(),
            layout_cache: LayoutCache::new(),
            layout_cache_hits: 0,
            layout_cache_misses: 0,
            text_vertices: Vec::new(),
            vertices_sdf: false,
            swash_us: 0,
            blit_us: 0,
            swash_calls: 0,
            cache_hits: 0,
            cache_misses: 0,
            glyph_count: 0,
            shape_calls: 0,
            blit_calls: 0,
            atlas_drops: 0,
            atlas_drop_warned: false,
            atlas_repack_pending: false,
            cache_evictions: 0,
        }
    }

    /// Reset both atlases and caches (frame-boundary repack).
    pub fn reset_atlases(&mut self, gl: &glow::Context) {
        self.atlas.reset(gl);
        self.color_atlas.reset(gl);
        self.glyph_cache.clear();
        self.color_glyph_cache.clear();
    }

    /// Render a text run via glyph shaping -> atlas -> textured quads.
    ///
    /// Glyph quads accumulate in `self.text_vertices` (never mixed with the
    /// fill batch). New glyphs are uploaded as tight sub-rects only.
    /// Call [`flush_text`](Self::flush_text) to draw the accumulated quads
    /// with the atlas texture bound.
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
        gl: &glow::Context,
        fill_gradient: Option<&bitras_core::color::Gradient>,
        sdf: bool,
        hinting: bitras_core::scene::TextHinting,
        pattern_fill: Option<bitras_core::command::PatternTextFill>,
        text_path: Option<(&bitras_core::geometry::Path2D, f32, bool)>,
    ) {
        self.vertices_sdf = sdf;
        self.atlas.ensure(gl);
        self.color_atlas.ensure(gl);
        let (cr, cg, cb, ca) = color.to_rgba8();

        // Single font-system lock for the whole run: shape + swash go through
        // the shared box, so no backend owns a divergent font database (M1).
        let mut fs = bitras_fonts::font_system()
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        // Shape text (D11: cached across frames by content + layout inputs).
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
                self.shape_calls += 1;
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
        // Vertical box offset: Top and Bottom align the 1.2em line box to the
        // rect as before; Center is resolved ink-observantly below (the box
        // is a poor center for shallow glyphs like digits/Indic numerals).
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

        // Ink extents in absolute space, gathered while pushing (glyph bitmap
        // height `gh` + its bearing `gy`, so the ink bbox is exact). Center
        // shifts the whole run by a single uniform `ink_shift` afterwards.
        let mut ink_min = f32::INFINITY;
        let mut ink_max = f32::NEG_INFINITY;
        let mut has_ink = false;
        let mut quads: Vec<TextQuad> = Vec::new();

        // Process each glyph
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

            // Position-independent glyph identity (L1 key): crop any glyph
            // variants that depend only on the glyph itself, not its absolute
            // screen position (frame-2 stability requires identical cache keys).
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            glyph.font_id.hash(&mut hasher);
            glyph.glyph_id.hash(&mut hasher);
            glyph.font_size.to_bits().hash(&mut hasher);
            glyph.font_weight.hash(&mut hasher);
            glyph.variations.hash(&mut hasher);
            glyph.cache_key_flags.hash(&mut hasher);
            sdf.hash(&mut hasher);
            bitras_fonts::version().hash(&mut hasher);
            let cache_key = hasher.finish();

            let mut is_color = false;
            let (atlas_x, atlas_y, gw, gh) = if let Some(entry) = self.glyph_cache.get(&cache_key) {
                self.cache_hits += 1;
                *entry
            } else {
                self.cache_misses += 1;
                self.swash_calls += 1;
                let swash_t0 = Instant::now();
                // Rasterize glyph via swash
                let ck = CacheKey::new(
                    glyph.font_id,
                    glyph.glyph_id,
                    glyph.font_size,
                    (abs_x, abs_y),
                    glyph.font_weight,
                    glyph.cache_key_flags,
                );
                let (mut key, _, _) = ck;
                key.variations = glyph.variations;
                let Some(img) = bitras_fonts::glyph_image(&mut self.swash_cache, &mut fs, key)
                else {
                    continue;
                };
                let swash_us = swash_t0.elapsed().as_micros() as u64;
                self.swash_us += swash_us;
                let gw = img.placement.width;
                let gh = img.placement.height;
                if gw == 0 || gh == 0 {
                    continue;
                }

                if matches!(img.content, SwashContent::Color) {
                    // Colour glyph: pack straight RGBA into the
                    // colour atlas (no alpha extraction, no tint).
                    is_color = true;
                    if let Some(entry) = self.color_glyph_cache.get(&cache_key) {
                        *entry
                    } else {
                        let blit_t0 = Instant::now();
                        let mut packed = self.color_atlas.pack_color_glyph(gw, gh, &img.data);
                        if packed.is_none() {
                            let new_w = (self.color_atlas.w * 2).min(2048);
                            let new_h = (self.color_atlas.h * 2).min(2048);
                            if (new_w > self.color_atlas.w || new_h > self.color_atlas.h)
                                && self.color_atlas.resize(gl, new_w, new_h)
                            {
                                packed = self.color_atlas.pack_color_glyph(gw, gh, &img.data);
                            }
                        }
                        let Some(pos) = packed else {
                            self.atlas_drops += 1;
                            self.atlas_repack_pending = true;
                            if !self.atlas_drop_warned {
                                self.atlas_drop_warned = true;
                                bitras_core::bitras_warn!("[bitras/opengl] color glyph atlas full at 2048px; dropping glyph ({gw}x{gh}px), repack scheduled");
                            }
                            continue;
                        };
                        self.color_atlas.upload_rect(gl, pos.0, pos.1, pos.2, pos.3);
                        self.blit_us += blit_t0.elapsed().as_micros() as u64;
                        self.color_glyph_cache.insert(cache_key, pos);
                        pos
                    }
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
                    // F-084: SDF-encode Mask glyphs (pad -> EDT -> distance
                    // alpha); the padded cell packs in place of the mask.
                    let (mask, gw, gh) = if sdf && matches!(img.content, SwashContent::Mask) {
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

                    let blit_t0 = Instant::now();
                    let new_glyph = |atlas: &mut AtlasState,
                                     gl: &glow::Context|
                     -> Option<(u32, u32, u32, u32)> {
                        match atlas.pack_glyph(gw, gh, &mask) {
                            Some(pos) => {
                                atlas.upload_rect(gl, pos.0, pos.1, pos.2, pos.3);
                                Some(pos)
                            }
                            None => {
                                // Atlas full - try to resize (double dimensions, max 2048
                                // per perf plan 5.5; caller schedules a repack at the
                                // frame boundary instead of dropping silently forever)
                                let new_w = (atlas.w * 2).min(2048);
                                let new_h = (atlas.h * 2).min(2048);
                                if new_w > atlas.w || new_h > atlas.h {
                                    if atlas.resize(gl, new_w, new_h) {
                                        // Retry packing after resize
                                        if let Some(pos) = atlas.pack_glyph(gw, gh, &mask) {
                                            atlas.upload_rect(gl, pos.0, pos.1, pos.2, pos.3);
                                            Some(pos)
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                }
                            }
                        }
                    };

                    // Borrow checker: pack needs &mut atlas, so record the result
                    // first, then insert into the cache separately.
                    let Some(pos) = new_glyph(&mut self.atlas, gl) else {
                        self.atlas_drops += 1;
                        self.atlas_repack_pending = true;
                        if !self.atlas_drop_warned {
                            self.atlas_drop_warned = true;
                            bitras_core::bitras_warn!("[bitras/opengl] glyph atlas full at 2048px; dropping glyph ({gw}x{gh}px), repack scheduled");
                        }
                        continue;
                    };
                    self.blit_us += blit_t0.elapsed().as_micros() as u64;
                    self.glyph_cache.insert(cache_key, pos);
                    pos
                }
            };

            self.glyph_count += 1;
            self.blit_calls += 1;

            let (gx, gy) = {
                let ck2 = CacheKey::new(
                    glyph.font_id,
                    glyph.glyph_id,
                    glyph.font_size,
                    (0.0, 0.0),
                    glyph.font_weight,
                    glyph.cache_key_flags,
                );
                let (mut key2, _, _) = ck2;
                key2.variations = glyph.variations;
                match bitras_fonts::glyph_image(&mut self.swash_cache, &mut fs, key2) {
                    Some(img) => {
                        let (mut gx, mut gy) =
                            (img.placement.left as f32, -(img.placement.top as f32));
                        // F-084: padded SDF cells shift the origin back.
                        if sdf && matches!(img.content, SwashContent::Mask) {
                            let pad = bitras_core::sdf::SDF_PADDING as f32;
                            gx -= pad;
                            gy -= pad;
                        }
                        (gx, gy)
                    }
                    None => (0.0, 0.0),
                }
            };
            let px = abs_x + gx;
            let py = abs_y + gy;

            // UV coords in the glyph's atlas (mask or colour)
            let (aw, ah) = if is_color {
                (self.color_atlas.w, self.color_atlas.h)
            } else {
                (self.atlas.w, self.atlas.h)
            };
            let u0 = atlas_x as f32 / aw as f32;
            let v0 = atlas_y as f32 / ah as f32;
            let u1 = (atlas_x + gw) as f32 / aw as f32;
            let v1 = (atlas_y + gh) as f32 / ah as f32;

            // Defer the quad: for Center we shift all quads by one uniform
            // ink_shift computed after measuring the run's ink extents.
            ink_min = ink_min.min(py);
            ink_max = ink_max.max(py + gh as f32);
            has_ink = true;
            // F-010: per-span color override (cosmic `color_opt`), falling
            // back to the run color. F-073: gradient fill overrides
            // both, sampled at the glyph center (rect-local).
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
                // Colour glyphs carry their own RGB; only the
                // effective alpha (run/span/gradient/pattern)
                // modulates them.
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

        // Center the *ink* of the run (not its 1.2em line box) inside rect.
        let ink_shift = match (v_align, has_ink) {
            (VerticalAlign::Center, true) => rect.y + rect.height * 0.5 - (ink_min + ink_max) * 0.5,
            _ => 0.0,
        };
        // F-010: highlight backgrounds go in FIRST (behind the glyph ink);
        // they sample the reserved white texel (0,0) like the decorations.
        let (wu, wv) = (0.5 / self.atlas.w as f32, 0.5 / self.atlas.h as f32);
        for h in &highlights {
            let x0 = rect.x + h.x + x_off;
            let y0 = rect.y + h.line_top + y_off + ink_shift - baseline_shift;
            let (r, g, b, a) = h.color.to_rgba8();
            match &transform {
                Some(m) => push_textured_quad_transformed(
                    &mut self.text_vertices,
                    x0,
                    y0,
                    x0 + h.w,
                    y0 + h.line_height,
                    wu,
                    wv,
                    wu,
                    wv,
                    r,
                    g,
                    b,
                    a,
                    m,
                ),
                None => push_textured_quad(
                    &mut self.text_vertices,
                    x0,
                    y0,
                    x0 + h.w,
                    y0 + h.line_height,
                    wu,
                    wv,
                    wu,
                    wv,
                    r,
                    g,
                    b,
                    a,
                ),
            }
        }

        for (qx, qy, qw, qh, u0, v0, u1, v1, gr, gg, gb, ga, rcs, rsn, rpx, rpy, is_color) in quads
        {
            let dst_y = qy + ink_shift;
            let buf = if is_color {
                &mut self.text_vertices_color
            } else {
                &mut self.text_vertices
            };
            // F-131: per-glyph path rotation about the pen point.
            if rcs != 0.0 || rsn != 0.0 {
                let rot_about = [
                    rcs,
                    rsn,
                    0.0,
                    0.0,
                    -rsn,
                    rcs,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    0.0,
                    rpx - (rcs * rpx - rsn * rpy),
                    rpy - (rsn * rpx + rcs * rpy),
                    0.0,
                    1.0,
                ];
                let m = match &transform {
                    Some(a) => bitras_core::geometry::mat4_mul(a, &rot_about),
                    None => rot_about,
                };
                push_textured_quad_transformed(
                    buf,
                    qx,
                    dst_y,
                    qx + qw,
                    dst_y + qh,
                    u0,
                    v0,
                    u1,
                    v1,
                    gr,
                    gg,
                    gb,
                    ga,
                    &m,
                );
                continue;
            }
            // Push textured quad into the DEDICATED text buffer. The vertex
            // color modulates the atlas alpha, giving tinted glyphs.
            match &transform {
                Some(m) => push_textured_quad_transformed(
                    buf,
                    qx,
                    dst_y,
                    qx + qw,
                    dst_y + qh,
                    u0,
                    v0,
                    u1,
                    v1,
                    gr,
                    gg,
                    gb,
                    ga,
                    m,
                ),
                None => push_textured_quad(
                    buf,
                    qx,
                    dst_y,
                    qx + qw,
                    dst_y + qh,
                    u0,
                    v0,
                    u1,
                    v1,
                    gr,
                    gg,
                    gb,
                    ga,
                ),
            }
        }

        // F-010: underline/strikethrough on top of the glyph ink (same
        // white-texel solid quads, same batch).
        for d in &decorations {
            let x0 = rect.x + d.x0 + x_off;
            let y0 = rect.y + d.baseline + y_off + ink_shift - baseline_shift - d.offset;
            let (r, g, b, a) = d.color.to_rgba8();
            match &transform {
                Some(m) => push_textured_quad_transformed(
                    &mut self.text_vertices,
                    x0,
                    y0,
                    rect.x + d.x1 + x_off,
                    y0 + d.thickness,
                    wu,
                    wv,
                    wu,
                    wv,
                    r,
                    g,
                    b,
                    a,
                    m,
                ),
                None => push_textured_quad(
                    &mut self.text_vertices,
                    x0,
                    y0,
                    rect.x + d.x1 + x_off,
                    y0 + d.thickness,
                    wu,
                    wv,
                    wu,
                    wv,
                    r,
                    g,
                    b,
                    a,
                ),
            }
        }
    }

    /// Draw all accumulated glyph quads with the atlas texture bound, then
    /// drain the buffer. Never disables blend (the old closure did -- turning
    /// every later fill opaque).
    #[allow(clippy::too_many_arguments)]
    pub fn flush_text(
        &mut self,
        gl: &glow::Context,
        program: glow::Program,
        vao: glow::VertexArray,
        vbo: glow::Buffer,
        fbo: glow::Framebuffer,
        width: u32,
        height: u32,
        ox: f32,
        oy: f32,
    ) {
        let mask_tex = self.atlas.tex;
        let color_tex = self.color_atlas.tex;
        let mask_verts = std::mem::take(&mut self.text_vertices);
        let color_verts = std::mem::take(&mut self.text_vertices_color);
        if mask_verts.is_empty() && color_verts.is_empty() {
            return;
        }

        // SAFETY: Valid GL context is current; FBO, program, and buffers are
        // initialized. Blend is enabled for the whole frame in begin_frame().
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            // The target may be a layer scratch smaller than the surface;
            // the projection was built for (width, height), so the
            // viewport must match it, not the last-set surface size.
            gl.viewport(0, 0, width as i32, height as i32);
            gl.use_program(Some(program));

            let proj = ortho_projection_offset(width as f32, height as f32, ox, oy);
            if let Some(loc) = gl.get_uniform_location(program, "u_proj") {
                gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
            }

            // Mask glyphs (SDF-aware mode) then colour glyphs (mode 0,
            // straight RGBA sampled untinted).
            let batches = [
                (mask_tex, &mask_verts, if self.vertices_sdf { 2 } else { 0 }),
                (color_tex, &color_verts, 0),
            ];
            for (tex, verts, mode) in batches {
                if verts.is_empty() {
                    continue;
                }
                let Some(tex) = tex else { continue };
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                if let Some(loc) = gl.get_uniform_location(program, "u_tex") {
                    gl.uniform_1_i32(Some(&loc), 0);
                }
                if let Some(loc) = gl.get_uniform_location(program, "u_mode") {
                    // F-084: mode 2 = SDF smoothstep coverage.
                    gl.uniform_1_i32(Some(&loc), mode);
                }

                gl.bind_vertex_array(Some(vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
                let bytes: &[u8] = bytemuck::cast_slice(verts);
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::DYNAMIC_DRAW);

                // Re-assert blending like flush(): shadow/glass pipelines toggle it
                // internally and may leave it disabled when glyphs are drawn.
                // Separate blend keeps opaque backdrops opaque.
                gl.enable(glow::BLEND);
                gl.blend_func_separate(
                    glow::SRC_ALPHA,
                    glow::ONE_MINUS_SRC_ALPHA,
                    glow::ONE,
                    glow::ONE_MINUS_SRC_ALPHA,
                );

                gl.draw_arrays(glow::TRIANGLES, 0, (verts.len() / 8) as i32);
            }

            gl.bind_vertex_array(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_fill_stays_bounded() {
        let mut a = AtlasState {
            tex: None,
            data: vec![0u8; 256 * 256 * 4],
            w: 256,
            h: 256,
            x: 0,
            row_y: 0,
            row_h: 0,
        };
        let mask = vec![255u8; 16 * 32];
        let mut packed = 0u32;
        while let Some((ax, ay, gw, gh)) = a.pack_glyph(16, 32, &mask) {
            assert!(ax + gw <= a.w && ay + gh <= a.h);
            packed += 1;
            assert!(packed < 1_000_000);
        }
        assert!(packed > 0);
        assert!(a.pack_glyph(4096, 4096, &[0u8; 16]).is_none());
    }
}
