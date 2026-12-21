//! Transform/clip/image-cell helpers for the batcher
//! (split from `batcher.rs`, WP-19 pure move).

use super::*;

/// True when `m` is exactly (within f32 noise) the identity.
pub(super) fn transform_is_identity(m: &[f32; 16]) -> bool {
    const IDENTITY: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    m.iter().zip(IDENTITY).all(|(a, b)| (a - b).abs() <= 1e-6)
}

/// Re-express a gradient in screen coordinates for an axis-aligned affine
/// transform (translation/uniform scale).
///
/// Linear gradients are always representable: an affine map keeps the ramp
/// linear. Radial gradients keep their circular iso-lines only under uniform
/// scale; non-uniform scale turns them into ellipses, so `None` asks the
/// caller for the transformed mesh path.
pub(super) fn axis_aligned_gradient(gradient: &Gradient, m: &[f32; 16]) -> Option<Gradient> {
    // B4#8: a non-finite matrix entry must not take the axis path.
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    let w = m[15];
    if w.abs() <= 1e-6 {
        return None;
    }
    let inv_w = 1.0 / w;
    let sx = m[0] * inv_w;
    let sy = m[5] * inv_w;
    let tx = m[12] * inv_w;
    let ty = m[13] * inv_w;
    let map = |x: f32, y: f32| (sx * x + tx, sy * y + ty);
    match gradient {
        Gradient::Linear(l) => {
            let mut l = l.clone();
            l.start = map(l.start.0, l.start.1);
            l.end = map(l.end.0, l.end.1);
            Some(Gradient::Linear(l))
        }
        Gradient::Radial(r) => {
            // Reflections are fine (the ramp is radially symmetric); only a
            // magnitude mismatch changes a circle into an ellipse.
            if (sx.abs() - sy.abs()).abs() > 1e-5 * sx.abs().max(sy.abs()).max(1.0) {
                return None;
            }
            let mut r = r.clone();
            r.center = map(r.center.0, r.center.1);
            r.radius *= sx.abs();
            r.focal_center = map(r.focal_center.0, r.focal_center.1);
            r.focal_radius *= sx.abs();
            Some(Gradient::Radial(r))
        }
        Gradient::Sweep(s) => {
            // A sweep is only expressible in screen space under a uniform
            // scale: non-uniform scale turns its circular iso-lines into
            // ellipses. A uniform negative scale is a 180 degree rotation,
            // which just shifts both angles by pi; a reflection flips the
            // winding and is left to the transformed (local paint space) path.
            let magnitude = sx.abs().max(sy.abs()).max(1.0);
            if (sx.abs() - sy.abs()).abs() > 1e-5 * magnitude {
                return None;
            }
            if sx * sy < 0.0 {
                return None;
            }
            let mut s = s.clone();
            s.center = map(s.center.0, s.center.1);
            if sx < 0.0 {
                s.start_angle += std::f32::consts::PI;
                s.end_angle += std::f32::consts::PI;
            }
            Some(Gradient::Sweep(s))
        }
    }
}

/// True when the matrix's homogeneous row varies across the z=0 plane, so
/// the perspective divide actually changes shape (`w` is not constant).
pub(super) fn transform_has_perspective(m: &[f32; 16]) -> bool {
    // B4#8: any non-finite entry (not just the projective row) must
    // not take the affine path.
    !m.iter().all(|v| v.is_finite()) || m[3].abs() > 1e-6 || m[7].abs() > 1e-6
}

/// Project a point on the z=0 plane through the full 4x4 matrix.
///
/// Returns `None` for a degenerate or behind-the-horizon vertex; callers
/// then either fall back to the legacy AABB or clip in homogeneous space.
pub(super) fn project_point(m: &[f32; 16], x: f32, y: f32) -> Option<(f32, f32)> {
    let w = m[3] * x + m[7] * y + m[15];
    if !w.is_finite() || w <= MIN_PERSPECTIVE_W {
        return None;
    }
    let hx = m[0] * x + m[4] * y + m[12];
    let hy = m[1] * x + m[5] * y + m[13];
    if !hx.is_finite() || !hy.is_finite() {
        return None;
    }
    Some(project_homogeneous(hx, hy, w))
}

pub(super) fn project_homogeneous(x: f32, y: f32, w: f32) -> (f32, f32) {
    let inv = 1.0 / w;
    (
        (x * inv).clamp(-MAX_PROJECTED_COORD, MAX_PROJECTED_COORD),
        (y * inv).clamp(-MAX_PROJECTED_COORD, MAX_PROJECTED_COORD),
    )
}

