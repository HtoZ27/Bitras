// F-210 (eval D-45): `Rect` lives in the leaf crate `bitras-types`
// (shared with bitras-animation); re-exported here so existing
// paths are unchanged.
pub use bitras_types::Rect;

/// A 2D path for advanced clipping and vector drawing.
///
/// Paths consist of move-to, line-to, quad-to, conic-to, and cubic-to
/// commands, forming a sequence of sub-paths that can be open or closed.
#[derive(Debug, Clone, PartialEq)]
pub struct Path2D {
    /// The path commands (move, line, quad, cubic, close).
    pub commands: Vec<PathCommand>,
}

/// A single path command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathCommand {
    /// Move the pen to a new position (starts a new sub-path).
    MoveTo(f32, f32),
    /// Draw a straight line from the current point.
    LineTo(f32, f32),
    /// Draw a quadratic Bezier curve with one control point.
    QuadTo(f32, f32, f32, f32),
    /// Draw a cubic Bezier curve with two control points.
    CubicTo(f32, f32, f32, f32, f32, f32),
    /// Draw a conic section (rational quadratic) to `(x, y)` with
    /// control point `(cx, cy)` and weight `w` (F-048, audit #18;
    /// skia `conicTo`). `w = 1` is a parabola (a quad), `w < 1` an
    /// ellipse arc, `w > 1` a hyperbola branch; `w <= 0` degenerates
    /// toward the chord.
    ConicTo(f32, f32, f32, f32, f32),
    /// Close the current sub-path (line back to the last MoveTo).
    Close,
}

impl Default for Path2D {
    fn default() -> Self {
        Self::new()
    }
}

impl Path2D {
    /// Create an empty path.
    pub fn new() -> Self {
        Self {
            commands: Vec::new(),
        }
    }

