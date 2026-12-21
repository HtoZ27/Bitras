use crate::color::Color;
use crate::command::RenderCommand;
use crate::geometry::{Path2D, PathCommand, Rect};
use crate::scene::ClipRule;
use crate::svg::{SvgClip, SvgDocument, SvgElement, SvgTransform};

/// One active ancestor clip level replayed after `ResetClipPath`
/// clears every backend clip level (B3#1/R-037).
pub(super) type ActiveClip = (Path2D, ClipRule);

type DocMeta = (
    Option<(f32, f32, f32, f32)>,
    Option<f32>,
    Option<f32>,
    crate::svg::PreserveAspectRatio,
);

struct SplitCtx {
    sx: f32,
    sy: f32,
    vb_x: f32,
    vb_y: f32,
    /// Destination position of the viewport origin (letterbox offset).
    origin_x: f32,
    origin_y: f32,
    cr: Rect,
    rotation: f32,
    cos: f32,
    sin: f32,
    do_rotate: bool,
    cx: f32,
    cy: f32,
    tint: Option<Color>,
    /// D5: affine node matrix applied after viewBox -> destination mapping.
    transform: Option<[f32; 16]>,
}

mod chains;
mod walk;

use walk::{walk_element, walk_element_preamble, walk_mask_tail};
mod emit;
mod regions;

use emit::*;

use regions::*;

use chains::{emit_with_chain, FloodCx};

/// Split an SVG document's elements into backend-neutral commands where
/// the shared command model must take over: gradient fills become
/// `FillGradient` meshes and `clip-path` carriers are bracketed with
/// `SetClipPath`/`ResetClipPath` (F-022). Everything else stays in
/// `DrawSvg` chunks for the backends' own SVG painters. (Historical name
/// kept: gradients were the original reason to split.)
pub fn expand_svg_gradients(
    document: &mut SvgDocument,
    cr: &Rect,
    rotation: f32,
    tint: Option<Color>,
    transform: Option<[f32; 16]>,
    commands: &mut Vec<RenderCommand>,
) -> bool {
    if !document.elements.iter().any(element_needs_split) {
        return false;
    }
    let vb = document.view_box.unwrap_or((0.0, 0.0, 100.0, 100.0));
    if vb.2 <= 0.0 || vb.3 <= 0.0 || cr.width <= 0.0 || cr.height <= 0.0 {
        return false;
    }
    // Same preserveAspectRatio mapping (D18) the backends use for the
    // unsplit part of the document; a mismatched fit here would tear a
    // gradient shape away from its siblings.
    let Some(fit) = document.fit_to_rect(cr) else {
        return false;
    };
    let do_rotate = rotation.is_finite() && rotation != 0.0;
    let ctx = SplitCtx {
        sx: fit.scale_x,
        sy: fit.scale_y,
        vb_x: vb.0,
        vb_y: vb.1,
        origin_x: fit.offset_x,
        origin_y: fit.offset_y,
        cr: *cr,
        rotation,
        cos: rotation.cos(),
        sin: rotation.sin(),
        do_rotate,
        cx: cr.x + cr.width * 0.5,
        cy: cr.y + cr.height * 0.5,
        tint,
        transform,
    };
    let meta = (
        document.view_box,
        document.width,
        document.height,
        document.preserve_aspect,
    );
    let mut chunk = Vec::new();
    let elements = std::mem::take(&mut document.elements);
    let mut active: Vec<ActiveClip> = Vec::new();
    walk(
        elements,
        1.0,
        &ctx,
        &meta,
        SvgTransform::IDENTITY,
        &mut chunk,
        commands,
        &mut active,
    );
    flush_chunk(&mut chunk, commands, &ctx, &meta);
    true
}

/// One cached split expansion (F-079, audit #53): the commands
/// produced for one `(document, rect, rotation, transform)`
/// combination. The `Arc` is retained so the allocation (and
/// thus the pointer key) stays live and unique.
struct SvgSplitCacheEntry {
    document: std::sync::Arc<SvgDocument>,
    key: ([u32; 4], u32, [u32; 16], bool),
    commands: Vec<RenderCommand>,
}

