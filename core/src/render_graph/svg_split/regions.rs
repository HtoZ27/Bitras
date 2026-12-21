//! Flood/mask/pattern region helpers (split from
//! `svg_split.rs`, WP-19 pure move).

use super::*;

/// Emit a feFlood region fill (F-036): the flood color over the filter
/// region rect (mapped), clipped by the element's clip-path if any.
pub(super) fn emit_flood_rect(
    flood: &crate::svg::SvgFlood,
    clip: Option<&crate::svg::SvgClip>,
    bbox: Option<Rect>,
    local: SvgTransform,
    ctx: &SplitCtx,
    active: &[ActiveClip],
    commands: &mut Vec<RenderCommand>,
) {
    let bb = bbox.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
    let region = if flood.object_bounding_box {
        Rect::new(
            bb.x + flood.x * bb.width,
            bb.y + flood.y * bb.height,
            flood.width * bb.width,
            flood.height * bb.height,
        )
    } else if flood.width <= 0.0 || flood.height <= 0.0 {
        Rect::new(
            bb.x - bb.width * 0.1,
            bb.y - bb.height * 0.1,
            bb.width * 1.2,
            bb.height * 1.2,
        )
    } else {
        Rect::new(flood.x, flood.y, flood.width, flood.height)
    };
    if region.width <= 0.0 || region.height <= 0.0 {
        return;
    }
    let mapped_clip = clip.and_then(|c| map_clip(ctx, c, bbox, local));
    if let Some(mc) = &mapped_clip {
        commands.push(RenderCommand::SetClipPath {
            path: mc.clone(),
            rule: ClipRule::NonZero,
            op: crate::scene::ClipCombine::Intersect,
        });
    }
    let mut rp = Path2D::new();
    rp.add_rect(region);
    let mapped = map_path(ctx, &rp, local);
    let axis_aligned = !ctx.do_rotate
        && local.b.abs() <= 1e-6
        && local.c.abs() <= 1e-6
        && ctx.transform.as_ref().is_none_or(|m| {
            m[3].abs() <= 1e-6 && m[7].abs() <= 1e-6 && m[1].abs() <= 1e-6 && m[4].abs() <= 1e-6
        });
    if axis_aligned {
        if let Some(bb) = mapped.bounding_box() {
            commands.push(RenderCommand::FillRect {
                rect: bb,
                color: flood.color,
                border_radius: [0.0; 4],
            });
        }
    } else if !mapped.is_empty() {
        commands.push(RenderCommand::fill_path(
            mapped,
            flood.color,
            ClipRule::NonZero,
        ));
    }
    if mapped_clip.is_some() {
        commands.push(RenderCommand::ResetClipPath);
        // R-038: re-establish ancestor clips cleared by the reset.
        push_active_clips(commands, active);
    }
}

/// Mask region rect (user space) and content transform for a reference
/// bbox (F-034). Absent userSpaceOnUse sizes default to the bbox
/// expanded by 10% per side (the SVG initial region).
pub(super) fn mask_region(mask: &crate::svg::SvgMask, bbox: Option<Rect>) -> (Rect, SvgTransform) {
    let bb = bbox.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
    let region = if mask.object_bounding_box {
        Rect::new(
            bb.x + mask.x * bb.width,
            bb.y + mask.y * bb.height,
            mask.width * bb.width,
            mask.height * bb.height,
        )
    } else if mask.width <= 0.0 || mask.height <= 0.0 {
        Rect::new(
            bb.x - bb.width * 0.1,
            bb.y - bb.height * 0.1,
            bb.width * 1.2,
            bb.height * 1.2,
        )
    } else {
        Rect::new(mask.x, mask.y, mask.width, mask.height)
    };
    let content_tf = if mask.content_object_bounding_box {
        SvgTransform::translate(bb.x, bb.y).then(SvgTransform::scale(bb.width, bb.height))
    } else {
        SvgTransform::IDENTITY
    };
    (region, content_tf)
}

