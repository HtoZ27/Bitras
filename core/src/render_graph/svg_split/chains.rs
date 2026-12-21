//! SVG filter-chain emission helpers (split from
//! `svg_split.rs`, WP-19 pure move).

use super::*;

/// Push one chain primitive's layer (F-066): each primitive gets
/// its own PushLayer so document order = composite order (inner
/// primitives composite first at their PopLayer).
pub(super) fn push_chain_prim(commands: &mut Vec<RenderCommand>, prim: &crate::scene::FilterPrim) {
    let (blur, offset, morphology, convolve, turbulence, displacement, lighting) = match prim {
        crate::scene::FilterPrim::Blur(sigma) => {
            (sigma * 2.0, [0.0, 0.0], None, None, None, None, None)
        }
        crate::scene::FilterPrim::Offset(dx, dy) => (0.0, [*dx, *dy], None, None, None, None, None),
        crate::scene::FilterPrim::Morphology(m) => {
            (0.0, [0.0, 0.0], Some(*m), None, None, None, None)
        }
        crate::scene::FilterPrim::Convolve(c) => {
            (0.0, [0.0, 0.0], None, Some(c.sanitized()), None, None, None)
        }
        crate::scene::FilterPrim::Turbulence(t) => {
            (0.0, [0.0, 0.0], None, None, Some(t.sanitized()), None, None)
        }
        crate::scene::FilterPrim::Displacement(d) => {
            (0.0, [0.0, 0.0], None, None, None, Some(d.sanitized()), None)
        }
        crate::scene::FilterPrim::Lighting(l) => {
            (0.0, [0.0, 0.0], None, None, None, None, Some(*l))
        }
        // ColorMatrix bakes at parse; Merge/Composite/ClipIn/Flood
        // (F-074/F-096/F-106) emit no layer of their own here --
        // the graph emitter sequences them.
        crate::scene::FilterPrim::ColorMatrix(_)
        | crate::scene::FilterPrim::Merge
        | crate::scene::FilterPrim::Composite { .. }
        | crate::scene::FilterPrim::ClipIn
        | crate::scene::FilterPrim::Flood { .. } => return,
    };
    commands.push(RenderCommand::PushLayer {
        rect: None,
        opacity: 1.0,
        blend: crate::scene::BlendMode::SourceOver,
        blur,
        offset,
        morphology,
        convolve,
        turbulence,
        displacement,
        lighting,
        mask_style: Default::default(),
    });
}

/// Context for `feFlood` nodes inside a graph (F-106): the
/// element's clip/bbox/local transform + split context, needed by
/// `emit_flood_rect`.
pub(super) struct FloodCx<'a> {
    pub(super) clip: Option<&'a crate::svg::SvgClip>,
    pub(super) bbox: Option<Rect>,
    pub(super) local: SvgTransform,
    pub(super) ctx: &'a SplitCtx,
    /// Active clip stack to restore after region clips (F-116).
    pub(super) active: &'a [ActiveClip],
}

/// Expansion budget: a named graph redraws its source subtree per
/// leaf use (flood is free). Graphs whose expansion would draw
/// the source more than this many times fall back to a plain draw.
const MAX_CHAIN_DRAWS: usize = 24;

/// Leaf-draw cost of expanding node `idx` (F-106), memoized.
pub(super) fn chain_node_cost(
    prims: &[crate::scene::FilterNode],
    idx: usize,
    memo: &mut [Option<usize>],
) -> usize {
    if let Some(c) = memo[idx] {
        return c;
    }
    memo[idx] = Some(usize::MAX / 2);
    let node = &prims[idx];
    fn input_cost(
        prims: &[crate::scene::FilterNode],
        current: usize,
        input: crate::scene::FilterInput,
        memo: &mut [Option<usize>],
    ) -> usize {
        use crate::scene::FilterInput;
        match input {
            FilterInput::SourceGraphic | FilterInput::SourceAlpha => 1,
            FilterInput::Previous => {
                if current == 0 {
                    1
                } else {
                    chain_node_cost(prims, current - 1, memo)
                }
            }
            FilterInput::Named(i) => {
                if i >= prims.len() {
                    usize::MAX / 2
                } else {
                    chain_node_cost(prims, i, memo)
                }
            }
        }
    }
    let cost = match &node.prim {
        crate::scene::FilterPrim::Flood { .. } => 0,
        _ => node.inputs.iter().fold(0usize, |acc, inp| {
            acc.saturating_add(input_cost(prims, idx, *inp, memo))
        }),
    };
    memo[idx] = Some(cost);
    cost
}

