//! Pattern/image/gradient shape emission (split from
//! `svg_split.rs`, WP-19 pure move).

use super::*;

/// Emit a pattern-filled shape (F-025): clip to the shape (intersected
/// with any `clip-path`), then paint tiled clones of the pattern content
/// as one DrawSvg chunk. Tile geometry (origin/size) is computed in the
/// shape's user space; `local` (the baked transform) carries it to
/// device space through the chunk groups exactly like the shape itself.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_pattern_shape(
    shape: &crate::svg::SvgShape,
    chain: f32,
    ctx: &SplitCtx,
    meta: &DocMeta,
    local: SvgTransform,
    commands: &mut Vec<RenderCommand>,
    active: &[ActiveClip],
) {
    let Some(pat) = &shape.fill_pattern else {
        return;
    };
    let Some(svg_bb) = shape.path.bounding_box() else {
        return;
    };
    if svg_bb.width <= 0.0 || svg_bb.height <= 0.0 {
        return;
    }
    let (tile_w, tile_h) = if pat.object_bounding_box {
        (pat.width * svg_bb.width, pat.height * svg_bb.height)
    } else {
        (pat.width, pat.height)
    };
    if !tile_w.is_finite()
        || !tile_h.is_finite()
        || tile_w <= 0.0
        || tile_h <= 0.0
        || pat.elements.is_empty()
    {
        return;
    }
    let (ox, oy) = if pat.object_bounding_box {
        (
            svg_bb.x + pat.x * svg_bb.width,
            svg_bb.y + pat.y * svg_bb.height,
        )
    } else {
        (pat.x, pat.y)
    };
    let content_scale = if pat.content_object_bounding_box {
        SvgTransform::scale(svg_bb.width, svg_bb.height)
    } else {
        SvgTransform::IDENTITY
    };
    let pat_tf = pat.transform.unwrap_or_default();

    let i0 = ((svg_bb.x - ox) / tile_w).floor();
    let i1 = ((svg_bb.x + svg_bb.width - ox) / tile_w).ceil();
    let j0 = ((svg_bb.y - oy) / tile_h).floor();
    let j1 = ((svg_bb.y + svg_bb.height - oy) / tile_h).ceil();
    let mut cells: Vec<SvgElement> = Vec::new();
    'cells: for j in 0..(j1 - j0) as i64 {
        for i in 0..(i1 - i0) as i64 {
            if cells.len() >= MAX_PATTERN_CELLS {
                break 'cells;
            }
            let cell_tf = local
                .then(SvgTransform::translate(
                    ox + (i0 + i as f32) * tile_w,
                    oy + (j0 + j as f32) * tile_h,
                ))
                .then(pat_tf)
                .then(content_scale);
            cells.push(SvgElement::Group(crate::svg::SvgGroup {
                children: pat.elements.clone(),
                opacity: None,
                transform: (!cell_tf.is_identity()).then_some(cell_tf),
                clip: None,
                mask: None,
                flood: None,
                filter_offset: None,
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                filter_chain: None,
                blur: None,
                mix_blend: crate::scene::BlendMode::SourceOver,
            }));
        }
    }
    if cells.is_empty() {
        return;
    }
    let doc_elements = vec![SvgElement::Group(crate::svg::SvgGroup {
        children: cells,
        opacity: Some((shape.fill_opacity * chain).clamp(0.0, 1.0)),
        transform: None,
        clip: None,
        mask: None,
        flood: None,
        filter_offset: None,
        morphology: None,
        convolve: None,
        turbulence: None,
        displacement: None,
        filter_chain: None,
        blur: None,
        mix_blend: crate::scene::BlendMode::SourceOver,
    })];

    let clip_path = map_path(ctx, &shape.path, local);
    let shape_clip = shape
        .clip
        .as_ref()
        .and_then(|c| map_clip(ctx, c, Some(svg_bb), local));
    if let Some(sc) = &shape_clip {
        commands.push(RenderCommand::SetClipPath {
            path: sc.clone(),
            rule: ClipRule::NonZero,
            op: crate::scene::ClipCombine::Intersect,
        });
    }
    commands.push(RenderCommand::SetClipPath {
        path: clip_path.clone(),
        rule: shape.fill_rule,
        op: crate::scene::ClipCombine::Intersect,
    });
    commands.push(RenderCommand::DrawSvg {
        rect: ctx.cr,
        document: std::sync::Arc::new(SvgDocument {
            elements: doc_elements,
            view_box: meta.0,
            width: meta.1,
            height: meta.2,
            preserve_aspect: meta.3,
        }),
        rotation: ctx.rotation,
    });
    commands.push(RenderCommand::ResetClipPath);
    push_active_clips(commands, active);
    if let Some(stroke) = shape.stroke {
        if let Some(sc) = &shape_clip {
            commands.push(RenderCommand::SetClipPath {
                path: sc.clone(),
                rule: ClipRule::NonZero,
                op: crate::scene::ClipCombine::Intersect,
            });
        }
        let a = (stroke.a * shape.stroke_opacity * chain).clamp(0.0, 1.0);
        // F-029 (#72): non-scaling-stroke keeps device-pixel width.
        let stroke_scale = if shape.non_scaling_stroke {
            1.0
        } else {
            ((ctx.sx + ctx.sy) * 0.5) * local.scale_factor()
        };
        commands.push(RenderCommand::StrokePath {
            path: clip_path,
            stroke: crate::scene::PathStroke {
                gradient: None,
                color: Color::rgba(stroke.r, stroke.g, stroke.b, a),
                width: shape.stroke_width * stroke_scale,
                cap_start: shape.line_cap,
                cap_end: shape.line_cap,
                join: shape.line_join,
                miter_limit: shape.miter_limit,
                dash: shape.dash.as_ref().map(|d| d.scaled(stroke_scale)),
                non_scaling_stroke: shape.non_scaling_stroke,
            },
        });
        if shape_clip.is_some() {
            commands.push(RenderCommand::ResetClipPath);
            push_active_clips(commands, active);
        }
    }
}

