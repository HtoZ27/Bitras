/// An RGBA color with components in [0.0, 1.0].
///
/// Stored sRGB values, mixed premultiplied (engine semantics,
/// F-059); conversion to linear is an importer's job, never the
/// evaluator's.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Color {
    /// Red component.
    pub r: f32,
    /// Green component.
    pub g: f32,
    /// Blue component.
    pub b: f32,
    /// Alpha (opacity) component.
    pub a: f32,
}

impl Color {
    /// Create a color from RGBA floats.
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Convert to 8-bit RGBA tuple with clamped values.
    pub fn to_rgba8(&self) -> (u8, u8, u8, u8) {
        // Round-half-up, matching tiny-skia's float->u8 conversion exactly
        // (`(x * 255.0 + 0.5) as u8`). Truncation darkened every solid color
        // by up to 1 LSB vs the iced reference (A2 evidence: bg 46 vs 47).
        (
            (self.r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (self.g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (self.b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (self.a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        )
    }

    /// Ordered-dithered quantization (F-068): like
    /// [`Self::to_rgba8`] but thresholds the rounding step with
    /// the Bayer matrix at pixel `(x, y)`, breaking gradient
    /// banding. Alpha is quantized plainly (dithering alpha
    /// would shimmer coverage edges).
    pub fn to_rgba8_dithered(&self, x: u32, y: u32) -> (u8, u8, u8, u8) {
        let q = crate::dither::quantize_channel;
        (
            q(self.r, x, y),
            q(self.g, x, y),
            q(self.b, x, y),
            (self.a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        )
    }

    /// Premultiplied-alpha interpolation (engine semantics).
    /// Unclamped: easing overshoot is the caller's decision.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        self.lerp_f64(other, f64::from(t))
    }

    /// Premultiplied-alpha interpolation in f64 (the animation
    /// evaluator's track math; kept bit-identical to the former
    /// `animation::math::Color::lerp_f64`).
    pub fn lerp_f64(self, other: Self, t: f64) -> Self {
        let a = f64::from(self.a) + (f64::from(other.a) - f64::from(self.a)) * t;
        let mix = |u: f32, v: f32| {
            let pu = f64::from(u) * f64::from(self.a);
            let pv = f64::from(v) * f64::from(other.a);
            pu + (pv - pu) * t
        };
        if a > 0.0 {
            Self {
                r: (mix(self.r, other.r) / a) as f32,
                g: (mix(self.g, other.g) / a) as f32,
                b: (mix(self.b, other.b) / a) as f32,
                a: a as f32,
            }
        } else {
            Self {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: a as f32,
            }
        }
    }

    /// Whether every component is finite (animation validation).
    pub fn is_finite(self) -> bool {
        self.r.is_finite() && self.g.is_finite() && self.b.is_finite() && self.a.is_finite()
    }

    /// Whether every component lies in `[0, 1]` (animation validation).
    pub fn in_unit_domain(self) -> bool {
        (0.0..=1.0).contains(&self.r)
            && (0.0..=1.0).contains(&self.g)
            && (0.0..=1.0).contains(&self.b)
            && (0.0..=1.0).contains(&self.a)
    }

    /// Clamp every component into `[0, 1]`.
    pub fn clamped(self) -> Self {
        Self {
            r: self.r.clamp(0.0, 1.0),
            g: self.g.clamp(0.0, 1.0),
            b: self.b.clamp(0.0, 1.0),
            a: self.a.clamp(0.0, 1.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Color;

    #[test]
    fn premultiplied_lerp_keeps_hue_when_fading() {
        // Opaque red -> transparent blue: premultiplied mixing stays
        // red while fading (straight mixing would purple).
        let m = Color::rgba(1.0, 0.0, 0.0, 1.0).lerp(Color::rgba(0.0, 0.0, 1.0, 0.0), 0.5);
        assert!((m.r - 1.0).abs() < 1e-6 && m.b.abs() < 1e-6 && (m.a - 0.5).abs() < 1e-6);
    }

    #[test]
    fn to_rgba8_rounds_half_up() {
        assert_eq!(
            Color::rgba(0.5, 0.0, 1.0, 1.0).to_rgba8(),
            (128, 0, 255, 255)
        );
    }
}
