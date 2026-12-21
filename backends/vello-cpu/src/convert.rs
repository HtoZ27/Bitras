//! Command-to-vello conversion helpers: support gates,
//! path/gradient/paint translation (split from `lib.rs`,
//! WP-19 pure move).

use super::*;

pub(super) fn gradient_supported(gradient: &Gradient) -> bool {
    // F-283/F-293: every InterpSpace maps to a peniko
    // interpolation color space (shorter-arc hue matches bitras
    // polar spaces); Decal uses epsilon-edge end stops (below).
    // Dithered gradients render plain: vello quantizes to u8
    // internally, and Bayer requantizing u8 bytes is the
    // identity (sub-LSB values no longer exist), so the flag
    // cannot take effect here -- deviation vs dithering backends
    // is <= 1 LSB/channel, within cross-backend variance.
    gradient.stops().len() >= 2
        && !gradient
            .stops()
            .iter()
            .any(|s| !s.offset.is_finite() || !(0.0..=1.0).contains(&s.offset))
}

pub(super) fn path_supported(path: &Path2D) -> bool {
    // F-281/F-289: conic segments are supported by splitting
    // into quadratic pieces at translation time (any positive
    // finite weight; major arcs split adaptively).
    path.commands.iter().all(|c| match c {
        PathCommand::ConicTo(_, _, _, _, w) => w.is_finite() && *w > 0.0,
        _ => true,
    })
}

/// Point and tangent direction of the rational quadratic
/// `B(t)` for control `c` with weight `w`, from `p0` to `p2`.
pub(super) fn conic_point_tangent(
    p0: Point,
    c: Point,
    p2: Point,
    w: f64,
    t: f64,
) -> (Point, (f64, f64)) {
    let a = (1.0 - t) * (1.0 - t);
    let b = 2.0 * w * t * (1.0 - t);
    let cc = t * t;
    let d = a + b + cc;
    let p = Point::new(
        (a * p0.x + b * c.x + cc * p2.x) / d,
        (a * p0.y + b * c.y + cc * p2.y) / d,
    );
    // N'(t) * D(t) - N(t) * D'(t) (direction only).
    let (ap, bp, cp) = (-2.0 * (1.0 - t), 2.0 * w * (1.0 - 2.0 * t), 2.0 * t);
    let dp = ap + bp + cp;
    let dir = (
        (ap * p0.x + bp * c.x + cp * p2.x) * d - (a * p0.x + b * c.x + cc * p2.x) * dp,
        (ap * p0.y + bp * c.y + cp * p2.y) * d - (a * p0.y + b * c.y + cc * p2.y) * dp,
    );
    (p, dir)
}

/// Append the conic segment `p0 -> p2` (control `c`, weight `w`)
/// to `bez` as quadratic pieces: each piece's control is the
/// intersection of the endpoint tangents. The tangent sweep is
/// split into <= ~22.5 degree steps (mirrors Skia's chop-to-quads
/// approach; w == 1 degenerates to the exact quad).
pub(super) fn push_conic(bez: &mut BezPath, p0: Point, c: Point, p2: Point, w: f64) {
    // Total tangent sweep via sampled unwrapping (the endpoint
    // angle difference alone lies for major arcs over 180 deg).
    let (mut prev_ang, _) = {
        let (_, d) = conic_point_tangent(p0, c, p2, w, 0.0);
        (d.1.atan2(d.0), ())
    };
    let mut sweep = 0.0;
    for i in 1..=8 {
        let (_, d) = conic_point_tangent(p0, c, p2, w, i as f64 / 8.0);
        let ang = d.1.atan2(d.0);
        let mut delta = ang - prev_ang;
        while delta > std::f64::consts::PI {
            delta -= 2.0 * std::f64::consts::PI;
        }
        while delta < -std::f64::consts::PI {
            delta += 2.0 * std::f64::consts::PI;
        }
        sweep += delta.abs();
        prev_ang = ang;
    }
    let steps = ((sweep / (std::f64::consts::PI / 8.0)).ceil() as i32).clamp(1, 64);
    let mut ta = 0.0;
    for i in 1..=steps {
        let tb = i as f64 / steps as f64;
        let (pa, da) = conic_point_tangent(p0, c, p2, w, ta);
        let (pb, db) = conic_point_tangent(p0, c, p2, w, tb);
        // Line intersection pa + s*da = pb + u*db.
        let det = da.0 * db.1 - da.1 * db.0;
        let ctrl = if det.abs() < 1e-12 {
            Point::new((pa.x + pb.x) * 0.5, (pa.y + pb.y) * 0.5)
        } else {
            let s = ((pb.x - pa.x) * db.1 - (pb.y - pa.y) * db.0) / det;
            Point::new(pa.x + da.0 * s, pa.y + da.1 * s)
        };
        bez.quad_to(ctrl, pb);
        ta = tb;
    }
}