/// Emit a decoded `<image>` as a `DrawImage` into its preserveAspectRatio
/// fit inside the mapped element rect (F-023). Still-encoded images (the
/// embedding app never decoded them) and evicted handles paint nothing.
pub(super) fn emit_image(
    img: &crate::svg::SvgImage,
    chain: f32,
    ctx: &SplitCtx,
    commands: &mut Vec<RenderCommand>,
) {
    let crate::svg::SvgImageSource::Decoded(handle) = &img.source else {
        return;
    };
    let local = img.transform.unwrap_or_default();
    let mut rect_path = Path2D::new();
    rect_path.add_rect(img.rect);
    let Some(dest) = map_path(ctx, &rect_path, local).bounding_box() else {
        return;
    };
    if dest.width <= 0.0 || dest.height <= 0.0 {
        return;
    }
    let fitted = match crate::image_store::get_image_dims(handle.0) {
        Some((iw, ih)) if iw > 0 && ih > 0 => {
            match img.preserve_aspect.fit(&dest, iw as f32, ih as f32) {
                Some(fit) => Rect::new(
                    fit.offset_x,
                    fit.offset_y,
                    iw as f32 * fit.scale_x,
                    ih as f32 * fit.scale_y,
                ),
                None => dest,
            }
        }
        _ => dest,
    };
    commands.push(RenderCommand::draw_image(
        fitted,
        *handle,
        (img.opacity * chain).clamp(0.0, 1.0),
    ));
}

/// Emit a clip-carrying solid shape: mapped clip, one-element DrawSvg
/// chunk, reset, then restore any outer group clips (F-022).
pub(super) fn emit_clipped_shape(
    shape: &crate::svg::SvgShape,
    ctx: &SplitCtx,
    meta: &DocMeta,
    active: &[ActiveClip],
    commands: &mut Vec<RenderCommand>,
) {
    let Some(clip) = &shape.clip else { return };
    let local = shape.transform.unwrap_or_default();
    let Some(mapped) = map_clip(ctx, clip, shape.path.bounding_box(), local) else {
        return;
    };
    commands.push(RenderCommand::SetClipPath {
        path: mapped,
        rule: ClipRule::NonZero,
        op: crate::scene::ClipCombine::Intersect,
    });
    commands.push(RenderCommand::DrawSvg {
        rect: ctx.cr,
        document: std::sync::Arc::new(SvgDocument {
            elements: vec![SvgElement::Shape(shape.clone())],
            view_box: meta.0,
            width: meta.1,
            height: meta.2,
            preserve_aspect: meta.3,
        }),
        rotation: ctx.rotation,
    });
    commands.push(RenderCommand::ResetClipPath);
    push_active_clips(commands, active);
}

