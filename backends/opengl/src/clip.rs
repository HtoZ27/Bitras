//! Clip machinery and layer/surface compositing helpers
//! for `OpenGLBackend` (split from `lib.rs`, WP-19 pure move).

use super::*;

impl OpenGLBackend {
    /// F-158 stage-2c: flatten a clip path into winding fans (8 floats
    /// per vertex, same layout as color verts). Pure CPU -- safe to cache
    /// by exact path commands.
    ///
    /// Each contour becomes a fan around its first vertex. The signed sum
    /// of those triangles is the contour's winding number (the interior
    /// radial edges cancel pairwise), so both fill rules can read it:
    /// non-zero accumulates it, even-odd only needs its parity.
    fn tessellate_clip(path: &Path2D) -> ClipFan {
        let mut front: Vec<f32> = Vec::new();
        let mut back: Vec<f32> = Vec::new();
        for contour in Self::flatten_contours(path) {
            let (ox, oy) = contour[0];
            for i in 1..contour.len() - 1 {
                let (ax, ay) = contour[i];
                let (bx, by) = contour[i + 1];
                let cross = (ax - ox) * (by - oy) - (ay - oy) * (bx - ox);
                let dst = if cross > 0.0 {
                    &mut front
                } else if cross < 0.0 {
                    &mut back
                } else {
                    continue;
                };
                push_vert(dst, ox, oy, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0);
                push_vert(dst, ax, ay, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0);
                push_vert(dst, bx, by, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0);
            }
        }
        let split = front.len();
        front.extend_from_slice(&back);
        ClipFan {
            verts: front,
            split,
        }
    }

    /// Exact-match cache probe (LRU touch on hit).
    fn cached_clip_fan(&mut self, path: &Path2D) -> Option<ClipFan> {
        let pos = self
            .clip_tess_cache
            .iter()
            .position(|(cmds, _)| cmds.as_slice() == path.commands.as_slice())?;
        let entry = self.clip_tess_cache.remove(pos);
        let fan = ClipFan {
            verts: entry.1.verts.clone(),
            split: entry.1.split,
        };
        self.clip_tess_cache.push(entry);
        Some(fan)
    }

    /// Insert a winding fan under exact budgets (32 entries / 4 MiB).
    fn store_clip_fan(&mut self, path: &Path2D, fan: &ClipFan) {
        const MAX_ENTRIES: usize = 32;
        const MAX_BYTES: usize = 4 << 20;
        if fan.verts.len() * 4 > MAX_BYTES {
            return;
        }
        self.clip_tess_cache.push((
            path.commands.clone(),
            ClipFan {
                verts: fan.verts.clone(),
                split: fan.split,
            },
        ));
        let mut total: usize = self
            .clip_tess_cache
            .iter()
            .map(|e| e.1.verts.len() * 4)
            .sum();
        while self.clip_tess_cache.len() > MAX_ENTRIES || total > MAX_BYTES {
            let e = self.clip_tess_cache.remove(0);
            total -= e.1.verts.len() * 4;
        }
    }