    /// Move the pen to `(x, y)`, starting a new sub-path.
    pub fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.commands.push(PathCommand::MoveTo(x, y));
        self
    }

    /// Scale every coordinate by `s` in place (HiDPI logical -> physical).
    pub fn scale(&mut self, s: f32) {
        for cmd in &mut self.commands {
            match cmd {
                PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => {
                    *x *= s;
                    *y *= s;
                }
                PathCommand::QuadTo(x1, y1, x2, y2) => {
                    *x1 *= s;
                    *y1 *= s;
                    *x2 *= s;
                    *y2 *= s;
                }
                PathCommand::CubicTo(x1, y1, x2, y2, x3, y3) => {
                    *x1 *= s;
                    *y1 *= s;
                    *x2 *= s;
                    *y2 *= s;
                    *x3 *= s;
                    *y3 *= s;
                }
                // Weight is a ratio: invariant under uniform scaling.
                PathCommand::ConicTo(x1, y1, x2, y2, _w) => {
                    *x1 *= s;
                    *y1 *= s;
                    *x2 *= s;
                    *y2 *= s;
                }
                PathCommand::Close => {}
            }
        }
    }

    /// Translate every coordinate by `(dx, dy)` in place (banding).
    pub fn translate(&mut self, dx: f32, dy: f32) {
        for cmd in &mut self.commands {
            match cmd {
                PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => {
                    *x += dx;
                    *y += dy;
                }
                PathCommand::QuadTo(x1, y1, x2, y2) => {
                    *x1 += dx;
                    *y1 += dy;
                    *x2 += dx;
                    *y2 += dy;
                }
                PathCommand::CubicTo(x1, y1, x2, y2, x3, y3) => {
                    *x1 += dx;
                    *y1 += dy;
                    *x2 += dx;
                    *y2 += dy;
                    *x3 += dx;
                    *y3 += dy;
                }
                PathCommand::ConicTo(x1, y1, x2, y2, _w) => {
                    *x1 += dx;
                    *y1 += dy;
                    *x2 += dx;
                    *y2 += dy;
                }
                PathCommand::Close => {}
            }
        }
    }

    /// Draw a line from the current point to `(x, y)`.
    pub fn line_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.commands.push(PathCommand::LineTo(x, y));
        self
    }

    /// Draw a quadratic Bezier curve to `(x, y)` with control point `(cx, cy)`.
    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) -> &mut Self {
        self.commands.push(PathCommand::QuadTo(cx, cy, x, y));
        self
    }

    /// Draw a conic section to `(x, y)` with control point `(cx, cy)`
    /// and weight `w` (F-048). See [`PathCommand::ConicTo`].
    pub fn conic_to(&mut self, cx: f32, cy: f32, x: f32, y: f32, w: f32) -> &mut Self {
        self.commands.push(PathCommand::ConicTo(cx, cy, x, y, w));
        self
    }

    /// Draw a cubic Bezier curve to `(x, y)` with control points `(c1x, c1y)` and `(c2x, c2y)`.
    pub fn cubic_to(
        &mut self,
        c1x: f32,
        c1y: f32,
        c2x: f32,
        c2y: f32,
        x: f32,
        y: f32,
    ) -> &mut Self {
        self.commands
            .push(PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y));
        self
    }

    /// Close the current sub-path.
    pub fn close(&mut self) -> &mut Self {
        self.commands.push(PathCommand::Close);
        self
    }

    /// Add a rectangle as a closed sub-path.
    pub fn add_rect(&mut self, rect: Rect) -> &mut Self {
        self.move_to(rect.x, rect.y)
            .line_to(rect.right(), rect.y)
            .line_to(rect.right(), rect.bottom())
            .line_to(rect.x, rect.bottom())
            .close();
        self
    }

    /// Add a rounded rectangle as a closed sub-path using cubic Bezier corners.
    pub fn add_rounded_rect(&mut self, rect: Rect, radii: [f32; 4]) -> &mut Self {
        let x = rect.x;
        let y = rect.y;
        let w = rect.width;
        let h = rect.height;
        // R-035: sanitize radii (negative/NaN/Inf -> 0) and scale them
        // down proportionally when adjacent corner radii sums exceed
        // an edge (CSS corner scaling), so the path never self-intersects.
        let sane = |v: f32| {
            if v.is_finite() && v > 0.0 {
                v
            } else {
                0.0
            }
        };
        let w0 = sane(w);
        let h0 = sane(h);
        let [mut tl, mut tr, mut br, mut bl] = [
            sane(radii[0]),
            sane(radii[1]),
            sane(radii[2]),
            sane(radii[3]),
        ];
        let mut scale = 1.0f32;
        for (sum, edge) in [(tl + tr, w0), (tr + br, h0), (bl + br, w0), (tl + bl, h0)] {
            if sum > edge && sum > 0.0 {
                scale = scale.min(edge / sum);
            }
        }
        tl *= scale;
        tr *= scale;
        br *= scale;
        bl *= scale;
        // Magic number for cubic Bezier approximation of a quarter circle
        const K: f32 = 0.552_284_8;

        self.move_to(x + tl, y);
        // Top edge + top-right corner
        self.line_to(x + w - tr, y);
        if tr > 0.0 {
            self.cubic_to(
                x + w - tr + tr * K,
                y,
                x + w,
                y + tr - tr * K,
                x + w,
                y + tr,
            );
        }
        // Right edge + bottom-right corner
        self.line_to(x + w, y + h - br);
        if br > 0.0 {
            self.cubic_to(
                x + w,
                y + h - br + br * K,
                x + w - br + br * K,
                y + h,
                x + w - br,
                y + h,
            );
        }
        // Bottom edge + bottom-left corner
        self.line_to(x + bl, y + h);
        if bl > 0.0 {
            self.cubic_to(
                x + bl - bl * K,
                y + h,
                x,
                y + h - bl + bl * K,
                x,
                y + h - bl,
            );
        }
        // Left edge + top-left corner
        self.line_to(x, y + tl);
        if tl > 0.0 {
            self.cubic_to(x, y + tl - tl * K, x + tl - tl * K, y, x + tl, y);
        }
        self.close();
        self
    }

    /// Add a rounded rectangle whose corners use separate horizontal (`rx`)
    /// and vertical (`ry`) radii (SVG `<rect rx ry>` elliptical corners).
    pub fn add_rounded_rect_elliptic(&mut self, rect: Rect, rx: f32, ry: f32) -> &mut Self {
        let x = rect.x;
        let y = rect.y;
        let w = rect.width;
        let h = rect.height;
        if !(rx > 0.0 && ry > 0.0 && rx.is_finite() && ry.is_finite()) {
            return self.add_rect(rect);
        }
        let rx = rx.min(w * 0.5);
        let ry = ry.min(h * 0.5);
        const K: f32 = 0.552_284_8;

        self.move_to(x + rx, y);
        self.line_to(x + w - rx, y);
        self.cubic_to(
            x + w - rx + rx * K,
            y,
            x + w,
            y + ry - ry * K,
            x + w,
            y + ry,
        );
        self.line_to(x + w, y + h - ry);
        self.cubic_to(
            x + w,
            y + h - ry + ry * K,
            x + w - rx + rx * K,
            y + h,
            x + w - rx,
            y + h,
        );
        self.line_to(x + rx, y + h);
        self.cubic_to(
            x + rx - rx * K,
            y + h,
            x,
            y + h - ry + ry * K,
            x,
            y + h - ry,
        );
        self.line_to(x, y + ry);
        self.cubic_to(x, y + ry - ry * K, x + rx - rx * K, y, x + rx, y);
        self.close();
        self
    }

    /// Add an ellipse (circle when rx == ry) centered at `(cx, cy)`.
    pub fn add_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) -> &mut Self {
        const K: f32 = 0.552_284_8;
        self.move_to(cx + rx, cy)
            .cubic_to(cx + rx, cy + ry * K, cx + rx * K, cy + ry, cx, cy + ry)
            .cubic_to(cx - rx * K, cy + ry, cx - rx, cy + ry * K, cx - rx, cy)
            .cubic_to(cx - rx, cy - ry * K, cx - rx * K, cy - ry, cx, cy - ry)
            .cubic_to(cx + rx * K, cy - ry, cx + rx, cy - ry * K, cx + rx, cy)
            .close();
        self
    }

    /// Add an arc of a circle centered at `(cx, cy)` with radius `r`, from
    /// `start_rad` to `end_rad` (radians, CCW from the positive x-axis).
    ///
    /// The sweep is split into at most 8 sector chords, each approximated with
    /// a cubic Bezier using the standard quarter-circle constant -- no new
    /// math or dependencies. An empty (start == end) arc adds nothing.
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, start_rad: f32, end_rad: f32) -> &mut Self {
        const K: f32 = 0.552_284_8;
        const MAX_SECTORS: usize = 8;
        // Normalize to a CCW sweep in (0, 2pi] (a positive multiple of TAU is
        // a full circle; an exact zero sweep stays empty).
        let raw_sweep = end_rad - start_rad;
        if !raw_sweep.is_finite() || raw_sweep == 0.0 {
            return self;
        }
        let mut sweep = raw_sweep.rem_euclid(std::f32::consts::TAU);
        if sweep == 0.0 {
            sweep = std::f32::consts::TAU;
        }
        if !sweep.is_finite() || sweep <= 0.0 || r <= 0.0 || !r.is_finite() {
            return self;
        }
        let sectors = (sweep / (std::f32::consts::FRAC_PI_2))
            .ceil()
            .clamp(1.0, MAX_SECTORS as f32) as u32;
        let step = sweep / sectors as f32;

        let start = (cx + r * start_rad.cos(), cy + r * start_rad.sin());
        self.move_to(start.0, start.1);

        for i in 0..sectors {
            let a0 = start_rad + i as f32 * step;
            let a1 = start_rad + (i + 1) as f32 * step;
            let (x0, y0) = (cx + r * a0.cos(), cy + r * a0.sin());
            let (x1, y1) = (cx + r * a1.cos(), cy + r * a1.sin());
            // Tangent directions at the two endpoints.
            let (t0x, t0y) = (-(y0 - cy), x0 - cx);
            let (t1x, t1y) = (-(y1 - cy), x1 - cx);
            // Cubic handles scaled by the ordinary arc-fit factor.
            let frac = (step / std::f32::consts::FRAC_PI_2).min(1.0);
            let alpha = frac * K;
            let (c1x, c1y) = (x0 + t0x * alpha, y0 + t0y * alpha);
            let (c2x, c2y) = (x1 - t1x * alpha, y1 - t1y * alpha);
            self.cubic_to(c1x, c1y, c2x, c2y, x1, y1);
        }
        self
    }

    /// Convenience wrapper around [`Self::arc`] that adds a full ellipse path.
    ///
    /// Unlike [`Self::add_ellipse`] this never closes the sub-path, matching
    /// canvas-style open arcs; it traces 4 Bezier sectors CCW from `0`.
    pub fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) -> &mut Self {
        const K: f32 = 0.552_284_8;
        self.move_to(cx + rx, cy)
            .cubic_to(cx + rx, cy + ry * K, cx + rx * K, cy + ry, cx, cy + ry)
            .cubic_to(cx - rx * K, cy + ry, cx - rx, cy + ry * K, cx - rx, cy)
            .cubic_to(cx - rx, cy - ry * K, cx - rx * K, cy - ry, cx, cy - ry)
            .cubic_to(cx + rx * K, cy - ry, cx + rx, cy - ry * K, cx + rx, cy);
        self
    }

    /// Compute the exact axis-aligned bounding box of the path.
    ///
    /// Curve extrema are solved analytically (derivative roots in
    /// (0, 1) for quadratic/cubic segments; rational derivative for
    /// conics with the weight sanitized exactly like [`conic_point`]),
    /// so the result is the true curve bounds, not the control-point
    /// hull (R-035). Non-finite points are skipped.
    pub fn bounding_box(&self) -> Option<Rect> {
        fn roots(a: f32, b: f32, c: f32) -> [f32; 2] {
            // Real roots of a t^2 + b t + c = 0 (NaN = absent).
            if a == 0.0 {
                if b != 0.0 {
                    return [-c / b, f32::NAN];
                }
                return [f32::NAN, f32::NAN];
            }
            let disc = b * b - 4.0 * a * c;
            if disc < 0.0 || !disc.is_finite() {
                return [f32::NAN, f32::NAN];
            }
            let sq = disc.sqrt();
            [(-b - sq) / (2.0 * a), (-b + sq) / (2.0 * a)]
        }
        let mut acc: Option<(f32, f32, f32, f32)> = None;
        let include = |acc: &mut Option<(f32, f32, f32, f32)>, x: f32, y: f32| {
            if x.is_finite() && y.is_finite() {
                *acc = Some(match *acc {
                    None => (x, y, x, y),
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                });
            }
        };
        let mut cur = (0.0f32, 0.0f32);
        let mut start_pt = (0.0f32, 0.0f32);
        let mut has_cur = false;
        for cmd in &self.commands {
            match *cmd {
                PathCommand::MoveTo(x, y) => {
                    cur = (x, y);
                    start_pt = cur;
                    has_cur = true;
                    include(&mut acc, x, y);
                }
                PathCommand::LineTo(x, y) => {
                    include(&mut acc, x, y);
                    cur = (x, y);
                }
                PathCommand::QuadTo(cx, cy, x, y) => {
                    let p0 = cur;
                    for axis in 0..2 {
                        let (a0, a1, a2) = if axis == 0 {
                            (p0.0, cx, x)
                        } else {
                            (p0.1, cy, y)
                        };
                        let denom = a0 - 2.0 * a1 + a2;
                        if denom != 0.0 {
                            let t = (a0 - a1) / denom;
                            if t > 0.0 && t < 1.0 {
                                let mt = 1.0 - t;
                                include(
                                    &mut acc,
                                    mt * mt * p0.0 + 2.0 * mt * t * cx + t * t * x,
                                    mt * mt * p0.1 + 2.0 * mt * t * cy + t * t * y,
                                );
                            }
                        }
                    }
                    include(&mut acc, x, y);
                    cur = (x, y);
                }
                PathCommand::ConicTo(cx, cy, x, y, wgt) => {
                    let p0 = cur;
                    let w = if wgt.is_finite() && wgt >= 0.0 {
                        wgt
                    } else {
                        0.0
                    };
                    // Rational derivative per axis: N(t)/D(t) with
                    // N = n0 + n1 t + n2 t^2, D likewise; extrema where
                    // N'D - ND' = 0 (a quadratic in t).
                    let (d0, d1, d2) = (1.0f32, 2.0 * (w - 1.0), 2.0 - 2.0 * w);
                    for axis in 0..2 {
                        let (a0, a1, a2) = if axis == 0 {
                            (p0.0, cx, x)
                        } else {
                            (p0.1, cy, y)
                        };
                        let (n0, n1, n2) = (a0, 2.0 * (w * a1 - a0), a0 - 2.0 * w * a1 + a2);
                        let (qa, qb, qc) = (
                            n2 * d1 - n1 * d2,
                            2.0 * (n2 * d0 - n0 * d2),
                            n1 * d0 - n0 * d1,
                        );
                        for t in roots(qa, qb, qc) {
                            if t > 0.0 && t < 1.0 {
                                let (vx, vy) = conic_point(p0, (cx, cy), (x, y), w, t);
                                include(&mut acc, vx, vy);
                            }
                        }
                    }
                    include(&mut acc, x, y);
                    cur = (x, y);
                }
                PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    let p0 = cur;
                    for axis in 0..2 {
                        let (a0, a1, a2, a3) = if axis == 0 {
                            (p0.0, c1x, c2x, x)
                        } else {
                            (p0.1, c1y, c2y, y)
                        };
                        let (qa, qb, qc) = (
                            3.0 * (-a0 + 3.0 * a1 - 3.0 * a2 + a3),
                            6.0 * (a0 - 2.0 * a1 + a2),
                            3.0 * (a1 - a0),
                        );
                        for t in roots(qa, qb, qc) {
                            if t > 0.0 && t < 1.0 {
                                let mt = 1.0 - t;
                                let vx = mt * mt * mt * p0.0
                                    + 3.0 * mt * mt * t * c1x
                                    + 3.0 * mt * t * t * c2x
                                    + t * t * t * x;
                                let vy = mt * mt * mt * p0.1
                                    + 3.0 * mt * mt * t * c1y
                                    + 3.0 * mt * t * t * c2y
                                    + t * t * t * y;
                                include(&mut acc, vx, vy);
                            }
                        }
                    }
                    include(&mut acc, x, y);
                    cur = (x, y);
                }
                PathCommand::Close => {
                    if has_cur {
                        include(&mut acc, start_pt.0, start_pt.1);
                    }
                    cur = start_pt;
                }
            }
        }
        acc.map(|(x0, y0, x1, y1)| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }

    /// Returns true if the path has no commands.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// Evaluate a conic segment at `t` in `[0, 1]` (F-048): the rational