/// Fold a dissolved group's transform into an element's own transform so a
/// chunk emitted later -- without that group in its tree -- keeps placement.
pub(super) fn bake_transform(element: &mut SvgElement, local: SvgTransform) {
    if local.is_identity() {
        return;
    }
    match element {
        SvgElement::Shape(s) => {
            s.transform = Some(local.then(s.transform.unwrap_or_default()));
        }
        SvgElement::Group(g) => {
            g.transform = Some(local.then(g.transform.unwrap_or_default()));
        }
        #[cfg(feature = "svg-text")]
        SvgElement::Text(t) => {
            t.transform = Some(local.then(t.transform.unwrap_or_default()));
        }
        SvgElement::Image(img) => {
            img.transform = Some(local.then(img.transform.unwrap_or_default()));
        }
        #[cfg(not(feature = "svg-text"))]
        _ => {}
    }
}

pub(super) fn bake_chain_opacity(element: &mut SvgElement, chain: f32) {
    match element {
        SvgElement::Shape(s) => {
            s.fill_opacity *= chain;
            s.stroke_opacity *= chain;
        }
        SvgElement::Group(g) => {
            for child in g.children.iter_mut() {
                bake_chain_opacity(child, chain);
            }
        }
        #[cfg(feature = "svg-text")]
        SvgElement::Text(t) => {
            t.fill_opacity *= chain;
        }
        SvgElement::Image(img) => {
            img.opacity *= chain;
        }
        #[cfg(not(feature = "svg-text"))]
        _ => {}
    }
}

pub(super) fn map_point(ctx: &SplitCtx, x: f32, y: f32, local: SvgTransform) -> (f32, f32) {
    let (x, y) = local.apply(x, y);
    let mut px = ctx.origin_x + (x - ctx.vb_x) * ctx.sx;
    let mut py = ctx.origin_y + (y - ctx.vb_y) * ctx.sy;
    if ctx.do_rotate {
        let (dx, dy) = (px - ctx.cx, py - ctx.cy);
        px = ctx.cx + dx * ctx.cos - dy * ctx.sin;
        py = ctx.cy + dx * ctx.sin + dy * ctx.cos;
    }
    if let Some(m) = &ctx.transform {
        let w = m[3] * px + m[7] * py + m[15];
        let w = if w.abs() < 1e-6 { 1.0 } else { w };
        px = (m[0] * px + m[4] * py + m[12]) / w;
        py = (m[1] * px + m[5] * py + m[13]) / w;
    }
    (px, py)
}

pub(super) fn map_path(ctx: &SplitCtx, path: &Path2D, local: SvgTransform) -> Path2D {
    // B4#4: compose local + viewBox-fit + rotation + node matrix into
    // one transform and reuse the batcher's path mapper, which
    // flattens/clips correctly under perspective instead of bending
    // curves by transforming control points.
    let (la, lb, lc, ld, le, lf) = (local.a, local.b, local.c, local.d, local.e, local.f);
    let local_m: [f32; 16] = [
        la, lb, 0.0, 0.0, lc, ld, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, le, lf, 0.0, 1.0,
    ];
    let fit_m: [f32; 16] = [
        ctx.sx,
        0.0,
        0.0,
        0.0,
        0.0,
        ctx.sy,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        ctx.origin_x - ctx.vb_x * ctx.sx,
        ctx.origin_y - ctx.vb_y * ctx.sy,
        0.0,
        1.0,
    ];
    let mut composed = crate::geometry::mat4_mul(&fit_m, &local_m);
    if ctx.do_rotate {
        let rot_m: [f32; 16] = [
            ctx.cos,
            ctx.sin,
            0.0,
            0.0,
            -ctx.sin,
            ctx.cos,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            ctx.cx - ctx.cx * ctx.cos + ctx.cy * ctx.sin,
            ctx.cy - ctx.cx * ctx.sin - ctx.cy * ctx.cos,
            0.0,
            1.0,
        ];
        composed = crate::geometry::mat4_mul(&rot_m, &composed);
    }
    if let Some(m) = &ctx.transform {
        composed = crate::geometry::mat4_mul(m, &composed);
    }
    super::super::batcher::apply_transform_to_path(path, Some(composed))
}

