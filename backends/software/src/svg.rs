//! SVG document rendering for `SoftwareBackend` (split
//! from `lib.rs`, WP-19 pure move).

use super::*;

impl SoftwareBackend {
    /// Render an SVG document by rasterizing each element.
    /// F-095 eligibility: meet/none fit, no element transforms,
    /// no text elements (bbox skips them), and the naive bbox
    /// inside the viewBox -- then painted pixels cannot escape
    /// the destination rect, so a rect-sized raster is exact.
    fn svg_cacheable(document: &SvgDocument) -> bool {
        use bitras_core::svg::{PreserveAspectRatio, SvgElement};
        if matches!(document.preserve_aspect, PreserveAspectRatio::Slice(_)) {
            return false;
        }
        fn no_transforms(elems: &[SvgElement]) -> bool {
            elems.iter().all(|e| match e {
                SvgElement::Shape(s) => s.transform.is_none_or(|t| t.is_identity()),
                SvgElement::Group(g) => {
                    g.transform.is_none_or(|t| t.is_identity()) && no_transforms(&g.children)
                }
                SvgElement::Image(img) => img.transform.is_none_or(|t| t.is_identity()),
                SvgElement::Text(_) => false,
            })
        }
        if !no_transforms(&document.elements) {
            return false;
        }
        let Some(bb) = document.bounding_box() else {
            return false;
        };
        let (vb_x, vb_y, vb_w, vb_h) = document.viewport();
        bb.x >= vb_x - 0.01
            && bb.y >= vb_y - 0.01
            && bb.right() <= vb_x + vb_w + 0.01
            && bb.bottom() <= vb_y + vb_h + 0.01
    }

    /// F-095 (#53, software scope): raster-cached SVG draw.
    /// Cacheable only for integral, unrotated, transform-free
    /// rects (the common static case); everything else goes
    /// straight to [`Self::draw_svg_impl`]. Misses render into a
    /// scratch pixmap at the origin (unclipped -- the clip applies
    /// at blit time), cache it, then blit like a hit.
    /// WP-04 root clip: SVG content is clipped to the (possibly
    /// rotated, active-transform-mapped) destination rect, matching
    /// the outer `<svg>` viewport semantics, so elements that
    /// overflow the viewBox cannot paint outside the rect on any
    /// path (raster-cache scratch, direct impl, rotated). The
    /// previous clip is restored exactly afterwards; the temporary
    /// mask is recycled into `clip_buffer`.
    pub(crate) fn draw_svg_cached(
        &mut self,
        rect: &bitras_core::geometry::Rect,
        document: &std::sync::Arc<SvgDocument>,
        rotation: f32,
    ) {
        // Mirror `draw_svg_impl`'s rotation gate: geometric
        // rotation only applies under `svg-color-rotation`;
        // clipping to a rotated rect while painting unrotated
        // (or vice versa) would cut/keep the wrong corners.
        let effective_rotation = if cfg!(feature = "svg-color-rotation") && rotation.is_finite() {
            rotation
        } else {
            0.0
        };
        let Some(clip_path) = self.svg_viewport_clip_path(rect, effective_rotation) else {
            self.draw_svg_cached_inner(rect, document, rotation);
            return;
        };
        // Intersect in place (never hide the active mask): inner
        // paths -- the raster-cache blit, layer composites -- read
        // `clip_mask` as the current clip. With no active clip the
        // rect mask is installed and recycled via `reset_clip_mask`;
        // with one, it is cloned for exact restoration (the
        // intersected original is dropped after the draw).
        let saved = if self.clip_mask.is_some() {
            Some((
                self.clip_mask.clone(),
                self.clip_dirty,
                self.clip_pure_damage,
            ))
        } else {
            None
        };
        // `svg_viewport_clip_path` yields pixmap-space points;
        // zero `origin` around the install so
        // `set_clip_path_impl_op`'s own origin translation does not
        // shift them a second time. The real origin is restored
        // before the inner draw (fills/clips there account for it
        // through their usual paths).
        let saved_origin = self.origin;
        self.origin = (0, 0);
        self.set_clip_path_impl_op(
            &clip_path,
            ClipRule::NonZero,
            bitras_core::scene::ClipCombine::Intersect,
        );
        self.origin = saved_origin;
        self.draw_svg_cached_inner(rect, document, rotation);
        match saved {
            Some((mask, dirty, pure_damage)) => {
                self.clip_mask = mask;
                self.clip_dirty = dirty;
                self.clip_pure_damage = pure_damage;
            }
            None => self.reset_clip_mask(),
        }
    }

