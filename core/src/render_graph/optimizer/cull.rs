//! Occlusion culling and paint-bound helpers (split
//! from `optimizer.rs`, WP-19 pure move).

use super::*;

/// F-070 (#59): occlusion culling. A node is dropped when a
/// LATER node is a fully opaque, axis-aligned, square-cornered
/// solid rect whose rect fully contains the earlier node's paint
/// bounds. Deliberately conservative: transformed nodes, glass,
/// text/path/svg kinds, rounded or translucent coverers, and
/// Decal gradients never participate. Transitivity is safe: if
/// B covers A and C covers B's paint bounds, C covers A.
/// Limitation (B9#11): only the top-level node list is culled;
/// occlusion inside a Group's children is not analyzed.
pub(super) fn cull_occluded(nodes: Vec<Node>) -> Vec<Node> {
    let occluders: Vec<Option<Rect>> = nodes.iter().map(occluder_rect).collect();
    let mut out = Vec::with_capacity(nodes.len());
    for (i, node) in nodes.into_iter().enumerate() {
        let culled = paint_bounds(&node).is_some_and(|b| {
            occluders[i + 1..]
                .iter()
                .flatten()
                .any(|c| rect_contains_rect(*c, b))
        });
        if !culled {
            out.push(node);
        }
    }
    out
}

/// True when the run has any text to shape: either the base `text`
/// or a non-empty rich span. The rich shaping path consumes spans
/// exclusively, so spans-only content is real ink even when `text`
/// is empty.
pub(super) fn text_has_content(text_node: &crate::scene::TextNode) -> bool {
    !text_node.text.is_empty() || text_node.spans.iter().any(|s| !s.text.is_empty())
}

/// True when any text paint source can produce ink: an opaque
/// base colour, an opaque span colour override, a gradient fill
/// with a visible stop, an image/pattern fill, a shadow colour, or
/// a visible outline. The batcher emits shadow/outline as their own
/// commands, so a transparent base with a visible shadow still
/// paints.
pub(super) fn text_paint_visible(text_node: &crate::scene::TextNode) -> bool {
    if text_node.color.a > 0.0 {
        return true;
    }
    if text_node
        .gradient_fill
        .as_ref()
        .is_some_and(|g| g.is_visible())
    {
        return true;
    }
    if matches!(
        text_node.pattern_fill,
        Some(Fill::Image { .. } | Fill::Pattern { .. })
    ) {
        return true;
    }
    if text_node.shadow.as_ref().is_some_and(|sh| sh.color.a > 0.0) {
        return true;
    }
    if text_node
        .outline
        .as_ref()
        .is_some_and(|o| o.color.a > 0.0 && o.width.is_finite() && o.width > 0.0)
    {
        return true;
    }
    text_node
        .spans
        .iter()
        .any(|s| !s.text.is_empty() && s.color.is_some_and(|c| c.a > 0.0))
}

/// How far a node's mask blur reaches past its geometry
/// (same `3r + 2` spread the shadow-bounds expansion below uses).
pub(super) fn blur_extent(node: &Node) -> f32 {
    node.mask_filter
        .as_ref()
        .map(|m| m.blur_radius.max(0.0) * 3.0 + 2.0)
        .unwrap_or(0.0)
}

/// Conservative geometry check: a gradient with degenerate geometry
/// (zero-length linear, invalid radial, etc.) paints nothing (D-17),
/// so it must never act as an opaque occluder even when every stop is
/// opaque.
fn gradient_covers_rect(g: &crate::color::Gradient) -> bool {
    match g {
        crate::color::Gradient::Linear(lg) => {
            let dx = lg.end.0 - lg.start.0;
            let dy = lg.end.1 - lg.start.1;
            lg.start.0.is_finite()
                && lg.start.1.is_finite()
                && lg.end.0.is_finite()
                && lg.end.1.is_finite()
                && dx.is_finite()
                && dy.is_finite()
                && dx * dx + dy * dy >= 1e-10
        }
        crate::color::Gradient::Radial(rg) => {
            rg.center.0.is_finite()
                && rg.center.1.is_finite()
                && rg.radius.is_finite()
                && rg.radius > 0.0
                && rg.focal_radius.is_finite()
                && (rg.focal_radius <= 0.0
                    || (rg.focal_center.0.is_finite() && rg.focal_center.1.is_finite()))
        }
        crate::color::Gradient::Sweep(sg) => {
            sg.center.0.is_finite()
                && sg.center.1.is_finite()
                && sg.start_angle.is_finite()
                && sg.end_angle.is_finite()
                && if sg.end_angle - sg.start_angle <= 1e-6 {
                    // Degenerate sweep paints only the first stop.
                    sg.stops.first().is_some_and(|s| s.color.a >= 1.0)
                } else {
                    true
                }
        }
    }
}