/// Emit one graph node surface (F-106): layer prims wrap their
/// single input in a PushLayer; Merge paints inputs in order;
/// Composite draws backdrop then `in` under a blend layer; ClipIn
/// masks `in` by `in2`; Flood fills its region; bakeables pass
/// their input through (already baked into paints at parse).
/// Emit one graph node, clipping its output to the node's
/// primitive subregion when specified (F-116; flood nodes carry
/// their own region resolution and are not re-clipped).
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_chain_node(
    graph: &crate::scene::FilterGraph,
    idx: usize,
    commands: &mut Vec<RenderCommand>,
    draw: &mut dyn FnMut(bool, &mut Vec<RenderCommand>),
    flood_cx: Option<&FloodCx<'_>>,
) {
    let node = &graph.nodes[idx];
    let clip_path = match node.subregion {
        Some(sr) if !matches!(node.prim, crate::scene::FilterPrim::Flood { .. }) => {
            // B6#16: primitive subregions follow primitiveUnits, not
            // the filter effects region's filterUnits.
            let obb = graph.primitive_units_object_bounding_box;
            flood_cx.and_then(|cx| region_clip_path(cx, sr[0], sr[1], sr[2], sr[3], obb))
        }
        _ => None,
    };
    if let Some(path) = &clip_path {
        commands.push(RenderCommand::SetClipPath {
            path: path.clone(),
            rule: ClipRule::NonZero,
            op: crate::scene::ClipCombine::Intersect,
        });
    }
    emit_chain_node_inner(graph, idx, commands, draw, flood_cx);
    if clip_path.is_some() {
        commands.push(RenderCommand::ResetClipPath);
        if let Some(cx) = flood_cx {
            restore_clips(commands, cx);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_chain_node_inner(
    graph: &crate::scene::FilterGraph,
    idx: usize,
    commands: &mut Vec<RenderCommand>,
    draw: &mut dyn FnMut(bool, &mut Vec<RenderCommand>),
    flood_cx: Option<&FloodCx<'_>>,
) {
    use crate::scene::{FilterInput, FilterPrim};
    let prims = &graph.nodes;
    let node = &prims[idx];
    match &node.prim {
        FilterPrim::ColorMatrix(_) => {
            emit_chain_input(
                graph,
                node.inputs
                    .first()
                    .copied()
                    .unwrap_or(FilterInput::Previous),
                idx,
                commands,
                draw,
                flood_cx,
            );
        }
        FilterPrim::Flood {
            color,
            x,
            y,
            width,
            height,
            object_bounding_box,
        } => {
            if let Some(cx) = flood_cx {
                let flood = crate::svg::SvgFlood {
                    color: *color,
                    x: *x,
                    y: *y,
                    width: *width,
                    height: *height,
                    object_bounding_box: *object_bounding_box,
                };
                emit_flood_rect(
                    &flood, cx.clip, cx.bbox, cx.local, cx.ctx, cx.active, commands,
                );
            }
        }
        FilterPrim::Merge => {
            for inp in &node.inputs {
                emit_chain_input(graph, *inp, idx, commands, draw, flood_cx);
            }
        }
        FilterPrim::Composite { blend } => {
            let inp = node
                .inputs
                .first()
                .copied()
                .unwrap_or(FilterInput::Previous);
            let in2 = node.inputs.get(1).copied().unwrap_or(FilterInput::Previous);
            emit_chain_input(graph, in2, idx, commands, draw, flood_cx);
            commands.push(RenderCommand::PushLayer {
                rect: None,
                opacity: 1.0,
                blend: *blend,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: Default::default(),
            });
            emit_chain_input(graph, inp, idx, commands, draw, flood_cx);
            commands.push(RenderCommand::PopLayer);
        }
        FilterPrim::ClipIn => {
            let inp = node
                .inputs
                .first()
                .copied()
                .unwrap_or(FilterInput::Previous);
            let in2 = node.inputs.get(1).copied().unwrap_or(FilterInput::Previous);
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
            emit_chain_input(graph, inp, idx, commands, draw, flood_cx);
            commands.push(RenderCommand::PushMask { alpha: true });
            emit_chain_input(graph, in2, idx, commands, draw, flood_cx);
            commands.push(RenderCommand::PopMask);
            commands.push(RenderCommand::PopLayer);
        }
        _ => {
            let before = commands.len();
            push_chain_prim(commands, &node.prim);
            let pushed = commands.len() > before;
            emit_chain_input(
                graph,
                node.inputs
                    .first()
                    .copied()
                    .unwrap_or(FilterInput::Previous),
                idx,
                commands,
                draw,
                flood_cx,
            );
            if pushed {
                commands.push(RenderCommand::PopLayer);
            }
        }
    }
}

pub(super) fn emit_chain_input(
    graph: &crate::scene::FilterGraph,
    input: crate::scene::FilterInput,
    current: usize,
    commands: &mut Vec<RenderCommand>,
    draw: &mut dyn FnMut(bool, &mut Vec<RenderCommand>),
    flood_cx: Option<&FloodCx<'_>>,
) {
    use crate::scene::FilterInput;
    match input {
        FilterInput::Previous => {
            if current == 0 {
                draw(false, commands);
            } else {
                emit_chain_node(graph, current - 1, commands, draw, flood_cx);
            }
        }
        FilterInput::SourceGraphic => draw(false, commands),
        FilterInput::SourceAlpha => draw(true, commands),
        FilterInput::Named(i) => emit_chain_node(graph, i, commands, draw, flood_cx),
    }
}

/// F-124: named-surface emission caps. Node slots are 0..15;
/// slot 15 = SourceGraphic, 16 = SourceAlpha (pool size 17).
const SURFACE_MAX_NODES: usize = 15;
const SURFACE_SRC_SLOT: u16 = 15;
const SURFACE_ALPHA_SLOT: u16 = 16;

/// Slot holding graph node `idx`'s surface, resolving bakeable
/// (ColorMatrix) pass-through aliases to their input surface.
pub(super) fn alias_slot(graph: &crate::scene::FilterGraph, idx: usize) -> u16 {
    use crate::scene::FilterInput;
    let Some(node) = graph.nodes.get(idx) else {
        return SURFACE_SRC_SLOT;
    };
    if matches!(node.prim, crate::scene::FilterPrim::ColorMatrix(_)) {
        let inp = node
            .inputs
            .first()
            .copied()
            .unwrap_or(FilterInput::Previous);
        surface_slot_of(graph, idx, inp)
    } else {
        idx as u16
    }
}

/// Surface slot feeding `input` of node `current`.
pub(super) fn surface_slot_of(
    graph: &crate::scene::FilterGraph,
    current: usize,
    input: crate::scene::FilterInput,
) -> u16 {
    use crate::scene::FilterInput;
    match input {
        FilterInput::SourceGraphic => SURFACE_SRC_SLOT,
        FilterInput::SourceAlpha => SURFACE_ALPHA_SLOT,
        FilterInput::Previous => {
            if current == 0 {
                SURFACE_SRC_SLOT
            } else {
                alias_slot(graph, current - 1)
            }
        }
        FilterInput::Named(i) => alias_slot(graph, i),
    }
}

/// Whether any node's surface transitively reads SourceAlpha.
pub(super) fn graph_uses_source_alpha(graph: &crate::scene::FilterGraph) -> bool {
    use crate::scene::FilterInput;
    fn input_is_alpha(
        graph: &crate::scene::FilterGraph,
        current: usize,
        input: FilterInput,
        depth: usize,
    ) -> bool {
        if depth > graph.nodes.len() + 1 {
            return false;
        }
        match input {
            FilterInput::SourceAlpha => true,
            FilterInput::SourceGraphic => false,
            FilterInput::Previous => current > 0 && node_is_alpha(graph, current - 1, depth + 1),
            FilterInput::Named(i) => i < graph.nodes.len() && node_is_alpha(graph, i, depth + 1),
        }
    }
    fn node_is_alpha(graph: &crate::scene::FilterGraph, idx: usize, depth: usize) -> bool {
        graph.nodes[idx]
            .inputs
            .iter()
            .any(|i| input_is_alpha(graph, idx, *i, depth))
    }
    graph
        .nodes
        .iter()
        .enumerate()
        .any(|(idx, n)| n.inputs.iter().any(|i| input_is_alpha(graph, idx, *i, 0)))
}

/// Emit one graph node into its surface slot (F-124). Bakeables
/// emit nothing (aliasing); the caller wraps subregion clips.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_surface_node(
    graph: &crate::scene::FilterGraph,
    idx: usize,
    commands: &mut Vec<RenderCommand>,
    flood_cx: Option<&FloodCx<'_>>,
) {
    use crate::scene::{FilterInput, FilterPrim};
    let node = &graph.nodes[idx];
    let slot = idx as u16;
    let plain_layer = |commands: &mut Vec<RenderCommand>, blend: crate::scene::BlendMode| {
        commands.push(RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: Default::default(),
        });
    };
    match &node.prim {
        FilterPrim::ColorMatrix(_) => {}
        FilterPrim::Flood {
            color,
            x,
            y,
            width,
            height,
            object_bounding_box,
        } => {
            commands.push(RenderCommand::PushSurface { slot });
            if let Some(cx) = flood_cx {
                let flood = crate::svg::SvgFlood {
                    color: *color,
                    x: *x,
                    y: *y,
                    width: *width,
                    height: *height,
                    object_bounding_box: *object_bounding_box,
                };
                emit_flood_rect(
                    &flood, cx.clip, cx.bbox, cx.local, cx.ctx, cx.active, commands,
                );
            }
            commands.push(RenderCommand::PopSurface);
        }
        FilterPrim::Merge => {
            commands.push(RenderCommand::PushSurface { slot });
            for inp in &node.inputs {
                commands.push(RenderCommand::DrawSurface {
                    slot: surface_slot_of(graph, idx, *inp),
                });
            }
            commands.push(RenderCommand::PopSurface);
        }
        FilterPrim::Composite { blend } => {
            let inp = node
                .inputs
                .first()
                .copied()
                .unwrap_or(FilterInput::Previous);
            let in2 = node.inputs.get(1).copied().unwrap_or(FilterInput::Previous);
            commands.push(RenderCommand::PushSurface { slot });
            commands.push(RenderCommand::DrawSurface {
                slot: surface_slot_of(graph, idx, in2),
            });
            plain_layer(commands, *blend);
            commands.push(RenderCommand::DrawSurface {
                slot: surface_slot_of(graph, idx, inp),
            });
            commands.push(RenderCommand::PopLayer);
            commands.push(RenderCommand::PopSurface);
        }
        FilterPrim::ClipIn => {
            let inp = node
                .inputs
                .first()
                .copied()
                .unwrap_or(FilterInput::Previous);
            let in2 = node.inputs.get(1).copied().unwrap_or(FilterInput::Previous);
            commands.push(RenderCommand::PushSurface { slot });
            plain_layer(commands, crate::scene::BlendMode::SourceOver);
            commands.push(RenderCommand::DrawSurface {
                slot: surface_slot_of(graph, idx, inp),
            });
            commands.push(RenderCommand::PushMask { alpha: true });
            commands.push(RenderCommand::DrawSurface {
                slot: surface_slot_of(graph, idx, in2),
            });
            commands.push(RenderCommand::PopMask);
            commands.push(RenderCommand::PopLayer);
            commands.push(RenderCommand::PopSurface);
        }
        _ => {
            // Layer prims: filter the input surface inside a layer
            // targeting this node's slot. Displacement with a
            // distinct second input samples that surface as its map.
            let inp = node
                .inputs
                .first()
                .copied()
                .unwrap_or(FilterInput::Previous);
            let prim = match &node.prim {
                FilterPrim::Displacement(d) if node.inputs.len() > 1 => {
                    let mut d = *d;
                    d.map = Some(crate::scene::DisplacementMap::Surface(surface_slot_of(
                        graph,
                        idx,
                        node.inputs[1],
                    )));
                    FilterPrim::Displacement(d)
                }
                other => other.clone(),
            };
            commands.push(RenderCommand::PushSurface { slot });
            let before = commands.len();
            push_chain_prim(commands, &prim);
            let pushed = commands.len() > before;
            commands.push(RenderCommand::DrawSurface {
                slot: surface_slot_of(graph, idx, inp),
            });
            if pushed {
                commands.push(RenderCommand::PopLayer);
            }
            commands.push(RenderCommand::PopSurface);
        }
    }
}

/// F-124: named-surface filter graph execution (the primary
/// path): the source is drawn once per reserved slot and every
/// node composes surfaces instead of redrawing the source
/// subtree per leaf (the legacy expansion bounded by
/// [`MAX_CHAIN_DRAWS`] remains as fallback for oversize graphs).
/// Returns false (emitting nothing) when the graph exceeds the
/// slot cap.
pub(super) fn emit_with_surfaces(
    graph: &crate::scene::FilterGraph,
    commands: &mut Vec<RenderCommand>,
    draw: &mut dyn FnMut(bool, &mut Vec<RenderCommand>),
    flood_cx: Option<&FloodCx<'_>>,
) -> bool {
    if graph.nodes.is_empty() || graph.nodes.len() > SURFACE_MAX_NODES {
        return false;
    }
    commands.push(RenderCommand::PushSurface {
        slot: SURFACE_SRC_SLOT,
    });
    draw(false, commands);
    commands.push(RenderCommand::PopSurface);
    if graph_uses_source_alpha(graph) {
        commands.push(RenderCommand::PushSurface {
            slot: SURFACE_ALPHA_SLOT,
        });
        draw(true, commands);
        commands.push(RenderCommand::PopSurface);
    }
    for idx in 0..graph.nodes.len() {
        let node = &graph.nodes[idx];
        let clip_path = match node.subregion {
            Some(sr) if !matches!(node.prim, crate::scene::FilterPrim::Flood { .. }) => {
                // B6#16: primitive subregions follow primitiveUnits.
                let obb = graph.primitive_units_object_bounding_box;
                flood_cx.and_then(|cx| region_clip_path(cx, sr[0], sr[1], sr[2], sr[3], obb))
            }
            _ => None,
        };
        if let Some(path) = &clip_path {
            commands.push(RenderCommand::SetClipPath {
                path: path.clone(),
                rule: ClipRule::NonZero,
                op: crate::scene::ClipCombine::Intersect,
            });
        }
        emit_surface_node(graph, idx, commands, flood_cx);
        if clip_path.is_some() {
            commands.push(RenderCommand::ResetClipPath);
            if let Some(cx) = flood_cx {
                restore_clips(commands, cx);
            }
        }
    }
    // F-116: the filter effects region clips the final result.
    let region_clip = graph.region.and_then(|r| {
        flood_cx
            .and_then(|cx| region_clip_path(cx, r.x, r.y, r.width, r.height, r.object_bounding_box))
    });
    if let Some(path) = &region_clip {
        commands.push(RenderCommand::SetClipPath {
            path: path.clone(),
            rule: ClipRule::NonZero,
            op: crate::scene::ClipCombine::Intersect,
        });
    }
    commands.push(RenderCommand::DrawSurface {
        slot: alias_slot(graph, graph.nodes.len() - 1),
    });
    if region_clip.is_some() {
        commands.push(RenderCommand::ResetClipPath);
        if let Some(cx) = flood_cx {
            restore_clips(commands, cx);
        }
    }
    true
}

/// Emit `emit` wrapped in a named filter graph (F-066/F-106,
/// F-124 surfaces primary): the last node's surface is the
/// result. Graphs over the surface slot cap fall back to the
/// legacy redraw expansion bounded by [`MAX_CHAIN_DRAWS`]
/// (over-budget graphs then fall back to one plain draw).
/// `alpha_emit` draws the RGB-zeroed source for `SourceAlpha`.
/// P8/B4#2: a graph is emittable only if every `Named(i)` edge is
/// in bounds and the input graph is acyclic (public FilterGraphs
/// can name forward/self/cyclic edges the SVG parser never emits).
fn chain_graph_valid(graph: &crate::scene::FilterGraph) -> bool {
    use crate::scene::FilterInput;
    let n = graph.nodes.len();
    let mut state = vec![0u8; n]; // 0 unvisited, 1 visiting, 2 done
    fn visit(graph: &crate::scene::FilterGraph, idx: usize, state: &mut [u8]) -> bool {
        if state[idx] == 1 {
            return false; // cycle
        }
        if state[idx] == 2 {
            return true;
        }
        state[idx] = 1;
        for inp in &graph.nodes[idx].inputs {
            let next = match *inp {
                FilterInput::Named(i) => {
                    if i >= graph.nodes.len() {
                        return false;
                    }
                    Some(i)
                }
                FilterInput::Previous => idx.checked_sub(1),
                _ => None,
            };
            if let Some(next) = next {
                if !visit(graph, next, state) {
                    return false;
                }
            }
        }
        state[idx] = 2;
        true
    }
    (0..n).all(|i| state[i] == 2 || visit(graph, i, &mut state))
}

pub(super) fn emit_with_chain(
    graph: &crate::scene::FilterGraph,
    commands: &mut Vec<RenderCommand>,
    draw: &mut dyn FnMut(bool, &mut Vec<RenderCommand>),
    flood_cx: Option<&FloodCx<'_>>,
) {
    if !chain_graph_valid(graph) {
        draw(false, commands);
        return;
    }
    // F-124: primary path -- named surfaces (source drawn once).
    if emit_with_surfaces(graph, commands, draw, flood_cx) {
        return;
    }
    let prims = &graph.nodes;
    let Some(last) = prims.len().checked_sub(1) else {
        draw(false, commands);
        return;
    };
    let mut memo = vec![None; prims.len()];
    if chain_node_cost(prims, last, &mut memo) > MAX_CHAIN_DRAWS {
        draw(false, commands);
        return;
    }
    // F-116: the filter effects region clips the final result.
    let region_clip = graph.region.and_then(|r| {
        flood_cx
            .and_then(|cx| region_clip_path(cx, r.x, r.y, r.width, r.height, r.object_bounding_box))
    });
    if let Some(path) = &region_clip {
        commands.push(RenderCommand::SetClipPath {
            path: path.clone(),
            rule: ClipRule::NonZero,
            op: crate::scene::ClipCombine::Intersect,
        });
    }
    emit_chain_node(graph, last, commands, draw, flood_cx);
    if region_clip.is_some() {
        commands.push(RenderCommand::ResetClipPath);
        if let Some(cx) = flood_cx {
            restore_clips(commands, cx);
        }
    }
}
