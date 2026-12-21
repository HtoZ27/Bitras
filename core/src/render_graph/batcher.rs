use std::sync::Arc;

use crate::color::{Color, Gradient};
use crate::command::RenderCommand;
use crate::geometry::{Path2D, PathCommand, Rect};
use crate::scene::ClipPath;
use crate::scene::{ClipRule, Fill, ImageNode, ImageRepeat, Material, NodeKind, Scene};
use crate::tessellate::flatten_subpaths;

/// Converts a [`Scene`] into a flat list of [`RenderCommand`]s.
pub struct Batcher;

impl Default for Batcher {
    fn default() -> Self {
        Self::new()
    }
}

/// Smallest homogeneous `w` we divide by. Vertices at or below it lie on
/// the horizon (or behind the viewer); geometry is clipped there before
/// the divide instead of producing infinities.
const MIN_PERSPECTIVE_W: f32 = 1e-4;

/// Cap on projected coordinates. A vertex just above the horizon divides
/// by a tiny `w`, so the result is clamped to keep downstream tessellators
/// inside f32 range.
const MAX_PROJECTED_COORD: f32 = 1e7;

pub(super) fn apply_transform_to_path(path: &Path2D, transform: Option<[f32; 16]>) -> Path2D {
    let Some(m) = transform else {
        return path.clone();
    };
    if transform_has_perspective(&m) {
        return project_path(path, &m);
    }
    // Constant `w` folds into the affine coefficients. `m[15] == 0` has no
    // projected image; keep the legacy mapping rather than emitting NaNs.
    let inv_w = if m[15].abs() > 1e-6 { 1.0 / m[15] } else { 1.0 };
    let mut out = Path2D::new();
    let map = |x: f32, y: f32| {
        (
            (m[0] * x + m[4] * y + m[12]) * inv_w,
            (m[1] * x + m[5] * y + m[13]) * inv_w,
        )
    };
    for cmd in &path.commands {
        match *cmd {
            PathCommand::MoveTo(x, y) => {
                let (nx, ny) = map(x, y);
                out.move_to(nx, ny);
            }
            PathCommand::LineTo(x, y) => {
                let (nx, ny) = map(x, y);
                out.line_to(nx, ny);
            }
            PathCommand::QuadTo(cx, cy, x, y) => {
                let (ncx, ncy) = map(cx, cy);
                let (nx, ny) = map(x, y);
                out.quad_to(ncx, ncy, nx, ny);
            }
            PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                let (nc1x, nc1y) = map(c1x, c1y);
                let (nc2x, nc2y) = map(c2x, c2y);
                let (nx, ny) = map(x, y);
                out.cubic_to(nc1x, nc1y, nc2x, nc2y, nx, ny);
            }
            PathCommand::ConicTo(cx, cy, x, y, w) => {
                let (ncx, ncy) = map(cx, cy);
                let (nx, ny) = map(x, y);
                out.conic_to(ncx, ncy, nx, ny, w);
            }
            PathCommand::Close => {
                out.close();
            }
        }
    }
    out
}

/// Flatten, clip against `w >= MIN_PERSPECTIVE_W`, then divide.
///
/// Clipping happens in homogeneous space so a subpath crossing the horizon
/// ends at the horizon instead of wrapping around the screen.
fn project_path(path: &Path2D, m: &[f32; 16]) -> Path2D {
    let mut out = Path2D::new();
    for subpath in flatten_subpaths(path) {
        let pieces = if subpath.closed {
            project_closed_subpath(&subpath.points, m)
        } else {
            project_open_subpath(&subpath.points, m)
        };
        for piece in pieces {
            let Some(&(x0, y0)) = piece.first() else {
                continue;
            };
            out.move_to(x0, y0);
            for &(x, y) in &piece[1..] {
                out.line_to(x, y);
            }
            if subpath.closed {
                out.close();
            }
        }
    }
    out
}

fn project_homogeneous_points(
    points: &[(f32, f32)],
    m: &[f32; 16],
) -> Option<Vec<(f32, f32, f32)>> {
    let mut out = Vec::with_capacity(points.len());
    for &(x, y) in points {
        let hx = m[0] * x + m[4] * y + m[12];
        let hy = m[1] * x + m[5] * y + m[13];
        let w = m[3] * x + m[7] * y + m[15];
        if !hx.is_finite() || !hy.is_finite() || !w.is_finite() {
            return None;
        }
        out.push((hx, hy, w));
    }
    Some(out)
}

/// Intersection of a segment with the `w = MIN_PERSPECTIVE_W` plane.
fn clip_at_horizon(prev: (f32, f32, f32), cur: (f32, f32, f32)) -> (f32, f32, f32) {
    let t = (MIN_PERSPECTIVE_W - prev.2) / (cur.2 - prev.2);
    (
        prev.0 + (cur.0 - prev.0) * t,
        prev.1 + (cur.1 - prev.1) * t,
        MIN_PERSPECTIVE_W,
    )
}

fn project_closed_subpath(points: &[(f32, f32)], m: &[f32; 16]) -> Vec<Vec<(f32, f32)>> {
    let Some(hom) = project_homogeneous_points(points, m) else {
        return Vec::new();
    };
    if hom.len() < 3 {
        return Vec::new();
    }
    // Sutherland-Hodgman against the horizon plane.
    let mut clipped = Vec::with_capacity(hom.len() + 4);
    for i in 0..hom.len() {
        let cur = hom[i];
        let prev = hom[(i + hom.len() - 1) % hom.len()];
        let cur_in = cur.2 >= MIN_PERSPECTIVE_W;
        let prev_in = prev.2 >= MIN_PERSPECTIVE_W;
        if cur_in != prev_in {
            clipped.push(clip_at_horizon(prev, cur));
        }
        if cur_in {
            clipped.push(cur);
        }
    }
    if clipped.len() < 3 {
        return Vec::new();
    }
    vec![clipped
        .into_iter()
        .map(|(x, y, w)| project_homogeneous(x, y, w))
        .collect()]
}

