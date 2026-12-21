/// Geometry used to clip (or XSHape) a shell window to the rounded shell the
/// skin draws. Leaf module: pure math, no `use crate::` -- every consumer gets
/// the same 1px-slice templates that match `corner_radius()`.
///
/// Convert a window size + corner radii ([TL, TR, BR, BL], `corner_radius`
/// order) into the rectangles that tile the rounded rectangle as horizontal
/// 1px slices. Rows outside the corner bands span the full width; rows inside
/// a corner band step in along the circular arc (arc centers at the corner
/// `(r, r)` / `(r, h-1-r)`). Radii 0 -> square. Pure math -- no X dependency.
///
/// Contract: radii are expected to satisfy `2*r <= min(w, h)` (the engine
/// clamps `BITRAS_CORNER_RADIUS` to `[0, 64]`, and the OSK min window is
/// 400x150 -> `128 <= 150`). Radii beyond that are still handled safely: wide
/// radius collapses rows via the `width > 0.0` guard below, but a `SliceRect`
/// only claims a usable `u16` width -- the caller must keep `x`/`w` within the
/// platform clip range (`i16` on X11).
pub fn rounded_rect_slices(w: u16, h: u16, radii: [f32; 4]) -> Vec<SliceRect> {
    let [tl, tr, br, bl] = radii;
    let mut out: Vec<SliceRect> = Vec::with_capacity(h as usize);
    let wf = w as f32;
    let hf = h as f32;

    for y in 0..h {
        let yf = y as f32;

        // Left edge inset at row y (arc centers at (r, r) for top corners and
        // (r, hf-1-r) for bottom corners, radius r).
        let tl_inset = if yf <= tl {
            tl - (tl * tl - (tl - yf) * (tl - yf)).max(0.0).sqrt()
        } else {
            0.0
        };
        let bl_inset = {
            let dy = yf - (hf - 1.0 - bl);
            if dy >= 0.0 && dy <= bl {
                bl - (bl * bl - dy * dy).max(0.0).sqrt()
            } else {
                0.0
            }
        };
        let left = tl_inset.max(bl_inset).round() as u16;

        // Right edge inset at row y (arc centers at (wf-r, r) top / (wf-r, hf-1-r) bottom).
        let tr_inset = if yf <= tr {
            tr - (tr * tr - (tr - yf) * (tr - yf)).max(0.0).sqrt()
        } else {
            0.0
        };
        let br_inset = {
            let dy = yf - (hf - 1.0 - br);
            if dy >= 0.0 && dy <= br {
                br - (br * br - dy * dy).max(0.0).sqrt()
            } else {
                0.0
            }
        };
        let right = tr_inset.max(br_inset).round() as u16;

        // SliceRect uses i16 for compatibility with the X11 platform
        // clip range. Rows/insets past i16::MAX cannot be represented:
        // skip rows above the range and clamp the left inset instead
        // of wrapping negative.
        if y > i16::MAX as u16 {
            break;
        }
        let width = wf - left as f32 - right as f32;
        if width > 0.0 {
            let x = left.min(i16::MAX as u16) as i16;
            let width = width.min(u16::MAX as f32).round() as u16;
            out.push(SliceRect {
                x,
                y: y as i16,
                width,
                height: 1,
            });
        }
    }
    out
}

