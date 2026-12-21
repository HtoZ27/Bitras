//! Signed distance field for glyph masks (F-084, audit #7):
//! converts an antialiased coverage mask into a signed-distance
//! field (pixels; positive inside the shape) via a two-pass
//! chamfer distance transform. Threshold at alpha 128 decides
//! inside/outside; distances are to the nearest opposite texel
//! center minus 0.5, so the iso-surface sits on texel edges and
//! `clamp(0.5 + d, 0, 1)` reproduces ~1px antialiasing at native
//! resolution while staying smooth when scaled (the SDF point).
//!
//! GPU storage: `0.5 + d / (2*R)` clamped to `0..1` (see
//! [`distance_to_alpha`]); shaders recover coverage with a
//! derivative-width smoothstep around 0.5.

/// Padding (px) software/GPU glyph rasterizers add around a mask
/// before computing its SDF, so outside distances are meaningful
/// beyond the tight glyph bounds.
pub const SDF_PADDING: u32 = 4;

/// Signed distance (px, positive inside) for a coverage mask.
/// `alpha` is packed coverage bytes (`w*h`); threshold 128.
pub fn signed_distance(alpha: &[u8], w: u32, h: u32) -> Vec<f32> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || alpha.len() < w * h {
        return Vec::new();
    }
    let inside = |x: usize, y: usize| alpha[y * w + x] >= 128;
    // dist_to_outside: for inside px, distance to nearest outside px.
    // dist_to_inside: for outside px, distance to nearest inside px.
    // One chamfer pass pair computes both via initialization:
    // seed inside px with 0 in dist_to_outside's inverse... simpler:
    // compute unsigned EDT to the nearest "zero" set twice by
    // flipping the predicate.
    let to_outside = chamfer_dist(alpha, w, h, true);
    let to_inside = chamfer_dist(alpha, w, h, false);
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            out[i] = if inside(x, y) {
                to_outside[i] - 0.5
            } else {
                -(to_inside[i] - 0.5)
            };
        }
    }
    out
}

/// Two-pass chamfer distance (weights 1 / sqrt2) to the nearest
/// texel of the target class: `to_outside=true` targets
/// alpha<128 (background), `false` targets alpha>=128.
fn chamfer_dist(alpha: &[u8], w: usize, h: usize, to_outside: bool) -> Vec<f32> {
    const INF: f32 = 1e9;
    let is_target = |x: usize, y: usize| {
        let a = alpha[y * w + x] >= 128;
        if to_outside {
            !a
        } else {
            a
        }
    };
    let mut dist = vec![INF; w * h];
    for y in 0..h {
        for x in 0..w {
            if is_target(x, y) {
                dist[y * w + x] = 0.0;
            }
        }
    }
    // Forward pass (neighbors already visited: W, NW, N, NE).
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut best = dist[i];
            if x > 0 {
                best = best.min(dist[i - 1] + 1.0);
            }
            if y > 0 {
                best = best.min(dist[i - w] + 1.0);
                if x > 0 {
                    best = best.min(dist[i - w - 1] + std::f32::consts::SQRT_2);
                }
                if x + 1 < w {
                    best = best.min(dist[i - w + 1] + std::f32::consts::SQRT_2);
                }
            }
            dist[i] = best;
        }
    }
    // Backward pass (E, SE, S, SW).
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut best = dist[i];
            if x + 1 < w {
                best = best.min(dist[i + 1] + 1.0);
            }
            if y + 1 < h {
                best = best.min(dist[i + w] + 1.0);
                if x + 1 < w {
                    best = best.min(dist[i + w + 1] + std::f32::consts::SQRT_2);
                }
                if x > 0 {
                    best = best.min(dist[i + w - 1] + std::f32::consts::SQRT_2);
                }
            }
            dist[i] = best;
        }
    }
    dist
}