fn project_open_subpath(points: &[(f32, f32)], m: &[f32; 16]) -> Vec<Vec<(f32, f32)>> {
    let Some(hom) = project_homogeneous_points(points, m) else {
        return Vec::new();
    };
    if hom.len() < 2 {
        return Vec::new();
    }
    let mut pieces: Vec<Vec<(f32, f32, f32)>> = Vec::new();
    let mut current: Vec<(f32, f32, f32)> = Vec::new();
    for pair in hom.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let a_in = a.2 >= MIN_PERSPECTIVE_W;
        let b_in = b.2 >= MIN_PERSPECTIVE_W;
        if a_in && b_in {
            if current.is_empty() {
                current.push(a);
            }
            current.push(b);
        } else if a_in {
            if current.is_empty() {
                current.push(a);
            }
            current.push(clip_at_horizon(a, b));
            flush_piece(&mut current, &mut pieces);
        } else if b_in {
            current.clear();
            current.push(clip_at_horizon(a, b));
            current.push(b);
        } else {
            flush_piece(&mut current, &mut pieces);
        }
    }
    flush_piece(&mut current, &mut pieces);
    pieces
        .into_iter()
        .map(|piece| {
            piece
                .into_iter()
                .map(|(x, y, w)| project_homogeneous(x, y, w))
                .collect()
        })
        .collect()
}

fn flush_piece(current: &mut Vec<(f32, f32, f32)>, pieces: &mut Vec<Vec<(f32, f32, f32)>>) {
    if current.len() >= 2 {
        pieces.push(std::mem::take(current));
    } else {
        current.clear();
    }
}

/// Clamp opacity to [0, 1], mapping NaN to 0 so an unset/invalid
/// opacity never renders at full strength. +/-Inf saturate by the clamp.
fn sanitize_opacity(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}

