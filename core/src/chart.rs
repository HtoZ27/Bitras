//! Lightweight chart/path helpers for dashboards and sparklines.
//!
//! All builders are pure `Path2D` generators -- no dependencies, no rendering
//! state. They mirror the `Path2D` API in [`crate::geometry`] and stay
//! compatible with the `NodeKind::Path` scene node and the iced canvas bridge.
//!
//! Library-only by design (audit #63): no backend consumes this module;
//! applications call the builders to produce scene/canvas paths. The
//! builders are pure functions of their inputs, so there is no wiring
//! to do -- the output paths render through every backend like any other
//! `Path2D`.

use crate::geometry::{Path2D, Rect};

/// Build a polyline path through `points` (move to first, line to the rest).
pub fn line_series(points: &[(f32, f32)]) -> Path2D {
    let mut path = Path2D::new();
    let Some((first, rest)) = points.split_first() else {
        return path;
    };
    path.move_to(first.0, first.1);
    for (x, y) in rest {
        path.line_to(*x, *y);
    }
    path
}

/// Build a bar series: one filled rectangle per value, `bar_w` wide, baseline
/// at `baseline_y`, growing toward `direction` (+1 up, -1 down from the line).
pub fn bar_series(points: &[(f32, f32)], bar_w: f32, baseline_y: f32, direction: f32) -> Path2D {
    let mut path = Path2D::new();
    let dir = if direction >= 0.0 { 1.0 } else { -1.0 };
    for (x, y) in points {
        let (top, bottom) = if dir > 0.0 {
            (*y, baseline_y)
        } else {
            (baseline_y, *y)
        };
        path.move_to(*x, top)
            .line_to(*x, bottom)
            .line_to(*x + bar_w, bottom)
            .line_to(*x + bar_w, top)
            .close();
    }
    path
}

/// Build a smooth-ish sparkline: a polyline through the points normalised to
/// `bounds` (series values are mapped into the box by min/max span).
pub fn sparkline(points: &[f32], bounds: Rect) -> Path2D {
    let mut path = Path2D::new();
    let Some((min, max)) = min_max(points) else {
        return path;
    };
    let span = (max - min).max(f32::EPSILON);
    let denom = points.len().saturating_sub(1).max(1) as f32;
    for (i, v) in points.iter().enumerate() {
        let x = if points.len() == 1 {
            bounds.x + bounds.width * 0.5
        } else {
            bounds.x + (i as f32 / denom) * bounds.width
        };
        let t = (v - min) / span;
        // Flip Y so larger values are drawn higher (down-screen is +y).
        let y = bounds.y + bounds.height * (1.0 - t);
        if i == 0 {
            path.move_to(x, y);
        } else {
            path.line_to(x, y);
        }
    }
    path
}

