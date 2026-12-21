//! Shadow pipeline -- separable Gaussian blur via FBO.

use glow::HasContext;

use bitras_core::geometry::Rect;
use bitras_core::scene::Shadow;

use crate::shaders::{emit_rect_verts, ortho_projection, ortho_projection_offset};

/// Cap for a single blur allocation. Regions whose padded size exceeds it
/// are blurred at a reduced resolution instead of being dropped (D-34);
/// the glass pipeline shares the same budget and blur textures.
pub(crate) const MAX_BLUR_REGION: u32 = 4096;

// ---------------------------------------------------------------------------
// ShadowPipeline
// ---------------------------------------------------------------------------

pub struct ShadowPipeline {
    pub blur_program: glow::Program,
    pub comp_program: glow::Program,
    pub blur_fbo: glow::Framebuffer,
    pub blur_tex_a: glow::Texture,
    pub blur_tex_b: glow::Texture,
    pub blur_w: u32,
    pub blur_h: u32,
}

impl ShadowPipeline {
    /// Create a new shadow pipeline with pre-compiled shader programs.
    ///
    /// Returns `Err` on GL object-creation failure so the backend can be
    /// refused at init time instead of panicking (G5).
    pub fn new(
        gl: &glow::Context,
        blur_program: glow::Program,
        comp_program: glow::Program,
    ) -> Result<Self, String> {
        // SAFETY: Caller guarantees a valid OpenGL context is current.
        unsafe {
            let blur_fbo = match gl.create_framebuffer() {
                Ok(f) => f,
                Err(e) => {
                    // #44: clean up the programs handed to this constructor.
                    gl.delete_program(blur_program);
                    gl.delete_program(comp_program);
                    return Err(format!("create blur fbo: {e}"));
                }
            };
            let blur_tex_a = match gl.create_texture() {
                Ok(t) => t,
                Err(e) => {
                    gl.delete_framebuffer(blur_fbo);
                    gl.delete_program(blur_program);
                    gl.delete_program(comp_program);
                    return Err(format!("create blur tex a: {e}"));
                }
            };
            let blur_tex_b = match gl.create_texture() {
                Ok(t) => t,
                Err(e) => {
                    gl.delete_texture(blur_tex_a);
                    gl.delete_framebuffer(blur_fbo);
                    gl.delete_program(blur_program);
                    gl.delete_program(comp_program);
                    return Err(format!("create blur tex b: {e}"));
                }
            };
            Ok(Self {
                blur_program,
                comp_program,
                blur_fbo,
                blur_tex_a,
                blur_tex_b,
                blur_w: 0,
                blur_h: 0,
            })
        }
    }