pub(super) fn peniko_blend(blend: BlendMode) -> Option<PBlend> {
    // peniko splits blending into a Mix (separable) and a Compose
    // (Porter-Duff). bitras BlendMode is one flat enum; map the
    // separable modes to Mix+SrcOver and the rest to Compose.
    let b = |mix: Mix, compose: Compose| PBlend::new(mix, compose);
    Some(match blend {
        BlendMode::SourceOver => b(Mix::Normal, Compose::SrcOver),
        BlendMode::Src => b(Mix::Normal, Compose::Copy),
        BlendMode::Dst => b(Mix::Normal, Compose::Dest),
        BlendMode::SrcIn => b(Mix::Normal, Compose::SrcIn),
        BlendMode::DstIn => b(Mix::Normal, Compose::DestIn),
        BlendMode::SrcOut => b(Mix::Normal, Compose::SrcOut),
        BlendMode::DstOut => b(Mix::Normal, Compose::DestOut),
        BlendMode::SrcAtop => b(Mix::Normal, Compose::SrcAtop),
        BlendMode::DstAtop => b(Mix::Normal, Compose::DestAtop),
        BlendMode::Xor => b(Mix::Normal, Compose::Xor),
        BlendMode::Plus => b(Mix::Normal, Compose::Plus),
        BlendMode::Multiply => b(Mix::Multiply, Compose::SrcOver),
        BlendMode::Screen => b(Mix::Screen, Compose::SrcOver),
        BlendMode::Overlay => b(Mix::Overlay, Compose::SrcOver),
        BlendMode::Darken => b(Mix::Darken, Compose::SrcOver),
        BlendMode::Lighten => b(Mix::Lighten, Compose::SrcOver),
        BlendMode::ColorDodge => b(Mix::ColorDodge, Compose::SrcOver),
        BlendMode::ColorBurn => b(Mix::ColorBurn, Compose::SrcOver),
        BlendMode::HardLight => b(Mix::HardLight, Compose::SrcOver),
        BlendMode::SoftLight => b(Mix::SoftLight, Compose::SrcOver),
        BlendMode::Difference => b(Mix::Difference, Compose::SrcOver),
        BlendMode::Exclusion => b(Mix::Exclusion, Compose::SrcOver),
        BlendMode::Hue => b(Mix::Hue, Compose::SrcOver),
        BlendMode::Saturation => b(Mix::Saturation, Compose::SrcOver),
        BlendMode::Color => b(Mix::Color, Compose::SrcOver),
        BlendMode::Luminosity => b(Mix::Luminosity, Compose::SrcOver),
        // Arithmetic (k1/k2/k3/k4) has no peniko equivalent.
        BlendMode::Arithmetic { .. } => return None,
    })
}

/// Column-major 4x4 -> kurbo Affine; accepts only the affine subset
/// (z-row/column identity plane, w row (0,0,0,1)).
pub(super) fn affine_from_mat4(m: &[f32; 16]) -> Option<Affine> {
    if m[2] != 0.0
        || m[6] != 0.0
        || m[8] != 0.0
        || m[9] != 0.0
        || m[10] != 1.0
        || m[11] != 0.0
        || m[14] != 0.0
        || m[15] != 1.0
    {
        return None;
    }
    Some(Affine::new([
        m[0] as f64,
        m[1] as f64,
        m[4] as f64,
        m[5] as f64,
        m[12] as f64,
        m[13] as f64,
    ]))
}