/// quadratic Bezier through `p0` (start), `c` (control), `p2` (end)
/// with weight `w`. Invalid weights (`w < 0` or non-finite) evaluate
/// as `w = 0` -- the chord -- so the denominator never vanishes on
/// `[0, 1]`.
pub fn conic_point(p0: (f32, f32), c: (f32, f32), p2: (f32, f32), w: f32, t: f32) -> (f32, f32) {
    let w = if w.is_finite() && w >= 0.0 { w } else { 0.0 };
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mt = 1.0 - t;
    let denom = mt * mt + 2.0 * w * mt * t + t * t;
    let x = (mt * mt * p0.0 + 2.0 * w * mt * t * c.0 + t * t * p2.0) / denom;
    let y = (mt * mt * p0.1 + 2.0 * w * mt * t * c.1 + t * t * p2.1) / denom;
    (x, y)
}

/// Column-major 4x4 product `a * b` (`b` is applied to points first).
/// Shared by the GPU backends for composing a node transform with an
/// image rotation (F-008).
pub fn mat4_mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    out
}

/// Uniform shell corner radius. Order is always [TL,TR,BR,BL]
/// (cosmic-comp PR#2819) -- explicit values, never `..Default` spread.
/// COSMIC-equivalent system radius (their `radius_s` scale): all four corners
/// share one value, docked or floating. D-008: this stays the canonical
/// default; the environment may pin a different value at runtime via
/// `BITRAS_CORNER_RADIUS`.
pub const SHELL_CORNER_RADIUS: f32 = 8.0;

