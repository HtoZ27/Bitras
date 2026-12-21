//! Small math types: vectors, colors, rectangles, transforms.
//!
//! Conventions (frozen, plan sec.3):
//! - Rotation is in **radians**.
//! - Local matrix:
//!   `T(position) * R(rotation) * Skew(skew, skew_axis) * S(scale) * T(-anchor)`,
//!   where Skew is the Lottie/AE shear
//!   `R(-axis) * ShearX(-tan(skew)) * R(axis)` (identity at skew 0).
//! - World matrix: `M_parent * M_local`.
//! - [`Matrix2D`] maps `(x, y)` to `(a*x + c*y + tx, b*x + d*y + ty)`,
//!   the same `(a, c, e)` convention as bitras's SVG transform, and
//!   [`Matrix2D::to_matrix4`] emits the column-major layout bitras
//!   nodes expect: `[a,b,0,0, c,d,0,0, 0,0,1,0, tx,ty,0,1]`.
//! - Color interpolation is premultiplied-alpha (engine semantics,
//!   F-059 in core), never a straight channel mix.

/// A 2D vector / point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
    pub const ONE: Self = Self { x: 1.0, y: 1.0 };

    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Linear interpolation by `t` (unclamped: easing overshoot is
    /// the caller's decision, see the evaluator).
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
        }
    }

    pub(crate) fn lerp_f64(self, other: Self, t: f64) -> Self {
        Self {
            x: (f64::from(self.x) + (f64::from(other.x) - f64::from(self.x)) * t) as f32,
            y: (f64::from(self.y) + (f64::from(other.y) - f64::from(self.y)) * t) as f32,
        }
    }

    pub(crate) fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// F-210 (eval D-45): `Color` is the shared leaf type from
/// `bitras-types` (also `bitras_core::color::Color`) -- the
/// animation bridge no longer converts between twin structs.
pub use bitras_types::Color;

/// F-210 (eval D-45): shared leaf `Rect` from `bitras-types`.
pub use bitras_types::Rect;

/// Affine 2D matrix: `x' = a*x + c*y + tx`, `y' = b*x + d*y + ty`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Matrix2D {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for Matrix2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Sine/cosine without libm: quadrant reduction to [-pi/4, pi/4]
/// plus Taylor polynomials in `f64`. Pure arithmetic, so results
/// are bit-identical across platforms (unlike libm `sin_cos`),
/// which the determinism contract in sec.16.7 relies on. Angles are
/// expected in animation ranges; huge magnitudes lose precision
/// in the reduction, as with any f64 argument reduction.
fn sin_cos_f64(x: f64) -> (f64, f64) {
    use core::f64::consts::FRAC_PI_2;
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    fn floor_f64(x: f64) -> f64 {
        let t = x as i64 as f64; // truncates toward zero (saturating)
        if t > x {
            t - 1.0
        } else {
            t
        }
    }
    fn ceil_f64(x: f64) -> f64 {
        let t = x as i64 as f64;
        if t < x {
            t + 1.0
        } else {
            t
        }
    }
    // Reduce modulo 2pi first so the quadrant conversion below cannot
    // saturate i64 for huge finite angles (e.g. f32::MAX): saturation used
    // to leave |r| ~ |x| and blow up the Taylor polynomials.
    const TAU: f64 = 2.0 * core::f64::consts::PI;
    let x = {
        let r = x % TAU;
        if r < 0.0 {
            r + TAU
        } else {
            r
        }
    };
    let q = x / FRAC_PI_2;
    let k = if q >= 0.0 {
        floor_f64(q + 0.5)
    } else {
        ceil_f64(q - 0.5)
    };
    let r = x - k * FRAC_PI_2;
    // Taylor polynomials on |r| <= pi/4: error < 1e-13.
    let r2 = r * r;
    let sin_r = r
        * (1.0
            + r2 * (-1.0 / 6.0
                + r2 * (1.0 / 120.0
                    + r2 * (-1.0 / 5040.0 + r2 * (1.0 / 362880.0 + r2 * (-1.0 / 39916800.0))))));
    let cos_r = 1.0
        + r2 * (-0.5
            + r2 * (1.0 / 24.0
                + r2 * (-1.0 / 720.0 + r2 * (1.0 / 40320.0 + r2 * (-1.0 / 3628800.0)))));
    let q = ((k as i64) % 4 + 4) % 4;
    match q {
        0 => (sin_r, cos_r),
        1 => (cos_r, -sin_r),
        2 => (-sin_r, -cos_r),
        _ => (-cos_r, sin_r),
    }
}