    /// Set a stencil-based clip path.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    unsafe fn set_clip_path(&mut self, path: &Path2D, rule: ClipRule) {
        self.set_clip_path_op(path, rule, bitras_core::scene::ClipCombine::Intersect);
    }

    /// F-065: clip combine. Difference inverts the rule first
    /// (subtracting = intersecting with the complement).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    /// Device-space corners of a `DrawSvg` destination rect:
    /// rotated about the rect center (only when this backend
    /// actually applies geometric rotation, i.e. under
    /// `svg-color-rotation`), then mapped through the active
    /// transform. `None` for degenerate rects.
    fn svg_destination_corners(
        rect: &Rect,
        rotation: f32,
        active: Option<[f32; 16]>,
    ) -> Option<[(f32, f32); 4]> {
        if !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.width.is_finite()
            || !rect.height.is_finite()
            || rect.width < 0.0
            || rect.height < 0.0
        {
            return None;
        }
        let effective_rotation = if cfg!(feature = "svg-color-rotation") && rotation.is_finite() {
            rotation
        } else {
            0.0
        };
        let (sin, cos) = if effective_rotation != 0.0 {
            effective_rotation.sin_cos()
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
        let mut out = [(0.0f32, 0.0f32); 4];
        for (i, &(x, y)) in corners.iter().enumerate() {
            let (dx, dy) = (x - cx, y - cy);
            let (rx, ry) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
            let (px, py) = match &active {
                Some(m) => {
                    let w = m[3] * rx + m[7] * ry + m[15];
                    let w = if w.abs() < 1e-6 { 1.0 } else { w };
                    (
                        (m[0] * rx + m[4] * ry + m[12]) / w,
                        (m[1] * rx + m[5] * ry + m[13]) / w,
                    )
                }
                None => (rx, ry),
            };
            if !px.is_finite() || !py.is_finite() {
                return None;
            }
            out[i] = (px, py);
        }
        Some(out)
    }

    /// Device-space scissor bbox `(x, y, w, h)` of the destination
    /// rect corners (see [`Self::svg_destination_corners`]).
    pub(super) fn svg_scissor_bbox(
        rect: &Rect,
        rotation: f32,
        active: Option<[f32; 16]>,
    ) -> Option<(i32, i32, i32, i32)> {
        let corners = Self::svg_destination_corners(rect, rotation, active)?;
        let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
        let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for &(px, py) in &corners {
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
        }
        let x0 = min_x.floor() as i32;
        let y0 = min_y.floor() as i32;
        let x1 = max_x.ceil() as i32;
        let y1 = max_y.ceil() as i32;
        Some((x0, y0, (x1 - x0).max(0), (y1 - y0).max(0)))
    }

    /// Device-space destination-rect polygon path for the exact
    /// stencil root clip.
    pub(super) fn svg_destination_path(
        rect: &Rect,
        rotation: f32,
        active: Option<[f32; 16]>,
    ) -> Option<Path2D> {
        let corners = Self::svg_destination_corners(rect, rotation, active)?;
        let mut path = Path2D::new();
        for (i, &(x, y)) in corners.iter().enumerate() {
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        path.close();
        Some(path)
    }

    /// # Safety
    /// Caller must ensure a valid GL context is current (all call
    /// sites are inside `unsafe` blocks asserting exactly that).
    pub(super) unsafe fn set_clip_path_op(
        &mut self,
        path: &Path2D,
        rule: ClipRule,
        op: bitras_core::scene::ClipCombine,
    ) {
        if op == bitras_core::scene::ClipCombine::Difference {
            self.set_clip_path(path, rule.inverse());
            return;
        }
        // Flush pending geometry first
        self.flush();

        // Stage-1 hybrid clip: forward axis-aligned rect clips go
        // through the hardware scissor (CPU intersection, no
        // stencil bits and no depth consumed); path clips keep
        // the stencil stack below.
        if !rule.is_inverse() {
            if let Some(rect) = Self::axis_aligned_rect(path) {
                self.clip_rects.push(rect);
                self.apply_scissor();
                return;
            }
        }

        // Stage-2c: one stencil bit is the clip bit (0x80) and the other
        // seven hold winding. Each push accumulates winding only where the
        // current clip bit is set (so nesting intersects for free), then a
        // cover quad clears the clip bit where the path did not cover and a
        // second clears the winding. Depth is therefore unbounded; no FBO
        // mask or extra stencil bit per level is needed.
        //
        // Stage-2b tessellation cache lookup must precede the
        // `&self.gl` borrow below (it needs `&mut self`).
        let even_odd = rule.base() == ClipRule::EvenOdd;
        let fan = match self.cached_clip_fan(path) {
            Some(f) => f,
            None => {
                let f = Self::tessellate_clip(path);
                self.store_clip_fan(path, &f);
                f
            }
        };

        let gl = &self.gl;
        gl.enable(glow::STENCIL_TEST);
        if self.clip_depth == 0 {
            // A fresh group starts fully visible: stencil = 0x80 everywhere
            // (clip bit set, winding 0). Clear is scissor-limited, which is
            // safe because nothing is painted outside the active scissor.
            gl.stencil_mask(0xFF);
            gl.clear_stencil(CLIP_BIT as i32);
            gl.clear(glow::STENCIL_BUFFER_BIT);
            gl.clear_stencil(0);
        }
        gl.color_mask(false, false, false, false);
        // Winding only inside the current clip; the clip bit is protected.
        gl.stencil_mask(WINDING_MASK);
        gl.stencil_func(glow::EQUAL, CLIP_BIT as i32, CLIP_BIT);

        if !fan.verts.is_empty() {
            let vert_bytes = bytemuck::cast_slice(&fan.verts);
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vert_bytes, glow::DYNAMIC_DRAW);
            gl.use_program(Some(self.program));
            let proj = ortho_projection_offset(
                self.width as f32,
                self.height as f32,
                self.proj_offset.0,
                self.proj_offset.1,
            );
            if let Some(loc) = gl.get_uniform_location(self.program, "u_proj") {
                gl.uniform_matrix_4_f32_slice(Some(&loc), false, &proj);
            }
            if let Some(loc) = gl.get_uniform_location(self.program, "u_mode") {
                gl.uniform_1_i32(Some(&loc), 0);
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.white_tex));
            if let Some(loc) = gl.get_uniform_location(self.program, "u_tex") {
                gl.uniform_1_i32(Some(&loc), 0);
            }
            if even_odd {
                // Parity of windings: each fan triangle toggles the low
                // bit, which equals the even-odd crossing parity exactly.
                gl.stencil_mask(0x01);
                gl.stencil_op(glow::KEEP, glow::KEEP, glow::INVERT);
                gl.draw_arrays(glow::TRIANGLES, 0, (fan.verts.len() / 8) as i32);
            } else {
                // Signed winding: +1 per front-facing fan triangle and -1
                // per back-facing one, wrapping inside seven bits.
                let split = (fan.split / 8) as i32;
                let total = (fan.verts.len() / 8) as i32;
                gl.stencil_op(glow::KEEP, glow::KEEP, glow::INCR_WRAP);
                if split > 0 {
                    gl.draw_arrays(glow::TRIANGLES, 0, split);
                }
                if total > split {
                    gl.stencil_op(glow::KEEP, glow::KEEP, glow::DECR_WRAP);
                    gl.draw_arrays(glow::TRIANGLES, split, total - split);
                }
            }
        }

        // Resolve: keep the clip bit only where winding says "inside"
        // (outside for inverse); clear it everywhere else in the surface.
        // Pixels outside the previous clip already have the bit clear, so
        // they stay hidden regardless of stale winding.
        gl.stencil_mask(CLIP_BIT);
        gl.stencil_op(glow::KEEP, glow::KEEP, glow::ZERO);
        let resolve_mask = if even_odd { CLIP_BIT | 0x01 } else { 0xFF };
        gl.stencil_func(
            if rule.is_inverse() {
                glow::NOTEQUAL
            } else {
                glow::EQUAL
            },
            CLIP_BIT as i32,
            resolve_mask,
        );
        Self::push_cover_quad(
            &mut self.vertices,
            0.0,
            0.0,
            self.width as f32,
            self.height as f32,
            (1.0, 1.0, 1.0, 1.0),
        );
        self.flush();
        let gl = &self.gl;

        // Cleanup: winding only ever landed inside the path bbox.
        if let Some(bb) = path.bounding_box() {
            let x0 = (bb.x.floor() - 1.0).max(0.0);
            let y0 = (bb.y.floor() - 1.0).max(0.0);
            let x1 = (bb.x + bb.width + 1.0).min(self.width as f32);
            let y1 = (bb.y + bb.height + 1.0).min(self.height as f32);
            if x1 > x0 && y1 > y0 {
                gl.stencil_mask(WINDING_MASK);
                gl.stencil_func(glow::ALWAYS, 0, 0);
                gl.stencil_op(glow::ZERO, glow::ZERO, glow::ZERO);
                Self::push_cover_quad(&mut self.vertices, x0, y0, x1, y1, (1.0, 1.0, 1.0, 1.0));
                self.flush();
            }
        }
        let gl = &self.gl;

        // Only pass where the clip bit is set; no further stencil writes
        // during normal rendering.
        gl.color_mask(true, true, true, true);
        gl.stencil_func(glow::EQUAL, CLIP_BIT as i32, CLIP_BIT);
        gl.stencil_mask(0x00);
        self.clip_depth = self.clip_depth.saturating_add(1);
    }

    /// Reset the stencil clip path (disable stencil test).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn reset_clip_path(&mut self) {
        self.flush();
        self.gl.disable(glow::STENCIL_TEST);
        self.gl.stencil_mask(0xFF);
        self.clip_depth = 0;
        self.clip_rects.clear();
        self.apply_scissor();
    }

    /// If `path` is a single axis-aligned rectangle ring (4 corners,
    /// edges axis-aligned, proper perimeter order), return it as a
    /// device-px scissor rect (top-left origin, floored/ceiled).
    pub(super) fn axis_aligned_rect(path: &Path2D) -> Option<(i32, i32, i32, i32)> {
        let mut pts: Vec<(f32, f32)> = Vec::new();
        for cmd in &path.commands {
            match *cmd {
                PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => {
                    if pts
                        .last()
                        .is_some_and(|&(px, py)| (px - x).abs() < 1e-6 && (py - y).abs() < 1e-6)
                    {
                        continue;
                    }
                    pts.push((x, y));
                }
                PathCommand::Close => {}
                _ => return None,
            }
        }
        if pts.len() >= 2
            && (pts[0].0 - pts[pts.len() - 1].0).abs() < 1e-6
            && (pts[0].1 - pts[pts.len() - 1].1).abs() < 1e-6
        {
            pts.pop();
        }
        if pts.len() != 4 {
            return None;
        }
        for i in 0..4 {
            let a = pts[i];
            let b = pts[(i + 1) % 4];
            if (a.0 - b.0).abs() >= 1e-6 && (a.1 - b.1).abs() >= 1e-6 {
                return None; // diagonal edge: not an axis-aligned rect ring
            }
        }
        let minx = pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let maxx = pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let miny = pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let maxy = pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        if !(minx.is_finite() && maxx.is_finite() && miny.is_finite() && maxy.is_finite()) {
            return None;
        }
        let x0 = minx.floor();
        let y0 = miny.floor();
        Some((
            x0 as i32,
            y0 as i32,
            (maxx.ceil() - x0).max(0.0) as i32,
            (maxy.ceil() - y0).max(0.0) as i32,
        ))
    }

    /// Apply the effective GL scissor: active damage  cap  all rect
    /// clips. No damage and no rect clips disables the test.
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn apply_scissor(&self) {
        let gl = &self.gl;
        let h = self.height as i32;
        // D-31: clip/damage rects are in surface coordinates; subtract
        // the current target's origin and flip Y against the target
        // height, not the surface height.
        let ox = self.proj_offset.0 as i32;
        let oy = self.proj_offset.1 as i32;
        // D-2: keep negative origins -- GL clips scissor boxes to the
        // framebuffer. Clamping an origin to 0 without shrinking the extent
        // grew the box and leaked paint past clip/damage edges (a rect at
        // x=-50,w=150 on a 100px surface painted up to 150).
        let mut eff: Option<(i32, i32, i32, i32)> = self.active_damage.map(|bb| {
            (
                bb.x as i32 - ox,
                h - (((bb.y + bb.height) as i32) - oy),
                bb.width.max(0.0) as i32,
                bb.height.max(0.0) as i32,
            )
        });
        for &(x, y, w, rh) in &self.clip_rects {
            let gx = x - ox;
            let gy = h - ((y + rh) - oy);
            eff = Some(match eff {
                None => (gx, gy, w, rh),
                Some((ex, ey, ew, eh)) => {
                    let x0 = ex.max(gx);
                    let y0 = ey.max(gy);
                    let x1 = (ex + ew).min(gx + w);
                    let y1 = (ey + eh).min(gy + rh);
                    (x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
                }
            });
        }
        match eff {
            None => gl.disable(glow::SCISSOR_TEST),
            Some((x, y, w, rh)) => {
                gl.enable(glow::SCISSOR_TEST);
                gl.scissor(x, y, w.max(0), rh.max(0));
            }
        }
    }

    /// Take the rect-clip stack for a scratch save site and
    /// re-apply the (now damage-only) scissor for the scratch.
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn take_clip_rects(&mut self) -> Vec<(i32, i32, i32, i32)> {
        let rects = std::mem::take(&mut self.clip_rects);
        // Full-surface scratches share the main height, so the
        // damage-only recompute is exact there. The SVG raster
        // scratch (smaller) restores without recomputing (see
        // render_svg_to_scratch) to preserve legacy damage
        // scissor values inside it.
        self.apply_scissor();
        rects
    }

    /// Restore the post-SetClipPath stencil state for a clip depth
    /// (F-032 layer composite): depth 0 disables the stencil test.
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn apply_clip_state(&self, depth: u8) {
        let gl = &self.gl;
        if depth == 0 {
            gl.disable(glow::STENCIL_TEST);
            gl.stencil_mask(0xFF);
        } else {
            gl.enable(glow::STENCIL_TEST);
            gl.stencil_func(glow::EQUAL, CLIP_BIT as i32, CLIP_BIT);
            gl.stencil_mask(0x00);
        }
    }

    /// Create one scratch FBO+texture+stencil at surface size (F-032).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    pub(super) unsafe fn make_scratch_fbo(&self) -> Option<LayerScratch> {
        self.make_sized_fbo(self.width.max(1), self.height.max(1))
    }

    /// D-31: take a pooled scratch of exactly `w`x`h`, or allocate one.
    pub(super) unsafe fn take_scratch(&mut self, w: u32, h: u32) -> Option<LayerScratch> {
        if let Some(pos) = self.layer_pool.iter().rposition(|s| s.w == w && s.h == h) {
            return Some(self.layer_pool.swap_remove(pos));
        }
        self.make_sized_fbo(w, h)
    }

    pub(super) unsafe fn make_sized_fbo(&self, w: u32, h: u32) -> Option<LayerScratch> {
        if w == 0 || h == 0 || w > self.max_surface_dim || h > self.max_surface_dim {
            return None;
        }
        let gl = &self.gl;
        let tex = gl.create_texture().ok()?;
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
        // Blur/filter passes sample these scratches at fractional texel
        // offsets; linear filtering keeps the taps symmetric across drivers
        // (nearest snaps half-texel taps differently, e.g. llvmpipe vs
        // NVIDIA). The 1:1 copy/composite quads sample texel centres, so
        // linear still returns the exact texel there.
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
        let stencil = match gl.create_renderbuffer() {
            Ok(s) => s,
            Err(_) => {
                gl.bind_texture(glow::TEXTURE_2D, None);
                gl.delete_texture(tex);
                return None;
            }
        };
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(stencil));
        gl.renderbuffer_storage(
            glow::RENDERBUFFER,
            glow::DEPTH24_STENCIL8,
            w as i32,
            h as i32,
        );
        let fbo = match gl.create_framebuffer() {
            Ok(f) => f,
            Err(_) => {
                gl.bind_renderbuffer(glow::RENDERBUFFER, None);
                gl.bind_texture(glow::TEXTURE_2D, None);
                gl.delete_renderbuffer(stencil);
                gl.delete_texture(tex);
                return None;
            }
        };
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(tex),
            0,
        );
        gl.framebuffer_renderbuffer(
            glow::FRAMEBUFFER,
            glow::DEPTH_STENCIL_ATTACHMENT,
            glow::RENDERBUFFER,
            Some(stencil),
        );
        let complete = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.bind_renderbuffer(glow::RENDERBUFFER, None);
        if !complete {
            // GL-6: release the three objects instead of leaking them when
            // the driver rejects the FBO.
            gl.delete_framebuffer(fbo);
            gl.delete_renderbuffer(stencil);
            gl.delete_texture(tex);
            return None;
        }
        Some(LayerScratch {
            gl: Rc::clone(&self.gl),
            fbo,
            tex,
            stencil,
            w,
            h,
            ox: self.proj_offset.0,
            oy: self.proj_offset.1,
        })
    }

    /// F-032: route subsequent draws into a cleared scratch FBO; the
    /// main FBO's stencil clip state is saved/restored around the layer.
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn push_layer(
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
        self.flush();
        self.flush_text();
        // D-31: content-sized layers only for the plain composite shape.
        // Filters, mask styles and blend modes routed through the
        // full-surface scratch compositors (sep/arith) need the element
        // to span the parent target, so those stay full-size.
        // F-274: filters and mask styles are sized-candidate
        // eligible (filter scratches size to the layer extent and
        // filter math anchors in surface coords via u_origin);
        // separable/arithmetic blends and surface displacement
        // maps still fall back to the enclosing extent.
        let max_dim = self.max_surface_dim;
        let sized = rect.filter(|r| {
            r.x.is_finite()
                && r.y.is_finite()
                && r.width.is_finite()
                && r.height.is_finite()
                && r.width > 0.0
                && r.height > 0.0
                && r.width.ceil() <= max_dim as f32
                && r.height.ceil() <= max_dim as f32
                && sep_mode_index(blend).is_none()
                && !matches!(blend, bitras_core::scene::BlendMode::Arithmetic { .. })
                && !matches!(
                    displacement.as_ref().and_then(|d| d.map),
                    Some(bitras_core::scene::DisplacementMap::Surface(_))
                )
                && self.active_damage.is_none()
                && self.clip_rects.is_empty()
                && self.clip_depth == 0
        });
        let (lw, lh, ox, oy) = match sized {
            Some(r) => (
                (r.width.ceil().max(1.0)) as u32,
                (r.height.ceil().max(1.0)) as u32,
                r.x.round(),
                r.y.round(),
            ),
            None => (
                self.width,
                self.height,
                self.proj_offset.0,
                self.proj_offset.1,
            ),
        };
        // C-2: never feed unvalidated / oversized dims into scratch lookup or
        // allocation (hostile layer rects arrive unfiltered via PushLayer).
        if lw == 0 || lh == 0 || lw > max_dim || lh > max_dim {
            return;
        }
        let scratch = match self.take_scratch(lw, lh) {
            Some(s) => s,
            None => return,
        };
        let gl = &self.gl;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scratch.fbo));
        gl.viewport(0, 0, lw as i32, lh as i32);
        gl.stencil_mask(0xFF);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        let saved_depth = self.clip_depth;
        let taken_rects = self.take_clip_rects();
        self.clip_rect_snapshots.push(taken_rects);
        self.clip_depth = 0;
        self.apply_clip_state(0);
        let prev = (
            self.width,
            self.height,
            self.proj_offset.0,
            self.proj_offset.1,
        );
        self.layer_targets.push(scratch.fbo);
        self.layer_stack.push((
            scratch,
            saved_depth,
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
            (lw, lh, ox, oy),
            prev,
        ));
        self.width = lw;
        self.height = lh;
        self.proj_offset = (ox, oy);
    }

    /// One neighborhood filter pass (morphology XOR convolve) from
    /// `elem_tex` into the scratch not currently holding it (F-054/
    /// F-055). Skips silently if no destination scratch exists.
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn apply_layer_filter(
        &mut self,
        scratch: &LayerScratch,
        partner: &mut Option<LayerScratch>,
        elem_tex: &mut glow::Texture,
        morph: Option<bitras_core::scene::Morphology>,
        conv: Option<bitras_core::scene::Convolve>,
        turb: Option<bitras_core::scene::Turbulence>,
        disp: Option<bitras_core::scene::Displacement>,
        light: Option<bitras_core::scene::Lighting>,
    ) {
        let need_dst = *elem_tex == scratch.tex;
        let filter_size = (self.width.max(1), self.height.max(1));
        let mut filter_dst: Option<LayerScratch> = if need_dst {
            partner
                .take()
                .or_else(|| self.take_scratch(filter_size.0, filter_size.1))
                .or_else(|| self.make_sized_fbo(filter_size.0, filter_size.1))
        } else {
            None
        };
        if need_dst && filter_dst.is_none() {
            return;
        }
        let gl = &self.gl;
        gl.disable(glow::BLEND);
        gl.disable(glow::STENCIL_TEST);
        let dst_fbo = filter_dst.as_ref().map(|p| p.fbo).unwrap_or(scratch.fbo);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(dst_fbo));
        gl.viewport(0, 0, self.width as i32, self.height as i32);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        self.draw_filter_pass(
            gl,
            Some(*elem_tex),
            morph,
            conv,
            turb,
            disp,
            light,
            self.vao,
            self.vbo,
        );
        *elem_tex = if need_dst {
            filter_dst
                .as_ref()
                .expect("arithmetic filter destination set when need_dst")
                .tex
        } else {
            scratch.tex
        };
        if let Some(p) = filter_dst.take() {
            *partner = Some(p);
        }
    }

    /// F-078: arithmetic composite -- copy the parent target into a
    /// partner scratch (dst), then run the arithmetic shader over
    /// the layer texture (scaled by the optional mask) into the
    /// parent target. Returns false when no scratch is available
    /// (caller falls back to generic).
    ///
    /// # Safety
    /// Caller must ensure a valid GL context is current.
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn arith_composite(
        &mut self,
        elem_tex: glow::Texture,
        partner: &mut Option<LayerScratch>,
        saved_depth: u8,
        saved_rects: &[(i32, i32, i32, i32)],
        k1: f32,
        k2: f32,
        k3: f32,
        k4: f32,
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
        // Copy the parent target -> dst scratch (kawase offset 0 = identity).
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
        // Arithmetic pass into the parent target under the saved clip.
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target_fbo));
        gl.viewport(0, 0, w as i32, h as i32);
        self.clip_depth = saved_depth;
        self.apply_clip_state(saved_depth);
        self.clip_rects = saved_rects.to_vec();
        self.apply_scissor();
        gl.disable(glow::BLEND);
        gl.use_program(Some(self.arith_program));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(elem_tex));
        if let Some(loc) = gl.get_uniform_location(self.arith_program, "u_src") {
            gl.uniform_1_i32(Some(&loc), 0);
        }
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, Some(dst.tex));
        if let Some(loc) = gl.get_uniform_location(self.arith_program, "u_dst") {
            gl.uniform_1_i32(Some(&loc), 1);
        }
        // F-134/D-35: mask surface on TEXTURE2 (white dummy when
        // unmasked; the shader branches on u_use_mask).
        gl.active_texture(glow::TEXTURE2);
        gl.bind_texture(
            glow::TEXTURE_2D,
            Some(mask.map(|(tex, _)| tex).unwrap_or(self.white_tex)),
        );
        if let Some(loc) = gl.get_uniform_location(self.arith_program, "u_mask") {
            gl.uniform_1_i32(Some(&loc), 2);
        }
        if let Some(loc) = gl.get_uniform_location(self.arith_program, "u_use_mask") {
            let use_mask = match mask {
                Some((_, true)) => 2.0,
                Some((_, false)) => 1.0,
                None => 0.0,
            };
            gl.uniform_1_f32(Some(&loc), use_mask);
        }
        gl.active_texture(glow::TEXTURE0);
        if let Some(loc) = gl.get_uniform_location(self.arith_program, "u_k") {
            gl.uniform_4_f32(Some(&loc), k1, k2, k3, k4);
        }
        if let Some(loc) = gl.get_uniform_location(self.arith_program, "u_opacity") {
            gl.uniform_1_f32(Some(&loc), opacity);
        }
        if let Some(loc) = gl.get_uniform_location(self.arith_program, "u_off") {
            // src sample position for dst pixel: x-off_x, y-off_y
            // (y flips with GL's bottom-up UV).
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
}