/// Corner-array selector for an explicit radius ([TL,TR,BR,BL]). Uniform by
/// owner order (cosmic-osk parity): dockedness no longer squares the bottom
/// (G5 square-bottom retired) -- private core; both the pure default and the
/// runtime (env) path share one builder.
fn corner_for(_flush_bottom: bool, radius: f32) -> [f32; 4] {
    [radius; 4]
}

/// Pure corner selector (default `SHELL_CORNER_RADIUS`): uniform on all four
/// corners, docked or floating. Never touches env -- safe for tests and hot
/// paths; consumers that must match a compositor/theme radius use
/// `effective_corner_radius`. The `flush_bottom` parameter is retained (API
/// stability) but no longer affects the output.
pub fn corner_radius(_flush_bottom: bool) -> [f32; 4] {
    corner_for(_flush_bottom, SHELL_CORNER_RADIUS)
}

/// Resolve the shell corner radius honouring a numeric override. Mirrors
/// `resolve_corner_mode`: invalid values fall back to `SHELL_CORNER_RADIUS`
/// (never fail closed), finite values clamp to `[0, 64]`. The clamp keeps the
/// X11 BOUNDING slices sound (`2*r <= min(w,h)`; OSK min window 400x150).
/// `-0.0` needs no special handling: it compares equal to `0.0` and the
/// downstream `as u16` cast yields the same rows.
pub fn resolve_shell_corner_radius(override_value: Option<&str>) -> f32 {
    let Some(v) = override_value else {
        return SHELL_CORNER_RADIUS;
    };
    match v.trim().parse::<f32>() {
        Ok(r) if r.is_finite() => r.clamp(0.0, 64.0),
        _ => SHELL_CORNER_RADIUS,
    }
}

/// Environment-sourced shell corner radius (`BITRAS_CORNER_RADIUS`, f32
/// pixels, default `SHELL_CORNER_RADIUS`). Reads the env just-in-time, like
/// `corner_mode()` -- a cheap lookup (a `String` allocation per call) that the
/// program never mutates at runtime. Consumers on per-frame hot paths may
/// cache the value once at startup.
pub fn shell_corner_radius() -> f32 {
    resolve_shell_corner_radius(std::env::var("BITRAS_CORNER_RADIUS").ok().as_deref())
}