/// Legacy affine AABB, used only when every corner is degenerate (for
/// example a zero homogeneous row). Keeps text/images/SVGs visible instead
/// of dropping them from an otherwise unrelated frame.
pub(super) fn affine_rect_aabb(rect: &Rect, m: &[f32; 16]) -> Rect {
    let corners = [
        (rect.x, rect.y),
        (rect.x + rect.width, rect.y),
        (rect.x, rect.y + rect.height),
        (rect.x + rect.width, rect.y + rect.height),
    ];
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for (px, py) in corners {
        let tx = m[0] * px + m[4] * py + m[12];
        let ty = m[1] * px + m[5] * py + m[13];
        min_x = min_x.min(tx);
        min_y = min_y.min(ty);
        max_x = max_x.max(tx);
        max_y = max_y.max(ty);
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Project the four corners and return their screen-space AABB.
///
/// The homogeneous divide is what makes a perspective transform shrink
/// its far edge. Ignoring `w` (the old code) reduced every projective
/// transform to a plain affine AABB.
///
/// Text, images and SVGs have no warp command, so they receive this
/// projected AABB; rects and paths are baked into projected geometry
/// instead.
pub(super) fn apply_transform_to_rect(rect: &Rect, transform: Option<[f32; 16]>) -> Rect {
    let Some(m) = transform else {
        return *rect;
    };
    let corners = [
        (rect.x, rect.y),
        (rect.x + rect.width, rect.y),
        (rect.x, rect.y + rect.height),
        (rect.x + rect.width, rect.y + rect.height),
    ];
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for (px, py) in corners {
        let Some((tx, ty)) = project_point(&m, px, py) else {
            return affine_rect_aabb(rect, &m);
        };
        min_x = min_x.min(tx);
        min_y = min_y.min(ty);
        max_x = max_x.max(tx);
        max_y = max_y.max(ty);
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// True when the transform maps axis-aligned rects to axis-aligned rects
/// (translation/scale only). Rotation, shear, or perspective must be baked
/// into path geometry: the command stream has no transform stack, and
/// replacing a rotated rect with its AABB inflates it (a 45 deg 100x50 rect
/// grows +125%), while a perspective rect is a trapezoid at any tilt.
pub(super) fn transform_keeps_axis_alignment(transform: Option<[f32; 16]>) -> bool {
    match transform {
        None => true,
        // B4#8: non-finite entries (anywhere, not just the w row)
        // disqualify the axis-aligned fast path.
        Some(m) => {
            m.iter().all(|v| v.is_finite())
                && !transform_has_perspective(&m)
                && m[1].abs() <= 1e-6
                && m[4].abs() <= 1e-6
        }
    }
}

/// True when `outer` fully contains `inner` (inclusive edges).
pub(super) fn rect_contains(outer: Rect, inner: &Rect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.right() >= inner.right()
        && outer.bottom() >= inner.bottom()
}

pub(super) fn apply_clip(rect: &Rect, clip: Option<Rect>) -> Option<Rect> {
    match clip {
        Some(c) => rect.intersect(c),
        None => Some(*rect),
    }
}

/// B3#1/R-037: re-establish a whole clip stack after a
/// `ResetClipPath` (which clears *every* clip level on all backends),
/// in original ancestor-to-descendant order. `SetClipPath` intersects,
/// so replaying the levels restores the exact same clip region.
pub(super) fn restore_clip_stack(
    commands: &mut Vec<RenderCommand>,
    clips: &[(crate::geometry::Path2D, crate::scene::ClipRule)],
) {
    commands.push(RenderCommand::reset_clip_path());
    for (path, rule) in clips {
        commands.push(RenderCommand::set_clip_path(path.clone(), *rule));
    }
}

/// Emit the matching `ResetClipPath` before skipping a node that already had a
/// `SetClipPath` emitted for it. Without this, an early `continue` leaves the
/// clip active for every following node (P0 clip-leak). The full ancestor
/// stack is restored because `ResetClipPath` clears every level (B3#1).
pub(super) fn reset_clip_before_skip(
    has_clip_path: bool,
    parent_clips: &[(crate::geometry::Path2D, crate::scene::ClipRule)],
    commands: &mut Vec<RenderCommand>,
) {
    if has_clip_path {
        restore_clip_stack(commands, parent_clips);
    }
}

/// Apply a transform to each path command coordinate in place.
///
/// Affine matrices keep the original curve commands (exact, cheap). A
/// projective matrix flattens the curves first, clips each subpath against
/// the horizon, then divides every vertex by `w`: projecting control
/// points directly would bend a Bezier differently than its curve.
/// Rounded-rect outline as lines + cubic corner arcs with per-corner radii
/// (F-012 image border-radius clip). Radii are clamped to non-negative and
/// to half the shorter side. Corners use the standard kappa = 0.55228475
/// quarter-circle approximation (no `arc()` dependency).
pub(super) fn rounded_rect_path(rect: &Rect, radii: [f32; 4]) -> Path2D {
    const KAPPA: f32 = 0.552_284_8;
    let max_r = rect.width.min(rect.height) * 0.5;
    let clamp = |r: f32| r.max(0.0).min(max_r);
    let [tl, tr, br, bl] = radii.map(clamp);
    let (x0, y0, x1, y1) = (rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
    let mut p = Path2D::new();
    p.move_to(x0 + tl, y0);
    p.line_to(x1 - tr, y0);
    if tr > 0.0 {
        p.cubic_to(
            x1 - tr + tr * KAPPA,
            y0,
            x1,
            y0 + tr - tr * KAPPA,
            x1,
            y0 + tr,
        );
    }
    p.line_to(x1, y1 - br);
    if br > 0.0 {
        p.cubic_to(
            x1,
            y1 - br + br * KAPPA,
            x1 - br + br * KAPPA,
            y1,
            x1 - br,
            y1,
        );
    }
    p.line_to(x0 + bl, y1);
    if bl > 0.0 {
        p.cubic_to(
            x0 + bl - bl * KAPPA,
            y1,
            x0,
            y1 - bl + bl * KAPPA,
            x0,
            y1 - bl,
        );
    }
    p.line_to(x0, y0 + tl);
    if tl > 0.0 {
        p.cubic_to(
            x0,
            y0 + tl - tl * KAPPA,
            x0 + tl - tl * KAPPA,
            y0,
            x0 + tl,
            y0,
        );
    }
    p.close();
    p
}

/// F-069: expand repeat tiling / nine-slice into `(dest rect,
/// uv subrect)` cells in the drawn rect's coordinate space.
/// Returns `None` for the plain stretched draw (clamp mode, no
/// nine-slice, rotation present, unknown/degenerate image, or a
/// tile count beyond the safety cap).
pub(super) fn expand_image_cells(node: &ImageNode, r: Rect) -> Option<Vec<(Rect, [f32; 4])>> {
    expand_image_cells_scaled(node, r, 1.0)
}

/// F-094: scaled variant -- repeat tiles are `tile_scale`x natural
/// size (pattern fills); nine-slice ignores the scale.
pub(super) fn expand_image_cells_scaled(
    node: &ImageNode,
    r: Rect,
    tile_scale: f32,
) -> Option<Vec<(Rect, [f32; 4])>> {
    if r.width <= 0.0 || r.height <= 0.0 || node.rotation.abs() > 1e-6 {
        return None;
    }
    let nine = node.nine_slice;
    if nine.is_none() && node.repeat == ImageRepeat::ClampToEdge {
        return None;
    }
    let (nat_w, nat_h) = crate::image_store::get_image_dims(node.handle.0)?;
    if nat_w == 0 || nat_h == 0 {
        return None;
    }
    let (nat_w, nat_h) = (nat_w as f32, nat_h as f32);

    if let Some([sl, st, sr, sb]) = nine {
        // Clamp source borders into the image, then scale dest
        // borders down proportionally when they exceed the rect.
        let sl = sl.clamp(0.0, nat_w);
        let sr = sr.clamp(0.0, nat_w - sl);
        let st = st.clamp(0.0, nat_h);
        let sb = sb.clamp(0.0, nat_h - st);
        let dl = if sl + sr > r.width && sl + sr > 0.0 {
            sl * r.width / (sl + sr)
        } else {
            sl
        };
        let dr = if sl + sr > r.width && sl + sr > 0.0 {
            sr * r.width / (sl + sr)
        } else {
            sr
        };
        let dt = if st + sb > r.height && st + sb > 0.0 {
            st * r.height / (st + sb)
        } else {
            st
        };
        let db = if st + sb > r.height && st + sb > 0.0 {
            sb * r.height / (st + sb)
        } else {
            sb
        };
        let xs = [
            (r.x, dl, 0.0, sl / nat_w),
            (
                r.x + dl,
                (r.width - dl - dr).max(0.0),
                sl / nat_w,
                (nat_w - sr) / nat_w,
            ),
            (r.x + r.width - dr, dr, (nat_w - sr) / nat_w, 1.0),
        ];
        let ys = [
            (r.y, dt, 0.0, st / nat_h),
            (
                r.y + dt,
                (r.height - dt - db).max(0.0),
                st / nat_h,
                (nat_h - sb) / nat_h,
            ),
            (r.y + r.height - db, db, (nat_h - sb) / nat_h, 1.0),
        ];
        let mut cells = Vec::new();
        for &(dy, dh, v0, v1) in &ys {
            for &(dx, dw, u0, u1) in &xs {
                if dw > 0.0 && dh > 0.0 && u1 > u0 && v1 > v0 {
                    cells.push((Rect::new(dx, dy, dw, dh), [u0, v0, u1, v1]));
                }
            }
        }
        return Some(cells);
    }

    // Repeat / Mirror: tiles at natural size (x tile_scale) over the rect.
    let scale = if tile_scale.is_finite() && tile_scale > 0.0 {
        tile_scale.clamp(0.01, 64.0)
    } else {
        1.0
    };
    let (tile_w, tile_h) = (nat_w * scale, nat_h * scale);
    let mirror = node.repeat == ImageRepeat::Mirror;
    let cols = (r.width / tile_w).ceil() as u32;
    let rows = (r.height / tile_h).ceil() as u32;
    if cols == 0 || rows == 0 || cols as u64 * rows as u64 > 16384 {
        return None;
    }
    let mut cells = Vec::with_capacity((cols * rows) as usize);
    for ty in 0..rows {
        for tx in 0..cols {
            let tile_x = r.x + tx as f32 * tile_w;
            let tile_y = r.y + ty as f32 * tile_h;
            let ix0 = tile_x.max(r.x);
            let iy0 = tile_y.max(r.y);
            let ix1 = (tile_x + tile_w).min(r.x + r.width);
            let iy1 = (tile_y + tile_h).min(r.y + r.height);
            if ix1 <= ix0 || iy1 <= iy0 {
                continue;
            }
            let mut u0 = (ix0 - tile_x) / tile_w;
            let mut u1 = (ix1 - tile_x) / tile_w;
            let mut v0 = (iy0 - tile_y) / tile_h;
            let mut v1 = (iy1 - tile_y) / tile_h;
            if mirror {
                if tx % 2 == 1 {
                    std::mem::swap(&mut u0, &mut u1);
                }
                if ty % 2 == 1 {
                    std::mem::swap(&mut v0, &mut v1);
                }
            }
            cells.push((Rect::new(ix0, iy0, ix1 - ix0, iy1 - iy0), [u0, v0, u1, v1]));
        }
    }
    Some(cells)
}

/// F-075: emit image-fill cells over `rect` (tiling expansion
/// shared with image nodes; plain stretch when clamp/unknown).
pub(super) fn push_image_fill_cells(
    commands: &mut Vec<RenderCommand>,
    handle: crate::resources::handle::ImageHandle,
    repeat: ImageRepeat,
    filter: crate::scene::ImageFilter,
    rect: Rect,
    tile_scale: f32,
    pattern_transform: Option<[f32; 6]>,
) {
    // F-104: pattern affine -- generate cells in pattern space over
    // the inverse-mapped shape rect, wrapped in one PushTransform
    // (origin = rect top-left in the space `rect` is expressed in).
    // Singular/non-finite matrices fall through to identity.
    let affine = pattern_transform
        .filter(|m| m.iter().all(|v| v.is_finite()) && (m[0] * m[3] - m[1] * m[2]).abs() > 1e-12);
    let (gen_rect, pushed) = match affine {
        Some([a, b, c, d, e, f]) => {
            let inv_pt =
                |x: f32, y: f32| crate::image_store::pattern_point(Some([a, b, c, d, e, f]), x, y);
            let corners = [
                inv_pt(0.0, 0.0),
                inv_pt(rect.width, 0.0),
                inv_pt(0.0, rect.height),
                inv_pt(rect.width, rect.height),
            ];
            let (mut x0, mut y0) = (f32::INFINITY, f32::INFINITY);
            let (mut x1, mut y1) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
            for (px, py) in corners {
                x0 = x0.min(px);
                y0 = y0.min(py);
                x1 = x1.max(px);
                y1 = y1.max(py);
            }
            commands.push(RenderCommand::push_transform([
                a,
                b,
                0.0,
                0.0,
                c,
                d,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
                e + rect.x,
                f + rect.y,
                0.0,
                1.0,
            ]));
            (Rect::new(x0, y0, x1 - x0, y1 - y0), true)
        }
        None => (rect, false),
    };
    let probe = ImageNode {
        rect: gen_rect,
        handle,
        repeat,
        filter,
        ..Default::default()
    };
    match expand_image_cells_scaled(&probe, gen_rect, tile_scale) {
        Some(cells) => {
            for (cell_rect, uv_rect) in cells {
                commands.push(RenderCommand::draw_image_uv(
                    cell_rect, handle, 1.0, 0.0, filter, uv_rect,
                ));
            }
        }
        None => commands.push(RenderCommand::draw_image_styled(
            gen_rect, handle, 1.0, 0.0, filter,
        )),
    }
    if pushed {
        commands.push(RenderCommand::pop_transform());
    }
}

/// Snap a destination rect to whole pixels (iced `Image::snap`).
pub(super) fn snap_rect(r: Rect) -> Rect {
    Rect::new(
        r.x.round(),
        r.y.round(),
        r.width.round().max(0.0),
        r.height.round().max(0.0),
    )
}