type Paint = Brush<vello_cpu::Image, PGradient>;

pub(super) fn vello_color(c: Color) -> Paint {
    let (r, g, b, a) = c.to_rgba8();
    Brush::Solid(AlphaColor::<Srgb>::from_rgba8(r, g, b, a))
}

pub(super) fn kurbo_rect(r: Rect) -> KRect {
    KRect::new(
        r.x as f64,
        r.y as f64,
        (r.x + r.width) as f64,
        (r.y + r.height) as f64,
    )
}

pub(super) fn rounded_path(r: KRect, radii: [f32; 4]) -> BezPath {
    r.to_rounded_rect((
        radii[0] as f64,
        radii[1] as f64,
        radii[2] as f64,
        radii[3] as f64,
    ))
    .to_path(0.25)
}

pub(super) fn has_radius(radii: [f32; 4]) -> bool {
    radii.iter().any(|v| *v > 0.0)
}

pub(super) fn path_to_bez(path: &Path2D) -> Option<BezPath> {
    let mut bez = BezPath::new();
    let mut cur = Point::new(0.0, 0.0);
    let mut start = cur;
    for cmd in &path.commands {
        match *cmd {
            PathCommand::MoveTo(x, y) => {
                cur = Point::new(x as f64, y as f64);
                start = cur;
                bez.move_to(cur);
            }
            PathCommand::LineTo(x, y) => {
                cur = Point::new(x as f64, y as f64);
                bez.line_to(cur);
            }
            PathCommand::QuadTo(cx, cy, x, y) => {
                cur = Point::new(x as f64, y as f64);
                bez.quad_to(Point::new(cx as f64, cy as f64), cur);
            }
            PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                cur = Point::new(x as f64, y as f64);
                bez.curve_to(
                    Point::new(c1x as f64, c1y as f64),
                    Point::new(c2x as f64, c2y as f64),
                    cur,
                );
            }
            PathCommand::Close => {
                bez.close_path();
                cur = start;
            }
            PathCommand::ConicTo(cx, cy, x, y, w) => {
                if !w.is_finite() || w <= 0.0 {
                    return None;
                }
                let end = Point::new(x as f64, y as f64);
                push_conic(
                    &mut bez,
                    cur,
                    Point::new(cx as f64, cy as f64),
                    end,
                    w as f64,
                );
                cur = end;
            }
        }
    }
    Some(bez)
}

pub(super) fn stroke_style(
    width: f32,
    cap_start: StrokeCap,
    cap_end: StrokeCap,
    join: StrokeJoin,
    miter_limit: f32,
    dash: Option<&DashPattern>,
) -> Stroke {
    // peniko/kurbo Stroke supports distinct start/end caps.
    let to_cap = |c: StrokeCap| match c {
        StrokeCap::Butt => Cap::Butt,
        StrokeCap::Round => Cap::Round,
        StrokeCap::Square => Cap::Square,
    };
    Stroke {
        width: if width == 0.0 {
            1.0 // hairline, matching software semantics
        } else {
            width as f64
        },
        join: match join {
            StrokeJoin::Miter => Join::Miter,
            StrokeJoin::Round => Join::Round,
            StrokeJoin::Bevel => Join::Bevel,
        },
        start_cap: to_cap(cap_start),
        end_cap: to_cap(cap_end),
        miter_limit: if miter_limit.is_finite() && miter_limit >= 1.0 {
            miter_limit as f64
        } else {
            4.0
        },
        dash_pattern: dash.map_or_else(Default::default, |d| {
            d.segments().iter().map(|s| *s as f64).collect()
        }),
        dash_offset: dash.map_or(0.0, |d| d.phase() as f64),
    }
}

