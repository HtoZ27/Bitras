//! Glass pipeline -- backdrop blur + tint + fresnel border for [Material::Glass].
//!
//! Reuses the shadow pipeline's blur FBO texture pair and applies the shared
//! Kawase schedule from [`bitras_core::blur`] (the same algorithm the
//! software, WebGPU and Vulkan backends use) via the dedicated
//! [`KAWASE_FRAG_SRC`] program. The current FBO's backdrop region is copied
//! into a blur texture, filtered through the Kawase passes, then composited
//! back with a rounded-rect mask, tint, and subtle fresnel border via
//! [`GLASS_FRAG_SRC`].

use glow::HasContext;

use bitras_core::blur::kawase_offsets;
use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::lighting::{FluenceGrid, GlassLight, GlassOptics};

use crate::shaders::{emit_rect_verts, ortho_projection, ortho_projection_offset};
use crate::shadow::MAX_BLUR_REGION;
use crate::OpenGLBackend;

/// Fresnel border strength: white lift just inside the rounded edge.
const GLASS_EDGE: f32 = 0.35;
/// Upper bound for the blur radius (mirrors the software backend).
const MAX_GLASS_BLUR: u32 = 64;

/// Per-corner radii in `[TL, TR, BR, BL]` order, each clamped to fit the
/// panel. Matches the software and Vulkan/WebGPU SDF contracts.
fn clamped_border_radii(radii: &[f32; 4], w: f32, h: f32) -> [f32; 4] {
    let fit = w.min(h) * 0.5;
    radii.map(|r| r.max(0.0).min(fit))
}

