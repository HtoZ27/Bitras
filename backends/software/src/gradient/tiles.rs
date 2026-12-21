//! Mask-tile template cache and blitting (split from
//! `gradient.rs`, WP-19 pure move).

use super::*;

impl SoftwareBackend {
    /// Geometry key for the template-path cache: (w, h, radii) as f32 bits.
    pub(super) fn rounded_rect_key(rect: sk::Rect, radii: [f32; 4]) -> (u32, u32, [u32; 4]) {
        (
            rect.width().to_bits(),
            rect.height().to_bits(),
            [
                radii[0].to_bits(),
                radii[1].to_bits(),
                radii[2].to_bits(),
                radii[3].to_bits(),
            ],
        )
    }

    /// Pack a solid-color paint's color into a u32 cache-key component.
    /// Returns `None` for every non-solid shader: gradients and patterns are
    /// position-dependent and must not use the tile fast-path.
    ///
    /// The match is deliberately exhaustive over tiny-skia's `Shader` enum
    /// (which is not `#[non_exhaustive]`): adding a variant upstream must fail
    /// compilation here instead of silently falling into a wildcard.
    pub(super) fn solid_color_key(paint: &sk::Paint) -> Option<u32> {
        match &paint.shader {
            sk::Shader::SolidColor(c) => {
                let cu = c.to_color_u8();
                Some(
                    (u32::from(cu.red()) << 24)
                        | (u32::from(cu.green()) << 16)
                        | (u32::from(cu.blue()) << 8)
                        | u32::from(cu.alpha()),
                )
            }
            sk::Shader::LinearGradient(_)
            | sk::Shader::RadialGradient(_)
            | sk::Shader::SweepGradient(_)
            | sk::Shader::Pattern(_) => None,
        }
    }

    /// Padding inserted around a cached tile so the rasterized shape's AA
    /// feather survives the tile edge. Fills need 1 px (a rounded rect whose
    /// bounds aren't pixel-aligned feathers outward); strokes additionally
    /// spill `width/2` beyond the path outline, so they need more.
    fn tile_pad(stroke: Option<&sk::Stroke>) -> i32 {
        match stroke {
            Some(s) => (s.width / 2.0).ceil() as i32 + 1,
            None => 1,
        }
    }

    /// Insert or refresh a template path, evicting the oldest entry one at a
    /// time at the cap instead of clearing the whole map (B-014).
    pub(super) fn insert_template_path(&mut self, key: (u32, u32, [u32; 4]), path: sk::Path) {
        if self.template_paths.contains_key(&key) {
            self.touch_template_path(&key);
            self.template_paths.insert(key, path);
            return;
        }
        while self.template_paths.len() >= MAX_TEMPLATE_PATHS {
            let Some(oldest) = self.template_path_order.pop_front() else {
                break;
            };
            self.template_paths.remove(&oldest);
        }
        self.template_paths.insert(key, path);
        self.template_path_order.push_back(key);
    }

    /// Mark a template path as recently used (LRU eviction order).
    pub(super) fn touch_template_path(&mut self, key: &(u32, u32, [u32; 4])) {
        if let Some(pos) = self.template_path_order.iter().position(|k| k == key) {
            let k = self.template_path_order.remove(pos).expect("position");
            self.template_path_order.push_back(k);
        }
    }

    /// Mark a cached tile as recently used (LRU eviction order).
    fn touch_mask_tile(&mut self, key: &MaskTileKey) {
        if let Some(pos) = self.mask_tile_order.iter().position(|k| k == key) {
            let k = self.mask_tile_order.remove(pos).expect("position");
            self.mask_tile_order.push_back(k);
        }
    }

    /// Evict the coldest tiles until `needed` more bytes fit under the
    /// budget; eviction is incremental, never a wholesale flush (B-014).
    fn evict_mask_tiles_to_fit(&mut self, needed: usize) {
        while self.mask_tile_bytes.saturating_add(needed) > MAX_MASK_TILE_BYTES {
            let Some(oldest) = self.mask_tile_order.pop_front() else {
                break;
            };
            if let Some(tile) = self.mask_tiles.remove(&oldest) {
                self.mask_tile_bytes = self
                    .mask_tile_bytes
                    .saturating_sub(tile.pixmap.data().len());
            }
        }
    }