pub(super) fn vello_gradient(gradient: &Gradient) -> Option<PGradient> {
    if !gradient_supported(gradient) {
        return None;
    }
    let mut stops = gradient
        .stops()
        .iter()
        .map(|s| {
            let (r, g, b, a) = s.color.to_rgba8();
            vello_cpu::peniko::ColorStop {
                offset: s.offset.clamp(0.0, 1.0),
                color: vello_cpu::color::DynamicColor {
                    cs: vello_cpu::color::ColorSpaceTag::Srgb,
                    flags: Default::default(),
                    components: [
                        f32::from(r) / 255.0,
                        f32::from(g) / 255.0,
                        f32::from(b) / 255.0,
                        f32::from(a) / 255.0,
                    ],
                },
            }
        })
        .collect::<Vec<_>>();
    // F-283: Decal (transparent outside [0, 1]) via epsilon-edge
    // stops under Pad extend. Zero-width duplicates lose to
    // peniko's gradient LUT (index 0 belongs to the next range),
    // so the transparent/end stops sit eps inside the domain:
    // t<=0 samples transparent, t>=eps is the true first color.
    if matches!(gradient.spread(), GradientSpread::Decal) {
        const EPS: f32 = 0.002;
        let transparent = |ofs: f32, c: &vello_cpu::peniko::ColorStop| {
            let mut comps = c.color.components;
            comps[3] = 0.0;
            vello_cpu::peniko::ColorStop {
                offset: ofs,
                color: vello_cpu::color::DynamicColor {
                    cs: vello_cpu::color::ColorSpaceTag::Srgb,
                    flags: Default::default(),
                    components: comps,
                },
            }
        };
        let solid_at = |ofs: f32, c: &vello_cpu::peniko::ColorStop| vello_cpu::peniko::ColorStop {
            offset: ofs,
            color: c.color,
        };
        let first = stops[0];
        let last = stops[stops.len() - 1];
        let mut out: Vec<vello_cpu::peniko::ColorStop> = Vec::with_capacity(stops.len() + 4);
        out.push(transparent(0.0, &first));
        out.push(solid_at(EPS, &first));
        for (i, st) in stops.iter().enumerate() {
            // The eps-edge entry already carries the first stop
            // when its own offset falls inside the edge window.
            if i == 0 && first.offset <= EPS {
                continue;
            }
            if i + 1 == stops.len() && last.offset >= 1.0 - EPS {
                continue;
            }
            out.push(*st);
        }
        out.push(solid_at(1.0 - EPS, &last));
        out.push(transparent(1.0, &last));
        stops = out;
    }
    let kind = match gradient {
        Gradient::Linear(g) => {
            vello_cpu::peniko::GradientKind::Linear(vello_cpu::peniko::LinearGradientPosition::new(
                (g.start.0 as f64, g.start.1 as f64),
                (g.end.0 as f64, g.end.1 as f64),
            ))
        }
        Gradient::Radial(g) => {
            let mut pos = vello_cpu::peniko::RadialGradientPosition::new(
                (g.center.0 as f64, g.center.1 as f64),
                g.radius,
            );
            if g.focal_radius > 0.0 {
                pos.start_radius = g.focal_radius;
                pos.start_center = Point::new(g.focal_center.0 as f64, g.focal_center.1 as f64);
            }
            vello_cpu::peniko::GradientKind::Radial(pos)
        }
        Gradient::Sweep(g) => {
            vello_cpu::peniko::GradientKind::Sweep(vello_cpu::peniko::SweepGradientPosition::new(
                (g.center.0 as f64, g.center.1 as f64),
                g.start_angle,
                g.end_angle,
            ))
        }
    };
    let extend = match gradient.spread() {
        // Decal handled by duplicate end stops above.
        GradientSpread::Pad | GradientSpread::Decal => Extend::Pad,
        GradientSpread::Repeat => Extend::Repeat,
        GradientSpread::Reflect => Extend::Reflect,
    };
    let interpolation_cs = match gradient.interp_space() {
        InterpSpace::Srgb => vello_cpu::color::ColorSpaceTag::Srgb,
        InterpSpace::Oklab => vello_cpu::color::ColorSpaceTag::Oklab,
        InterpSpace::Lab => vello_cpu::color::ColorSpaceTag::Lab,
        InterpSpace::Lch => vello_cpu::color::ColorSpaceTag::Lch,
        InterpSpace::Hsl => vello_cpu::color::ColorSpaceTag::Hsl,
        InterpSpace::Hwb => vello_cpu::color::ColorSpaceTag::Hwb,
    };
    Some(vello_cpu::peniko::Gradient {
        kind,
        stops: vello_cpu::peniko::ColorStops(stops.into()),
        extend,
        interpolation_cs,
        interpolation_alpha_space: vello_cpu::peniko::InterpolationAlphaSpace::default(),
        hue_direction: Default::default(),
    })
}

