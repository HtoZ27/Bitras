//! Unified Kawase backdrop-blur algorithm.
//!
//! Single source of truth for the glass blur schedule shared by the
//! software, OpenGL, WebGPU and Vulkan backends. All backends derive the
//! same pass count, texel offsets and tap weights from this module so the
//! glass surface of a given radius renders with the same algorithm on every
//! backend (deterministic per backend; GPU linear filtering approximates
//! the software's rounded texel offsets).

/// Maximum blur radius (px) accepted for a glass surface. Bounds the blur
/// region a backend may be forced to allocate (RAM gate); mirrors the
/// previous per-backend `MAX_GLASS_BLUR` cap.
pub const MAX_BLUR_RADIUS: u32 = 64;

/// Maximum number of Kawase passes. Sized to cover the full
/// [`MAX_BLUR_RADIUS`] at 8px per pass (64 / 8 = 8): the previous cap
/// of 6 silently discarded blur energy for radii above 48px
/// (F-224, eval D-13). Radii at or below 48px are unaffected.
pub const MAX_PASSES: usize = 8;

/// Kawase tap weights: (center, diagonal, axis). Center 1/4, four diagonals
/// 1/8 each, four axes 1/16 each -> total weight 1.0 (energy-conserving).
pub const KAWASE_WEIGHTS: (f32, f32, f32) = (0.25, 0.125, 0.0625);

/// Radius covered per Kawase pass.
const RADIUS_PER_PASS: f32 = 8.0;

/// Sanitize a requested radius to the supported range: finite, non-negative
/// and capped at [`MAX_BLUR_RADIUS`]. NaN degrades to a no-op (0).
fn clamp_radius(radius: f32) -> f32 {
    if radius.is_nan() {
        0.0
    } else {
        radius.clamp(0.0, MAX_BLUR_RADIUS as f32)
    }
}

/// Number of Kawase passes for a blur radius. Always at least 1.
pub fn kawase_passes(radius: f32) -> usize {
    let r = clamp_radius(radius);
    ((r / RADIUS_PER_PASS).ceil() as usize).clamp(1, MAX_PASSES)
}

/// Texel offsets (in texel units) for each Kawase pass, 1..=passes.
/// The first-pass offset scales with the radius; later passes grow by
/// 0.75 texels per pass.
pub fn kawase_offsets(radius: f32) -> Vec<f32> {
    let radius = clamp_radius(radius);
    let passes = kawase_passes(radius);
    (0..passes)
        .map(|i| {
            if i == 0 {
                (radius * 0.25).max(0.5)
            } else {
                0.5 + i as f32 * 0.75
            }
        })
        .collect()
}

/// Region bounds padded by `radius` on each side so blur taps stay inside
/// the sampled region. Returns `(x, y, width, height)`.
pub fn padded_region(x: f32, y: f32, width: f32, height: f32, radius: u32) -> (f32, f32, f32, f32) {
    let r = radius as f32;
    (x - r, y - r, width + 2.0 * r, height + 2.0 * r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_conserve_energy() {
        let (c, d, a) = KAWASE_WEIGHTS;
        let total = c + 4.0 * d + 4.0 * a;
        assert!(
            (total - 1.0).abs() < 1e-6,
            "weights must sum to 1.0, got {total}"
        );
    }

    #[test]
    fn passes_clamped() {
        assert_eq!(kawase_passes(0.0), 1);
        assert_eq!(kawase_passes(8.0), 1);
        assert_eq!(kawase_passes(16.0), 2);
        assert_eq!(kawase_passes(22.0), 3);
        assert_eq!(kawase_passes(MAX_BLUR_RADIUS as f32), MAX_PASSES);
        // F-224 (eval D-13): the full 64px radius is covered, and
        // offsets exist for every pass even at the cap.
        assert_eq!(MAX_PASSES, 8);
        assert_eq!(kawase_offsets(64.0).len(), 8);
        assert_eq!(kawase_passes(48.0), 6);
        assert_eq!(kawase_passes(49.0), 7);
    }

    #[test]
    fn offsets_match_schedule() {
        let offs = kawase_offsets(22.0);
        assert_eq!(offs.len(), 3);
        // First pass scales with the radius; later passes start at 0.5 and
        // grow by 0.75 texels per pass.
        assert!((offs[0] - 5.5).abs() < 1e-6);
        assert_eq!(offs[1], 1.25);
        assert_eq!(offs[2], 2.0);
        for w in offs[1..].windows(2) {
            assert!(w[1] > w[0], "passes after the first must grow");
        }
        // Small radii never collapse below a half-texel first offset.
        assert!(kawase_offsets(1.0)[0] >= 0.5);
    }

    /// #26: kawase_offsets must apply the same MAX_BLUR_RADIUS clamp and
    /// non-finite guard as kawase_passes, so a huge/Inf radius cannot
    /// produce an oversized first offset.
    #[test]
    fn offsets_clamp_radius_and_guard_non_finite() {
        let at_cap = kawase_offsets(MAX_BLUR_RADIUS as f32);
        assert_eq!(at_cap.len(), MAX_PASSES);
        assert_eq!(kawase_offsets(1.0e30), at_cap);
        assert_eq!(kawase_offsets(f32::INFINITY), at_cap);
        let nan = kawase_offsets(f32::NAN);
        assert_eq!(nan.len(), 1);
        assert!(nan.iter().all(|v| v.is_finite()));
        assert!(kawase_offsets(-100.0)
            .iter()
            .all(|v| v.is_finite() && *v >= 0.5));
        assert_eq!(kawase_passes(f32::INFINITY), MAX_PASSES);
        assert_eq!(kawase_passes(f32::NAN), 1);
    }

    #[test]
    fn padded_region_grows_by_2r() {
        let (x, y, w, h) = padded_region(10.0, 20.0, 30.0, 40.0, 4);
        assert_eq!((x, y), (6.0, 16.0));
        assert_eq!((w, h), (38.0, 48.0));
    }
}
