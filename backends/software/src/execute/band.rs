//! Band-boundary predicates for parallel execution
//! (split from `execute.rs`, WP-19 pure move).

pub(super) fn y_straddles_boundary(y0: f32, y1: f32, boundaries: &[f32]) -> bool {
    boundaries
        .iter()
        .any(|b| (y0 < *b && y1 > *b) || (y1 < *b && y0 > *b))
}

/// True when any segment of `path` (expanded by `pad_y` for stroke
/// width) straddles a horizontal band boundary. Curves use their
/// control-point y-extent (conservative: over-exclusion only sends
/// the stream to the serial path).
pub(super) fn path_crosses_band_boundary(
    path: &bitras_core::geometry::Path2D,
    boundaries: &[f32],
    pad_y: f32,
) -> bool {
    use bitras_core::geometry::PathCommand;
    let crosses = |ya: f32, yb: f32| {
        y_straddles_boundary(ya - pad_y, yb + pad_y, boundaries)
            || y_straddles_boundary(yb - pad_y, ya + pad_y, boundaries)
    };
    let mut cur: Option<(f32, f32)> = None;
    let mut start = (0.0f32, 0.0f32);
    for cmd in &path.commands {
        match *cmd {
            PathCommand::MoveTo(x, y) => {
                cur = Some((x, y));
                start = (x, y);
            }
            PathCommand::LineTo(x, y) => {
                if let Some((_, py)) = cur {
                    if crosses(py, y) {
                        return true;
                    }
                }
                cur = Some((x, y));
            }
            PathCommand::QuadTo(_cx, cy, x, y) | PathCommand::ConicTo(_cx, cy, x, y, _) => {
                if let Some((_, py)) = cur {
                    let lo = py.min(cy).min(y);
                    let hi = py.max(cy).max(y);
                    if crosses(lo, hi) {
                        return true;
                    }
                }
                cur = Some((x, y));
            }
            PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                let _ = (c1x, c2x);
                if let Some((_, py)) = cur {
                    let lo = py.min(c1y).min(c2y).min(y);
                    let hi = py.max(c1y).max(c2y).max(y);
                    if crosses(lo, hi) {
                        return true;
                    }
                }
                cur = Some((x, y));
            }
            PathCommand::Close => {
                if let Some((_, py)) = cur {
                    if crosses(py, start.1) {
                        return true;
                    }
                }
                cur = Some(start);
            }
        }
    }
    false
}