/// Transform a kurbo path by an affine (element-wise map).
pub(super) fn transform_path(path: &BezPath, affine: Affine) -> BezPath {
    let mut out = BezPath::new();
    for el in path.elements() {
        match *el {
            vello_cpu::kurbo::PathEl::MoveTo(p) => out.move_to(affine * p),
            vello_cpu::kurbo::PathEl::LineTo(p) => out.line_to(affine * p),
            vello_cpu::kurbo::PathEl::QuadTo(c, p) => out.quad_to(affine * c, affine * p),
            vello_cpu::kurbo::PathEl::CurveTo(c1, c2, p) => {
                out.curve_to(affine * c1, affine * c2, affine * p)
            }
            vello_cpu::kurbo::PathEl::ClosePath => out.close_path(),
        }
    }
    out
}

/// Fields destructured from a `DrawTextRun`/`DrawTextRunOnPath`
/// command (both arms yield the same tuple; see `translate_text_run`).
pub(super) type TextRunFields<'a> = (
    &'a str,
    Rect,
    &'a FontDescriptor,
    f32,
    Color,
    TextAlign,
    VerticalAlign,
    TextDirection,
    Option<f32>,
    TextWrap,
    f32,
    EllipsizeMode,
    &'a [TextSpan],
    Option<&'a bitras_core::color::Gradient>,
    Option<&'a bitras_core::command::PatternTextFill>,
    bool,
    TextHinting,
    Option<(&'a Path2D, f32, bool)>,
);

