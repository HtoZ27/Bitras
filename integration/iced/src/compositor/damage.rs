//! Damage tracking: per-command paint bounds, changed-span
//! scanning and rect merging (split from `compositor.rs`,
//! WP-19 pure move). Only `damage_rects` is used by the
//! parent module; everything else is section-private.

use super::*;

/// Paint bounds of one command under matrix `m` (column-major 4x4):
/// `Skip` = paints nothing, `Rect` = conservative device-space bounds,
/// `Full` = cannot bound (forces a full redraw).
enum CmdBounds {
    Skip,
    Rect(Rect),
    Full,
}

fn apply_mat(m: &[f32; 16], x: f32, y: f32) -> Option<(f32, f32)> {
    let w = m[3] * x + m[7] * y + m[15];
    if w.abs() < 1e-6 || !w.is_finite() {
        return None;
    }
    Some((
        (m[0] * x + m[4] * y + m[12]) / w,
        (m[1] * x + m[5] * y + m[13]) / w,
    ))
}

/// Column-major `a o b` (apply `b` first), matching backend composition.
fn mat_mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0;
            for k in 0..4 {
                sum += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    out
}

fn corners_bbox(rect: Rect, m: &[f32; 16]) -> Option<Rect> {
    let pts = [
        (rect.x, rect.y),
        (rect.x + rect.width, rect.y),
        (rect.x + rect.width, rect.y + rect.height),
        (rect.x, rect.y + rect.height),
    ];
    let mut acc: Option<Rect> = None;
    for (x, y) in pts {
        let (tx, ty) = apply_mat(m, x, y)?;
        acc = Some(match acc {
            None => Rect::new(tx, ty, 0.0, 0.0),
            Some(b) => {
                let x0 = b.x.min(tx);
                let y0 = b.y.min(ty);
                let x1 = (b.x + b.width).max(tx);
                let y1 = (b.y + b.height).max(ty);
                Rect::new(x0, y0, x1 - x0, y1 - y0)
            }
        });
    }
    acc
}

fn rotated_rect_bbox(rect: Rect, rotation: f32) -> Rect {
    if rotation == 0.0 || !rotation.is_finite() {
        return rect;
    }
    let (sin, cos) = rotation.sin_cos();
    let cx = rect.x + rect.width * 0.5;
    let cy = rect.y + rect.height * 0.5;
    let mut acc: Option<Rect> = None;
    for (x, y) in [
        (rect.x, rect.y),
        (rect.x + rect.width, rect.y),
        (rect.x + rect.width, rect.y + rect.height),
        (rect.x, rect.y + rect.height),
    ] {
        let dx = x - cx;
        let dy = y - cy;
        let tx = cx + dx * cos - dy * sin;
        let ty = cy + dx * sin + dy * cos;
        acc = Some(match acc {
            None => Rect::new(tx, ty, 0.0, 0.0),
            Some(b) => {
                let x0 = b.x.min(tx);
                let y0 = b.y.min(ty);
                let x1 = (b.x + b.width).max(tx);
                let y1 = (b.y + b.height).max(ty);
                Rect::new(x0, y0, x1 - x0, y1 - y0)
            }
        });
    }
    acc.expect("four corners always produce a box")
}

