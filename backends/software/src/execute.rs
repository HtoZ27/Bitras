//! Command dispatch for [`SoftwareBackend`](super::SoftwareBackend).
//!
//! Extracted from `lib.rs` to keep the backend root readable. Same crate,
//! same `impl` block split -- no behavior change.

use super::*;
use bitras_core::backend::{BackendSurface, RenderBackend};
use bitras_core::geometry::Rect;
use std::hash::{Hash, Hasher};

impl RenderBackend for SoftwareBackend {
    fn execute(&mut self, commands: &[RenderCommand]) {
        // Damage frames: cull commands whose device bounds miss the
        // damage region (control/state commands with no bounds always
        // run so transform/clip stacks stay balanced). Bounds are
        // expanded 4px for AA safety. Without culling, the active
        // damage mask forces every command through masked paths --
        // measured 2-4x slower than a full redraw on the sweep scene.
        if self.damage_mask.is_some() {
            if let Some(dirty) = self.damage_dirty {
                let bounds = bitras_core::render_graph::command_bounds(commands);
                let (x0, y0, x1, y1) = (
                    dirty.left() as f32,
                    dirty.top() as f32,
                    dirty.right() as f32,
                    dirty.bottom() as f32,
                );
                let mut filtered: Vec<&RenderCommand> = Vec::with_capacity(commands.len());
                for (cmd, b) in commands.iter().zip(bounds.iter()) {
                    // Commands that may paint outside their declared
                    // bounds (on-path ascenders, SVG overflow, blur
                    // halos) are never culled.
                    let keep = matches!(
                        cmd,
                        RenderCommand::DrawTextRunOnPath { .. }
                            | RenderCommand::DrawSvg { .. }
                            | RenderCommand::DrawGlass { .. }
                            | RenderCommand::BackdropFilter { .. }
                            | RenderCommand::DrawShadow { .. }
                    ) || match b {
                        None => true,
                        Some(r) => {
                            r.x - 4.0 < x1
                                && r.x + r.width + 4.0 > x0
                                && r.y - 4.0 < y1
                                && r.y + r.height + 4.0 > y0
                        }
                    };
                    if keep {
                        filtered.push(cmd);
                    }
                }
                self.execute_iter(filtered.into_iter());
                self.frame_cleared = false;
                return;
            }
        }
        if self.try_execute_banded(commands) {
            return;
        }
        self.execute_iter(commands.iter());
        self.frame_cleared = false;
    }

    fn begin_frame(&mut self) {
        self.reset_layers();
        self.damage_mask = None;
        self.damage_dirty = None;
        self.damage_rects.clear();
        self.clip_pure_damage = false;
        self.reset_clip_mask();
        self.pixmap.data_mut().fill(0);
        self.frame_cleared = true;
        self.transform_stack.clear();
        self.reset_frame_stats();
    }

    fn begin_frame_opaque(&mut self) {
        // The caller guarantees the surface is fully covered by an opaque
        // draw, so the clear is redundant: one full-surface pass saved.
        self.reset_layers();
        self.damage_mask = None;
        self.damage_dirty = None;
        self.damage_rects.clear();
        self.clip_pure_damage = false;
        self.reset_clip_mask();
        self.frame_cleared = false;
        self.transform_stack.clear();
        self.reset_frame_stats();
    }

    fn end_frame(&mut self) {
        self.frame_timing.rect_us = Self::ns_to_us(self.rect_ns);
        self.frame_timing.border_us = Self::ns_to_us(self.border_ns);
        self.frame_timing.text_shape_us = Self::ns_to_us(self.text_shape_ns);
        self.frame_timing.swash_us = Self::ns_to_us(self.swash_ns);
        self.frame_timing.blit_us = Self::ns_to_us(self.blit_ns);
        self.frame_timing.glyph_count = self.glyph_count;
        self.frame_timing.swash_calls = self.swash_calls;
        self.frame_timing.unique_cache_keys = self.unique_cache_keys;
        self.frame_timing.clip_commands = self.clip_commands;
        self.frame_timing.cache_hits = self.cache_hits;
        self.frame_timing.cache_misses = self.cache_misses;
        self.frame_timing.l1_hits = self.l1_hits;
        self.frame_timing.l1_misses = self.l1_misses;
        self.frame_timing.glyph_cache_entries = self.glyph_cache.len();
        self.frame_timing.glyph_cache_bytes = self.glyph_cache_bytes;
        self.frame_timing.shape_cache_entries = self.shape_cache.len();
        self.frame_timing.shape_cache_bytes = self.shape_cache.bytes();
        self.frame_timing.dropped_images = self.dropped_images;
        self.frame_timing.glyph_misses = self.glyph_misses;
        self.frame_timing.shape_calls = self.shape_calls;
        self.frame_timing.shape_hits = self.frame_timing.layout_cache_hits;
        self.frame_timing.layout_calls =
            self.frame_timing.layout_cache_hits + self.frame_timing.layout_cache_misses;
        self.frame_timing.layout_hits = self.frame_timing.layout_cache_hits;
        self.frame_timing.raster_calls = self.swash_calls as u64;
        self.frame_timing.blit_calls = self.blit_calls;
        self.frame_timing.cache_evictions = self.cache_evictions;
        let reg_now = bitras_core::image_store::registrations_total();
        let evi_now = bitras_core::image_store::store_evictions_total();
        self.frame_timing.registrations = reg_now.saturating_sub(self.prev_registrations);
        self.frame_timing.store_evictions = evi_now.saturating_sub(self.prev_store_evictions);
        self.prev_registrations = reg_now;
        self.prev_store_evictions = evi_now;
    }