pub(super) fn translate_supported(commands: &[RenderCommand]) -> bool {
    for cmd in commands {
        match cmd {
            RenderCommand::FillRect { .. } => {}
            // #37: style-aware shadows (Outer/Inner/Solid) aren't
            // implemented natively; fall back so the software backend
            // applies the coverage semantics.
            RenderCommand::DrawShadow { shadow, .. } => {
                if shadow.style != MaskStyle::Normal {
                    return false;
                }
            }
            RenderCommand::StrokeRect { width, .. } => {
                if !width.is_finite() || *width < 0.0 {
                    // Negative/non-finite stroke width paints
                    // nothing in the software backend; treat as
                    // unsupported so the fallback owns semantics.
                    return false;
                }
            }
            RenderCommand::FillGradient { gradient, .. }
            | RenderCommand::FillGradientTransformed { gradient, .. } => {
                if !gradient_supported(gradient) {
                    return false;
                }
            }
            RenderCommand::FillPath { path, .. } => {
                // F-282/F-295: InverseEvenOdd fills natively as
                // an EvenOdd fill of (viewport rect + path);
                // InverseNonZero captures (NZ coverage inverted).
                if !path_supported(path) {
                    return false;
                }
            }
            RenderCommand::StrokePath { path, stroke } => {
                // F-279: dashed and gradient strokes render
                // natively (kurbo dashing; gradient paint).
                // F-285: non_scaling_stroke is consumed by the
                // batcher (width pre-scaled for scaling strokes,
                // left raw otherwise) -- at command level the flag
                // is ignored by every backend, vello included.
                if !(path_supported(path) && stroke.width.is_finite() && stroke.width >= 0.0)
                    || stroke
                        .gradient
                        .as_ref()
                        .is_some_and(|g| !gradient_supported(g))
                {
                    return false;
                }
            }
            RenderCommand::PushTransform { matrix } => {
                if affine_from_mat4(matrix).is_none() {
                    return false;
                }
            }
            RenderCommand::PopTransform | RenderCommand::ResetClipPath => {}
            RenderCommand::SetClipPath { path, .. } => {
                // F-282/F-290/F-295: NonZero/EvenOdd intersect
                // clips ride push_clip_layer; outside coverage
                // (Intersect+Inverse*, Difference+NonZero/EvenOdd)
                // captures content and multiplies by the inverted
                // coverage (EvenOdd via AABB trick, NonZero via
                // rasterized NZ coverage with inverted alpha);
                // Difference+Inverse* reduces to the plain rule.
                if !path_supported(path) {
                    return false;
                }
            }
            RenderCommand::PushLayer {
                blend,
                blur,
                offset,
                ..
            } => {
                // F-280: layer offsets are native -- recording is
                // pre-shifted by the offset inside the layer and
                // the transform is restored before PopLayer, so
                // the composite lands shifted (feOffset). Plain
                // Gaussian blur layers are native since F-279.
                if !blur.is_finite()
                    || *blur < 0.0
                    || !offset.iter().all(|v| v.is_finite())
                    // F-296: arithmetic blends capture (or fall back).
                    || (peniko_blend(*blend).is_none()
                        && !matches!(blend, BlendMode::Arithmetic { .. }))
                // F-288/F-291/F-292: morphology/convolve/
                // displacement/lighting/turbulence capture onto
                // the CPU at PopLayer (translate).
                {
                    return false;
                }
            }
            RenderCommand::PopLayer => {}
            // F-277/F-299/F-300/F-301: mono outlines, color
            // bitmaps, pattern sampling and SDF bitmaps all
            // render natively.
            RenderCommand::DrawTextRun { .. } => {}
            RenderCommand::DrawTextRunOnPath { path, .. } => {
                if !path_supported(path) {
                    return false;
                }
            }
            // F-298: glass/backdrop via prefix-replay backdrop.
            RenderCommand::DrawGlass {
                rect, blur_radius, ..
            }
            | RenderCommand::BackdropFilter {
                rect, blur_radius, ..
            } => {
                if !rect.x.is_finite()
                    || !rect.y.is_finite()
                    || !rect.width.is_finite()
                    || !rect.height.is_finite()
                    || !blur_radius.is_finite()
                {
                    return false;
                }
            }
            // Lit glass has no vello_cpu evaluation yet: fall back
            // wholesale to the software backend (explicit, documented)
            // rather than painting a legacy tint that would lie.
            RenderCommand::DrawLitGlass { .. } => {
                return false;
            }
            // F-278: raster images render natively (pixmap paint
            // with a per-draw paint transform). Degenerate dest
            // rects / non-finite params fall back wholesale so the
            // software backend owns the drop semantics.
            RenderCommand::DrawImage {
                rect,
                handle,
                opacity,
                rotation,
                uv_rect,
                ..
            } => {
                if !rect.width.is_finite()
                    || !rect.height.is_finite()
                    || rect.width <= 0.0
                    || rect.height <= 0.0
                    || !opacity.is_finite()
                    || !rotation.is_finite()
                    || !uv_rect.iter().all(|v| v.is_finite())
                {
                    return false;
                }
                // #35: a stored image exceeding vello's u16 pixmap extent
                // cannot render natively; fall back instead of silently
                // dropping the draw as a store miss.
                if let Some((iw, ih)) = bitras_core::image_store::get_image_dims(handle.0) {
                    if iw > MAX_DIM || ih > MAX_DIM {
                        return false;
                    }
                }
            }
            // F-284: SVG documents render via the solid-shape
            // mirror of the software painter (gradient/clip/mask
            // carriers are split into commands by the batcher).
            // InverseNonZero fills have no equivalent here.
            RenderCommand::DrawSvg {
                rect,
                document,
                rotation,
            } => {
                if !rotation.is_finite()
                    || !rect.x.is_finite()
                    || !rect.y.is_finite()
                    || !rect.width.is_finite()
                    || !rect.height.is_finite()
                    || svg_doc_unsupported(document)
                {
                    return false;
                }
            }
            // F-286: named surfaces render via swapped
            // per-slot contexts (see translate).
            RenderCommand::PushSurface { .. }
            | RenderCommand::PopSurface
            | RenderCommand::DrawSurface { .. } => {}
            // F-287: mask-capture layers (see translate).
            RenderCommand::PushMask { .. } | RenderCommand::PopMask => {}
            // Custom shaders (v1 scope, see crate docs).
            _ => return false,
        }
    }
    true
}
