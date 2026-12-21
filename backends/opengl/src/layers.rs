//! Named surfaces, custom shaders, layer compositing
//! and masks for `OpenGLBackend` (split from `lib.rs`,
//! WP-19 pure move).

use super::*;

impl OpenGLBackend {
    /// F-124: begin rendering into named surface `slot`
    /// (cleared; previous target + clip depth saved on stacks).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn push_surface(&mut self, slot: u16) {
        self.flush();
        self.flush_text();
        let idx = slot as usize;
        if self.surface_pool.len() <= idx {
            self.surface_pool.resize_with(idx + 1, || None);
        }
        let scratch = match self.surface_pool[idx].take() {
            Some(s)
                if s.w == self.width.max(1)
                    && s.h == self.height.max(1)
                    && s.ox == self.proj_offset.0
                    && s.oy == self.proj_offset.1 =>
            {
                s
            }
            Some(stale) => {
                // D-31: a pooled surface sized/originated for another
                // target would misalign every DrawSurface and filter
                // sampling against it; recreate for this target.
                drop(stale);
                match self.make_scratch_fbo() {
                    Some(s) => s,
                    None => {
                        // #40: keep pop_surface balanced on allocation
                        // failure by pushing a marker target (the current
                        // one) so its pop is a no-op rebind.
                        let cur = self.layer_targets.last().copied().unwrap_or(self.fbo);
                        self.layer_targets.push(cur);
                        return;
                    }
                }
            }
            None => match self.make_scratch_fbo() {
                Some(s) => s,
                None => {
                    let cur = self.layer_targets.last().copied().unwrap_or(self.fbo);
                    self.layer_targets.push(cur);
                    return;
                }
            },
        };
        let gl = &self.gl;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scratch.fbo));
        gl.viewport(0, 0, self.width as i32, self.height as i32);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        self.layer_targets.push(scratch.fbo);
        self.surface_depths.push(self.clip_depth);
        let taken_rects = self.take_clip_rects();
        self.surface_rects.push(taken_rects);
        self.clip_depth = 0;
        self.apply_clip_state(0);
        // Park the scratch back in the pool slot until PopSurface
        // (its FBO is referenced by layer_targets meanwhile).
        self.surface_pool[idx] = Some(scratch);
    }

    /// F-124: finish the active surface (contents stay pooled).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn pop_surface(&mut self) {
        self.flush();
        self.flush_text();
        // Never pop the main target on an unmatched PopSurface; a balanced
        // push always leaves at least one entry above it.
        if self.layer_targets.len() > 1 {
            self.layer_targets.pop();
        }
        let target = self.layer_targets.last().copied().unwrap_or(self.fbo);
        let gl = &self.gl;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
        if let Some(depth) = self.surface_depths.pop() {
            self.clip_depth = depth;
            self.apply_clip_state(depth);
            if let Some(rects) = self.surface_rects.pop() {
                self.clip_rects = rects;
                self.apply_scissor();
            }
        }
    }

    /// F-124: source-over blit of a pooled surface onto the
    /// current target (raster-cache quad pattern).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn draw_surface(&mut self, slot: u16) {
        let idx = slot as usize;
        let Some(Some(scratch)) = self.surface_pool.get(idx) else {
            return;
        };
        let tex = scratch.tex;
        // D-31: texel (0, 0) of the surface texture is surface point
        // (scratch.ox, scratch.oy). Drawing the quad there keeps the
        // blit texel-aligned when creator and consumer share a target
        // and surface-placed otherwise (never shifted by -origin).
        let (sx, sy, sw, sh) = (scratch.ox, scratch.oy, scratch.w as f32, scratch.h as f32);
        self.flush();
        let target = self.layer_targets.last().copied().unwrap_or(self.fbo);
        let gl = &self.gl;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
        gl.viewport(0, 0, self.width as i32, self.height as i32);
        self.apply_clip_state(self.clip_depth);
        if let Some(loc) = gl.get_uniform_location(self.program, "u_mode") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        push_textured_quad(
            &mut self.vertices,
            sx,
            sy,
            sx + sw,
            sy + sh,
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

    /// F-123: fetch-or-compile the GL program for a user WGSL
    /// fragment shader: naga-validate the wrapped module, then
    /// translate both stages to GLSL 330 and link with the
    /// shared compile helper. Failures cache as None (skip).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    unsafe fn custom_program(
        &mut self,
        wgsl: &str,
    ) -> Option<(glow::Program, glow::Buffer, glow::Buffer)> {
        let wrapped = format!("{}\n{wgsl}", shaders::CUSTOM_VS_WGSL);
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in wrapped.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        if let Some(cached) = self.custom_programs.get(&h) {
            return *cached;
        }
        let compiled = (|| -> Option<(glow::Program, glow::Buffer, glow::Buffer)> {
            let module = naga::front::wgsl::parse_str(&wrapped).ok()?;
            let mut validator = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            );
            let info = validator.validate(&module).ok()?;
            let mut binding_map = naga::back::glsl::BindingMap::default();
            binding_map.insert(
                naga::ResourceBinding {
                    group: 0,
                    binding: 0,
                },
                0,
            );
            binding_map.insert(
                naga::ResourceBinding {
                    group: 0,
                    binding: 1,
                },
                1,
            );
            let options = naga::back::glsl::Options {
                version: naga::back::glsl::Version::Desktop(330),
                writer_flags: naga::back::glsl::WriterFlags::empty(),
                binding_map,
                zero_initialize_workgroup_memory: true,
            };
            let translate = |stage: naga::ShaderStage, entry: &str| -> Option<String> {
                let po = naga::back::glsl::PipelineOptions {
                    shader_stage: stage,
                    entry_point: entry.to_string(),
                    multiview: None,
                };
                let mut sink = String::new();
                let mut writer = naga::back::glsl::Writer::new(
                    &mut sink,
                    &module,
                    &info,
                    &options,
                    &po,
                    naga::proc::BoundsCheckPolicies::default(),
                )
                .ok()?;
                writer.write().ok()?;
                Some(sink)
            };
            let vs = translate(naga::ShaderStage::Vertex, "bitras_vs")?;
            let fs = translate(naga::ShaderStage::Fragment, "fs_main")?;
            let prog = Self::compile_program(&self.gl, &vs, &fs).ok()?;
            let gl = &self.gl;
            let mkubo = |size: i32| -> Option<glow::Buffer> {
                let b = gl.create_buffer().ok()?;
                gl.bind_buffer(glow::UNIFORM_BUFFER, Some(b));
                gl.buffer_data_size(glow::UNIFORM_BUFFER, size, glow::DYNAMIC_DRAW);
                Some(b)
            };
            let (user_ub, frame_ub) = match (mkubo(64), mkubo(32)) {
                (Some(a), Some(b)) => (a, b),
                (Some(a), None) => {
                    gl.delete_buffer(a);
                    return None;
                }
                // GL-5: also release the second buffer when the first
                // allocation failed.
                (None, Some(b)) => {
                    gl.delete_buffer(b);
                    return None;
                }
                _ => return None,
            };
            // Point each block at its binding: the frame block
            // (our VS struct) at 1, the user block at 0. Block
            // member locations are not reliably queryable by name
            // on all drivers (Mesa returns None), hence UBOs.
            let blocks = gl.get_program_parameter_i32(prog, glow::ACTIVE_UNIFORM_BLOCKS);
            for idx in 0..blocks.max(0) as u32 {
                let bname = gl.get_active_uniform_block_name(prog, idx);
                let target = if bname.contains("BitrasFrame") { 1 } else { 0 };
                gl.uniform_block_binding(prog, idx, target);
            }
            Some((prog, user_ub, frame_ub))
        })();
        if compiled.is_none() {
            bitras_core::bitras_warn!("[bitras/opengl] custom shader compile failed, draw skipped");
        }
        self.custom_programs.insert(h, compiled);
        compiled
    }

    /// F-123: draw one user WGSL shader over its rect (replace
    /// blending, stencil-clipped like other composites).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn draw_custom_shader(
        &mut self,
        rect: &bitras_core::geometry::Rect,
        wgsl: &str,
        uniforms: &[f32; 16],
    ) {
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        self.flush();
        self.flush_text();
        let Some((prog, user_ub, frame_ub)) = self.custom_program(wgsl) else {
            return;
        };
        let gl = &self.gl;
        let target = self.layer_targets.last().copied().unwrap_or(self.fbo);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
        gl.viewport(0, 0, self.width as i32, self.height as i32);
        self.apply_clip_state(self.clip_depth);
        gl.disable(glow::BLEND);
        gl.use_program(Some(prog));
        gl.bind_buffer(glow::UNIFORM_BUFFER, Some(user_ub));
        gl.buffer_data_u8_slice(
            glow::UNIFORM_BUFFER,
            bytemuck::cast_slice(uniforms),
            glow::DYNAMIC_DRAW,
        );
        gl.bind_buffer(glow::UNIFORM_BUFFER, Some(frame_ub));
        // D-31: in a layer target the viewport is the layer's, but the
        // command rect is in surface coordinates; subtract the target's
        // origin so the custom shader rasterizes into the right pixels.
        let frame_data: [f32; 8] = [
            rect.x - self.proj_offset.0,
            rect.y - self.proj_offset.1,
            rect.width,
            rect.height,
            self.width.max(1) as f32,
            self.height.max(1) as f32,
            0.0,
            0.0,
        ];
        gl.buffer_data_u8_slice(
            glow::UNIFORM_BUFFER,
            bytemuck::cast_slice(&frame_data),
            glow::DYNAMIC_DRAW,
        );
        gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, Some(user_ub));
        gl.bind_buffer_base(glow::UNIFORM_BUFFER, 1, Some(frame_ub));
        gl.bind_vertex_array(Some(self.custom_vao));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_vertex_array(Some(self.vao));
    }

    /// F-117: separable composite via destination copy + shader
    /// pass (the arithmetic shape): copy the parent target into a
    /// scratch, then run the sep program into the parent target
    /// under the saved clip. Returns false when no scratch is
    /// available (caller falls through to the generic composite).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    #[allow(clippy::too_many_arguments)]
    unsafe fn sep_composite(
        &mut self,
        elem_tex: glow::Texture,
        partner: &mut Option<LayerScratch>,
        saved_depth: u8,
        saved_rects: &[(i32, i32, i32, i32)],
        mode: i32,
        opacity: f32,
        offset: [f32; 2],
        dst_tex: glow::Texture,
        target_fbo: glow::Framebuffer,
        mask: Option<(glow::Texture, bool)>,
    ) -> bool {
        let (w, h) = (self.width.max(1), self.height.max(1));
        let dst = match partner
            .take()
            .or_else(|| self.take_scratch(w, h))
            .or_else(|| self.make_sized_fbo(w, h))
        {
            Some(d) => d,
            None => return false,
        };
        let gl = &self.gl;
        gl.disable(glow::BLEND);
        gl.disable(glow::STENCIL_TEST);
        // Copy parent target -> dst scratch (kawase offset 0 = identity).
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(dst.fbo));
        gl.viewport(0, 0, w as i32, h as i32);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        self.draw_kawase_pass(
            gl,
            Some(dst_tex),
            1.0 / w as f32,
            1.0 / h as f32,
            0.0,
            self.vao,
            self.vbo,
        );
        // Separable pass into the parent target under the saved clip.
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target_fbo));
        gl.viewport(0, 0, w as i32, h as i32);
        self.clip_depth = saved_depth;
        self.apply_clip_state(saved_depth);
        self.clip_rects = saved_rects.to_vec();
        self.apply_scissor();
        gl.disable(glow::BLEND);
        gl.use_program(Some(self.sep_program));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(elem_tex));
        if let Some(loc) = gl.get_uniform_location(self.sep_program, "u_src") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, Some(dst.tex));
        if let Some(loc) = gl.get_uniform_location(self.sep_program, "u_dst") {
            gl.uniform_1_i32(Some(&loc), 1);
        }
        // F-134 (F-02): mask surface on TEXTURE2 (white dummy when
        // unmasked; the shader branches on u_use_mask).
        gl.active_texture(glow::TEXTURE2);
        gl.bind_texture(
            glow::TEXTURE_2D,
            Some(mask.map(|(tex, _)| tex).unwrap_or(self.white_tex)),
        );
        if let Some(loc) = gl.get_uniform_location(self.sep_program, "u_mask") {
            gl.uniform_1_i32(Some(&loc), 2);
        }
        if let Some(loc) = gl.get_uniform_location(self.sep_program, "u_use_mask") {
            let use_mask = match mask {
                Some((_, true)) => 2.0,
                Some((_, false)) => 1.0,
                None => 0.0,
            };
            gl.uniform_1_f32(Some(&loc), use_mask);
        }
        gl.active_texture(glow::TEXTURE0);
        if let Some(loc) = gl.get_uniform_location(self.sep_program, "u_mode") {
            gl.uniform_1_i32(Some(&loc), mode);
        }
        if let Some(loc) = gl.get_uniform_location(self.sep_program, "u_opacity") {
            gl.uniform_1_f32(Some(&loc), opacity);
        }
        if let Some(loc) = gl.get_uniform_location(self.sep_program, "u_off") {
            // Same convention as the arithmetic pass (F-078).
            gl.uniform_2_f32(Some(&loc), -offset[0] / w as f32, offset[1] / h as f32);
        }
        let fs_verts: [f32; 48] = [
            // tri 1: TL, BL, BR
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, // tri 2: TL, BR, TR
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0,
        ];
        gl.bind_vertex_array(Some(self.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&fs_verts),
            glow::DYNAMIC_DRAW,
        );
        gl.draw_arrays(glow::TRIANGLES, 0, 6);
        *partner = Some(dst);
        true
    }

    /// F-032: composite the innermost scratch over the (restored) main
    /// FBO with the layer opacity, then recycle the scratch.
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn pop_layer(&mut self) {
        let Some((
            scratch,
            saved_depth,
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
            (layer_w, layer_h, layer_ox, layer_oy),
            (prev_w, prev_h, prev_ox, prev_oy),
        )) = self.layer_stack.pop()
        else {
            return;
        };
        // D-31: restore the enclosing target right before the composite
        // into the parent (the passes above draw into scratches sized to
        // the layer and must see the layer's dims).
        macro_rules! restore_target {
            () => {{
                self.width = prev_w;
                self.height = prev_h;
                self.proj_offset = (prev_ox, prev_oy);
            }};
        }
        let saved_rects = self.clip_rect_snapshots.pop().unwrap_or_default();
        self.flush();
        self.flush_text();
        // F-035: feGaussianBlur -- Kawase ping-pong between the element
        // scratch and a partner scratch (full-surface; the halo outside
        // the element's own bounds comes from the scratch contents).
        let mut partner: Option<LayerScratch> = None;
        let mut elem_tex = scratch.tex;
        // F-105: sharp (pre-blur) copy for mask-style coverage tests.
        let mut sharp_copy: Option<LayerScratch> = None;
        if mask_style != bitras_core::scene::MaskStyle::Normal {
            if let Some(sc) = self
                .take_scratch(self.width.max(1), self.height.max(1))
                .or_else(|| self.make_sized_fbo(self.width.max(1), self.height.max(1)))
            {
                let gl = &self.gl;
                gl.disable(glow::BLEND);
                gl.disable(glow::STENCIL_TEST);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(sc.fbo));
                gl.viewport(0, 0, self.width as i32, self.height as i32);
                gl.clear_color(0.0, 0.0, 0.0, 0.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
                self.draw_kawase_pass(
                    gl,
                    Some(scratch.tex),
                    1.0 / self.width.max(1) as f32,
                    1.0 / self.height.max(1) as f32,
                    0.0,
                    self.vao,
                    self.vbo,
                );
                sharp_copy = Some(sc);
            }
        }
        if blur > 0.0 {
            if let Some(p) = self
                .take_scratch(self.width.max(1), self.height.max(1))
                .or_else(|| self.make_sized_fbo(self.width.max(1), self.height.max(1)))
            {
                let gl = &self.gl;
                gl.disable(glow::BLEND);
                gl.disable(glow::STENCIL_TEST);
                let offsets = bitras_core::blur::kawase_offsets(blur);
                let mut src_is_elem = true;
                for &off in &offsets {
                    let dst = if src_is_elem { &p } else { &scratch };
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(dst.fbo));
                    gl.viewport(0, 0, self.width as i32, self.height as i32);
                    gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                    let src = if src_is_elem { scratch.tex } else { p.tex };
                    self.draw_kawase_pass(
                        gl,
                        Some(src),
                        1.0 / self.width.max(1) as f32,
                        1.0 / self.height.max(1) as f32,
                        off,
                        self.vao,
                        self.vbo,
                    );
                    src_is_elem = !src_is_elem;
                    elem_tex = dst.tex;
                }
                partner = Some(p);
            }
        }
        // F-105: mask style pass (after blur, before morphology --
        // mirrors the software PopLayer order).
        if mask_style != bitras_core::scene::MaskStyle::Normal {
            if let Some(sc) = &sharp_copy {
                if partner.is_none() {
                    partner = self
                        .take_scratch(self.width.max(1), self.height.max(1))
                        .or_else(|| self.make_sized_fbo(self.width.max(1), self.height.max(1)));
                }
                if let Some(part) = &partner {
                    let dst_is_partner = elem_tex == scratch.tex;
                    let (dst_fbo, dst_tex) = if dst_is_partner {
                        (part.fbo, part.tex)
                    } else {
                        (scratch.fbo, scratch.tex)
                    };
                    let gl = &self.gl;
                    gl.disable(glow::BLEND);
                    gl.disable(glow::STENCIL_TEST);
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(dst_fbo));
                    gl.viewport(0, 0, self.width as i32, self.height as i32);
                    gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                    self.draw_style_pass(
                        gl,
                        Some(elem_tex),
                        Some(sc.tex),
                        mask_style,
                        self.vao,
                        self.vbo,
                    );
                    elem_tex = dst_tex;
                }
            }
            if let Some(sc) = sharp_copy.take() {
                self.layer_pool.push(sc);
            }
        }
        // F-054/F-055: morphology then convolve filter passes (after
        // blur; SVG single primitives set at most one).
        if morphology.is_some() {
            self.apply_layer_filter(
                &scratch,
                &mut partner,
                &mut elem_tex,
                morphology,
                None,
                None,
                None,
                None,
            );
        }
        if convolve.is_some() {
            self.apply_layer_filter(
                &scratch,
                &mut partner,
                &mut elem_tex,
                None,
                convolve,
                None,
                None,
                None,
            );
        }
        if displacement.is_some() {
            self.apply_layer_filter(
                &scratch,
                &mut partner,
                &mut elem_tex,
                None,
                None,
                None,
                displacement,
                None,
            );
        }
        if turbulence.is_some() {
            self.apply_layer_filter(
                &scratch,
                &mut partner,
                &mut elem_tex,
                None,
                None,
                turbulence,
                None,
                None,
            );
        }
        if lighting.is_some() {
            self.apply_layer_filter(
                &scratch,
                &mut partner,
                &mut elem_tex,
                None,
                None,
                None,
                None,
                lighting,
            );
        }
        restore_target!();
        // F-078/F-134/D-35: arithmetic composite via dst-copy + shader
        // pass. Masked arithmetic uses the same kernel with the mask
        // multiplying the source (as on VK/WG), and nested arithmetic
        // composites into the parent target instead of the main FBO.
        if let bitras_core::scene::BlendMode::Arithmetic { k1, k2, k3, k4 } = blend {
            let mask_arg = self.pending_mask.as_ref().map(|(s, a)| (s.tex, *a));
            let parent_tex = self
                .layer_stack
                .last()
                .map(|e| e.0.tex)
                .unwrap_or(self.fbo_tex);
            let parent_fbo = if self.layer_targets.len() >= 2 {
                self.layer_targets[self.layer_targets.len() - 2]
            } else {
                self.fbo
            };
            if self.arith_composite(
                elem_tex,
                &mut partner,
                saved_depth,
                &saved_rects,
                k1,
                k2,
                k3,
                k4,
                opacity,
                offset,
                parent_tex,
                parent_fbo,
                mask_arg,
            ) {
                if let Some((ms, _)) = self.pending_mask.take() {
                    self.layer_pool.push(ms);
                }
                if let Some(p) = partner {
                    self.layer_pool.push(p);
                }
                self.layer_pool.push(scratch);
                // The composite went into the parent target (the main
                // FBO at depth 1), so drop the current layer target.
                self.layer_targets.pop();
                return;
            }
        }
        // F-117/F-134 (F-02): separable composite via dst-copy +
        // shader pass, masked layers included (mask multiplies
        // the source in-shader, as on VK/WG -- previously masked
        // separable silently fell back to SourceOver factors).
        if let Some(mode) = sep_mode_index(blend) {
            let mask_arg = self.pending_mask.as_ref().map(|(s, a)| (s.tex, *a));
            let parent_tex = self
                .layer_stack
                .last()
                .map(|e| e.0.tex)
                .unwrap_or(self.fbo_tex);
            let parent_fbo = if self.layer_targets.len() >= 2 {
                self.layer_targets[self.layer_targets.len() - 2]
            } else {
                self.fbo
            };
            if self.sep_composite(
                elem_tex,
                &mut partner,
                saved_depth,
                &saved_rects,
                mode,
                opacity,
                offset,
                parent_tex,
                parent_fbo,
                mask_arg,
            ) {
                if let Some((ms, _)) = self.pending_mask.take() {
                    self.layer_pool.push(ms);
                }
                if let Some(p) = partner {
                    self.layer_pool.push(p);
                }
                self.layer_pool.push(scratch);
                self.layer_targets.pop();
                return;
            }
        }
        // F-134 (F-02 remainder): arithmetic that still reaches the generic
        // composite (scratch allocation failed) warns once instead of
        // silently changing the blend.
        if matches!(blend, bitras_core::scene::BlendMode::Arithmetic { .. }) {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                bitras_core::bitras_warn!(
                    "[bitras/opengl] arithmetic blend fell back to generic composite (no scratch available)"
                );
            });
        }
        let gl = &self.gl;
        // F-096: composite into the parent layer target, not always main.
        self.layer_targets.pop();
        let composite_fbo = self.layer_targets.last().copied().unwrap_or(self.fbo);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(composite_fbo));
        gl.viewport(0, 0, self.width as i32, self.height as i32);
        self.clip_depth = saved_depth;
        self.apply_clip_state(saved_depth);
        self.clip_rects = saved_rects;
        self.apply_scissor();
        if let Some(loc) = gl.get_uniform_location(self.program, "u_mode") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        // RGB carries the opacity too: the premultiplied blend below
        // adds fragment RGB verbatim, so it must arrive pre-scaled.
        let premult = (opacity * 255.0).round() as u8;
        // D-31: composite the layer's own rect into the parent target.
        // Full-size layers span the enclosing target (lw/lh = its
        // dims, ox/oy = its origin), reproducing the previous
        // full-surface quad.
        let gx = layer_ox + offset[0];
        let gy = layer_oy + offset[1];
        // V is flipped: framebuffer textures have their origin at the
        // bottom-left in GL, so the top edge samples v=1.
        push_textured_quad(
            &mut self.vertices,
            gx,
            gy,
            gx + layer_w as f32,
            gy + layer_h as f32,
            0.0,
            1.0,
            1.0,
            0.0,
            premult,
            premult,
            premult,
            premult,
        );
        match self.pending_mask.take() {
            Some((mask_scratch, alpha_mode)) => {
                self.flush_masked(
                    elem_tex,
                    mask_scratch.tex,
                    pd_blend_factors(blend),
                    alpha_mode,
                );
                self.layer_pool.push(mask_scratch);
            }
            None => {
                self.blend_override = Some(pd_blend_factors(blend));
                self.flush_inner(Some(elem_tex), true);
            }
        }
        if let Some(p) = partner {
            self.layer_pool.push(p);
        }
        self.layer_pool.push(scratch);
    }

    /// F-034: begin a mask surface (scratch swap like push_layer).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn push_mask(&mut self, alpha: bool) {
        self.flush();
        self.flush_text();
        let scratch = match self
            .take_scratch(self.width.max(1), self.height.max(1))
            .or_else(|| self.make_sized_fbo(self.width.max(1), self.height.max(1)))
        {
            Some(s) => s,
            None => return,
        };
        let gl = &self.gl;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scratch.fbo));
        gl.stencil_mask(0xFF);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        let saved_depth = self.clip_depth;
        let taken_rects = self.take_clip_rects();
        self.clip_rect_snapshots.push(taken_rects);
        self.clip_depth = 0;
        self.apply_clip_state(0);
        // F-161 (D-12): the mask surface is a render target like any layer
        // scratch. Without this, DrawSvg/DrawSurface inside the mask resolve
        // `layer_targets.last()` to the ENCLOSING layer and the mask surface
        // stays empty (masked content then composites to zero).
        self.layer_targets.push(scratch.fbo);
        self.mask_stack.push((scratch, saved_depth, alpha));
    }

    /// F-034: finish the mask surface; PopLayer consumes it.
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn pop_mask(&mut self) {
        let Some((scratch, saved_depth, alpha)) = self.mask_stack.pop() else {
            return;
        };
        self.flush();
        self.flush_text();
        // F-161 (D-12): drop the mask surface from the render-target stack
        // before rebinding its parent; mask content was drawn into it while
        // the target was current.
        self.layer_targets.pop();
        let target = self.layer_targets.last().copied().unwrap_or(self.fbo);
        self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
        self.clip_depth = saved_depth;
        self.apply_clip_state(saved_depth);
        if let Some(rects) = self.clip_rect_snapshots.pop() {
            self.clip_rects = rects;
            self.apply_scissor();
        }
        // #41: return any previous pending mask scratch to the pool rather
        // than overwriting and losing its GL objects.
        if let Some((old, _)) = self.pending_mask.replace((scratch, alpha)) {
            self.layer_pool.push(old);
        }
    }

    /// Masked layer composite (F-034): element tex x mask luminance,
    /// blended with the layer's Porter-Duff factors over the main FBO.
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    unsafe fn flush_masked(
        &mut self,
        elem_tex: glow::Texture,
        mask_tex: glow::Texture,
        factors: (u32, u32, u32, u32),
        alpha_mode: bool,
    ) {
        if self.vertices.is_empty() {
            return;
        }
        let gl = &self.gl;
        let vert_bytes = bytemuck::cast_slice(&self.vertices);
        gl.bind_vertex_array(Some(self.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vert_bytes, glow::DYNAMIC_DRAW);
        gl.use_program(Some(self.mask_program));
        if let Some(loc) = gl.get_uniform_location(self.mask_program, "u_proj") {
            let proj = ortho_projection_offset(
                self.width as f32,
                self.height as f32,
                self.proj_offset.0,
                self.proj_offset.1,
            );
            gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
        }
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(elem_tex));
        if let Some(loc) = gl.get_uniform_location(self.mask_program, "u_tex") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, Some(mask_tex));
        if let Some(loc) = gl.get_uniform_location(self.mask_program, "u_mask") {
            gl.uniform_1_i32(Some(&loc), 1);
        }
        // F-052: alpha masks multiply by texel alpha, luminance by rgb.
        if let Some(loc) = gl.get_uniform_location(self.mask_program, "u_mask_alpha") {
            gl.uniform_1_f32(Some(&loc), if alpha_mode { 1.0 } else { 0.0 });
        }
        gl.active_texture(glow::TEXTURE0);
        gl.enable(glow::BLEND);
        gl.blend_func_separate(factors.0, factors.1, factors.2, factors.3);
        let vert_count = (self.vertices.len() / 8) as i32;
        gl.draw_arrays(glow::TRIANGLES, 0, vert_count);
        self.vertices.clear();
        gl.bind_vertex_array(None);
    }

    /// Flush any fill/gradient geometry pending in `self.vertices`.
    pub(super) fn flush_pending_fills(&mut self) {
        if self.vertices.is_empty() {
            return;
        }
        // SAFETY: Valid GL context is current.
        unsafe { self.flush() };
    }

    /// Flush any glyph geometry pending in the text buffer.
    pub(super) fn flush_pending_text(&mut self) {
        if self.text.text_vertices.is_empty() {
            return;
        }
        // SAFETY: Valid GL context is current.
        unsafe { self.flush_text() };
    }

    /// Render a text run (delegates to text subsystem).
    ///
    /// Glyph quads accumulate in `self.text.text_vertices`; they are drawn by
    /// [`flush_text`](Self::flush_text) -- see `execute()` for the just-in-time
    /// material switches that preserve painter's order.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_text_run(
        &mut self,
        text: &str,
        rect: Rect,
        font: &bitras_core::resources::handle::FontDescriptor,
        font_size: f32,
        color: Color,
        horizontal_align: TextAlign,
        vertical_align: VerticalAlign,
        direction: TextDirection,
        line_height: Option<f32>,
        wrapping: bitras_core::scene::TextWrap,
        letter_spacing: f32,
        ellipsize: bitras_core::scene::EllipsizeMode,
        spans: &[bitras_core::scene::TextSpan],
        transform: Option<[f32; 16]>,
        fill_gradient: Option<&bitras_core::color::Gradient>,
        sdf: bool,
        hinting: bitras_core::scene::TextHinting,
        pattern_fill: Option<bitras_core::command::PatternTextFill>,
        text_path: Option<(&bitras_core::geometry::Path2D, f32, bool)>,
    ) {
        // F-084: accumulated quads must stay homogeneous in SDF mode
        // (one u_mode per flush); flush on mode change.
        if sdf != self.text.vertices_sdf && !self.text.text_vertices.is_empty() {
            // SAFETY: valid GL context is current (execute contract).
            unsafe { self.flush_text() };
        }
        self.text.render_text_run(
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
            transform,
            &self.gl,
            fill_gradient,
            sdf,
            hinting,
            pattern_fill,
            text_path,
        );
    }

    /// Draw any pending glyph quads with the atlas texture bound.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn flush_text(&mut self) {
        let (program, vao, vbo, width, height) =
            (self.program, self.vao, self.vbo, self.width, self.height);
        // D-31: text renders into the current target (layer scratch when
        // inside a PushLayer), not straight to the main FBO -- otherwise
        // glyphs bypass layer opacity/blend/filters entirely.
        let fbo = self.layer_targets.last().copied().unwrap_or(self.fbo);
        self.text.flush_text(
            &self.gl,
            program,
            vao,
            vbo,
            fbo,
            width,
            height,
            self.proj_offset.0,
            self.proj_offset.1,
        );
    }
}
