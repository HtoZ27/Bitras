//! Per-element dispatch for `walk` (split from
//! `svg_split.rs`, WP-19 pure move).

use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn walk_element(
    el: SvgElement,
    chain: f32,
    ctx: &SplitCtx,
    meta: &DocMeta,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    active: &mut Vec<ActiveClip>,
    el_clip: &Option<crate::svg::SvgClip>,
    el_bbox: Option<Rect>,
    el_local: SvgTransform,
) {
    match el {
        SvgElement::Shape(s) if s.stroke_pattern.is_some() => {
            walk_shape_stroke_pattern(
                s, chain, ctx, meta, chunk, commands, active, el_clip, el_bbox, el_local,
            );
        }
        SvgElement::Shape(s) if s.fill_gradient.is_some() || s.stroke_gradient.is_some() => {
            walk_shape_gradient(
                s, chain, ctx, meta, chunk, commands, active, el_clip, el_bbox, el_local,
            );
        }
        SvgElement::Shape(s) if s.fill_pattern.is_some() => {
            walk_shape_pattern(
                s, chain, ctx, meta, chunk, commands, active, el_clip, el_bbox, el_local,
            );
        }
        SvgElement::Shape(s) if s.clip.is_some() => {
            walk_shape_clipped(
                s, ctx, meta, chunk, commands, active, el_clip, el_bbox, el_local,
            );
        }
        // F-033: a blended solid shape composites through a layer.
        SvgElement::Shape(s)
            if s.mix_blend != crate::scene::BlendMode::SourceOver
                || s.blur.is_some()
                || s.filter_offset.is_some()
                || s.morphology.is_some()
                || s.convolve.is_some()
                || s.turbulence.is_some()
                || s.displacement.is_some()
                || s.filter_chain.is_some() =>
        {
            walk_shape_blended(
                s, ctx, meta, chunk, commands, active, el_clip, el_bbox, el_local,
            );
        }
        SvgElement::Image(img) => {
            flush_chunk(chunk, commands, ctx, meta);
            emit_image(&img, chain, ctx, commands);
        }
        SvgElement::Group(g) => {
            walk_group(
                g, chain, ctx, meta, chunk, commands, active, el_clip, el_bbox, el_local,
            );
        }
        other => chunk.push(other),
    }
}

/// Per-element preamble of `walk` (split out, WP-19 pure
/// move): bake the accumulated transform, resolve
/// mask/local/bbox/clip and open the mask layer when present.
pub(super) fn walk_element_preamble(
    el: &mut SvgElement,
    local: SvgTransform,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    ctx: &SplitCtx,
    meta: &DocMeta,
) -> (
    Option<crate::svg::SvgMask>,
    SvgTransform,
    Option<Rect>,
    Option<crate::svg::SvgClip>,
    Option<crate::svg::SvgFlood>,
) {
    bake_transform(el, local);
    // F-034: a masked element renders into an isolated layer; the
    // mask content renders into the mask surface after it (below,
    // after the match) and multiplies the layer at PopLayer.
    let (el_mask, el_local, el_bbox) = match &el {
        SvgElement::Shape(s) => (
            s.mask.clone(),
            s.transform.unwrap_or_default(),
            s.path.bounding_box(),
        ),
        SvgElement::Group(g) => (
            g.mask.clone(),
            g.transform.unwrap_or_default(),
            elements_bbox(&g.children, g.transform.unwrap_or_default()),
        ),
        _ => (None, SvgTransform::IDENTITY, None),
    };
    if el_mask.is_some() {
        flush_chunk(chunk, commands, ctx, meta);
        commands.push(RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: crate::scene::BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: Default::default(),
        });
    }
    // F-036: feFlood replaces the element paint entirely (the mask
    // layer above, when present, still wraps the flood rect).
    let el_flood = match &el {
        SvgElement::Shape(s) => s.flood.clone(),
        SvgElement::Group(g) => g.flood.clone(),
        _ => None,
    };
    let el_clip = match &el {
        SvgElement::Shape(s) => s.clip.clone(),
        SvgElement::Group(g) => g.clip.clone(),
        _ => None,
    };
    (el_mask, el_local, el_bbox, el_clip, el_flood)
}