    /// Cache a rasterized origin tile (premultiplied RGBA) for `key`.
    ///
    /// Returns whether the tile is available. The tile is padded by
    /// [`Self::tile_pad`] on every side (so AA feather isn't clipped) and
    /// rasterized with `paint` once; `mask_tile_bytes` tracks the budget so we
    /// evict the coldest tiles one at a time (B-014) instead of growing
    /// unbounded.
    ///
    /// `stroke_bits` distinguishes a stroke tile (its `Stroke` geometry) from a
    /// fill; the origin template path is shared via [`SoftwareBackend::template_paths`].
    fn ensure_mask_tile(
        &mut self,
        key: (u32, u32, [u32; 4], u32, u32),
        rect_sk: sk::Rect,
        radii: [f32; 4],
        paint: &sk::Paint,
        stroke: Option<&sk::Stroke>,
    ) -> bool {
        if self.mask_tiles.contains_key(&key) {
            self.touch_mask_tile(&key);
            return true;
        }
        let Some(origin) = sk::Rect::from_xywh(0.0, 0.0, rect_sk.width(), rect_sk.height()) else {
            return false;
        };
        let path_key = (key.0, key.1, key.2);
        if !self.template_paths.contains_key(&path_key) {
            match build_rounded_rect_path(origin, radii) {
                Some(p) => {
                    self.insert_template_path(path_key, p);
                }
                None => return false,
            }
        }
        let pad = Self::tile_pad(stroke);
        let tw = rect_sk.width().ceil() as u32 + pad as u32 * 2;
        let th = rect_sk.height().ceil() as u32 + pad as u32 * 2;
        let Some(mut tile) = sk::Pixmap::new(tw.max(1), th.max(1)) else {
            return false;
        };
        let tile_len = tile.data().len();
        if tile_len > MAX_MASK_TILE_BYTES {
            // A single tile above the budget can't be cached without breaking
            // the invariant; fall back to the path path.
            return false;
        }
        if self.mask_tile_bytes + tile_len > MAX_MASK_TILE_BYTES {
            // Pathological geometry variety: evict coldest tiles one at a
            // time rather than flushing the whole cache (B-014).
            self.evict_mask_tiles_to_fit(tile_len);
        }
        self.touch_template_path(&path_key);
        let Some(path) = self.template_paths.get(&path_key) else {
            return false;
        };
        // Shift the shape into the padded tile so coverage (including feather
        // outside [0,w)x[0,h)) lands in the same relative pixels a translate
        // to the destination would produce. The padding occupies tile
        // pixels [0,pad) and the shape body [pad, pad+w), matching the blit
        // at (x-pad, y-pad).
        let origin_transform = sk::Transform::from_translate(pad as f32, pad as f32);
        match stroke {
            Some(stroke) => tile.stroke_path(path, paint, stroke, origin_transform, None),
            None => tile.fill_path(path, paint, sk::FillRule::Winding, origin_transform, None),
        }
        self.mask_tile_bytes += tile.data().len();
        // F-248: index opaque (alpha == 255, memcpy) and partial
        // (0 < alpha < 255, blend) spans per row up front, so blits
        // skip transparent interior and never rescan alpha in the
        // hot loop. Border tiles are mostly empty/sparse; fill
        // tiles have one opaque span per row plus AA edges.
        let mut opaque: Vec<(u32, u32, u32)> = Vec::new();
        let mut partial: Vec<(u32, u32, u32)> = Vec::new();
        {
            let tw = tile.width() as usize;
            let th = tile.height() as usize;
            let data = tile.data();
            for yy in 0..th {
                let row = &data[(yy * tw * 4)..((yy + 1) * tw * 4)];
                let mut x = 0usize;
                while x < tw {
                    let a = row[x * 4 + 3];
                    if a == 0 {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    if a == 255 {
                        while x < tw && row[x * 4 + 3] == 255 {
                            x += 1;
                        }
                        opaque.push((yy as u32, start as u32, x as u32));
                    } else {
                        while x < tw {
                            let ax = row[x * 4 + 3];
                            if ax == 0 || ax == 255 {
                                break;
                            }
                            x += 1;
                        }
                        partial.push((yy as u32, start as u32, x as u32));
                    }
                }
            }
        }
        self.mask_tiles.insert(
            key,
            MaskTile {
                pixmap: tile,
                opaque,
                partial,
            },
        );
        self.mask_tile_order.push_back(key);
        true
    }

    /// Blit a cached origin tile at integral `rect.x`/`rect.y` when safe.
    ///
    /// Returns `true` if the blit was performed. The tile fast-path applies
    /// only when: position is integral (else `draw_pixmap` truncates and
    /// shifts), no clip mask is active (else the tile omits the mask), and the
    /// paint is a solid color (only solid-color tiles are position-independent
    /// and color-keyed).
    pub(super) fn try_blit_tile(
        &mut self,
        rect: Rect,
        rect_sk: sk::Rect,
        radii: [f32; 4],
        paint: &sk::Paint,
        stroke: Option<&sk::Stroke>,
    ) -> bool {
        // Masked fast path is only safe when the active clip is the
        // pure damage template and the whole tile (incl. pad) lies
        // 2px inside a damage rect where the mask is opaque.
        let clip_ok = self.clip_mask.is_none() || {
            let pad = Self::tile_pad(stroke);
            self.rect_inside_damage(
                rect.x - pad as f32,
                rect.y - pad as f32,
                rect.width + 2.0 * pad as f32,
                rect.height + 2.0 * pad as f32,
            )
        };
        if !clip_ok || rect.x != rect.x.trunc() || rect.y != rect.y.trunc() {
            return false;
        }
        let Some(color_key) = Self::solid_color_key(paint) else {
            return false;
        };
        let key = Self::rounded_rect_key(rect_sk, radii);
        let stroke_bits = stroke.map_or(0, |s| s.width.to_bits());
        let tile_key = (key.0, key.1, key.2, color_key, stroke_bits);
        if !self.ensure_mask_tile(tile_key, rect_sk, radii, paint, stroke) {
            return false;
        }
        self.touch_mask_tile(&tile_key);
        let Some(tile) = self.mask_tiles.get(&tile_key) else {
            return false;
        };
        let pad = Self::tile_pad(stroke);
        Self::blit_tile(
            &mut self.pixmap,
            rect.x as i32 - pad,
            rect.y as i32 - pad,
            tile,
        );
        true
    }

    /// Blit a premultiplied RGBA tile at integer `(x, y)` with source-over
    /// blending identical to tiny-skia's lowp `source_over` arithmetic.
    ///
    /// `div255(v) = (v + 255) >> 8` (round-to-nearest /256) -- the exact math the
    /// raster pipeline uses for solid-color AA fills. Fully opaque runs are
    /// memcpy'd; transparent pixels are skipped; partial pixels are blended.
    /// This avoids the bilinear HQ `Pattern` pipeline that `draw_pixmap`
    /// always forces (its `SkSpriteBlitter` fast path is a tiny-skia TODO).
    fn blit_tile(dst_pix: &mut sk::Pixmap, x: i32, y: i32, tile: &MaskTile) -> bool {
        let dst_w = dst_pix.width() as i32;
        let dst_h = dst_pix.height() as i32;
        let tw = tile.pixmap.width() as usize;
        let dw = dst_w as usize;
        let dst = dst_pix.data_mut();
        let src = tile.pixmap.data();
        // F-248: opaque spans are copied with no per-pixel work; partial
        // spans blend with tiny-skia's lowp source-over arithmetic.
        for &(ry, rx0, rx1) in &tile.opaque {
            let dy = y + ry as i32;
            if dy < 0 || dy >= dst_h {
                continue;
            }
            let ix0 = (x + rx0 as i32).max(0);
            let ix1 = (x + rx1 as i32).min(dst_w);
            if ix0 >= ix1 {
                continue;
            }
            let n = (ix1 - ix0) as usize;
            let s_off = (ry as usize * tw + (ix0 - x) as usize) * 4;
            let d_off = (dy as usize * dw + ix0 as usize) * 4;
            dst[d_off..d_off + n * 4].copy_from_slice(&src[s_off..s_off + n * 4]);
        }
        for &(ry, rx0, rx1) in &tile.partial {
            let dy = y + ry as i32;
            if dy < 0 || dy >= dst_h {
                continue;
            }
            let ix0 = (x + rx0 as i32).max(0);
            let ix1 = (x + rx1 as i32).min(dst_w);
            if ix0 >= ix1 {
                continue;
            }
            let row_w = (ix1 - ix0) as usize;
            let si = (ry as usize * tw + (ix0 - x) as usize) * 4;
            let di = (dy as usize * dw + ix0 as usize) * 4;
            Self::blend_partial_row(&mut dst[di..di + row_w * 4], &src[si..si + row_w * 4]);
        }
        true
    }

    /// S2: blend one partial-span row with tiny-skia's lowp source-over
    /// arithmetic, vectorized on x86_64 (SSE2) and byte-identical to the
    /// scalar reference (`blend_partial_scalar`).
    pub(super) fn blend_partial_row(dst: &mut [u8], src: &[u8]) {
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY: SSE2 is part of the x86_64 baseline; slices are exact
            // multiples of 4 bytes because spans are stored as RGBA pixels.
            unsafe { Self::blend_partial_sse2(dst, src) };
        }
        #[cfg(not(target_arch = "x86_64"))]
        Self::blend_partial_scalar(dst, src);
    }