/// Resolve a filter region/subregion rect (F-116) and map it to a
/// destination-space clip path: objectBoundingBox fractions scale
/// by the element bbox; userSpaceOnUse values map directly, with
/// the SVG initial region (bbox expanded 10% per side) when the
/// size is non-positive.
pub(super) fn region_clip_path(
    cx: &FloodCx<'_>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    object_bounding_box: bool,
) -> Option<Path2D> {
    let bb = cx.bbox.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
    let region = if object_bounding_box {
        Rect::new(
            bb.x + x * bb.width,
            bb.y + y * bb.height,
            width * bb.width,
            height * bb.height,
        )
    } else if width <= 0.0 || height <= 0.0 {
        Rect::new(
            bb.x - bb.width * 0.1,
            bb.y - bb.height * 0.1,
            bb.width * 1.2,
            bb.height * 1.2,
        )
    } else {
        Rect::new(x, y, width, height)
    };
    if region.width <= 0.0 || region.height <= 0.0 {
        return None;
    }
    let mut rp = Path2D::new();
    rp.add_rect(region);
    Some(map_path(cx.ctx, &rp, cx.local))
}

/// Restore the clip state after a region `ResetClipPath` (F-116):
/// the active stack plus the element's own clip-path.
pub(super) fn restore_clips(commands: &mut Vec<RenderCommand>, cx: &FloodCx<'_>) {
    push_active_clips(commands, cx.active);
    if let Some(mapped) = cx.clip.and_then(|c| map_clip(cx.ctx, c, cx.bbox, cx.local)) {
        commands.push(RenderCommand::SetClipPath {
            path: mapped,
            rule: ClipRule::NonZero,
            op: crate::scene::ClipCombine::Intersect,
        });
    }
}

/// Re-push every currently-active group clip after a `ResetClipPath`
/// cleared the whole clip stack (the command model's reset is
/// clear-all, not pop-one; `SetClipPath` intersects, so replaying the
/// stack restores exactly the same intersection).
pub(super) fn push_active_clips(commands: &mut Vec<RenderCommand>, active: &[ActiveClip]) {
    for (path, rule) in active {
        commands.push(RenderCommand::SetClipPath {
            path: path.clone(),
            rule: *rule,
            op: crate::scene::ClipCombine::Intersect,
        });
    }
}

/// Map a resolved clip into destination space: objectBoundingBox clips
/// scale their fractions by the referencing element's user-space
/// bounding box first; userSpaceOnUse clips map directly. `local` is the
/// referencing element's baked transform (ancestors included), matching
/// how the shape's own geometry is mapped.
pub(super) fn map_clip(
    ctx: &SplitCtx,
    clip: &SvgClip,
    bbox: Option<Rect>,
    local: SvgTransform,
) -> Option<Path2D> {
    let scaled;
    let path = if clip.object_bounding_box {
        let bb = bbox?;
        if bb.width <= 0.0 || bb.height <= 0.0 {
            return None;
        }
        scaled = scale_path_frac(&clip.path, bb);
        &scaled
    } else {
        &clip.path
    };
    if path.commands.is_empty() {
        return None;
    }
    Some(map_path(ctx, path, local))
}

/// Scale every point of a fraction-space clip path into `bb`.
pub(super) fn scale_path_frac(path: &Path2D, bb: Rect) -> Path2D {
    let f = |x: f32, y: f32| (bb.x + x * bb.width, bb.y + y * bb.height);
    let mut out = Path2D::new();
    for cmd in &path.commands {
        match cmd {
            PathCommand::MoveTo(x, y) => {
                let (x, y) = f(*x, *y);
                out.move_to(x, y);
            }
            PathCommand::LineTo(x, y) => {
                let (x, y) = f(*x, *y);
                out.line_to(x, y);
            }
            PathCommand::QuadTo(cx, cy, x, y) => {
                let (cx, cy) = f(*cx, *cy);
                let (x, y) = f(*x, *y);
                out.quad_to(cx, cy, x, y);
            }
            PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                let (c1x, c1y) = f(*c1x, *c1y);
                let (c2x, c2y) = f(*c2x, *c2y);
                let (x, y) = f(*x, *y);
                out.cubic_to(c1x, c1y, c2x, c2y, x, y);
            }
            PathCommand::ConicTo(cx, cy, x, y, w) => {
                let (cx, cy) = f(*cx, *cy);
                let (x, y) = f(*x, *y);
                out.conic_to(cx, cy, x, y, *w);
            }
            PathCommand::Close => {
                out.close();
            }
        }
    }
    out
}