/// Union bbox of a rect and its rotation about its center
/// (mirrors the batcher's `svg_union_rect`; see there).
fn svg_union_rect(rect: &Rect, rotation: f32) -> Rect {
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

fn inflated(r: Rect, by: f32) -> Rect {
    Rect::new(r.x - by, r.y - by, r.width + by * 2.0, r.height + by * 2.0)
}

fn finite_nonneg(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

/// Mirrors the batcher's stroke reach (see
/// `core::render_graph::batcher`): miter joins extend to
/// `width/2 * miter_limit`; other joins/caps stay within the
/// square-cap corner `width * sqrt(2) / 2`.
fn stroke_pad_radius(stroke: &bitras_core::scene::PathStroke) -> f32 {
    let w = finite_nonneg(stroke.width);
    match stroke.join {
        bitras_core::geometry::StrokeJoin::Miter => {
            let limit = if stroke.miter_limit.is_finite() && stroke.miter_limit >= 1.0 {
                stroke.miter_limit
            } else {
                bitras_core::scene::DEFAULT_MITER_LIMIT
            };
            w * 0.5 * limit
        }
        _ => w * std::f32::consts::FRAC_1_SQRT_2,
    }
}

fn command_bounds(cmd: &RenderCommand, eff: &[f32; 16]) -> CmdBounds {
    match cmd {
        RenderCommand::FillRect { rect, .. } | RenderCommand::FillGradient { rect, .. } => {
            match corners_bbox(*rect, eff) {
                Some(b) => CmdBounds::Rect(b),
                None => CmdBounds::Full,
            }
        }
        RenderCommand::FillGradientTransformed {
            rect, transform, ..
        } => {
            let composed = mat_mul(eff, transform);
            match corners_bbox(*rect, &composed) {
                Some(b) => CmdBounds::Rect(b),
                None => CmdBounds::Full,
            }
        }
        RenderCommand::StrokeRect {
            rect,
            width,
            border_radius: _,
            ..
        } => match corners_bbox(inflated(*rect, width * 0.5 + 1.0), eff) {
            Some(b) => CmdBounds::Rect(b),
            None => CmdBounds::Full,
        },
        // The rect here is the renderer's layout bounds, so even
        // unwrapped single-line text is bounded by it (plus the
        // ink/AA pad below). Pattern fills tint glyphs in place;
        // they do not move ink outside the layout bounds.
        RenderCommand::DrawTextRun {
            rect,
            font_size,
            letter_spacing,
            ..
        } => match corners_bbox(
            inflated(
                *rect,
                finite_nonneg(*font_size) * 0.75 + finite_nonneg(*letter_spacing) + 2.0,
            ),
            eff,
        ) {
            Some(b) => CmdBounds::Rect(b),
            None => CmdBounds::Full,
        },
        // F-131: on-path text bounds by its path bbox padded by the
        // glyph ink reach around the path (ascenders/descenders).
        RenderCommand::DrawTextRunOnPath {
            path, font_size, ..
        } => match path.bounding_box() {
            Some(bb) => match corners_bbox(inflated(bb, finite_nonneg(*font_size) * 2.0), eff) {
                Some(b) => CmdBounds::Rect(b),
                None => CmdBounds::Full,
            },
            None => CmdBounds::Full,
        },
        RenderCommand::DrawImage { rect, rotation, .. } => {
            let local = rotated_rect_bbox(*rect, *rotation);
            match corners_bbox(local, eff) {
                Some(b) => CmdBounds::Rect(b),
                None => CmdBounds::Full,
            }
        }
        RenderCommand::DrawShadow { rect, shadow } => {
            match corners_bbox(
                inflated(*rect, finite_nonneg(shadow.blur_radius) * 3.0 + 2.0),
                eff,
            ) {
                Some(b) => CmdBounds::Rect(b),
                None => CmdBounds::Full,
            }
        }
        RenderCommand::DrawGlass {
            rect, blur_radius, ..
        }
        | RenderCommand::BackdropFilter {
            rect, blur_radius, ..
        } => match corners_bbox(
            inflated(*rect, finite_nonneg(*blur_radius) * 8.0 + 2.0),
            eff,
        ) {
            Some(b) => CmdBounds::Rect(b),
            None => CmdBounds::Full,
        },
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
                let (x0, y0) = (
                    rect.x.min(optics.shape_b_rect[0]),
                    rect.y.min(optics.shape_b_rect[1]),
                );
                let (x1, y1) = (
                    (rect.x + rect.width).max(optics.shape_b_rect[0] + optics.shape_b_rect[2]),
                    (rect.y + rect.height).max(optics.shape_b_rect[1] + optics.shape_b_rect[3]),
                );
                Rect::new(x0, y0, x1 - x0, y1 - y0)
            } else {
                *rect
            };
            let reach = if optics.physical {
                bitras_core::physical_glass::reach_for(&optics.settings)
            } else {
                0.0
            };
            let pad = (finite_nonneg(*blur_radius) * 8.0 + 2.0).max(reach + 2.0);
            match corners_bbox(inflated(local, pad), eff) {
                Some(b) => CmdBounds::Rect(b),
                None => CmdBounds::Full,
            }
        }
        // F-123: custom shader paints exactly its rect.
        // F-124: surfaces are full-frame; boundary/draw commands
        // have no tight rect (draw = full, push/pop = skip).
        RenderCommand::PushSurface { .. } | RenderCommand::PopSurface => CmdBounds::Skip,
        RenderCommand::DrawSurface { .. } => CmdBounds::Full,
        RenderCommand::DrawCustomShader { rect, .. } => match corners_bbox(*rect, eff) {
            Some(b) => CmdBounds::Rect(b),
            None => CmdBounds::Full,
        },
        RenderCommand::FillPath { path, .. } => match path.bounding_box() {
            Some(bb) => match corners_bbox(bb, eff) {
                Some(b) => CmdBounds::Rect(b),
                None => CmdBounds::Full,
            },
            None => CmdBounds::Skip,
        },
        RenderCommand::StrokePath { path, stroke } => match path.bounding_box() {
            Some(bb) => {
                // Transform first, then pad in device space (mirrors
                // core's `cmd_bounds`): the local width must be scaled
                // *up* by the transform, including the miter reach.
                // The `.max(1.0)` keeps non-scaling strokes (painted at
                // device width) covered under shrinking transforms.
                let scale = (eff[0] * eff[0] + eff[1] * eff[1])
                    .max(eff[4] * eff[4] + eff[5] * eff[5])
                    .sqrt()
                    .max(1.0);
                match corners_bbox(bb, eff) {
                    Some(b) => {
                        CmdBounds::Rect(inflated(b, stroke_pad_radius(stroke) * scale + 1.0))
                    }
                    None => CmdBounds::Full,
                }
            }
            None => CmdBounds::Skip,
        },
        // WP-04: every backend clips DrawSvg painting to the
        // destination rect, so the rotated/unrotated union bbox
        // (rotation is feature-gated per backend) bounds it.
        RenderCommand::DrawSvg { rect, rotation, .. } => {
            let bb = svg_union_rect(rect, *rotation);
            match corners_bbox(bb, eff) {
                Some(b) => CmdBounds::Rect(inflated(b, 2.0)),
                None => CmdBounds::Full,
            }
        }
        RenderCommand::SetClipPath { .. }
        | RenderCommand::ResetClipPath
        | RenderCommand::PushTransform { .. }
        | RenderCommand::PopTransform
        | RenderCommand::PushLayer { .. }
        | RenderCommand::PopLayer
        | RenderCommand::PushMask { .. }
        | RenderCommand::PopMask => CmdBounds::Skip,
    }
}