/// The rect a node paints opaquely over its whole area, if any.
pub(super) fn occluder_rect(node: &Node) -> Option<Rect> {
    // D-10: a blurred occluder is translucent near its edges, so
    // only its interior (rect shrunk by the blur extent) may cull
    // (F-150 audit: victims under blurred occluders were wrongly
    // culled by the unshrunk rect; the blanket refusal that
    // followed also lost every legitimate deep-inside cull).
    if node.transform.is_some()
        || node.opacity.partial_cmp(&1.0).is_none_or(|o| o.is_lt())
        || node.clip.is_some()
        || node.clip_path.is_some()
    {
        return None;
    }
    let NodeKind::Rect(rn) = &node.kind else {
        return None;
    };
    if !matches!(rn.material, Material::Solid) {
        return None;
    }
    if rn.border_radius.iter().any(|&r| r > 0.0) {
        return None;
    }
    if rn.rect.width <= 0.0 || rn.rect.height <= 0.0 {
        return None;
    }
    let opaque = match &rn.fill {
        Fill::Color(c) => c.a >= 1.0,
        Fill::Gradient(g) => {
            g.spread() != GradientSpread::Decal
                && !g.stops().is_empty()
                && g.stops().iter().all(|s| s.color.a >= 1.0)
                && gradient_covers_rect(g)
        }
        // F-075/F-094: image/pattern fills never occlude.
        Fill::Image { .. } | Fill::Pattern { .. } => false,
    };
    if opaque {
        let e = blur_extent(node);
        let (w, h) = (rn.rect.width - 2.0 * e, rn.rect.height - 2.0 * e);
        (w > 0.0 && h > 0.0).then_some(Rect::new(rn.rect.x + e, rn.rect.y + e, w, h))
    } else {
        None
    }
}

/// Conservative paint bounds for covered-node candidates:
/// rect nodes (incl. border + shadow extents) and unrotated,
/// untransformed images. Everything else is never culled.
pub(super) fn paint_bounds(node: &Node) -> Option<Rect> {
    if node.transform.is_some() {
        return None;
    }
    // D-10: a blurred victim's halo extends past its rect, so its
    // bounds grow by the blur extent (applied below) instead of
    // refusing to cull outright (F-150 audit).
    let base = match &node.kind {
        NodeKind::Rect(rn) => {
            if matches!(
                rn.material,
                Material::Glass { .. } | Material::LitGlass { .. }
            ) {
                return None;
            }
            let mut b = expand_rect(rn.rect, rn.border_width.max(0.0));
            if let Some(sh) = &rn.shadow {
                if sh.color.a > 0.0 {
                    let spread = sh.blur_radius.max(0.0) * 3.0 + 2.0;
                    let sb = Rect::new(
                        rn.rect.x + sh.offset.0 - spread,
                        rn.rect.y + sh.offset.1 - spread,
                        rn.rect.width + spread * 2.0,
                        rn.rect.height + spread * 2.0,
                    );
                    b = union_rect(b, sb);
                }
            }
            Some(b)
        }
        NodeKind::Image(inode) => {
            if inode.rotation.abs() > 1e-6 {
                return None;
            }
            Some(inode.rect)
        }
        _ => None,
    };
    base.map(|b| expand_rect(b, blur_extent(node)))
}

pub(super) fn expand_rect(r: Rect, by: f32) -> Rect {
    Rect::new(r.x - by, r.y - by, r.width + by * 2.0, r.height + by * 2.0)
}

pub(super) fn union_rect(a: Rect, b: Rect) -> Rect {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = (a.x + a.width).max(b.x + b.width);
    let y1 = (a.y + a.height).max(b.y + b.height);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

pub(super) fn rect_contains_rect(outer: Rect, inner: Rect) -> bool {
    const EPS: f32 = 1e-4;
    inner.x >= outer.x - EPS
        && inner.y >= outer.y - EPS
        && inner.x + inner.width <= outer.x + outer.width + EPS
        && inner.y + inner.height <= outer.y + outer.height + EPS
}

pub(super) fn is_identity(m: &[f32; 16]) -> bool {
    m[0] == 1.0
        && m[1] == 0.0
        && m[2] == 0.0
        && m[3] == 0.0
        && m[4] == 0.0
        && m[5] == 1.0
        && m[6] == 0.0
        && m[7] == 0.0
        && m[8] == 0.0
        && m[9] == 0.0
        && m[10] == 1.0
        && m[11] == 0.0
        && m[12] == 0.0
        && m[13] == 0.0
        && m[14] == 0.0
        && m[15] == 1.0
}