/// Mask tail of `walk` (split out, WP-19 pure move):
/// record the mask content into the mask surface and close
/// the mask/layer brackets.
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_mask_tail(
    mask: &crate::svg::SvgMask,
    el_bbox: Option<Rect>,
    el_local: SvgTransform,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    ctx: &SplitCtx,
    meta: &DocMeta,
    active: &[ActiveClip],
) {
    flush_chunk(chunk, commands, ctx, meta);
    commands.push(RenderCommand::PushMask { alpha: mask.alpha });
    let (region, content_tf) = mask_region(mask, el_bbox);
    let mut region_path = Path2D::new();
    region_path.add_rect(region);
    let mapped_region = map_path(ctx, &region_path, el_local);
    commands.push(RenderCommand::SetClipPath {
        path: mapped_region,
        rule: ClipRule::NonZero,
        op: crate::scene::ClipCombine::Intersect,
    });
    let cell_tf = el_local.then(content_tf);
    commands.push(RenderCommand::DrawSvg {
        rect: ctx.cr,
        document: std::sync::Arc::new(SvgDocument {
            elements: vec![SvgElement::Group(crate::svg::SvgGroup {
                children: mask.elements.clone(),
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
            })],
            view_box: meta.0,
            width: meta.1,
            height: meta.2,
            preserve_aspect: meta.3,
        }),
        rotation: ctx.rotation,
    });
    commands.push(RenderCommand::ResetClipPath);
    // R-038: ancestor clips cleared by the reset come back before
    // the mask/layer brackets close.
    push_active_clips(commands, active);
    commands.push(RenderCommand::PopMask);
    commands.push(RenderCommand::PopLayer);
}
/// P6/B4#3: when a filter chain replaces the single-field layer,
/// the shape's own mix-blend and single filter fields would be
/// dropped -- wrap the chain emission in an outer layer carrying
/// them (applied after the chain). Returns true if wrapped.
fn push_blend_wrap(commands: &mut Vec<RenderCommand>, s: &crate::svg::SvgShape) -> bool {
    let wrap = s.mix_blend != crate::scene::BlendMode::SourceOver
        || s.blur.is_some()
        || s.filter_offset.is_some()
        || s.morphology.is_some()
        || s.convolve.is_some()
        || s.turbulence.is_some()
        || s.displacement.is_some();
    if wrap {
        commands.push(RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: s.mix_blend,
            blur: s.blur.map(|sigma| sigma * 2.0).unwrap_or(0.0),
            offset: s.filter_offset.map(|(x, y)| [x, y]).unwrap_or([0.0, 0.0]),
            morphology: s.morphology,
            convolve: s.convolve,
            turbulence: s.turbulence,
            displacement: s.displacement,
            lighting: None,
            mask_style: Default::default(),
        });
    }
    wrap
}

/// B6#13: `stroke="url(#pattern)"` paints the pattern through the
/// stroke outline (the tiny-skia outline-as-fill model, mirroring
/// gradient strokes). The original fill paints underneath first.
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_shape_stroke_pattern(
    s: crate::svg::SvgShape,
    chain: f32,
    ctx: &SplitCtx,
    meta: &DocMeta,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    active: &mut Vec<ActiveClip>,
    el_clip: &Option<crate::svg::SvgClip>,
    el_bbox: Option<Rect>,
    el_local: SvgTransform,
) {
    flush_chunk(chunk, commands, ctx, meta);
    if s.fill.is_some() || s.fill_gradient.is_some() || s.fill_pattern.is_some() {
        let mut under = s.clone();
        under.stroke = None;
        under.stroke_gradient = None;
        under.stroke_pattern = None;
        chunk.push(SvgElement::Shape(under));
        flush_chunk(chunk, commands, ctx, meta);
    }
    let outline = crate::tessellate::stroke_outline_path(
        &s.path,
        s.stroke_width,
        s.line_cap,
        s.line_cap,
        s.line_join,
        s.miter_limit,
        s.dash.as_ref(),
    );
    let mut syn = s.clone();
    syn.path = outline;
    syn.fill = None;
    syn.fill_gradient = None;
    syn.stroke = None;
    syn.stroke_gradient = None;
    syn.fill_pattern = s.stroke_pattern.clone();
    syn.stroke_pattern = None;
    walk_shape_pattern(
        syn, chain, ctx, meta, chunk, commands, active, el_clip, el_bbox, el_local,
    );
}