/// Scan `list[0..to]`, tracking the transform stack the way backends do,
/// and collect paint bounds for commands in `[from, to)`. `None` = the
/// span cannot be bounded (full redraw).
fn scan_span_bounds(
    list: &[RenderCommand],
    from: usize,
    to: usize,
    out: &mut Vec<Rect>,
) -> Option<()> {
    const IDENTITY: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let mut stack: Vec<[f32; 16]> = Vec::new();
    for (i, cmd) in list.iter().enumerate().take(to) {
        if let RenderCommand::PushTransform { matrix } = cmd {
            let composed = match stack.last() {
                None => *matrix,
                Some(parent) => mat_mul(parent, matrix),
            };
            stack.push(composed);
            continue;
        }
        if matches!(cmd, RenderCommand::PopTransform) {
            stack.pop();
            continue;
        }
        if i < from {
            continue;
        }
        let eff = stack.last().unwrap_or(&IDENTITY);
        match command_bounds(cmd, eff) {
            CmdBounds::Skip => {}
            CmdBounds::Rect(r) => out.push(r),
            CmdBounds::Full => return None,
        }
    }
    Some(())
}

/// Like `scan_span_bounds`, but only collects bounds for the
/// ascending `changed` indices (transform stack still tracked from
/// the start of the list so effective matrices are correct). The
/// indices come from `changed_span_commands`, which walks both lists
/// monotonically, so they are strictly ascending by construction.
fn scan_changed_bounds(
    list: &[RenderCommand],
    changed: &[usize],
    out: &mut Vec<Rect>,
) -> Option<()> {
    const IDENTITY: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let mut stack: Vec<[f32; 16]> = Vec::new();
    let mut changed_iter = changed.iter();
    let mut next_changed = changed_iter.next().copied();
    debug_assert!(changed.windows(2).all(|w| w[0] < w[1]));
    for (i, cmd) in list.iter().enumerate() {
        if let RenderCommand::PushTransform { matrix } = cmd {
            let composed = match stack.last() {
                None => *matrix,
                Some(parent) => mat_mul(parent, matrix),
            };
            stack.push(composed);
            continue;
        }
        if matches!(cmd, RenderCommand::PopTransform) {
            stack.pop();
            continue;
        }
        if next_changed != Some(i) {
            continue;
        }
        next_changed = changed_iter.next().copied();
        let eff = stack.last().unwrap_or(&IDENTITY);
        match command_bounds(cmd, eff) {
            CmdBounds::Skip => {}
            CmdBounds::Rect(r) => out.push(r),
            CmdBounds::Full => return None,
        }
    }
    Some(())
}