/// Runtime corner selector in `[TL,TR,BR,BL]` order (cosmic-comp PR#2819):
/// radius sourced from the environment so a consumer can pin it to the
/// compositor/theme clip radius (e.g. cosmic-comp's frame). Drawing (view) AND
/// window clipping (XShape BOUNDING) MUST both consume this to stay in lockstep.
/// The `flush_bottom` parameter is retained (API stability) but no longer
/// affects the output (uniform corners, owner order).
pub fn effective_corner_radius(_flush_bottom: bool) -> [f32; 4] {
    corner_for(_flush_bottom, shell_corner_radius())
}

/// Clipping geometry lives in the leaf `clipping` module; re-exported here so
/// the facade and consumers keep the `geometry::` path unchanged.
pub use crate::clipping::{rounded_rect_slices, SliceRect};

/// Cap shape at the ends of an open subpath, or at the ends of a dash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeCap {
    /// Cut off exactly at the endpoint (default).
    #[default]
    Butt,
    /// Semicircular cap extending half the stroke width past the endpoint.
    Round,
    /// Square cap extending half the stroke width past the endpoint.
    Square,
}

/// Join shape where two stroke segments meet at a vertex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeJoin {
    /// Sharp outer corner, clamped to a miter limit of 4 (falls back to a
    /// bevel beyond it), matching SVG's `miterlimit` default.
    #[default]
    Miter,
    /// Circular arc around the join.
    Round,
    /// Flat chamfer across the outer corner.
    Bevel,
}

/// Dash pattern for stroked paths: alternating on/off segment lengths
/// plus a phase offset, both in user-space pixels.
///
/// Mirrors SVG/CSS `stroke-dasharray` semantics: an odd number of entries
/// is repeated once (`[a, b, a]` paints as `[a, b, a, a, b, a]`), negative
/// or non-finite entries invalidate the pattern, and an all-zero pattern
/// paints nothing. Build with [`DashPattern::new`]; the constructor
/// returns `None` for unusable input so callers can degrade to a solid
/// stroke instead of painting garbage.
#[derive(Debug, Clone, PartialEq)]
pub struct DashPattern {
    /// Normalized segments (always an even count, all finite and `>= 0.0`,
    /// not all zero).
    segments: Vec<f32>,
    /// Distance into the pattern at which the stroke starts. May be any
    /// finite value; it is wrapped into `[0, period)` where needed.
    offset: f32,
}

impl DashPattern {
    /// Build a validated pattern. Returns `None` when the pattern can
    /// never paint (empty input, negative/non-finite segments, or a total
    /// period of zero). Odd-length input is repeated once, per SVG.
    pub fn new(segments: &[f32], offset: f32) -> Option<Self> {
        if segments.is_empty() || !offset.is_finite() {
            return None;
        }
        if segments.iter().any(|s| !s.is_finite() || *s < 0.0) {
            return None;
        }
        let mut segments = segments.to_vec();
        if segments.len() % 2 == 1 {
            let odd = segments.clone();
            segments.extend_from_slice(&odd);
        }
        if segments.iter().all(|s| *s == 0.0) {
            return None;
        }
        // B2#15: two huge finite segments can overflow the period to
        // +Inf, which would make phase() NaN via rem_euclid(Inf).
        let period64: f64 = segments.iter().map(|s| f64::from(*s)).sum();
        if !period64.is_finite() || period64 > f64::from(f32::MAX) {
            return None;
        }
        Some(Self { segments, offset })
    }

    /// Normalized (even count) on/off segment lengths.
    pub fn segments(&self) -> &[f32] {
        &self.segments
    }

    /// Raw offset as supplied at construction. Use [`Self::phase`] for the
    /// effective in-pattern start position.
    pub fn offset(&self) -> f32 {
        self.offset
    }

    /// Total length of one on+off cycle.
    pub fn period(&self) -> f32 {
        self.segments.iter().sum()
    }

    /// Effective start position inside the pattern, in `[0, period)`.
    pub fn phase(&self) -> f32 {
        self.offset.rem_euclid(self.period())
    }

