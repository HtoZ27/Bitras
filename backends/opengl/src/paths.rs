//! Path flattening, fill/stroke tessellation and raster
//! for `OpenGLBackend` (split from `lib.rs`, WP-19 pure move).

use super::*;

impl OpenGLBackend {
    /// Convert a [`Path2D`] to a flat list of 2D points (flattening curves).
    pub(super) fn flatten_path(path: &Path2D) -> Vec<(f32, f32)> {
        let mut points = Vec::new();
        let mut cur_x = 0.0f32;
        let mut cur_y = 0.0f32;
        for cmd in &path.commands {
            match *cmd {
                PathCommand::MoveTo(x, y) => {
                    cur_x = x;
                    cur_y = y;
                    points.push((x, y));
                }
                PathCommand::LineTo(x, y) => {
                    cur_x = x;
                    cur_y = y;
                    points.push((x, y));
                }
                PathCommand::QuadTo(cx, cy, x, y) => {
                    // Adaptive flattening mirroring core (F-150):
                    // step count scales with curve size at 0.25px.
                    let steps = bitras_core::tessellate::adaptive_quad_steps(
                        (cur_x, cur_y),
                        (cx, cy),
                        (x, y),
                        bitras_core::tessellate::FLATTEN_TOLERANCE,
                    );
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        let it = 1.0 - t;
                        let px = it * it * cur_x + 2.0 * it * t * cx + t * t * x;
                        let py = it * it * cur_y + 2.0 * it * t * cy + t * t * y;
                        points.push((px, py));
                    }
                    cur_x = x;
                    cur_y = y;
                }
                PathCommand::ConicTo(cx, cy, x, y, w) => {
                    // Flatten conic by exact rational evaluation (F-048),
                    // adaptive weight-aware count (D-06) mirroring core.
                    let steps = bitras_core::tessellate::adaptive_conic_steps(
                        (cur_x, cur_y),
                        (cx, cy),
                        (x, y),
                        w,
                        bitras_core::tessellate::FLATTEN_TOLERANCE,
                    );
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        points.push(bitras_core::geometry::conic_point(
                            (cur_x, cur_y),
                            (cx, cy),
                            (x, y),
                            w,
                            t,
                        ));
                    }
                    cur_x = x;
                    cur_y = y;
                }
                PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    // Adaptive flattening mirroring core (F-150).
                    let steps = bitras_core::tessellate::adaptive_cubic_steps(
                        (cur_x, cur_y),
                        (c1x, c1y),
                        (c2x, c2y),
                        (x, y),
                        bitras_core::tessellate::FLATTEN_TOLERANCE,
                    );
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        let it = 1.0 - t;
                        let px = it * it * it * cur_x
                            + 3.0 * it * it * t * c1x
                            + 3.0 * it * t * t * c2x
                            + t * t * t * x;
                        let py = it * it * it * cur_y
                            + 3.0 * it * it * t * c1y
                            + 3.0 * it * t * t * c2y
                            + t * t * t * y;
                        points.push((px, py));
                    }
                    cur_x = x;
                    cur_y = y;
                }
                PathCommand::Close => {
                    if let Some(&(sx, sy)) = points.first() {
                        if (cur_x - sx).abs() > 1e-6 || (cur_y - sy).abs() > 1e-6 {
                            points.push((sx, sy));
                        }
                    }
                }
            }
        }
        points
    }

    /// Flatten a path into closed contours. Unlike [`Self::flatten_path`],
    /// subpaths stay separate so a fill can treat inner rings as holes instead
    /// of joining them with phantom edges.
    pub(super) fn flatten_contours(path: &Path2D) -> Vec<Vec<(f32, f32)>> {
        fn flush(current: &mut Vec<(f32, f32)>, contours: &mut Vec<Vec<(f32, f32)>>) {
            if current.len() >= 3 {
                contours.push(std::mem::take(current));
            } else {
                current.clear();
            }
        }

        let mut contours: Vec<Vec<(f32, f32)>> = Vec::new();
        let mut current: Vec<(f32, f32)> = Vec::new();
        let mut cur_x = 0.0f32;
        let mut cur_y = 0.0f32;
        let mut start_x = 0.0f32;
        let mut start_y = 0.0f32;

        for cmd in &path.commands {
            match *cmd {
                PathCommand::MoveTo(x, y) => {
                    flush(&mut current, &mut contours);
                    current.push((x, y));
                    start_x = x;
                    start_y = y;
                    cur_x = x;
                    cur_y = y;
                }
                PathCommand::LineTo(x, y) => {
                    if current.is_empty() {
                        current.push((start_x, start_y));
                    }
                    current.push((x, y));
                    cur_x = x;
                    cur_y = y;
                }
                PathCommand::QuadTo(cx, cy, x, y) => {
                    if current.is_empty() {
                        current.push((start_x, start_y));
                    }
                    // D-06 remainder: adaptive mirroring core/flatten_path
                    // instead of the fixed 8 (the contour fill path).
                    let steps = bitras_core::tessellate::adaptive_quad_steps(
                        (cur_x, cur_y),
                        (cx, cy),
                        (x, y),
                        bitras_core::tessellate::FLATTEN_TOLERANCE,
                    );
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        let it = 1.0 - t;
                        let px = it * it * cur_x + 2.0 * it * t * cx + t * t * x;
                        let py = it * it * cur_y + 2.0 * it * t * cy + t * t * y;
                        current.push((px, py));
                    }
                    cur_x = x;
                    cur_y = y;
                }
                PathCommand::ConicTo(cx, cy, x, y, w) => {
                    if current.is_empty() {
                        current.push((start_x, start_y));
                    }
                    let steps = bitras_core::tessellate::adaptive_conic_steps(
                        (cur_x, cur_y),
                        (cx, cy),
                        (x, y),
                        w,
                        bitras_core::tessellate::FLATTEN_TOLERANCE,
                    );
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        current.push(bitras_core::geometry::conic_point(
                            (cur_x, cur_y),
                            (cx, cy),
                            (x, y),
                            w,
                            t,
                        ));
                    }
                    cur_x = x;
                    cur_y = y;
                }
                PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    if current.is_empty() {
                        current.push((start_x, start_y));
                    }
                    let steps = bitras_core::tessellate::adaptive_cubic_steps(
                        (cur_x, cur_y),
                        (c1x, c1y),
                        (c2x, c2y),
                        (x, y),
                        bitras_core::tessellate::FLATTEN_TOLERANCE,
                    );
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        let it = 1.0 - t;
                        let px = it * it * it * cur_x
                            + 3.0 * it * it * t * c1x
                            + 3.0 * it * t * t * c2x
                            + t * t * t * x;
                        let py = it * it * it * cur_y
                            + 3.0 * it * it * t * c1y
                            + 3.0 * it * t * t * c2y
                            + t * t * t * y;
                        current.push((px, py));
                    }
                    cur_x = x;
                    cur_y = y;
                }
                PathCommand::Close => {
                    flush(&mut current, &mut contours);
                    cur_x = start_x;
                    cur_y = start_y;
                }
            }
        }
        flush(&mut current, &mut contours);
        contours
    }

    /// Render a filled path, honoring the fill rule.
    ///
    /// Stage-2c: the seven winding bits (0..6) are shared by clips and fills,
    /// while bit 7 is the clip bit. A fill accumulates winding only where the
    /// current clip allows drawing, paints a cover quad where the rule says
    /// "inside", then clears the winding bits over its bbox. Even-odd XORs the
    /// low bit per fan triangle, non-zero accumulates signed winding, so holes
    /// and self-intersections are exact and no earcut fallback is needed at any
    /// clip depth.
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn render_fill_path(&mut self, path: &Path2D, color: &Color, rule: ClipRule) {
        let contours = Self::flatten_contours(path);
        if contours.is_empty() {
            return;
        }

        // Pending geometry must land before the stencil passes reorder draws.
        self.flush();

        let (min_x, min_y, max_x, max_y) = contours.iter().flat_map(|c| c.iter()).fold(
            (
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            ),
            |(x0, y0, x1, y1), &(x, y)| (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
        );
        let x0 = (min_x - 1.0).max(0.0);
        let y0 = (min_y - 1.0).max(0.0);
        let x1 = (max_x + 1.0).min(self.width as f32);
        let y1 = (max_y + 1.0).min(self.height as f32);
        // F-063: inverse rules paint the complement -- the cover
        // quad must span the whole surface, not just the path bbox.
        let (x0, y0, x1, y1) = if rule.is_inverse() {
            (0.0, 0.0, self.width as f32, self.height as f32)
        } else {
            (x0, y0, x1, y1)
        };
        if x1 <= x0 || y1 <= y0 {
            return;
        }

        let had_clip = self.clip_depth > 0;
        let inverse = rule.is_inverse();
        let even_odd = matches!(rule.base(), ClipRule::EvenOdd);
        let (r, g, b, a) = (color.r, color.g, color.b, color.a);

        self.gl.enable(glow::STENCIL_TEST);
        self.gl.color_mask(false, false, false, false);
        // Winding accumulates only inside the current clip. Without a clip,
        // every pixel is fair game (the winding field is clean between
        // operations).
        if had_clip {
            self.gl.stencil_func(glow::EQUAL, CLIP_BIT as i32, CLIP_BIT);
            self.gl
                .stencil_mask(if even_odd { 0x01 } else { WINDING_MASK });
        } else {
            self.gl.stencil_func(glow::ALWAYS, 0, 0xFF);
            self.gl
                .stencil_mask(if even_odd { 0x01 } else { WINDING_MASK });
        }
        match rule.base() {
            ClipRule::EvenOdd => {
                // Parity of fan coverage is exactly the even-odd rule, so a
                // single low-bit inversion per triangle is enough.
                self.gl.stencil_op(glow::KEEP, glow::KEEP, glow::INVERT);
                self.gl.stencil_mask(0x01);
                for contour in &contours {
                    let (ox, oy) = contour[0];
                    for i in 1..contour.len() - 1 {
                        let (ax, ay) = contour[i];
                        let (bx, by) = contour[i + 1];
                        push_vert(&mut self.vertices, ox, oy, 0.0, 0.0, r, g, b, a);
                        push_vert(&mut self.vertices, ax, ay, 0.0, 0.0, r, g, b, a);
                        push_vert(&mut self.vertices, bx, by, 0.0, 0.0, r, g, b, a);
                    }
                }
                self.flush();

                self.gl.color_mask(true, true, true, true);
                let (func, reference, mask) = if had_clip {
                    if inverse {
                        (glow::EQUAL, CLIP_BIT as i32, CLIP_BIT | 0x01)
                    } else {
                        (glow::EQUAL, (CLIP_BIT | 0x01) as i32, CLIP_BIT | 0x01)
                    }
                } else if inverse {
                    (glow::EQUAL, 0, 0x01)
                } else {
                    (glow::NOTEQUAL, 0, 0x01)
                };
                self.gl.stencil_func(func, reference, mask);
                self.gl.stencil_mask(0);
                Self::push_cover_quad(&mut self.vertices, x0, y0, x1, y1, (r, g, b, a));
                self.flush();
            }
            ClipRule::NonZero => {
                // A fan triangle contributes +1 or -1 according to its own
                // orientation; the sum at a pixel is the winding number.
                let mut front: Vec<f32> = Vec::new();
                let mut back: Vec<f32> = Vec::new();
                for contour in &contours {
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
                        push_vert(dst, ox, oy, 0.0, 0.0, r, g, b, a);
                        push_vert(dst, ax, ay, 0.0, 0.0, r, g, b, a);
                        push_vert(dst, bx, by, 0.0, 0.0, r, g, b, a);
                    }
                }
                if !front.is_empty() {
                    self.gl
                        .stencil_op(glow::INCR_WRAP, glow::INCR_WRAP, glow::INCR_WRAP);
                    self.vertices.extend_from_slice(&front);
                    self.flush();
                }
                if !back.is_empty() {
                    self.gl
                        .stencil_op(glow::DECR_WRAP, glow::DECR_WRAP, glow::DECR_WRAP);
                    self.vertices.extend_from_slice(&back);
                    self.flush();
                }

                self.gl.color_mask(true, true, true, true);
                let (func, reference, mask) = if had_clip {
                    if inverse {
                        // Inside the clip, winding 0 means outside the path.
                        (glow::EQUAL, CLIP_BIT as i32, 0xFF)
                    } else {
                        // 0x80 < 0x80|w exactly when the winding is non-zero.
                        (glow::LESS, CLIP_BIT as i32, 0xFF)
                    }
                } else if inverse {
                    (glow::EQUAL, 0, WINDING_MASK)
                } else {
                    (glow::NOTEQUAL, 0, WINDING_MASK)
                };
                self.gl.stencil_func(func, reference, mask);
                self.gl.stencil_mask(0);
                Self::push_cover_quad(&mut self.vertices, x0, y0, x1, y1, (r, g, b, a));
                self.flush();
            }
            _ => unreachable!("base() yields only forward rules"),
        }

        // Clear the winding field over the path bbox. The inverse cover spans
        // the surface, but winding only ever landed inside the bbox.
        let cx0 = (min_x - 1.0).max(0.0);
        let cy0 = (min_y - 1.0).max(0.0);
        let cx1 = (max_x + 1.0).min(self.width as f32);
        let cy1 = (max_y + 1.0).min(self.height as f32);
        if cx1 > cx0 && cy1 > cy0 {
            self.gl.color_mask(false, false, false, false);
            self.gl.stencil_func(glow::ALWAYS, 0, 0);
            self.gl.stencil_op(glow::ZERO, glow::ZERO, glow::ZERO);
            self.gl.stencil_mask(WINDING_MASK);
            Self::push_cover_quad(&mut self.vertices, cx0, cy0, cx1, cy1, (r, g, b, a));
            self.flush();
        }

        self.gl.color_mask(true, true, true, true);
        if had_clip {
            self.gl.stencil_func(glow::EQUAL, CLIP_BIT as i32, CLIP_BIT);
            self.gl.stencil_mask(0);
        } else {
            self.gl.disable(glow::STENCIL_TEST);
            self.gl.stencil_mask(0xFF);
        }
    }

    /// Push two triangles covering `[x0,x1]x[y0,y1]`.
    pub(super) fn push_cover_quad(
        verts: &mut Vec<f32>,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: (f32, f32, f32, f32),
    ) {
        let (r, g, b, a) = color;
        push_vert(verts, x0, y0, 0.0, 0.0, r, g, b, a);
        push_vert(verts, x0, y1, 0.0, 0.0, r, g, b, a);
        push_vert(verts, x1, y1, 0.0, 0.0, r, g, b, a);
        push_vert(verts, x0, y0, 0.0, 0.0, r, g, b, a);
        push_vert(verts, x1, y1, 0.0, 0.0, r, g, b, a);
        push_vert(verts, x1, y0, 0.0, 0.0, r, g, b, a);
    }

    /// Tessellate a `wxh` rounded rect with `radii`, cached by shape hash.
    ///
    /// Returns points (relative to origin) and earcut triangle indices. The
    /// same shape at different positions shares one tessellation -- OSK keys
    /// of identical geometry are triangulated once across all keys.
    pub(super) fn rounded_rect_tessellation(
        &mut self,
        w: f32,
        h: f32,
        radii: [f32; 4],
    ) -> Option<RoundedMesh> {
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        // L6: structural key -- a hash-only key can collide two
        // different shapes onto one tessellation.
        let key = (w.to_bits(), h.to_bits(), radii.map(|r| r.to_bits()));

        if let Some(entry) = self.rounded_cache.get(&key) {
            return Some(entry.clone());
        }
        while self.rounded_cache.len() >= 64 {
            let Some(oldest) = self.rounded_order.pop_front() else {
                break;
            };
            self.rounded_cache.remove(&oldest);
        }

        let mut path = Path2D::new();
        path.add_rounded_rect(Rect::new(0.0, 0.0, w, h), radii);
        let points = Self::flatten_path(&path);
        if points.len() < 3 {
            return None;
        }
        let coords: Vec<[f64; 2]> = points.iter().map(|&(x, y)| [x as f64, y as f64]).collect();
        let mut earcutter = earcut::Earcut::new();
        let mut triangles: Vec<u32> = Vec::new();
        earcutter.earcut(coords, &[] as &[u32], &mut triangles);
        if triangles.is_empty() {
            return None;
        }
        let entry = (points, triangles);
        self.rounded_cache.insert(key, entry.clone());
        self.rounded_order.push_back(key);
        Some(entry)
    }

    /// Push tessellated triangle vertices into the fill batch, translated by
    /// `(ox, oy)` so the cached origin-relative shape lands at `rect`.
    pub(super) fn push_tessellated_path(
        &mut self,
        ox: f32,
        oy: f32,
        points: &[(f32, f32)],
        triangles: &[u32],
        color: (f32, f32, f32, f32),
    ) {
        let (r, g, b, a) = color;
        for &idx in triangles {
            let (px, py) = points[idx as usize];
            push_vert(&mut self.vertices, px + ox, py + oy, 0.0, 0.0, r, g, b, a);
        }
    }

    /// Render a stroked path with caps, joins and an optional dash pattern.
    ///
    /// Uses the shared CPU tessellator so `StrokePath` commands get the same
    /// joins, caps and dashes as the SVG path (D18).
    ///
    /// # Safety
    /// Caller must ensure a valid OpenGL context is current.
    pub(super) unsafe fn render_stroke_path(
        &mut self,
        path: &Path2D,
        stroke: &bitras_core::scene::PathStroke,
    ) {
        let triangles = bitras_core::tessellate::stroke_triangles(
            path,
            stroke.width,
            stroke.cap_start,
            stroke.cap_end,
            stroke.join,
            stroke.miter_limit,
            stroke.dash.as_ref(),
        );
        if triangles.is_empty() {
            return;
        }
        let (r, g, b, a) = (
            stroke.color.r,
            stroke.color.g,
            stroke.color.b,
            stroke.color.a,
        );
        let active = self.active_transform();
        for tri in triangles.as_chunks::<3>().0.iter() {
            for p in tri {
                // Stroke tessellation is local-space (width/dash/
                // miter); the pushed transform maps the outline
                // to device space, as in software/vello.
                let (x, y) = match active {
                    Some(m) => {
                        let w = m[3] * p[0] + m[7] * p[1] + m[15];
                        let w = if w.abs() < 1e-6 { 1.0 } else { w };
                        (
                            (m[0] * p[0] + m[4] * p[1] + m[12]) / w,
                            (m[1] * p[0] + m[5] * p[1] + m[13]) / w,
                        )
                    }
                    None => (p[0], p[1]),
                };
                push_vert(&mut self.vertices, x, y, 0.0, 0.0, r, g, b, a);
            }
        }
    }
}