impl Matrix2D {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub fn translation(tx: f32, ty: f32) -> Self {
        Self {
            tx,
            ty,
            ..Self::IDENTITY
        }
    }

    pub fn scale(sx: f32, sy: f32) -> Self {
        Self {
            a: sx,
            d: sy,
            ..Self {
                b: 0.0,
                c: 0.0,
                tx: 0.0,
                ty: 0.0,
                ..Self::IDENTITY
            }
        }
    }

    /// Rotation by `radians` (counter-clockwise in a y-up sense;
    /// with the engine's y-down screen space this appears clockwise,
    /// matching SVG/convention in core).
    pub fn rotation(radians: f32) -> Self {
        let (sin, cos) = {
            let (s, c) = sin_cos_f64(f64::from(radians));
            (s as f32, c as f32)
        };
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Composition `self o other`: apply `other` first, then `self`.
    /// World = `parent.compose(local)`.
    pub fn compose(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            tx: self.a * other.tx + self.c * other.ty + self.tx,
            ty: self.b * other.tx + self.d * other.ty + self.ty,
        }
    }

    /// Map a point through the matrix.
    pub fn apply(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.tx,
            self.b * x + self.d * y + self.ty,
        )
    }

    /// Column-major 4x4 for bitras nodes:
    /// `[a,b,0,0, c,d,0,0, 0,0,1,0, tx,ty,0,1]`.
    pub fn to_matrix4(self) -> [f32; 16] {
        [
            self.a, self.b, 0.0, 0.0, //
            self.c, self.d, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            self.tx, self.ty, 0.0, 1.0,
        ]
    }
}

/// Decomposed local transform (the animatable form; matrices are
/// composed from it, never interpolated as six raw components).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Transform {
    pub position: Vec2,
    pub anchor: Vec2,
    pub scale: Vec2,
    /// Radians.
    pub rotation: f32,
    /// Shear amount in radians (Lottie `sk`, degrees there).
    /// Sanitized in [[to_matrix]]: NaN reads as 0 and magnitudes
    /// clamp to 89 degrees, so the tangent pole is unreachable.
    #[cfg_attr(feature = "serde", serde(default))]
    pub skew: f32,
    /// Shear axis in radians (Lottie `sa`); 0 = shear along x.
    #[cfg_attr(feature = "serde", serde(default))]
    pub skew_axis: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            position: Vec2::ZERO,
            anchor: Vec2::ZERO,
            scale: Vec2::ONE,
            rotation: 0.0,
            skew: 0.0,
            skew_axis: 0.0,
        }
    }
}

impl Transform {
    /// `T(position) * R(rotation) * Skew * S(scale) * T(-anchor)`.
    pub fn to_matrix(self) -> Matrix2D {
        Matrix2D::translation(self.position.x, self.position.y)
            .compose(Matrix2D::rotation(self.rotation))
            .compose(self.skew_matrix())
            .compose(Matrix2D::scale(self.scale.x, self.scale.y))
            .compose(Matrix2D::translation(-self.anchor.x, -self.anchor.y))
    }

    /// Lottie/AE shear: `R(-axis) * ShearX(-tan(skew)) * R(axis)`.
    /// Identity when skew is 0 (the common case costs one branch).
    fn skew_matrix(self) -> Matrix2D {
        let skew = if self.skew.is_nan() {
            0.0
        } else {
            self.skew.clamp(-1.553343, 1.553343) // 89 degrees
        };
        if skew == 0.0 {
            return Matrix2D::IDENTITY;
        }
        let (sin, cos) = sin_cos_f64(f64::from(skew));
        let tan = (sin / cos) as f32;
        let shear_x = Matrix2D {
            c: -tan,
            ..Matrix2D::IDENTITY
        };
        Matrix2D::rotation(-self.skew_axis)
            .compose(shear_x)
            .compose(Matrix2D::rotation(self.skew_axis))
    }

