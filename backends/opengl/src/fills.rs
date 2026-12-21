//! Rect/gradient fill and stroke-rect rendering for
//! `OpenGLBackend` (split from `lib.rs`, WP-19 pure move).

use super::*;

impl OpenGLBackend {
    /// Render a filled rectangle (solid color), honoring `border_radius`.
    ///
    /// Zero radii hit the fast path (`emit_rect_verts`). Rounded shapes are
    /// tessellated through the shared earcut path with a cache keyed by
    /// (w, h, radii), so the fixed OSK key geometry is triangulated once.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn render_fill_rect(
        &mut self,
        rect: &Rect,
        color: &Color,
        border_radius: [f32; 4],
    ) {
        if border_radius.iter().all(|&r| r <= 0.5) {
            emit_rect_verts(&mut self.vertices, rect, color.r, color.g, color.b, color.a);
            return;
        }
        let Some((points, triangles)) =
            self.rounded_rect_tessellation(rect.width, rect.height, border_radius)
        else {
            return;
        };
        self.push_tessellated_path(
            rect.x,
            rect.y,
            &points,
            &triangles,
            (color.r, color.g, color.b, color.a),
        );
    }

    /// Render a filled rectangle with a gradient. Linear ramps are baked into
    /// a triangle mesh with per-vertex colours (split at every stop, clipped
    /// to the rounded-rect outline); radial ramps stay per-pixel through the
    /// shader and use the tessellated rounded rect only for their coverage.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn render_fill_gradient(
        &mut self,
        rect: &Rect,
        gradient: &Gradient,
        border_radius: [f32; 4],
    ) {
        match gradient {
            Gradient::Linear(lg) => {
                if lg.dither {
                    self.flush();
                    let gl = &self.gl;
                    gl.use_program(Some(self.program));
                    if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                        gl.uniform_1_i32(Some(&loc), 1);
                    }
                }
                let mesh = bitras_core::gradient::linear_mesh(*rect, border_radius, lg);
                for v in mesh {
                    push_vert(
                        &mut self.vertices,
                        v.x,
                        v.y,
                        0.0,
                        0.0,
                        v.color.r,
                        v.color.g,
                        v.color.b,
                        v.color.a,
                    );
                }
                if lg.dither {
                    self.flush();
                    let gl = &self.gl;
                    gl.use_program(Some(self.program));
                    if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                        gl.uniform_1_i32(Some(&loc), 0);
                    }
                }
            }
            Gradient::Sweep(sg) => {
                if sg.dither {
                    self.flush();
                    let gl = &self.gl;
                    gl.use_program(Some(self.program));
                    if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                        gl.uniform_1_i32(Some(&loc), 1);
                    }
                }
                let mesh = bitras_core::gradient::sweep_mesh(*rect, border_radius, sg);
                for v in mesh {
                    push_vert(
                        &mut self.vertices,
                        v.x,
                        v.y,
                        0.0,
                        0.0,
                        v.color.r,
                        v.color.g,
                        v.color.b,
                        v.color.a,
                    );
                }
                if sg.dither {
                    self.flush();
                    let gl = &self.gl;
                    gl.use_program(Some(self.program));
                    if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                        gl.uniform_1_i32(Some(&loc), 0);
                    }
                }
            }
            Gradient::Radial(rg) => {
                if rg.stops.is_empty()
                    || !rg.radius.is_finite()
                    || rg.radius < 0.0
                    || (rg.radius == 0.0 && rg.focal_radius <= 0.0)
                {
                    return;
                }
                // D-11: gradients are open lists. The fixed-size uniform
                // arrays stay for the common <=32-stop fast path; wider
                // ramps use the shared mesh (which splits bands at every
                // stop) instead of truncating to the first 32.
                if rg.stops.len() > MAX_GL_SHADER_STOPS {
                    if rg.dither {
                        self.flush();
                        let gl = &self.gl;
                        gl.use_program(Some(self.program));
                        if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                            gl.uniform_1_i32(Some(&loc), 1);
                        }
                    }
                    let mesh = bitras_core::gradient::radial_mesh(*rect, border_radius, rg);
                    for v in mesh {
                        push_vert(
                            &mut self.vertices,
                            v.x,
                            v.y,
                            0.0,
                            0.0,
                            v.color.r,
                            v.color.g,
                            v.color.b,
                            v.color.a,
                        );
                    }
                    if rg.dither {
                        self.flush();
                        let gl = &self.gl;
                        gl.use_program(Some(self.program));
                        if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                            gl.uniform_1_i32(Some(&loc), 0);
                        }
                    }
                    return;
                }

                // Flush any pending geometry with default mode
                self.flush();

                let gl = &self.gl;

                // F-059 (bugfix): bind the program BEFORE setting
                // uniforms -- when the radial fill is the frame's
                // first draw, no prior flush bound it and the
                // uniform writes were lost (white quad).
                gl.use_program(Some(self.program));

                if let Some(loc) = gl.get_uniform_location(self.program, "u_mode") {
                    gl.uniform_1_i32(Some(&loc), 1);
                }
                // Center in pixel coords (passed via UVs)
                if let Some(loc) = gl.get_uniform_location(self.program, "u_rg_center") {
                    gl.uniform_2_f32(Some(&loc), rg.center.0, rg.center.1);
                }
                if let Some(loc) = gl.get_uniform_location(self.program, "u_rg_radius") {
                    gl.uniform_1_f32(Some(&loc), rg.radius);
                }
                // F-061: focal uniforms (bind happened above).
                {
                    let (fx, fy) = bitras_core::gradient::focal_point(rg);
                    if let Some(loc) = gl.get_uniform_location(self.program, "u_rg_focal") {
                        gl.uniform_2_f32(Some(&loc), fx, fy);
                    }
                    if let Some(loc) = gl.get_uniform_location(self.program, "u_rg_fradius") {
                        gl.uniform_1_f32(Some(&loc), rg.focal_radius);
                    }
                    if let Some(loc) = gl.get_uniform_location(self.program, "u_rg_interp") {
                        gl.uniform_1_i32(
                            Some(&loc),
                            match rg.interp {
                                bitras_core::color::InterpSpace::Srgb => 0,
                                bitras_core::color::InterpSpace::Oklab => 1,
                                bitras_core::color::InterpSpace::Lab => 2,
                                bitras_core::color::InterpSpace::Lch => 3,
                                bitras_core::color::InterpSpace::Hsl => 4,
                                bitras_core::color::InterpSpace::Hwb => 5,
                            },
                        );
                    }
                }
                // Upload stop colors and offsets (len checked above).
                let stop_count = rg.stops.len();
                let mut colors = [[0.0f32; 4]; MAX_GL_SHADER_STOPS];
                let mut offsets = [0.0f32; MAX_GL_SHADER_STOPS];
                for (i, stop) in rg.stops.iter().enumerate() {
                    let c = &stop.color;
                    colors[i] = [c.r, c.g, c.b, c.a];
                    offsets[i] = stop.offset;
                }
                if let Some(loc) = gl.get_uniform_location(self.program, "u_rg_stops") {
                    gl.uniform_4_f32_slice(
                        Some(&loc),
                        &colors.iter().flatten().copied().collect::<Vec<f32>>(),
                    );
                }
                if let Some(loc) = gl.get_uniform_location(self.program, "u_rg_offsets") {
                    gl.uniform_1_f32_slice(Some(&loc), &offsets);
                }
                if let Some(loc) = gl.get_uniform_location(self.program, "u_rg_stop_count") {
                    gl.uniform_1_i32(Some(&loc), stop_count as i32);
                }
                // F-020: tile the radial ramp beyond the gradient radius
                // (0 = Pad, 1 = Repeat, 2 = Reflect -- mirroring the GLSL).
                if let Some(loc) = gl.get_uniform_location(self.program, "u_rg_spread") {
                    gl.uniform_1_i32(
                        Some(&loc),
                        match rg.spread {
                            bitras_core::color::GradientSpread::Pad => 0,
                            bitras_core::color::GradientSpread::Repeat => 1,
                            bitras_core::color::GradientSpread::Reflect => 2,
                            bitras_core::color::GradientSpread::Decal => 3,
                        },
                    );
                }
                if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                    gl.uniform_1_i32(Some(&loc), i32::from(rg.dither));
                }

                // UVs are pixel coordinates: the fragment shader measures the
                // distance from the gradient centre per pixel. A plain quad
                // covers a square rect; a radius needs the rounded outline.
                let fit = rect.width.min(rect.height).abs() * 0.5;
                let radii = border_radius.map(|r| {
                    if r.is_finite() {
                        r.max(0.0).min(fit)
                    } else {
                        0.0
                    }
                });
                if radii.iter().all(|&r| r <= 0.5) {
                    let x0 = rect.x;
                    let y0 = rect.y;
                    let x1 = rect.x + rect.width;
                    let y1 = rect.y + rect.height;
                    let white = (1.0, 1.0, 1.0, 1.0);
                    // Triangle 1: TL, BL, BR
                    push_vert(
                        &mut self.vertices,
                        x0,
                        y0,
                        x0,
                        y0,
                        white.0,
                        white.1,
                        white.2,
                        white.3,
                    );
                    push_vert(
                        &mut self.vertices,
                        x0,
                        y1,
                        x0,
                        y1,
                        white.0,
                        white.1,
                        white.2,
                        white.3,
                    );
                    push_vert(
                        &mut self.vertices,
                        x1,
                        y1,
                        x1,
                        y1,
                        white.0,
                        white.1,
                        white.2,
                        white.3,
                    );
                    // Triangle 2: TL, BR, TR
                    push_vert(
                        &mut self.vertices,
                        x0,
                        y0,
                        x0,
                        y0,
                        white.0,
                        white.1,
                        white.2,
                        white.3,
                    );
                    push_vert(
                        &mut self.vertices,
                        x1,
                        y1,
                        x1,
                        y1,
                        white.0,
                        white.1,
                        white.2,
                        white.3,
                    );
                    push_vert(
                        &mut self.vertices,
                        x1,
                        y0,
                        x1,
                        y0,
                        white.0,
                        white.1,
                        white.2,
                        white.3,
                    );
                } else if let Some((points, triangles)) =
                    self.rounded_rect_tessellation(rect.width, rect.height, radii)
                {
                    let white = (1.0, 1.0, 1.0, 1.0);
                    for &idx in &triangles {
                        let (px, py) = points[idx as usize];
                        let x = px + rect.x;
                        let y = py + rect.y;
                        push_vert(
                            &mut self.vertices,
                            x,
                            y,
                            x,
                            y,
                            white.0,
                            white.1,
                            white.2,
                            white.3,
                        );
                    }
                }

                // Flush with radial gradient mode
                self.flush();

                // Reset to default mode (re-borrow: flush took &mut self)
                let gl = &self.gl;
                if let Some(loc) = gl.get_uniform_location(self.program, "u_mode") {
                    gl.uniform_1_i32(Some(&loc), 0);
                }
                if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                    gl.uniform_1_i32(Some(&loc), 0);
                }
            }
        }
    }

    /// Render a gradient whose local paint coordinates are mapped by a node
    /// transform. The shared mesh handles affine and projective cases, so this
    /// path never falls back to the transformed AABB.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn render_fill_gradient_transformed(
        &mut self,
        rect: &Rect,
        gradient: &Gradient,
        border_radius: [f32; 4],
        transform: &[f32; 16],
    ) {
        if gradient.dither() {
            self.flush();
            let gl = &self.gl;
            gl.use_program(Some(self.program));
            if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                gl.uniform_1_i32(Some(&loc), 1);
            }
        }
        let mesh =
            bitras_core::gradient::transformed_mesh(*rect, border_radius, gradient, transform);
        for v in mesh {
            push_vert(
                &mut self.vertices,
                v.x,
                v.y,
                0.0,
                0.0,
                v.color.r,
                v.color.g,
                v.color.b,
                v.color.a,
            );
        }
        if gradient.dither() {
            self.flush();
            let gl = &self.gl;
            gl.use_program(Some(self.program));
            if let Some(loc) = gl.get_uniform_location(self.program, "u_dither") {
                gl.uniform_1_i32(Some(&loc), 0);
            }
        }
    }

    /// Render a rectangle stroke (4 thin filled rectangles).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn render_stroke_rect(
        &mut self,
        rect: &Rect,
        color: &Color,
        width: f32,
        border_radius: [f32; 4],
    ) {
        let w = width;
        if border_radius.iter().all(|&r| r <= 0.5) {
            // Top edge
            let top = Rect::new(rect.x, rect.y, rect.width, w);
            // Bottom edge
            let bottom = Rect::new(rect.x, rect.y + rect.height - w, rect.width, w);
            // Left edge (between top and bottom)
            let left = Rect::new(rect.x, rect.y + w, w, rect.height - 2.0 * w);
            // Right edge
            let right = Rect::new(
                rect.x + rect.width - w,
                rect.y + w,
                w,
                rect.height - 2.0 * w,
            );

            for edge in [&top, &bottom, &left, &right] {
                if edge.width > 0.0 && edge.height > 0.0 {
                    emit_rect_verts(&mut self.vertices, edge, color.r, color.g, color.b, color.a);
                }
            }
            return;
        }

        // Rounded border: stroke the closed rounded-rect path.
        let mut path = Path2D::new();
        path.add_rounded_rect(*rect, border_radius);
        let style = bitras_core::scene::PathStroke::solid(*color, width);
        self.render_stroke_path(&path, &style);
    }

    /// Render a drop shadow (delegates to shadow pipeline).
    /// Note: The rect parameter already includes the shadow offset (applied by batcher).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn render_shadow(&mut self, rect: &Rect, shadow: &Shadow) {
        // Flush pending geometry before switching to blur pipeline
        self.flush();

        // F-096/F-204: the composite target is the current render target,
        // which is a layer/surface/mask scratch inside PushLayer etc. and
        // the main FBO only at the bottom of the stack.
        let target = self.layer_targets.last().copied().unwrap_or(self.fbo);

        self.shadow.render_shadow(
            rect,
            shadow,
            &self.gl,
            self.program,
            self.white_tex,
            self.vao,
            self.vbo,
            target,
            self.width,
            self.height,
            &mut self.vertices,
            self.proj_offset.0,
            self.proj_offset.1,
        );
    }
}