impl OpenGLBackend {
    /// Render a lit-glass panel: the frosted pipeline plus the packed
    /// fluence grid and glass optics in [`crate::shaders::LIT_GLASS_FRAG_SRC`].
    /// The Kawase backdrop pass is identical to [`Self::render_glass`];
    /// only the composite program and uniforms differ, so legacy glass
    /// pixels are untouched.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn render_lit_glass(
        &mut self,
        rect: &Rect,
        blur_radius: f32,
        tint: &Color,
        border_radius: [f32; 4],
        optics: &GlassOptics,
        fluence_grid: Option<&FluenceGrid>,
        glass_lights: &[GlassLight],
    ) {
        if optics.sanitized().physical {
            // SAFETY: same context requirement as the public entry.
            unsafe {
                self.render_physical_glass(
                    rect,
                    tint,
                    border_radius,
                    optics,
                    fluence_grid,
                    glass_lights,
                );
            }
            return;
        }
        let _ = glass_lights;
        // Reuse the exact Kawase copy+blur chain, then composite with
        // the lit program by swapping the program the shared helper
        // uses. The helper's final composite call goes through
        // `render_glass_composite_lit` below via the thread-local-free
        // path: render the backdrop pass inline by delegating to the
        // legacy edge path with edge=0 would lose the blur, so instead
        // drive the same steps through a dedicated composite.
        let sr = *rect;
        if sr.width <= 0.0 || sr.height <= 0.0 {
            return;
        }
        self.flush();
        let vao = self.vao;
        let vbo = self.vbo;
        let width = self.width;
        let height = self.height;
        let (fbo, backdrop_tex) = if self.layer_targets.len() >= 2 {
            match self.layer_stack.last() {
                Some(entry) => (
                    self.layer_targets.last().copied().unwrap_or(self.fbo),
                    entry.0.tex,
                ),
                None => (self.fbo, self.fbo_tex),
            }
        } else {
            (self.fbo, self.fbo_tex)
        };
        let radius = (blur_radius.ceil() as u32).min(MAX_GLASS_BLUR);
        let pad = radius;
        let iw = (sr.width.ceil() as u32).max(1);
        let ih = (sr.height.ceil() as u32).max(1);
        let texel_budget = MAX_BLUR_REGION.saturating_sub(pad * 2).max(1);
        let scale = iw.max(ih).div_ceil(texel_budget).max(1);
        let dw = iw.div_ceil(scale);
        let dh = ih.div_ceil(scale);
        let dpad = pad.div_ceil(scale);
        let tw = dw + dpad * 2;
        let th = dh + dpad * 2;
        let stencil = self.gl.is_enabled(glow::STENCIL_TEST);
        self.shadow.ensure_blur_textures(&self.gl, tw, th);
        if stencil {
            self.gl.disable(glow::STENCIL_TEST);
        }
        self.copy_glass_region(&sr, tw, th, pad, iw + pad * 2, ih + pad * 2, backdrop_tex);
        if radius > 0 {
            let screen_per_texel = tw as f32 / (iw + pad * 2) as f32;
            let offsets = kawase_offsets(blur_radius * screen_per_texel);
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(self.shadow.blur_fbo));
            self.gl.disable(glow::BLEND);
            let mut src = self.shadow.blur_tex_a;
            let mut dst = self.shadow.blur_tex_b;
            for &off in &offsets {
                self.gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(dst),
                    0,
                );
                self.gl.viewport(0, 0, tw as i32, th as i32);
                self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                self.gl.clear(glow::COLOR_BUFFER_BIT);
                self.draw_kawase_pass(
                    &self.gl,
                    Some(src),
                    1.0 / tw as f32,
                    1.0 / th as f32,
                    off,
                    vao,
                    vbo,
                );
                std::mem::swap(&mut src, &mut dst);
            }
            if src != self.shadow.blur_tex_a {
                self.gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(self.shadow.blur_tex_a),
                    0,
                );
                self.gl.viewport(0, 0, tw as i32, th as i32);
                self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                self.gl.clear(glow::COLOR_BUFFER_BIT);
                self.draw_kawase_pass(
                    &self.gl,
                    Some(src),
                    1.0 / tw as f32,
                    1.0 / th as f32,
                    0.0,
                    vao,
                    vbo,
                );
            }
        }
        self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        self.gl.viewport(0, 0, width as i32, height as i32);
        if stencil {
            self.gl.enable(glow::STENCIL_TEST);
        }
        self.render_lit_glass_composite(
            &sr,
            iw,
            ih,
            pad,
            tint,
            clamped_border_radii(&border_radius, iw as f32, ih as f32),
            optics,
            fluence_grid,
        );
        self.gl.enable(glow::BLEND);
        self.gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        self.gl.bind_vertex_array(None);
    }

    /// Upload (or reuse) the single-channel fluence scratch texture.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    unsafe fn lit_fluence_texture(&mut self, grid: Option<&FluenceGrid>) -> Option<glow::Texture> {
        // A missing grid means uniform fluence 1.0 (byte 64 in the
        // value / 4 * 255 encoding), matching the shader's `* 4` decode
        // and the CPU reference.
        let (w, h, pixels) = match grid {
            Some(grid) => {
                // GL-9: bound the upload resolution to the documented lighting
                // cap and size the buffer with checked math.
                let max = bitras_core::lighting::MAX_FLUENCE_RESOLUTION as u32;
                let w = grid.width.clamp(1, max);
                let h = grid.height.clamp(1, max);
                let len = (w as usize).checked_mul(h as usize)?;
                let mut pixels = vec![0u8; len];
                for (i, v) in grid.values.iter().enumerate().take(pixels.len()) {
                    let value = if v.is_finite() {
                        v.clamp(0.0, 4.0)
                    } else {
                        0.0
                    };
                    pixels[i] = (value / 4.0 * 255.0).round() as u8;
                }
                (w, h, pixels)
            }
            None => (1, 1, vec![64u8]),
        };
        if self.lit_fluence_tex.is_none() {
            let tex = self.gl.create_texture().ok()?;
            self.lit_fluence_tex = Some(tex);
        }
        let tex = self.lit_fluence_tex?;
        let gl = &self.gl;
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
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
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::R8 as i32,
            w as i32,
            h as i32,
            0,
            glow::RED,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(&pixels)),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);
        Some(tex)
    }

    /// Lit composite: mirrors `render_glass_composite` quad/uniform
    /// setup, consuming fluence + optics instead of a scalar edge.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    #[allow(clippy::too_many_arguments)]
    unsafe fn render_lit_glass_composite(
        &mut self,
        sr: &Rect,
        iw: u32,
        ih: u32,
        pad: u32,
        tint: &Color,
        border_radius: [f32; 4],
        optics: &GlassOptics,
        fluence_grid: Option<&FluenceGrid>,
    ) {
        let program = self.lit_glass_program;
        let vao = self.vao;
        let vbo = self.vbo;
        let width = self.width as f32;
        let height = self.height as f32;
        let sw = iw + pad * 2;
        let sh = ih + pad * 2;
        let sanitized = optics.sanitized();
        let photometric = sanitized.thickness_px > 0.0
            || sanitized.bevel_px > 0.0
            || sanitized.dispersion != 0.0
            || sanitized.frost > 0.0
            || sanitized.absorption_rgb_per_px != [0.0; 3]
            || sanitized.normal_tilt_deg > 0.0;
        let (opt0, opt1) = (sanitized.pack_opt0(), sanitized.pack_opt1());
        let mut opt2 = sanitized.pack_opt2();
        opt2[3] = if photometric { 1.0 } else { 0.0 };

        let fluence_tex = self.lit_fluence_texture(fluence_grid);

        self.gl.use_program(Some(program));
        let proj = ortho_projection_offset(width, height, self.proj_offset.0, self.proj_offset.1);
        if let Some(loc) = self.gl.get_uniform_location(program, "u_proj") {
            self.gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
        }
        self.gl.active_texture(glow::TEXTURE0);
        self.gl
            .bind_texture(glow::TEXTURE_2D, Some(self.shadow.blur_tex_a));
        if let Some(loc) = self.gl.get_uniform_location(program, "u_src") {
            self.gl.uniform_1_i32(Some(&loc), 0);
        }
        self.gl.active_texture(glow::TEXTURE1);
        self.gl.bind_texture(glow::TEXTURE_2D, fluence_tex);
        if let Some(loc) = self.gl.get_uniform_location(program, "u_fluence") {
            self.gl.uniform_1_i32(Some(&loc), 1);
        }
        let (fw, fh) = fluence_grid
            .map(|g| (g.width.max(1) as f32, g.height.max(1) as f32))
            .unwrap_or((1.0, 1.0));
        if let Some(loc) = self.gl.get_uniform_location(program, "u_fluence_size") {
            self.gl.uniform_2_f32(Some(&loc), fw, fh);
        }
        self.gl.active_texture(glow::TEXTURE0);
        if let Some(loc) = self.gl.get_uniform_location(program, "u_size") {
            self.gl.uniform_2_f32(Some(&loc), sw as f32, sh as f32);
        }
        let p = pad as f32;
        if let Some(loc) = self.gl.get_uniform_location(program, "u_rect") {
            self.gl
                .uniform_4_f32(Some(&loc), p, p, iw as f32, ih as f32);
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_radius") {
            self.gl.uniform_4_f32(
                Some(&loc),
                border_radius[0],
                border_radius[1],
                border_radius[2],
                border_radius[3],
            );
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_tint") {
            self.gl
                .uniform_4_f32(Some(&loc), tint.r, tint.g, tint.b, tint.a);
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_opt0") {
            self.gl
                .uniform_4_f32(Some(&loc), opt0[0], opt0[1], opt0[2], opt0[3]);
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_opt1") {
            self.gl
                .uniform_4_f32(Some(&loc), opt1[0], opt1[1], opt1[2], opt1[3]);
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_opt2") {
            self.gl
                .uniform_4_f32(Some(&loc), opt2[0], opt2[1], opt2[2], opt2[3]);
        }
        let bx = sr.x - p;
        let by = sr.y - p;
        let mut tmp = Vec::with_capacity(48);
        emit_rect_verts(
            &mut tmp,
            &Rect::new(bx, by, sw as f32, sh as f32),
            1.0,
            1.0,
            1.0,
            1.0,
        );
        self.gl.bind_vertex_array(Some(vao));
        self.gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        self.gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&tmp),
            glow::DYNAMIC_DRAW,
        );
        self.gl.enable(glow::BLEND);
        self.gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        self.gl.draw_arrays(glow::TRIANGLES, 0, 6);
        self.gl.active_texture(glow::TEXTURE1);
        self.gl.bind_texture(glow::TEXTURE_2D, None);
        self.gl.active_texture(glow::TEXTURE0);
    }

    /// Render a glass panel: blurred backdrop + tint + rounded mask.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(crate) unsafe fn render_glass(
        &mut self,
        rect: &Rect,
        blur_radius: f32,
        tint: &Color,
        border_radius: [f32; 4],
    ) {
        self.render_glass_edge(rect, blur_radius, tint, border_radius, GLASS_EDGE);
    }

    /// Glass/backdrop composite with explicit fresnel strength
    /// (F-064: backdrop filters pass 0).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(crate) unsafe fn render_glass_edge(
        &mut self,
        rect: &Rect,
        blur_radius: f32,
        tint: &Color,
        border_radius: [f32; 4],
        edge: f32,
    ) {
        let sr = *rect;
        if sr.width <= 0.0 || sr.height <= 0.0 {
            return;
        }
        // `tint.a == 0` is pure blur, not "nothing to draw": the backdrop
        // still has to be filtered. Only the tint contribution vanishes.

        // Flush pending geometry before switching to the blur pipeline.
        self.flush();

        let vao = self.vao;
        let vbo = self.vbo;
        let width = self.width;
        let height = self.height;
        // D-35: inside a nested layer the backdrop and the composite target
        // are the parent layer scratch, not the main FBO. `layer_targets`
        // always starts with the main FBO.
        let (fbo, backdrop_tex) = if self.layer_targets.len() >= 2 {
            match self.layer_stack.last() {
                Some(entry) => (
                    self.layer_targets.last().copied().unwrap_or(self.fbo),
                    entry.0.tex,
                ),
                None => (self.fbo, self.fbo_tex),
            }
        } else {
            (self.fbo, self.fbo_tex)
        };

        let radius = (blur_radius.ceil() as u32).min(MAX_GLASS_BLUR);
        let pad = radius;
        let iw = (sr.width.ceil() as u32).max(1);
        let ih = (sr.height.ceil() as u32).max(1);
        // D-34: oversized panels used to drop the blur and paint a flat
        // tint. Blur a downscaled copy of the region instead (the approach
        // compositors use for large backdrop filters): the padded
        // allocation stays within the texture budget and the composite
        // upsamples it, keeping the blur radius in screen pixels.
        let texel_budget = MAX_BLUR_REGION.saturating_sub(pad * 2).max(1);
        let scale = iw.max(ih).div_ceil(texel_budget).max(1);
        let dw = iw.div_ceil(scale);
        let dh = ih.div_ceil(scale);
        let dpad = pad.div_ceil(scale);
        let tw = dw + dpad * 2;
        let th = dh + dpad * 2;

        // Size the blur textures (shared with the shadow pipeline). The blur
        // FBO has no stencil attachment, so temporarily disable stencil tests.
        let stencil = self.gl.is_enabled(glow::STENCIL_TEST);
        self.shadow.ensure_blur_textures(&self.gl, tw, th);
        if stencil {
            self.gl.disable(glow::STENCIL_TEST);
        }

        // F-110: backdrop blur cache -- keyed by the command prefix
        // hash (everything drawn before this panel this frame) +
        // region + radius + surface size. On a hit the retained
        // blurred texture is copied into blur_tex_a (one identity
        // pass) and the copy+Kawase chain is skipped.
        let cache_key = {
            let mut h = self.cmd_hash;
            for v in [sr.x, sr.y, sr.width, sr.height] {
                h ^= u64::from(v.to_bits());
                h = h.wrapping_mul(0x100000001b3);
            }
            h ^= u64::from(radius);
            h = h.wrapping_mul(0x100000001b3);
            h ^= (u64::from(tw) << 32) | u64::from(th);
            h ^= (u64::from(width) << 32) | u64::from(height);
            h
        };
        // F-119: multi-entry LRU lookup (was single-entry).
        let hit_pos = if cache_key != 0 {
            self.glass_cache
                .iter()
                .position(|(k, s, _, _)| *k == cache_key && *s == (tw, th))
        } else {
            None
        };
        if let Some(hit_pos) = hit_pos {
            self.glass_cache_hits += 1;
            let entry = self.glass_cache.remove(hit_pos);
            let entry_tex = entry.2;
            self.glass_cache.push(entry);
            let gl = &self.gl;
            gl.disable(glow::BLEND);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.shadow.blur_fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.shadow.blur_tex_a),
                0,
            );
            gl.viewport(0, 0, tw as i32, th as i32);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            self.draw_kawase_pass(
                gl,
                Some(entry_tex),
                1.0 / tw as f32,
                1.0 / th as f32,
                0.0,
                vao,
                vbo,
            );
        } else {
            // 1) Copy the backdrop region from the current target into
            //    blur_tex_a (the parent layer texture for nested glass).
            self.copy_glass_region(&sr, tw, th, pad, iw + pad * 2, ih + pad * 2, backdrop_tex);

            // 2) Kawase blur passes over the copied backdrop, ping-ponging between
            //    the two blur textures using the shared schedule from core.
            if radius > 0 {
                // D-34: the schedule is in texels, so shrink the radius by the
                // downscale factor to keep the same screen-space blur.
                let screen_per_texel = tw as f32 / (iw + pad * 2) as f32;
                let offsets = kawase_offsets(blur_radius * screen_per_texel);
                self.gl
                    .bind_framebuffer(glow::FRAMEBUFFER, Some(self.shadow.blur_fbo));
                // Blur passes must overwrite their targets, not accumulate
                // blend-wise over them, so hold blending off for the loop.
                self.gl.disable(glow::BLEND);
                let mut src = self.shadow.blur_tex_a;
                let mut dst = self.shadow.blur_tex_b;
                for &off in &offsets {
                    self.gl.framebuffer_texture_2d(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(dst),
                        0,
                    );
                    self.gl.viewport(0, 0, tw as i32, th as i32);
                    self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    self.gl.clear(glow::COLOR_BUFFER_BIT);
                    self.draw_kawase_pass(
                        &self.gl,
                        Some(src),
                        1.0 / tw as f32,
                        1.0 / th as f32,
                        off,
                        vao,
                        vbo,
                    );
                    std::mem::swap(&mut src, &mut dst);
                }
                // With an odd pass count the result lands in blur_tex_b; an
                // identity pass (offset 0 collapses every tap onto the center
                // texel) moves it into blur_tex_a for the composite.
                if src != self.shadow.blur_tex_a {
                    self.gl.framebuffer_texture_2d(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(self.shadow.blur_tex_a),
                        0,
                    );
                    self.gl.viewport(0, 0, tw as i32, th as i32);
                    self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    self.gl.clear(glow::COLOR_BUFFER_BIT);
                    self.draw_kawase_pass(
                        &self.gl,
                        Some(src),
                        1.0 / tw as f32,
                        1.0 / th as f32,
                        0.0,
                        vao,
                        vbo,
                    );
                }
            }

            self.store_glass_cache(cache_key, tw, th, vao, vbo);
        }

        // 4) Composite onto the main FBO with mask + tint + fresnel.
        // The blur FBO has no stencil attachment, but the main FBO does:
        // restore the clip before the composite, otherwise a clipped panel
        // paints outside its clip (P0 clip leak).
        self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        self.gl.viewport(0, 0, width as i32, height as i32);
        if stencil {
            self.gl.enable(glow::STENCIL_TEST);
        }
        self.render_glass_composite(
            &sr,
            iw,
            ih,
            pad,
            tint,
            clamped_border_radii(&border_radius, iw as f32, ih as f32),
            edge,
        );

        // Re-enable blending for the rest of the frame (Kawase loop disabled it).
        self.gl.enable(glow::BLEND);
        self.gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );

        self.gl.bind_vertex_array(None);
    }

    /// Execute one Kawase pass (isotropic 9-tap) using the shared schedule.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn draw_kawase_pass(
        &self,
        gl: &glow::Context,
        src_tex: Option<glow::Texture>,
        texel_w: f32,
        texel_h: f32,
        offset: f32,
        vao: glow::VertexArray,
        vbo: glow::Buffer,
    ) {
        gl.use_program(Some(self.kawase_program));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, src_tex);
        if let Some(loc) = gl.get_uniform_location(self.kawase_program, "u_src") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        if let Some(loc) = gl.get_uniform_location(self.kawase_program, "u_texel") {
            gl.uniform_2_f32(Some(&loc), texel_w, texel_h);
        }
        if let Some(loc) = gl.get_uniform_location(self.kawase_program, "u_offset") {
            gl.uniform_1_f32(Some(&loc), offset);
        }

        // Full-screen quad (NDC: -1..1); the blur vertex shader maps
        // [0,1] -> [-1,1] via pos*2-1. Vertices use the shared VERT layout
        // (pos + uv + color, 8 floats / 32-byte stride) so the common VAO
        // reads them correctly.
        let fs_verts: [f32; 48] = [
            // tri 1: TL, BL, BR
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, // tri 2: TL, BR, TR
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0,
        ];
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&fs_verts),
            glow::DYNAMIC_DRAW,
        );
        gl.draw_arrays(glow::TRIANGLES, 0, 6);
    }

    /// One mask-style pass (F-105): restyle the blurred layer's
    /// alpha against the sharp (pre-blur) alpha texture.
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current and the
    /// destination FBO is not bound to either source texture.
    pub(crate) unsafe fn draw_style_pass(
        &self,
        gl: &glow::Context,
        blurred_tex: Option<glow::Texture>,
        sharp_tex: Option<glow::Texture>,
        style: bitras_core::scene::MaskStyle,
        vao: glow::VertexArray,
        vbo: glow::Buffer,
    ) {
        gl.use_program(Some(self.filter_program));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, blurred_tex);
        if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_src") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, sharp_tex);
        if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_sharp") {
            gl.uniform_1_i32(Some(&loc), 1);
        }
        gl.active_texture(glow::TEXTURE0);
        if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_mode") {
            gl.uniform_1_i32(Some(&loc), 8);
        }
        if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_style") {
            gl.uniform_1_i32(
                Some(&loc),
                match style {
                    bitras_core::scene::MaskStyle::Normal => 0,
                    bitras_core::scene::MaskStyle::Outer => 1,
                    bitras_core::scene::MaskStyle::Inner => 2,
                    bitras_core::scene::MaskStyle::Solid => 3,
                },
            );
        }
        let fs_verts: [f32; 48] = [
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0,
        ];
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&fs_verts),
            glow::DYNAMIC_DRAW,
        );
        gl.draw_arrays(glow::TRIANGLES, 0, 6);
    }

    /// One morphology pass (per-channel min/max neighborhood, F-054)
    /// using the shared fullscreen quad (same layout as kawase).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current and the
    /// destination FBO is not bound to `src_tex`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn draw_filter_pass(
        &self,
        gl: &glow::Context,
        src_tex: Option<glow::Texture>,
        morph: Option<bitras_core::scene::Morphology>,
        conv: Option<bitras_core::scene::Convolve>,
        turb: Option<bitras_core::scene::Turbulence>,
        disp: Option<bitras_core::scene::Displacement>,
        light: Option<bitras_core::scene::Lighting>,
        vao: glow::VertexArray,
        vbo: glow::Buffer,
    ) {
        // Clamp public filter fields into their documented domains before
        // uploading uniforms (order<=7, target inside kernel, octaves<=16,
        // displacement channels 0..=3).
        let conv = conv.map(|c| c.sanitized());
        let turb = turb.map(|t| t.sanitized());
        let disp = disp.map(|d| d.sanitized());
        gl.use_program(Some(self.filter_program));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, src_tex);
        if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_src") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_texel") {
            gl.uniform_2_f32(
                Some(&loc),
                1.0 / self.width.max(1) as f32,
                1.0 / self.height.max(1) as f32,
            );
        }
        // D-31: absolute-position shader math (turbulence anchor,
        // point/spot light position) is in surface coords; texel
        // coords inside a layer target are offset by the layer origin.
        if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_origin") {
            gl.uniform_2_f32(Some(&loc), self.proj_offset.0, self.proj_offset.1);
        }
        // F-118: turbulence-map displacement shares the turbulence
        // uniforms; lighting keeps precedence (as before).
        let disp_turb = disp.and_then(|d| match d.map {
            Some(bitras_core::scene::DisplacementMap::Turbulence(t)) => Some(t),
            _ => None,
        });
        // F-124: rendered surface map for displacement (mode 10).
        let disp_surface_tex = disp.and_then(|d| match d.map {
            Some(bitras_core::scene::DisplacementMap::Surface(slot)) => self
                .surface_pool
                .get(slot as usize)
                .and_then(|o| o.as_ref())
                .map(|s| s.tex),
            _ => None,
        });
        if let Some(map_tex) = disp_surface_tex {
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(map_tex));
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_map") {
                gl.uniform_1_i32(Some(&loc), 2);
            }
            gl.active_texture(glow::TEXTURE0);
        }
        let (mode, radius) = if let Some(l) = light {
            (if l.specular { 7 } else { 6 }, (0.0, 0.0))
        } else if disp_surface_tex.is_some() {
            (10, (0.0, 0.0))
        } else if disp_turb.is_some() {
            (9, (0.0, 0.0))
        } else if turb.is_some() {
            (4, (0.0, 0.0))
        } else if disp.is_some() {
            (5, (0.0, 0.0))
        } else {
            match (morph, conv) {
                (_, Some(_)) => (3, (0.0, 0.0)),
                (Some(m), None) => (
                    match m.op {
                        bitras_core::scene::MorphOp::Erode => 1,
                        bitras_core::scene::MorphOp::Dilate => 2,
                    },
                    (m.radius[0].clamp(0.0, 32.0), m.radius[1].clamp(0.0, 32.0)),
                ),
                (None, None) => (0, (0.0, 0.0)),
            }
        };
        if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_radius") {
            gl.uniform_2_f32(Some(&loc), radius.0, radius.1);
        }
        if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_mode") {
            gl.uniform_1_i32(Some(&loc), mode);
        }
        if let Some(c) = conv {
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_kernel") {
                gl.uniform_1_f32_slice(Some(&loc), &c.kernel);
            }
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_kdims") {
                gl.uniform_2_f32(Some(&loc), c.order.0 as f32, c.order.1 as f32);
            }
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_target") {
                gl.uniform_2_f32(Some(&loc), c.target.0 as f32, c.target.1 as f32);
            }
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_scale") {
                gl.uniform_1_f32(Some(&loc), if c.divisor != 0.0 { c.divisor } else { 1.0 });
            }
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_bias") {
                gl.uniform_1_f32(Some(&loc), c.bias);
            }
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_preserve") {
                gl.uniform_1_i32(Some(&loc), if c.preserve_alpha { 1 } else { 0 });
            }
        }
        if let Some(t) = turb.or(disp_turb) {
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_tfreq") {
                gl.uniform_2_f32(Some(&loc), t.base_frequency.0, t.base_frequency.1);
            }
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_seed") {
                gl.uniform_1_i32(Some(&loc), t.seed as i32);
            }
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_octaves") {
                gl.uniform_1_i32(Some(&loc), t.octaves as i32);
            }
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_ttype") {
                gl.uniform_1_i32(
                    Some(&loc),
                    match t.turb_type {
                        bitras_core::scene::TurbType::FractalNoise => 1,
                        bitras_core::scene::TurbType::Turbulence => 0,
                    },
                );
            }
        }
        if let Some(d) = disp {
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_disp") {
                gl.uniform_4_f32(
                    Some(&loc),
                    d.scale,
                    d.x_channel as f32,
                    d.y_channel as f32,
                    0.0,
                );
            }
        }
        if let Some(l) = light {
            // F-076: pack lighting params into u_kernel vec4 slots:
            // [0] surfaceScale,constant,exponent,kernelUnit
            // [1] color rgba  [2] type,ax,ay,az  [3] bx,by,bz,coneRad
            // [4] spotExponent,0,0,0 (distant: a = azimuth,elevation rad)
            use bitras_core::scene::LightSource;
            let (ty, a, b, cone, sexp) = match l.light {
                LightSource::Distant { azimuth, elevation } => (
                    0.0,
                    (azimuth.to_radians(), elevation.to_radians(), 0.0),
                    (0.0, 0.0, 0.0),
                    0.0,
                    0.0,
                ),
                LightSource::Point { x, y, z } => (1.0, (x, y, z), (0.0, 0.0, 0.0), 0.0, 0.0),
                LightSource::Spot {
                    x,
                    y,
                    z,
                    points_at_x,
                    points_at_y,
                    points_at_z,
                    exponent,
                    limiting_cone_angle,
                } => (
                    2.0,
                    (x, y, z),
                    (points_at_x, points_at_y, points_at_z),
                    limiting_cone_angle.to_radians(),
                    exponent,
                ),
            };
            let packed = [
                l.surface_scale,
                l.constant,
                l.exponent,
                l.kernel_unit_length,
                l.color.r,
                l.color.g,
                l.color.b,
                l.color.a,
                ty,
                a.0,
                a.1,
                a.2,
                b.0,
                b.1,
                b.2,
                cone,
                sexp,
                0.0,
                0.0,
                0.0,
            ];
            if let Some(loc) = gl.get_uniform_location(self.filter_program, "u_kernel") {
                gl.uniform_1_f32_slice(Some(&loc), &packed);
            }
        }
        let fs_verts: [f32; 48] = [
            // tri 1: TL, BL, BR
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, // tri 2: TL, BR, TR
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0,
        ];
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&fs_verts),
            glow::DYNAMIC_DRAW,
        );
        gl.draw_arrays(glow::TRIANGLES, 0, 6);
    }

    /// Copy the backdrop region (screen -> blur texture origin) as-is.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    /// Retain the just-blurred backdrop (`blur_tex_a`) in the cache
    /// texture for the next identical frame (F-110).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(crate) unsafe fn store_glass_cache(
        &mut self,
        key: u64,
        tw: u32,
        th: u32,
        vao: glow::VertexArray,
        vbo: glow::Buffer,
    ) {
        let gl = &self.gl;
        if key == 0 {
            return;
        }
        // F-119: reuse the matching entry when present (LRU touch);
        // otherwise evict LRU entries past budget and allocate.
        let cost = (tw as u64) * (th as u64) * 4;
        let existing = self
            .glass_cache
            .iter()
            .position(|(k, s, _, _)| *k == key && *s == (tw, th));
        let idx = match existing {
            Some(pos) => {
                let entry = self.glass_cache.remove(pos);
                self.glass_cache.push(entry);
                self.glass_cache.len() - 1
            }
            None => {
                if cost > crate::GLASS_CACHE_MAX_BYTES {
                    return;
                }
                let mut total: u64 = self
                    .glass_cache
                    .iter()
                    .map(|(_, s, _, _)| (s.0 as u64) * (s.1 as u64) * 4)
                    .sum();
                while !self.glass_cache.is_empty()
                    && (self.glass_cache.len() >= crate::GLASS_CACHE_MAX_ENTRIES
                        || total + cost > crate::GLASS_CACHE_MAX_BYTES)
                {
                    let (_, s, tex, fbo) = self.glass_cache.remove(0);
                    total -= (s.0 as u64) * (s.1 as u64) * 4;
                    gl.delete_texture(tex);
                    gl.delete_framebuffer(fbo);
                }
                let (tex, fbo) = match (gl.create_texture(), gl.create_framebuffer()) {
                    (Ok(tex), Ok(fbo)) => (tex, fbo),
                    (Ok(tex), Err(_)) => {
                        gl.delete_texture(tex);
                        return;
                    }
                    // GL-4: don't leak the framebuffer created alongside a
                    // failed texture allocation.
                    (Err(_), Ok(fbo)) => {
                        gl.delete_framebuffer(fbo);
                        return;
                    }
                    (Err(_), Err(_)) => return,
                };
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA as i32,
                    tw as i32,
                    th as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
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
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_S,
                    glow::CLAMP_TO_EDGE as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_T,
                    glow::CLAMP_TO_EDGE as i32,
                );
                gl.bind_texture(glow::TEXTURE_2D, None);
                self.glass_cache.push((key, (tw, th), tex, fbo));
                self.glass_cache.len() - 1
            }
        };
        let (_, _, tex, fbo) = self.glass_cache[idx];
        gl.disable(glow::BLEND);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(tex),
            0,
        );
        gl.viewport(0, 0, tw as i32, th as i32);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        self.draw_kawase_pass(
            gl,
            Some(self.shadow.blur_tex_a),
            1.0 / tw as f32,
            1.0 / th as f32,
            0.0,
            vao,
            vbo,
        );
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn copy_glass_region(
        &mut self,
        sr: &Rect,
        tw: u32,
        th: u32,
        pad: u32,
        rw: u32,
        rh: u32,
        src_tex: glow::Texture,
    ) {
        let program = self.program;
        let vao = self.vao;
        let vbo = self.vbo;
        let bw = self.width as f32;
        let bh = self.height as f32;
        // D-31: in a layer target the backdrop texture is the layer scratch;
        // sr is surface-space, so subtract the layer origin.
        let rx = sr.x - pad as f32 - self.proj_offset.0;
        let ry = sr.y - pad as f32 - self.proj_offset.1;

        self.gl
            .bind_framebuffer(glow::FRAMEBUFFER, Some(self.shadow.blur_fbo));
        self.gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(self.shadow.blur_tex_a),
            0,
        );
        self.gl.viewport(0, 0, tw as i32, th as i32);

        self.gl.use_program(Some(program));
        let proj = ortho_projection(tw as f32, th as f32);
        if let Some(loc) = self.gl.get_uniform_location(program, "u_proj") {
            self.gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_mode") {
            self.gl.uniform_1_i32(Some(&loc), 0);
        }
        self.gl.active_texture(glow::TEXTURE0);
        self.gl.bind_texture(glow::TEXTURE_2D, Some(src_tex));
        if let Some(loc) = self.gl.get_uniform_location(program, "u_tex") {
            self.gl.uniform_1_i32(Some(&loc), 0);
        }

        // Map the screen-space region (`rw`/`rh`, already including the blur
        // padding) onto the blur texture. At 1:1 the texture is exactly that
        // size; for oversized panels it is the downscaled copy, so the UV
        // span must stay in screen pixels.
        // The blur texture is sampled top-down by the composite (v_uv.v == 0
        // at the screen's top edge), while the FBO texture is stored
        // bottom-up (v == 0 is the screen's bottom row). Flip V so the patch
        // lands in the same orientation the composite expects.
        let mut tmp = Vec::with_capacity(48);
        let u0 = rx / bw;
        let v0 = (bh - ry) / bh;
        let u1 = (rx + rw as f32) / bw;
        let v1 = (bh - (ry + rh as f32)) / bh;
        let x0 = 0.0f32;
        let y0 = 0.0f32;
        let x1 = tw as f32;
        let y1 = th as f32;
        push_copy_vert(&mut tmp, x0, y0, u0, v0, 1.0, 1.0, 1.0, 1.0);
        push_copy_vert(&mut tmp, x0, y1, u0, v1, 1.0, 1.0, 1.0, 1.0);
        push_copy_vert(&mut tmp, x1, y1, u1, v1, 1.0, 1.0, 1.0, 1.0);
        push_copy_vert(&mut tmp, x0, y0, u0, v0, 1.0, 1.0, 1.0, 1.0);
        push_copy_vert(&mut tmp, x1, y1, u1, v1, 1.0, 1.0, 1.0, 1.0);
        push_copy_vert(&mut tmp, x1, y0, u1, v0, 1.0, 1.0, 1.0, 1.0);

        self.gl.bind_vertex_array(Some(vao));
        self.gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        self.gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&tmp),
            glow::DYNAMIC_DRAW,
        );
        self.gl.disable(glow::BLEND);
        self.gl.draw_arrays(glow::TRIANGLES, 0, 6);
        self.gl.enable(glow::BLEND);
        self.gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
    }

    /// Composite the blurred backdrop with rounded mask + tint + fresnel.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    #[allow(clippy::too_many_arguments)]
    unsafe fn render_glass_composite(
        &mut self,
        sr: &Rect,
        iw: u32,
        ih: u32,
        pad: u32,
        tint: &Color,
        border_radius: [f32; 4],
        edge: f32,
    ) {
        let program = self.glass_program;
        let vao = self.vao;
        let vbo = self.vbo;
        let width = self.width as f32;
        let height = self.height as f32;
        // D-34: the quad stays in screen pixels even when the blur texture
        // is a downscaled copy, so the SDF, radii and bevel keep their
        // screen-space size and only the backdrop sampling is upscaled.
        let sw = iw + pad * 2;
        let sh = ih + pad * 2;

        self.gl.use_program(Some(program));
        let proj = ortho_projection_offset(width, height, self.proj_offset.0, self.proj_offset.1);
        if let Some(loc) = self.gl.get_uniform_location(program, "u_proj") {
            self.gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
        }
        self.gl.active_texture(glow::TEXTURE0);
        self.gl
            .bind_texture(glow::TEXTURE_2D, Some(self.shadow.blur_tex_a));
        if let Some(loc) = self.gl.get_uniform_location(program, "u_src") {
            self.gl.uniform_1_i32(Some(&loc), 0);
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_size") {
            self.gl.uniform_2_f32(Some(&loc), sw as f32, sh as f32);
        }
        let p = pad as f32;
        if let Some(loc) = self.gl.get_uniform_location(program, "u_rect") {
            self.gl
                .uniform_4_f32(Some(&loc), p, p, iw as f32, ih as f32);
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_radius") {
            self.gl.uniform_4_f32(
                Some(&loc),
                border_radius[0],
                border_radius[1],
                border_radius[2],
                border_radius[3],
            );
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_tint") {
            self.gl
                .uniform_4_f32(Some(&loc), tint.r, tint.g, tint.b, tint.a);
        }
        if let Some(loc) = self.gl.get_uniform_location(program, "u_edge") {
            self.gl.uniform_1_f32(Some(&loc), edge);
        }

        let bx = sr.x - p;
        let by = sr.y - p;
        let mut tmp = Vec::with_capacity(48);
        emit_rect_verts(
            &mut tmp,
            &Rect::new(bx, by, sw as f32, sh as f32),
            1.0,
            1.0,
            1.0,
            1.0,
        );

        self.gl.bind_vertex_array(Some(vao));
        self.gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        self.gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&tmp),
            glow::DYNAMIC_DRAW,
        );
        self.gl.enable(glow::BLEND);
        self.gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        self.gl.draw_arrays(glow::TRIANGLES, 0, 6);
    }
}