fn min_max(values: &[f32]) -> Option<(f32, f32)> {
    let mut it = values.iter().copied();
    let first = it.next()?;
    let (mut lo, mut hi) = (first, first);
    for v in it {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    Some((lo, hi))
}

/// Build horizontal grid lines across `bounds` at `step` vertical spacing,
/// starting from the first multiple of `step` below `bounds.bottom()`.
pub fn h_grid_lines(bounds: Rect, step: f32) -> Path2D {
    let mut path = Path2D::new();
    if !step.is_finite()
        || step <= 0.0
        || !bounds.x.is_finite()
        || !bounds.y.is_finite()
        || !bounds.width.is_finite()
        || !bounds.height.is_finite()
        || bounds.width <= 0.0
        || bounds.height <= 0.0
    {
        return path;
    }
    // Bound output geometry for very small steps (untrusted/dashboard input).
    const MAX_GRID_LINES: usize = 4096;
    let count = ((bounds.height as f64 / step as f64).floor() as u64)
        .saturating_add(1)
        .min(MAX_GRID_LINES as u64) as usize;
    let top = bounds.top();
    for i in 0..count {
        let y = (bounds.bottom() as f64 - i as f64 * step as f64) as f32;
        if y < top {
            break;
        }
        path.move_to(bounds.x, y).line_to(bounds.right(), y);
    }
    path
}

/// Return the x-positions where vertical gutter lines should be drawn for a
/// series of `n` points across `bounds` (start, end, and interior points).
pub fn x_positions(bounds: Rect, n: usize) -> Vec<f32> {
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![bounds.x + bounds.width / 2.0];
    }
    let denom = (n - 1) as f32;
    (0..n)
        .map(|i| bounds.x + i as f32 / denom * bounds.width)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_series_empty() {
        assert!(line_series(&[]).is_empty());
    }

    #[test]
    fn line_series_single_point() {
        let p = line_series(&[(5.0, 7.0)]);
        assert_eq!(p.commands.len(), 1);
        assert!(matches!(
            p.commands[0],
            crate::geometry::PathCommand::MoveTo(5.0, 7.0)
        ));
    }

    #[test]
    fn line_series_polyline() {
        let p = line_series(&[(0.0, 0.0), (10.0, 5.0), (20.0, 0.0)]);
        assert_eq!(p.commands.len(), 3, "move + 2 lines");
        let bb = p.bounding_box().unwrap();
        assert_eq!(bb.x, 0.0);
        assert_eq!(bb.width, 20.0);
    }

    #[test]
    fn bar_series_geometry() {
        let p = bar_series(&[(0.0, 10.0), (20.0, 5.0)], 8.0, 0.0, 1.0);
        // 2 bars x (move + 3 lines + close) = 10 commands, 2 sub-paths.
        assert_eq!(p.commands.len(), 10);
        let bb = p.bounding_box().unwrap();
        assert_eq!(bb.x, 0.0);
        assert_eq!(bb.right(), 28.0);
        assert_eq!(bb.top(), 0.0);
        assert_eq!(bb.bottom(), 10.0);
    }

    #[test]
    fn bar_series_downward_direction() {
        let p = bar_series(&[(0.0, 10.0)], 8.0, 5.0, -1.0);
        let bb = p.bounding_box().unwrap();
        assert_eq!(bb.top(), 5.0, "downward bars extend below baseline");
        assert_eq!(bb.bottom(), 10.0);
    }

    #[test]
    fn sparkline_empty() {
        assert!(sparkline(&[], Rect::new(0.0, 0.0, 100.0, 20.0)).is_empty());
    }

    #[test]
    fn sparkline_normalises_to_bounds() {
        let p = sparkline(&[0.0, 1.0], Rect::new(0.0, 0.0, 100.0, 20.0));
        let bb = p.bounding_box().unwrap();
        // x spans 0..100; y maps 0->20 (bottom) and 1->0 (top).
        assert_eq!(bb.x, 0.0);
        assert_eq!(bb.width, 100.0);
        assert_eq!(bb.top(), 0.0);
        assert_eq!(bb.bottom(), 20.0);
    }

    #[test]
    fn sparkline_flat_series_does_not_div_by_zero() {
        let p = sparkline(&[5.0, 5.0, 5.0], Rect::new(0.0, 0.0, 60.0, 10.0));
        assert!(!p.is_empty());
        let bb = p.bounding_box().unwrap();
        assert_eq!(bb.height, 0.0, "flat series stays on one line");
    }

    #[test]
    fn h_grid_lines_spacing() {
        let p = h_grid_lines(Rect::new(0.0, 0.0, 100.0, 100.0), 25.0);
        // 0, 25, 50, 75, 100 -> 5 line commands x (move+line) = 10.
        assert_eq!(p.commands.len(), 10);
    }

    #[test]
    fn h_grid_lines_invalid_step() {
        assert!(h_grid_lines(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0).is_empty());
    }

    #[test]
    fn x_positions_endpoints() {
        let x = x_positions(Rect::new(10.0, 0.0, 90.0, 10.0), 3);
        assert_eq!(x, vec![10.0, 55.0, 100.0]);
        assert_eq!(x_positions(Rect::new(0.0, 0.0, 100.0, 10.0), 1), vec![50.0]);
        assert!(x_positions(Rect::new(0.0, 0.0, 100.0, 10.0), 0).is_empty());
    }
}
