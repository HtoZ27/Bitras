//! Batcher paint-bounds helpers (split from
//! `batcher.rs`, WP-19 pure move).

use super::*;

/// Union bbox of a rect and its rotation about its center.
/// Used for `DrawSvg` damage bounds: every backend now clips
/// painting to the destination rect (WP-04 root clip), but
/// geometric rotation is feature-gated per backend, so the
/// bound covers both the rotated and unrotated interpretations.
pub(super) fn svg_union_rect(rect: &Rect, rotation: f32) -> Rect {
    if !rotation.is_finite() || rotation == 0.0 {
        return *rect;
    }
    let (sin, cos) = rotation.sin_cos();
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + rect.height * 0.5;
    let (mut x0, mut y0) = (rect.x, rect.y);
    let (mut x1, mut y1) = (rect.x + rect.width, rect.y + rect.height);
    for &(x, y) in &[
        (rect.x, rect.y),
        (rect.x + rect.width, rect.y),
        (rect.x + rect.width, rect.y + rect.height),
        (rect.x, rect.y + rect.height),
    ] {
        let (dx, dy) = (x - cx, y - cy);
        let (rx, ry) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
        x0 = x0.min(rx);
        y0 = y0.min(ry);
        x1 = x1.max(rx);
        y1 = y1.max(ry);
    }
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

pub(super) fn expand(r: Rect, pad: f32) -> Rect {
    Rect::new(
        r.x - pad,
        r.y - pad,
        r.width + pad * 2.0,
        r.height + pad * 2.0,
    )
}
pub(super) fn xform_rect(r: &Rect, m: Option<&[f32; 16]>) -> Rect {
    apply_transform_to_rect(r, m.copied())
}
pub(super) fn path_bounds(p: &Path2D, m: Option<&[f32; 16]>) -> Option<Rect> {
    match m {
        None => p.bounding_box(),
        Some(m) => apply_transform_to_path(p, Some(*m)).bounding_box(),
    }
}
/// Worst-case linear scale of an optional transform (1.0 = identity),
/// for estimating device-space stroke spill under a transform stack.
pub(super) fn transform_scale(m: Option<&[f32; 16]>) -> f32 {
    match m {
        None => 1.0,
        Some(m) => m[0].hypot(m[1]).max(m[4].hypot(m[5])).max(1.0),
    }
}

/// Sanitized miter ratio: invalid values fall back to the SVG default
/// (mirrors `crate::tessellate::sanitize_miter_limit`).
pub(super) fn sanitized_miter_limit(limit: f32) -> f32 {
    if limit.is_finite() && limit >= 1.0 {
        limit
    } else {
        crate::scene::DEFAULT_MITER_LIMIT
    }
}

/// Distance from the path centerline that stroke ink can reach, in
/// path-local units: miter joins extend to `width/2 * miter_limit`
/// (the documented meaning of `PathStroke::miter_limit`), while
/// bevel/round joins stay within `width/2` from the vertex and the
/// farthest point is a square-cap corner at `width * sqrt(2) / 2`.
pub(super) fn stroke_pad_radius(stroke: &crate::scene::PathStroke) -> f32 {
    let w = if stroke.width.is_finite() {
        stroke.width.max(0.0)
    } else {
        0.0
    };
    match stroke.join {
        crate::geometry::StrokeJoin::Miter => w * 0.5 * sanitized_miter_limit(stroke.miter_limit),
        _ => w * std::f32::consts::FRAC_1_SQRT_2,
    }
}

/// Finite, non-negative value for bounds padding (blur/font sizes).
pub(super) fn finite_nonneg(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}
pub(super) fn cmd_bounds(cmd: &RenderCommand, m: Option<&[f32; 16]>) -> Option<Rect> {
    match cmd {
        RenderCommand::FillRect { rect, .. } | RenderCommand::FillGradient { rect, .. } => {
            Some(xform_rect(rect, m))
        }
        // Centered stroke spills width/2 (plus AA) outside the rect --
        // band assignment and layer bounds must include the spill.
        // The pad is in device space, so scale by the transform.
        RenderCommand::StrokeRect { rect, width, .. } => {
            let pad = width * 0.5 * transform_scale(m) + 1.0;
            Some(expand(xform_rect(rect, m), pad))
        }
        RenderCommand::FillGradientTransformed {
            rect, transform, ..
        } => {
            // Compose with the active stack transform so bounds stay
            // device-space even when nested (over-inclusion is safe).
            let composed = match m {
                Some(parent) => crate::geometry::mat4_mul(parent, transform),
                None => *transform,
            };
            Some(apply_transform_to_rect(rect, Some(composed)))
        }
        RenderCommand::FillPath { path, .. } => path_bounds(path, m),
        RenderCommand::StrokePath { path, stroke } => {
            let pad = stroke_pad_radius(stroke) * transform_scale(m) + 1.0;
            path_bounds(path, m).map(|b| expand(b, pad))
        }
        RenderCommand::DrawTextRun {
            rect,
            font_size,
            wrapping,
            letter_spacing,
            pattern_fill,
            ..
        } => {
            // Unwrapped/pattern-sampled text can paint outside its rect
            // (the layer-bounds pass already falls back for these).
            if *wrapping == crate::scene::TextWrap::None || pattern_fill.is_some() {
                None
            } else {
                let spacing = if letter_spacing.is_finite() {
                    letter_spacing.abs()
                } else {
                    0.0
                };
                let pad = (finite_nonneg(*font_size) * 0.75 + spacing + 2.0) * transform_scale(m);
                Some(expand(xform_rect(rect, m), pad))
            }
        }
        RenderCommand::DrawTextRunOnPath {
            path, font_size, ..
        } => path_bounds(path, m).map(|b| expand(b, finite_nonneg(*font_size) * 2.0)),
        RenderCommand::DrawImage { rect, rotation, .. } => {
            let rot = rect.rotation_about_center(*rotation);
            let composed = match (m, rot) {
                (Some(t), Some(r)) => Some(crate::geometry::mat4_mul(t, &r)),
                (Some(t), None) => Some(*t),
                (None, Some(r)) => Some(r),
                (None, None) => None,
            };
            Some(xform_rect(rect, composed.as_ref()))
        }
        RenderCommand::DrawSvg { rect, rotation, .. } => {
            Some(expand(xform_rect(&svg_union_rect(rect, *rotation), m), 2.0))
        }
        RenderCommand::DrawGlass {
            rect, blur_radius, ..
        } => Some(expand(
            xform_rect(rect, m),
            finite_nonneg(*blur_radius) * 3.0 + 2.0,
        )),
        RenderCommand::DrawLitGlass {
            rect,
            blur_radius,
            optics,
            ..
        } => {
            let local = if optics.physical
                && optics.shape_b_rect[2] > 0.0
                && optics.shape_b_rect[3] > 0.0
            {
                let b = Rect::new(
                    optics.shape_b_rect[0],
                    optics.shape_b_rect[1],
                    optics.shape_b_rect[2],
                    optics.shape_b_rect[3],
                );
                Rect::new(
                    rect.x.min(b.x),
                    rect.y.min(b.y),
                    (rect.x + rect.width).max(b.x + b.width) - rect.x.min(b.x),
                    (rect.y + rect.height).max(b.y + b.height) - rect.y.min(b.y),
                )
            } else {
                *rect
            };
            let ts = transform_scale(m);
            let reach = if optics.physical {
                crate::physical_glass::reach_for(&optics.settings) * ts
            } else {
                0.0
            };
            let pad = (finite_nonneg(*blur_radius) * 2.0 * ts).max(reach) + 2.0;
            Some(expand(xform_rect(&local, m), pad))
        }
        RenderCommand::DrawShadow { rect, shadow } => {
            // `rect` already includes `shadow.offset` (batcher contract);
            // do not apply it a second time here.
            Some(expand(
                xform_rect(rect, m),
                finite_nonneg(shadow.blur_radius) * 3.0 + 2.0,
            ))
        }
        _ => None,
    }
}

/// Per-command device-space bounds for an emitted stream: the same
/// computation `apply_layer_bounds` unions into layer rects.
/// Control commands and commands without geometry yield `None`.
/// Backends use this to assign commands to horizontal bands
/// without replaying out-of-band work (multithreading plan P3).
pub fn command_bounds(commands: &[RenderCommand]) -> Vec<Option<Rect>> {
    let mut xforms: Vec<[f32; 16]> = Vec::new();
    let mut out = Vec::with_capacity(commands.len());
    for cmd in commands {
        match cmd {
            RenderCommand::PushTransform { matrix } => {
                let composed = match xforms.last() {
                    Some(parent) => crate::geometry::mat4_mul(parent, matrix),
                    None => *matrix,
                };
                xforms.push(composed);
                out.push(None);
            }
            RenderCommand::PopTransform => {
                xforms.pop();
                out.push(None);
            }
            _ => out.push(cmd_bounds(cmd, xforms.last())),
        }
    }
    out
}

/// F-238 (eval D-31) recording pass: walk the emitted stream with a
/// transform stack, union each layer's paint bounds, and write them
/// (padded by blur support + AA) into the matching `PushLayer`.
/// Layers whose content the software origin path cannot size
/// (active clip at push time, pattern-filled or unwrapped text)
/// keep `rect: None` (full-surface fallback).
pub(super) fn apply_layer_bounds(commands: &mut [RenderCommand]) {
    struct Frame {
        cmd_idx: usize,
        bounds: Option<Rect>,
        /// Total symmetric bleed pad from every filter field (B4#5).
        pad: f32,
        offset: [f32; 2],
        fallback: bool,
    }
    fn finite_rect(r: Rect) -> bool {
        r.x.is_finite()
            && r.y.is_finite()
            && r.width.is_finite()
            && r.height.is_finite()
            && r.width >= 0.0
            && r.height >= 0.0
    }
    fn union(a: Option<Rect>, b: Rect) -> Option<Rect> {
        Some(match a {
            None => b,
            Some(a) => {
                let x0 = a.x.min(b.x);
                let y0 = a.y.min(b.y);
                let x1 = (a.x + a.width).max(b.x + b.width);
                let y1 = (a.y + a.height).max(b.y + b.height);
                Rect::new(x0, y0, x1 - x0, y1 - y0)
            }
        })
    }
    let mut frames: Vec<Frame> = Vec::new();
    let mut xforms: Vec<[f32; 16]> = Vec::new();
    let mut clip_depth = 0usize;
    let mut resolved: Vec<(usize, Rect)> = Vec::new();
    for (i, cmd) in commands.iter().enumerate() {
        match cmd {
            RenderCommand::PushTransform { matrix } => {
                let composed = match xforms.last() {
                    Some(parent) => crate::geometry::mat4_mul(parent, matrix),
                    None => *matrix,
                };
                xforms.push(composed);
            }
            RenderCommand::PopTransform => {
                xforms.pop();
            }
            RenderCommand::SetClipPath { .. } => clip_depth += 1,
            RenderCommand::ResetClipPath => clip_depth = 0,
            RenderCommand::PushLayer {
                blur,
                offset,
                morphology,
                convolve,
                displacement,
                ..
            } => {
                // B4#5: bleed from every spatial filter, not just blur.
                let mut pad = finite_nonneg(*blur) * 3.0 + 2.0;
                if let Some(m) = morphology {
                    pad = pad.max(finite_nonneg(m.radius[0]).max(finite_nonneg(m.radius[1])));
                }
                if let Some(c) = convolve {
                    let kw = c.order.0.saturating_sub(1) as f32 * 0.5;
                    let kh = c.order.1.saturating_sub(1) as f32 * 0.5;
                    pad = pad.max(kw.max(kh));
                }
                if let Some(d) = displacement {
                    pad = pad.max(finite_nonneg(d.scale).abs());
                }
                frames.push(Frame {
                    cmd_idx: i,
                    bounds: None,
                    pad,
                    offset: *offset,
                    fallback: clip_depth > 0,
                });
            }
            RenderCommand::PopLayer => {
                if let Some(f) = frames.pop() {
                    // B4#1/B10#5: the child's expanded, offset bounds
                    // propagate to the parent (not the raw bounds);
                    // a fallback child poisons the parent too.
                    let expanded = f.bounds.filter(|b| finite_rect(*b)).map(|b| {
                        let e = expand(b, f.pad);
                        Rect::new(e.x + f.offset[0], e.y + f.offset[1], e.width, e.height)
                    });
                    if !f.fallback {
                        if let Some(b) = expanded {
                            resolved.push((f.cmd_idx, b));
                        }
                    }
                    if let Some(parent) = frames.last_mut() {
                        if f.fallback {
                            parent.fallback = true;
                        } else if let Some(b) = expanded {
                            parent.bounds = union(parent.bounds, b);
                        }
                    }
                }
            }
            _ => {
                if let Some(top) = frames.last_mut() {
                    match cmd {
                        // Pattern sampling and unwrapped text overflow
                        // are not boundable by their rects: fall back.
                        RenderCommand::DrawTextRun {
                            pattern_fill: Some(_),
                            ..
                        }
                        | RenderCommand::DrawTextRun {
                            wrapping: crate::scene::TextWrap::None,
                            ..
                        } => top.fallback = true,
                        _ => {}
                    }
                    // B4#6: non-finite bounds never enter the union.
                    if let Some(b) = cmd_bounds(cmd, xforms.last()).filter(|b| finite_rect(*b)) {
                        top.bounds = union(top.bounds, b);
                    }
                }
            }
        }
    }
    for (idx, rect) in resolved {
        if let RenderCommand::PushLayer { rect: slot, .. } = &mut commands[idx] {
            *slot = Some(rect);
        }
    }
}