    fn resize(&mut self, width: u32, height: u32) {
        // F-150 audit: old-size layer/mask surfaces and damage
        // masks must not survive a resize (stale-size pixmaps
        // would be restored by later pops).
        self.reset_layers();
        self.damage_mask = None;
        self.damage_dirty = None;
        self.damage_rects.clear();
        self.clip_pure_damage = false;
        // Retained surfaces are sized to the old surface; drop them
        // instead of holding stale-size buffers until reuse.
        self.surface_pool.clear();
        if let Some(new_pixmap) = sk::Pixmap::new(width.max(1), height.max(1)) {
            self.pixmap = new_pixmap;
            self.frame_cleared = true;
            // Masks are sized to the surface; a resized surface invalidates
            // both the active mask and the recycled buffer.
            self.clip_mask = None;
            self.clip_dirty = None;
            self.clip_buffer = None;
            self.clip_scratch = None;
            // P1b members are sized to the old surface; drop them
            // now instead of retaining stale pixmaps until the
            // next banded frame notices the mismatch.
            self.band_pool.clear();
            // Sized to the old surface (hashes include dims, but drop
            // the large pyramids instead of retaining them).
            self.phys_backdrop_cache.clear();
        }
    }

    fn surface_size(&self) -> (u32, u32) {
        (self.pixmap.width(), self.pixmap.height())
    }

    fn pixels(&self) -> (u32, u32, Vec<u8>) {
        (
            self.pixmap.width(),
            self.pixmap.height(),
            self.pixmap.data().to_vec(),
        )
    }
}

mod band;
mod images;

use images::{crop_uv_rect, uv_is_full, ImageSource};

use band::path_crosses_band_boundary;

