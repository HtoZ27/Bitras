//! Fill-rule classification for CPU tessellators.
//!
//! `earcut` triangulates one outer ring plus disjoint holes. It has no notion
//! of subpaths, winding or fill rules, so callers must group the contours
//! first. This module does that with pure geometry: a containment tree plus
//! the winding number at each nesting level. Backends that cannot use a
//! stencil (Vulkan, WebGPU) feed each [`FillGroup`] to `earcut` as one outer
//! ring plus its holes.
//!
//! The classification is exact for non-self-intersecting contours. A
//! self-intersecting contour has no well-defined nesting; the stencil path in
//! the OpenGL backend remains the exact fallback for that case.

use crate::geometry::{DashPattern, StrokeCap, StrokeJoin};
use crate::geometry::{Path2D, PathCommand};
use crate::scene::{ClipRule, DEFAULT_MITER_LIMIT};

mod kernels;

use kernels::*;

pub use kernels::{
    adaptive_conic_steps, adaptive_cubic_steps, adaptive_quad_steps, FLATTEN_TOLERANCE,
};
mod dash;
mod stroke;

use stroke::near;
#[cfg(test)]
use stroke::{arc_steps, ARC_TOLERANCE};
pub use stroke::{classify_fill, split_self_intersecting, stroke_outline_path, stroke_triangles};

pub use dash::{corner_path, discrete_path, sum_paths, trim_path};
use dash::{dash_runs, DashRun};

/// One filled region: an outer contour and the holes cut out of it.
///
/// Indices refer to the slice passed to [`classify_fill`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FillGroup {
    /// Contour that bounds the filled region.
    pub outer: usize,
    /// Contours subtracted from `outer`, in input order.
    pub holes: Vec<usize>,
}

/// One flattened subpath: its polyline and whether the source closed it.
///
/// Open subpaths keep only their endpoints; no phantom closing edge is
/// added. Transform code that must flatten curves before projecting needs
/// that distinction to clip strokes correctly.
#[derive(Debug, Clone, PartialEq)]
pub struct FlattenedSubpath {
    /// Points along the subpath, including the start point.
    pub points: Vec<(f32, f32)>,
    /// Whether the source subpath ended with [`PathCommand::Close`].
    pub closed: bool,
}