/// Pad a coverage mask with `pad` transparent texels on every
/// side (so signed distances reach outside the tight glyph).
pub fn pad_mask(alpha: &[u8], w: u32, h: u32, pad: u32) -> (Vec<u8>, u32, u32) {
    // B8#9: checked dimensions and short-buffer tolerance -- a hostile
    // (w, h, pad) must not overflow nw*nh or panic slicing alpha.
    let (Some(nw), Some(nh)) = (
        (w as usize).checked_add(2 * pad as usize),
        (h as usize).checked_add(2 * pad as usize),
    ) else {
        return (alpha.to_vec(), w, h);
    };
    let Some(total) = nw.checked_mul(nh) else {
        return (alpha.to_vec(), w, h);
    };
    if total > 64 * 1024 * 1024 {
        return (alpha.to_vec(), w, h);
    }
    let pad = pad as usize;
    let w = w as usize;
    let h = h as usize;
    let mut out = vec![0u8; total];
    for y in 0..h {
        let Some(src) = alpha.get(y * w..y * w + w) else {
            // Short buffer: copy the available prefix of this row.
            if let Some(part) = alpha.get(y * w..) {
                let n = part.len().min(w);
                out[(y + pad) * nw + pad..(y + pad) * nw + pad + n].copy_from_slice(&part[..n]);
            }
            continue;
        };
        out[(y + pad) * nw + pad..(y + pad) * nw + pad + w].copy_from_slice(src);
    }
    (out, nw as u32, nh as u32)
}

/// Map signed distance to stored alpha: `0.5 + d/(2R)` clamped.
/// `None` distances > R saturate (the field's spread).
pub fn distance_to_alpha(d: f32, range: f32) -> u8 {
    // B8#9: NaN distance is fully transparent (explicit, not via the
    // `as u8` cast); +/-Inf saturate through the clamp.
    if d.is_nan() {
        return 0;
    }
    ((0.5 + d / (2.0 * range.max(0.001))).clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Coverage from signed distance at native resolution:
/// `clamp(0.5 + d, 0, 1)` (1 texel AA band).
pub fn coverage_from_distance(d: f32) -> f32 {
    (0.5 + d).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdf_block_signs_and_edge() {
        // 5x5 filled block in 9x9 canvas.
        let (w, h) = (9u32, 9u32);
        let mut alpha = vec![0u8; (w * h) as usize];
        for y in 2..7u32 {
            for x in 2..7u32 {
                alpha[(y * w + x) as usize] = 255;
            }
        }
        let d = signed_distance(&alpha, w, h);
        let at = |x: u32, y: u32| d[(y * w + x) as usize];
        assert!(at(4, 4) > 1.5, "center deep inside: {}", at(4, 4));
        assert!(
            at(2, 4) > 0.0 && at(2, 4) < 1.0,
            "edge inside ~0.5: {}",
            at(2, 4)
        );
        assert!(
            at(1, 4) < 0.0 && at(1, 4) > -1.0,
            "edge outside ~-0.5: {}",
            at(1, 4)
        );
        assert!(at(0, 0) < -2.0, "far outside: {}", at(0, 0));
        assert!((coverage_from_distance(at(2, 4)) - 1.0).abs() < 0.51);
    }

    #[test]
    fn sdf_empty_and_full() {
        assert!(signed_distance(&[0u8; 16], 4, 4).iter().all(|d| *d < 0.0));
        assert!(signed_distance(&[255u8; 16], 4, 4).iter().all(|d| *d > 0.0));
        assert!(signed_distance(&[], 0, 0).is_empty());
        let (padded, pw, ph) = pad_mask(&[255u8; 4], 2, 2, 3);
        assert_eq!((pw, ph), (8, 8));
        assert_eq!(padded[3 * 8 + 3], 255);
        assert_eq!(distance_to_alpha(0.0, 4.0), 128);
        assert_eq!(distance_to_alpha(100.0, 4.0), 255);
        assert_eq!(distance_to_alpha(-100.0, 4.0), 0);
    }
}
