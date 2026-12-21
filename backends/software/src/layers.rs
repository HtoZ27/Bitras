//! Named surfaces, isolated layers and masks for
//! `SoftwareBackend` (split from `lib.rs`, WP-19 pure move).

use super::*;

impl SoftwareBackend {
    /// F-124: begin rendering into surface `slot` (cleared,
    /// previous target saved). Pool pixmaps recycle by slot.
    ///
    /// If allocation fails the push is recorded as a failure entry:
    /// there is no 1x1 fallback, content keeps targeting the current
    /// surface, and the matching PopSurface is consumed without
    /// disturbing outer surfaces.
    pub(super) fn push_surface(&mut self, slot: u16) {
        let (w, h) = (self.pixmap.width(), self.pixmap.height());
        let Some(mut surface) = self
            .surface_pool
            .remove(&slot)
            .filter(|p| p.width() == w && p.height() == h)
            .or_else(|| sk::Pixmap::new(w, h))
        else {
            self.surface_stack.push(None);
            return;
        };
        surface.data_mut().fill(0);
        let prev = std::mem::replace(&mut self.pixmap, surface);
        self.surface_stack.push(Some((slot, prev)));
    }

    /// Evict retained surface pixmaps (arbitrary victim) until both
    /// pool bounds hold again. Only affects reuse, never live stack
    /// surfaces (those are owned by `surface_stack`, not the pool).
    fn enforce_surface_pool_cap(&mut self) {
        while self.surface_pool.len() > MAX_SURFACE_POOL_ENTRIES
            || self
                .surface_pool
                .values()
                .map(|p| p.data().len() as u64)
                .sum::<u64>()
                > MAX_SURFACE_POOL_BYTES
        {
            let Some(k) = self.surface_pool.keys().next().copied() else {
                break;
            };
            self.surface_pool.remove(&k);
        }
    }

    /// F-124: finish the active surface, returning it to the pool.
    pub(super) fn pop_surface(&mut self) {
        let Some(entry) = self.surface_stack.pop() else {
            return;
        };
        let Some((slot, prev)) = entry else {
            return;
        };
        let done = std::mem::replace(&mut self.pixmap, prev);
        self.surface_pool.insert(slot, done);
        self.enforce_surface_pool_cap();
    }

    /// F-124: source-over blit of a pooled surface (premultiplied,
    /// clip-mask respecting, like every other pixmap draw here).
    pub(super) fn draw_surface(&mut self, slot: u16) {
        let Some(pm) = self.surface_pool.get(&slot) else {
            return;
        };
        self.pixmap.draw_pixmap(
            0,
            0,
            pm.as_ref(),
            &sk::PixmapPaint::default(),
            sk::Transform::identity(),
            self.clip_mask.as_ref(),
        );
    }

    /// F-196: keep a finished layer surface for the next PushLayer. The
    /// buffer is cleared when it is popped, so recycling costs no extra
    /// pass here. Bounded by [`MAX_LAYER_POOL`] and the current surface size.
    fn recycle_layer(&mut self, layer: sk::Pixmap) {
        if self.layer_pool.len() < MAX_LAYER_POOL
            && layer.width() == self.pixmap.width()
            && layer.height() == self.pixmap.height()
        {
            self.layer_pool.push(layer);
        }
    }