/// Shape arm of `walk_element` (split out, WP-19 pure move).
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_shape_gradient(
    s: crate::svg::SvgShape,
    chain: f32,
    ctx: &SplitCtx,
    meta: &DocMeta,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    active: &mut Vec<ActiveClip>,
    el_clip: &Option<crate::svg::SvgClip>,
    el_bbox: Option<Rect>,
    el_local: SvgTransform,
) {
    flush_chunk(chunk, commands, ctx, meta);
    // F-033: blended shapes composite through an isolated
    // layer (blend applies to the shape result as a whole).
    let blended = s.mix_blend != crate::scene::BlendMode::SourceOver
        || s.blur.is_some()
        || s.filter_offset.is_some()
        || s.morphology.is_some()
        || s.convolve.is_some()
        || s.turbulence.is_some()
        || s.displacement.is_some()
        || s.filter_chain.is_some();
    if blended && s.filter_chain.is_none() {
        // F-066: chains emit ordered nested layers via
        // emit_with_chain; the combined-fields layer
        // only when no chain.
        commands.push(RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: s.mix_blend,
            blur: s.blur.map(|sigma| sigma * 2.0).unwrap_or(0.0),
            offset: s.filter_offset.map(|(x, y)| [x, y]).unwrap_or([0.0, 0.0]),
            morphology: s.morphology,
            convolve: s.convolve,
            turbulence: s.turbulence,
            displacement: s.displacement,
            lighting: None,
            mask_style: Default::default(),
        });
    }
    match &s.filter_chain {
        Some(fchain) => {
            let wrapped = push_blend_wrap(commands, &s);
            emit_with_chain(
                fchain,
                commands,
                &mut |alpha: bool, c: &mut Vec<RenderCommand>| {
                    let zeroed = if alpha { alpha_zeroed_shape(&s) } else { None };
                    emit_gradient_shape(
                        zeroed.as_ref().unwrap_or(&s),
                        chain,
                        ctx,
                        s.transform.unwrap_or_default(),
                        c,
                        active,
                    );
                },
                Some(&FloodCx {
                    clip: el_clip.as_ref(),
                    bbox: el_bbox,
                    local: el_local,
                    ctx,
                    active,
                }),
            );
            if wrapped {
                commands.push(RenderCommand::PopLayer);
            }
        }
        None => {
            emit_gradient_shape(
                &s,
                chain,
                ctx,
                s.transform.unwrap_or_default(),
                commands,
                active,
            );
            if blended {
                commands.push(RenderCommand::PopLayer);
            }
        }
    }
}