/// Emit one node's commands (F-265: recursive for `Group` nodes;
/// `parent_xform` composes parent-first with the node's own
/// transform, `None` at the top level so flat scenes emit exactly
/// as before).
fn emit_node(
    node: &crate::scene::Node,
    parent_xform: Option<[f32; 16]>,
    parent_clip_rect: Option<Rect>,
    parent_clips: &[(Path2D, ClipRule)],
    commands: &mut Vec<RenderCommand>,
) {
    let xform = match (parent_xform, node.transform) {
        (None, t) => t,
        (Some(p), None) => Some(p),
        (Some(p), Some(c)) => Some(crate::geometry::mat4_mul(&p, &c)),
    };
    let opacity = sanitize_opacity(node.opacity);
    // B10#7/R-037: clip rects inherit down the tree (Group.clip now
    // reaches descendants); an empty intersection culls the node.
    let clip_rect = match (parent_clip_rect, node.clip) {
        (Some(parent), Some(own)) => match parent.intersect(own) {
            Some(rect) => Some(rect),
            None => return,
        },
        (Some(parent), None) => Some(parent),
        (None, own) => own,
    };
    let has_clip_path = node.clip_path.is_some();
    let mut emitted_clip = has_clip_path;
    // B3#1/R-037: carry the complete ancestor clip stack. Backends
    // treat ResetClipPath as clear-all, so any reset must replay every
    // level (not just the immediate parent) to keep following siblings
    // and the node's own paints clipped correctly.
    let mut active_clips: Vec<(Path2D, ClipRule)> = parent_clips.to_vec();

    // Emit SetClipPath before the node's commands if clip_path is set
    if let Some(ClipPath { path, rule }) = &node.clip_path {
        active_clips.push((path.clone(), *rule));
        commands.push(RenderCommand::set_clip_path(path.clone(), *rule));
    }

    // F-053: node opacity is a GROUP opacity (audit #33
    // remainder): wrap the node's paints in an isolated layer
    // instead of distributing alpha into every paint (which
    // double-darkens overlaps). Every cull `continue` below
    // pops the layer first; the balance pop precedes the
    // clip reset so the composite still sees the node clip.
    let layer_pushed = opacity < 1.0 || node.mask_filter.is_some();
    if layer_pushed {
        // F-105: a node mask filter rides the same isolated
        // layer (blur + coverage style at composite).
        let (mf_blur, mf_style) = node
            .mask_filter
            .map_or((0.0, crate::scene::MaskStyle::Normal), |mf| {
                (mf.blur_radius.max(0.0), mf.style)
            });
        commands.push(RenderCommand::PushLayer {
            opacity,
            blend: crate::scene::BlendMode::SourceOver,
            blur: mf_blur,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: mf_style,
            rect: None,
        });
    }

    match &node.kind {
        NodeKind::Rect(rect_node) => {
            // Rotated/sheared rects cannot be represented by an
            // axis-aligned FillRect. Bake the rounded-rect geometry
            // into a path instead, preserving shape and area.
            let transformed_path = if transform_keeps_axis_alignment(xform) {
                None
            } else {
                let mut base = Path2D::new();
                base.add_rounded_rect(rect_node.rect, rect_node.border_radius);
                Some(apply_transform_to_path(&base, xform))
            };
            let r_full = match &transformed_path {
                Some(p) => match p.bounding_box() {
                    Some(bb) => bb,
                    None => {
                        if layer_pushed {
                            commands.push(RenderCommand::PopLayer);
                        }
                        reset_clip_before_skip(has_clip_path, parent_clips, commands);
                        return;
                    }
                },
                None => apply_transform_to_rect(&rect_node.rect, xform),
            };
            // A rounded rect cut by an axis-aligned clip must keep
            // its full geometry: shrinking the rect while keeping
            // the radii turns a circle into an oval. Emit the clip
            // as a path mask instead (same model as vello_cpu).
            // B10#13: glass materials take the same path-clip route
            // (shrinking would distort radii and the backdrop region).
            // B10#3: transformed (rotated/sheared/perspective) rects
            // also take the mask route -- shrinking their AABB `r`
            // cannot clip the baked path fill.
            let shape_clip = if node.clip_path.is_none()
                && (transformed_path.is_some() || rect_node.border_radius.iter().any(|r| *r > 0.0))
            {
                clip_rect.filter(|c| r_full.intersect(*c).is_some() && !rect_contains(*c, &r_full))
            } else {
                None
            };
            let r = if shape_clip.is_some() {
                r_full
            } else {
                let Some(r) = apply_clip(&r_full, clip_rect) else {
                    if layer_pushed {
                        commands.push(RenderCommand::PopLayer);
                    }
                    reset_clip_before_skip(has_clip_path, parent_clips, commands);
                    return;
                };
                r
            };
            if let Some(c) = shape_clip {
                let mut p = Path2D::new();
                p.add_rect(c);
                commands.push(RenderCommand::set_clip_path(p, ClipRule::NonZero));
                emitted_clip = true;
            }

            // F-053: node opacity rides the layer bracket, not
            // the paints.
            let fill_color = rect_node.fill.clone();

            if let Some(shadow) = &rect_node.shadow {
                // Position/crop the shadow from the *unclipped* rect:
                // a partial clip must crop the shadow via a mask, not
                // hard-intersect its rect (that sliced the blur at
                // the clip edge -- B3#9).
                let sr_full = Rect::new(
                    r_full.x + shadow.offset.0,
                    r_full.y + shadow.offset.1,
                    r_full.width,
                    r_full.height,
                );
                // Fully outside the clip: emit nothing (B3#9).
                let shadow_overlap = clip_rect.is_none_or(|c| sr_full.intersect(c).is_some());
                let shadow_wrap = shadow_overlap
                    && shape_clip.is_none()
                    && clip_rect.is_some_and(|c| !rect_contains(c, &sr_full));
                if shadow_wrap {
                    if let Some(c) = clip_rect {
                        let mut p = Path2D::new();
                        p.add_rect(c);
                        commands.push(RenderCommand::set_clip_path(p, ClipRule::NonZero));
                        emitted_clip = true;
                    }
                }
                let sr = if !shadow_overlap {
                    None
                } else if shadow_wrap || shape_clip.is_some() {
                    Some(sr_full)
                } else {
                    match clip_rect {
                        Some(c) => sr_full.intersect(c),
                        None => Some(sr_full),
                    }
                };
                if let Some(sr) = sr.filter(|s| s.width > 0.0 && s.height > 0.0) {
                    let shadow = shadow.clone();
                    commands.push(RenderCommand::draw_shadow(sr, shadow));
                }
                if shadow_wrap {
                    restore_clip_stack(commands, &active_clips);
                }
            }

            match &rect_node.material {
                Material::Glass { blur_radius, tint } => {
                    // (Node opacity rides the layer bracket, F-053.)
                    commands.push(RenderCommand::draw_glass(
                        r,
                        blur_radius.max(0.0),
                        *tint,
                        rect_node.border_radius,
                    ));
                }
                Material::LitGlass {
                    blur_radius,
                    tint,
                    optics,
                    fluence,
                    lights,
                    glass_lights,
                } => {
                    let grid = fluence.clone().or_else(|| {
                        if lights.is_empty() {
                            None
                        } else {
                            Some(crate::lighting::FluenceGrid::from_lights(
                                r,
                                lights,
                                (64, 64),
                            ))
                        }
                    });
                    commands.push(RenderCommand::draw_lit_glass_with_lights(
                        r,
                        blur_radius.max(0.0),
                        *tint,
                        rect_node.border_radius,
                        optics.sanitized(),
                        grid,
                        glass_lights.iter().map(|l| l.sanitized()).collect(),
                    ));
                }
                Material::Solid => {}
            }
            if matches!(rect_node.material, Material::Solid) {
                if let Some((handle, repeat, filter, tile_scale, pattern_tf)) = match &fill_color {
                    Fill::Image {
                        handle,
                        repeat,
                        filter,
                    } => Some((*handle, *repeat, *filter, 1.0, None)),
                    Fill::Pattern {
                        handle,
                        repeat,
                        filter,
                        tile_scale,
                        transform,
                    } => Some((*handle, *repeat, *filter, *tile_scale, *transform)),
                    _ => None,
                } {
                    // F-075/F-094: image/pattern fill -- UV cells clipped
                    // by the rounded-rect outline (like image nodes).
                    let push = xform.filter(|m| !transform_is_identity(m));
                    if rect_node.border_radius.iter().any(|&r| r > 0.0) {
                        let local = if push.is_some() { rect_node.rect } else { r };
                        let path = rounded_rect_path(&local, rect_node.border_radius);
                        let path = match push {
                            Some(m) => apply_transform_to_path(&path, Some(m)),
                            None => path,
                        };
                        commands.push(RenderCommand::set_clip_path(path, ClipRule::NonZero));
                        emitted_clip = true;
                    }
                    if let Some(m) = push {
                        commands.push(RenderCommand::push_transform(m));
                        push_image_fill_cells(
                            commands,
                            handle,
                            repeat,
                            filter,
                            rect_node.rect,
                            tile_scale,
                            pattern_tf,
                        );
                        commands.push(RenderCommand::pop_transform());
                    } else {
                        // B10#4: cells tile from the full rect under a
                        // clip mask instead of the shrunk rect (which
                        // shifted the pattern/image phase).
                        let cell_wrap = shape_clip.is_none()
                            && clip_rect.is_some_and(|c| !rect_contains(c, &r_full));
                        if cell_wrap {
                            if let Some(c) = clip_rect {
                                let mut p = Path2D::new();
                                p.add_rect(c);
                                commands.push(RenderCommand::set_clip_path(p, ClipRule::NonZero));
                                emitted_clip = true;
                            }
                        }
                        push_image_fill_cells(
                            commands,
                            handle,
                            repeat,
                            filter,
                            if cell_wrap { r_full } else { r },
                            tile_scale,
                            pattern_tf,
                        );
                        if cell_wrap {
                            restore_clip_stack(commands, &active_clips);
                        }
                    }
                } else {
                    let fill_command = match &fill_color {
                        Fill::Color(color) => match &transformed_path {
                            Some(path) => {
                                RenderCommand::fill_path(path.clone(), *color, ClipRule::NonZero)
                            }
                            None => {
                                RenderCommand::fill_rect_rounded(r, *color, rect_node.border_radius)
                            }
                        },
                        // Untransformed and axis-aligned gradients stay
                        // rect-based (translation/uniform scale are folded
                        // into the gradient coordinates). Rotation, shear
                        // and perspective keep local paint coordinates and
                        // carry the node transform so the ramp follows the
                        // shape instead of its AABB.
                        Fill::Gradient(gradient) => {
                            match xform.filter(|m| !transform_is_identity(m)) {
                                Some(m) if transform_keeps_axis_alignment(Some(m)) => {
                                    match axis_aligned_gradient(gradient, &m) {
                                        Some(g) => RenderCommand::FillGradient {
                                            rect: r,
                                            gradient: g,
                                            border_radius: rect_node.border_radius,
                                        },
                                        None => RenderCommand::fill_gradient_transformed(
                                            rect_node.rect,
                                            gradient.clone(),
                                            rect_node.border_radius,
                                            m,
                                        ),
                                    }
                                }
                                Some(m) => RenderCommand::fill_gradient_transformed(
                                    rect_node.rect,
                                    gradient.clone(),
                                    rect_node.border_radius,
                                    m,
                                ),
                                None => RenderCommand::FillGradient {
                                    rect: r,
                                    gradient: gradient.clone(),
                                    border_radius: rect_node.border_radius,
                                },
                            }
                        }
                        Fill::Image { .. } | Fill::Pattern { .. } => {
                            unreachable!("image/pattern fills handled above")
                        }
                    };
                    commands.push(fill_command);
                }
            }

            if rect_node.border_width > 0.0 {
                let bc = rect_node.border_color;
                match &transformed_path {
                    Some(path) => commands.push(RenderCommand::stroke_path(
                        path.clone(),
                        bc,
                        rect_node.border_width,
                    )),
                    None => commands.push(RenderCommand::stroke_rect_rounded(
                        r,
                        bc,
                        rect_node.border_width,
                        rect_node.border_radius,
                    )),
                }
            }
        }
        NodeKind::Text(text_node) => {
            let r_full = apply_transform_to_rect(&text_node.rect, xform);
            // A zero-area layout box (anchored canvas text carries no
            // bounding information -- ink is laid out relative to the
            // anchor) must never be culled by rect intersection.
            // Keep the anchor rect and mask via SetClipPath instead.
            let degenerate = r_full.width <= 0.0 || r_full.height <= 0.0;
            // Clipping the layout rect reflows centered/right-aligned
            // runs (the text is shaped into the clipped box). Keep
            // the full layout box and mask the glyphs instead, the
            // same way partial rounded-rect clips are handled.
            let text_clip = if node.clip_path.is_none() {
                if degenerate {
                    clip_rect
                } else {
                    clip_rect
                        .filter(|c| r_full.intersect(*c).is_some() && !rect_contains(*c, &r_full))
                }
            } else {
                None
            };
            let cr = if text_clip.is_some() || degenerate {
                r_full
            } else {
                let Some(cr) = apply_clip(&r_full, clip_rect) else {
                    if layer_pushed {
                        commands.push(RenderCommand::PopLayer);
                    }
                    reset_clip_before_skip(has_clip_path, parent_clips, commands);
                    return;
                };
                cr
            };
            if let Some(c) = text_clip {
                let mut p = Path2D::new();
                p.add_rect(c);
                commands.push(RenderCommand::set_clip_path(p, ClipRule::NonZero));
                emitted_clip = true;
            }
            let tc = text_node.color;
            // D5: keep the layout box local and hand the matrix to
            // the backend so rotation/shear stays visible instead of
            // collapsing to the projected AABB. `cr` stays the
            // screen-space box used for overlap/culling.
            let push = xform.filter(|m| !transform_is_identity(m));
            if let Some(m) = push {
                commands.push(RenderCommand::push_transform(m));
            }
            // F-045: sharp text shadow -- same run in the shadow
            // color, rect translated by the offset, painted first.
            let text_rect = if push.is_some() { text_node.rect } else { cr };
            // F-045/F-051 shared span tint: shadow and outline
            // stamps override span colors and drop decorations.
            let tinted_spans = |color: Color| -> Vec<crate::scene::TextSpan> {
                text_node
                    .spans
                    .iter()
                    .map(|s| crate::scene::TextSpan {
                        color: Some(color),
                        highlight: None,
                        underline: false,
                        strikethrough: false,
                        ..s.clone()
                    })
                    .collect()
            };
            // F-073: gradient-filled emission for the main
            // run and its embolden stamps (shadow/outline
            // keep their own solid colors).
            let pattern_fill = match &text_node.pattern_fill {
                Some(crate::scene::Fill::Image { handle, repeat, .. }) => {
                    Some(crate::command::PatternTextFill {
                        handle: *handle,
                        repeat: *repeat,
                        tile_scale: 1.0,
                        transform: None,
                    })
                }
                Some(crate::scene::Fill::Pattern {
                    handle,
                    repeat,
                    tile_scale,
                    transform,
                    ..
                }) => Some(crate::command::PatternTextFill {
                    handle: *handle,
                    repeat: *repeat,
                    tile_scale: *tile_scale,
                    transform: *transform,
                }),
                _ => None,
            };
            let emit_filled = |rect: Rect, color: Color, spans: Vec<crate::scene::TextSpan>| {
                // F-084: gradient + sdf travel together.
                RenderCommand::draw_text_run_filled(
                    &text_node.text,
                    rect,
                    text_node.font.clone(),
                    text_node.font_size,
                    color,
                    text_node.horizontal_align,
                    text_node.vertical_align,
                    text_node.direction,
                    text_node.line_height,
                    text_node.wrapping,
                    text_node.letter_spacing,
                    text_node.ellipsize,
                    spans,
                    text_node.gradient_fill.clone(),
                    text_node.sdf,
                    text_node.hinting,
                    pattern_fill,
                )
            };
            if let Some(shadow) = &text_node.shadow {
                let sc = shadow.color;
                let shadow_spans = tinted_spans(sc);
                commands.push(RenderCommand::draw_text_run(
                    &text_node.text,
                    Rect::new(
                        text_rect.x + shadow.offset.0,
                        text_rect.y + shadow.offset.1,
                        text_rect.width,
                        text_rect.height,
                    ),
                    text_node.font.clone(),
                    text_node.font_size,
                    sc,
                    text_node.horizontal_align,
                    text_node.vertical_align,
                    text_node.direction,
                    text_node.line_height,
                    text_node.wrapping,
                    text_node.letter_spacing,
                    text_node.ellipsize,
                    shadow_spans,
                    text_node.hinting,
                ));
            }
            // F-051: outline stamps -- eight offset copies under
            // the main run (above the shadow).
            if let Some(outline) = &text_node.outline {
                if outline.width.is_finite() && outline.width > 0.0 {
                    let oc = outline.color;
                    let od = outline.width * std::f32::consts::FRAC_1_SQRT_2;
                    let w = outline.width;
                    for &(dx, dy) in &[
                        (w, 0.0),
                        (-w, 0.0),
                        (0.0, w),
                        (0.0, -w),
                        (od, od),
                        (od, -od),
                        (-od, od),
                        (-od, -od),
                    ] {
                        commands.push(RenderCommand::draw_text_run(
                            &text_node.text,
                            Rect::new(
                                text_rect.x + dx,
                                text_rect.y + dy,
                                text_rect.width,
                                text_rect.height,
                            ),
                            text_node.font.clone(),
                            text_node.font_size,
                            oc,
                            text_node.horizontal_align,
                            text_node.vertical_align,
                            text_node.direction,
                            text_node.line_height,
                            text_node.wrapping,
                            text_node.letter_spacing,
                            text_node.ellipsize,
                            tinted_spans(oc),
                            text_node.hinting,
                        ));
                    }
                }
            }
            // F-071: fake-bold embolden -- four subpixel
            // stamps (N/E/S/W) under the main run in the
            // run's own colors. Offset ~ 1/32 em, clamped.
            if text_node.embolden {
                let d = (text_node.font_size * 0.03125).clamp(0.25, 2.0);
                for &(dx, dy) in &[(d, 0.0), (-d, 0.0), (0.0, d), (0.0, -d)] {
                    commands.push(emit_filled(
                        Rect::new(
                            text_rect.x + dx,
                            text_rect.y + dy,
                            text_rect.width,
                            text_rect.height,
                        ),
                        tc,
                        text_node.spans.clone(),
                    ));
                }
            }
            commands.push(emit_filled(text_rect, tc, text_node.spans.clone()));
            if push.is_some() {
                commands.push(RenderCommand::pop_transform());
            }
        }
        NodeKind::Image(image_node) => {
            let r_full = apply_transform_to_rect(&image_node.rect, xform);
            // F-012: border_radius is a rounded-rect clip (stencil/
            // mask in every backend); snap rounds the destination.
            let rounded = image_node.border_radius.iter().any(|&r| r > 0.0);
            // Cropping an image by shrinking its destination rect
            // squashes the pixels; keep the destination and mask it
            // instead (same model as text and rounded rects). A
            // rounded image keeps its full quad too -- shrinking
            // would distort the corner radii.
            let image_clip = if node.clip_path.is_none() {
                clip_rect.filter(|c| r_full.intersect(*c).is_some() && !rect_contains(*c, &r_full))
            } else {
                None
            };
            if let Some(c) = clip_rect {
                // Fully outside the axis clip: skip like the other
                // arms (image_clip only lets partial overlaps through).
                if r_full.intersect(c).is_none() {
                    if layer_pushed {
                        commands.push(RenderCommand::PopLayer);
                    }
                    reset_clip_before_skip(has_clip_path, parent_clips, commands);
                    return;
                }
            }
            // D5: local rect + backend matrix (see text arm).
            let push = xform.filter(|m| !transform_is_identity(m));
            let r = if image_clip.is_some() || rounded {
                r_full
            } else {
                let Some(r) = apply_clip(&r_full, clip_rect) else {
                    if layer_pushed {
                        commands.push(RenderCommand::PopLayer);
                    }
                    reset_clip_before_skip(has_clip_path, parent_clips, commands);
                    return;
                };
                r
            };
            let r = if image_node.snap && push.is_none() {
                snap_rect(r)
            } else {
                r
            };
            if let Some(c) = image_clip {
                let mut p = Path2D::new();
                p.add_rect(c);
                commands.push(RenderCommand::set_clip_path(p, ClipRule::NonZero));
                emitted_clip = true;
            }
            // F-012/B3#3: the rounded clip path is already in device
            // coordinates -- emit it BEFORE PushTransform so backends
            // do not apply the node matrix to it a second time.
            if rounded {
                let local = if push.is_some() { image_node.rect } else { r };
                let path = rounded_rect_path(&local, image_node.border_radius);
                let world = match (push, local.rotation_about_center(image_node.rotation)) {
                    (Some(t), Some(rot)) => Some(crate::geometry::mat4_mul(&t, &rot)),
                    (Some(t), None) => Some(t),
                    (None, Some(rot)) => Some(rot),
                    (None, None) => None,
                };
                let path = match world {
                    Some(m) => apply_transform_to_path(&path, Some(m)),
                    None => path,
                };
                commands.push(RenderCommand::set_clip_path(path, ClipRule::NonZero));
                emitted_clip = true;
            }
            if let Some(m) = push {
                commands.push(RenderCommand::push_transform(m));
            }
            // F-069: repeat tiling / nine-slice expand into
            // per-cell DrawImage commands with UV subrects
            // (identical on every backend). Rotation would
            // pivot each cell about its own center, so it
            // falls back to the single stretched draw.
            let drawn_rect = if push.is_some() { image_node.rect } else { r };
            let expanded = expand_image_cells(image_node, drawn_rect);
            match expanded {
                Some(cells) => {
                    for (cell_rect, uv_rect) in cells {
                        commands.push(RenderCommand::draw_image_uv(
                            cell_rect,
                            image_node.handle,
                            1.0,
                            0.0,
                            image_node.filter,
                            uv_rect,
                        ));
                    }
                }
                None => commands.push(RenderCommand::draw_image_styled(
                    drawn_rect,
                    image_node.handle,
                    1.0,
                    image_node.rotation,
                    image_node.filter,
                )),
            }
            if push.is_some() {
                commands.push(RenderCommand::pop_transform());
            }
            // No explicit ResetClipPath here: ResetClipPath is
            // "back to full surface" on every backend, which would
            // also wipe a node-level clip emitted before this arm.
            // The end-of-node balancing resets all levels once.
        }
        NodeKind::Svg(svg_node) => {
            let r_full = apply_transform_to_rect(&svg_node.rect, xform);
            // Shrinking an SVG's destination rect rescales the whole
            // document; a partial clip must crop it at its original
            // scale, so keep `r_full` and mask.
            let svg_clip = if node.clip_path.is_none() {
                clip_rect.filter(|c| r_full.intersect(*c).is_some() && !rect_contains(*c, &r_full))
            } else {
                None
            };
            let _cr = if svg_clip.is_some() {
                r_full
            } else {
                let Some(cr) = apply_clip(&r_full, clip_rect) else {
                    if layer_pushed {
                        commands.push(RenderCommand::PopLayer);
                    }
                    reset_clip_before_skip(has_clip_path, parent_clips, commands);
                    return;
                };
                cr
            };
            if let Some(c) = svg_clip {
                let mut p = Path2D::new();
                p.add_rect(c);
                commands.push(RenderCommand::set_clip_path(p, ClipRule::NonZero));
                emitted_clip = true;
            }
            // D5: local rect + backend matrix (see text arm).
            let push = xform.filter(|m| !transform_is_identity(m));
            if let Some(m) = push {
                commands.push(RenderCommand::push_transform(m));
            }
            let drawing_rect = if push.is_some() { svg_node.rect } else { _cr };
            // Mutated only by the svg-color-rotation tint path
            // below (feature-gated); allow when it is off.
            #[allow(unused_mut)]
            let mut document = Arc::clone(&svg_node.document);
            // F-053: node opacity rides the layer bracket; the
            // document itself is no longer alpha-scaled (that
            // distributed into every element paint).
            #[cfg(feature = "svg-color-rotation")]
            if let Some(tint) = svg_node.color {
                Arc::make_mut(&mut document).apply_tint(tint);
            }
            #[cfg(feature = "svg-text")]
            {
                if let Some(fit) = document.fit_to_rect(&drawing_rect) {
                    let (vb_x, vb_y, _, _) = document.viewport();
                    let font_scale = fit.stroke_scale();
                    // D15: text is expanded to commands by borrowing the
                    // shared document; the SVG command keeps the original
                    // elements (backends skip `SvgElement::Text`).
                    // B10#6: collect texts recursively (group/use
                    // nesting) with composed transforms.
                    fn collect_svg_texts(
                        elements: &[crate::svg::SvgElement],
                        parent: crate::svg::SvgTransform,
                        out: &mut Vec<crate::svg::SvgText>,
                    ) {
                        for element in elements {
                            match element {
                                crate::svg::SvgElement::Text(t) => {
                                    let mut t = t.clone();
                                    t.transform =
                                        Some(parent.then(t.transform.unwrap_or_default()));
                                    out.push(t);
                                }
                                crate::svg::SvgElement::Group(g) => {
                                    collect_svg_texts(
                                        &g.children,
                                        parent.then(g.transform.unwrap_or_default()),
                                        out,
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                    let mut collected_texts = Vec::new();
                    collect_svg_texts(
                        &document.elements,
                        crate::svg::SvgTransform::IDENTITY,
                        &mut collected_texts,
                    );
                    for t_owned in &collected_texts {
                        let t = t_owned;
                        if true {
                            let base = t.fill.unwrap_or(Color::rgba(0.0, 0.0, 0.0, 1.0));
                            let a = base.a * sanitize_opacity(t.fill_opacity);
                            // D12/F-087: full element affine for the
                            // anchor; rotation+uniform scale carry
                            // into glyphs via a push-transform about
                            // the anchor (shear/flip degrade to the
                            // unrotated run -- documented).
                            let (la, lb, lc, ld, le, lf) =
                                t.transform.map_or((1.0, 0.0, 0.0, 1.0, 0.0, 0.0), |m| {
                                    (m.a, m.b, m.c, m.d, m.e, m.f)
                                });
                            let ux = la * t.x + lc * t.y + le;
                            let uy = lb * t.x + ld * t.y + lf;
                            let px = fit.offset_x + (ux - vb_x) * fit.scale_x;
                            let py = fit.offset_y + (uy - vb_y) * fit.scale_y;
                            let elem_scale = (la * la + lb * lb).sqrt();
                            // F-131 (#52): <textPath> runs emit the
                            // on-path command with the path mapped
                            // through element transform + viewBox fit
                            // into device space.
                            if let Some(tp) = &t.text_path {
                                let elem16 = [
                                    la, lb, 0.0, 0.0, lc, ld, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, le, lf,
                                    0.0, 1.0,
                                ];
                                let fit16 = [
                                    fit.scale_x,
                                    0.0,
                                    0.0,
                                    0.0,
                                    0.0,
                                    fit.scale_y,
                                    0.0,
                                    0.0,
                                    0.0,
                                    0.0,
                                    1.0,
                                    0.0,
                                    fit.offset_x - vb_x * fit.scale_x,
                                    fit.offset_y - vb_y * fit.scale_y,
                                    0.0,
                                    1.0,
                                ];
                                let composed = crate::geometry::mat4_mul(&fit16, &elem16);
                                let device_path = apply_transform_to_path(&tp.path, Some(composed));
                                commands.push(RenderCommand::DrawTextRunOnPath {
                                    text: t.content.clone(),
                                    rect: Rect::new(
                                        px,
                                        py,
                                        (drawing_rect.x + drawing_rect.width - px).max(0.0),
                                        (drawing_rect.y + drawing_rect.height - py).max(0.0),
                                    ),
                                    font: crate::resources::handle::FontDescriptor::new(
                                        t.family.as_deref().unwrap_or("sans-serif"),
                                        t.font_weight,
                                        0,
                                    ),
                                    font_size: t.font_size * font_scale * elem_scale,
                                    color: Color::rgba(base.r, base.g, base.b, a),
                                    path: device_path,
                                    // B3#14: offset scale follows the
                                    // path's initial tangent through the
                                    // composed device matrix (not just x).
                                    start_offset: tp.start_offset
                                        * crate::tessellate::path_point_at(&tp.path, 0.5)
                                            .map(|(_, (tx, ty))| {
                                                let dx = composed[0] * tx + composed[4] * ty;
                                                let dy = composed[1] * tx + composed[5] * ty;
                                                (dx * dx + dy * dy).sqrt()
                                            })
                                            .filter(|v| v.is_finite() && *v > 0.0)
                                            .unwrap_or(fit.scale_x * elem_scale),
                                    right_side: tp.right_side,
                                });
                                continue;
                            }
                            let rot_ok = (la - ld).abs() < 1e-4
                                && (lc + lb).abs() < 1e-4
                                && la * ld - lb * lc > 0.0;
                            let theta = if rot_ok { lb.atan2(la) } else { 0.0 };
                            if theta.abs() > 1e-6 {
                                let (sn, cs) = theta.sin_cos();
                                let rtx = px - (cs * px - sn * py);
                                let rty = py - (sn * px + cs * py);
                                commands.push(RenderCommand::push_transform([
                                    cs, sn, 0.0, 0.0, -sn, cs, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, rtx,
                                    rty, 0.0, 1.0,
                                ]));
                            }
                            // R-037: font-weight captured at parse now
                            // reaches the descriptor; text-anchor shifts
                            // the run rect so the backend alignment lands
                            // on the anchor point (Middle centers a
                            // drawing-width rect on px, End right-aligns
                            // into the rect ending at px).
                            let (run_x, run_w, run_align) = match t.text_anchor {
                                crate::svg::SvgTextAnchor::Start => (
                                    px,
                                    (drawing_rect.x + drawing_rect.width - px).max(0.0),
                                    crate::scene::TextAlign::Left,
                                ),
                                crate::svg::SvgTextAnchor::Middle => (
                                    px - drawing_rect.width * 0.5,
                                    drawing_rect.width,
                                    crate::scene::TextAlign::Center,
                                ),
                                crate::svg::SvgTextAnchor::End => (
                                    drawing_rect.x,
                                    (px - drawing_rect.x).max(0.0),
                                    crate::scene::TextAlign::Right,
                                ),
                            };
                            commands.push(RenderCommand::draw_text_run(
                                &t.content,
                                Rect::new(
                                    run_x,
                                    py,
                                    run_w,
                                    (drawing_rect.y + drawing_rect.height - py).max(0.0),
                                ),
                                crate::resources::handle::FontDescriptor::new(
                                    t.family.as_deref().unwrap_or("sans-serif"),
                                    t.font_weight,
                                    0,
                                ),
                                t.font_size * font_scale * elem_scale,
                                Color::rgba(base.r, base.g, base.b, a),
                                run_align,
                                // F-030: SVG text y is a baseline,
                                // not a line-box top -- backends
                                // align the first baseline to rect.y.
                                crate::scene::VerticalAlign::Baseline,
                                crate::scene::TextDirection::Auto,
                                None,
                                crate::scene::TextWrap::None,
                                0.0,
                                crate::scene::EllipsizeMode::Off,
                                Vec::new(),
                                crate::scene::TextHinting::Default,
                            ));
                            if theta.abs() > 1e-6 {
                                commands.push(RenderCommand::pop_transform());
                            }
                        }
                    }
                }
            }
            #[cfg(feature = "svg-gradient")]
            let expanded = {
                #[cfg(feature = "svg-color-rotation")]
                let (rotation, tint) = (svg_node.rotation, svg_node.color);
                #[cfg(not(feature = "svg-color-rotation"))]
                let (rotation, tint) = (0.0, None);
                if super::svg_split::document_needs_split(&document) {
                    // F-079: cached split expansion (replays
                    // identical document/rect/rotation splits).
                    super::svg_split::expand_svg_cached(
                        &document,
                        if push.is_some() { &drawing_rect } else { &_cr },
                        rotation,
                        tint,
                        push,
                        commands,
                    )
                } else {
                    false
                }
            };
            #[cfg(not(feature = "svg-gradient"))]
            let expanded = false;
            if !expanded {
                // Unsplit path: rotation stays in the command; each
                // backend gates its own paint on `svg-color-rotation`
                // (the split path above bakes geometry, so it zeroes
                // rotation at batch time instead).
                commands.push(RenderCommand::draw_svg(
                    drawing_rect,
                    document,
                    svg_node.rotation,
                ));
            }
            if push.is_some() {
                commands.push(RenderCommand::pop_transform());
            }
        }
        NodeKind::Path(path_node) => {
            // F-125 (#72): effective stroke -- width/dash
            // scale with the node transform unless the
            // stroke is non-scaling (device pixels).
            let eff_stroke: Option<crate::scene::PathStroke> =
                path_node.stroke.as_ref().map(|stroke| {
                    let mut eff = stroke.clone();
                    if !eff.non_scaling_stroke {
                        if let Some(m) = &xform {
                            let det = (m[0] * m[5] - m[4] * m[1]).abs();
                            // B3#6: homogeneous w scales the effective
                            // linear part (M/m[15] is the affine image).
                            let w15 = m[15].abs();
                            let s = if w15.is_finite() && w15 > 1e-6 {
                                det.sqrt() / w15
                            } else {
                                det.sqrt()
                            };
                            if s.is_finite() && s > 0.0 && (s - 1.0).abs() > f32::EPSILON {
                                eff.width *= s;
                                if let Some(d) = &eff.dash {
                                    eff.dash = Some(d.scaled(s));
                                }
                            }
                        }
                    }
                    eff
                });
            let p = apply_transform_to_path(&path_node.path, xform);
            let Some(mut bb) = p.bounding_box() else {
                if layer_pushed {
                    commands.push(RenderCommand::PopLayer);
                }
                reset_clip_before_skip(has_clip_path, parent_clips, commands);
                return;
            };
            // B10#8: fill bounds stay unpadded (pattern/gradient
            // phase anchors to the true path bounds, not stroke pad).
            let bb_fill = bb;
            // Stroke ink extends past the centerline by the join/cap
            // reach (miter spikes can far exceed half the width).
            if let Some(stroke) = &eff_stroke {
                let pad = stroke_pad_radius(stroke) + 1.0;
                bb = Rect::new(
                    bb.x - pad,
                    bb.y - pad,
                    bb.width + pad * 2.0,
                    bb.height + pad * 2.0,
                );
            }
            // A path has no destination rect to shrink: an
            // axis-aligned clip must be a mask, and a path fully
            // outside it is culled (it used to ignore `clip`).
            let path_clip = if node.clip_path.is_none() {
                match clip_rect {
                    Some(c) if bb.intersect(c).is_none() => {
                        if layer_pushed {
                            commands.push(RenderCommand::PopLayer);
                        }
                        reset_clip_before_skip(has_clip_path, parent_clips, commands);
                        return;
                    }
                    Some(c) if !rect_contains(c, &bb) => Some(c),
                    _ => None,
                }
            } else {
                None
            };
            // Full clip stack active for this node's paints (ancestors +
            // own clip + optional axis-rect mask).
            let mut paint_clips = active_clips.clone();
            if let Some(c) = path_clip {
                let mut cp = Path2D::new();
                cp.add_rect(c);
                paint_clips.push((cp.clone(), ClipRule::NonZero));
                commands.push(RenderCommand::set_clip_path(cp, ClipRule::NonZero));
                emitted_clip = true;
            }
            if let Some(fill) = &path_node.fill {
                match fill {
                    Fill::Color(color) => {
                        let fc = *color;
                        commands.push(RenderCommand::fill_path(p.clone(), fc, path_node.fill_rule));
                    }
                    Fill::Gradient(gradient) => {
                        let gradient = gradient.clone();
                        // Paint the gradient through the path's own
                        // stencil, like the rect fill above: clip to
                        // the path, fill its bounding box, drop the
                        // path clip.
                        commands.push(RenderCommand::set_clip_path(p.clone(), path_node.fill_rule));
                        let tx = xform.filter(|m| !transform_is_identity(m));
                        match tx {
                            Some(m) if transform_keeps_axis_alignment(Some(m)) => {
                                match axis_aligned_gradient(&gradient, &m) {
                                    Some(g) => commands.push(RenderCommand::FillGradient {
                                        rect: bb,
                                        gradient: g,
                                        border_radius: [0.0; 4],
                                    }),
                                    None => {
                                        // Fall back to painting in local
                                        // coordinates and letting the
                                        // backend carry the matrix.
                                        let local_bb = path_node.path.bounding_box().unwrap_or(bb);
                                        commands.push(RenderCommand::fill_gradient_transformed(
                                            local_bb, gradient, [0.0; 4], m,
                                        ));
                                    }
                                }
                            }
                            Some(m) => {
                                let local_bb = path_node.path.bounding_box().unwrap_or(bb);
                                commands.push(RenderCommand::fill_gradient_transformed(
                                    local_bb, gradient, [0.0; 4], m,
                                ));
                            }
                            None => commands.push(RenderCommand::FillGradient {
                                rect: bb_fill,
                                gradient,
                                border_radius: [0.0; 4],
                            }),
                        }
                        // ResetClipPath drops every active clip; the
                        // outer clip (node clip / path clip) must be
                        // re-established before the stroke pass.
                        restore_clip_stack(commands, &paint_clips);
                    }
                    Fill::Image {
                        handle,
                        repeat,
                        filter,
                    }
                    | Fill::Pattern {
                        handle,
                        repeat,
                        filter,
                        ..
                    } => {
                        // F-075/F-094: image/pattern fill through the
                        // path's own stencil (like the gradient arm).
                        let (handle, repeat, filter) = (*handle, *repeat, *filter);
                        let tile_scale = match fill {
                            Fill::Pattern { tile_scale, .. } => *tile_scale,
                            _ => 1.0,
                        };
                        let pattern_tf = match fill {
                            Fill::Pattern { transform, .. } => *transform,
                            _ => None,
                        };
                        commands.push(RenderCommand::set_clip_path(p.clone(), path_node.fill_rule));
                        let tx = xform.filter(|m| !transform_is_identity(m));
                        match tx {
                            Some(m) if !transform_has_perspective(&m) => {
                                let local_bb = path_node.path.bounding_box().unwrap_or(bb);
                                commands.push(RenderCommand::push_transform(m));
                                push_image_fill_cells(
                                    commands, handle, repeat, filter, local_bb, tile_scale,
                                    pattern_tf,
                                );
                                commands.push(RenderCommand::pop_transform());
                            }
                            _ => push_image_fill_cells(
                                commands, handle, repeat, filter, bb_fill, tile_scale, pattern_tf,
                            ),
                        }
                        restore_clip_stack(commands, &paint_clips);
                    }
                }
            }
            if let Some(stroke) = &eff_stroke {
                // HiDPI scaling of width/dash happens later in
                // `scale_commands` (skipped for non-scaling
                // strokes, F-125); width/dash already carry
                // the node-transform scale above.
                if let Some(gradient) = &stroke.gradient {
                    // F-221 (eval D-17): gradient stroke -- clip
                    // to the stroke outline and fill its bbox
                    // with the gradient, mirroring the gradient
                    // fill arm. B3#5: the clip uses the declared
                    // start/end caps (not forced Square, which
                    // painted past butt/round caps).
                    let outline = crate::tessellate::stroke_outline_path(
                        &p,
                        stroke.width,
                        stroke.cap_start,
                        stroke.cap_end,
                        stroke.join,
                        stroke.miter_limit,
                        stroke.dash.as_ref(),
                    );
                    if let Some(obb) = outline.bounding_box() {
                        // B3#2: transformed fills sample in local space,
                        // so their rect must be the local outline bounds,
                        // not the device-space obb (double transform).
                        let local_obb = path_node
                            .stroke
                            .as_ref()
                            .and_then(|orig| {
                                crate::tessellate::stroke_outline_path(
                                    &path_node.path,
                                    orig.width,
                                    orig.cap_start,
                                    orig.cap_end,
                                    orig.join,
                                    orig.miter_limit,
                                    orig.dash.as_ref(),
                                )
                                .bounding_box()
                            })
                            .unwrap_or(obb);
                        commands.push(RenderCommand::set_clip_path(
                            outline,
                            crate::scene::ClipRule::NonZero,
                        ));
                        let tx = xform.filter(|m| !transform_is_identity(m));
                        match tx {
                            Some(m) if transform_keeps_axis_alignment(Some(m)) => {
                                match axis_aligned_gradient(gradient, &m) {
                                    Some(g) => commands.push(RenderCommand::FillGradient {
                                        rect: obb,
                                        gradient: g,
                                        border_radius: [0.0; 4],
                                    }),
                                    None => {
                                        commands.push(RenderCommand::fill_gradient_transformed(
                                            local_obb,
                                            gradient.clone(),
                                            [0.0; 4],
                                            m,
                                        ))
                                    }
                                }
                            }
                            Some(m) => commands.push(RenderCommand::fill_gradient_transformed(
                                local_obb,
                                gradient.clone(),
                                [0.0; 4],
                                m,
                            )),
                            None => commands.push(RenderCommand::FillGradient {
                                rect: obb,
                                gradient: gradient.clone(),
                                border_radius: [0.0; 4],
                            }),
                        }
                        restore_clip_stack(commands, &paint_clips);
                    } else {
                        commands.push(RenderCommand::stroke_path_styled(p, stroke.clone()));
                    }
                } else {
                    commands.push(RenderCommand::stroke_path_styled(p, stroke.clone()));
                }
            }
        }
        NodeKind::Group(group) => {
            for child in &group.children {
                emit_node(child, xform, clip_rect, &active_clips, commands);
            }
        }
    }

    if layer_pushed {
        commands.push(RenderCommand::PopLayer);
    }

    // Balance whichever clip mask was emitted for this node, then
    // restore the ancestor clip stack for following siblings (B3#1).
    if emitted_clip {
        restore_clip_stack(commands, parent_clips);
    }
}

impl Batcher {
    /// Create a new batcher.
    pub fn new() -> Self {
        Self
    }

    /// Batch an optimized scene into render commands.
    pub fn batch(&mut self, scene: &Scene) -> Vec<RenderCommand> {
        let mut commands = Vec::new();

        for node in &scene.nodes {
            emit_node(node, None, None, &[], &mut commands);
        }

        // F-238 (eval D-31): recording pass -- fill PushLayer bounds
        // from the emitted geometry so backends can size isolated
        // targets to content instead of the full surface.
        apply_layer_bounds(&mut commands);
        commands
    }
}

mod bounds;
mod transform;

pub use bounds::command_bounds;
use bounds::*;
use transform::*;

#[cfg(test)]
mod tests;