    /// Return a copy scaled by `factor` (used by the compositor's HiDPI
    /// transform).
    pub fn scaled(&self, factor: f32) -> Self {
        // Keep every field finite: a huge factor must saturate, not
        // overflow the period back to +Inf (B2#15).
        let sat = |v: f32| {
            if v.is_nan() || v < 0.0 {
                0.0
            } else if v == f32::INFINITY {
                f32::MAX
            } else {
                v
            }
        };
        Self {
            segments: self.segments.iter().map(|s| sat(s * factor)).collect(),
            offset: if (self.offset * factor).is_finite() {
                self.offset * factor
            } else if self.offset * factor > 0.0 {
                f32::MAX
            } else {
                -f32::MAX
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new() {
        let r = Rect::new(10.0, 20.0, 100.0, 200.0);
        assert_eq!(r.x, 10.0);
        assert_eq!(r.y, 20.0);
        assert_eq!(r.width, 100.0);
        assert_eq!(r.height, 200.0);
    }

    #[test]
    fn test_edges() {
        let r = Rect::new(5.0, 10.0, 50.0, 30.0);
        assert_eq!(r.left(), 5.0);
        assert_eq!(r.right(), 55.0);
        assert_eq!(r.top(), 10.0);
        assert_eq!(r.bottom(), 40.0);
    }

    #[test]
    fn test_contains() {
        let r = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert!(r.contains(50.0, 50.0));
        assert!(r.contains(0.0, 0.0));
        assert!(r.contains(100.0, 100.0));
        assert!(!r.contains(-1.0, 50.0));
        assert!(!r.contains(50.0, 101.0));
    }

    #[test]
    fn test_zero_size() {
        let r = Rect::new(0.0, 0.0, 0.0, 0.0);
        assert!(r.contains(0.0, 0.0));
        assert!(!r.contains(0.0, 0.1));
    }

    #[test]
    fn test_intersect_overlapping() {
        let a = Rect::new(0.0, 0.0, 100.0, 100.0);
        let b = Rect::new(50.0, 50.0, 100.0, 100.0);
        assert_eq!(a.intersect(b).unwrap(), Rect::new(50.0, 50.0, 50.0, 50.0));
    }

    #[test]
    fn test_intersect_disjoint() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(20.0, 20.0, 10.0, 10.0);
        assert!(a.intersect(b).is_none());
    }

    #[test]
    fn test_intersect_contained() {
        let a = Rect::new(0.0, 0.0, 100.0, 100.0);
        let b = Rect::new(10.0, 10.0, 20.0, 20.0);
        assert_eq!(a.intersect(b).unwrap(), b);
    }

    #[test]
    fn test_intersect_touching_edges() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(10.0, 0.0, 10.0, 10.0);
        assert!(
            a.intersect(b).is_none(),
            "touching edges should not intersect"
        );
    }

    #[test]
    fn test_intersect_same_rect() {
        let a = Rect::new(5.0, 5.0, 10.0, 10.0);
        assert_eq!(a.intersect(a).unwrap(), a);
    }

    #[test]
    fn test_negative_position_contains() {
        let r = Rect::new(-50.0, -50.0, 100.0, 100.0);
        assert!(r.contains(0.0, 0.0));
        assert!(r.contains(-50.0, -50.0));
        assert!(!r.contains(-51.0, 0.0));
    }

    #[test]
    fn test_path2d_new_empty() {
        let p = Path2D::new();
        assert!(p.is_empty());
        assert!(p.bounding_box().is_none());
    }

    #[test]
    fn test_path2d_move_and_line() {
        let mut p = Path2D::new();
        p.move_to(0.0, 0.0)
            .line_to(100.0, 0.0)
            .line_to(100.0, 100.0);
        assert_eq!(p.commands.len(), 3);
        let bb = p.bounding_box().unwrap();
        assert_eq!(bb, Rect::new(0.0, 0.0, 100.0, 100.0));
    }

    #[test]
    fn test_path2d_add_rect() {
        let mut p = Path2D::new();
        p.add_rect(Rect::new(10.0, 20.0, 50.0, 30.0));
        // move + 3 lines + close = 5 commands
        assert_eq!(p.commands.len(), 5);
        let bb = p.bounding_box().unwrap();
        assert_eq!(bb.x, 10.0);
        assert_eq!(bb.y, 20.0);
        assert_eq!(bb.width, 50.0);
        assert_eq!(bb.height, 30.0);
    }

    #[test]
    fn test_path2d_add_ellipse() {
        let mut p = Path2D::new();
        p.add_ellipse(50.0, 50.0, 25.0, 25.0);
        // move + 4 cubics + close = 6 commands
        assert_eq!(p.commands.len(), 6);
        let bb = p.bounding_box().unwrap();
        // Ellipse bounding box should be approximately (25, 25, 50, 50)
        assert!((bb.x - 25.0).abs() < 1.0);
        assert!((bb.y - 25.0).abs() < 1.0);
    }

    #[test]
    fn test_path2d_bounding_box_with_cubic() {
        let mut p = Path2D::new();
        p.move_to(0.0, 0.0)
            .cubic_to(10.0, 50.0, 90.0, 50.0, 100.0, 0.0);
        let bb = p.bounding_box().unwrap();
        assert_eq!(bb.x, 0.0);
        assert_eq!(bb.width, 100.0);
    }

    #[test]
    fn test_path2d_default() {
        let p = Path2D::default();
        assert!(p.is_empty());
    }

    #[test]
    fn test_path2d_add_rounded_rect() {
        let mut p = Path2D::new();
        p.add_rounded_rect(Rect::new(0.0, 0.0, 100.0, 50.0), [10.0; 4]);
        // Should have move + lines + cubics + close
        assert!(
            p.commands.len() > 5,
            "rounded rect should have many commands"
        );
        let bb = p.bounding_box().unwrap();
        assert!(bb.x <= 0.01);
        assert!(bb.y <= 0.01);
        assert!((bb.right() - 100.0).abs() < 0.01);
        assert!((bb.bottom() - 50.0).abs() < 0.01);
    }

    #[test]
    fn test_path2d_chaining() {
        let mut p = Path2D::new();
        p.move_to(0.0, 0.0)
            .line_to(100.0, 0.0)
            .line_to(100.0, 100.0)
            .close();
        assert_eq!(p.commands.len(), 4);
    }

    #[test]
    fn test_path2d_bounding_box_quad() {
        let mut p = Path2D::new();
        p.move_to(0.0, 0.0).quad_to(50.0, 80.0, 100.0, 0.0);
        let bb = p.bounding_box().unwrap();
        // Exact quad bounds: apex at t=0.5 is y=40, not the hull's 80.
        assert!((bb.bottom() - 40.0).abs() < 1e-4, "bb={bb:?}");
    }

    #[test]
    fn test_rect_intersect_negative_coords() {
        let a = Rect::new(-50.0, -50.0, 100.0, 100.0);
        let b = Rect::new(-10.0, -10.0, 20.0, 20.0);
        let inter = a.intersect(b).unwrap();
        assert_eq!(inter, b);
    }

    #[test]
    fn test_path2d_rounded_rect_zero_radii() {
        let mut p = Path2D::new();
        p.add_rounded_rect(Rect::new(0.0, 0.0, 100.0, 50.0), [0.0; 4]);
        // With zero radii, no cubic curves should be added -- just lines + close
        // move + 4 lines + close = 6 commands
        assert_eq!(p.commands.len(), 6);
        let bb = p.bounding_box().unwrap();
        assert_eq!(bb, Rect::new(0.0, 0.0, 100.0, 50.0));
    }

    #[test]
    fn test_path2d_ellipse_exact_bbox() {
        let mut p = Path2D::new();
        p.add_ellipse(0.0, 0.0, 50.0, 30.0);
        let bb = p.bounding_box().unwrap();
        // Ellipse bbox should approximate (-50, -30, 100, 60)
        assert!((bb.x - (-50.0)).abs() < 1.0);
        assert!((bb.y - (-30.0)).abs() < 1.0);
        assert!((bb.right() - 50.0).abs() < 1.0);
        assert!((bb.bottom() - 30.0).abs() < 1.0);
    }

    #[test]
    fn test_path2d_arc_full_circle_bb() {
        let mut p = Path2D::new();
        p.arc(50.0, 50.0, 25.0, 0.0, std::f32::consts::TAU);
        let bb = p.bounding_box().unwrap();
        assert!((bb.x - 25.0).abs() < 1.0, "arc bbox x={}", bb.x);
        assert!((bb.y - 25.0).abs() < 1.0, "arc bbox y={}", bb.y);
        assert!(
            (bb.right() - 75.0).abs() < 1.0,
            "arc bbox right={}",
            bb.right()
        );
        assert!(
            (bb.bottom() - 75.0).abs() < 1.0,
            "arc bbox bottom={}",
            bb.bottom()
        );
    }

    #[test]
    fn test_path2d_arc_empty_sweep() {
        let mut p = Path2D::new();
        p.arc(10.0, 10.0, 5.0, 0.0, 0.0);
        assert!(p.is_empty(), "zero sweep must leave path empty");
    }

    #[test]
    fn test_path2d_arc_quarter_has_few_commands() {
        let mut p = Path2D::new();
        p.arc(0.0, 0.0, 10.0, 0.0, std::f32::consts::FRAC_PI_2);
        // move + 1 cubic for a quarter turn.
        assert_eq!(p.commands.len(), 2, "quarter arc should be move + 1 cubic");
        let bb = p.bounding_box().unwrap();
        assert!((bb.right() - 10.0).abs() < 0.1);
        assert!((bb.bottom() - 10.0).abs() < 0.1);
    }

    #[test]
    fn test_path2d_arc_max_sectors() {
        let mut p = Path2D::new();
        p.arc(0.0, 0.0, 10.0, 0.0, std::f32::consts::TAU - 0.01);
        // >=3 sweeps -> split into <=8 cubic sectors. Commands <= 9 (move + 8).
        assert!(
            p.commands.len() <= 9 && p.commands.len() > 2,
            "sweep should be sectorised: {} commands",
            p.commands.len()
        );
    }

    #[test]
    fn test_path2d_ellipse_open_path() {
        let mut p = Path2D::new();
        p.ellipse(20.0, 20.0, 10.0, 5.0);
        assert_eq!(p.commands.len(), 5, "ellipse = move + 4 cubics");
        assert!(
            !p.commands.contains(&PathCommand::Close),
            "ellipse helper must not close the path"
        );
        let bb = p.bounding_box().unwrap();
        assert!((bb.x - 10.0).abs() < 1.0);
        assert!((bb.right() - 30.0).abs() < 1.0);
    }

    #[test]
    fn test_path2d_multiple_subpaths_bbox() {
        let mut p = Path2D::new();
        // First sub-path at (0,0)-(10,10)
        p.move_to(0.0, 0.0)
            .line_to(10.0, 0.0)
            .line_to(10.0, 10.0)
            .close();
        // Second sub-path at (50,50)-(60,60)
        p.move_to(50.0, 50.0)
            .line_to(60.0, 50.0)
            .line_to(60.0, 60.0)
            .close();
        let bb = p.bounding_box().unwrap();
        assert_eq!(bb.x, 0.0);
        assert_eq!(bb.y, 0.0);
        assert_eq!(bb.right(), 60.0);
        assert_eq!(bb.bottom(), 60.0);
    }

    #[test]
    fn test_path2d_only_close() {
        let mut p = Path2D::new();
        p.close();
        // Close alone doesn't add any points, so bbox should be None
        assert!(p.bounding_box().is_none());
    }

    #[test]
    fn test_rect_contains_on_bottom_right_edge() {
        let r = Rect::new(10.0, 10.0, 50.0, 50.0);
        // Bottom-right corner (60, 60) should be contained (inclusive)
        assert!(r.contains(60.0, 60.0));
        // Just outside
        assert!(!r.contains(60.01, 60.0));
        assert!(!r.contains(60.0, 60.01));
    }

    #[test]
    fn test_corner_radius_uniform_docked_and_floating() {
        // Owner order (cosmic-osk parity): uniform on all four corners even
        // when docked -- G5 square-bottom retired.
        assert_eq!(corner_radius(true), [SHELL_CORNER_RADIUS; 4]);
    }

    #[test]
    fn test_corner_radius_floating_rounds_all() {
        assert_eq!(corner_radius(false), [SHELL_CORNER_RADIUS; 4]);
    }

    #[test]
    fn corner_for_uniform_for_any_radius_and_dock_state() {
        assert_eq!(corner_for(true, 24.0), [24.0; 4]);
        assert_eq!(corner_for(false, 7.5), [7.5; 4]);
    }

    #[test]
    fn resolve_default_when_unset_or_blank() {
        assert_eq!(resolve_shell_corner_radius(None), SHELL_CORNER_RADIUS);
        assert_eq!(resolve_shell_corner_radius(Some("  ")), SHELL_CORNER_RADIUS);
    }

    #[test]
    fn resolve_honors_valid_numbers() {
        assert_eq!(resolve_shell_corner_radius(Some("8")), 8.0);
        assert_eq!(resolve_shell_corner_radius(Some("12")), 12.0);
        assert_eq!(resolve_shell_corner_radius(Some(" 16 ")), 16.0);
    }

    #[test]
    fn resolve_clamps_to_0_64() {
        assert_eq!(resolve_shell_corner_radius(Some("0")), 0.0);
        assert_eq!(resolve_shell_corner_radius(Some("64")), 64.0);
        assert_eq!(resolve_shell_corner_radius(Some("65")), 64.0);
        assert_eq!(resolve_shell_corner_radius(Some("1e30")), 64.0);
        assert_eq!(resolve_shell_corner_radius(Some("-5")), 0.0);
    }

    #[test]
    fn resolve_negative_zero_is_functionally_zero() {
        // -0.0 compares == to 0.0 and truncates to 0 in the `as u16` slice
        // path, so it reaches the same rows as 0.0 -- no bit-level normalize
        // is required (f32::max on signed zeros is optimizer-dependent).
        let r = resolve_shell_corner_radius(Some("-0"));
        assert_eq!(r, 0.0);
        assert!(r <= 64.0);
        assert_eq!(r.round() as u16, 0);
    }

    #[test]
    fn resolve_falls_back_on_garbage() {
        for bad in ["banana", "", "NaN", "nan", "inf", "-inf", "1e400", "١٢"] {
            assert_eq!(
                resolve_shell_corner_radius(Some(bad)),
                SHELL_CORNER_RADIUS,
                "candidate {bad:?}"
            );
        }
    }

    #[test]
    fn rotation_about_center_pins_the_center() {
        let r = Rect::new(10.0, 20.0, 40.0, 20.0);
        let m = r
            .rotation_about_center(std::f32::consts::FRAC_PI_2)
            .unwrap();
        let cx = r.x + r.width * 0.5;
        let cy = r.y + r.height * 0.5;
        let x = m[0] * cx + m[4] * cy + m[12];
        let y = m[1] * cx + m[5] * cy + m[13];
        assert!((x - cx).abs() < 1e-4, "center x moved: {x} vs {cx}");
        assert!((y - cy).abs() < 1e-4, "center y moved: {y} vs {cy}");
        // Top-left corner rotates around the center (90 deg): (dx,dy) -> (-dy,dx).
        let (dx, dy) = (r.x - cx, r.y - cy);
        let tx = cx - dy;
        let ty = cy + dx;
        let x = m[0] * r.x + m[4] * r.y + m[12];
        let y = m[1] * r.x + m[5] * r.y + m[13];
        assert!((x - tx).abs() < 1e-3, "rotated TL x: {x} vs {tx}");
        assert!((y - ty).abs() < 1e-3, "rotated TL y: {y} vs {ty}");
        assert!(r.rotation_about_center(0.0).is_none());
        assert!(r.rotation_about_center(f32::NAN).is_none());
    }

    #[test]
    fn dash_pattern_validates_and_normalizes() {
        // Odd counts repeat once (SVG semantics).
        let odd = DashPattern::new(&[4.0, 2.0, 1.0], 0.0).unwrap();
        assert_eq!(odd.segments(), &[4.0, 2.0, 1.0, 4.0, 2.0, 1.0]);
        assert_eq!(odd.period(), 14.0);

        // Unusable input degrades to no dash.
        assert!(DashPattern::new(&[], 0.0).is_none());
        assert!(DashPattern::new(&[0.0, 0.0], 0.0).is_none());
        assert!(DashPattern::new(&[1.0, -2.0], 0.0).is_none());
        assert!(DashPattern::new(&[1.0, f32::NAN], 0.0).is_none());
        assert!(DashPattern::new(&[1.0, 2.0], f32::INFINITY).is_none());

        // Phase wraps into [0, period) and scales with the dash.
        let d = DashPattern::new(&[5.0, 5.0], 12.0).unwrap();
        assert_eq!(d.phase(), 2.0);
        let s = d.scaled(2.0);
        assert_eq!(s.segments(), &[10.0, 10.0]);
        assert_eq!(s.offset(), 24.0);
        assert_eq!(s.phase(), 4.0);
    }

    #[test]
    fn mat4_mul_identity_and_order() {
        let mut id = [0.0f32; 16];
        id[0] = 1.0;
        id[5] = 1.0;
        id[10] = 1.0;
        id[15] = 1.0;
        let r = Rect::new(0.0, 0.0, 2.0, 2.0)
            .rotation_about_center(1.0)
            .unwrap();
        assert_eq!(mat4_mul(&id, &r), r);
        assert_eq!(mat4_mul(&r, &id), r);
        // Translation * scale: scale applies first (b first convention).
        let mut t = id;
        t[12] = 5.0;
        t[13] = 7.0;
        let mut s = id;
        s[0] = 2.0;
        s[5] = 3.0;
        let m = mat4_mul(&t, &s);
        assert_eq!(m[0], 2.0);
        assert_eq!(m[5], 3.0);
        assert_eq!(m[12], 5.0);
        assert_eq!(m[13], 7.0);
    }
}
