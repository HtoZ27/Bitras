//! Rounded-rect/gradient fill and stroke rendering
//! (split from `gradient.rs`, WP-19 pure move).

use super::*;
use tiny_skia as sk;

impl SoftwareBackend {
    /// Fill a rounded rect, reusing a cached origin tile when safe, else the
    /// cached origin path translated to `rect`.
    ///
    /// A path is a pure function of (w,h,radii), so one template serves every
    /// key with equal geometry. Rasterizing the origin template with a
    /// translate transform is bit-identical to building the path directly at
    /// the target offset -- covered by `translated_fill_matches_direct_build`.
    fn fill_rounded_rect(&mut self, rect: Rect, radii: [f32; 4], paint: &sk::Paint) {
        let Some(rect_sk) = sk::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height) else {
            return;
        };
        if self.try_blit_tile(rect, rect_sk, radii, paint, None) {
            return;
        }
        let key = Self::rounded_rect_key(rect_sk, radii);
        let path_key = (key.0, key.1, key.2);
        if !self.template_paths.contains_key(&path_key) {
            let Some(origin) = sk::Rect::from_xywh(0.0, 0.0, rect_sk.width(), rect_sk.height())
            else {
                return;
            };
            let Some(path) = build_rounded_rect_path(origin, radii) else {
                return;
            };
            self.insert_template_path(path_key, path);
        }
        self.touch_template_path(&path_key);
        if let Some(path) = self.template_paths.get(&path_key) {
            self.pixmap.fill_path(
                path,
                paint,
                sk::FillRule::Winding,
                sk::Transform::from_translate(rect.x, rect.y),
                self.clip_mask.as_ref(),
            );
        }
    }

    /// Stroke a rounded rect, reusing a cached origin tile when safe, else the
    /// cached origin path translated to `rect`.
    fn stroke_rounded_rect(
        &mut self,
        rect: Rect,
        radii: [f32; 4],
        paint: &sk::Paint,
        stroke: &sk::Stroke,
    ) {
        let Some(rect_sk) = sk::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height) else {
            return;
        };
        if self.try_blit_tile(rect, rect_sk, radii, paint, Some(stroke)) {
            return;
        }
        let key = Self::rounded_rect_key(rect_sk, radii);
        let path_key = (key.0, key.1, key.2);
        if !self.template_paths.contains_key(&path_key) {
            let Some(origin) = sk::Rect::from_xywh(0.0, 0.0, rect_sk.width(), rect_sk.height())
            else {
                return;
            };
            let Some(path) = build_rounded_rect_path(origin, radii) else {
                return;
            };
            self.insert_template_path(path_key, path);
        }
        self.touch_template_path(&path_key);
        if let Some(path) = self.template_paths.get(&path_key) {
            self.pixmap.stroke_path(
                path,
                paint,
                stroke,
                sk::Transform::from_translate(rect.x, rect.y),
                self.clip_mask.as_ref(),
            );
        }
    }

    pub(crate) fn fill_rect_impl(&mut self, rect: Rect, color: Color, border_radius: [f32; 4]) {
        // F-238: device-space fills shift into origin-local space
        // (band/sized-layer surfaces); the rounded branch shares
        // the shifted rect via fill_rounded_rect below.
        let rect = self.origin_shift(rect);
        let (r, g, b, a) = color.to_rgba8();
        let sk_color = sk::Color::from_rgba8(r, g, b, a);

        let rect_sk = match sk::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height) {
            Some(r) => r,
            None => return,
        };

        let max_r = border_radius.iter().cloned().fold(0.0, f32::max);
        if max_r > 0.0 {
            let mut paint = sk::Paint::default();
            paint.set_color(sk_color);
            paint.anti_alias = true;
            self.fill_rounded_rect(rect, border_radius, &paint);
        } else if self.clip_pure_damage
            && self.origin == (0, 0)
            && a == 255
            && rect.x <= 0.0
            && rect.y <= 0.0
            && rect.x + rect.width >= self.pixmap.width() as f32
            && rect.y + rect.height >= self.pixmap.height() as f32
        {
            // Opaque full-surface backdrop (the compositor's bg fill)
            // under a pure damage clip: fill only the damage rects
            // directly. The masked tiny-skia fill would walk the
            // whole surface applying the mask per pixel. Boundary
            // pixels take the full color instead of the mask's AA
            // partial coverage (same +/-1 edge class as masked
            // rendering elsewhere in damage frames).
            let (sw, sh) = (self.pixmap.width() as usize, self.pixmap.height() as usize);
            let stride = sw * 4;
            let data = self.pixmap.data_mut();
            for i in 0..self.damage_rects.len() {
                let dr = self.damage_rects[i];
                let x0 = (dr.x.floor().max(0.0) as usize).min(sw);
                let y0 = (dr.y.floor().max(0.0) as usize).min(sh);
                let x1 = ((dr.x + dr.width).ceil().max(0.0) as usize).min(sw);
                let y1 = ((dr.y + dr.height).ceil().max(0.0) as usize).min(sh);
                for y in y0..y1 {
                    let s = y * stride + x0 * 4;
                    for px in data[s..s + (x1 - x0) * 4].chunks_exact_mut(4) {
                        px.copy_from_slice(&[r, g, b, a]);
                    }
                }
            }
        } else {
            let mut paint = sk::Paint::default();
            paint.set_color(sk_color);
            paint.anti_alias = true;
            self.pixmap.fill_rect(
                rect_sk,
                &paint,
                sk::Transform::identity(),
                self.clip_mask.as_ref(),
            );
        }
    }

    pub(crate) fn fill_gradient_impl(
        &mut self,
        rect: Rect,
        gradient: &Gradient,
        border_radius: [f32; 4],
    ) {
        // F-238: shift rect + gradient anchor points into
        // origin-local space so sampling stays device-consistent.
        let gradient_owned;
        let (rect, gradient) = if self.origin != (0, 0) {
            let (dx, dy) = (-(self.origin.0 as f32), -(self.origin.1 as f32));
            gradient_owned = translate_gradient(gradient, dx, dy);
            (self.origin_shift(rect), &gradient_owned)
        } else {
            (rect, gradient)
        };
        let rect_sk = match sk::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height) {
            Some(r) => r,
            None => return,
        };

        // F-042 Decal: tiny-skia cannot cut the domain, so route
        // through the analytical sampler (identity transform), which
        // evaluates the core spread-aware sampler per pixel.
        // F-059: same route when stop alphas vary (tiny-skia
        // interpolates straight, core premultiplied).
        // F-061: focal radials (tiny-skia build uses start radius 0).
        let focal = matches!(&gradient, Gradient::Radial(r) if r.focal_radius > 0.0);
        if gradient.spread() == bitras_core::color::GradientSpread::Decal
            || stops_have_varying_alpha(gradient)
            || focal
            || gradient.dither()
            || gradient.interp_space() != bitras_core::color::InterpSpace::Srgb
        {
            self.fill_gradient_transformed_impl(
                rect,
                gradient,
                border_radius,
                [
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
                ],
            );
            return;
        }

        let Some(shader) = build_skia_shader(gradient) else {
            return;
        };

        let paint = sk::Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };

        let max_r = border_radius.iter().cloned().fold(0.0, f32::max);
        // Pure-damage interior: the damage mask is opaque over the
        // whole rect, so the masked pipeline can be skipped entirely.
        let interior = self.rect_inside_damage(rect.x, rect.y, rect.width, rect.height);
        if max_r > 0.0 {
            if interior {
                let saved = self.clip_mask.take();
                self.fill_rounded_rect(rect, border_radius, &paint);
                self.clip_mask = saved;
            } else {
                self.fill_rounded_rect(rect, border_radius, &paint);
            }
        } else {
            self.pixmap.fill_rect(
                rect_sk,
                &paint,
                sk::Transform::identity(),
                if interior {
                    None
                } else {
                    self.clip_mask.as_ref()
                },
            );
        }
    }

    /// Fill a gradient whose local paint coordinates are mapped by a node
    /// transform.
    ///
    /// Affine transforms go through tiny-skia with the same transform applied
    /// to both the path and the shader (exact, tile-friendly). A projective
    /// transform has no tiny-skia shader equivalent: the projected outline
    /// supplies an anti-aliased coverage mask and each covered pixel maps back
    /// through the inverse homography to sample the analytical gradient. That
    /// keeps 2.5D gradients exact on the CPU instead of substituting their
    /// screen AABB, at a cost proportional to the panel's covered pixels.
    pub(crate) fn fill_gradient_transformed_impl(
        &mut self,
        rect: Rect,
        gradient: &Gradient,
        border_radius: [f32; 4],
        transform: [f32; 16],
    ) {
        // F-238: rect/gradient stay local; the effective matrix
        // gains the origin translation (T(-origin) * transform).
        let transform = if self.origin != (0, 0) {
            let t: [f32; 16] = [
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
                -(self.origin.0 as f32),
                -(self.origin.1 as f32),
                0.0,
                1.0,
            ];
            compose_mat4(&t, &transform)
        } else {
            transform
        };
        let Some(rect_sk) = sk::Rect::from_xywh(rect.x, rect.y, rect.width, rect.height) else {
            return;
        };
        let Some(shader) = build_skia_shader(gradient) else {
            return;
        };
        let paint = sk::Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };

        // Affine (including a constant projective scale): tiny-skia applies
        // the transform to the paint shader as well, so no resampling is
        // involved.
        // Decal (F-042) and varying-alpha gradients (F-059) must
        // take the analytical branch below even when affine: the
        // tiny-skia shader path cannot cut the out-of-domain region
        // transparent, and interpolates straight-alpha where the
        // core sampler is premultiplied.
        if gradient.spread() != bitras_core::color::GradientSpread::Decal
            && !stops_have_varying_alpha(gradient)
            && !gradient.dither()
            && !matches!(&gradient, Gradient::Radial(r) if r.focal_radius > 0.0)
            && gradient.interp_space() == bitras_core::color::InterpSpace::Srgb
        {
            if let Some([sx, ky, kx, sy, tx, ty]) =
                bitras_core::gradient::affine_row_transform(&transform)
            {
                let Some(path) = build_rounded_rect_path(rect_sk, border_radius) else {
                    return;
                };
                self.pixmap.fill_path(
                    &path,
                    &paint,
                    sk::FillRule::Winding,
                    sk::Transform::from_row(sx, ky, kx, sy, tx, ty),
                    self.clip_mask.as_ref(),
                );
                return;
            }
        }

        // Projective: clip the local outline at the horizon, rasterize it into
        // a coverage mask, then inverse-map every covered pixel to local
        // coordinates and evaluate the gradient there.
        let Some(inverse) = bitras_core::gradient::inverse_homography(&transform) else {
            return;
        };
        let outline = bitras_core::gradient::project_outline(
            &bitras_core::gradient::rounded_rect_outline(rect, border_radius),
            &transform,
        );
        if outline.len() < 3 {
            return;
        }
        let mut builder = sk::PathBuilder::new();
        builder.move_to(outline[0].0, outline[0].1);
        for &(x, y) in &outline[1..] {
            builder.line_to(x, y);
        }
        builder.close();
        let Some(path) = builder.finish() else {
            return;
        };

        let (width, height) = (self.pixmap.width(), self.pixmap.height());
        // D-31: reuse one surface-sized coverage mask across draws. A
        // fresh `Mask::new` zeroes width*height bytes per analytical
        // gradient, which is megabytes on a 4K surface for a small panel.
        // The stored dirty rect is the footprint of the previous path, so
        // reuse only clears what the last draw touched.
        let mut mask = match self.gradient_scratch.take() {
            Some((mut mask, dirty)) if mask.width() == width && mask.height() == height => {
                Self::clear_mask_rect(&mut mask, dirty);
                mask
            }
            _ => match sk::Mask::new(width, height) {
                Some(mask) => mask,
                None => return,
            },
        };
        mask.fill_path(
            &path,
            sk::FillRule::Winding,
            true,
            sk::Transform::identity(),
        );

        let bounds = path.bounds();
        if !bounds.width().is_finite() || !bounds.height().is_finite() {
            return;
        }
        let x0 = bounds.left().floor().clamp(0.0, width as f32) as u32;
        let y0 = bounds.top().floor().clamp(0.0, height as f32) as u32;
        let x1 = bounds.right().ceil().clamp(0.0, width as f32) as u32;
        let y1 = bounds.bottom().ceil().clamp(0.0, height as f32) as u32;
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let clip = {
            // Destination bbox from the projected outline: when it
            // lies in the pure-damage interior the clip mask is
            // opaque over every covered pixel, so skip its multiply.
            let (mut bx0, mut by0, mut bx1, mut by1) = (
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            );
            for &(ox, oy) in &outline {
                bx0 = bx0.min(ox);
                by0 = by0.min(oy);
                bx1 = bx1.max(ox);
                by1 = by1.max(oy);
            }
            if self.rect_inside_damage(bx0, by0, bx1 - bx0, by1 - by0) {
                None
            } else {
                self.clip_mask.as_ref()
            }
        };
        let mask_data = mask.data();
        let data = self.pixmap.data_mut();
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = (y * width + x) as usize;
                let mut coverage = mask_data[idx] as u16;
                if coverage == 0 {
                    continue;
                }
                if let Some(clip) = clip {
                    coverage = (coverage * clip.data()[idx] as u16 + 127) / 255;
                    if coverage == 0 {
                        continue;
                    }
                }
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let Some((lx, ly)) = bitras_core::gradient::inverse_project(&inverse, px, py)
                else {
                    continue;
                };
                let color = bitras_core::gradient::sample(gradient, lx, ly);
                let alpha = (color.a * coverage as f32 / 255.0).clamp(0.0, 1.0);
                if alpha <= 0.0 {
                    continue;
                }
                let base = idx * 4;
                let inv = 1.0 - alpha;
                let dst = [
                    data[base] as f32 / 255.0,
                    data[base + 1] as f32 / 255.0,
                    data[base + 2] as f32 / 255.0,
                    data[base + 3] as f32 / 255.0,
                ];
                let out = [
                    color.r * alpha + dst[0] * inv,
                    color.g * alpha + dst[1] * inv,
                    color.b * alpha + dst[2] * inv,
                    alpha + dst[3] * inv,
                ];
                // F-068: ordered-dithered final quantization breaks
                // gradient banding on this float path (alpha plain).
                for (channel, value) in out.iter().enumerate() {
                    data[base + channel] = if channel < 3 {
                        bitras_core::dither::quantize_channel(*value, x, y)
                    } else {
                        (value * 255.0).round().clamp(0.0, 255.0) as u8
                    };
                }
            }
        }

        // D-31: keep the mask for the next analytical gradient and record
        // the footprint this path touched (padded one pixel for AA). The
        // next reuse clears only this rect instead of the whole surface.
        let dx0 = x0.saturating_sub(1);
        let dy0 = y0.saturating_sub(1);
        let dx1 = x1.saturating_add(1).min(width);
        let dy1 = y1.saturating_add(1).min(height);
        if let Some(dirty) = sk::IntRect::from_xywh(dx0 as i32, dy0 as i32, dx1 - dx0, dy1 - dy0) {
            self.gradient_scratch = Some((mask, dirty));
        }
    }

    pub(crate) fn stroke_rect_impl(
        &mut self,
        rect: Rect,
        color: Color,
        width: f32,
        radii: [f32; 4],
    ) {
        let (r, g, b, a) = color.to_rgba8();
        let sk_color = sk::Color::from_rgba8(r, g, b, a);

        // Square borders use four inset edges, the same contract as OpenGL
        // and Raven's SDF (`d + border_width`): the stroke starts at the rect
        // edge and stays inside it. The centered path stroke below is kept
        // for rounded corners (matches OpenGL's path stroke) and for the
        // width-0 hairline case.
        let max_r = radii.iter().cloned().fold(0.0, f32::max);
        if max_r <= 0.5 && width.is_finite() && width > 0.0 {
            let edges = [
                Rect::new(rect.x, rect.y, rect.width, width),
                Rect::new(rect.x, rect.y + rect.height - width, rect.width, width),
                Rect::new(rect.x, rect.y + width, width, rect.height - 2.0 * width),
                Rect::new(
                    rect.x + rect.width - width,
                    rect.y + width,
                    width,
                    rect.height - 2.0 * width,
                ),
            ];
            for edge in edges {
                if edge.width > 0.0 && edge.height > 0.0 {
                    self.fill_rect_impl(edge, color, [0.0; 4]);
                }
            }
            return;
        }

        let mut paint = sk::Paint::default();
        paint.set_color(sk_color);
        paint.anti_alias = true;

        let stroke = sk::Stroke {
            width,
            ..Default::default()
        };

        // Uses the clip mask like the fill path does (R2: previously None).
        let rect = self.origin_shift(rect);
        self.stroke_rounded_rect(rect, radii, &paint, &stroke);
    }
}
