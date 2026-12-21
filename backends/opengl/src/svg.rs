//! SVG document rendering for `OpenGLBackend` (raster-cache
//! scratch path + direct tessellation; split from `lib.rs`,
//! WP-19 pure move).

use super::*;

impl OpenGLBackend {
    /// F-111 (#53 GL slice): raster-cached SVG draw, mirroring the
    /// software eligibility rules. Misses render into a
    /// rect-sized scratch FBO at the origin, then blit.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn draw_svg_cached(
        &mut self,
        rect: &Rect,
        document: &std::sync::Arc<SvgDocument>,
        rotation: f32,
    ) {
        use bitras_core::svg::{PreserveAspectRatio, SvgElement};
        fn svg_cacheable(document: &SvgDocument) -> bool {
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
            || !svg_cacheable(document)
        {
            self.render_svg(rect, document, rotation);
            return;
        }
        let (w, h) = (rect.width as u32, rect.height as u32);
        let key = [
            rect.x.to_bits(),
            rect.y.to_bits(),
            rect.width.to_bits(),
            rect.height.to_bits(),
        ];
        let hit_pos = self.svg_raster_cache.iter().position(|(d, k, _)| {
            std::sync::Arc::as_ptr(d) == std::sync::Arc::as_ptr(document) && *k == key
        });
        if let Some(pos) = hit_pos {
            self.svg_raster_hits += 1;
            // F-119: LRU touch (move to MRU end).
            let entry = self.svg_raster_cache.remove(pos);
            let tex = entry.2.tex;
            self.svg_raster_cache.push(entry);
            self.flush();
            // Bind the composite target (main or enclosing layer fbo):
            // flush_inner draws to whatever is bound.
            let target = self.layer_targets.last().copied().unwrap_or(self.fbo);
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
            push_textured_quad(
                &mut self.vertices,
                rect.x,
                rect.y,
                rect.x + rect.width,
                rect.y + rect.height,
                0.0,
                1.0,
                1.0,
                0.0,
                255,
                255,
                255,
                255,
            );
            self.flush_inner(Some(tex), true);
            return;
        }
        // D-31: the scratch render uses local coords; the enclosing
        // layer's projection offset must not leak into it (nor be
        // baked into the cached scratch's recorded origin).
        let saved_proj_offset = self.proj_offset;
        self.proj_offset = (0.0, 0.0);
        let Some(scratch) = self.make_sized_fbo(w, h) else {
            self.proj_offset = saved_proj_offset;
            self.render_svg(rect, document, rotation);
            return;
        };
        // Render at the origin into the scratch (swap FBO + surface
        // size + clip depth, mirroring the software scratch swap).
        let saved_fbo = self.fbo;
        let saved_w = self.width;
        let saved_h = self.height;
        let saved_depth = self.clip_depth;
        // Take rect clips without recomputing scissor: the smaller
        // scratch keeps legacy GL scissor values (damage) as-is.
        let saved_rects = std::mem::take(&mut self.clip_rects);
        self.fbo = scratch.fbo;
        self.width = w;
        self.height = h;
        self.clip_depth = 0;
        // The scissor box is computed against the main surface;
        // inside the smaller scratch FBO it can fall entirely
        // outside the target, which would make the clear below a
        // no-op and leave the stencil buffer dirty for
        // `render_fill_path` (it assumes a clean winding field).
        // Disable it for the whole scratch render; the restored
        // `apply_scissor` below re-applies the surface scissor
        // for the composite blit.
        self.gl.disable(glow::SCISSOR_TEST);
        {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scratch.fbo));
            gl.viewport(0, 0, w as i32, h as i32);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        }
        self.apply_clip_state(0);
        let origin_rect = Rect::new(0.0, 0.0, rect.width, rect.height);
        self.render_svg(&origin_rect, document, 0.0);
        self.flush();
        self.fbo = saved_fbo;
        self.width = saved_w;
        self.height = saved_h;
        self.proj_offset = saved_proj_offset;
        // F-162a: restore the surface viewport. The scratch pass set
        // `viewport(0, 0, w, h)` for the destination-sized FBO; leaving it
        // made the composite land in a shrunken corner (an SVG drawn into a
        // rect smaller than the surface never reached its visible pixels).
        self.gl.viewport(0, 0, saved_w as i32, saved_h as i32);
        self.clip_depth = saved_depth;
        self.apply_clip_state(saved_depth);
        self.clip_rects = saved_rects;
        self.apply_scissor();
        // F-119: evict LRU entries past the byte/entry budget
        // (was: clear-all at 8 entries).
        {
            let cost = |k: &[u32; 4]| -> u64 {
                (f32::from_bits(k[2]).max(0.0) * f32::from_bits(k[3]).max(0.0) * 4.0) as u64
            };
            let new_cost = cost(&key);
            let mut total: u64 = self.svg_raster_cache.iter().map(|(_, k, _)| cost(k)).sum();
            while !self.svg_raster_cache.is_empty()
                && (self.svg_raster_cache.len() >= SVG_RASTER_CACHE_MAX_ENTRIES
                    || total + new_cost > SVG_RASTER_CACHE_MAX_BYTES)
            {
                let (_, k, old) = self.svg_raster_cache.remove(0);
                total -= cost(&k);
                self.gl.delete_texture(old.tex);
                self.gl.delete_renderbuffer(old.stencil);
                self.gl.delete_framebuffer(old.fbo);
            }
            if new_cost > SVG_RASTER_CACHE_MAX_BYTES {
                // Oversize entry: draw the composite from the render
                // just made, then recycle the scratch uncached. Fall
                // through with `scratch` consumed below via push --
                // instead delete here and redraw uncached.
                self.gl.delete_texture(scratch.tex);
                self.gl.delete_renderbuffer(scratch.stencil);
                self.gl.delete_framebuffer(scratch.fbo);
                self.render_svg(rect, document, rotation);
                return;
            }
        }
        let tex = scratch.tex;
        self.svg_raster_cache
            .push((std::sync::Arc::clone(document), key, scratch));
        // Rebind the composite target (the miss render left the
        // cache FBO bound; flush_inner draws to the bound target).
        let target = self.layer_targets.last().copied().unwrap_or(self.fbo);
        self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
        push_textured_quad(
            &mut self.vertices,
            rect.x,
            rect.y,
            rect.x + rect.width,
            rect.y + rect.height,
            0.0,
            1.0,
            1.0,
            0.0,
            255,
            255,
            255,
            255,
        );
        self.flush_inner(Some(tex), true);
    }

    /// Render an SVG document by converting each element to GL commands.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    unsafe fn render_svg(&mut self, rect: &Rect, document: &SvgDocument, rotation: f32) {
        // D18: preserveAspectRatio controls the fit: meet letterboxes,
        // slice crops, none stretches each axis.
        let Some(fit) = document.fit_to_rect(rect) else {
            return;
        };
        let (vb_x, vb_y, _, _) = document.viewport();

        for elem in &document.elements {
            self.render_svg_element(
                elem,
                fit.scale_x,
                fit.scale_y,
                fit.offset_x,
                fit.offset_y,
                vb_x,
                vb_y,
                1.0,
                rect,
                rotation,
                SvgTransform::IDENTITY,
            );
        }
    }

    #[cfg(feature = "svg-color-rotation")]
    fn rotate_about_center(path: &mut Path2D, cx: f32, cy: f32, cos: f32, sin: f32) {
        for cmd in path.commands.iter_mut() {
            match cmd {
                PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => {
                    let (dx, dy) = (*x - cx, *y - cy);
                    *x = cx + dx * cos - dy * sin;
                    *y = cy + dx * sin + dy * cos;
                }
                PathCommand::QuadTo(c1x, c1y, x, y) => {
                    let (d1x, d1y) = (*c1x - cx, *c1y - cy);
                    let (dx, dy) = (*x - cx, *y - cy);
                    *c1x = cx + d1x * cos - d1y * sin;
                    *c1y = cy + d1x * sin + d1y * cos;
                    *x = cx + dx * cos - dy * sin;
                    *y = cy + dx * sin + dy * cos;
                }
                PathCommand::ConicTo(c1x, c1y, x, y, _w) => {
                    let (d1x, d1y) = (*c1x - cx, *c1y - cy);
                    let (dx, dy) = (*x - cx, *y - cy);
                    *c1x = cx + d1x * cos - d1y * sin;
                    *c1y = cy + d1x * sin + d1y * cos;
                    *x = cx + dx * cos - dy * sin;
                    *y = cy + dx * sin + dy * cos;
                }
                PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    let (d1x, d1y) = (*c1x - cx, *c1y - cy);
                    let (d2x, d2y) = (*c2x - cx, *c2y - cy);
                    let (dx, dy) = (*x - cx, *y - cy);
                    *c1x = cx + d1x * cos - d1y * sin;
                    *c1y = cy + d1x * sin + d1y * cos;
                    *c2x = cx + d2x * cos - d2y * sin;
                    *c2y = cy + d2x * sin + d2y * cos;
                    *x = cx + dx * cos - dy * sin;
                    *y = cy + dx * sin + dy * cos;
                }
                PathCommand::Close => {}
            }
        }
    }

    /// Render a single SVG element recursively.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    #[allow(clippy::too_many_arguments)]
    unsafe fn render_svg_element(
        &mut self,
        elem: &SvgElement,
        sx: f32,
        sy: f32,
        tx: f32,
        ty: f32,
        vb_x: f32,
        vb_y: f32,
        parent_alpha: f32,
        rect: &Rect,
        rotation: f32,
        local: SvgTransform,
    ) {
        match elem {
            SvgElement::Shape(shape) => {
                // D12: element/group transforms compose in user space before
                // the viewBox -> destination mapping.
                let t = local.then(shape.transform.unwrap_or_default());
                let user_path = t.apply_path(&shape.path);
                let user_scale = t.scale_factor();
                // Transform path points: (pt - viewBox_origin) * scale + dest_offset
                let mut transformed = Path2D::new();
                for cmd in &user_path.commands {
                    match *cmd {
                        PathCommand::MoveTo(x, y) => {
                            transformed.move_to((x - vb_x) * sx + tx, (y - vb_y) * sy + ty);
                        }
                        PathCommand::LineTo(x, y) => {
                            transformed.line_to((x - vb_x) * sx + tx, (y - vb_y) * sy + ty);
                        }
                        PathCommand::QuadTo(cx, cy, x, y) => {
                            transformed.quad_to(
                                (cx - vb_x) * sx + tx,
                                (cy - vb_y) * sy + ty,
                                (x - vb_x) * sx + tx,
                                (y - vb_y) * sy + ty,
                            );
                        }
                        PathCommand::ConicTo(cx, cy, x, y, w) => {
                            transformed.conic_to(
                                (cx - vb_x) * sx + tx,
                                (cy - vb_y) * sy + ty,
                                (x - vb_x) * sx + tx,
                                (y - vb_y) * sy + ty,
                                w,
                            );
                        }
                        PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                            transformed.cubic_to(
                                (c1x - vb_x) * sx + tx,
                                (c1y - vb_y) * sy + ty,
                                (c2x - vb_x) * sx + tx,
                                (c2y - vb_y) * sy + ty,
                                (x - vb_x) * sx + tx,
                                (y - vb_y) * sy + ty,
                            );
                        }
                        PathCommand::Close => {
                            transformed.close();
                        }
                    }
                }

                #[cfg(feature = "svg-color-rotation")]
                if rotation.is_finite() && rotation != 0.0 {
                    let cx = rect.x + rect.width * 0.5;
                    let cy = rect.y + rect.height * 0.5;
                    Self::rotate_about_center(
                        &mut transformed,
                        cx,
                        cy,
                        rotation.cos(),
                        rotation.sin(),
                    );
                }
                #[cfg(not(feature = "svg-color-rotation"))]
                let _ = (rect, rotation);
                // D5: node matrix applies after viewBox->destination mapping.
                let matrix_scale = match self.active_transform() {
                    Some(m) => {
                        Self::apply_matrix_to_path(&mut transformed, &m);
                        (m[0] * m[5] - m[1] * m[4]).abs().sqrt().max(1e-6)
                    }
                    None => 1.0,
                };
                if let Some(fill_color) = shape.fill {
                    let opacity = (shape.fill_opacity * parent_alpha).clamp(0.0, 1.0);
                    let c = Color::rgba(
                        fill_color.r,
                        fill_color.g,
                        fill_color.b,
                        fill_color.a * opacity,
                    );
                    self.render_fill_path(&transformed, &c, shape.fill_rule);
                }

                if let Some(stroke_color) = shape.stroke {
                    let opacity = (shape.stroke_opacity * parent_alpha).clamp(0.0, 1.0);
                    let c = Color::rgba(
                        stroke_color.r,
                        stroke_color.g,
                        stroke_color.b,
                        stroke_color.a * opacity,
                    );
                    // F-029 (#72): non-scaling-stroke keeps device-pixel
                    // width (geometry is already transformed, so a raw
                    // width here is exactly the unscaled stroke).
                    let stroke_scale = if shape.non_scaling_stroke {
                        1.0
                    } else {
                        (sx + sy) * 0.5 * matrix_scale * user_scale
                    };
                    let scaled_width = shape.stroke_width * stroke_scale;
                    // D18/F-019: dash lengths share the stroke-width scale
                    // because the geometry is transformed before tessellation.
                    let dash = shape.dash.as_ref().map(|d| d.scaled(stroke_scale));
                    let triangles = bitras_core::tessellate::stroke_triangles(
                        &transformed,
                        scaled_width,
                        shape.line_cap,
                        shape.line_cap,
                        shape.line_join,
                        shape.miter_limit,
                        dash.as_ref(),
                    );
                    for tri in triangles.as_chunks::<3>().0.iter() {
                        for p in tri {
                            push_vert(&mut self.vertices, p[0], p[1], 0.0, 0.0, c.r, c.g, c.b, c.a);
                        }
                    }
                }
            }
            SvgElement::Group(group) => {
                let child_alpha = SvgDocument::inherited_group_alpha(parent_alpha, group.opacity);
                let child_local = local.then(group.transform.unwrap_or_default());
                for child in &group.children {
                    self.render_svg_element(
                        child,
                        sx,
                        sy,
                        tx,
                        ty,
                        vb_x,
                        vb_y,
                        child_alpha,
                        rect,
                        rotation,
                        child_local,
                    );
                }
            }
            // F-023: images paint via split-emitted DrawImage commands.
            SvgElement::Image(_) => {}
            SvgElement::Text(_) => {}
        }
    }
}