/// Shape arm of `walk_element` (split out, WP-19 pure move).
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_shape_pattern(
    s: crate::svg::SvgShape,
    chain: f32,
    ctx: &SplitCtx,
    meta: &DocMeta,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    active: &mut Vec<ActiveClip>,
    el_clip: &Option<crate::svg::SvgClip>,
    el_bbox: Option<Rect>,
    el_local: SvgTransform,
) {
    flush_chunk(chunk, commands, ctx, meta);
    let blended = s.mix_blend != crate::scene::BlendMode::SourceOver
        || s.blur.is_some()
        || s.filter_offset.is_some()
        || s.morphology.is_some()
        || s.convolve.is_some()
        || s.turbulence.is_some()
        || s.displacement.is_some()
        || s.filter_chain.is_some();
    if blended && s.filter_chain.is_none() {
        // F-066: chains emit ordered nested layers via
        // emit_with_chain; the combined-fields layer
        // only when no chain.
        commands.push(RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: s.mix_blend,
            blur: s.blur.map(|sigma| sigma * 2.0).unwrap_or(0.0),
            offset: s.filter_offset.map(|(x, y)| [x, y]).unwrap_or([0.0, 0.0]),
            morphology: s.morphology,
            convolve: s.convolve,
            turbulence: s.turbulence,
            displacement: s.displacement,
            lighting: None,
            mask_style: Default::default(),
        });
    }
    match &s.filter_chain {
        Some(fchain) => {
            let wrapped = push_blend_wrap(commands, &s);
            emit_with_chain(
                fchain,
                commands,
                &mut |_alpha: bool, c: &mut Vec<RenderCommand>| {
                    // Pattern fills have no RGB-zeroed clone
                    // (texel RGB would leak): SourceAlpha
                    // falls back to the plain pattern draw
                    // (documented).
                    emit_pattern_shape(
                        &s,
                        chain,
                        ctx,
                        meta,
                        s.transform.unwrap_or_default(),
                        c,
                        active,
                    );
                },
                Some(&FloodCx {
                    clip: el_clip.as_ref(),
                    bbox: el_bbox,
                    local: el_local,
                    ctx,
                    active,
                }),
            );
            if wrapped {
                commands.push(RenderCommand::PopLayer);
            }
        }
        None => {
            emit_pattern_shape(
                &s,
                chain,
                ctx,
                meta,
                s.transform.unwrap_or_default(),
                commands,
                active,
            );
            if blended {
                commands.push(RenderCommand::PopLayer);
            }
        }
    }
}

/// Shape arm of `walk_element` (split out, WP-19 pure move).
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_shape_clipped(
    s: crate::svg::SvgShape,
    ctx: &SplitCtx,
    meta: &DocMeta,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    active: &mut Vec<ActiveClip>,
    el_clip: &Option<crate::svg::SvgClip>,
    el_bbox: Option<Rect>,
    el_local: SvgTransform,
) {
    flush_chunk(chunk, commands, ctx, meta);
    let blended = s.mix_blend != crate::scene::BlendMode::SourceOver
        || s.blur.is_some()
        || s.filter_offset.is_some()
        || s.morphology.is_some()
        || s.convolve.is_some()
        || s.turbulence.is_some()
        || s.displacement.is_some()
        || s.filter_chain.is_some();
    if blended && s.filter_chain.is_none() {
        // F-066: chains emit ordered nested layers via
        // emit_with_chain; the combined-fields layer
        // only when no chain.
        commands.push(RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: s.mix_blend,
            blur: s.blur.map(|sigma| sigma * 2.0).unwrap_or(0.0),
            offset: s.filter_offset.map(|(x, y)| [x, y]).unwrap_or([0.0, 0.0]),
            morphology: s.morphology,
            convolve: s.convolve,
            turbulence: s.turbulence,
            displacement: s.displacement,
            lighting: None,
            mask_style: Default::default(),
        });
    }
    match &s.filter_chain {
        Some(fchain) => {
            let wrapped = push_blend_wrap(commands, &s);
            emit_with_chain(
                fchain,
                commands,
                &mut |alpha: bool, c: &mut Vec<RenderCommand>| {
                    let zeroed = if alpha { alpha_zeroed_shape(&s) } else { None };
                    emit_clipped_shape(zeroed.as_ref().unwrap_or(&s), ctx, meta, active, c);
                },
                Some(&FloodCx {
                    clip: el_clip.as_ref(),
                    bbox: el_bbox,
                    local: el_local,
                    ctx,
                    active,
                }),
            );
            if wrapped {
                commands.push(RenderCommand::PopLayer);
            }
        }
        None => {
            emit_clipped_shape(&s, ctx, meta, active, commands);
            if blended {
                commands.push(RenderCommand::PopLayer);
            }
        }
    }
}

