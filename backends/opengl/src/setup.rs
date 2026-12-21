//! Backend construction, framebuffer setup and geometry
//! flushing for `OpenGLBackend` (split from `lib.rs`,
//! WP-19 pure move).

use super::*;

/// Tracked GL object owned by `GlCleanup` until the backend takes ownership.
enum GlObject {
    Program(glow::Program),
    VertexArray(glow::VertexArray),
    Buffer(glow::Buffer),
    Texture(glow::Texture),
    Framebuffer(glow::Framebuffer),
    Renderbuffer(glow::Renderbuffer),
}

/// #44: RAII cleanup for partially constructed backends so any failed
/// creation path releases every GL object created so far.
struct GlCleanup {
    gl: Rc<glow::Context>,
    objects: Vec<GlObject>,
}

impl GlCleanup {
    fn new(gl: &Rc<glow::Context>) -> Self {
        Self {
            gl: Rc::clone(gl),
            objects: Vec::new(),
        }
    }

    fn track(&mut self, object: GlObject) {
        self.objects.push(object);
    }

    fn disarm(mut self) {
        self.objects.clear();
    }
}

impl Drop for GlCleanup {
    fn drop(&mut self) {
        // SAFETY: every handle was created on `self.gl` and is owned
        // exclusively by this guard (the backend never took ownership on a
        // failed path).
        unsafe {
            for object in self.objects.drain(..).rev() {
                match object {
                    GlObject::Program(p) => self.gl.delete_program(p),
                    GlObject::VertexArray(v) => self.gl.delete_vertex_array(v),
                    GlObject::Buffer(b) => self.gl.delete_buffer(b),
                    GlObject::Texture(t) => self.gl.delete_texture(t),
                    GlObject::Framebuffer(f) => self.gl.delete_framebuffer(f),
                    GlObject::Renderbuffer(r) => self.gl.delete_renderbuffer(r),
                }
            }
        }
    }
}

impl OpenGLBackend {
    /// Create a new OpenGL backend.
    ///
    /// The caller must provide a `glow::Context` backed by a current OpenGL 3.3+ core context.
    ///
    /// Returns `Err` if any init-time GL operation fails (shader compile/link,
    /// object creation, FBO completeness) instead of panicking (G5).
    pub fn new(gl: glow::Context, width: u32, height: u32) -> Result<Self, String> {
        Self::new_shared(Rc::new(gl), width, height)
    }

    /// Build a backend over an already-created, current GL context (B-010:
    /// the screenshot offscreen surface shares the live EGL context).
    pub(super) fn new_shared(
        gl: Rc<glow::Context>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        // SAFETY: Caller guarantees a current OpenGL 3.3+ core context is active.
        unsafe {
            let max_tex = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(1) as u32;
            let max_rb = gl.get_parameter_i32(glow::MAX_RENDERBUFFER_SIZE).max(1) as u32;
            let max_surface_dim = max_tex.min(max_rb);
            if width > max_surface_dim
                || height > max_surface_dim
                || surface_byte_len(width, height).is_none()
            {
                return Err(format!(
                    "surface {width}x{height} exceeds device limits (max dim {max_surface_dim}) or byte budget"
                ));
            }
            let mut cleanup = GlCleanup::new(&gl);
            let program = Self::compile_program(&gl, shaders::VERT_SRC, shaders::FRAG_SRC)?;
            cleanup.track(GlObject::Program(program));
            let vao = gl
                .create_vertex_array()
                .map_err(|e| format!("create vao: {e}"))?;
            cleanup.track(GlObject::VertexArray(vao));
            let vbo = gl.create_buffer().map_err(|e| format!("create vbo: {e}"))?;
            cleanup.track(GlObject::Buffer(vbo));
            let white_tex = gl
                .create_texture()
                .map_err(|e| format!("create white tex: {e}"))?;
            cleanup.track(GlObject::Texture(white_tex));
            let fbo = gl
                .create_framebuffer()
                .map_err(|e| format!("create fbo: {e}"))?;
            cleanup.track(GlObject::Framebuffer(fbo));
            let fbo_tex = gl
                .create_texture()
                .map_err(|e| format!("create fbo tex: {e}"))?;
            cleanup.track(GlObject::Texture(fbo_tex));
            let fbo_stencil = gl
                .create_renderbuffer()
                .map_err(|e| format!("create fbo stencil: {e}"))?;
            cleanup.track(GlObject::Renderbuffer(fbo_stencil));

            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));

