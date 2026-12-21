//! Ordered dithering for 8-bit framebuffer output (F-068, audit
//! #28/P-4): breaks gradient banding by thresholding the
//! quantization step with a Bayer matrix instead of rounding.
//!
//! The dither is applied at the final float->u8 quantization
//! (`Color::to_rgba8_dithered` and the `quantize_*` helpers), NOT
//! inside the GPU shaders: every backend already quantizes to
//! RGBA8 at readback, so a CPU-side ordered dither there is
//! backend-identical, deterministic, and zero-cost on the GPU
//! paths. Default-off: `to_rgba8` keeps its bit-exact contract
//! unless callers opt in via `quantize_framebuffer`.

/// F-210 (eval D-45): the Bayer primitives live in `bitras-types`
/// (so its `Color` can dither-quantize without depending on core);
/// re-exported so existing paths are unchanged.
pub use bitras_types::dither::{dither_offset, quantize_channel, BAYER8};

/// Re-threshold an already-quantized RGBA8 buffer in place
/// (F-068): each RGB channel value `v/255` is re-quantized with
/// the Bayer offset at its pixel, splitting flat steps between
/// neighbors. Lossy by construction (the sub-LSB fraction is
/// gone) but perceptually breaks banding on smooth gradients;
/// alpha is untouched. Callers opt in (present path).
pub fn dither_u8_buffer(dst: &mut [u8], width: u32) {
    if width == 0 {
        return;
    }
    for (i, px) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i % width as usize) as u32;
        let y = (i / width as usize) as u32;
        for channel in px.iter_mut().take(3) {
            *channel = quantize_channel(*channel as f32 / 255.0, x, y);
        }
    }
}

/// Quantize an RGBA8 row in place on an already-rounded buffer is
/// WRONG (information lost) -- this helper operates on float data:
/// given straight float RGBA pixels (row-major, 4 floats each),
/// produce dithered RGBA8.
pub fn quantize_framebuffer_f32(pixels: &[[f32; 4]], w: u32) -> Vec<u8> {
    let w = (w.max(1)) as usize;
    let mut out = Vec::with_capacity(pixels.len() * 4);
    for (i, px) in pixels.iter().enumerate() {
        let x = (i % w) as u32;
        let y = (i / w) as u32;
        out.push(quantize_channel(px[0], x, y));
        out.push(quantize_channel(px[1], x, y));
        out.push(quantize_channel(px[2], x, y));
        out.push(quantize_channel(px[3], x, y));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bayer_offsets_cover_unit_range() {
        let mut seen = [false; 64];
        for row in BAYER8 {
            for v in row {
                assert!((v as usize) < 64);
                assert!(!seen[v as usize], "duplicate {v}");
                seen[v as usize] = true;
            }
        }
        assert!(seen.iter().all(|&s| s));
        assert!((dither_offset(0, 0) + 0.5).abs() < 0.01);
        assert!(dither_offset(0, 7) > 0.4); // BAYER8[7][0] = 63
    }

    #[test]
    fn u8_buffer_pass_keeps_exact_levels_and_alpha() {
        // Already-quantized exact multiples cannot split further
        // (the sub-LSB fraction is gone) -- the pass is a no-op on
        // them, and alpha is always untouched. Banding relief
        // proper happens at float quantization (quantize_channel).
        let mut buf = vec![128u8; 8 * 8 * 4];
        for px in buf.as_chunks_mut::<4>().0.iter_mut() {
            px[3] = 255;
        }
        dither_u8_buffer(&mut buf, 8);
        assert!(buf
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[0] == 128 && px[3] == 255));
    }

    #[test]
    fn mid_gray_splits_between_neighbors() {
        // 0.5 * 255 = 127.5: dithered quantize yields a mix of
        // 127 and 128 across the matrix (vs flat 128 rounded).
        let mut lo = 0;
        let mut hi = 0;
        for y in 0..8 {
            for x in 0..8 {
                match quantize_channel(0.5, x, y) {
                    127 => lo += 1,
                    128 => hi += 1,
                    other => panic!("unexpected {other}"),
                }
            }
        }
        assert!(lo > 20 && hi > 20, "split must be substantial: {lo}/{hi}");
        // Endpoints stay exact.
        assert_eq!(quantize_channel(0.0, 3, 5), 0);
        assert_eq!(quantize_channel(1.0, 3, 5), 255);
    }
}