    pub(crate) fn is_finite(self) -> bool {
        self.position.is_finite()
            && self.anchor.is_finite()
            && self.scale.is_finite()
            && self.rotation.is_finite()
            && self.skew.is_finite()
            && self.skew_axis.is_finite()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix4_layout_transforms_points_like_matrix2d() {
        let m = Matrix2D {
            a: 2.0,
            b: 0.5,
            c: -1.0,
            d: 3.0,
            tx: 10.0,
            ty: -4.0,
        };
        let m4 = m.to_matrix4();
        for (x, y) in [(0.0, 0.0), (1.0, 2.0), (-3.0, 5.0)] {
            let (ex, ey) = m.apply(x, y);
            // Column-major application, as bitras nodes consume it.
            let gx = m4[0] * x + m4[4] * y + m4[8] * 0.0 + m4[12];
            let gy = m4[1] * x + m4[5] * y + m4[9] * 0.0 + m4[13];
            assert_eq!(gx, ex);
            assert_eq!(gy, ey);
        }
    }

    #[test]
    fn anchor_rotation_scale_compose_in_frozen_order() {
        // T(10,0) * R(90 deg) * S(2,1) * T(-5,0) applied to origin:
        // (0,0) ->T(-5,0) (-5,0) ->S (-10,0) ->R(90 deg) (0,-10) ->T (10,-10).
        let t = Transform {
            position: Vec2::new(10.0, 0.0),
            anchor: Vec2::new(5.0, 0.0),
            scale: Vec2::new(2.0, 1.0),
            rotation: core::f32::consts::FRAC_PI_2,
            ..Transform::default()
        };
        let (x, y) = t.to_matrix().apply(0.0, 0.0);
        assert!((x - 10.0).abs() < 1e-5, "x={x}");
        assert!((y + 10.0).abs() < 1e-5, "y={y}");
    }

    #[test]
    fn rotation_trig_matches_known_values() {
        // sin(0.3) = 0.2955202066..., cos(0.3) = 0.9553364891...
        let m = Matrix2D::rotation(0.3);
        assert!((m.b - 0.2955202).abs() < 1e-6, "sin={}", m.b);
        assert!((m.a - 0.9553365).abs() < 1e-6, "cos={}", m.a);
        // Full-turn identity and negative-angle quadrant handling.
        let neg = Matrix2D::rotation(-core::f32::consts::FRAC_PI_2);
        let (x, y) = neg.apply(1.0, 0.0);
        assert!(x.abs() < 1e-6 && (y + 1.0).abs() < 1e-6, "({x},{y})");
    }

    /// Huge finite angles must be reduced modulo 2pi before quadrant
    /// conversion; saturation used to blow up the Taylor polynomial.
    #[test]
    fn sin_cos_huge_finite_angles_stay_in_range() {
        for x in [1.0e9_f64, 1.0e12, 1.0e18, f64::MAX / 4.0, -1.0e9] {
            let (s, c) = sin_cos_f64(x);
            assert!(s.is_finite() && c.is_finite(), "x={x} -> ({s},{c})");
            assert!(s.abs() <= 1.0 + 1e-6, "sin {s} for {x}");
            assert!(c.abs() <= 1.0 + 1e-6, "cos {c} for {x}");
            assert!(
                (s * s + c * c - 1.0).abs() < 1e-6,
                "unit circle for {x}: {s}^2 + {c}^2"
            );
        }
        // f32::MAX through Transform::to_matrix with a large skew must stay finite.
        let t = Transform {
            skew: 1.0e30,
            skew_axis: f32::MAX,
            ..Transform::default()
        };
        let m = t.to_matrix();
        assert!(
            m.a.is_finite() && m.b.is_finite() && m.c.is_finite() && m.d.is_finite(),
            "huge skew matrix must be finite: {m:?}"
        );
    }

    #[test]
    fn color_lerp_is_premultiplied() {
        // Transparent red -> opaque blue at t=0.5: premultiplied
        // mixing gives pure blue at half alpha; a straight mix
        // would give purple (0.5, 0, 0.5, 0.5).
        let c = Color::rgba(1.0, 0.0, 0.0, 0.0).lerp(Color::rgba(0.0, 0.0, 1.0, 1.0), 0.5);
        assert_eq!(c, Color::rgba(0.0, 0.0, 1.0, 0.5));
    }
}