/// One row of a `rounded_rect_slices` result (1px tall). Kept plain so the
/// math stays usable from platform-specific clipping code without pulling any
/// X dependency into the core.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceRect {
    /// X coordinate of the row's left inset.
    pub x: i16,
    /// Row offset from the window top.
    pub y: i16,
    /// Usable width of this row (already inset on both edges).
    pub width: u16,
    /// Always 1 (each slice is a horizontal pixel row).
    pub height: u16,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_large_dims_do_not_wrap_i16() {
        let slices = rounded_rect_slices(65535, 2, [40000.0, 0.0, 0.0, 0.0]);
        assert!(!slices.is_empty());
        assert!(slices.iter().all(|s| s.x >= 0 && s.y >= 0));
        assert_eq!(slices[0].x, i16::MAX);
        assert!(slices[0].width > 0);
        // Rows beyond the i16 y range are omitted rather than wrapped.
        let tall = rounded_rect_slices(10, 65535, [0.0; 4]);
        assert_eq!(tall.len(), i16::MAX as usize + 1);
        assert!(tall.iter().all(|s| s.y >= 0));
    }

    #[test]
    fn rounded_zero_radii_is_full_rect_every_row() {
        let slices = rounded_rect_slices(400, 150, [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(slices.len(), 150);
        assert_eq!(slices.first().map(|r| (r.x, r.width)), Some((0, 400)));
        assert_eq!(slices.last().map(|r| (r.x, r.width)), Some((0, 400)));
    }

    #[test]
    fn rounded_top_corners_step_in_then_full() {
        // 16-radius top corners, square bottom (flush) -> only top rows inset.
        let slices = rounded_rect_slices(400, 150, [16.0, 16.0, 0.0, 0.0]);
        let top = slices[0];
        assert!(top.width < 400, "top row must be inset, got {}", top.width);
        // Rows past the radius are full width.
        let mid = slices.iter().find(|r| r.y >= 16).unwrap();
        assert_eq!((mid.x, mid.width), (0, 400));
        // Last row (bottom flush) is full width.
        let last = slices.last().unwrap();
        assert_eq!((last.x, last.width), (0, 400));
    }

    #[test]
    fn rounded_bottom_arc_steps_in_only_near_bottom() {
        let slices = rounded_rect_slices(400, 150, [0.0, 0.0, 16.0, 16.0]);
        let last = slices.last().unwrap();
        assert!(last.width < 400, "bottom row must be inset");
        let first = slices.first().unwrap();
        assert_eq!((first.x, first.width), (0, 400), "top row full (TL/TR=0)");
    }

    #[test]
    fn rounded_all_corners_symmetric() {
        let slices = rounded_rect_slices(400, 150, [10.0, 10.0, 10.0, 10.0]);
        let top = slices[0];
        let bottom = slices.last().unwrap();
        // Top row sits exactly on the corner (full radius); the bottom row is
        // one pixel short of it -- allow a 1px step in the arc.
        assert!((top.width as i32 - bottom.width as i32).abs() <= 1);
        assert!((top.x as i32 - bottom.x as i32).abs() <= 1);
        // Middle rows stay full width.
        let mid = slices.iter().find(|r| r.y == 75).unwrap();
        assert_eq!((mid.x, mid.width), (0, 400));
    }

    #[test]
    fn rounded_arc_midway_points_obey_circle() {
        // At row y=r/2 (dy = r/2), inset = r - sqrt(r^2 - (r/2)^2).
        let r = 16.0_f32;
        let slices = rounded_rect_slices(400, 150, [16.0, 16.0, 0.0, 0.0]);
        let dy = r / 2.0;
        let expect_inset = (r - (r * r - (r - dy) * (r - dy)).sqrt()).round() as u16;
        let row = slices.iter().find(|s| s.y == dy as i16).unwrap();
        assert_eq!(row.x as u16, expect_inset);
    }

    #[test]
    fn rounded_empty_windows_yield_no_rows() {
        assert!(rounded_rect_slices(0, 0, [16.0; 4]).is_empty());
        assert!(rounded_rect_slices(400, 0, [16.0; 4]).is_empty());
        assert!(rounded_rect_slices(0, 150, [16.0; 4]).is_empty());
    }

    #[test]
    fn rounded_radius_beyond_window_colapses_safely() {
        // Oversized radii collapse rows via the width>0.0 guard -- never a
        // panic, never a negative width.
        let slices = rounded_rect_slices(400, 150, [4096.0, 0.0, 0.0, 0.0]);
        assert!(slices.iter().all(|r| r.width > 0));
        let all = rounded_rect_slices(400, 150, [4096.0; 4]);
        assert!(all.is_empty(), "every row collapses, any none are emitted");
    }
}
