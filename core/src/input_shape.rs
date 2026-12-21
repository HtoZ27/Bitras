//! Input-region extraction from an alpha mask (F-092, audit #66):
//! hosts (Wayland/x11 input shaping, click-through OSK panels)
//! need the set of opaque rectangles of a rendered surface;
//! this module derives them purely from pixels. The renderer
//! itself owns no window and sets no input region -- hosts call
//! these helpers and pass the rectangles to their platform API.

use crate::geometry::Rect;

/// Per-row runs of pixels whose alpha is `>= threshold`:
/// one [`Rect`] per maximal horizontal run, ordered by row then x.
pub fn alpha_runs(pixels: &[u8], width: u32, height: u32, threshold: u8) -> Vec<Rect> {
    let mut runs = Vec::new();
    if width == 0 || height == 0 {
        return runs;
    }
    let (w, h) = (width as usize, height as usize);
    let available = pixels.len() / 4;
    // Missing texels are transparent, so only rows/columns backed by the
    // buffer need scanning: a short buffer with huge declared dimensions
    // must not cost O(width * height).
    for y in 0..h {
        let Some(row_start) = y.checked_mul(w) else {
            break;
        };
        if row_start >= available {
            break;
        }
        let cols = w.min(available - row_start);
        let mut x = 0usize;
        while x < cols {
            let idx = row_start + x;
            if pixels[idx * 4 + 3] < threshold {
                x += 1;
                continue;
            }
            let x0 = x;
            while x < cols && pixels[(row_start + x) * 4 + 3] >= threshold {
                x += 1;
            }
            runs.push(Rect::new(x0 as f32, y as f32, (x - x0) as f32, 1.0));
        }
    }
    runs
}

/// Merge vertically adjacent runs with identical x/width into
/// taller rectangles (fewer regions for the host to submit).
/// Input must be ordered by row (as [`alpha_runs`] produces).
pub fn merge_vertical_runs(runs: &[Rect]) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::with_capacity(runs.len());
    // Index the last rect per (x, width) so merging stays O(runs) instead of
    // rescanning every prior rect for each row.
    let mut last_by_shape: std::collections::HashMap<(u32, u32), usize> =
        std::collections::HashMap::new();
    for &r in runs {
        let key = (r.x.to_bits(), r.width.to_bits());
        if let Some(&i) = last_by_shape.get(&key) {
            let o = &mut out[i];
            if o.x == r.x && o.width == r.width && (o.y + o.height - r.y).abs() < f32::EPSILON {
                o.height += r.height;
                continue;
            }
        }
        last_by_shape.insert(key, out.len());
        out.push(r);
    }
    out
}

/// Convenience: [`alpha_runs`] + [`merge_vertical_runs`].
pub fn input_region_from_alpha(pixels: &[u8], width: u32, height: u32, threshold: u8) -> Vec<Rect> {
    merge_vertical_runs(&alpha_runs(pixels, width, height, threshold))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(rows: &[&str]) -> (Vec<u8>, u32, u32) {
        let h = rows.len() as u32;
        let w = rows.first().map_or(0, |r| r.len()) as u32;
        let mut px = Vec::new();
        for row in rows {
            for c in row.chars() {
                let a = if c == '#' { 255u8 } else { 0u8 };
                px.extend_from_slice(&[0, 0, 0, a]);
            }
        }
        (px, w, h)
    }

    #[test]
    fn runs_and_merge() {
        let (px, w, h) = mask(&["##..#", "##..#", ".....", ".###."]);
        let runs = alpha_runs(&px, w, h, 1);
        assert_eq!(runs.len(), 5);
        let merged = input_region_from_alpha(&px, w, h, 1);
        assert_eq!(
            merged,
            vec![
                Rect::new(0.0, 0.0, 2.0, 2.0),
                Rect::new(4.0, 0.0, 1.0, 2.0),
                Rect::new(1.0, 3.0, 3.0, 1.0),
            ]
        );
    }

    #[test]
    fn threshold_and_degenerate() {
        // alpha 128 counts at threshold 128 but not 129.
        let px = [0u8, 0, 0, 128];
        assert_eq!(alpha_runs(&px, 1, 1, 128).len(), 1);
        assert!(alpha_runs(&px, 1, 1, 129).is_empty());
        assert!(alpha_runs(&[], 0, 0, 1).is_empty());
        assert!(input_region_from_alpha(&px, 1, 1, 1).len() == 1);
        // Short buffer: missing texels read as transparent.
        let short = alpha_runs(&px, 4, 1, 1);
        assert_eq!(short, vec![Rect::new(0.0, 0.0, 1.0, 1.0)]);
    }
}