    /// Render a drop shadow using separable box blur via FBO.
    /// Note: `rect` already includes the shadow offset (applied by the batcher).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn render_shadow(
        &mut self,
        rect: &Rect,
        shadow: &Shadow,
        gl: &glow::Context,
        program: glow::Program,
        white_tex: glow::Texture,
        vao: glow::VertexArray,
        vbo: glow::Buffer,
        fbo: glow::Framebuffer,
        width: u32,
        height: u32,
        vertices: &mut Vec<f32>,
        ox: f32,
        oy: f32,
    ) {
        // #48: reject non-finite alpha/colour and degenerate/non-finite
        // rects before they reach vertex emission or the blur sizing math.
        if !shadow.blur_radius.is_finite() {
            return;
        }
        let radius = (shadow.blur_radius.max(0.0).ceil() as u32).min(64);
        let sa = shadow.color.a;
        if !sa.is_finite() || sa <= 0.0 {
            return;
        }
        if !shadow.color.r.is_finite() || !shadow.color.g.is_finite() || !shadow.color.b.is_finite()
        {
            return;
        }

        // rect already includes shadow offset -- use directly
        let sr = *rect;
        if !sr.x.is_finite()
            || !sr.y.is_finite()
            || !sr.width.is_finite()
            || !sr.height.is_finite()
            || sr.width <= 0.0
            || sr.height <= 0.0
        {
            return;
        }

        if radius == 0 {
            // No blur: just draw a solid shadow rect
            emit_rect_verts(
                vertices,
                &sr,
                shadow.color.r,
                shadow.color.g,
                shadow.color.b,
                shadow.color.a,
            );
            return;
        }

        let pad = radius;
        let iw = (sr.width.ceil() as u32).max(1);
        let ih = (sr.height.ceil() as u32).max(1);
        // D-34: oversized shadows used to collapse into a hard rect with a
        // fabricated alpha. Blur a downscaled copy instead and let the
        // composite pass upsample it, keeping the blur radius in screen
        // pixels (the same schedule as the glass pipeline).
        let texel_budget = MAX_BLUR_REGION.saturating_sub(pad * 2).max(1);
        let scale = iw.max(ih).div_ceil(texel_budget).max(1);
        let dw = iw.div_ceil(scale);
        let dh = ih.div_ceil(scale);
        let dpad = pad.div_ceil(scale);
        let tw = dw + dpad * 2;
        let th = dh + dpad * 2;

        self.ensure_blur_textures(gl, tw, th);

        // Flush pending geometry before switching to blur pipeline
        // (caller must flush before calling this method)

        // 1) Render solid shadow rect into blur_tex_a (with padding)
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.blur_fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(self.blur_tex_a),
            0,
        );
        gl.viewport(0, 0, tw as i32, th as i32);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);

        // Draw the shadow rect at offset (dpad, dpad) within the blur texture
        let (cr, cg, cb, ca) = (
            shadow.color.r,
            shadow.color.g,
            shadow.color.b,
            shadow.color.a,
        );
        let bx0 = dpad as f32;
        let by0 = dpad as f32;
        // Use main program to draw rect into blur FBO
        gl.use_program(Some(program));
        let proj = ortho_projection(tw as f32, th as f32);
        if let Some(loc) = gl.get_uniform_location(program, "u_proj") {
            gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
        }
        if let Some(loc) = gl.get_uniform_location(program, "u_mode") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(white_tex));
        if let Some(loc) = gl.get_uniform_location(program, "u_tex") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        let mut tmp_verts = Vec::with_capacity(48);
        emit_rect_verts(
            &mut tmp_verts,
            &Rect::new(bx0, by0, dw as f32, dh as f32),
            cr,
            cg,
            cb,
            ca,
        );
        let vert_bytes = bytemuck::cast_slice(&tmp_verts);
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vert_bytes, glow::DYNAMIC_DRAW);
        // Step 1: write the straight shadow color into the cleared blur FBO.
        // No blending -- the FBO starts transparent and a single fill must land
        // as-is (blending here would square the alpha: ca -> ca*ca).
        gl.disable(glow::BLEND);
        gl.draw_arrays(glow::TRIANGLES, 0, 6);

        // D-34: the Gaussian kernel is in texels; shrink it by the downscale
        // factor so the blur keeps its screen-space sigma.
        // #48: do the padded pixel math in f32 so huge rects cannot overflow
        // u32 before the cast.
        let rx = ((radius as f32) * tw as f32 / (iw as f32 + (pad * 2) as f32))
            .ceil()
            .max(1.0) as i32;
        let ry = ((radius as f32) * th as f32 / (ih as f32 + (pad * 2) as f32))
            .ceil()
            .max(1.0) as i32;

        // 2) H-pass blur: blur_tex_a -> blur_tex_b
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(self.blur_tex_b),
            0,
        );
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        self.draw_blur_pass(
            gl,
            Some(self.blur_tex_a),
            1.0 / tw as f32,
            0.0,
            rx,
            vao,
            vbo,
        );

        // 3) V-pass blur: blur_tex_b -> blur_tex_a
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(self.blur_tex_a),
            0,
        );
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        self.draw_blur_pass(
            gl,
            Some(self.blur_tex_b),
            0.0,
            1.0 / th as f32,
            ry,
            vao,
            vbo,
        );

        // 4) Composite blur_tex_a onto the target FBO (main or a
        // layer/surface/mask scratch; F-204).
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.viewport(0, 0, width as i32, height as i32);
        self.draw_comp_pass(
            gl,
            Some(self.blur_tex_a),
            shadow.style,
            dpad as f32 / tw as f32,
            dpad as f32 / th as f32,
            dw as f32 / tw as f32,
            dh as f32 / th as f32,
            sr.x - pad as f32,
            sr.y - pad as f32,
            sr.width + pad as f32 * 2.0,
            sr.height + pad as f32 * 2.0,
            width,
            height,
            vao,
            vbo,
            ox,
            oy,
        );

        // Restore target FBO state
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.viewport(0, 0, width as i32, height as i32);
        gl.bind_vertex_array(None);
    }

    /// Ensure blur textures are at least (w, h).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub unsafe fn ensure_blur_textures(&mut self, gl: &glow::Context, w: u32, h: u32) {
        if w == self.blur_w && h == self.blur_h {
            return;
        }
        self.blur_w = w;
        self.blur_h = h;
        for &tex in &[self.blur_tex_a, self.blur_tex_b] {
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA as i32,
                w as i32,
                h as i32,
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
        }
        gl.bind_texture(glow::TEXTURE_2D, None);
    }

    /// Execute one blur pass (H or V) using the Gaussian blur shader.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn draw_blur_pass(
        &self,
        gl: &glow::Context,
        src_tex: Option<glow::Texture>,
        dx: f32,
        dy: f32,
        radius: i32,
        vao: glow::VertexArray,
        vbo: glow::Buffer,
    ) {
        gl.use_program(Some(self.blur_program));

        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, src_tex);
        if let Some(loc) = gl.get_uniform_location(self.blur_program, "u_src") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        if let Some(loc) = gl.get_uniform_location(self.blur_program, "u_texel_dir") {
            gl.uniform_2_f32(Some(&loc), dx, dy);
        }
        if let Some(loc) = gl.get_uniform_location(self.blur_program, "u_radius") {
            gl.uniform_1_i32(Some(&loc), radius);
        }

        // Full-screen quad (NDC: -1..1)
        // blur vertex shader maps [0,1] -> [-1,1] via pos*2-1. Vertices use
        // the shared VERT layout (pos + uv + color, 8 floats / 32-byte
        // stride) so the common VAO reads them correctly.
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

    /// Composite a texture onto the main FBO at a given position.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_comp_pass(
        &self,
        gl: &glow::Context,
        src_tex: Option<glow::Texture>,
        style: bitras_core::scene::MaskStyle,
        ix: f32,
        iy: f32,
        iw: f32,
        ih: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        surface_w: u32,
        surface_h: u32,
        vao: glow::VertexArray,
        vbo: glow::Buffer,
        ox: f32,
        oy: f32,
    ) {
        gl.use_program(Some(self.comp_program));

        let proj = ortho_projection_offset(surface_w as f32, surface_h as f32, ox, oy);
        if let Some(loc) = gl.get_uniform_location(self.comp_program, "u_proj") {
            gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
        }
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, src_tex);
        if let Some(loc) = gl.get_uniform_location(self.comp_program, "u_src") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        // F-067: style + interior rect in region UV (pad offset).
        if let Some(loc) = gl.get_uniform_location(self.comp_program, "u_interior") {
            gl.uniform_2_f32(Some(&loc), ix, iy);
        }
        if let Some(loc) = gl.get_uniform_location(self.comp_program, "u_interior_wh") {
            gl.uniform_2_f32(Some(&loc), iw, ih);
        }
        if let Some(loc) = gl.get_uniform_location(self.comp_program, "u_style") {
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

        let x1 = x + w;
        let y1 = y + h;
        let comp_verts: [f32; 48] = [
            // tri 1: TL, BL, BR
            x, y, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, x, y1, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, x1, y1, 1.0,
            1.0, 1.0, 1.0, 1.0, 1.0, // tri 2: TL, BR, TR
            x, y, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, x1, y1, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, x1, y, 1.0,
            0.0, 1.0, 1.0, 1.0, 1.0,
        ];
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytemuck::cast_slice(&comp_verts),
            glow::DYNAMIC_DRAW,
        );
        // Composite the blurred shadow with Porter-Duff "source over".
        // Alpha uses (ONE, ONE_MINUS_SRC_ALPHA) so an opaque backdrop stays
        // exactly opaque instead of degrading with each shadow pass.
        gl.enable(glow::BLEND);
        gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        gl.draw_arrays(glow::TRIANGLES, 0, 6);
    }
}