/// Resolve a fractional (objectBoundingBox) SVG gradient into
/// device space for one paint pass (fill or stroke). `radius_bb`
/// is the already-mapped bounds used to scale radial radii.
pub(super) fn resolve_svg_gradient(
    frac: &crate::color::Gradient,
    shape: &crate::svg::SvgShape,
    ctx: &SplitCtx,
    local: SvgTransform,
    chain: f32,
    opacity: f32,
    radius_bb: &Rect,
) -> Option<crate::color::Gradient> {
    let svg_bb = shape.path.bounding_box()?;
    Some(match frac {
        crate::color::Gradient::Linear(l) => {
            let (sx, sy) = (
                map_frac(ctx, &svg_bb, l.start, local),
                map_frac(ctx, &svg_bb, l.end, local),
            );
            crate::color::Gradient::Linear(crate::color::LinearGradient {
                start: sx,
                end: sy,
                spread: l.spread,
                interp: l.interp,
                stops: tinted_stops(&l.stops, opacity, chain, ctx.tint),
                dither: false,
            })
        }
        crate::color::Gradient::Radial(r) => {
            let (ccx, ccy) = map_frac(ctx, &svg_bb, r.center, local);
            let (fcx, fcy) = map_frac(ctx, &svg_bb, r.focal_center, local);
            // `radius_bb` is already mapped, so the node matrix is
            // included exactly once here (D5 regression test:
            // `test_batch_svg_radial_gradient_scales_once`).
            // B4#10: the device radial is circular, so an elliptical
            // OBB radial approximates with the major-axis radius
            // (exact on square boxes, edge stops clamp elsewhere).
            let radius = r.radius * radius_bb.width.max(radius_bb.height);
            if radius <= 0.0 {
                return None;
            }
            crate::color::Gradient::Radial(crate::color::RadialGradient {
                center: (ccx, ccy),
                radius,
                focal_radius: r.focal_radius * radius_bb.width.max(radius_bb.height),
                focal_center: (fcx, fcy),
                spread: r.spread,
                interp: r.interp,
                stops: tinted_stops(&r.stops, opacity, chain, ctx.tint),
                dither: false,
            })
        }
        crate::color::Gradient::Sweep(_) => {
            // SVG 1.1 defines linear and radial gradients only; a sweep can
            // never reach this path. Fail loudly in debug builds rather than
            // silently substituting a different ramp.
            debug_assert!(false, "SVG gradients cannot be sweeps");
            return None;
        }
    })
}

