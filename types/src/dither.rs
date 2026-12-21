//! Ordered-dither quantization primitives (moved from
//! `bitras-core`'s `dither` module in F-210 so `Color` can live in
//! this leaf crate; core re-exports them).

/// 8x8 Bayer threshold matrix (values 0..=63, normalized /64).
pub const BAYER8: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// Dither offset in [-0.5, 0.5) for pixel `(x, y)` at quantization.
pub fn dither_offset(x: u32, y: u32) -> f32 {
    (BAYER8[(y & 7) as usize][(x & 7) as usize] as f32 + 0.5) / 64.0 - 0.5
}

/// Quantize one float channel with ordered dithering at `(x, y)`:
/// `floor(v*255 + 0.5 + (bayer-0.5))` clamped, so exact mid-gray
/// values split between the two neighbor levels per the matrix.
pub fn quantize_channel(v: f32, x: u32, y: u32) -> u8 {
    let scaled = v.clamp(0.0, 1.0) * 255.0;
    (scaled + 0.5 + dither_offset(x, y))
        .floor()
        .clamp(0.0, 255.0) as u8
}
