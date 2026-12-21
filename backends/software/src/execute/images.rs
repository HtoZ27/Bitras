//! Image-source resolution (split from `execute.rs`,
//! WP-19 pure move).

use super::*;

/// F-197: where one image draw takes its pixels from -- the per-backend
/// pixmap cache (no copy) or a store clone that is then kept after the draw.
pub(super) enum ImageSource<'a> {
    Cached(&'a sk::Pixmap),
    Owned(sk::Pixmap),
}

impl ImageSource<'_> {
    pub(super) fn pixmap(&self) -> &sk::Pixmap {
        match self {
            ImageSource::Cached(p) => p,
            ImageSource::Owned(p) => p,
        }
    }
}

/// F-197: whether a UV rect covers the whole image, using the same epsilon
/// as [`crop_uv_rect`]. Only then can the cached full-image pixmap be drawn.
pub(super) fn uv_is_full(uv: [f32; 4]) -> bool {
    uv.iter().all(|v| v.is_finite())
        && (uv[0] - 0.0).abs() < 1e-6
        && (uv[1] - 0.0).abs() < 1e-6
        && (uv[2] - 1.0).abs() < 1e-6
        && (uv[3] - 1.0).abs() < 1e-6
}

/// F-069: crop an RGBA8 source to a UV subrect, returning
/// `(width, height, pixels)`. Reversed ranges mirror the crop.
/// Full-range UVs return the buffer unchanged (zero copy path is
/// the caller's original `pixels` move for the common case only
/// when the rect is exactly `[0,0,1,1]`).
pub(super) fn crop_uv_rect(
    pixels: Vec<u8>,
    w: u32,
    h: u32,
    uv: [f32; 4],
) -> Option<(u32, u32, Vec<u8>)> {
    let [u0, v0, u1, v1] = uv;
    if ![u0, v0, u1, v1].iter().all(|v| v.is_finite()) || w == 0 || h == 0 {
        return None;
    }
    if (u0 - 0.0).abs() < 1e-6
        && (v0 - 0.0).abs() < 1e-6
        && (u1 - 1.0).abs() < 1e-6
        && (v1 - 1.0).abs() < 1e-6
    {
        return Some((w, h, pixels));
    }
    let flip_x = u1 < u0;
    let flip_y = v1 < v0;
    let px = |u: f32| -> i64 { (u * w as f32).round() as i64 };
    let py = |v: f32| -> i64 { (v * h as f32).round() as i64 };
    let x0 = px(u0.min(u1)).clamp(0, w as i64) as usize;
    let x1 = px(u0.max(u1)).clamp(0, w as i64) as usize;
    let y0 = py(v0.min(v1)).clamp(0, h as i64) as usize;
    let y1 = py(v0.max(v1)).clamp(0, h as i64) as usize;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let cw = x1 - x0;
    let ch = y1 - y0;
    let mut out = vec![0u8; cw * ch * 4];
    for row in 0..ch {
        let sy = if flip_y { y1 - 1 - row } else { y0 + row };
        let src_row = &pixels[(sy * w as usize + x0) * 4..(sy * w as usize + x1) * 4];
        if flip_x {
            for (i, px4) in src_row.as_chunks::<4>().0.iter().enumerate() {
                let d = (cw - 1 - i) * 4;
                out[(row * cw) * 4 + d..(row * cw) * 4 + d + 4].copy_from_slice(px4);
            }
        } else {
            out[row * cw * 4..(row + 1) * cw * 4].copy_from_slice(src_row);
        }
    }
    Some((cw as u32, ch as u32, out))
}
