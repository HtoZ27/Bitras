//! SVG document translation for `VelloCpuBackend`
//! (split from `lib.rs`, WP-19 pure move).

use super::*;

pub(super) fn svg_affine(t: SvgTransform) -> Affine {
    Affine::new([
        t.a as f64, t.b as f64, t.c as f64, t.d as f64, t.e as f64, t.f as f64,
    ])
}

/// True when any shape needs InverseNonZero fill handling (no
/// vello equivalent in the solid-shape SVG mirror, F-284).
pub(super) fn svg_doc_unsupported(document: &SvgDocument) -> bool {
    fn walk(elems: &[SvgElement]) -> bool {
        elems.iter().any(|e| match e {
            SvgElement::Shape(sh) => matches!(sh.fill_rule, ClipRule::InverseNonZero),
            SvgElement::Group(g) => walk(&g.children),
            SvgElement::Text(_) | SvgElement::Image(_) => false,
        })
    }
    walk(&document.elements)
}

/// Software-painter alpha combine (exact integer math, F-284).
pub(super) fn svg_paint_color(c: Color, opacity: f32, parent_alpha: f32) -> Color {
    let (r, g, b, a) = c.to_rgba8();
    let alpha = (opacity * parent_alpha).clamp(0.0, 1.0) * 255.0;
    let combined = (u16::from(a) * alpha as u16 / 255) as u8;
    Color::rgba(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        f32::from(combined) / 255.0,
    )
}

/// F-282/F-284 shared: paint `bez` inverted-evenodd by EvenOdd-
/// filling (user-space viewport AABB + path).
/// User-space AABB of the device viewport (F-295 helper shared
/// by the inverse-fill paths).
pub(super) fn viewport_aabb_path(ctx: &RenderContext) -> Option<BezPath> {
    let t = ctx.transform().as_coeffs();
    if (t[0] * t[3] - t[2] * t[1]).abs() < 1e-12 {
        return None;
    }
    let inv = ctx.transform().inverse();
    let (vw, vh) = (ctx.width() as f64, ctx.height() as f64);
    let corners = [
        inv * Point::new(0.0, 0.0),
        inv * Point::new(vw, 0.0),
        inv * Point::new(0.0, vh),
        inv * Point::new(vw, vh),
    ];
    let mut combined = KRect::new(corners[0].x, corners[0].y, corners[0].x, corners[0].y);
    for pt in &corners[1..] {
        combined = combined.union(KRect::new(pt.x, pt.y, pt.x, pt.y));
    }
    let mut filled = BezPath::new();
    filled.move_to(Point::new(combined.x0, combined.y0));
    filled.line_to(Point::new(combined.x1, combined.y0));
    filled.line_to(Point::new(combined.x1, combined.y1));
    filled.line_to(Point::new(combined.x0, combined.y1));
    filled.close_path();
    Some(filled)
}

pub(super) fn fill_inverse_evenodd(ctx: &mut RenderContext, bez: &BezPath, color: Color) -> bool {
    let Some(mut filled) = viewport_aabb_path(ctx) else {
        return false;
    };
    filled.extend(bez.elements().iter().copied());
    ctx.set_paint(vello_color(color));
    ctx.set_fill_rule(Fill::EvenOdd);
    ctx.fill_path(&filled);
    ctx.set_fill_rule(Fill::NonZero);
    true
}

/// F-295: rasterize NonZero coverage of `bez` (white fill) into
/// the pooled mask pixmap under the inherited transform. The
/// caller owns context swapping (mask ctx in, outer restored).
pub(super) fn rasterize_nz_coverage(
    ctx: &mut RenderContext,
    bez: &BezPath,
    pm_pool: &mut Vec<Arc<Pixmap>>,
    resources: &mut Resources,
) -> Arc<Pixmap> {
    ctx.set_paint(vello_color(Color::rgba(1.0, 1.0, 1.0, 1.0)));
    ctx.set_fill_rule(Fill::NonZero);
    ctx.fill_path(bez);
    ctx.set_fill_rule(Fill::NonZero);
    rasterize_to_arc(ctx, pm_pool, resources)
}

/// Invert the alpha channel of a coverage pixmap in place
/// (F-295 outside-NonZero coverage; only alpha is consumed).
pub(super) fn invert_pm_alpha(pm: &mut Pixmap) {
    for px in pm.data_as_u8_slice_mut().as_chunks_mut::<4>().0.iter_mut() {
        px[3] = 255 - px[3];
    }
}

