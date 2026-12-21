//! Easing: how a segment progresses between two keyframes.
//!
//! One representation only: [`Interpolation::CubicBezier`] carries
//! the temporal handles of the segment -- the *out* handle of the
//! starting keyframe and the *in* handle of the ending one, the
//! same pairing Lottie files store per keyframe pair. The solver
//! is a fixed 60-iteration bisection over `[0, 1]` (monotonic in x
//! whenever the handles are valid, which validation enforces), so
//! cost and results are perfectly predictable.

/// Segment interpolation kind, carried by the outgoing keyframe.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Interpolation {
    /// Constant-rate progress.
    #[default]
    Linear,
    /// Hold the starting value until the segment end.
    Hold,
    /// Cubic-bezier easing with temporal handles. `out_x`/`in_x`
    /// must lie in `[0, 1]` (validated); `out_y`/`in_y` are free
    /// (overshoot is legal).
    CubicBezier {
        out_x: f32,
        out_y: f32,
        in_x: f32,
        in_y: f32,
    },
}

fn cubic(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}

impl Interpolation {
    /// CSS `ease-in`: cubic-bezier(0.42, 0, 1, 1).
    pub const fn ease_in() -> Self {
        Self::CubicBezier {
            out_x: 0.42,
            out_y: 0.0,
            in_x: 1.0,
            in_y: 1.0,
        }
    }

    /// CSS `ease-out`: cubic-bezier(0, 0, 0.58, 1).
    pub const fn ease_out() -> Self {
        Self::CubicBezier {
            out_x: 0.0,
            out_y: 0.0,
            in_x: 0.58,
            in_y: 1.0,
        }
    }

    /// CSS `ease-in-out`: cubic-bezier(0.42, 0, 0.58, 1).
    pub const fn ease_in_out() -> Self {
        Self::CubicBezier {
            out_x: 0.42,
            out_y: 0.0,
            in_x: 0.58,
            in_y: 1.0,
        }
    }

    /// Handles are valid when finite with x components in `[0, 1]`.
    pub fn handles_valid(self) -> bool {
        match self {
            Interpolation::Linear | Interpolation::Hold => true,
            Interpolation::CubicBezier {
                out_x,
                out_y,
                in_x,
                in_y,
            } => {
                out_x.is_finite()
                    && out_y.is_finite()
                    && in_x.is_finite()
                    && in_y.is_finite()
                    && (0.0..=1.0).contains(&out_x)
                    && (0.0..=1.0).contains(&in_x)
            }
        }
    }

    /// Map raw segment progress `x`  in  [0, 1] to eased progress.
    /// Input is sanitized: NaN reads as 0, out-of-range clamps.
    /// The result may leave `[0, 1]` with overshooting handles.
    pub fn sample(self, x: f64) -> f64 {
        let x = if x.is_nan() { 0.0 } else { x.clamp(0.0, 1.0) };
        match self {
            Interpolation::Linear => x,
            Interpolation::Hold => 0.0,
            Interpolation::CubicBezier {
                out_x,
                out_y,
                in_x,
                in_y,
            } => {
                if x <= 0.0 {
                    return 0.0;
                }
                if x >= 1.0 {
                    return 1.0;
                }
                // Bisection from the full [0, 1] domain, every time:
                // no warm-start state leaks between samples.
                let (ox, ix) = (f64::from(out_x), f64::from(in_x));
                let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    if cubic(0.0, ox, ix, 1.0, mid) < x {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                cubic(0.0, f64::from(out_y), f64::from(in_y), 1.0, 0.5 * (lo + hi))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_and_hold() {
        assert_eq!(Interpolation::Linear.sample(0.25), 0.25);
        assert_eq!(Interpolation::Hold.sample(0.0), 0.0);
        assert_eq!(Interpolation::Hold.sample(0.999), 0.0);
        assert_eq!(Interpolation::Linear.sample(f64::NAN), 0.0);
    }

    #[test]
    fn cubic_matches_css_reference_values() {
        // CSS `ease` = cubic-bezier(0.25, 0.1, 0.25, 1); at x=0.5 the
        // known reference output is ~ 0.8024.
        let ease = Interpolation::CubicBezier {
            out_x: 0.25,
            out_y: 0.1,
            in_x: 0.25,
            in_y: 1.0,
        };
        let y = ease.sample(0.5);
        assert!((y - 0.8024).abs() < 0.001, "y={y}");
        // Endpoints are exact.
        assert_eq!(ease.sample(0.0), 0.0);
        assert_eq!(ease.sample(1.0), 1.0);
        // ease-in-out is symmetric through the midpoint (within
        // f32 handle quantization, ~1e-8).
        assert!((Interpolation::ease_in_out().sample(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn cubic_is_monotonic_for_valid_handles() {
        let e = Interpolation::ease_in_out();
        let mut prev = f64::MIN;
        for i in 0..=100 {
            let y = e.sample(f64::from(i) / 100.0);
            assert!(y >= prev, "non-monotonic at {i}");
            prev = y;
        }
    }

    #[test]
    fn overshoot_handles_leave_unit_range() {
        // out_y > 1 produces progress above 1 mid-segment (anticipation/
        // overshoot easings) -- legal by design.
        let e = Interpolation::CubicBezier {
            out_x: 0.3,
            out_y: 1.8,
            in_x: 0.7,
            in_y: 1.8,
        };
        assert!(e.sample(0.5) > 1.0);
        assert!(e.handles_valid());
        assert!(!Interpolation::CubicBezier {
            out_x: 1.5,
            out_y: 0.0,
            in_x: 0.5,
            in_y: 1.0
        }
        .handles_valid());
    }
}