fn is_state_command(cmd: &RenderCommand) -> bool {
    matches!(
        cmd,
        RenderCommand::PushTransform { .. }
            | RenderCommand::PopTransform
            | RenderCommand::SetClipPath { .. }
            | RenderCommand::ResetClipPath
            | RenderCommand::PushLayer { .. }
            | RenderCommand::PopLayer
            | RenderCommand::PushMask { .. }
            | RenderCommand::PopMask
            | RenderCommand::PushSurface { .. }
            | RenderCommand::PopSurface
            | RenderCommand::DrawSurface { .. }
    )
}

/// Greedy alignment of the changed span: returns indices (per list)
/// that differ, plus a fallback flag when any differing command is
/// state-affecting (see `damage_rects`).
fn changed_span_commands(
    prev: &[RenderCommand],
    cur: &[RenderCommand],
    from: usize,
    prev_end: usize,
    cur_end: usize,
) -> (Vec<usize>, Vec<usize>, bool) {
    let mut changed_prev = Vec::new();
    let mut changed_cur = Vec::new();
    let (mut i, mut j) = (from, from);
    while i < prev_end || j < cur_end {
        if i < prev_end && j < cur_end && prev[i] == cur[j] {
            i += 1;
            j += 1;
            continue;
        }
        // Differing heads: state changes fall back to the span union.
        if (i < prev_end && is_state_command(&prev[i]))
            || (j < cur_end && is_state_command(&cur[j]))
        {
            return (changed_prev, changed_cur, true);
        }
        // Single deletion (prev extra) or insertion (cur extra)?
        if i + 1 < prev_end && j < cur_end && prev[i + 1] == cur[j] {
            if is_state_command(&prev[i]) {
                return (changed_prev, changed_cur, true);
            }
            changed_prev.push(i);
            i += 1;
            continue;
        }
        if j + 1 < cur_end && i < prev_end && prev[i] == cur[j + 1] {
            if is_state_command(&cur[j]) {
                return (changed_prev, changed_cur, true);
            }
            changed_cur.push(j);
            j += 1;
            continue;
        }
        if i < prev_end {
            changed_prev.push(i);
            i += 1;
        }
        if j < cur_end {
            changed_cur.push(j);
            j += 1;
        }
    }
    (changed_prev, changed_cur, false)
}

