//! Image texture atlas and image rendering for
//! `OpenGLBackend` (split from `lib.rs`, WP-19 pure move).

use super::*;

impl OpenGLBackend {
    /// RGBA8 + mip-chain byte cost for one cached per-image texture.
    fn image_texture_cost(w: u32, h: u32) -> usize {
        (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            .map(|base| base.saturating_add(base / 3))
            .unwrap_or(usize::MAX)
    }

    /// Drop cached textures whose store ids no longer exist and prune stale
    /// atlas-map references. Keeps cache bytes truthful across store evictions
    /// and unregister/scope-clear churn (#12/#13).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn prune_image_caches(&mut self) {
        let stale: Vec<u64> = self
            .image_textures
            .keys()
            .copied()
            .filter(|id| image_store::get_image_dims(*id).is_none())
            .collect();
        for id in stale {
            if let Some((tex, _, bytes)) = self.image_textures.remove(&id) {
                self.gl.delete_texture(tex);
                self.image_texture_bytes = self.image_texture_bytes.saturating_sub(bytes);
            }
        }
        self.image_atlas_map
            .retain(|id, _| image_store::get_image_dims(*id).is_some());
    }

    /// Legacy per-image texture (cache + upload) with liveness checks and a
    /// byte-budgeted LRU cache.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    unsafe fn legacy_image_texture(&mut self, id: u64) -> Option<glow::Texture> {
        // Liveness before any cache hit: once the store drops an id, cached
        // pixels are stale and must not render (#12).
        image_store::get_image_dims(id)?;
        if let Some(entry) = self.image_textures.get_mut(&id) {
            self.image_texture_tick = self.image_texture_tick.wrapping_add(1);
            entry.1 = self.image_texture_tick;
            return Some(entry.0);
        }
        self.prune_image_caches();
        let (w, h, pixels) = image_store::get_image(id)?;
        let tex = match self.gl.create_texture() {
            Ok(t) => t,
            Err(e) => {
                bitras_core::bitras_warn!("bitras/opengl: image texture creation failed: {e}");
                return None;
            }
        };
        self.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        self.gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR as i32,
        );
        self.gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
        self.gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        self.gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        self.gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA as i32,
            w as i32,
            h as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(pixels.as_slice())),
        );
        self.gl.generate_mipmap(glow::TEXTURE_2D);
        self.gl.bind_texture(glow::TEXTURE_2D, None);

        // LRU byte budget: evict least-recently-used textures until the new
        // entry fits instead of accumulating untracked GPU memory (#13).
        let bytes = Self::image_texture_cost(w, h);
        while !self.image_textures.is_empty()
            && self.image_texture_bytes.saturating_add(bytes) > crate::IMAGE_TEXTURE_CACHE_MAX_BYTES
        {
            let Some((&victim_id, _)) = self
                .image_textures
                .iter()
                .min_by_key(|(_, (_, tick, _))| *tick)
            else {
                break;
            };
            if let Some((old_tex, _, old_bytes)) = self.image_textures.remove(&victim_id) {
                self.gl.delete_texture(old_tex);
                self.image_texture_bytes = self.image_texture_bytes.saturating_sub(old_bytes);
            }
        }
        self.image_texture_tick = self.image_texture_tick.wrapping_add(1);
        let tick = self.image_texture_tick;
        self.image_textures.insert(id, (tex, tick, bytes));
        self.image_texture_bytes = self.image_texture_bytes.saturating_add(bytes);
        Some(tex)
    }

    /// F-086 (#62): atlas texture + remapped UVs for one store
    /// image. Resets the atlas generation when packing fills up
    /// (safe mid-frame: image draws flush synchronously).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    unsafe fn atlas_image_texture(
        &mut self,
        id: u64,
        uv_rect: [f32; 4],
    ) -> Option<(glow::Texture, [f32; 4])> {
        const ATLAS: u32 = 2048;
        // Half-texel inset: uv 0/1 land on first/last texel centers so
        // LINEAR sampling never bleeds into neighboring atlas cells.
        let remap = |ax: u32, ay: u32, iw: u32, ih: u32| -> [f32; 4] {
            [
                (ax as f32 + 0.5 + uv_rect[0] * (iw as f32 - 1.0).max(0.0)) / ATLAS as f32,
                (ay as f32 + 0.5 + uv_rect[1] * (ih as f32 - 1.0).max(0.0)) / ATLAS as f32,
                (ax as f32 + 0.5 + uv_rect[2] * (iw as f32 - 1.0).max(0.0)) / ATLAS as f32,
                (ay as f32 + 0.5 + uv_rect[3] * (ih as f32 - 1.0).max(0.0)) / ATLAS as f32,
            ]
        };
        if let Some(&(slot, ax, ay, iw, ih)) = self.image_atlas_map.get(&id) {
            // Liveness before the atlas-map cache hit (#12): a stale id must
            // not resolve to old atlas pixels after unregister/eviction.
            if image_store::get_image_dims(id).is_none() {
                self.image_atlas_map.remove(&id);
                return None;
            }
            self.image_atlas_tick += 1;
            let tick = self.image_atlas_tick;
            if let Some(Some((_, _, t))) = self.image_atlases.get_mut(slot) {
                *t = tick;
            }
            let tex = self
                .image_atlases
                .get(slot)
                .and_then(|o| o.as_ref())
                .map(|e| e.0)?;
            return Some((tex, remap(ax, ay, iw, ih)));
        }
        let (w, h, pixels) = image_store::get_image(id)?;
        if w > ATLAS || h > ATLAS {
            return None;
        }
        // F-129: try occupied atlases (hot first), then grow, then
        // evict the least-recently-used atlas whole.
        const MAX_ATLASES: usize = 4;
        let mut order: Vec<usize> = (0..self.image_atlases.len()).collect();
        order.sort_by_key(|&s| {
            std::cmp::Reverse(self.image_atlases[s].as_ref().map(|e| e.2).unwrap_or(0))
        });
        let mut placement: Option<(usize, u32, u32)> = None;
        for slot in order {
            if let Some(Some((_, packer, _))) = self.image_atlases.get_mut(slot) {
                let saved = *packer;
                if let Some(pos) = packer.pack(w, h) {
                    placement = Some((slot, pos.0, pos.1));
                    break;
                }
                *packer = saved;
            }
        }
        if placement.is_none() {
            // Free slot or LRU eviction.
            let reuse = if self.image_atlases.len() < MAX_ATLASES {
                let slot = self.image_atlases.len();
                self.image_atlases.push(None);
                Some(slot)
            } else {
                let victim = (0..self.image_atlases.len())
                    .min_by_key(|&s| self.image_atlases[s].as_ref().map(|e| e.2).unwrap_or(0));
                victim
            };
            let slot = reuse?;
            let mut packer = bitras_core::image_store::ShelfPacker::new(ATLAS, ATLAS);
            let pos = packer.pack(w, h)?;
            // Allocate the replacement before retiring the old texture:
            // on failure the previous atlas stays valid (#GL-3).
            let tex = self.make_image_atlas_texture(ATLAS)?;
            if let Some(Some((old_tex, _, _))) = self.image_atlases.get(slot).cloned() {
                self.gl.delete_texture(old_tex);
                self.image_atlas_map.retain(|_, v| v.0 != slot);
            }
            self.image_atlas_tick += 1;
            let tick = self.image_atlas_tick;
            self.image_atlases[slot] = Some((tex, packer, tick));
            placement = Some((slot, pos.0, pos.1));
        }
        let (slot, ax, ay) = placement?;
        let tex = self.image_atlases[slot].as_ref()?.0;
        self.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        self.gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            ax as i32,
            ay as i32,
            w as i32,
            h as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(pixels.as_slice())),
        );
        self.image_atlas_tick += 1;
        let tick = self.image_atlas_tick;
        if let Some(Some(e)) = self.image_atlases.get_mut(slot) {
            e.2 = tick;
        }
        self.image_atlas_map.insert(id, (slot, ax, ay, w, h));
        Some((tex, remap(ax, ay, w, h)))
    }

    /// Allocate the zero-filled 2048^2 atlas texture.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    unsafe fn make_image_atlas_texture(&self, size: u32) -> Option<glow::Texture> {
        let tex = self.gl.create_texture().ok()?;
        self.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        self.gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR as i32,
        );
        self.gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
        self.gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        self.gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        let zeros = vec![0u8; (size as usize) * (size as usize) * 4];
        self.gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA as i32,
            size as i32,
            size as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(zeros.as_slice())),
        );
        Some(tex)
    }

    /// Render a raster image from the global image store.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn render_image(
        &mut self,
        rect: &Rect,
        handle: &bitras_core::resources::handle::ImageHandle,
        opacity: f32,
        rotation: f32,
        filter: bitras_core::scene::ImageFilter,
        uv_rect: [f32; 4],
    ) {
        let id = handle.0;

        // D10: check the persistent texture cache BEFORE cloning the store
        // pixels. The old order cloned the full RGBA buffer on every draw
        // even when the texture was already resident.
        // F-086 (#62): non-MipMap draws batch through the shared
        // atlas texture (one bind for every packed image); MipMap
        // and oversize images keep the legacy per-image path.
        let (tex, eff_uv, atlas_used) = if filter == bitras_core::scene::ImageFilter::MipMap {
            match self.legacy_image_texture(id) {
                Some(t) => (t, uv_rect, false),
                None => return,
            }
        } else {
            match self.atlas_image_texture(id, uv_rect) {
                Some((t, uv)) => (t, uv, true),
                None => match self.legacy_image_texture(id) {
                    Some(t) => (t, uv_rect, false),
                    None => return,
                },
            }
        };

        // Flush any pending geometry with the white texture before switching
        self.flush();

        // Draw the image quad. The image texture is premultiplied, so scale
        // every channel by opacity and blend with ONE instead of SRC_ALPHA
        // (D7). `flush_inner` binds the image texture for this batch.
        let a = opacity.clamp(0.0, 1.0);
        let white = Color::rgba(a, a, a, a);
        // F-008: compose the image rotation (about the destination center)
        // with the active node transform -- rotation applies first, matching
        // tiny-skia's `post_rotate_at` on the physical bounds center.
        let m = match (
            self.active_transform(),
            rect.rotation_about_center(rotation),
        ) {
            (Some(active), Some(r)) => Some(bitras_core::geometry::mat4_mul(&active, &r)),
            (Some(active), None) => Some(active),
            (None, Some(r)) => Some(r),
            (None, None) => None,
        };
        // F-069: UV subrect for repeat/nine-slice cells.
        emit_image_quad(
            &mut self.vertices,
            rect,
            eff_uv,
            white.r,
            white.g,
            white.b,
            white.a,
            m.as_ref(),
        );
        // F-008: honor iced's filter_method per draw (textures are created
        // with LINEAR; Nearest must override on the bound texture).
        let gl_filter = match filter {
            bitras_core::scene::ImageFilter::Nearest => glow::NEAREST,
            bitras_core::scene::ImageFilter::Bilinear => glow::LINEAR,
            // F-072: trilinear sampling over the generated chain.
            bitras_core::scene::ImageFilter::MipMap => glow::LINEAR_MIPMAP_LINEAR,
            // F-077: bicubic taps run in-shader; sampler stays LINEAR
            // so taps land on exact texel centers.
            bitras_core::scene::ImageFilter::Bicubic => glow::LINEAR,
        } as i32;
        self.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        self.gl
            .tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, gl_filter);
        self.gl
            .tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, gl_filter);
        // F-077: arm the bicubic branch for this draw only (reset
        // after, like the radial-gradient u_mode restore).
        if matches!(filter, bitras_core::scene::ImageFilter::Bicubic) {
            // Atlas texels are 1:1 with image texels, so the kernel
            // runs in atlas space (texel = 1/2048) on the atlas path.
            let (tw, th) = if atlas_used {
                (1.0 / 2048.0, 1.0 / 2048.0)
            } else {
                let (iw, ih) = image_store::get_image_dims(id).unwrap_or((1, 1));
                (1.0 / iw.max(1) as f32, 1.0 / ih.max(1) as f32)
            };
            if let Some(loc) = self.gl.get_uniform_location(self.program, "u_img_texel") {
                self.gl.uniform_2_f32(Some(&loc), tw, th);
            }
            if let Some(loc) = self.gl.get_uniform_location(self.program, "u_img_filter") {
                self.gl.uniform_1_i32(Some(&loc), 1);
            }
        }
        self.flush_inner(Some(tex), true);
        if matches!(filter, bitras_core::scene::ImageFilter::Bicubic) {
            if let Some(loc) = self.gl.get_uniform_location(self.program, "u_img_filter") {
                self.gl.uniform_1_i32(Some(&loc), 0);
            }
        }
    }
}