/// F-284: mirror of the software backend's `render_svg_element`
/// (solid fills/strokes, group transform+alpha accumulation;
/// Text/Image are split into their own commands by the batcher,
/// gradient/clip/mask/filter carriers likewise -- those fields
/// are ignored here exactly as the software painter ignores them).
pub(super) fn draw_svg_element(
    ctx: &mut RenderContext,
    elem: &SvgElement,
    base: Affine,
    parent_alpha: f32,
    local: SvgTransform,
) -> bool {
    match elem {
        SvgElement::Shape(shape) => {
            let Some(bez) = path_to_bez(&shape.path) else {
                return false;
            };
            if bez.is_empty() {
                return true;
            }
            let effective = local.then(shape.transform.unwrap_or_default());
            ctx.set_transform(base * svg_affine(effective));
            // Degenerate fills (sub-0.5px, mirroring software)
            // paint nothing; the stroke below still applies.
            let bounds = bez.bounding_box();
            let fill_viable = bounds.width() >= 0.5 && bounds.height() >= 0.5;
            if let Some(fill) = shape.fill.filter(|_| fill_viable) {
                let color = svg_paint_color(fill, shape.fill_opacity, parent_alpha);
                if matches!(shape.fill_rule, ClipRule::InverseEvenOdd) {
                    if !fill_inverse_evenodd(ctx, &bez, color) {
                        return false;
                    }
                } else {
                    ctx.set_paint(vello_color(color));
                    ctx.set_fill_rule(match shape.fill_rule {
                        ClipRule::EvenOdd | ClipRule::InverseEvenOdd => Fill::EvenOdd,
                        _ => Fill::NonZero,
                    });
                    ctx.fill_path(&bez);
                    ctx.set_fill_rule(Fill::NonZero);
                }
            }
            if let Some(stroke_color) = shape.stroke {
                let color = svg_paint_color(stroke_color, shape.stroke_opacity, parent_alpha);
                // F-029 mirror: counter-scale width/dash by the
                // device transform's average scale.
                let (eff_width, eff_dash) = if shape.non_scaling_stroke {
                    let t = ctx.transform().as_coeffs();
                    let s = (t[0] * t[3] - t[2] * t[1]).abs().sqrt();
                    if s > 1e-6 && s.is_finite() {
                        (
                            shape.stroke_width / s as f32,
                            shape.dash.as_ref().map(|d| d.scaled(1.0 / s as f32)),
                        )
                    } else {
                        (shape.stroke_width, shape.dash.clone())
                    }
                } else {
                    (shape.stroke_width, shape.dash.clone())
                };
                ctx.set_paint(vello_color(color));
                ctx.set_stroke(stroke_style(
                    eff_width,
                    shape.line_cap,
                    shape.line_cap,
                    shape.line_join,
                    shape.miter_limit,
                    eff_dash.as_ref(),
                ));
                ctx.stroke_path(&bez);
            }
            true
        }
        SvgElement::Group(group) => {
            let child_transform = local.then(group.transform.unwrap_or_default());
            let child_alpha = SvgDocument::inherited_group_alpha(parent_alpha, group.opacity);
            for child in &group.children {
                if !draw_svg_element(ctx, child, base, child_alpha, child_transform) {
                    return false;
                }
            }
            true
        }
        SvgElement::Image(_) | SvgElement::Text(_) => true,
    }
}

/// F-284: render one `DrawSvg` command (fit + rotation about the
/// rect center, mirroring the software dest mapping).
///
/// WP-04 root clip: content is clipped to the destination rect
/// (rotated when the backend actually applies rotation), so
/// elements overflowing the viewBox cannot paint outside it. The
/// clip layer is pushed/popped around the whole element walk, so
/// surrounding command layers are unaffected.
pub(super) fn translate_svg(
    ctx: &mut RenderContext,
    rect: Rect,
    document: &SvgDocument,
    rotation: f32,
) -> bool {
    let effective_rotation = if cfg!(feature = "svg-color-rotation") && rotation.is_finite() {
        rotation
    } else {
        0.0
    };
    let clip = svg_destination_clip(&rect, effective_rotation);
    match clip {
        Some(bez) => {
            ctx.push_clip_layer(&bez);
            let ok = translate_svg_inner(ctx, rect, document, rotation);
            ctx.pop_layer();
            ok
        }
        None => translate_svg_inner(ctx, rect, document, rotation),
    }
}

/// Destination-rect clip path (corners rotated about the rect
/// center when `rotation != 0`), or `None` for degenerate rects.
pub(super) fn svg_destination_clip(rect: &Rect, rotation: f32) -> Option<BezPath> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width < 0.0
        || rect.height < 0.0
    {
        return None;
    }
    let (sin, cos) = if rotation != 0.0 {
        rotation.sin_cos()
    } else {
        (0.0, 1.0)
    };
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + rect.height * 0.5;
    let mut path = Path2D::new();
    let corners = [
        (rect.x, rect.y),
        (rect.x + rect.width, rect.y),
        (rect.x + rect.width, rect.y + rect.height),
        (rect.x, rect.y + rect.height),
    ];
    for (i, &(x, y)) in corners.iter().enumerate() {
        let (dx, dy) = (x - cx, y - cy);
        let (rx, ry) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
        if i == 0 {
            path.move_to(rx, ry);
        } else {
            path.line_to(rx, ry);
        }
    }
    path.close();
    path_to_bez(&path)
}

pub(super) fn translate_svg_inner(
    ctx: &mut RenderContext,
    rect: Rect,
    document: &SvgDocument,
    rotation: f32,
) -> bool {
    let Some(fit) = document.fit_to_rect(&rect) else {
        return true; // degenerate fit paints nothing (software parity)
    };
    let (vb_x, vb_y, _, _) = document.viewport();
    let fit_affine = Affine::new([
        fit.scale_x as f64,
        0.0,
        0.0,
        fit.scale_y as f64,
        (fit.offset_x - vb_x * fit.scale_x) as f64,
        (fit.offset_y - vb_y * fit.scale_y) as f64,
    ]);
    let prev = *ctx.transform();
    let mut base = prev * fit_affine;
    // Match the software backend: geometric SVG rotation is gated by
    // `svg-color-rotation` (the batcher also zeroes it when the
    // feature is off, for split documents).
    if cfg!(feature = "svg-color-rotation") && rotation.is_finite() && rotation != 0.0 {
        let cx = rect.x as f64 + rect.width as f64 * 0.5;
        let cy = rect.y as f64 + rect.height as f64 * 0.5;
        let rot = Affine::translate((cx, cy))
            * Affine::rotate(rotation as f64)
            * Affine::translate((-cx, -cy));
        base = prev * rot * fit_affine;
    }
    let mut ok = true;
    for elem in &document.elements {
        if !draw_svg_element(ctx, elem, base, 1.0, SvgTransform::IDENTITY) {
            ok = false;
            break;
        }
    }
    ctx.set_transform(prev);
    ok
}