impl SoftwareBackend {
    /// Shared dispatch loop: the serial path iterates the whole
    /// slice; banded execution iterates a band-filtered index set
    /// (multithreading plan P3) through the same code.
    fn execute_iter<'a>(&mut self, cmds: impl Iterator<Item = &'a RenderCommand>) {
        for cmd in cmds {
            match cmd {
                RenderCommand::FillRect {
                    rect,
                    color,
                    border_radius,
                } => {
                    let t = self.profile_now();
                    self.fill_rect_impl(*rect, *color, *border_radius);
                    self.rect_ns += Self::profile_ns(t);
                }
                RenderCommand::FillGradient {
                    rect,
                    gradient,
                    border_radius,
                } => {
                    let t = self.profile_now();
                    self.fill_gradient_impl(*rect, gradient, *border_radius);
                    self.rect_ns += Self::profile_ns(t);
                }
                RenderCommand::FillGradientTransformed {
                    rect,
                    gradient,
                    border_radius,
                    transform,
                } => {
                    let t = self.profile_now();
                    self.fill_gradient_transformed_impl(
                        *rect,
                        gradient,
                        *border_radius,
                        *transform,
                    );
                    self.rect_ns += Self::profile_ns(t);
                }
                RenderCommand::StrokeRect {
                    rect,
                    color,
                    width,
                    border_radius,
                } => {
                    let t = self.profile_now();
                    self.stroke_rect_impl(*rect, *color, *width, *border_radius);
                    self.border_ns += Self::profile_ns(t);
                }
                RenderCommand::DrawTextRun {
                    text,
                    rect,
                    font,
                    font_size,
                    color,
                    horizontal_align,
                    vertical_align,
                    direction,
                    line_height,
                    wrapping,
                    letter_spacing,
                    ellipsize,
                    spans,
                    fill_gradient,
                    sdf,
                    hinting,
                    pattern_fill,
                } => {
                    self.draw_text_run_impl(
                        text,
                        *rect,
                        font,
                        *font_size,
                        *color,
                        *horizontal_align,
                        *vertical_align,
                        *direction,
                        *line_height,
                        *wrapping,
                        *letter_spacing,
                        *ellipsize,
                        spans,
                        fill_gradient.as_ref(),
                        *sdf,
                        *hinting,
                        *pattern_fill,
                        None,
                    );
                }
                // F-131: text on a path (per-glyph arc placement).
                RenderCommand::DrawTextRunOnPath {
                    text,
                    rect,
                    font,
                    font_size,
                    color,
                    path,
                    start_offset,
                    right_side,
                } => {
                    self.draw_text_run_impl(
                        text,
                        *rect,
                        font,
                        *font_size,
                        *color,
                        bitras_core::scene::TextAlign::Left,
                        bitras_core::scene::VerticalAlign::Baseline,
                        bitras_core::scene::TextDirection::Auto,
                        None,
                        bitras_core::scene::TextWrap::None,
                        0.0,
                        bitras_core::scene::EllipsizeMode::Off,
                        &[],
                        None,
                        false,
                        bitras_core::scene::TextHinting::Default,
                        None,
                        Some((path, *start_offset, *right_side)),
                    );
                }
                RenderCommand::DrawShadow { rect, shadow } => {
                    let t = self.profile_now();
                    let (sr, sg, sb, sa) = shadow.color.to_rgba8();
                    let radius = (shadow.blur_radius.ceil() as u32).min(64);

                    if radius == 0 || sa == 0 {
                        // Fast path: no blur, render solid shadow rect
                        if sa > 0 {
                            let c = sk::Color::from_rgba8(sr, sg, sb, sa);
                            let mut paint = sk::Paint::default();
                            paint.set_color(c);
                            paint.anti_alias = true;
                            if let Some(r) =
                                sk::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height)
                            {
                                self.pixmap.fill_rect(
                                    r,
                                    &paint,
                                    sk::Transform::identity(),
                                    self.clip_mask.as_ref(),
                                );
                            }
                        }
                    } else if rect.width.is_finite() && rect.height.is_finite() {
                        // Gaussian blur shadow: allocate temp pixmap with blur padding
                        // P20: checked extent math (ceil saturates to
                        // u32::MAX for huge widths; +pad*2 must not wrap).
                        let pad = radius;
                        let tw = (rect.width.ceil() as u32).checked_add(pad * 2);
                        let th = (rect.height.ceil() as u32).checked_add(pad * 2);
                        if let (Some(tw), Some(th)) = (tw, th) {
                            if tw > 0 && th > 0 && tw < 4096 && th < 4096 {
                                // G36: the blurred shadow is a pure function of
                                // (tw, th, radius, color, style) -- cache it (F-067).
                                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                                tw.hash(&mut hasher);
                                th.hash(&mut hasher);
                                radius.hash(&mut hasher);
                                (sr as u32).hash(&mut hasher);
                                (sg as u32).hash(&mut hasher);
                                (sb as u32).hash(&mut hasher);
                                (sa as u32).hash(&mut hasher);
                                std::mem::discriminant(&shadow.style).hash(&mut hasher);
                                // P15: the fill uses the fractional rect, so
                                // 10.2 and 10.8 (same ceil) must not collide.
                                rect.width.to_bits().hash(&mut hasher);
                                rect.height.to_bits().hash(&mut hasher);
                                let shadow_key = hasher.finish();

                                if self.shadow_cache.contains_key(&shadow_key) {
                                    self.shadow_cache_seq += 1;
                                    let seq = self.shadow_cache_seq;
                                    self.shadow_cache_last_used.insert(shadow_key, seq);
                                }
                                let shadow_pm = if let Some(cached) =
                                    self.shadow_cache.get(&shadow_key).cloned()
                                {
                                    cached
                                } else {
                                    let (mut s, mut b) =
                                        match (sk::Pixmap::new(tw, th), sk::Pixmap::new(tw, th)) {
                                            (Some(s), Some(b)) => (s, b),
                                            _ => {
                                                self.border_ns += Self::profile_ns(t);
                                                continue;
                                            }
                                        };
                                    let fill_rect = sk::Rect::from_xywh(
                                        pad as f32,
                                        pad as f32,
                                        rect.width,
                                        rect.height,
                                    );
                                    if let Some(fr) = fill_rect {
                                        let mut paint = sk::Paint::default();
                                        paint.set_color(sk::Color::from_rgba8(sr, sg, sb, sa));
                                        s.fill_rect(fr, &paint, sk::Transform::identity(), None);
                                    }
                                    let r = radius as i32;
                                    let w = tw as i32;
                                    let h = th as i32;
                                    let sigma = (radius as f64) * 0.5;
                                    let sigma = sigma.max(1.0);
                                    let two_sigma_sq = 2.0 * sigma * sigma;

                                    let mut weights = Vec::with_capacity((2 * r + 1) as usize);
                                    let mut weight_sum = 0.0f64;
                                    for k in -r..=r {
                                        let fk = k as f64;
                                        let wt = (-(fk * fk) / two_sigma_sq).exp();
                                        weights.push(wt);
                                        weight_sum += wt;
                                    }
                                    for wt in weights.iter_mut() {
                                        *wt /= weight_sum;
                                    }

                                    // Horizontal pass: shadow_pm -> blur_pm
                                    // F-093 (#61): row-parallel over a src snapshot.
                                    {
                                        let src = s.data().to_vec();
                                        let mut dst = vec![0u8; src.len()];
                                        let row_bytes = w as usize * 4;
                                        crate::blur::for_each_row_chunk(
                                            &mut dst,
                                            row_bytes,
                                            h.max(0) as usize,
                                            |chunk, y0| {
                                                let rows = chunk.len() / row_bytes;
                                                for ly in 0..rows {
                                                    let y = y0 as i32 + ly as i32;
                                                    for x in 0..w {
                                                        let mut acc_r = 0.0f64;
                                                        let mut acc_g = 0.0f64;
                                                        let mut acc_b = 0.0f64;
                                                        let mut acc_a = 0.0f64;
                                                        for (i, k) in (-r..=r).enumerate() {
                                                            let sx = (x + k).clamp(0, w - 1);
                                                            let idx = (y * w + sx) as usize * 4;
                                                            let wt = weights[i];
                                                            acc_a += src[idx + 3] as f64 * wt;
                                                            acc_r += src[idx] as f64 * wt;
                                                            acc_g += src[idx + 1] as f64 * wt;
                                                            acc_b += src[idx + 2] as f64 * wt;
                                                        }
                                                        let idx =
                                                            (ly * w as usize + x as usize) * 4;
                                                        chunk[idx] = acc_r.round().min(255.0) as u8;
                                                        chunk[idx + 1] =
                                                            acc_g.round().min(255.0) as u8;
                                                        chunk[idx + 2] =
                                                            acc_b.round().min(255.0) as u8;
                                                        chunk[idx + 3] =
                                                            acc_a.round().min(255.0) as u8;
                                                    }
                                                }
                                            },
                                        );
                                        b.data_mut().copy_from_slice(&dst);
                                    }

                                    // Vertical pass: blur_pm -> shadow_pm
                                    {
                                        let src = b.data().to_vec();
                                        let mut dst = vec![0u8; src.len()];
                                        let row_bytes = w as usize * 4;
                                        crate::blur::for_each_row_chunk(
                                            &mut dst,
                                            row_bytes,
                                            h.max(0) as usize,
                                            |chunk, y0| {
                                                let rows = chunk.len() / row_bytes;
                                                for ly in 0..rows {
                                                    let y = y0 as i32 + ly as i32;
                                                    for x in 0..w {
                                                        let mut acc_r = 0.0f64;
                                                        let mut acc_g = 0.0f64;
                                                        let mut acc_b = 0.0f64;
                                                        let mut acc_a = 0.0f64;
                                                        for (i, k) in (-r..=r).enumerate() {
                                                            let sy = (y + k).clamp(0, h - 1);
                                                            let idx = (sy * w + x) as usize * 4;
                                                            let wt = weights[i];
                                                            acc_a += src[idx + 3] as f64 * wt;
                                                            acc_r += src[idx] as f64 * wt;
                                                            acc_g += src[idx + 1] as f64 * wt;
                                                            acc_b += src[idx + 2] as f64 * wt;
                                                        }
                                                        let idx =
                                                            (ly * w as usize + x as usize) * 4;
                                                        chunk[idx] = acc_r.round().min(255.0) as u8;
                                                        chunk[idx + 1] =
                                                            acc_g.round().min(255.0) as u8;
                                                        chunk[idx + 2] =
                                                            acc_b.round().min(255.0) as u8;
                                                        chunk[idx + 3] =
                                                            acc_a.round().min(255.0) as u8;
                                                    }
                                                }
                                            },
                                        );
                                        s.data_mut().copy_from_slice(&dst);
                                    }
                                    self.insert_shadow_cache(shadow_key, s.clone());
                                    s
                                };

                                // F-067: apply mask style to the blurred field
                                // (cached pixmaps stay Normal; styled copies
                                // are adjusted per draw).
                                let shadow_pm_owned;
                                let shadow_pm_ref = &shadow_pm;
                                let shadow_pm = if shadow.style
                                    == bitras_core::scene::MaskStyle::Normal
                                {
                                    shadow_pm_ref
                                } else {
                                    let mut styled = shadow_pm.clone();
                                    let data = styled.data_mut();
                                    let (pw2, ph2) = (tw as usize, th as usize);
                                    for y in 0..ph2 {
                                        for x in 0..pw2 {
                                            let idx = (y * pw2 + x) * 4;
                                            let inside = x >= pad as usize
                                                && x < pad as usize + rect.width.ceil() as usize
                                                && y >= pad as usize
                                                && y < pad as usize + rect.height.ceil() as usize;
                                            match shadow.style {
                                                bitras_core::scene::MaskStyle::Outer => {
                                                    if inside {
                                                        data[idx] = sr;
                                                        data[idx + 1] = sg;
                                                        data[idx + 2] = sb;
                                                        data[idx + 3] = 255;
                                                    }
                                                }
                                                bitras_core::scene::MaskStyle::Inner => {
                                                    if !inside {
                                                        data[idx] = 0;
                                                        data[idx + 1] = 0;
                                                        data[idx + 2] = 0;
                                                        data[idx + 3] = 0;
                                                    }
                                                }
                                                bitras_core::scene::MaskStyle::Solid => {
                                                    if inside {
                                                        data[idx] = sr;
                                                        data[idx + 1] = sg;
                                                        data[idx + 2] = sb;
                                                        data[idx + 3] = 255;
                                                    }
                                                }
                                                bitras_core::scene::MaskStyle::Normal => {}
                                            }
                                        }
                                    }
                                    shadow_pm_owned = styled;
                                    &shadow_pm_owned
                                };

                                // Composite blurred shadow onto main pixmap
                                self.pixmap.draw_pixmap(
                                    (rect.x.ceil() as i32) - pad as i32,
                                    (rect.y.ceil() as i32) - pad as i32,
                                    shadow_pm.as_ref(),
                                    &sk::PixmapPaint::default(),
                                    sk::Transform::identity(),
                                    self.clip_mask.as_ref(),
                                );
                            }
                        }
                    }
                    self.border_ns += Self::profile_ns(t);
                }
                RenderCommand::DrawGlass {
                    rect,
                    blur_radius,
                    tint,
                    border_radius,
                } => {
                    let t = self.profile_now();
                    self.draw_glass_impl(*rect, *blur_radius, *tint, *border_radius);
                    self.rect_ns += Self::profile_ns(t);
                }
                RenderCommand::DrawLitGlass {
                    rect,
                    blur_radius,
                    tint,
                    border_radius,
                    optics,
                    fluence_grid,
                    glass_lights,
                } => {
                    let t = self.profile_now();
                    self.draw_lit_glass_impl(
                        *rect,
                        *blur_radius,
                        *tint,
                        *border_radius,
                        optics,
                        fluence_grid.as_ref(),
                        glass_lights,
                    );
                    self.rect_ns += Self::profile_ns(t);
                }
                // F-123: custom WGSL shaders cannot execute on the
                // software backend (documented fallback): skipped
                // with a once-warning (F-134, F-11).
                RenderCommand::DrawCustomShader { .. } => {
                    static WARNED: std::sync::Once = std::sync::Once::new();
                    WARNED.call_once(|| {
                        bitras_core::bitras_warn!("[bitras/software] DrawCustomShader skipped (no WGSL execution on software backend)");
                    });
                }
                // F-064: general backdrop filter (no tint/fresnel).
                RenderCommand::BackdropFilter {
                    rect,
                    blur_radius,
                    border_radius,
                } => {
                    let t = self.profile_now();
                    self.backdrop_filter_impl(*rect, *blur_radius, *border_radius);
                    self.rect_ns += Self::profile_ns(t);
                }
                RenderCommand::DrawImage {
                    rect,
                    handle,
                    opacity,
                    rotation,
                    filter,
                    uv_rect,
                } => {
                    let id = handle.0;
                    // The global image store is protected by a Mutex.
                    // D19: lookup marks the entry as recently used so LRU
                    // eviction keeps images that are actually displayed.
                    //
                    // F-197: `get_image` clones the whole RGBA buffer, so a
                    // steady UI paid one copy per image per frame. The decoded
                    // pixmap is cached per id (ids are unique and store
                    // entries have no mutation API) and the store is only
                    // asked for dimensions to prove the handle is still live.
                    // Cropped or mipmapped draws build a derived pixmap for
                    // that frame and leave the full image cached.
                    let full_uv = uv_is_full(*uv_rect);
                    let cached = full_uv && self.image_pixmaps.contains_key(&id);
                    let src: ImageSource<'_>;
                    let (src_w, src_h);
                    if cached {
                        if image_store::get_image_dims(id).is_none() {
                            // Evicted or unregistered: forget the stale copy
                            // and report the same drop as a store miss.
                            self.drop_image_pixmap(id);
                            self.dropped_images += 1;
                            continue;
                        }
                        self.touch_image_pixmap(id);
                        let pm = self.image_pixmaps.get(&id).expect("cache hit");
                        src_w = pm.width();
                        src_h = pm.height();
                        src = ImageSource::Cached(pm);
                    } else {
                        let Some((img_w, img_h, pixels)) = image_store::get_image(id) else {
                            self.dropped_images += 1;
                            continue;
                        };
                        // F-069: UV subrect -- crop the source pixels
                        // (reversed ranges mirror) before rasterizing.
                        let (w, h, cropped) = match crop_uv_rect(pixels, img_w, img_h, *uv_rect) {
                            Some(v) => v,
                            None => {
                                self.dropped_images += 1;
                                continue;
                            }
                        };
                        let Some(size) = sk::IntSize::from_wh(w, h) else {
                            self.dropped_images += 1;
                            continue;
                        };
                        let Some(img) = sk::Pixmap::from_vec(cropped, size) else {
                            self.dropped_images += 1;
                            continue;
                        };
                        src_w = w;
                        src_h = h;
                        src = ImageSource::Owned(img);
                    }
                    // `rect` is the destination rectangle (see
                    // RenderCommand::DrawImage), not an anchor: scale the
                    // source into it. Non-positive / non-finite
                    // destinations draw nothing.
                    if !rect.width.is_finite()
                        || !rect.height.is_finite()
                        || rect.width <= 0.0
                        || rect.height <= 0.0
                    {
                        self.dropped_images += 1;
                        continue;
                    }
                    // F-072: mipmapped minification -- box-prefilter
                    // the (cropped) source to the destination size
                    // (pre-transform approximation of the LOD tiny-skia
                    // has no mipmap sampler for).
                    let scaled = if matches!(filter, bitras_core::scene::ImageFilter::MipMap) {
                        // Never prefilter-enlarge a dimension: a dest rect
                        // wider/taller than the source must not allocate a
                        // huge intermediate pixmap (bound to source size).
                        let dw = (rect.width.round() as u32).max(1).min(src_w);
                        let dh = (rect.height.round() as u32).max(1).min(src_h);
                        if src_w > dw || src_h > dh {
                            let small = bitras_core::image_store::downscale_rgba8_box(
                                src.pixmap().data(),
                                src_w,
                                src_h,
                                dw,
                                dh,
                            );
                            sk::IntSize::from_wh(dw, dh)
                                .and_then(|s| sk::Pixmap::from_vec(small, s))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let (draw_w, draw_h) = match &scaled {
                        Some(p) => (p.width(), p.height()),
                        None => (src_w, src_h),
                    };
                    let paint = sk::PixmapPaint {
                        opacity: opacity.clamp(0.0, 1.0),
                        // F-008: honor iced's filter_method instead of
                        // forcing bilinear on every image. F-072:
                        // MipMap prefilters above, then samples bilinear.
                        quality: match filter {
                            bitras_core::scene::ImageFilter::Nearest => sk::FilterQuality::Nearest,
                            bitras_core::scene::ImageFilter::Bilinear
                            | bitras_core::scene::ImageFilter::MipMap => {
                                sk::FilterQuality::Bilinear
                            }
                            // F-077: tiny-skia bicubic (Catmull-Rom family).
                            bitras_core::scene::ImageFilter::Bicubic => sk::FilterQuality::Bicubic,
                        },
                        ..Default::default()
                    };
                    // Image space -> destination: scale first, then
                    // translate to the rect origin (pre_scale applies
                    // before the translation).
                    let dest = sk::Transform::from_translate(rect.x, rect.y)
                        .pre_scale(rect.width / draw_w as f32, rect.height / draw_h as f32);
                    // F-008: rotate about the destination center after
                    // the local mapping (tiny-skia reference:
                    // `post_rotate_at` on the physical bounds center).
                    let dest = if rotation.is_finite() && rotation.abs() > f32::EPSILON {
                        let cx = rect.x + rect.width * 0.5;
                        let cy = rect.y + rect.height * 0.5;
                        sk::Transform::from_rotate_at(rotation.to_degrees(), cx, cy)
                            .pre_concat(dest)
                    } else {
                        dest
                    };
                    // D5: active node matrix applies after the local
                    // image-space -> destination mapping.
                    let transform = match self.active_transform() {
                        Some(active) => active.pre_concat(dest),
                        None => dest,
                    };
                    {
                        let img = scaled.as_ref().unwrap_or_else(|| src.pixmap());
                        self.pixmap.draw_pixmap(
                            0,
                            0,
                            img.as_ref(),
                            &paint,
                            transform,
                            self.clip_mask.as_ref(),
                        );
                    }
                    // F-197: keep the untouched full-size pixmap; a scaled
                    // or cropped variant is per-draw only.
                    if full_uv {
                        if let ImageSource::Owned(pm) = src {
                            self.cache_image_pixmap(id, pm);
                        }
                    }
                }
                RenderCommand::FillPath { path, color, rule } => {
                    let t = self.profile_now();
                    self.fill_path_impl(path, *color, *rule);
                    self.rect_ns += Self::profile_ns(t);
                }
                RenderCommand::StrokePath { path, stroke } => {
                    let t = self.profile_now();
                    self.stroke_path_impl(path, stroke);
                    self.border_ns += Self::profile_ns(t);
                }
                RenderCommand::DrawSvg {
                    rect,
                    document,
                    rotation,
                } => {
                    let t = self.profile_now();
                    self.draw_svg_cached(rect, document, *rotation);
                    self.rect_ns += Self::profile_ns(t);
                }
                RenderCommand::SetClipPath { path, rule, op } => {
                    self.set_clip_path_impl_op(path, *rule, *op);
                }
                RenderCommand::ResetClipPath => {
                    self.reset_clip_mask();
                }
                RenderCommand::PushTransform { matrix } => {
                    self.push_transform(*matrix);
                }
                RenderCommand::PopTransform => {
                    self.transform_stack.pop();
                }
                RenderCommand::PushLayer {
                    opacity,
                    blend,
                    blur,
                    offset,
                    morphology,
                    convolve,
                    turbulence,
                    displacement,
                    lighting,
                    mask_style,
                    rect,
                } => {
                    self.push_layer(
                        *opacity,
                        *blend,
                        *blur,
                        *offset,
                        *morphology,
                        *convolve,
                        *turbulence,
                        *displacement,
                        *lighting,
                        *mask_style,
                        *rect,
                    );
                }
                RenderCommand::PopLayer => {
                    self.pop_layer();
                }
                // F-124: named surfaces (filter-graph execution).
                RenderCommand::PushSurface { slot } => {
                    self.push_surface(*slot);
                }
                RenderCommand::PopSurface => {
                    self.pop_surface();
                }
                RenderCommand::DrawSurface { slot } => {
                    self.draw_surface(*slot);
                }
                RenderCommand::PushMask { alpha } => {
                    self.push_mask(*alpha);
                }
                RenderCommand::PopMask => {
                    self.pop_mask();
                }
            }
        }
    }
}