/// Shape arm of `walk_element` (split out, WP-19 pure move).
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_shape_blended(
    s: crate::svg::SvgShape,
    ctx: &SplitCtx,
    meta: &DocMeta,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    active: &mut Vec<ActiveClip>,
    el_clip: &Option<crate::svg::SvgClip>,
    el_bbox: Option<Rect>,
    el_local: SvgTransform,
) {
    flush_chunk(chunk, commands, ctx, meta);
    match &s.filter_chain {
        Some(fchain) => {
            let wrapped = push_blend_wrap(commands, &s);
            emit_with_chain(
                fchain,
                commands,
                &mut |alpha: bool, c: &mut Vec<RenderCommand>| {
                    let shape = if alpha {
                        alpha_zeroed_shape(&s).unwrap_or_else(|| s.clone())
                    } else {
                        s.clone()
                    };
                    chunk.push(SvgElement::Shape(shape));
                    flush_chunk(chunk, c, ctx, meta);
                },
                Some(&FloodCx {
                    clip: el_clip.as_ref(),
                    bbox: el_bbox,
                    local: el_local,
                    ctx,
                    active,
                }),
            );
            if wrapped {
                commands.push(RenderCommand::PopLayer);
            }
        }
        None => {
            commands.push(RenderCommand::PushLayer {
                rect: None,
                opacity: 1.0,
                blend: s.mix_blend,
                blur: s.blur.map(|sigma| sigma * 2.0).unwrap_or(0.0),
                offset: s.filter_offset.map(|(x, y)| [x, y]).unwrap_or([0.0, 0.0]),
                morphology: s.morphology,
                convolve: s.convolve,
                turbulence: s.turbulence,
                displacement: s.displacement,
                lighting: None,
                mask_style: Default::default(),
            });
            chunk.push(SvgElement::Shape(s));
            flush_chunk(chunk, commands, ctx, meta);
            commands.push(RenderCommand::PopLayer);
        }
    }
}