    /// F-032: begin an isolated layer -- swap in a blank pixmap; the
    /// current surface resumes at PopLayer underneath the composite.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_layer(
        &mut self,
        opacity: f32,
        blend: bitras_core::scene::BlendMode,
        blur: f32,
        offset: [f32; 2],
        morphology: Option<bitras_core::scene::Morphology>,
        convolve: Option<bitras_core::scene::Convolve>,
        turbulence: Option<bitras_core::scene::Turbulence>,
        displacement: Option<bitras_core::scene::Displacement>,
        lighting: Option<bitras_core::scene::Lighting>,
        mask_style: bitras_core::scene::MaskStyle,
        rect: Option<bitras_core::geometry::Rect>,
    ) {
        self.clip_pure_damage = false;
        // F-238 (eval D-31): sized layers allocate content-sized
        // surfaces (batcher recording-pass bounds). A live clip or
        // damage mask cannot be cropped safely here, so those fall
        // back to full-size (the batcher already leaves rect None
        // under active clips; this is belt-and-braces).
        let sized = rect.filter(|_| self.clip_mask.is_none() && self.damage_mask.is_none());
        let (w, h, ox, oy) = match sized {
            Some(r) => (
                (r.width.ceil() as u32).max(1),
                (r.height.ceil() as u32).max(1),
                r.x.round() as i32,
                r.y.round() as i32,
            ),
            None => (self.pixmap.width(), self.pixmap.height(), 0, 0),
        };
        let pushed_translate = sized.is_some();
        // F-196: reuse a pooled layer surface instead of allocating a
        // screen-sized pixmap on every PushLayer. The pool is cleared on
        // reuse, so a stale frame can never leak into the new layer.
        let blank = match self
            .layer_pool
            .pop()
            .filter(|p| p.width() == w && p.height() == h)
        {
            Some(mut p) => {
                p.data_mut().fill(0);
                p
            }
            None => match sk::Pixmap::new(w, h) {
                Some(p) => p,
                None => {
                    self.layer_push_failures += 1;
                    return;
                }
            },
        };
        let below = std::mem::replace(&mut self.pixmap, blank);
        let prev_origin = self.origin;
        if pushed_translate {
            self.origin = (ox, oy);
            // Text/images ride the active transform (device-space
            // fills/clips shift by `origin` instead).
            self.push_transform([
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
                -(ox as f32),
                -(oy as f32),
                0.0,
                1.0,
            ]);
        }
        self.layer_stack.push((
            below,
            opacity.clamp(0.0, 1.0),
            blend,
            blur.max(0.0),
            offset,
            morphology,
            convolve,
            turbulence,
            displacement,
            lighting,
            mask_style,
            prev_origin,
            (ox, oy),
            pushed_translate,
        ));
    }

    /// F-032: composite the innermost layer over its surface at the
    /// layer opacity (premultiplied source-over via a white paint whose
    /// alpha carries the group opacity).
    pub(super) fn pop_layer(&mut self) {
        self.clip_pure_damage = false;
        if self.layer_push_failures > 0 {
            // The matching PushLayer failed to allocate: consume
            // the failure instead of popping an outer layer.
            self.layer_push_failures -= 1;
            return;
        }
        let Some((
            below,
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
            prev_origin,
            layer_origin,
            pushed_translate,
        )) = self.layer_stack.pop()
        else {
            return;
        };
        let mut layer = std::mem::replace(&mut self.pixmap, below);
        if pushed_translate {
            self.transform_stack.pop();
        }
        self.origin = prev_origin;
        // A clip mask left over from layer content is sized to the
        // layer surface; drop it rather than consulting it against
        // the restored parent pixmap (next clip reallocates).
        if self
            .clip_mask
            .as_ref()
            .is_some_and(|m| m.width() != self.pixmap.width() || m.height() != self.pixmap.height())
        {
            self.clip_mask = None;
            self.clip_dirty = None;
        }
        // F-105: sharp alpha snapshot for mask-style coverage tests
        // (taken before blur overwrites the layer).
        let sharp_alpha: Option<Vec<u8>> = if mask_style != bitras_core::scene::MaskStyle::Normal {
            Some(
                layer
                    .data()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|px| px[3])
                    .collect(),
            )
        } else {
            None
        };
        // F-035: feGaussianBlur -- blur the layer surface before the mask
        // multiply and composite (filter applies to the element result).
        if blur > 0.0 {
            let (tw, th) = (layer.width() as i32, layer.height() as i32);
            let mut data = layer.data().to_vec();
            let mut scratch = vec![0u8; data.len()];
            let offsets = bitras_core::blur::kawase_offsets(blur);
            crate::blur::kawase_blur_region(&mut data, &mut scratch, tw, th, &offsets);
            layer.data_mut().copy_from_slice(&data);
        }
        // F-105: mask style -- restyle the (possibly blurred) alpha
        // against the sharp coverage: Outer/Solid plateau the
        // interior (sharp > 0) to full alpha, Inner zeroes the
        // exterior. Premultiplied RGB rescales with the alpha ratio.
        if let Some(sharp) = &sharp_alpha {
            let data = layer.data_mut();
            for (px, &s) in data.as_chunks_mut::<4>().0.iter_mut().zip(sharp.iter()) {
                let b = px[3];
                let styled = match mask_style {
                    bitras_core::scene::MaskStyle::Outer | bitras_core::scene::MaskStyle::Solid => {
                        if s > 0 {
                            255
                        } else {
                            b
                        }
                    }
                    bitras_core::scene::MaskStyle::Inner => {
                        if s > 0 {
                            b
                        } else {
                            0
                        }
                    }
                    bitras_core::scene::MaskStyle::Normal => b,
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
        // F-054: feMorphology -- per-channel min (erode) / max (dilate)
        // over the (rx, ry) neighborhood of the premultiplied layer,
        // clamped at edges; radius capped at 32px like the GPU shaders.
        if let Some(morph) = morphology {
            let (tw, th) = (layer.width() as i32, layer.height() as i32);
            let rx = (morph.radius[0].round() as i32).clamp(0, 32);
            let ry = (morph.radius[1].round() as i32).clamp(0, 32);
            if rx > 0 || ry > 0 {
                let src = layer.data().to_vec();
                let dst = layer.data_mut();
                let erode = morph.op == bitras_core::scene::MorphOp::Erode;
                // F-085: row-parallel (reads only the src snapshot).
                let row_bytes = tw as usize * 4;
                crate::blur::for_each_row_chunk(dst, row_bytes, th.max(0) as usize, |chunk, y0| {
                    let rows = chunk.len() / row_bytes;
                    for ly in 0..rows {
                        let y = y0 as i32 + ly as i32;
                        for x in 0..tw {
                            let mut acc = [255u8; 3];
                            let mut acc_a = if erode { 255u8 } else { 0u8 };
                            if !erode {
                                acc = [0u8; 3];
                            }
                            for dy in -ry..=ry {
                                let sy = (y + dy).clamp(0, th - 1) as usize;
                                for dx in -rx..=rx {
                                    let sx = (x + dx).clamp(0, tw - 1) as usize;
                                    let si = (sy * tw as usize + sx) * 4;
                                    for c in 0..3 {
                                        acc[c] = if erode {
                                            acc[c].min(src[si + c])
                                        } else {
                                            acc[c].max(src[si + c])
                                        };
                                    }
                                    acc_a = if erode {
                                        acc_a.min(src[si + 3])
                                    } else {
                                        acc_a.max(src[si + 3])
                                    };
                                }
                            }
                            let di = (ly * tw as usize + x as usize) * 4;
                            chunk[di] = acc[0];
                            chunk[di + 1] = acc[1];
                            chunk[di + 2] = acc[2];
                            chunk[di + 3] = acc_a;
                        }
                    }
                });
            }
        }
        // F-055: feConvolveMatrix -- kernel taps over the premultiplied
        // layer (after morphology), edge-clamped, divisor/bias in
        // normalized space; preserveAlpha keeps the center alpha.
        if let Some(conv) = convolve {
            let conv = conv.sanitized();
            let (tw, th) = (layer.width() as i32, layer.height() as i32);
            let (kw, kh) = (conv.order.0 as i32, conv.order.1 as i32);
            let src = layer.data().to_vec();
            let dst = layer.data_mut();
            // F-085: row-parallel (reads only the src snapshot).
            let row_bytes = tw as usize * 4;
            crate::blur::for_each_row_chunk(dst, row_bytes, th.max(0) as usize, |chunk, y0| {
                let rows = chunk.len() / row_bytes;
                for ly in 0..rows {
                    let y = y0 as i32 + ly as i32;
                    for x in 0..tw {
                        let di = (ly * tw as usize + x as usize) * 4;
                        let gdi = (y as usize * tw as usize + x as usize) * 4;
                        let center_a = src[gdi + 3];
                        let mut acc = [0.0f32; 4];
                        for ky in 0..kh {
                            for kx in 0..kw {
                                let kv = conv.kernel[ky as usize * kw as usize + kx as usize];
                                if kv == 0.0 {
                                    continue;
                                }
                                let sx = (x + kx - conv.target.0).clamp(0, tw - 1) as usize;
                                let sy = (y + ky - conv.target.1).clamp(0, th - 1) as usize;
                                let si = (sy * tw as usize + sx) * 4;
                                for c in 0..4 {
                                    acc[c] += kv * src[si + c] as f32 / 255.0;
                                }
                            }
                        }
                        // F-237: divisor DIVIDES (SVG semantics);
                        // 0 (manual construction) reads as 1.
                        let divisor = if conv.divisor != 0.0 {
                            conv.divisor
                        } else {
                            1.0
                        };
                        for c in 0..4 {
                            chunk[di + c] = ((acc[c] / divisor + conv.bias).clamp(0.0, 1.0) * 255.0)
                                .round() as u8;
                        }
                        if conv.preserve_alpha {
                            chunk[di + 3] = center_a;
                        }
                    }
                }
            });
        }
        // F-124: rendered displacement-map surface bytes (snapshot
        // before the row loop borrows the layer mutably).
        let surface_map_data: Option<Vec<u8>> = match displacement.and_then(|d| d.map) {
            Some(bitras_core::scene::DisplacementMap::Surface(slot)) => {
                self.surface_pool.get(&slot).map(|pm| pm.data().to_vec())
            }
            _ => None,
        };
        // F-060: feDisplacementMap -- resample at (x + scale*(XC-0.5),
        // y + scale*(YC-0.5)) with bilinear filtering (edge-clamped).
        if let Some(disp) = displacement {
            let disp = disp.sanitized();
            let (tw, th) = (layer.width() as i32, layer.height() as i32);
            let src = layer.data().to_vec();
            let dst = layer.data_mut();
            let sample = |fx: f32, fy: f32| -> [f32; 4] {
                let x0 = fx.floor();
                let y0 = fy.floor();
                let tx = fx - x0;
                let ty = fy - y0;
                let mut out = [0.0f32; 4];
                for (dx, dy, w) in [
                    (0i32, 0i32, (1.0 - tx) * (1.0 - ty)),
                    (1i32, 0i32, tx * (1.0 - ty)),
                    (0i32, 1i32, (1.0 - tx) * ty),
                    (1i32, 1i32, tx * ty),
                ] {
                    let sx = (x0 as i32 + dx).clamp(0, tw - 1) as usize;
                    let sy = (y0 as i32 + dy).clamp(0, th - 1) as usize;
                    let si = (sy * tw as usize + sx) * 4;
                    for c in 0..4 {
                        out[c] += w * src[si + c] as f32;
                    }
                }
                out
            };
            // F-085: row-parallel (reads only the src snapshot).
            let row_bytes = tw as usize * 4;
            crate::blur::for_each_row_chunk(dst, row_bytes, th.max(0) as usize, |chunk, y0| {
                let rows = chunk.len() / row_bytes;
                for ly in 0..rows {
                    let y = y0 as i32 + ly as i32;
                    for x in 0..tw {
                        let gdi = (y as usize * tw as usize + x as usize) * 4;
                        let di = (ly * tw as usize + x as usize) * 4;
                        let (xc, yc) = match disp.map {
                            Some(bitras_core::scene::DisplacementMap::Turbulence(t)) => (
                                turb_value(&t, x, y, disp.x_channel as u32),
                                turb_value(&t, x, y, disp.y_channel as u32),
                            ),
                            // F-124: channels from the rendered map surface.
                            Some(bitras_core::scene::DisplacementMap::Surface(_)) => {
                                match &surface_map_data {
                                    Some(map) if map.len() == src.len() => (
                                        map[gdi + disp.x_channel as usize] as f32 / 255.0,
                                        map[gdi + disp.y_channel as usize] as f32 / 255.0,
                                    ),
                                    _ => (
                                        src[gdi + disp.x_channel as usize] as f32 / 255.0,
                                        src[gdi + disp.y_channel as usize] as f32 / 255.0,
                                    ),
                                }
                            }
                            None => (
                                src[gdi + disp.x_channel as usize] as f32 / 255.0,
                                src[gdi + disp.y_channel as usize] as f32 / 255.0,
                            ),
                        };
                        let sx = x as f32 + disp.scale * (xc - 0.5);
                        let sy = y as f32 + disp.scale * (yc - 0.5);
                        let v = sample(sx, sy);
                        for c in 0..4 {
                            chunk[di + c] = v[c].round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            });
        }
        // F-076: feDiffuse/feSpecularLighting -- alpha heightmap
        // normals lit per pixel (core::lighting math, mirrored in
        // the GPU shaders). Output alpha = src alpha x color alpha.
        if let Some(lit) = lighting {
            let (tw, th) = (layer.width() as i32, layer.height() as i32);
            let src = layer.data().to_vec();
            let dst = layer.data_mut();
            let ku = lit.kernel_unit_length.clamp(1.0, 64.0).round() as i32;
            let alpha_at = |x: i32, y: i32| -> f32 {
                let sx = x.clamp(0, tw - 1) as usize;
                let sy = y.clamp(0, th - 1) as usize;
                src[(sy * tw as usize + sx) * 4 + 3] as f32 / 255.0
            };
            // F-085: row-parallel (reads only the src snapshot).
            let row_bytes = tw as usize * 4;
            crate::blur::for_each_row_chunk(dst, row_bytes, th.max(0) as usize, |chunk, y0| {
                let rows = chunk.len() / row_bytes;
                for ly in 0..rows {
                    let y = y0 as i32 + ly as i32;
                    for x in 0..tw {
                        let gdi = (y as usize * tw as usize + x as usize) * 4;
                        let di = (ly * tw as usize + x as usize) * 4;
                        let dax = (alpha_at(x + ku, y) - alpha_at(x - ku, y)) / (2.0 * ku as f32);
                        let day = (alpha_at(x, y + ku) - alpha_at(x, y - ku)) / (2.0 * ku as f32);
                        let n = bitras_core::lighting::surface_normal(dax, day, lit.surface_scale);
                        let (l, att) =
                            bitras_core::lighting::light_vector(&lit.light, x as f32, y as f32);
                        let (r, g, b) = bitras_core::lighting::shade(&lit, n, l, att);
                        let a_out = src[gdi + 3] as f32 / 255.0 * lit.color.a;
                        chunk[di] = (r * a_out * 255.0).round().clamp(0.0, 255.0) as u8;
                        chunk[di + 1] = (g * a_out * 255.0).round().clamp(0.0, 255.0) as u8;
                        chunk[di + 2] = (b * a_out * 255.0).round().clamp(0.0, 255.0) as u8;
                        chunk[di + 3] = (a_out * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            });
        }
        // F-060: feTurbulence -- value-noise fBm replacing the layer.
        // Hash/lattice math is mirrored in the GL/VK/WG shaders.
        if let Some(turb) = turbulence {
            let turb = turb.sanitized();
            let (tw, th) = (layer.width() as i32, layer.height() as i32);
            let dst = layer.data_mut();
            // F-085: row-parallel (pure function of x, y per pixel).
            let row_bytes = tw as usize * 4;
            crate::blur::for_each_row_chunk(dst, row_bytes, th.max(0) as usize, |chunk, y0| {
                let rows = chunk.len() / row_bytes;
                for ly in 0..rows {
                    let y = y0 as i32 + ly as i32;
                    for x in 0..tw {
                        let di = (ly * tw as usize + x as usize) * 4;
                        for ch in 0..4u32 {
                            let v = turb_value(&turb, x, y, ch);
                            chunk[di + ch as usize] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                        }
                    }
                }
            });
        }
        // F-034: multiply premultiplied element pixels by the mask's
        // luminance (premultiplied storage makes dot(rgb) already
        // alpha-weighted, i.e. luminancexalpha exactly). F-052:
        // alpha masks multiply by the mask alpha channel instead.
        if let Some((mask, alpha_mode)) = self.pending_mask.take() {
            let src = mask.data();
            let dst = layer.data_mut();
            if src.len() == dst.len() {
                let lum = |px: &[u8]| -> u16 {
                    if alpha_mode {
                        px[3] as u16
                    } else {
                        ((2125 * px[0] as u32 + 7154 * px[1] as u32 + 721 * px[2] as u32) / 10000)
                            as u16
                    }
                };
                for (d, m) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src.as_chunks::<4>().0.iter())
                {
                    let f = lum(m);
                    for c in d.iter_mut() {
                        *c = ((*c as u16 * f + 127) / 255) as u8;
                    }
                }
            }
        }
        // F-078: arithmetic blend -- per-pixel premultiplied
        // formula (tiny-skia has no arithmetic mode).
        if let bitras_core::scene::BlendMode::Arithmetic { k1, k2, k3, k4 } = blend {
            let (bw, bh) = (self.pixmap.width() as i32, self.pixmap.height() as i32);
            let (lw, lh) = (layer.width() as i32, layer.height() as i32);
            let ox = offset[0].round() as i32 + layer_origin.0;
            let oy = offset[1].round() as i32 + layer_origin.1;
            let src = layer.data();
            let dst = self.pixmap.data_mut();
            for ly in 0..lh {
                let dy = oy + ly;
                if dy < 0 || dy >= bh {
                    continue;
                }
                for lx in 0..lw {
                    let dx = ox + lx;
                    if dx < 0 || dx >= bw {
                        continue;
                    }
                    let si = (ly as usize * lw as usize + lx as usize) * 4;
                    let di = (dy as usize * bw as usize + dx as usize) * 4;
                    let clip_f = match &self.clip_mask {
                        Some(m) => {
                            f32::from(m.data()[dy as usize * bw as usize + dx as usize]) / 255.0
                        }
                        None => 1.0,
                    };
                    if clip_f <= 0.0 {
                        continue;
                    }
                    for c in 0..4 {
                        let cs = src[si + c] as f32 / 255.0 * opacity;
                        let cb = dst[di + c] as f32 / 255.0;
                        let r = (k1 * cs * cb + k2 * cs + k3 * cb + k4).clamp(0.0, 1.0);
                        dst[di + c] =
                            ((cb + (r - cb) * clip_f).clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
            }
            self.recycle_layer(layer);
            return;
        }
        let paint = sk::PixmapPaint {
            opacity,
            blend_mode: sk_blend_mode(blend),
            quality: sk::FilterQuality::Nearest,
        };
        self.pixmap.draw_pixmap(
            offset[0].round() as i32 + layer_origin.0,
            offset[1].round() as i32 + layer_origin.1,
            layer.as_ref(),
            &paint,
            sk::Transform::identity(),
            self.clip_mask.as_ref(),
        );
        self.recycle_layer(layer);
    }

    /// Unbalanced-stream guard: restore the bottom surface if a frame
    /// ended inside a layer (well-formed streams never trigger this).
    pub(super) fn reset_layers(&mut self) {
        self.clip_pure_damage = false;
        self.origin = (0, 0);
        self.layer_push_failures = 0;
        self.mask_push_failures = 0;
        self.mask_stack.clear();
        self.pending_mask = None;
        if !self.layer_stack.is_empty() {
            let mut stack = std::mem::take(&mut self.layer_stack);
            self.pixmap = stack.remove(0).0;
        }
    }

    /// F-034: begin a mask surface (blank pixmap swap, like layers).
    pub(super) fn push_mask(&mut self, alpha: bool) {
        self.clip_pure_damage = false;
        let (w, h) = (self.pixmap.width(), self.pixmap.height());
        let Some(blank) = sk::Pixmap::new(w, h) else {
            self.mask_push_failures += 1;
            return;
        };
        let below = std::mem::replace(&mut self.pixmap, blank);
        self.mask_stack.push((below, alpha));
    }

    /// F-034: finish the mask surface; the enclosing PopLayer multiplies
    /// its element by this mask's luminancexalpha.
    pub(super) fn pop_mask(&mut self) {
        self.clip_pure_damage = false;
        if self.mask_push_failures > 0 {
            self.mask_push_failures -= 1;
            return;
        }
        let Some((below, alpha)) = self.mask_stack.pop() else {
            return;
        };
        let mask = std::mem::replace(&mut self.pixmap, below);
        self.pending_mask = Some((mask, alpha));
    }

    /// True when the rect lies at least 2px inside a single damage
    /// rect while the active clip is exactly the damage template --
    /// the damage mask is fully opaque there, so unmasked fast paths
    /// (mask tiles, direct glyph blends) are pixel-identical.
    pub(crate) fn rect_inside_damage(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        if self.origin != (0, 0) || !self.clip_pure_damage || self.clip_mask.is_none() {
            return false;
        }
        self.damage_rects.iter().any(|r| {
            x >= r.x + 2.0
                && y >= r.y + 2.0
                && x + w <= r.x + r.width - 2.0
                && y + h <= r.y + r.height - 2.0
        })
    }

    pub(super) fn reset_clip_mask(&mut self) {
        // F-028: during a damage frame, a reset restores the damage
        // template instead of clearing to the full surface, so the
        // repaint stays confined to the damage rects.
        if let Some(template) = &self.damage_mask {
            self.clip_mask = Some(template.clone());
            self.clip_dirty = self.damage_dirty;
            self.clip_pure_damage = true;
            return;
        }
        self.clip_pure_damage = false;
        if let Some(mut mask) = self.clip_mask.take() {
            if let Some(dirty) = self.clip_dirty.take() {
                Self::clear_mask_rect(&mut mask, dirty);
            }
            if self.clip_buffer.is_none() {
                self.clip_buffer = Some(mask);
            }
        } else {
            self.clip_dirty = None;
        }
    }

    pub(super) fn clear_mask_rect(mask: &mut sk::Mask, rect: sk::IntRect) {
        // Clamp to the mask: a dirty rect recorded against a
        // differently-sized surface (layer/band swaps) must never
        // index outside this mask -- clearing outside is a no-op.
        let w = mask.width() as usize;
        let h = mask.height() as i32;
        let left = rect.left().max(0);
        let top = rect.top().max(0);
        let right = rect.right().min(w as i32);
        let bottom = rect.bottom().min(h);
        if right <= left || bottom <= top {
            return;
        }
        let data = mask.data_mut();
        for y in top..bottom {
            let row = y as usize * w;
            data[row + left as usize..row + right as usize].fill(0);
        }
    }

    /// Zero `old` minus `keep`. Rows of `old` outside `keep` are cleared
    /// wholesale; rows that straddle it clear only the two side spans.
    pub(super) fn clear_mask_rect_outside(
        mask: &mut sk::Mask,
        old: sk::IntRect,
        keep: sk::IntRect,
    ) {
        let w = mask.width() as usize;
        let data = mask.data_mut();
        for y in old.top()..old.bottom() {
            let row = y as usize * w;
            if y < keep.top() || y >= keep.bottom() {
                data[row + old.left() as usize..row + old.right() as usize].fill(0);
                continue;
            }
            if old.left() < keep.left() {
                let end = old.right().min(keep.left());
                data[row + old.left() as usize..row + end as usize].fill(0);
            }
            if old.right() > keep.right() {
                let start = old.left().max(keep.right());
                data[row + start as usize..row + old.right() as usize].fill(0);
            }
        }
    }

    /// Pixel bounds of a clip path, padded one pixel for AA and clamped to the
    /// surface. `None` when the path is empty, non-finite, or fully outside.
    pub(super) fn clip_path_bounds(path: &sk::Path, w: u32, h: u32) -> Option<sk::IntRect> {
        let b = path.bounds();
        if !b.left().is_finite()
            || !b.top().is_finite()
            || !b.right().is_finite()
            || !b.bottom().is_finite()
        {
            return None;
        }
        let l = (b.left() - 1.0).floor().clamp(-1.0, w as f32) as i32;
        let t = (b.top() - 1.0).floor().clamp(-1.0, h as f32) as i32;
        let r = (b.right() + 1.0).ceil().clamp(0.0, w as f32 + 1.0) as i32;
        let bo = (b.bottom() + 1.0).ceil().clamp(0.0, h as f32 + 1.0) as i32;
        let padded = sk::IntRect::from_ltrb(l, t, r, bo)?;
        padded.intersect(&sk::IntRect::from_xywh(0, 0, w, h)?)
    }

    /// Same rounding as tiny-skia's `color::premultiply_u8`, so a bounded
    /// intersection is byte-identical to the old full-surface one.
    pub(super) fn premultiply_u8(c: u8, a: u8) -> u8 {
        let prod = u32::from(c) * u32::from(a) + 128;
        ((prod + (prod >> 8)) >> 8) as u8
    }
}