impl SoftwareBackend {
    /// Reset the per-frame timing/counter accumulators. The glyph caches
    /// survive across frames (G9), bounded by their byte budgets.
    fn reset_frame_stats(&mut self) {
        self.swash_calls = 0;
        self.cache_hits = 0;
        self.cache_misses = 0;
        self.l1_hits = 0;
        self.l1_misses = 0;
        self.rect_ns = 0;
        self.border_ns = 0;
        self.text_shape_ns = 0;
        self.swash_ns = 0;
        self.blit_ns = 0;
        self.glyph_count = 0;
        self.unique_cache_keys = 0;
        self.clip_commands = 0;
        self.dropped_images = 0;
        self.glyph_misses = 0;
        self.shape_calls = 0;
        self.blit_calls = 0;
        self.cache_evictions = 0;
        self.reset_clip_mask();
    }

    /// F-112 (#61 remainder): parallel horizontal banding for
    /// large frames (tiny-skia #118 direction). Opt-in since F-198:
    /// the default path never pays for the per-band stream copies.
    /// Each band replays the stream translated by -band_y on its own
    /// backend in a scoped thread, then blits its rows into the main
    /// pixmap. Restricted to streams without full-surface operations
    /// (isolated layers, masks, glass/backdrop, shadows) where
    /// band-edge halos would seam. Band backends are pooled across
    /// frames (P1b) so their caches stay warm; the main backend's
    /// caches stay untouched. Returns false when ineligible
    /// (caller runs the plain path).
    pub(crate) fn try_execute_banded(&mut self, commands: &[RenderCommand]) -> bool {
        if !self.banding
            || self.banding_active
            || self.damage_mask.is_some()
            || !self.transform_stack.is_empty()
            || !self.layer_stack.is_empty()
        {
            return false;
        }
        let (w, h) = (self.pixmap.width(), self.pixmap.height());
        if h < 512 || u64::from(w) * u64::from(h) < 256_000 {
            return false;
        }
        if commands.iter().any(|c| {
            matches!(
                c,
                RenderCommand::PushLayer { .. }
                    | RenderCommand::PopLayer
                    | RenderCommand::PushMask { .. }
                    | RenderCommand::PopMask
                    | RenderCommand::DrawGlass { .. }
                    | RenderCommand::DrawLitGlass { .. }
                    | RenderCommand::PushSurface { .. }
                    | RenderCommand::DrawCustomShader { .. }
                    | RenderCommand::BackdropFilter { .. }
                    | RenderCommand::DrawShadow { .. }
                    // P3 oracle findings: tiny-skia image filtering
                    // is destination-height sensitive at band-edge
                    // rows (measured: boundary-row pixels differ at
                    // rotation 0 and 0.6 alike), and SVG content may
                    // overflow its destination rect unboundedly
                    // (measured: overflow strip lost at band edges).
                    // Images and SVGs stay serial under banding.
                    | RenderCommand::DrawImage { .. }
                    | RenderCommand::DrawSvg { .. }
                    // On-path glyphs rise ~1em above the path, past
                    // the font*0.5 bounds pad (measured: ascender
                    // rows lost at a band boundary). Rare; serial.
                    | RenderCommand::DrawTextRunOnPath { .. }
            )
        }) {
            return false;
        }
        // F-238: the shared-stream replay (origin + translate, no
        // clone) is safe unless text pattern fills sample in device
        // space; those keep the clone+translate replay.
        let shared_ok = !commands.iter().any(|c| {
            matches!(
                c,
                RenderCommand::DrawTextRun {
                    pattern_fill: Some(_),
                    ..
                }
            )
        });
        // P3/F-245 (multithreading plan): size bands to the available
        // parallelism so no band carries a disproportionate share
        // (fixed 256px bands split unevenly, e.g. 256+64 on 320px).
        // A 64px floor keeps tiny surfaces from spawning hundreds
        // of threads; one core yields a single band -> ineligible.
        // Band-count sweep (isolated tree, 288k/720p/1080p x
        // geom/full): 2 bands never beat serial, 3-4 are best-or-
        // tied, 6-8 gain nothing over 4 while spawn cost grows
        // (77us@2T, 124us@4T, 297us@8T measured). Hence: below 3
        // cores stay serial, cap bands at 4.
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1) as u32;
        let bands = if cores >= 3 { cores.min(4) } else { 1 };
        let band_h = h.div_ceil(bands.max(1)).max(64);
        let mut band_specs: Vec<(u32, u32)> = Vec::new();
        let mut y0 = 0u32;
        while y0 < h {
            band_specs.push((y0, band_h.min(h - y0)));
            y0 += band_h;
        }
        if band_specs.len() < 2 {
            return false;
        }
        // Tiny-skia band-edge AA: a diagonal/curved edge crossing a
        // band boundary is clipped there, which perturbs fixed-point
        // edge coverage along the whole clipped edge (tiny-skia
        // #209 class; measured on a star fill: 16 differing bytes
        // far from the boundary). Such FillPath/StrokePath streams
        // stay serial under banding.
        {
            let boundaries: Vec<f32> = band_specs[1..].iter().map(|(y, _)| *y as f32).collect();
            let crosses = commands.iter().any(|c| match c {
                RenderCommand::FillPath { path, .. } => {
                    path_crosses_band_boundary(path, &boundaries, 0.0)
                }
                RenderCommand::StrokePath { path, stroke } => {
                    path_crosses_band_boundary(path, &boundaries, stroke.width * 0.5)
                }
                _ => false,
            });
            if crosses {
                return false;
            }
        }
        // Parallel replay. Any band allocation failure aborts the
        // whole banding attempt before anything was drawn to main.
        // P3: per-command device bounds for band assignment (shared
        // replay only; the clone+translate path keeps full streams).
        let bounds_storage: Option<Vec<Option<Rect>>> = if shared_ok {
            Some(bitras_core::render_graph::command_bounds(commands))
        } else {
            None
        };
        let band_bounds = bounds_storage.as_ref();
        // P1b: pool member i serves band i (size-matched), so warm
        // members are never handed a differently-sized band (that
        // forced a pixmap realloc per frame in the experiment).
        // A member whose size no longer matches (surface resized)
        // is dropped and recreated -- stale-size clip/layer buffers
        // must not survive.
        let mut members: Vec<Option<SoftwareBackend>> = std::mem::take(&mut self.band_pool)
            .into_iter()
            .map(Some)
            .collect();
        members.truncate(band_specs.len());
        members.resize_with(band_specs.len(), || None);
        let results: Option<Vec<(u32, SoftwareBackend)>> = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(band_specs.len());
            for (idx, (band_y, bh)) in band_specs.into_iter().enumerate() {
                let pooled = members[idx].take();
                handles.push(scope.spawn(move || {
                    let mut band = match pooled {
                        Some(b) if b.pixmap.width() == w && b.pixmap.height() == bh => b,
                        _ => SoftwareBackend::new(w, bh)?,
                    };
                    band.banding_active = true;
                    band.banding = false;
                    if shared_ok {
                        // F-238 (eval D-29): replay the SHARED stream
                        // under a translate with origin-local device
                        // fills/clips -- no per-band clone+translate.
                        band.begin_frame();
                        // After begin_frame: it resets origin via reset_layers.
                        band.origin = (0, band_y as i32);
                        band.push_transform([
                            1.0,
                            0.0,
                            0.0,
                            0.0,
                            0.0,
                            1.0,
                            0.0,
                            0.0,
                            0.0,
                            0.0,
                            1.0,
                            0.0,
                            0.0,
                            -(band_y as f32),
                            0.0,
                            1.0,
                        ]);
                        // P3: execute only this band's commands.
                        // Bounds are device-space (core recording
                        // pass); control commands (bounds None) run
                        // in every band so transform/clip stacks
                        // stay balanced. Spanning commands run in
                        // each intersecting band, clipped by the
                        // band pixmap -- the integer origin translate
                        // keeps coverage exact.
                        match band_bounds {
                            Some(bounds) => {
                                let y1 = (band_y + bh) as f32;
                                let y0f = band_y as f32;
                                band.execute_iter(
                                    bounds
                                        .iter()
                                        .enumerate()
                                        .filter_map(|(i, b)| {
                                            let keep = match b {
                                                None => true,
                                                // Non-finite bounds: keep in every
                                                // band (serial semantics) rather
                                                // than dropping the paint.
                                                Some(r)
                                                    if !r.y.is_finite()
                                                        || !r.height.is_finite() =>
                                                {
                                                    true
                                                }
                                                Some(r) => r.y < y1 && r.y + r.height > y0f,
                                            };
                                            keep.then_some(i)
                                        })
                                        .map(|i| &commands[i]),
                                );
                            }
                            None => band.execute(commands),
                        }
                    } else {
                        let mut cmds = commands.to_vec();
                        for c in &mut cmds {
                            c.translate(0.0, -(band_y as f32));
                        }
                        band.begin_frame();
                        band.execute(&cmds);
                    }
                    band.end_frame();
                    Some((band_y, band))
                }));
            }
            let mut out = Vec::with_capacity(handles.len());
            for handle in handles {
                match handle.join().ok().flatten() {
                    Some(pair) => out.push(pair),
                    None => return None,
                }
            }
            Some(out)
        });
        let Some(results) = results else {
            return false;
        };
        for (_band_y, band) in &results {
            self.rect_ns += band.rect_ns;
            self.border_ns += band.border_ns;
            self.text_shape_ns += band.text_shape_ns;
            self.swash_ns += band.swash_ns;
            self.blit_ns += band.blit_ns;
            self.glyph_count += band.glyph_count;
            self.swash_calls += band.swash_calls;
            self.unique_cache_keys += band.unique_cache_keys;
            self.clip_commands += band.clip_commands;
            self.cache_hits += band.cache_hits;
            self.cache_misses += band.cache_misses;
            self.l1_hits += band.l1_hits;
            self.l1_misses += band.l1_misses;
            self.dropped_images += band.dropped_images;
            self.glyph_misses += band.glyph_misses;
            // F-244: layout counters live on frame_timing (bumped
            // during text layout); without aggregation banded
            // frames reported layout_calls=0.
            self.frame_timing.layout_cache_hits += band.frame_timing.layout_cache_hits;
            self.frame_timing.layout_cache_misses += band.frame_timing.layout_cache_misses;
            self.shape_calls += band.shape_calls;
            self.blit_calls += band.blit_calls;
            self.cache_evictions += band.cache_evictions;
        }
        // P1a/F-243 hybrid blit: bands occupy disjoint row ranges.
        // A row memcpy is equivalent to the per-pixel draw_pixmap
        // shader blit (~2.2ms measured on 900x320) ONLY while the
        // main pixmap is still the freshly cleared surface
        // (frame_cleared) and no clip is live. Otherwise -- second
        // execute in a frame (accumulation), execute without
        // begin_frame, opaque/damage begins -- fall back to the
        // accumulation-preserving SourceOver blit.
        if self.clip_mask.is_none() && self.frame_cleared {
            let stride = w as usize * 4;
            let dst = self.pixmap.data_mut();
            for (band_y, band) in &results {
                let src = band.pixmap.data();
                let y0 = *band_y as usize;
                for r in 0..band.pixmap.height() as usize {
                    let d = (y0 + r) * stride;
                    dst[d..d + stride].copy_from_slice(&src[r * stride..(r + 1) * stride]);
                }
            }
        } else {
            for (band_y, band) in &results {
                self.pixmap.draw_pixmap(
                    0,
                    *band_y as i32,
                    band.pixmap.as_ref(),
                    &sk::PixmapPaint::default(),
                    sk::Transform::identity(),
                    self.clip_mask.as_ref(),
                );
            }
        }
        // P1b: park the warm band backends (in band order) for reuse.
        self.band_pool = results.into_iter().map(|(_, band)| band).collect();
        self.frame_cleared = false;
        true
    }
}