    /// Device-space destination-rect polygon for the root clip:
    /// rect corners rotated about the rect center (the same
    /// rotation `draw_svg_impl` applies to content), then mapped
    /// through the active transform stack. `None` under perspective
    /// (no affine polygon is exact there; keep prior behavior).
    fn svg_viewport_clip_path(
        &self,
        rect: &bitras_core::geometry::Rect,
        rotation: f32,
    ) -> Option<Path2D> {
        if !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.width.is_finite()
            || !rect.height.is_finite()
            || rect.width < 0.0
            || rect.height < 0.0
        {
            return None;
        }
        let (sin, cos) = if rotation.is_finite() && rotation != 0.0 {
            rotation.sin_cos()
        } else {
            (0.0, 1.0)
        };
        let cx = rect.x + rect.width * 0.5;
        let cy = rect.y + rect.height * 0.5;
        let corners = [
            (rect.x, rect.y),
            (rect.x + rect.width, rect.y),
            (rect.x + rect.width, rect.y + rect.height),
            (rect.x, rect.y + rect.height),
        ];
        let mapped = |x: f32, y: f32| {
            let (dx, dy) = (x - cx, y - cy);
            (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
        };
        let device: Vec<(f32, f32)> = match self.transform_stack.last() {
            None => corners.iter().map(|&(x, y)| mapped(x, y)).collect(),
            Some(m) => {
                if m[3].abs() > 1e-6 || m[7].abs() > 1e-6 || m[11].abs() > 1e-6 || m[15] == 0.0 {
                    return None;
                }
                let inv_w = 1.0 / m[15];
                corners
                    .iter()
                    .map(|&(x, y)| {
                        let (lx, ly) = mapped(x, y);
                        (
                            (m[0] * lx + m[4] * ly + m[12]) * inv_w,
                            (m[1] * lx + m[5] * ly + m[13]) * inv_w,
                        )
                    })
                    .collect()
            }
        };
        let mut path = Path2D::new();
        for (i, &(x, y)) in device.iter().enumerate() {
            // Convert to pixmap space: with a sized layer open the
            // stack already carries `T(-origin)`; in banded frames
            // (origin set, no stack entry) it does not.
            let (x, y) = if self.origin != (0, 0) && !self.origin_on_transform_stack() {
                (x - self.origin.0 as f32, y - self.origin.1 as f32)
            } else {
                (x, y)
            };
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        path.close();
        Some(path)
    }

    /// Whether a sized-layer `T(-origin)` push is currently on the
    /// transform stack (last tuple field of each `layer_stack`
    /// entry is `pushed_translate`, see `push_layer`).
    fn origin_on_transform_stack(&self) -> bool {
        self.layer_stack.iter().any(|entry| entry.13)
    }

    pub(crate) fn draw_svg_cached_inner(
        &mut self,
        rect: &bitras_core::geometry::Rect,
        document: &std::sync::Arc<SvgDocument>,
        rotation: f32,
    ) {
        let integral = rect.x.fract() == 0.0
            && rect.y.fract() == 0.0
            && rect.width.fract() == 0.0
            && rect.height.fract() == 0.0
            && rect.width > 0.0
            && rect.height > 0.0
            && rect.width < 4096.0
            && rect.height < 4096.0;
        if !integral
            || rotation != 0.0
            || self.active_transform().is_some()
            || !Self::svg_cacheable(document)
        {
            self.draw_svg_impl(rect, document, rotation);
            return;
        }
        let key = [
            rect.x.to_bits(),
            rect.y.to_bits(),
            rect.width.to_bits(),
            rect.height.to_bits(),
        ];
        if let Some(idx) = self.svg_raster_cache.iter().position(|(d, k, _)| {
            std::sync::Arc::as_ptr(d) == std::sync::Arc::as_ptr(document) && *k == key
        }) {
            // LRU: a hit moves to the back so a hot raster survives eviction.
            let entry = self.svg_raster_cache.remove(idx);
            let hit = entry.2.clone();
            self.svg_raster_cache.push(entry);
            self.svg_raster_hits += 1;
            self.pixmap.draw_pixmap(
                rect.x as i32,
                rect.y as i32,
                hit.as_ref(),
                &sk::PixmapPaint::default(),
                sk::Transform::identity(),
                self.clip_mask.as_ref(),
            );
            return;
        }
        let (w, h) = (rect.width as u32, rect.height as u32);
        let Some(mut scratch) = sk::Pixmap::new(w, h) else {
            self.draw_svg_impl(rect, document, rotation);
            return;
        };
        scratch.fill(sk::Color::TRANSPARENT);
        let saved_clip = self.clip_mask.take();
        let real = std::mem::replace(&mut self.pixmap, scratch);
        let origin_rect = bitras_core::geometry::Rect::new(0.0, 0.0, rect.width, rect.height);
        self.draw_svg_impl(&origin_rect, document, rotation);
        scratch = std::mem::replace(&mut self.pixmap, real);
        self.clip_mask = saved_clip;
        while self.svg_raster_cache.len() >= 8 {
            self.svg_raster_cache.remove(0);
        }
        self.svg_raster_cache
            .push((std::sync::Arc::clone(document), key, scratch.clone()));
        self.pixmap.draw_pixmap(
            rect.x as i32,
            rect.y as i32,
            scratch.as_ref(),
            &sk::PixmapPaint::default(),
            sk::Transform::identity(),
            self.clip_mask.as_ref(),
        );
    }

    pub(crate) fn draw_svg_impl(
        &mut self,
        rect: &bitras_core::geometry::Rect,
        document: &SvgDocument,
        rotation: f32,
    ) {
        // D18: the document's preserveAspectRatio decides whether the fit
        // letterboxes (meet), crops (slice) or stretches (none).
        let Some(fit) = document.fit_to_rect(rect) else {
            return;
        };
        let (vb_x, vb_y, _, _) = document.viewport();
        let base = sk::Transform::from_scale(fit.scale_x, fit.scale_y).post_translate(
            fit.offset_x - vb_x * fit.scale_x,
            fit.offset_y - vb_y * fit.scale_y,
        );
        #[cfg(feature = "svg-color-rotation")]
        let transform = if rotation.is_finite() && rotation != 0.0 {
            let cx = rect.x + rect.width * 0.5;
            let cy = rect.y + rect.height * 0.5;
            sk::Transform::from_rotate_at(rotation.to_degrees(), cx, cy).pre_concat(base)
        } else {
            base
        };
        #[cfg(not(feature = "svg-color-rotation"))]
        let transform = {
            let _ = rotation;
            base
        };
        // D5: apply the node matrix after the SVG's viewBox -> destination
        // mapping (rotation around the destination rect included).
        let transform = match self.active_transform() {
            Some(active) => active.pre_concat(transform),
            None => transform,
        };

        for elem in &document.elements {
            self.render_svg_element(elem, &transform, 1.0, SvgTransform::IDENTITY);
        }
    }

    /// Render a single SVG element (recursive for groups).
    fn render_svg_element(
        &mut self,
        elem: &SvgElement,
        transform: &sk::Transform,
        parent_alpha: f32,
        local: SvgTransform,
    ) {
        match elem {
            SvgElement::Shape(shape) => {
                let Some(sk_path) = Self::path2d_to_sk(&shape.path) else {
                    return;
                };
                // D12: element then group transforms apply in user space,
                // before the viewBox -> destination base transform.
                let effective = local.then(shape.transform.unwrap_or_default());
                let t = if effective.is_identity() {
                    *transform
                } else {
                    transform.pre_concat(sk::Transform::from_row(
                        effective.a,
                        effective.b,
                        effective.c,
                        effective.d,
                        effective.e,
                        effective.f,
                    ))
                };
                // Degenerate fills (zero-area leftovers such as open line
                // subpaths) only spam the rasterizer with no pixels: skip the
                // fill, keep the stroke. Subpixel threshold -- a fill narrower
                // than half a pixel cannot cover any pixel center. This also
                // provably silences tiny-skia's "cannot be filled" warn path
                // (fires below 1/4096 px; 0.5 is 2000x stricter), so SVG icon
                // captures stay warning-free.
                let bounds = sk_path.bounds();
                let fill_viable = bounds.width() >= 0.5 && bounds.height() >= 0.5;
                if let Some(fill_color) = shape.fill.filter(|_| fill_viable) {
                    let (r, g, b, a) = fill_color.to_rgba8();
                    let alpha = (shape.fill_opacity * parent_alpha).clamp(0.0, 1.0) * 255.0;
                    let combined = (a as u16 * alpha as u16 / 255) as u8;
                    let mut paint = sk::Paint::default();
                    paint.set_color_rgba8(r, g, b, combined);
                    paint.anti_alias = true;
                    let fill_rule = match shape.fill_rule {
                        ClipRule::EvenOdd | ClipRule::InverseEvenOdd => sk::FillRule::EvenOdd,
                        ClipRule::NonZero | ClipRule::InverseNonZero => sk::FillRule::Winding,
                    };
                    // F-022: honour an active SetClipPath mask (the split
                    // emits clipped shapes as bracketed DrawSvg chunks).
                    let _ = fill_rule;
                    self.fill_path_rule(&sk_path, &paint, shape.fill_rule, t);
                }
                if let Some(stroke_color) = shape.stroke {
                    let (r, g, b, a) = stroke_color.to_rgba8();
                    let alpha = (shape.stroke_opacity * parent_alpha).clamp(0.0, 1.0) * 255.0;
                    let combined = (a as u16 * alpha as u16 / 255) as u8;
                    let mut paint = sk::Paint::default();
                    paint.set_color_rgba8(r, g, b, combined);
                    paint.anti_alias = true;
                    // F-029 (#72): non-scaling-stroke counters the paint
                    // transform's average scale so width/dash land in
                    // device pixels (exact for uniform scales, which is
                    // what viewBox fits produce).
                    let (eff_width, eff_dash) = if shape.non_scaling_stroke {
                        let s = (t.sx * t.sy - t.kx * t.ky).abs().sqrt();
                        if s > 1e-6 && s.is_finite() {
                            (
                                shape.stroke_width / s,
                                shape.dash.as_ref().map(|d| d.scaled(1.0 / s)),
                            )
                        } else {
                            (shape.stroke_width, shape.dash.clone())
                        }
                    } else {
                        (shape.stroke_width, shape.dash.clone())
                    };
                    let stroke = sk_stroke(
                        eff_width,
                        shape.line_cap,
                        shape.line_join,
                        shape.miter_limit,
                        eff_dash.as_ref(),
                    );
                    self.pixmap
                        .stroke_path(&sk_path, &paint, &stroke, t, self.clip_mask.as_ref());
                }
            }
            SvgElement::Group(group) => {
                // D12: nested group transforms accumulate parent-first.
                let child_transform = local.then(group.transform.unwrap_or_default());
                let child_alpha = SvgDocument::inherited_group_alpha(parent_alpha, group.opacity);
                for child in &group.children {
                    self.render_svg_element(child, transform, child_alpha, child_transform);
                }
            }
            // F-023: images paint via split-emitted DrawImage commands.
            SvgElement::Image(_) => {}
            SvgElement::Text(_) => {}
        }
    }
}