/// Group arm of `walk_element` (split out, WP-19 pure move).
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_group(
    g: crate::svg::SvgGroup,
    chain: f32,
    ctx: &SplitCtx,
    meta: &DocMeta,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    active: &mut Vec<ActiveClip>,
    el_clip: &Option<crate::svg::SvgClip>,
    el_bbox: Option<Rect>,
    el_local: SvgTransform,
) {
    let child_local = g.transform.unwrap_or_default();
    let clip = g.clip.clone();
    // F-032 (#33) / F-033 (#30): translucent or blended
    // groups dissolve into an isolated layer
    // (PushLayer/PopLayer) instead of distributing their
    // alpha into every child paint.
    let layer = g
        .opacity
        .filter(|o| *o < 1.0)
        .map(|opacity| (opacity, g.mix_blend))
        .or_else(|| {
            (g.mix_blend != crate::scene::BlendMode::SourceOver).then_some((1.0, g.mix_blend))
        })
        .map(|(opacity, blend)| (opacity, blend, 0.0f32))
        .or_else(|| {
            g.blur
                .map(|sigma| (1.0, crate::scene::BlendMode::SourceOver, sigma * 2.0))
        })
        .map(|(opacity, blend, blur)| match g.blur {
            Some(sigma) if blur == 0.0 => (opacity, blend, sigma * 2.0),
            _ => (opacity, blend, blur),
        })
        .map(|(opacity, blend, blur)| (opacity, blend, blur, g.filter_offset.unwrap_or((0.0, 0.0))))
        .or_else(|| {
            g.filter_offset
                .map(|(dx, dy)| (1.0, crate::scene::BlendMode::SourceOver, 0.0, (dx, dy)))
        })
        .or_else(|| {
            g.morphology
                .map(|_| (1.0, crate::scene::BlendMode::SourceOver, 0.0, (0.0, 0.0)))
        })
        .or_else(|| {
            g.convolve
                .map(|_| (1.0, crate::scene::BlendMode::SourceOver, 0.0, (0.0, 0.0)))
        })
        .or_else(|| {
            g.turbulence
                .map(|_| (1.0, crate::scene::BlendMode::SourceOver, 0.0, (0.0, 0.0)))
        })
        .or_else(|| {
            g.displacement
                .map(|_| (1.0, crate::scene::BlendMode::SourceOver, 0.0, (0.0, 0.0)))
        })
        .or_else(|| {
            g.filter_chain
                .as_ref()
                .map(|_| (1.0, crate::scene::BlendMode::SourceOver, 0.0, (0.0, 0.0)))
        })
        .map(|(opacity, blend, blur, offset)| {
            (
                opacity,
                blend,
                blur,
                offset,
                g.morphology,
                g.convolve,
                g.turbulence,
                g.displacement,
            )
        });
    if clip.is_some() || layer.is_some() || g.children.iter().any(element_needs_split) {
        flush_chunk(chunk, commands, ctx, meta);
        // F-022: bracket the dissolved children with the
        // group's mapped clip; `active` restores it after any
        // nested emission whose ResetClipPath cleared it.
        let pushed = match &clip {
            Some(c) => {
                let bb = if c.object_bounding_box {
                    elements_bbox(&g.children, child_local)
                } else {
                    None
                };
                match map_clip(ctx, c, bb, child_local) {
                    Some(mapped) => {
                        commands.push(RenderCommand::SetClipPath {
                            path: mapped.clone(),
                            rule: ClipRule::NonZero,
                            op: crate::scene::ClipCombine::Intersect,
                        });
                        active.push((mapped, ClipRule::NonZero));
                        true
                    }
                    None => false,
                }
            }
            None => false,
        };
        // F-066/F-106: group layer (opacity/blend) stays;
        // the named graph nests inside it via
        // emit_with_chain (children redrawn per expansion).
        if g.filter_chain.is_some() {
            commands.push(RenderCommand::PushLayer {
                rect: None,
                opacity: layer.map(|l| l.0).unwrap_or(1.0),
                blend: layer
                    .map(|l| l.1)
                    .unwrap_or(crate::scene::BlendMode::SourceOver),
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: Default::default(),
            });
        } else if let Some((
            opacity,
            blend,
            blur,
            offset,
            morphology,
            convolve,
            turbulence,
            displacement,
        )) = layer
        {
            commands.push(RenderCommand::PushLayer {
                rect: None,
                opacity,
                blend,
                blur,
                offset: [offset.0, offset.1],
                morphology,
                convolve,
                turbulence,
                displacement,
                lighting: None,
                mask_style: Default::default(),
            });
        }
        // With a layer, the group alpha applies once at
        // composite time, so children bake with chain 1.0
        // (ancestors' baked alpha is already in them).
        let inner = if layer.is_some() {
            1.0
        } else {
            SvgDocument::inherited_group_alpha(chain, g.opacity)
        };
        let mut dissolved = g.children;
        for child in dissolved.iter_mut() {
            bake_chain_opacity(child, inner);
        }
        if let Some(chain) = &g.filter_chain {
            let alpha_dissolved: Option<Vec<SvgElement>> =
                dissolved.iter().map(alpha_zeroed_element).collect();
            // Snapshot: the draw closure captures `active`
            // mutably, so FloodCx cannot borrow it (F-116).
            let active_snapshot: Vec<ActiveClip> = active.clone();
            emit_with_chain(
                chain,
                commands,
                &mut |alpha: bool, c: &mut Vec<RenderCommand>| {
                    let src = if alpha {
                        alpha_dissolved.as_ref().unwrap_or(&dissolved)
                    } else {
                        &dissolved
                    };
                    walk(src.clone(), 1.0, ctx, meta, child_local, chunk, c, active);
                    flush_chunk(chunk, c, ctx, meta);
                },
                Some(&FloodCx {
                    clip: el_clip.as_ref(),
                    bbox: el_bbox,
                    local: el_local,
                    ctx,
                    active: &active_snapshot,
                }),
            );
        } else {
            walk(
                dissolved,
                1.0,
                ctx,
                meta,
                child_local,
                chunk,
                commands,
                active,
            );
        }
        if pushed || layer.is_some() {
            // Flush before closing brackets: chunked children
            // must land inside the clip/layer window.
            flush_chunk(chunk, commands, ctx, meta);
            if g.filter_chain.is_some() || layer.is_some() {
                commands.push(RenderCommand::PopLayer);
            }
            if pushed {
                active.pop();
                commands.push(RenderCommand::ResetClipPath);
                push_active_clips(commands, active);
            }
        }
    } else {
        chunk.push(SvgElement::Group(g));
    }
}