    /// Scalar reference for partial-span blending: 4 channels per pixel,
    /// `out = src + ((dst * (255 - src_a) + 255) >> 8)` truncated to u8.
    pub(super) fn blend_partial_scalar(dst: &mut [u8], src: &[u8]) {
        for (d, s) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<4>().0.iter())
        {
            let inv_a = (255 - s[3]) as u32;
            for c in 0..4 {
                d[c] = (s[c] as u32 + ((d[c] as u32 * inv_a + 255) >> 8)) as u8;
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "sse2")]
    unsafe fn blend_partial_sse2(dst: &mut [u8], src: &[u8]) {
        use std::arch::x86_64::*;
        let pixels = dst.len() / 4;
        let mut i = 0usize;
        let c255 = _mm_set1_epi16(255);
        let cff = _mm_set1_epi16(0xFF);
        let zero = _mm_setzero_si128();
        while i + 4 <= pixels {
            let s = _mm_loadu_si128(src.as_ptr().add(i * 4) as *const __m128i);
            let d = _mm_loadu_si128(dst.as_ptr().add(i * 4) as *const __m128i);
            let s_lo = _mm_unpacklo_epi8(s, zero);
            let s_hi = _mm_unpackhi_epi8(s, zero);
            let d_lo = _mm_unpacklo_epi8(d, zero);
            let d_hi = _mm_unpackhi_epi8(d, zero);
            // Broadcast alpha of pixels 0/1 (and 2/3) across their 4 channels.
            let a_lo = _mm_shufflehi_epi16::<0xFF>(_mm_shufflelo_epi16::<0xFF>(s_lo));
            let a_hi = _mm_shufflehi_epi16::<0xFF>(_mm_shufflelo_epi16::<0xFF>(s_hi));
            let inv_lo = _mm_sub_epi16(c255, a_lo);
            let inv_hi = _mm_sub_epi16(c255, a_hi);
            let r_lo = _mm_add_epi16(
                _mm_srli_epi16(_mm_add_epi16(_mm_mullo_epi16(d_lo, inv_lo), c255), 8),
                s_lo,
            );
            let r_hi = _mm_add_epi16(
                _mm_srli_epi16(_mm_add_epi16(_mm_mullo_epi16(d_hi, inv_hi), c255), 8),
                s_hi,
            );
            let r_lo = _mm_and_si128(r_lo, cff);
            let r_hi = _mm_and_si128(r_hi, cff);
            let packed = _mm_packus_epi16(r_lo, r_hi);
            _mm_storeu_si128(dst.as_mut_ptr().add(i * 4) as *mut __m128i, packed);
            i += 4;
        }
        Self::blend_partial_scalar(&mut dst[i * 4..], &src[i * 4..]);
    }
}