/// Push one vertex in the VERT layout (pos + uv + color).
#[allow(clippy::too_many_arguments)]
fn push_copy_vert(
    buf: &mut Vec<f32>,
    x: f32,
    y: f32,
    u: f32,
    v: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    buf.extend_from_slice(&[x, y, u, v, r, g, b, a]);
}

impl OpenGLBackend {
    /// Ensure the full-frame backdrop texture and mipmapped RGBA16F
    /// frost pyramid exist for frame size `(fw, fh)`.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    unsafe fn ensure_phys_resources(&mut self, fw: u32, fh: u32) -> bool {
        use glow::HasContext as _;
        let gl = &self.gl;
        let backdrop_ok = match self.phys_backdrop_tex.as_ref() {
            Some((bw, bh, _)) if *bw == fw && *bh == fh => true,
            _ => {
                if let Some((_, _, old)) = self.phys_backdrop_tex.take() {
                    gl.delete_texture(old);
                }
                match gl.create_texture() {
                    Ok(tex) => {
                        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                        gl.tex_image_2d(
                            glow::TEXTURE_2D,
                            0,
                            glow::RGBA as i32,
                            fw as i32,
                            fh as i32,
                            0,
                            glow::RGBA,
                            glow::UNSIGNED_BYTE,
                            glow::PixelUnpackData::Slice(None),
                        );
                        for (param, val) in [
                            (glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32),
                            (glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32),
                            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32),
                            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32),
                        ] {
                            gl.tex_parameter_i32(glow::TEXTURE_2D, param, val);
                        }
                        gl.bind_texture(glow::TEXTURE_2D, None);
                        self.phys_backdrop_tex = Some((fw, fh, tex));
                        true
                    }
                    Err(_) => false,
                }
            }
        };
        if !backdrop_ok {
            return false;
        }
        if self.phys_pyramid_key == (fw, fh) && self.phys_pyramid_tex.is_some() {
            return true;
        }
        for fb in self.phys_pyramid_fbos.drain(..) {
            gl.delete_framebuffer(fb);
        }
        if let Some(tex) = self.phys_pyramid_tex.take() {
            gl.delete_texture(tex);
        }
        let dims = bitras_core::physical_glass::pyramid_mip_dims(fw, fh);
        let Ok(tex) = gl.create_texture() else {
            return false;
        };
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        for (k, &(dw, dh)) in dims.iter().enumerate() {
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                k as i32,
                glow::RGBA16F as i32,
                dw.max(1) as i32,
                dh.max(1) as i32,
                0,
                glow::RGBA,
                glow::HALF_FLOAT,
                glow::PixelUnpackData::Slice(None),
            );
        }
        for (param, val) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, param, val);
        }
        gl.bind_texture(glow::TEXTURE_2D, None);
        let mut fbos = Vec::with_capacity(dims.len());
        for k in 0..dims.len() {
            match gl.create_framebuffer() {
                Ok(fb) => {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fb));
                    gl.framebuffer_texture_2d(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(tex),
                        k as i32,
                    );
                    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                    fbos.push(fb);
                }
                Err(_) => {
                    for f in fbos {
                        gl.delete_framebuffer(f);
                    }
                    gl.delete_texture(tex);
                    return false;
                }
            }
        }
        self.phys_pyramid_tex = Some(tex);
        self.phys_pyramid_fbos = fbos;
        self.phys_pyramid_key = (fw, fh);
        true
    }

    /// Full physical slab: sharp full-frame backdrop copy, 13-tap frost
    /// pyramid build, then the slab composite over expanded bounds.
    /// Tint/blur radius are unused in physical mode (Rune parity).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn render_physical_glass(
        &mut self,
        rect: &Rect,
        _tint: &Color,
        border_radius: [f32; 4],
        optics: &GlassOptics,
        fluence_grid: Option<&FluenceGrid>,
        glass_lights: &[GlassLight],
    ) {
        use bitras_core::physical_glass::{pyramid_mip_dims, reach_for, GlassSlab};
        use glow::HasContext as _;
        let sr = *rect;
        if sr.width <= 0.0 || sr.height <= 0.0 {
            return;
        }
        self.flush();
        let vao = self.vao;
        let vbo = self.vbo;
        // L5: nested inside a sized layer, the backdrop copy must
        // span the layer target, not the full surface (copying the
        // surface extent from a smaller FBO reads out of bounds).
        let (fw, fh) = if self.layer_targets.len() >= 2 {
            self.layer_stack
                .last()
                .map(|(scratch, ..)| (scratch.w.max(1), scratch.h.max(1)))
                .unwrap_or((self.width.max(1), self.height.max(1)))
        } else {
            (self.width.max(1), self.height.max(1))
        };
        let fbo = if self.layer_targets.len() >= 2 {
            self.layer_targets.last().copied().unwrap_or(self.fbo)
        } else {
            self.fbo
        };
        if !self.ensure_phys_resources(fw, fh) {
            return;
        }
        let Some(backdrop) = self.phys_backdrop_tex.as_ref() else {
            return;
        };
        let backdrop_tex = backdrop.2;
        let pyramid_tex = match self.phys_pyramid_tex {
            Some(t) => t,
            None => return,
        };
        let fluence_tex = self.lit_fluence_texture(fluence_grid);
        let stencil = self.gl.is_enabled(glow::STENCIL_TEST);
        if stencil {
            self.gl.disable(glow::STENCIL_TEST);
        }
        let gl = &self.gl;
        // 1) Sharp full-frame backdrop copy (read buffer = current FBO).
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.bind_texture(glow::TEXTURE_2D, Some(backdrop_tex));
        gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, fw as i32, fh as i32);
        gl.bind_texture(glow::TEXTURE_2D, None);
        // 2) Pyramid: 13-tap downsample chain into mip levels.
        gl.disable(glow::BLEND);
        let dims = pyramid_mip_dims(fw, fh);
        let fs_verts: [f32; 48] = [
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0,
        ];
        for (k, &(dw, dh)) in dims.iter().enumerate() {
            let fb = self.phys_pyramid_fbos[k];
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fb));
            gl.viewport(0, 0, dw.max(1) as i32, dh.max(1) as i32);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(self.phys_down_program));
            let (src_tex, src_dims) = if k == 0 {
                (backdrop_tex, (fw, fh))
            } else {
                (pyramid_tex, dims[k - 1])
            };
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(src_tex));
            let prog = self.phys_down_program;
            if let Some(loc) = gl.get_uniform_location(prog, "u_src") {
                gl.uniform_1_i32(Some(&loc), 0);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_texel") {
                gl.uniform_2_f32(
                    Some(&loc),
                    1.0 / src_dims.0.max(1) as f32,
                    1.0 / src_dims.1.max(1) as f32,
                );
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_lod") {
                gl.uniform_1_f32(Some(&loc), if k == 0 { 0.0 } else { (k - 1) as f32 });
            }
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(&fs_verts),
                glow::DYNAMIC_DRAW,
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
        }
        gl.bind_texture(glow::TEXTURE_2D, None);
        // 3) Composite over expanded bounds onto the target.
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.viewport(0, 0, fw as i32, fh as i32);
        if stencil {
            gl.enable(glow::STENCIL_TEST);
        }
        let o = optics.sanitized();
        let mut slab = GlassSlab::from_optics(sr, border_radius, &o);
        let (ox, oy) = self.proj_offset;
        slab.a[0] -= ox;
        slab.a[1] -= oy;
        if slab.b[2] > 0.0 {
            slab.b[0] -= ox;
            slab.b[1] -= oy;
        }
        let st = o.settings.sanitized();
        let program = self.phys_glass_program;
        gl.use_program(Some(program));
        let proj =
            ortho_projection_offset(fw as f32, fh as f32, self.proj_offset.0, self.proj_offset.1);
        let set_v4 = |name: &str, v: [f32; 4]| {
            if let Some(loc) = gl.get_uniform_location(program, name) {
                gl.uniform_4_f32(Some(&loc), v[0], v[1], v[2], v[3]);
            }
        };
        if let Some(loc) = gl.get_uniform_location(program, "u_proj") {
            gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
        }
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(backdrop_tex));
        if let Some(loc) = gl.get_uniform_location(program, "u_backdrop") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, Some(pyramid_tex));
        if let Some(loc) = gl.get_uniform_location(program, "u_pyramid") {
            gl.uniform_1_i32(Some(&loc), 1);
        }
        gl.active_texture(glow::TEXTURE2);
        gl.bind_texture(glow::TEXTURE_2D, fluence_tex);
        if let Some(loc) = gl.get_uniform_location(program, "u_fluence") {
            gl.uniform_1_i32(Some(&loc), 2);
        }
        if let Some(loc) = gl.get_uniform_location(program, "u_frame") {
            gl.uniform_2_f32(Some(&loc), fw as f32, fh as f32);
        }
        let scalars: [(&str, f32); 5] = [
            ("u_levels", dims.len().max(1) as f32),
            ("u_env", st.env),
            ("u_shadow_str", st.shadow),
            ("u_caustic", st.caustic),
            ("u_shadow_blur", st.shadow_blur),
        ];
        for (name, v) in scalars {
            if let Some(loc) = gl.get_uniform_location(program, name) {
                gl.uniform_1_f32(Some(&loc), v);
            }
        }
        if let Some(loc) = gl.get_uniform_location(program, "u_shadow_off") {
            gl.uniform_2_f32(Some(&loc), st.shadow_offset[0], st.shadow_offset[1]);
        }
        set_v4("u_a", slab.a);
        set_v4("u_b", slab.b);
        set_v4("u_r", slab.r);
        set_v4("u_p0", slab.p0);
        set_v4("u_p1", slab.p1);
        set_v4("u_tint", slab.tint);
        let mut lpos = [[0.0f32; 4]; 64];
        let mut lcol = [[0.0f32; 4]; 64];
        let mut count: i32 = 0;
        for (i, l) in glass_lights.iter().take(64).enumerate() {
            let ls = l.sanitized();
            lpos[i] = [ls.pos[0] - ox, ls.pos[1] - oy, ls.pos[2], ls.pos[3]];
            lcol[i] = ls.color;
            count = (i + 1) as i32;
        }
        if let Some(loc) = gl.get_uniform_location(program, "u_light_pos") {
            gl.uniform_4_f32_slice(
                Some(&loc),
                &lpos.iter().flatten().copied().collect::<Vec<f32>>(),
            );
        }
        if let Some(loc) = gl.get_uniform_location(program, "u_light_color") {
            gl.uniform_4_f32_slice(
                Some(&loc),
                &lcol.iter().flatten().copied().collect::<Vec<f32>>(),
            );
        }
        if let Some(loc) = gl.get_uniform_location(program, "u_light_count") {
            gl.uniform_1_i32(Some(&loc), count);
        }
        gl.active_texture(glow::TEXTURE0);
        // Expanded quad in surface coords (proj offset applies).
        let reach = reach_for(&st);
        let mut min_x = slab.a[0] + ox;
        let mut min_y = slab.a[1] + oy;
        let mut max_x = min_x + slab.a[2].max(0.0);
        let mut max_y = min_y + slab.a[3].max(0.0);
        if slab.b[2] > 0.0 {
            min_x = min_x.min(slab.b[0] + ox);
            min_y = min_y.min(slab.b[1] + oy);
            max_x = max_x.max(slab.b[0] + ox + slab.b[2]);
            max_y = max_y.max(slab.b[1] + oy + slab.b[3]);
        }
        let qx = (min_x - reach).floor();
        let qy = (min_y - reach).floor();
        let qw = (max_x + reach).ceil() - qx;
        let qh = (max_y + reach).ceil() - qy;
        let mut tmp = Vec::with_capacity(48);
        emit_rect_verts(
            &mut tmp,
            &Rect::new(qx, qy, qw.max(1.0), qh.max(1.0)),
            1.0,
            1.0,
            1.0,
            1.0,
        );
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&tmp),
            glow::DYNAMIC_DRAW,
        );
        gl.disable(glow::BLEND);
        gl.draw_arrays(glow::TRIANGLES, 0, 6);
        gl.active_texture(glow::TEXTURE2);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.active_texture(glow::TEXTURE0);
        gl.enable(glow::BLEND);
        gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        gl.bind_vertex_array(None);
    }
}