            // Pre-allocate buffer (will be re-filled each frame via glBufferData)
            gl.buffer_data_size(glow::ARRAY_BUFFER, 0, glow::DYNAMIC_DRAW);

            // location 0: a_pos (vec2)
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, VERT_STRIDE, 0);
            // location 1: a_uv (vec2)
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, VERT_STRIDE, 8);
            // location 2: a_color (vec4)
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 4, glow::FLOAT, false, VERT_STRIDE, 16);

            gl.bind_vertex_array(None);

            // -- 1x1 white texture (for solid fills) --
            gl.bind_texture(glow::TEXTURE_2D, Some(white_tex));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA as i32,
                1,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&[255, 255, 255, 255])),
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::NEAREST as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::NEAREST as i32,
            );
            gl.bind_texture(glow::TEXTURE_2D, None);

            // -- Blur pipeline shaders --
            let blur_program =
                Self::compile_program(&gl, shaders::BLUR_VERT_SRC, shaders::BLUR_FRAG_SRC)?;
            cleanup.track(GlObject::Program(blur_program));
            let comp_program =
                Self::compile_program(&gl, shaders::COMP_VERT_SRC, shaders::COMP_FRAG_SRC)?;
            let shadow = match ShadowPipeline::new(&gl, blur_program, comp_program) {
                Ok(shadow) => {
                    // The pipeline owns these now; track each handle so a
                    // later failure releases them through the guard.
                    cleanup.objects.pop(); // blur_program was tracked above
                    cleanup.track(GlObject::Program(shadow.blur_program));
                    cleanup.track(GlObject::Program(shadow.comp_program));
                    cleanup.track(GlObject::Framebuffer(shadow.blur_fbo));
                    cleanup.track(GlObject::Texture(shadow.blur_tex_a));
                    cleanup.track(GlObject::Texture(shadow.blur_tex_b));
                    shadow
                }
                Err(e) => {
                    // ShadowPipeline::new cleaned up its own handles on
                    // error, including comp_program; drop the tracked
                    // blur_program entry too since it was consumed.
                    cleanup.objects.pop();
                    return Err(e);
                }
            };
            let glass_program =
                Self::compile_program(&gl, shaders::VERT_SRC, shaders::GLASS_FRAG_SRC)?;
            cleanup.track(GlObject::Program(glass_program));
            let lit_glass_program =
                Self::compile_program(&gl, shaders::VERT_SRC, shaders::LIT_GLASS_FRAG_SRC)?;
            cleanup.track(GlObject::Program(lit_glass_program));
            let phys_glass_program =
                Self::compile_program(&gl, shaders::VERT_SRC, shaders::PHYS_GLASS_FRAG_SRC)?;
            cleanup.track(GlObject::Program(phys_glass_program));
            let phys_down_program =
                Self::compile_program(&gl, shaders::BLUR_VERT_SRC, shaders::PHYS_DOWN_FRAG_SRC)?;
            cleanup.track(GlObject::Program(phys_down_program));
            let mask_program =
                Self::compile_program(&gl, shaders::VERT_SRC, shaders::MASK_FRAG_SRC)?;
            cleanup.track(GlObject::Program(mask_program));
            let kawase_program =
                Self::compile_program(&gl, shaders::BLUR_VERT_SRC, shaders::KAWASE_FRAG_SRC)?;
            cleanup.track(GlObject::Program(kawase_program));
            let filter_program =
                Self::compile_program(&gl, shaders::BLUR_VERT_SRC, shaders::FILTER_FRAG_SRC)?;
            cleanup.track(GlObject::Program(filter_program));
            let arith_program =
                Self::compile_program(&gl, shaders::BLUR_VERT_SRC, shaders::ARITH_FRAG_SRC)?;
            cleanup.track(GlObject::Program(arith_program));
            let sep_program =
                Self::compile_program(&gl, shaders::BLUR_VERT_SRC, shaders::SEP_FRAG_SRC)?;
            cleanup.track(GlObject::Program(sep_program));
            let custom_vao = gl
                .create_vertex_array()
                .map_err(|e| format!("create custom vao: {e}"))?;
            cleanup.track(GlObject::VertexArray(custom_vao));

            let text = TextState::new();

            let mut backend = Self {
                gl,
                program,
                vao,
                vbo,
                white_tex,
                fbo,
                fbo_tex,
                readback_scratch: std::cell::RefCell::new(Vec::new()),
                fbo_stencil,
                clip_depth: 0,
                damage_bbox: None,
                active_damage: None,
                clip_rects: Vec::new(),
                clip_rect_snapshots: Vec::new(),
                surface_rects: Vec::new(),
                clip_tess_cache: Vec::new(),
                cmd_hash: 0,
                glass_cache: Vec::new(),
                glass_cache_hits: 0,
                svg_raster_cache: Vec::new(),
                svg_raster_hits: 0,
                layer_pool: Vec::new(),
                layer_stack: Vec::new(),
                layer_targets: vec![fbo],
                proj_offset: (0.0, 0.0),
                mask_stack: Vec::new(),
                pending_mask: None,
                blend_override: None,
                transform_stack: Vec::new(),
                width,
                height,
                max_surface_dim,
                vertices: Vec::with_capacity(4096),
                rect_us: 0,
                border_us: 0,
                text_shape_us: 0,
                clip_commands: 0,
                prev_registrations: 0,
                prev_store_evictions: 0,
                text,
                shadow,
                glass_program,
                lit_glass_program,
                phys_glass_program,
                phys_down_program,
                phys_backdrop_tex: None,
                phys_pyramid_tex: None,
                phys_pyramid_fbos: Vec::new(),
                phys_pyramid_key: (0, 0),
                lit_fluence_tex: None,
                mask_program,
                kawase_program,
                filter_program,
                arith_program,
                sep_program,
                custom_programs: HashMap::new(),
                custom_vao,
                surface_pool: Vec::new(),
                surface_depths: Vec::new(),
                image_textures: HashMap::new(),
                image_texture_tick: 0,
                image_texture_bytes: 0,
                image_atlases: Vec::new(),
                image_atlas_map: HashMap::new(),
                image_atlas_tick: 0,
                rounded_cache: HashMap::new(),
                rounded_order: VecDeque::new(),
            };
            cleanup.disarm();
            backend.setup_fbo()?;
            Ok(backend)
        }
    }

    /// Read the rendered framebuffer pixels as RGBA8.
    pub fn pixels(&self) -> Vec<u8> {
        let size = (self.width as usize) * (self.height as usize) * 4;
        let mut buf = vec![0u8; size];
        // SAFETY: the context is current and `buf` is exactly w*h*4 bytes.
        unsafe { self.read_fbo_raw(&mut buf, glow::RGBA) };
        // Flip the bottom-up GL rows in place (same as the original path):
        // owning the buffer here keeps allocation before the driver wait.
        let row = self.width as usize * 4;
        let h = self.height as usize;
        for y in 0..h / 2 {
            let lo = y * row;
            let hi = (h - 1 - y) * row;
            let (top, bottom) = buf.split_at_mut(hi);
            top[lo..lo + row].swap_with_slice(&mut bottom[..row]);
        }
        buf
    }

    /// Read the full FBO color target bottom-up into `raw` (`w*h*4` bytes)
    /// using `format` (`glow::RGBA` or `glow::BGRA`).
    ///
    /// G2a (`glGetTexImage`) was measured on this host and regressed
    /// readback (e.g. 320x240 0.96 ms -> 1.87 ms), so readback stays on
    /// `glReadPixels`: `pixels()` flips in place, while the G1
    /// `read_pixels_into` path reuses the scratch buffer and copies rows in
    /// reverse straight into the caller's `dst` (compositor path).
    ///
    /// # Safety
    /// Caller must ensure a current GL context and `raw.len() == w*h*4`.
    unsafe fn read_fbo_raw(&self, raw: &mut [u8], format: u32) {
        self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
        self.gl.read_pixels(
            0,
            0,
            self.width as i32,
            self.height as i32,
            format,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(raw)),
        );
    }

    /// Read the FBO into `dst` using `format` (`glow::RGBA` or `glow::BGRA`)
    /// and copy the bottom-up GL rows into the top-left-origin contract.
    ///
    /// # Safety
    /// Caller must ensure a current GL context and `dst.len() == w*h*4`.
    pub(super) unsafe fn read_pixels_into(&self, dst: &mut [u8], format: u32) {
        let size = (self.width as usize) * (self.height as usize) * 4;
        let mut scratch = self.readback_scratch.borrow_mut();
        if scratch.len() != size {
            scratch.resize(size, 0);
        }
        self.read_fbo_raw(&mut scratch, format);
        let row = (self.width as usize) * 4;
        let h = self.height as usize;
        for y in 0..h {
            let src = (h - 1 - y) * row;
            let d = y * row;
            dst[d..d + row].copy_from_slice(&scratch[src..src + row]);
        }
    }

    /// Reset per-frame CPU-side accumulators (timings, pending geometry).
    pub(super) fn reset_frame_state(&mut self) {
        self.vertices.clear();
        self.text.text_vertices.clear();
        self.rect_us = 0;
        self.border_us = 0;
        self.text_shape_us = 0;
        self.text.swash_us = 0;
        self.text.blit_us = 0;
        self.text.swash_calls = 0;
        self.text.cache_hits = 0;
        self.text.cache_misses = 0;
        self.text.layout_cache_hits = 0;
        self.text.layout_cache_misses = 0;
        self.text.shape_calls = 0;
        self.text.cache_evictions = 0;
        self.text.blit_calls = 0;
        self.text.atlas_drops = 0;
        self.text.glyph_count = 0;
        self.clip_commands = 0;
        self.clip_depth = 0;
        self.clip_rects.clear();
        self.clip_rect_snapshots.clear();
        self.active_damage = None;
        self.damage_bbox = None;
        // F-096: restore the composite-target stack to the main FBO.
        self.layer_targets.clear();
        self.layer_targets.push(self.fbo);
        // #45/GL-10: clear per-surface state and restore the surface-space
        // dimensions/offset changed by an unbalanced PushLayer.
        self.surface_depths.clear();
        self.surface_rects.clear();
        self.text.text_vertices_color.clear();
        let mut restored: Option<(u32, u32, f32, f32)> = None;
        // F-032: an unbalanced stream must not strand the main FBO
        // binding; scratches return to the pool.
        while let Some((scratch, _, _, _, _, _, _, _, _, _, _, _, _, prev)) = self.layer_stack.pop()
        {
            self.layer_pool.push(scratch);
            restored = Some(prev);
        }
        if let Some((w, h, ox, oy)) = restored {
            self.width = w;
            self.height = h;
            self.proj_offset = (ox, oy);
        }
        while let Some((scratch, _, _)) = self.mask_stack.pop() {
            self.layer_pool.push(scratch);
        }
        if let Some((scratch, _)) = self.pending_mask.take() {
            self.layer_pool.push(scratch);
        }
        self.transform_stack.clear();
    }

    /// D5: active matrix, if any.
    pub(super) fn active_transform(&self) -> Option<[f32; 16]> {
        self.transform_stack.last().copied()
    }

    /// D5: column-major 4x4 multiply (`parent * child`).
    pub(super) fn compose_transform(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
        let mut out = [0.0f32; 16];
        for col in 0..4 {
            for row in 0..4 {
                let mut sum = 0.0;
                for k in 0..4 {
                    sum += a[k * 4 + row] * b[col * 4 + k];
                }
                out[col * 4 + row] = sum;
            }
        }
        out
    }

    /// D5: apply a matrix to every point of a path in place.
    /// Clone-transform `path` by the active matrix when one is
    /// pushed (direct command streams); borrowed otherwise. The
    /// scene pipeline emits device-space paths with an empty
    /// stack, so it pays nothing.
    pub(super) fn with_active_transform<'a>(
        path: &'a Path2D,
        active: Option<[f32; 16]>,
    ) -> std::borrow::Cow<'a, Path2D> {
        match active {
            Some(m) => {
                let mut p = path.clone();
                Self::apply_matrix_to_path(&mut p, &m);
                std::borrow::Cow::Owned(p)
            }
            None => std::borrow::Cow::Borrowed(path),
        }
    }

    pub(super) fn apply_matrix_to_path(path: &mut Path2D, m: &[f32; 16]) {
        let p = |x: f32, y: f32| crate::shaders::transform_point(m, x, y);
        for cmd in path.commands.iter_mut() {
            match cmd {
                PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => {
                    let (nx, ny) = p(*x, *y);
                    *x = nx;
                    *y = ny;
                }
                PathCommand::QuadTo(c1x, c1y, x, y) => {
                    let (a, b) = p(*c1x, *c1y);
                    let (c, d) = p(*x, *y);
                    *c1x = a;
                    *c1y = b;
                    *x = c;
                    *y = d;
                }
                PathCommand::ConicTo(c1x, c1y, x, y, _w) => {
                    let (a, b) = p(*c1x, *c1y);
                    let (c, d) = p(*x, *y);
                    *c1x = a;
                    *c1y = b;
                    *x = c;
                    *y = d;
                }
                PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    let (a, b) = p(*c1x, *c1y);
                    let (c, d) = p(*c2x, *c2y);
                    let (e, f) = p(*x, *y);
                    *c1x = a;
                    *c1y = b;
                    *c2x = c;
                    *c2y = d;
                    *x = e;
                    *y = f;
                }
                PathCommand::Close => {}
            }
        }
    }

    /// Bind the offscreen surface and set its viewport.
    ///
    /// # Safety
    /// Caller must ensure a current GL context.
    pub(super) unsafe fn bind_surface(&self) {
        self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
        self.gl
            .viewport(0, 0, self.width as i32, self.height as i32);
    }

    /// Enable the frame-wide Porter-Duff "source over" blend once.
    ///
    /// # Safety
    /// Caller must ensure a current GL context.
    pub(super) unsafe fn enable_blend(&self) {
        self.gl.enable(glow::BLEND);
        self.gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
    }

    // -- Private helpers --

    /// Compile and link an OpenGL shader program.
    ///
    /// Returns `Err` on compile/link failure so the backend can be refused at
    /// init time (G5: no production panic -- startup reports instead).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn compile_program(
        gl: &glow::Context,
        vert: &str,
        frag: &str,
    ) -> Result<glow::Program, String> {
        let vs = match gl.create_shader(glow::VERTEX_SHADER) {
            Ok(s) => s,
            Err(e) => return Err(format!("create vert shader: {e}")),
        };
        gl.shader_source(vs, vert);
        gl.compile_shader(vs);
        if !gl.get_shader_compile_status(vs) {
            let log = gl.get_shader_info_log(vs);
            gl.delete_shader(vs);
            return Err(format!("Vertex shader compile error: {log}"));
        }

        let fs = match gl.create_shader(glow::FRAGMENT_SHADER) {
            Ok(s) => s,
            Err(e) => {
                gl.delete_shader(vs);
                return Err(format!("create frag shader: {e}"));
            }
        };
        gl.shader_source(fs, frag);
        gl.compile_shader(fs);
        if !gl.get_shader_compile_status(fs) {
            let log = gl.get_shader_info_log(fs);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            return Err(format!("Fragment shader compile error: {log}"));
        }

        let program = match gl.create_program() {
            Ok(p) => p,
            Err(e) => {
                gl.delete_shader(vs);
                gl.delete_shader(fs);
                return Err(format!("create program: {e}"));
            }
        };
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            gl.delete_program(program);
            return Err(format!("Program link error: {log}"));
        }

        gl.delete_shader(vs);
        gl.delete_shader(fs);
        Ok(program)
    }

    /// Create and configure the FBO and depth buffer.
    ///
    /// Returns `Err` when the FBO comes back incomplete (G5: init/refit reports
    /// instead of asserting).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn setup_fbo(&mut self) -> Result<(), String> {
        let gl = &self.gl;

        // Create/resize the color attachment texture
        gl.bind_texture(glow::TEXTURE_2D, Some(self.fbo_tex));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA as i32,
            self.width as i32,
            self.height as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::NEAREST as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::NEAREST as i32,
        );

        // Attach to FBO
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(self.fbo_tex),
            0,
        );

        // Stencil attachment: clip paths are drawn into it. Resizing the FBO
        // re-specifies the storage (the old contents are discarded).
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(self.fbo_stencil));
        gl.renderbuffer_storage(
            glow::RENDERBUFFER,
            glow::DEPTH24_STENCIL8,
            self.width as i32,
            self.height as i32,
        );
        gl.framebuffer_renderbuffer(
            glow::FRAMEBUFFER,
            glow::DEPTH_STENCIL_ATTACHMENT,
            glow::RENDERBUFFER,
            Some(self.fbo_stencil),
        );
        gl.bind_renderbuffer(glow::RENDERBUFFER, None);

        let complete = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;

        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        if !complete {
            return Err("FBO incomplete after setup".to_string());
        }
        Ok(())
    }

    /// Flush accumulated vertices to the GPU and draw.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    ///
    /// Consumes the pending vertices (`clear`): the buffer belongs to one draw
    /// batch, so any mid-command flush (glass/shadow/image pipelines switch
    /// FBOs and draw immediately) must leave nothing behind for the
    /// `end_frame` flush to re-paint. Without the clear, glass/shadow panels
    /// drawn during `execute` were silently overwritten at `end_frame` by the
    /// stale fill vertices.
    pub(super) unsafe fn flush(&mut self) {
        self.flush_inner(None, false);
    }

    /// Flush accumulated vertices with an optional texture override.
    ///
    /// `premultiplied` selects the Porter-Duff factors for premultiplied
    /// source pixels (images): `ONE / ONE_MINUS_SRC_ALPHA`. All other
    /// geometry uses straight alpha (`SRC_ALPHA / ONE_MINUS_SRC_ALPHA`).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn flush_inner(
        &mut self,
        texture: Option<glow::Texture>,
        premultiplied: bool,
    ) {
        if self.vertices.is_empty() {
            return;
        }

        let gl = &self.gl;
        let vert_bytes = bytemuck::cast_slice(&self.vertices);

        gl.bind_vertex_array(Some(self.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vert_bytes, glow::DYNAMIC_DRAW);

        gl.use_program(Some(self.program));

        // Set projection uniform
        let proj_loc = gl.get_uniform_location(self.program, "u_proj");
        let proj = ortho_projection_offset(
            self.width as f32,
            self.height as f32,
            self.proj_offset.0,
            self.proj_offset.1,
        );
        if let Some(loc) = proj_loc {
            gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
        }

        // Bind the draw texture (white for solid fills, the image for
        // `flush_inner(Some(tex), true)`).
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(texture.unwrap_or(self.white_tex)));
        let tex_loc = gl.get_uniform_location(self.program, "u_tex");
        if let Some(loc) = tex_loc {
            gl.uniform_1_i32(Some(&loc), 0);
        }

        // NOTE: `u_mode` is intentionally not reset here. The radial-gradient
        // path sets it to 1, pushes its tessellation and *then* calls flush();
        // resetting it inside flush turned every radial fill into a white
        // textured quad. The radial arm restores mode 0 after its flush, so
        // solid/linear draws always start in the default mode.

        // Blending is not guaranteed to still be enabled here: the shadow and
        // glass pipelines toggle it internally (and restore on return), so
        // re-assert the per-draw state rather than trusting begin_frame().
        // Alpha uses Porter-Duff "source over": an opaque backdrop keeps
        // alpha 1.0 through every translucent fill.
        gl.enable(glow::BLEND);
        if let Some((srgb, drgb, sa, da)) = self.blend_override.take() {
            gl.blend_func_separate(srgb, drgb, sa, da);
        } else if premultiplied {
            gl.blend_func_separate(
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
        } else {
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
        }

        // Blending is enabled globally in begin_frame(); just draw
        let vert_count = (self.vertices.len() / 8) as i32;
        gl.draw_arrays(glow::TRIANGLES, 0, vert_count);

        self.vertices.clear();
        gl.bind_vertex_array(None);
    }
}