pub(super) fn emit_gradient_shape(
    shape: &crate::svg::SvgShape,
    chain: f32,
    ctx: &SplitCtx,
    local: SvgTransform,
    commands: &mut Vec<RenderCommand>,
    active: &[ActiveClip],
) {
    let has_fill_grad = shape.fill_gradient.is_some();
    let has_stroke_grad = shape.stroke_gradient.is_some();
    if !has_fill_grad && !has_stroke_grad {
        return;
    }
    let Some(svg_bb) = shape.path.bounding_box() else {
        return;
    };
    if svg_bb.width <= 0.0 || svg_bb.height <= 0.0 {
        return;
    }
    let clip_path = map_path(ctx, &shape.path, local);
    let bb = clip_path.bounding_box().unwrap_or(Rect::new(
        ctx.cr.x,
        ctx.cr.y,
        ctx.cr.width,
        ctx.cr.height,
    ));
    if bb.width <= 0.0 || bb.height <= 0.0 {
        return;
    }
    let fill_gradient = shape.fill_gradient.as_ref().and_then(|frac| {
        resolve_svg_gradient(frac, shape, ctx, local, chain, shape.fill_opacity, &bb)
    });
    // F-022: a `clip-path` on the same shape intersects with the shape
    // clip below (SetClipPath narrows), so the gradient paints only
    // inside shape  cap  clip-path, like a browser.
    let shape_clip = shape
        .clip
        .as_ref()
        .and_then(|c| map_clip(ctx, c, Some(svg_bb), local));
    if let Some(gradient) = fill_gradient {
        if let Some(sc) = &shape_clip {
            commands.push(RenderCommand::SetClipPath {
                path: sc.clone(),
                rule: ClipRule::NonZero,
                op: crate::scene::ClipCombine::Intersect,
            });
        }
        commands.push(RenderCommand::SetClipPath {
            path: clip_path.clone(),
            // D18: an even-odd gradient shape must clip the gradient with the
            // same rule it would use for a solid fill.
            rule: shape.fill_rule,
            op: crate::scene::ClipCombine::Intersect,
        });
        commands.push(RenderCommand::FillGradient {
            rect: bb,
            gradient,
            border_radius: [0.0; 4],
        });
        commands.push(RenderCommand::ResetClipPath);
        // Reset cleared every clip level: restore outer group clips, then
        // the shape's own clip-path for the stroke (strokes are clipped by
        // clip-path too, but not by the fill-shape clip).
        push_active_clips(commands, active);
    } else if let Some(fill) = shape.fill {
        if let Some(sc) = &shape_clip {
            commands.push(RenderCommand::SetClipPath {
                path: sc.clone(),
                rule: ClipRule::NonZero,
                op: crate::scene::ClipCombine::Intersect,
            });
        }
        commands.push(RenderCommand::FillPath {
            path: clip_path.clone(),
            color: Color::rgba(
                fill.r,
                fill.g,
                fill.b,
                (fill.a * shape.fill_opacity * chain).clamp(0.0, 1.0),
            ),
            rule: shape.fill_rule,
        });
        if shape_clip.is_some() {
            commands.push(RenderCommand::ResetClipPath);
            push_active_clips(commands, active);
        }
    }
    // Stroke lengths (width and dash) live in the same scaled space.
    // F-029 (#72): non-scaling-stroke keeps device-pixel width.
    let stroke_scale = if shape.non_scaling_stroke {
        1.0
    } else {
        ((ctx.sx + ctx.sy) * 0.5) * local.scale_factor()
    };
    let mut stroke_painted = false;
    if let Some(frac) = &shape.stroke_gradient {
        // Gradient stroke (tiny-skia pattern): paint the gradient
        // clipped to the stroke outline path. D-5: if resolution fails,
        // fall through to the solid first-stop stroke below instead of
        // dropping the stroke silently.
        let dash_scaled = shape.dash.as_ref().map(|d| d.scaled(stroke_scale));
        let outline = crate::tessellate::stroke_outline_path(
            &clip_path,
            shape.stroke_width * stroke_scale,
            shape.line_cap,
            shape.line_cap,
            shape.line_join,
            shape.miter_limit,
            dash_scaled.as_ref(),
        );
        if let Some(obb) = outline.bounding_box() {
            if let Some(gradient) =
                resolve_svg_gradient(frac, shape, ctx, local, chain, shape.stroke_opacity, &obb)
            {
                if let Some(sc) = &shape_clip {
                    commands.push(RenderCommand::SetClipPath {
                        path: sc.clone(),
                        rule: ClipRule::NonZero,
                        op: crate::scene::ClipCombine::Intersect,
                    });
                }
                commands.push(RenderCommand::SetClipPath {
                    path: outline,
                    rule: ClipRule::NonZero,
                    op: crate::scene::ClipCombine::Intersect,
                });
                commands.push(RenderCommand::FillGradient {
                    rect: obb,
                    gradient,
                    border_radius: [0.0; 4],
                });
                commands.push(RenderCommand::ResetClipPath);
                push_active_clips(commands, active);
                stroke_painted = true;
            }
        }
    }
    if !stroke_painted {
        if let Some(stroke) = shape.stroke {
            let a = (stroke.a * shape.stroke_opacity * chain).clamp(0.0, 1.0);
            if let Some(sc) = &shape_clip {
                commands.push(RenderCommand::SetClipPath {
                    path: sc.clone(),
                    rule: ClipRule::NonZero,
                    op: crate::scene::ClipCombine::Intersect,
                });
            }
            let dash_scaled = shape.dash.as_ref().map(|d| d.scaled(stroke_scale));
            commands.push(RenderCommand::StrokePath {
                path: clip_path,
                stroke: crate::scene::PathStroke {
                    gradient: None,
                    color: Color::rgba(stroke.r, stroke.g, stroke.b, a),
                    width: shape.stroke_width * stroke_scale,
                    cap_start: shape.line_cap,
                    cap_end: shape.line_cap,
                    join: shape.line_join,
                    miter_limit: shape.miter_limit,
                    dash: dash_scaled,
                    non_scaling_stroke: shape.non_scaling_stroke,
                },
            });
            if shape_clip.is_some() {
                commands.push(RenderCommand::ResetClipPath);
                push_active_clips(commands, active);
            }
        }
    }
}

pub(super) fn map_frac(
    ctx: &SplitCtx,
    svg_bb: &Rect,
    frac: (f32, f32),
    local: SvgTransform,
) -> (f32, f32) {
    map_point(
        ctx,
        svg_bb.x + frac.0 * svg_bb.width,
        svg_bb.y + frac.1 * svg_bb.height,
        local,
    )
}

pub(super) fn tinted_stops(
    stops: &[crate::color::GradientStop],
    opacity: f32,
    chain: f32,
    tint: Option<Color>,
) -> Vec<crate::color::GradientStop> {
    stops
        .iter()
        .map(|s| {
            let (r, g, b) = match tint {
                Some(t) => (t.r, t.g, t.b),
                None => (s.color.r, s.color.g, s.color.b),
            };
            let a = (s.color.a * opacity * chain).clamp(0.0, 1.0);
            crate::color::GradientStop {
                offset: s.offset,
                color: Color::rgba(r, g, b, a),
            }
        })
        .collect()
}