/// Flatten every subpath, preserving open/closed state and order.
///
/// Curves are flattened adaptively to [`FLATTEN_TOLERANCE`]
/// (F-150, audit D-06): step counts scale with curve size instead
/// of the previous fixed 8/12, whose chord error grew unboundedly
/// with size. Conic segments use [`adaptive_conic_steps`]
/// (weight-aware; D-06 remainder).
pub fn flatten_subpaths(path: &Path2D) -> Vec<FlattenedSubpath> {
    fn flush(current: &mut Vec<(f32, f32)>, closed: bool, out: &mut Vec<FlattenedSubpath>) {
        if !current.is_empty() {
            out.push(FlattenedSubpath {
                points: std::mem::take(current),
                closed,
            });
        }
    }

    let mut out: Vec<FlattenedSubpath> = Vec::new();
    let mut current: Vec<(f32, f32)> = Vec::new();
    let mut cur_x = 0.0f32;
    let mut cur_y = 0.0f32;
    let mut start_x = 0.0f32;
    let mut start_y = 0.0f32;

    for cmd in &path.commands {
        match *cmd {
            PathCommand::MoveTo(x, y) => {
                flush(&mut current, false, &mut out);
                current.push((x, y));
                start_x = x;
                start_y = y;
                cur_x = x;
                cur_y = y;
            }
            PathCommand::LineTo(x, y) => {
                if current.is_empty() {
                    current.push((start_x, start_y));
                }
                current.push((x, y));
                cur_x = x;
                cur_y = y;
            }
            PathCommand::QuadTo(cx, cy, x, y) => {
                if current.is_empty() {
                    current.push((start_x, start_y));
                }
                let steps =
                    adaptive_quad_steps((cur_x, cur_y), (cx, cy), (x, y), FLATTEN_TOLERANCE);
                let mut first = 1usize;
                while first <= steps {
                    if steps + 1 - first >= 8 {
                        current.extend(quad_block8((cur_x, cur_y), (cx, cy), (x, y), steps, first));
                        first += 8;
                    } else {
                        let t = first as f32 / steps as f32;
                        let it = 1.0 - t;
                        current.push((
                            it * it * cur_x + 2.0 * it * t * cx + t * t * x,
                            it * it * cur_y + 2.0 * it * t * cy + t * t * y,
                        ));
                        first += 1;
                    }
                }
                cur_x = x;
                cur_y = y;
            }
            PathCommand::ConicTo(cx, cy, x, y, w) => {
                if current.is_empty() {
                    current.push((start_x, start_y));
                }
                // F-048: flatten by exact rational evaluation.
                // D-06 remainder: adaptive, weight-aware step count
                // instead of the fixed 12 (whose 1000px chord error
                // measured ~3.8px).
                let steps =
                    adaptive_conic_steps((cur_x, cur_y), (cx, cy), (x, y), w, FLATTEN_TOLERANCE);
                let mut first = 1usize;
                while first <= steps {
                    if steps + 1 - first >= 8 {
                        current.extend(conic_block8(
                            (cur_x, cur_y),
                            (cx, cy),
                            (x, y),
                            w,
                            steps,
                            first,
                        ));
                        first += 8;
                        continue;
                    }
                    break;
                }
                for i in first..=steps {
                    let t = i as f32 / steps as f32;
                    let pt = crate::geometry::conic_point((cur_x, cur_y), (cx, cy), (x, y), w, t);
                    current.push(pt);
                }
                cur_x = x;
                cur_y = y;
            }
            PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                if current.is_empty() {
                    current.push((start_x, start_y));
                }
                let steps = adaptive_cubic_steps(
                    (cur_x, cur_y),
                    (c1x, c1y),
                    (c2x, c2y),
                    (x, y),
                    FLATTEN_TOLERANCE,
                );
                let mut first = 1usize;
                while first <= steps {
                    if steps + 1 - first >= 8 {
                        current.extend(cubic_block8(
                            (cur_x, cur_y),
                            (c1x, c1y),
                            (c2x, c2y),
                            (x, y),
                            steps,
                            first,
                        ));
                        first += 8;
                        continue;
                    }
                    break;
                }
                for i in first..=steps {
                    let t = i as f32 / steps as f32;
                    let it = 1.0 - t;
                    let px = it * it * it * cur_x
                        + 3.0 * it * it * t * c1x
                        + 3.0 * it * t * t * c2x
                        + t * t * t * x;
                    let py = it * it * it * cur_y
                        + 3.0 * it * it * t * c1y
                        + 3.0 * it * t * t * c2y
                        + t * t * t * y;
                    current.push((px, py));
                }
                cur_x = x;
                cur_y = y;
            }
            PathCommand::Close => {
                flush(&mut current, true, &mut out);
                cur_x = start_x;
                cur_y = start_y;
            }
        }
    }
    flush(&mut current, false, &mut out);
    out
}

/// Flatten a path into closed contours, keeping subpaths separate.
///
/// Unlike a flat point list, subpaths stay separate so a fill can treat inner
/// rings as holes instead of joining them with phantom edges. Curves are
/// flattened at adaptive step counts targeting
/// [`FLATTEN_TOLERANCE`] chord error (0.25px), capped per segment
/// (1024 steps; arc steps capped at 512) -- tolerance may be exceeded
/// only past those caps (R-039). Open subpaths are closed implicitly
/// for filling; subpaths with fewer than 3 points are dropped.
pub fn flatten_contours(path: &Path2D) -> Vec<Vec<(f32, f32)>> {
    flatten_subpaths(path)
        .into_iter()
        .filter(|subpath| subpath.points.len() >= 3)
        .map(|subpath| subpath.points)
        .collect()
}

/// Total flattened arc length of `path` (F-223, eval D-18):
/// closed subpaths include their closing segment, matching
/// [`path_point_at`]'s walk. `side="right"` textPath layout
/// measures offsets back from this total.
pub fn path_length(path: &Path2D) -> f32 {
    flatten_subpaths(path)
        .iter()
        .flat_map(|sp| {
            let n = if sp.closed {
                sp.points.len()
            } else {
                sp.points.len().saturating_sub(1)
            };
            (0..n).map(move |i| {
                let a = sp.points[i];
                let b = sp.points[(i + 1) % sp.points.len().max(1)];
                ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
            })
        })
        .sum()
}