/// Union bounding box of a subtree in the user space established by
/// `base` (the referencing group's baked transform), for
/// objectBoundingBox group clips.
pub(super) fn elements_bbox(els: &[SvgElement], base: SvgTransform) -> Option<Rect> {
    fn union(acc: &mut Option<Rect>, r: Rect) {
        match acc {
            None => *acc = Some(r),
            Some(a) => {
                let x0 = a.x.min(r.x);
                let y0 = a.y.min(r.y);
                let x1 = (a.x + a.width).max(r.x + r.width);
                let y1 = (a.y + a.height).max(r.y + r.height);
                *a = Rect::new(x0, y0, x1 - x0, y1 - y0);
            }
        }
    }
    fn rec(els: &[SvgElement], base: SvgTransform, acc: &mut Option<Rect>) {
        for el in els {
            match el {
                SvgElement::Shape(s) => {
                    let tf = base.then(s.transform.unwrap_or_default());
                    if let Some(bb) = tf.apply_path(&s.path).bounding_box() {
                        union(acc, bb);
                    }
                }
                SvgElement::Group(g) => {
                    let inner = base.then(g.transform.unwrap_or_default());
                    rec(&g.children, inner, acc);
                }
                SvgElement::Image(img) => {
                    let tf = base.then(img.transform.unwrap_or_default());
                    let r = &img.rect;
                    let corners = [
                        (r.x, r.y),
                        (r.x + r.width, r.y),
                        (r.x, r.y + r.height),
                        (r.x + r.width, r.y + r.height),
                    ];
                    let mut min_x = f32::INFINITY;
                    let mut min_y = f32::INFINITY;
                    let mut max_x = f32::NEG_INFINITY;
                    let mut max_y = f32::NEG_INFINITY;
                    for (x, y) in corners {
                        let (px, py) = tf.apply(x, y);
                        min_x = min_x.min(px);
                        min_y = min_y.min(py);
                        max_x = max_x.max(px);
                        max_y = max_y.max(py);
                    }
                    if min_x.is_finite()
                        && min_y.is_finite()
                        && max_x.is_finite()
                        && max_y.is_finite()
                    {
                        union(acc, Rect::new(min_x, min_y, max_x - min_x, max_y - min_y));
                    }
                }
                SvgElement::Text(t) => {
                    let tf = base.then(t.transform.unwrap_or_default());
                    // Approximate advance box from the run's anchor/size;
                    // enough for an objectBoundingBox reference region.
                    let w = t.content.chars().count() as f32 * t.font_size.max(0.0) * 0.6;
                    let h = t.font_size.max(0.0);
                    let corners = [
                        (t.x, t.y - h),
                        (t.x + w, t.y - h),
                        (t.x, t.y),
                        (t.x + w, t.y),
                    ];
                    let mut min_x = f32::INFINITY;
                    let mut min_y = f32::INFINITY;
                    let mut max_x = f32::NEG_INFINITY;
                    let mut max_y = f32::NEG_INFINITY;
                    for (x, y) in corners {
                        let (px, py) = tf.apply(x, y);
                        min_x = min_x.min(px);
                        min_y = min_y.min(py);
                        max_x = max_x.max(px);
                        max_y = max_y.max(py);
                    }
                    if min_x.is_finite()
                        && min_y.is_finite()
                        && max_x.is_finite()
                        && max_y.is_finite()
                    {
                        union(acc, Rect::new(min_x, min_y, max_x - min_x, max_y - min_y));
                    }
                }
            }
        }
    }
    let mut acc = None;
    rec(els, base, &mut acc);
    acc
}

/// Upper bound on pattern tile cells emitted for one shape (F-025). A
/// microscopic tile over a huge shape would otherwise explode the
/// command stream; cells past the cap are simply not drawn.
pub(super) const MAX_PATTERN_CELLS: usize = 16384;
