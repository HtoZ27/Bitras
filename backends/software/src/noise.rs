//! Turbulence value-noise helpers (split from `lib.rs`,
//! WP-19 pure move).

/// Turbulence value noise (F-060; shared by the turbulence prim
/// and turbulence displacement maps, F-118).
fn turb_hash2(ix: i32, iy: i32, seed: u32, ch: u32) -> f32 {
    let mut h = seed ^ ch.wrapping_mul(0x9E37_79B9);
    h ^= (ix as u32).wrapping_mul(0x85EB_CA6B);
    h ^= (iy as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 13;
    h = h.wrapping_mul(0x27D4_EB2F);
    h ^= h >> 15;
    h as f32 / 4294967296.0
}

fn turb_vnoise(px: f32, py: f32, seed: u32, ch: u32) -> f32 {
    let ix = px.floor() as i32;
    let iy = py.floor() as i32;
    let fx = px - ix as f32;
    let fy = py - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = turb_hash2(ix, iy, seed, ch);
    let b = turb_hash2(ix + 1, iy, seed, ch);
    let c = turb_hash2(ix, iy + 1, seed, ch);
    let d = turb_hash2(ix + 1, iy + 1, seed, ch);
    a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy
}

/// One turbulence channel value at surface pixel (x, y) (F-118).
pub(super) fn turb_value(turb: &bitras_core::scene::Turbulence, x: i32, y: i32, ch: u32) -> f32 {
    let (mut fractal, mut ridged, mut norm) = (0.0f32, 0.0f32, 0.0f32);
    let (mut fx, mut fy, mut amp) = (turb.base_frequency.0, turb.base_frequency.1, 0.5f32);
    for oct in 0..turb.octaves.min(16) {
        let n = turb_vnoise(
            x as f32 * fx,
            y as f32 * fy,
            turb.seed.wrapping_add(oct.wrapping_mul(101)),
            ch,
        );
        fractal += amp * n;
        ridged += amp * (2.0 * n - 1.0).abs();
        norm += amp;
        fx *= 2.0;
        fy *= 2.0;
        amp *= 0.5;
    }
    if norm > 0.0 {
        match turb.turb_type {
            bitras_core::scene::TurbType::Turbulence => ridged / norm,
            bitras_core::scene::TurbType::FractalNoise => fractal / norm,
        }
    } else {
        0.0
    }
}