/// Merge overlapping/touching rects to a fixpoint. Each pass
/// folds every later rect that overlaps/touches an earlier one
/// into it; passes repeat because a fold can grow a rect into
/// one already passed. Damage rect counts are small, so the
/// quadratic scan is intentional.
fn merge_rects(mut rects: Vec<Rect>) -> Vec<Rect> {
    fn overlaps(a: Rect, b: Rect) -> bool {
        a.x <= b.x + b.width
            && b.x <= a.x + a.width
            && a.y <= b.y + b.height
            && b.y <= a.y + a.height
    }
    fn union(a: Rect, b: Rect) -> Rect {
        let x0 = a.x.min(b.x);
        let y0 = a.y.min(b.y);
        let x1 = (a.x + a.width).max(b.x + b.width);
        let y1 = (a.y + a.height).max(b.y + b.height);
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
    loop {
        let mut merged_any = false;
        let mut i = 0;
        while i < rects.len() {
            let mut j = i + 1;
            while j < rects.len() {
                if overlaps(rects[i], rects[j]) {
                    rects[i] = union(rects[i], rects[j]);
                    rects.remove(j);
                    merged_any = true;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
        if !merged_any {
            break;
        }
    }
    rects
}

/// Partial-damage rects (device pixels) covering everything that changed
/// between `prev` and `cur`, or `None` for a full redraw (F-028, #56).
/// The common prefix/suffix is unchanged; the changed span's bounds are
/// unioned from both lists (transform-aware). Anything unbounded, or
/// covering most of the surface, degrades to a full redraw.
pub(super) fn damage_rects(
    prev: &[RenderCommand],
    cur: &[RenderCommand],
    size: (u32, u32),
) -> Option<Vec<Rect>> {
    if prev.is_empty() || cur.is_empty() {
        return None;
    }
    let mut p = 0;
    while p < prev.len() && p < cur.len() && prev[p] == cur[p] {
        p += 1;
    }
    let mut s = 0;
    while s < prev.len() - p
        && s < cur.len() - p
        && prev[prev.len() - 1 - s] == cur[cur.len() - 1 - s]
    {
        s += 1;
    }
    if p >= prev.len() && p >= cur.len() {
        return None; // identical; caller handles the skip
    }
    let prev_end = prev.len() - s;
    let cur_end = cur.len() - s;
    let mut raw: Vec<Rect> = Vec::new();
    // Only bounds of commands that actually changed need repainting;
    // unchanged commands inside the span (e.g. between a changed fill
    // and a changed label, which the batcher groups far apart) must
    // not inflate the damage area. State-affecting changes (transform
    // /clip/layer/surface stacks) fall back to the conservative
    // whole-span union, since effective bounds of later commands
    // depend on that state.
    let (changed_prev, changed_cur, fallback) =
        changed_span_commands(prev, cur, p, prev_end, cur_end);
    if fallback {
        scan_span_bounds(prev, p, prev_end, &mut raw)?;
        scan_span_bounds(cur, p, cur_end, &mut raw)?;
    } else {
        scan_changed_bounds(prev, &changed_prev, &mut raw)?;
        scan_changed_bounds(cur, &changed_cur, &mut raw)?;
    }
    let (w, h) = (size.0 as f32, size.1 as f32);
    let mut rects: Vec<Rect> = Vec::new();
    for r in raw {
        // 2px physical expansion (iced damage::physical parity): AA
        // spill at shape edges must be repainted and read back too.
        let r = inflated(r, 2.0);
        let x0 = r.x.max(0.0).min(w);
        let y0 = r.y.max(0.0).min(h);
        let x1 = (r.x + r.width).max(0.0).min(w);
        let y1 = (r.y + r.height).max(0.0).min(h);
        if x1 > x0 && y1 > y0 {
            rects.push(Rect::new(x0, y0, x1 - x0, y1 - y0));
        }
    }
    if rects.is_empty() {
        return None;
    }
    let mut merged = merge_rects(rects);
    if merged.len() > 16 {
        let x0 = merged.iter().map(|r| r.x).fold(f32::INFINITY, f32::min);
        let y0 = merged.iter().map(|r| r.y).fold(f32::INFINITY, f32::min);
        let x1 = merged
            .iter()
            .map(|r| r.x + r.width)
            .fold(f32::NEG_INFINITY, f32::max);
        let y1 = merged
            .iter()
            .map(|r| r.y + r.height)
            .fold(f32::NEG_INFINITY, f32::max);
        merged = vec![Rect::new(x0, y0, x1 - x0, y1 - y0)];
    }
    // Damage covering most of the surface saves nothing over a full
    // redraw (and risks more than it gains): degrade.
    let area: f32 = merged.iter().map(|r| r.width * r.height).sum();
    if area > 0.6 * w * h {
        return None;
    }
    Some(merged)
}
