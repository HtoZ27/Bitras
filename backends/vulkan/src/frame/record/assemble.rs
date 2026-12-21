//! Sized-layer assembly pre-scan and vertex rewrite for
//! `VkFrame::render_frame` (split from `record.rs`, WP-19
//! pure move; phase 1 of the frame record).

use super::*;

/// `assemble_sized` result: rewritten vertex sets (when sizing
/// applied) plus per-layer pool take-outs keyed by layer-op index.
type AssembleOutcome = (
    Option<VertSets>,
    std::collections::HashMap<usize, (Option<usize>, LayerDims)>,
);

impl VkFrame {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn assemble_sized(
        &mut self,
        ctx: &VkContext,
        verts: &[f32],
        clip_verts: &[f32],
        text_verts: &[f32],
        image_verts: &[f32],
        ops: &[GlassOp],
        lit_ops: &[LitGlassOp],
        custom_ops: &[CustomShaderOp],
        surface_ops: &[crate::frame::SurfaceOp],
        clip_ops: &[ClipOp],
        image_ops: &[ImageOp],
        text_ops: &[TextOp],
        layer_ops: &[crate::frame::LayerOp],
        mask_ops: &[crate::frame::MaskOp],
        damage: Option<(u32, u32, u32, u32)>,
    ) -> AssembleOutcome {
        let (w, h) = (self.width.max(1), self.height.max(1));
        // D-31 (F-253/F-269): content sizing. A pre-scan mirrors
        // the replay stack over a locally built event list; each
        // layer entry gets an extent (sized candidates use their
        // rect, fallbacks inherit the enclosing extent), non-surface
        // extents check out exact-size pool targets, and vertex
        // ranges are rewritten from surface coords into their
        // innermost target's texel coords (`x' = (x-ox) * W/lw`), so
        // the one shared surface projection maps them correctly
        // into the smaller attachment. No descriptor/submit changes
        // needed. Sizing is refused under partial damage (scissor
        // coords would need conversion), for layers whose subtree
        // contains any nested mask/surface/glass/custom op or
        // non-plain layer, with a pending mask, or an active clip
        // at push.
        self.cur_dims = (w, h);
        self.cur_origin = (0.0, 0.0);
        let mut sized_takes: std::collections::HashMap<usize, (Option<usize>, LayerDims)> =
            std::collections::HashMap::new();
        let owned_verts: Option<VertSets> = if damage.is_none() {
            #[derive(Clone, Copy)]
            enum ScanFrame {
                Layer {
                    idx: usize,
                    tainted: bool,
                    pending_at_push: bool,
                    clip_at_push: u32,
                },
                Mask,
                Surface,
                Pass,
            }
            fn taint_all(frames: &mut [ScanFrame]) {
                for f in frames.iter_mut() {
                    if let ScanFrame::Layer { tainted, .. } = f {
                        *tainted = true;
                    }
                }
            }
            let mut scan_events: Vec<(usize, u32, u8, usize)> = Vec::with_capacity(
                ops.len()
                    + lit_ops.len()
                    + custom_ops.len()
                    + clip_ops.len()
                    + image_ops.len()
                    + text_ops.len()
                    + layer_ops.len()
                    + mask_ops.len(),
            );
            for (i, op) in ops.iter().enumerate() {
                scan_events.push((op.vert_offset, op.order, 1, i));
            }
            for (i, op) in lit_ops.iter().enumerate() {
                scan_events.push((op.vert_offset, op.order, 12, i));
            }
            for (i, op) in clip_ops.iter().enumerate() {
                scan_events.push((op.vert_offset, op.order, 0, i));
            }
            for (i, op) in image_ops.iter().enumerate() {
                scan_events.push((op.vert_offset, op.order, 2, i));
            }
            for (i, op) in text_ops.iter().enumerate() {
                scan_events.push((op.vert_offset, op.order, 3, i));
            }
            for (i, op) in layer_ops.iter().enumerate() {
                scan_events.push((op.vert_offset, op.order, if op.push { 4 } else { 5 }, i));
            }
            for (i, op) in mask_ops.iter().enumerate() {
                scan_events.push((op.vert_offset, op.order, if op.push { 6 } else { 7 }, i));
            }
            for (i, op) in custom_ops.iter().enumerate() {
                scan_events.push((op.vert_offset, op.order, 8, i));
            }
            for (i, op) in surface_ops.iter().enumerate() {
                scan_events.push((op.vert_offset, op.order, 9 + op.kind, i));
            }
            scan_events.sort_by_key(|&(offset, order, _, _)| (offset, order));
            let mut frames: Vec<ScanFrame> = Vec::new();
            let mut pending = false;
            let mut clip_scan = 0u32;
            let mut candidates: Vec<(usize, u32, u32, usize, usize, LayerDims)> = Vec::new();
            for &(_off, _ord, kind, idx) in &scan_events {
                match kind {
                    0 => {
                        if clip_ops[idx].push {
                            clip_scan += 1;
                        } else {
                            clip_scan = clip_scan.saturating_sub(1);
                        }
                    }
                    1 | 8 | 12 => taint_all(&mut frames),
                    4 => {
                        let depth_layers = frames
                            .iter()
                            .filter(|f| matches!(f, ScanFrame::Layer { .. }))
                            .count();
                        if depth_layers >= 16 {
                            frames.push(ScanFrame::Pass);
                        } else {
                            frames.push(ScanFrame::Layer {
                                idx,
                                tainted: false,
                                pending_at_push: pending,
                                clip_at_push: clip_scan,
                            });
                        }
                    }
                    5 => {
                        if let Some(ScanFrame::Layer {
                            idx: push_idx,
                            tainted,
                            pending_at_push,
                            clip_at_push,
                        }) = frames.last().copied()
                        {
                            frames.pop();
                            let op = &layer_ops[push_idx];
                            // F-272: every rect-carrying layer is
                            // a sized candidate (filters, blends,
                            // mask styles and surface displacement
                            // maps all size to the enclosing extent).
                            if !tainted && !pending_at_push && clip_at_push == 0 {
                                if let Some(r) = op.rect {
                                    candidates.push((
                                        push_idx,
                                        op.order,
                                        layer_ops[idx].order,
                                        op.vert_offset,
                                        layer_ops[idx].vert_offset,
                                        (
                                            r.width.ceil().max(1.0) as u32,
                                            r.height.ceil().max(1.0) as u32,
                                            r.x.round(),
                                            r.y.round(),
                                        ),
                                    ));
                                }
                            }
                            pending = false;
                        }
                    }
                    6 => {
                        if frames.iter().any(|f| matches!(f, ScanFrame::Mask)) {
                            frames.push(ScanFrame::Pass);
                        } else {
                            frames.push(ScanFrame::Mask);
                        }
                    }
                    7 => {
                        if matches!(frames.last(), Some(ScanFrame::Mask)) {
                            frames.pop();
                            pending = true;
                        }
                    }
                    9 => {
                        frames.push(ScanFrame::Surface);
                    }
                    10 => {
                        if matches!(frames.last(), Some(ScanFrame::Surface)) {
                            frames.pop();
                        }
                    }
                    _ => {}
                }
            }
            // F-269: second walk assigns every layer entry its
            // extent and checks out pool targets for non-surface
            // extents (sized candidates use their rect; fallbacks
            // inherit). Any take failure aborts sizing frame-wide.
            let surface_dims: LayerDims = (w, h, 0.0, 0.0);
            let candidate_dims: std::collections::HashMap<usize, LayerDims> = candidates
                .iter()
                .map(|&(push_idx, _, _, _, _, dims)| (push_idx, dims))
                .collect();
            let mut intervals: Vec<(u32, u32, usize, usize, LayerDims)> = Vec::new();
            let mut walk_ok = true;
            {
                #[derive(Clone, Copy)]
                enum DimFrame {
                    Layer {
                        pooled: Option<usize>,
                        dims: LayerDims,
                        prev: LayerDims,
                        push_order: u32,
                        push_vo: usize,
                    },
                    Mask {
                        prev: LayerDims,
                    },
                    Surface {
                        prev: LayerDims,
                    },
                    Pass,
                }
                let mut stack: Vec<DimFrame> = Vec::new();
                let mut cur_dims = surface_dims;
                for &(_off, _ord, kind, idx) in &scan_events {
                    match kind {
                        4 => {
                            let depth_layers = stack
                                .iter()
                                .filter(|f| matches!(f, DimFrame::Layer { .. }))
                                .count();
                            if depth_layers >= 16 {
                                stack.push(DimFrame::Pass);
                            } else {
                                let dims = candidate_dims.get(&idx).copied().unwrap_or(cur_dims);
                                let pooled = if dims != surface_dims {
                                    match self.take_sized_target(ctx, dims) {
                                        Some(pool_idx) => Some(pool_idx),
                                        None => {
                                            walk_ok = false;
                                            None
                                        }
                                    }
                                } else {
                                    None
                                };
                                sized_takes.insert(idx, (pooled, dims));
                                stack.push(DimFrame::Layer {
                                    pooled,
                                    dims,
                                    prev: cur_dims,
                                    push_order: layer_ops[idx].order,
                                    push_vo: layer_ops[idx].vert_offset,
                                });
                                cur_dims = dims;
                            }
                        }
                        5 => {
                            if let Some(DimFrame::Layer {
                                pooled,
                                dims,
                                prev,
                                push_order,
                                push_vo,
                            }) = stack.last().copied()
                            {
                                stack.pop();
                                if pooled.is_some() {
                                    intervals.push((
                                        push_order,
                                        layer_ops[idx].order,
                                        push_vo,
                                        layer_ops[idx].vert_offset,
                                        dims,
                                    ));
                                }
                                cur_dims = prev;
                            }
                        }
                        6 => {
                            if stack.iter().any(|f| matches!(f, DimFrame::Mask { .. })) {
                                stack.push(DimFrame::Pass);
                            } else {
                                stack.push(DimFrame::Mask { prev: cur_dims });
                                cur_dims = surface_dims;
                            }
                        }
                        7 => {
                            if let Some(DimFrame::Mask { prev }) = stack.last().copied() {
                                stack.pop();
                                cur_dims = prev;
                            }
                        }
                        9 => {
                            stack.push(DimFrame::Surface { prev: cur_dims });
                            cur_dims = surface_dims;
                        }
                        10 => {
                            if let Some(DimFrame::Surface { prev }) = stack.last().copied() {
                                stack.pop();
                                cur_dims = prev;
                            }
                        }
                        _ => {}
                    }
                }
            }
            if !walk_ok {
                for (_, (pool_idx, _)) in sized_takes.drain() {
                    if let Some(pool_idx) = pool_idx {
                        self.release_sized_target(pool_idx);
                    }
                }
                intervals.clear();
            }
            if intervals.is_empty() {
                None
            } else {
                let mut vs = verts.to_vec();
                let mut cs = clip_verts.to_vec();
                let mut ts = text_verts.to_vec();
                let mut is = image_verts.to_vec();
                let xform = |buf: &mut [f32],
                             first: usize,
                             count: usize,
                             mx: f32,
                             my: f32,
                             ox: f32,
                             oy: f32| {
                    let start = (first * 9).min(buf.len());
                    let end = ((first + count) * 9).min(buf.len());
                    if end > start {
                        for v in buf[start..end].as_chunks_mut::<9>().0.iter_mut() {
                            v[0] = (v[0] - ox) * mx;
                            v[1] = (v[1] - oy) * my;
                        }
                    }
                };
                // F-269: per-op ranges use their innermost sized
                // ancestor; color verts (segment ranges between
                // events) subtract already-transformed innermost
                // ranges so nesting never double-transforms.
                let innermost = |order: u32| -> Option<LayerDims> {
                    intervals
                        .iter()
                        .filter(|&&(po, popo, _, _, _)| order > po && order < popo)
                        .max_by_key(|&&(po, _, _, _, _)| po)
                        .map(|&(_, _, _, _, d)| d)
                };
                for c in clip_ops {
                    if let Some((lw, lh, ox, oy)) = innermost(c.order) {
                        xform(
                            &mut cs,
                            c.first as usize,
                            c.count as usize,
                            w as f32 / lw.max(1) as f32,
                            h as f32 / lh.max(1) as f32,
                            ox,
                            oy,
                        );
                    }
                }
                for im in image_ops {
                    if let Some((lw, lh, ox, oy)) = innermost(im.order) {
                        xform(
                            &mut is,
                            im.first as usize,
                            6,
                            w as f32 / lw.max(1) as f32,
                            h as f32 / lh.max(1) as f32,
                            ox,
                            oy,
                        );
                    }
                }
                for t in text_ops {
                    if let Some((lw, lh, ox, oy)) = innermost(t.order) {
                        xform(
                            &mut ts,
                            t.first as usize,
                            t.count as usize,
                            w as f32 / lw.max(1) as f32,
                            h as f32 / lh.max(1) as f32,
                            ox,
                            oy,
                        );
                    }
                }
                let mut sorted: Vec<&(u32, u32, usize, usize, LayerDims)> =
                    intervals.iter().collect();
                sorted.sort_by_key(|&&(_, _, pvo, popvo, _)| popvo - pvo);
                let mut done: Vec<(usize, usize)> = Vec::new();
                for item in &sorted {
                    let (_po, _popo, pvo, popvo, (lw, lh, ox, oy)) = **item;
                    let mut pieces = vec![(pvo, popvo)];
                    for (ds, de) in done.iter().copied() {
                        let mut next = Vec::new();
                        for (ps, pe) in pieces {
                            if de <= ps || ds >= pe {
                                next.push((ps, pe));
                                continue;
                            }
                            if ds > ps {
                                next.push((ps, ds.min(pe)));
                            }
                            if de < pe {
                                next.push((de.max(ps), pe));
                            }
                        }
                        pieces = next;
                        if pieces.is_empty() {
                            break;
                        }
                    }
                    let mx = w as f32 / lw.max(1) as f32;
                    let my = h as f32 / lh.max(1) as f32;
                    for (ps, pe) in pieces {
                        xform(&mut vs, ps, pe - ps, mx, my, ox, oy);
                    }
                    done.push((pvo, popvo));
                }
                Some((vs, cs, ts, is))
            }
        } else {
            None
        };

        (owned_verts, sized_takes)
    }
}