/// Point + unit tangent at arc distance `dist` along the
/// flattened path (F-131, `<textPath>` placement): walks
/// subpath polylines in order (open subpaths included; closed
/// subpaths include their closing segment). `None` when the
/// path is empty or `dist` is past the end (non-finite dist
/// also yields None).
pub fn path_point_at(path: &Path2D, dist: f32) -> Option<((f32, f32), (f32, f32))> {
    if !dist.is_finite() || dist < 0.0 {
        return None;
    }
    let mut remaining = dist;
    for subpath in flatten_subpaths(path) {
        let pts = &subpath.points;
        if pts.len() < 2 {
            continue;
        }
        let seg_count = if subpath.closed {
            pts.len()
        } else {
            pts.len() - 1
        };
        for i in 0..seg_count {
            let (ax, ay) = pts[i];
            let (bx, by) = pts[(i + 1) % pts.len()];
            let dx = bx - ax;
            let dy = by - ay;
            let len = (dx * dx + dy * dy).sqrt();
            if len == 0.0 {
                continue;
            }
            if remaining <= len {
                let t = remaining / len;
                return Some(((ax + dx * t, ay + dy * t), (dx / len, dy / len)));
            }
            remaining -= len;
        }
    }
    None
}

/// Pixel-perfect fill hit test (F-126, #74; zeno `hit_test`
/// analog): whether `(x, y)` is inside the flattened fill under
/// `rule`. Subpaths are implicitly closed (SVG fill semantics);
/// curves flatten at backend step counts.
pub fn hit_test_fill(path: &Path2D, x: f32, y: f32, rule: ClipRule) -> bool {
    let mut winding: i32 = 0;
    let mut crossings: u32 = 0;
    for subpath in flatten_subpaths(path) {
        let pts = &subpath.points;
        if pts.len() < 2 {
            continue;
        }
        let n = pts.len();
        for i in 0..n {
            let (x0, y0) = pts[i];
            let (x1, y1) = pts[(i + 1) % n];
            if y0 <= y {
                if y1 > y && is_left(x0, y0, x1, y1, x, y) > 0.0 {
                    winding += 1;
                }
            } else if y1 <= y && is_left(x0, y0, x1, y1, x, y) < 0.0 {
                winding -= 1;
            }
            // Even-odd ray cast (+x): count edges straddling y
            // whose intersection lies right of the point.
            if (y0 > y) != (y1 > y) {
                let ix = x0 + (y - y0) * (x1 - x0) / (y1 - y0);
                if ix > x {
                    crossings += 1;
                }
            }
        }
    }
    match rule {
        ClipRule::NonZero => winding != 0,
        ClipRule::EvenOdd => !crossings.is_multiple_of(2),
        ClipRule::InverseNonZero => winding == 0,
        ClipRule::InverseEvenOdd => crossings.is_multiple_of(2),
    }
}

/// Signed-area helper for the winding-number count.
fn is_left(x0: f32, y0: f32, x1: f32, y1: f32, x: f32, y: f32) -> f32 {
    (x1 - x0) * (y - y0) - (x - x0) * (y1 - y0)
}

/// Minimum distance from `(x, y)` to the flattened outline
/// (F-126, #74): stroke hit tests compare against `width / 2`.
/// Closing edges count only for closed subpaths. Returns
/// `f32::INFINITY` for empty paths.
pub fn distance_to_outline(path: &Path2D, x: f32, y: f32) -> f32 {
    let mut best = f32::INFINITY;
    for subpath in flatten_subpaths(path) {
        let pts = &subpath.points;
        if pts.is_empty() {
            continue;
        }
        if pts.len() == 1 {
            let d = ((pts[0].0 - x).powi(2) + (pts[0].1 - y).powi(2)).sqrt();
            best = best.min(d);
            continue;
        }
        let edges = if subpath.closed {
            pts.len()
        } else {
            pts.len() - 1
        };
        for i in 0..edges {
            let (ax, ay) = pts[i];
            let (bx, by) = pts[(i + 1) % pts.len()];
            let dx = bx - ax;
            let dy = by - ay;
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let px = ax + t * dx - x;
            let py = ay + t * dy - y;
            let d = (px * px + py * py).sqrt();
            if d < best {
                best = d;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests;