impl BackendSurface for SoftwareBackend {
    fn name(&self) -> &'static str {
        "BITRAS Render (Software)"
    }

    fn load_font_data(&mut self, data: &[u8]) {
        SoftwareBackend::load_font_data(self, data);
    }

    fn take_frame_timing(&mut self) -> FrameTiming {
        SoftwareBackend::take_frame_timing(self)
    }

    fn copy_framebuffer(&self, dst: &mut [u8]) -> bool {
        let data = self.pixmap.data();
        if dst.len() != data.len() {
            return false;
        }
        dst.copy_from_slice(data);
        true
    }

    fn copy_framebuffer_bgra(&self, dst: &mut [u8]) -> bool {
        let src = self.pixmap.data();
        if dst.len() != src.len() || !dst.len().is_multiple_of(4) {
            return false;
        }
        // Fused copy + R<->B swap. A u32 view lets LLVM vectorise the bit
        // twiddle; copy-then-swap costs an extra full-surface pass
        // (~5 ms at 3840x2160).
        match (
            bytemuck::try_cast_slice::<u8, u32>(src),
            bytemuck::try_cast_slice_mut::<u8, u32>(dst),
        ) {
            (Ok(src32), Ok(dst32)) => {
                for (d, s) in dst32.iter_mut().zip(src32) {
                    *d = (s & 0xFF00_FF00) | ((s & 0x00FF_0000) >> 16) | ((s & 0x0000_00FF) << 16);
                }
            }
            // Unaligned destination (not produced by the compositor, but the
            // trait is public): fall back to the byte-wise swap.
            _ => {
                for (d, s) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src.as_chunks::<4>().0.iter())
                {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
            }
        }
        true
    }

    /// F-028 partial damage: keep the previous pixmap, confine this
    /// frame's rasterization to the damage rects via a union clip mask
    /// that `ResetClipPath` restores (see `reset_clip_mask`). Falls back
    /// to a cleared full frame if the mask cannot be built.
    fn begin_frame_damage(&mut self, damage: &[Rect]) -> bool {
        self.begin_frame_opaque();
        let mut path = bitras_core::geometry::Path2D::new();
        for r in damage {
            path.add_rect(*r);
        }
        self.set_clip_path_impl(&path, bitras_core::scene::ClipRule::NonZero);
        if self.clip_mask.is_none() {
            self.pixmap.fill(sk::Color::TRANSPARENT);
            return false;
        }
        self.damage_mask = self.clip_mask.clone();
        self.damage_dirty = self.clip_dirty;
        self.damage_rects = damage.to_vec();
        self.clip_pure_damage = true;
        true
    }

    /// Translucent-background damage (iced parity): when the frame
    /// background has alpha < 1 there is no opaque backdrop fill to
    /// cover stale pixels inside the damage, and translucent content
    /// would SourceOver-blend over the previous frame. Zero the
    /// damage rects first; the clipped redraw then rebuilds them
    /// over transparent exactly like a cleared full frame. With an
    /// opaque background the preserved pixels stay (covered anyway).
    fn begin_frame_damage_with_background(
        &mut self,
        damage: &[Rect],
        background_translucent: bool,
    ) -> bool {
        let honored = self.begin_frame_damage(damage);
        if honored && background_translucent {
            let w = self.pixmap.width() as i64;
            let h = self.pixmap.height() as i64;
            let stride = self.pixmap.width() as usize * 4;
            let data = self.pixmap.data_mut();
            for r in damage {
                let x0 = (r.x.floor() as i64).clamp(0, w);
                let y0 = (r.y.floor() as i64).clamp(0, h);
                let x1 = ((r.x + r.width).ceil() as i64).clamp(0, w);
                let y1 = ((r.y + r.height).ceil() as i64).clamp(0, h);
                for y in y0..y1 {
                    let s = y as usize * stride + x0 as usize * 4;
                    data[s..s + (x1 - x0) as usize * 4].fill(0);
                }
            }
        }
        honored
    }

    fn copy_framebuffer_bgra_region(
        &self,
        dst: &mut [u8],
        surface_w: u32,
        _surface_h: u32,
        rect: Rect,
    ) -> bool {
        let src = self.pixmap.data();
        let w = self.pixmap.width() as usize;
        if dst.len() != src.len() || surface_w as usize != w {
            return self.copy_framebuffer_bgra(dst);
        }
        let h = self.pixmap.height() as usize;
        let x0 = (rect.x.floor().max(0.0)) as usize;
        let y0 = (rect.y.floor().max(0.0)) as usize;
        let x1 = ((rect.x + rect.width).ceil().max(0.0) as usize).min(w);
        let y1 = ((rect.y + rect.height).ceil().max(0.0) as usize).min(h);
        for y in y0..y1 {
            let row = y * w * 4;
            for x in x0..x1 {
                let i = row + x * 4;
                dst[i] = src[i + 2];
                dst[i + 1] = src[i + 1];
                dst[i + 2] = src[i];
                dst[i + 3] = src[i + 3];
            }
        }
        true
    }

    fn encode_frame_png(&self) -> Option<Vec<u8>> {
        self.pixmap.encode_png().ok()
    }

    fn new_offscreen(&self, width: u32, height: u32) -> Option<Box<dyn BackendSurface>> {
        SoftwareBackend::new(width, height).map(|b| Box::new(b) as Box<dyn BackendSurface>)
    }
}