thread_local! {
    static SVG_SPLIT_CACHE: std::cell::RefCell<Vec<SvgSplitCacheEntry>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static SVG_SPLIT_HITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Cache hits so far on this thread (F-079; test/diagnostic aid).
#[cfg(test)]
pub(crate) fn svg_split_cache_hits() -> u64 {
    SVG_SPLIT_HITS.with(|h| h.get())
}

/// Cached [`expand_svg_gradients`] (F-079, audit #53): splitting
/// re-tessellates the document every frame; identical
/// `(document, rect, rotation, transform)` expansions replay
/// from a bounded per-thread cache (16 entries, cleared when
/// full). Tint-carrying expansions bypass the cache (the tinted
/// clone's identity differs per call). Returns the same `bool`
/// contract as the uncached expansion.
pub fn expand_svg_cached(
    document: &std::sync::Arc<SvgDocument>,
    cr: &Rect,
    rotation: f32,
    tint: Option<crate::color::Color>,
    transform: Option<[f32; 16]>,
    commands: &mut Vec<RenderCommand>,
) -> bool {
    if !document_needs_split(document) {
        return false;
    }
    let key = (
        [
            cr.x.to_bits(),
            cr.y.to_bits(),
            cr.width.to_bits(),
            cr.height.to_bits(),
        ],
        rotation.to_bits(),
        transform.map_or([0; 16], |m| m.map(f32::to_bits)),
        transform.is_some(),
    );
    if tint.is_none() {
        let hit = SVG_SPLIT_CACHE.with(|c| {
            let mut c = c.borrow_mut();
            let idx = c.iter().position(|e| {
                std::sync::Arc::as_ptr(&e.document) == std::sync::Arc::as_ptr(document)
                    && e.key == key
            })?;
            // B-014: a hit moves to the back so a hot document survives the
            // incremental eviction below.
            let entry = c.remove(idx);
            let commands = entry.commands.clone();
            c.push(entry);
            Some(commands)
        });
        if let Some(cached) = hit {
            SVG_SPLIT_HITS.with(|h| h.set(h.get() + 1));
            commands.extend(cached);
            return true;
        }
    }
    let start = commands.len();
    let mut owned = std::sync::Arc::clone(document);
    let expanded = expand_svg_gradients(
        std::sync::Arc::make_mut(&mut owned),
        cr,
        rotation,
        tint,
        transform,
        commands,
    );
    if expanded && tint.is_none() {
        let entry = SvgSplitCacheEntry {
            document: std::sync::Arc::clone(document),
            key,
            commands: commands[start..].to_vec(),
        };
        SVG_SPLIT_CACHE.with(|c| {
            let mut c = c.borrow_mut();
            while c.len() >= 16 {
                c.remove(0);
            }
            c.push(entry);
        });
    }
    expanded
}

/// True when any element (recursively) needs command-level splitting: a
/// gradient fill or a `clip-path` (F-022).
pub(crate) fn document_needs_split(document: &SvgDocument) -> bool {
    document.elements.iter().any(element_needs_split)
}

/// RGB-zeroed clone for `SourceAlpha` inputs (F-106): same
/// geometry/coverage, paints' RGB forced to 0 (alpha kept),
/// filter fields cleared so the clone draws plain. Returns None
/// for pattern-filled shapes (pattern texel RGB would leak --
/// caller falls back to the plain draw, documented).
fn alpha_zeroed_shape(s: &crate::svg::SvgShape) -> Option<crate::svg::SvgShape> {
    if s.fill_pattern.is_some() {
        return None;
    }
    let mut a = s.clone();
    a.mix_blend = crate::scene::BlendMode::SourceOver;
    a.filter_chain = None;
    a.blur = None;
    a.flood = None;
    a.filter_offset = None;
    a.morphology = None;
    a.convolve = None;
    a.turbulence = None;
    a.displacement = None;
    a.mask = None;
    if let Some(c) = a.fill {
        a.fill = Some(Color::rgba(0.0, 0.0, 0.0, c.a));
    }
    if let Some(c) = a.stroke {
        a.stroke = Some(Color::rgba(0.0, 0.0, 0.0, c.a));
    }
    if let Some(g) = a.fill_gradient.as_mut() {
        g.for_each_stop_mut(|stop| {
            stop.color = Color::rgba(0.0, 0.0, 0.0, stop.color.a);
        });
    }
    if let Some(g) = a.stroke_gradient.as_mut() {
        g.for_each_stop_mut(|stop| {
            stop.color = Color::rgba(0.0, 0.0, 0.0, stop.color.a);
        });
    }
    Some(a)
}

/// Recursive RGB-zeroing for group `SourceAlpha` (F-106).
fn alpha_zeroed_element(el: &crate::svg::SvgElement) -> Option<crate::svg::SvgElement> {
    use crate::svg::SvgElement;
    match el {
        SvgElement::Shape(s) => alpha_zeroed_shape(s).map(SvgElement::Shape),
        SvgElement::Group(g) => {
            let mut children = Vec::with_capacity(g.children.len());
            for child in &g.children {
                children.push(alpha_zeroed_element(child)?);
            }
            let mut ng = g.clone();
            ng.children = children;
            ng.mix_blend = crate::scene::BlendMode::SourceOver;
            ng.filter_chain = None;
            ng.blur = None;
            ng.flood = None;
            ng.filter_offset = None;
            ng.morphology = None;
            ng.convolve = None;
            ng.turbulence = None;
            ng.displacement = None;
            ng.mask = None;
            Some(SvgElement::Group(ng))
        }
        SvgElement::Text(t) => {
            // B4#9: text alpha coverage survives RGB zeroing (fill
            // alpha kept, RGB forced to 0 like shapes).
            let mut nt = t.clone();
            let a = nt.fill.map(|c| c.a).unwrap_or(1.0);
            nt.fill = Some(Color::rgba(0.0, 0.0, 0.0, a));
            Some(SvgElement::Text(nt))
        }
        SvgElement::Image(img) => {
            // B4#9: image alpha (texel alpha x element opacity) is
            // the SourceAlpha signal; RGB is ignored by alpha reads.
            Some(SvgElement::Image(img.clone()))
        }
    }
}

fn element_needs_split(el: &SvgElement) -> bool {
    match el {
        SvgElement::Shape(s) => {
            s.fill_gradient.is_some()
                || s.stroke_gradient.is_some()
                || s.clip.is_some()
                || s.fill_pattern.is_some()
                || s.mask.is_some()
                || s.blur.is_some()
                || s.flood.is_some()
                || s.filter_offset.is_some()
                || s.morphology.is_some()
                || s.convolve.is_some()
                || s.turbulence.is_some()
                || s.displacement.is_some()
                || s.filter_chain.is_some()
                || s.mix_blend != crate::scene::BlendMode::SourceOver
        }
        SvgElement::Group(g) => {
            g.clip.is_some()
                || g.mask.is_some()
                || g.blur.is_some()
                || g.flood.is_some()
                || g.filter_offset.is_some()
                || g.morphology.is_some()
                || g.convolve.is_some()
                || g.turbulence.is_some()
                || g.displacement.is_some()
                || g.filter_chain.is_some()
                || g.opacity.is_some_and(|o| o < 1.0)
                || g.mix_blend != crate::scene::BlendMode::SourceOver
                || g.children.iter().any(element_needs_split)
        }
        // F-023: images paint through DrawImage (registered handle), which
        // only the split can emit; still-encoded images split out and drop.
        SvgElement::Image(_) => true,
        _ => false,
    }
}

fn flush_chunk(
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    ctx: &SplitCtx,
    meta: &DocMeta,
) {
    if chunk.is_empty() {
        return;
    }
    commands.push(RenderCommand::DrawSvg {
        rect: ctx.cr,
        document: std::sync::Arc::new(SvgDocument {
            elements: std::mem::take(chunk),
            view_box: meta.0,
            width: meta.1,
            height: meta.2,
            preserve_aspect: meta.3,
        }),
        rotation: ctx.rotation,
    });
}

#[allow(clippy::too_many_arguments)] // walk state: tree, opacity chain, mapping ctx, clip stack
fn walk(
    elements: Vec<SvgElement>,
    chain: f32,
    ctx: &SplitCtx,
    meta: &DocMeta,
    local: SvgTransform,
    chunk: &mut Vec<SvgElement>,
    commands: &mut Vec<RenderCommand>,
    active: &mut Vec<ActiveClip>,
) {
    for mut el in elements {
        // Dissolved groups leave the tree, so fold their accumulated transform
        // into each element's own transform before it can be stored in a
        // chunk. Gradient shapes consume the same value in `emit_gradient_shape`.
        let (el_mask, el_local, el_bbox, el_clip, el_flood) =
            walk_element_preamble(&mut el, local, chunk, commands, ctx, meta);
        if let Some(flood) = &el_flood {
            flush_chunk(chunk, commands, ctx, meta);
            emit_flood_rect(
                flood,
                el_clip.as_ref(),
                el_bbox,
                el_local,
                ctx,
                active,
                commands,
            );
        } else {
            walk_element(
                el, chain, ctx, meta, chunk, commands, active, &el_clip, el_bbox, el_local,
            );
        }
        if let Some(mask) = &el_mask {
            walk_mask_tail(mask, el_bbox, el_local, chunk, commands, ctx, meta, active);
        }
    }
}

#[cfg(test)]
mod tests;
