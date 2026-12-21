//! Perceptual color-space conversions for gradient interpolation
//! (F-062, audit #25; CSS Color 4).
//!
//! All conversions work on straight (non-premultiplied) sRGB
//! colors; premultiplication happens in the caller, in the target
//! space (CSS rule: premultiply in the interpolation space).
//! Hue handling in polar spaces uses the CSS shortest-arc rule
//! with missing-hue (powerless component) carry per spec.
#![allow(clippy::excessive_precision)] // published conversion matrices

use crate::color::Color;

/// Convert straight sRGB to OKLab (Bjorn Ottosson matrices).
pub fn srgb_to_oklab(c: Color) -> [f32; 3] {
    let r = srgb_to_linear(c.r);
    let g = srgb_to_linear(c.g);
    let b = srgb_to_linear(c.b);
    let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
    let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
    let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;
    let l = l.cbrt();
    let m = m.cbrt();
    let s = s.cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

/// Convert OKLab back to straight sRGB (channels may leave [0,1];
/// callers clamp at paint conversion).
pub fn oklab_to_srgb(lab: [f32; 3]) -> Color {
    let (l, a, b) = (lab[0], lab[1], lab[2]);
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let r = 4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3;
    let g = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3;
    let bcol = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3;
    Color::rgba(
        linear_to_srgb(r),
        linear_to_srgb(g),
        linear_to_srgb(bcol),
        1.0,
    )
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Convert straight sRGB to CIE Lab (D65).
pub fn srgb_to_lab(c: Color) -> [f32; 3] {
    let (x, y, z) = srgb_to_xyz(c);
    let fx = lab_f(x / 0.95047);
    let fy = lab_f(y / 1.0);
    let fz = lab_f(z / 1.08883);
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// Convert CIE Lab (D65) back to straight sRGB (alpha set by caller).
pub fn lab_to_srgb(lab: [f32; 3]) -> Color {
    let fy = (lab[0] + 16.0) / 116.0;
    let fx = fy + lab[1] / 500.0;
    let fz = fy - lab[2] / 200.0;
    let x = 0.95047 * lab_f_inv(fx);
    let y = 1.0 * lab_f_inv(fy);
    let z = 1.08883 * lab_f_inv(fz);
    xyz_to_srgb(x, y, z)
}

fn lab_f(t: f32) -> f32 {
    if t > 0.008856 {
        t.cbrt()
    } else {
        7.787 * t + 16.0 / 116.0
    }
}

fn lab_f_inv(t: f32) -> f32 {
    if t * t * t > 0.008856 {
        t * t * t
    } else {
        (t - 16.0 / 116.0) / 7.787
    }
}

fn srgb_to_xyz(c: Color) -> (f32, f32, f32) {
    let r = srgb_to_linear(c.r);
    let g = srgb_to_linear(c.g);
    let b = srgb_to_linear(c.b);
    (
        r * 0.4123907993 + g * 0.3575843395 + b * 0.1804807884,
        r * 0.2126390059 + g * 0.7151686788 + b * 0.0721923152,
        r * 0.0193308187 + g * 0.1191947798 + b * 0.9505321522,
    )
}

fn xyz_to_srgb(x: f32, y: f32, z: f32) -> Color {
    let r = 3.2409699419 * x - 1.5373831776 * y - 0.4986107603 * z;
    let g = -0.9692436363 * x + 1.8759675015 * y + 0.0415175237 * z;
    let bcol = 0.0556300797 * x - 0.2039769589 * y + 1.0569715142 * z;
    Color::rgba(
        linear_to_srgb(r),
        linear_to_srgb(g),
        linear_to_srgb(bcol),
        1.0,
    )
}

/// Convert straight sRGB to CIE LCH (polar Lab). Hue in degrees
/// [0, 360); `None` hue (powerless) when chroma is ~0.
pub fn srgb_to_lch(c: Color) -> [f32; 3] {
    let lab = srgb_to_lab(c);
    let chroma = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
    let hue = if chroma < 1e-4 {
        f32::NAN
    } else {
        lab[2].atan2(lab[1]).to_degrees().rem_euclid(360.0)
    };
    [lab[0], chroma, hue]
}

/// Convert CIE LCH back (hue degrees; NaN hue = 0).
pub fn lch_to_srgb(lch: [f32; 3]) -> Color {
    let hue = if lch[2].is_finite() {
        lch[2].to_radians()
    } else {
        0.0
    };
    lab_to_srgb([lch[0], lch[1] * hue.cos(), lch[1] * hue.sin()])
}

/// Clamp a unit-domain channel: NaN -> 0, +/-Inf saturate, else [0, 1].
fn sanitize_unit(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}

/// Straight sRGB -> HSL ([h deg, s, l]; hue NaN when powerless).
pub fn srgb_to_hsl(c: Color) -> [f32; 3] {
    // B1#6: out-of-range/NaN channels must not divide by zero below
    // (max+min == 0 or 2 makes saturation Inf/negative).
    let (r, g, b) = (sanitize_unit(c.r), sanitize_unit(c.g), sanitize_unit(c.b));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-12 {
        return [f32::NAN, 0.0, l];
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h * 60.0, s, l]
}

/// HSL -> straight sRGB.
pub fn hsl_to_srgb(hsl: [f32; 3]) -> Color {
    let h = if hsl[0].is_finite() {
        hsl[0].rem_euclid(360.0) / 360.0
    } else {
        0.0
    };
    // F2: hsl[1] (saturation) needs its own finite guard -- clamp(NaN)
    // is NaN and would poison the whole color.
    let (s, l) = (sanitize_unit(hsl[1]), sanitize_unit(hsl[2]));
    if s <= 0.0 {
        return Color::rgba(l, l, l, 1.0);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * t;
        }
        if t < 0.5 {
            return q;
        }
        if t < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        }
        p
    };
    Color::rgba(
        hue2rgb(h + 1.0 / 3.0),
        hue2rgb(h),
        hue2rgb(h - 1.0 / 3.0),
        1.0,
    )
}

/// Straight sRGB -> HWB ([h deg, w, b]; hue NaN when powerless).
pub fn srgb_to_hwb(c: Color) -> [f32; 3] {
    let hsl = srgb_to_hsl(c);
    let min = c.r.min(c.g).min(c.b);
    let max = c.r.max(c.g).max(c.b);
    [hsl[0], min, 1.0 - max]
}

/// HWB -> straight sRGB.
pub fn hwb_to_srgb(hwb: [f32; 3]) -> Color {
    // B1#7: whiteness/blackness are unit-domain; unclamped Inf/NaN
    // produced Inf/Inf = NaN in the gray branch.
    let (w, b) = (sanitize_unit(hwb[1]), sanitize_unit(hwb[2]));
    if w + b >= 1.0 {
        let gray = w / (w + b).max(f32::MIN_POSITIVE);
        return Color::rgba(gray, gray, gray, 1.0);
    }
    let base = hsl_to_srgb([hwb[0], 1.0, 0.5]);
    Color::rgba(
        base.r * (1.0 - w - b) + w,
        base.g * (1.0 - w - b) + w,
        base.b * (1.0 - w - b) + w,
        1.0,
    )
}

/// Shortest-arc hue interpolation coordinate: shift `h2` by
/// multiples of 360 so it lands nearest `h1` after carry handling
/// (CSS missing-hue rules applied by the caller).
pub fn hue_adjust(h1: f32, h2: f32) -> f32 {
    // B1#8: one +/-360 step is not enough when |h2 - h1| > 540.
    if !h1.is_finite() || !h2.is_finite() {
        return h2;
    }
    // Nearest representative of h2 (mod 360) to h1.
    h2 + ((h1 - h2) / 360.0).round() * 360.0
}

/// Interpolate two straight colors in `space` at `t` (premultiplied
/// in the target space per CSS Color 4). Alpha interpolates
/// linearly; each channel is premultiplied by its own alpha before
/// mixing and unpremultiplied after.
pub fn mix_in_space(c0: Color, c1: Color, t: f32, space: crate::color::InterpSpace) -> Color {
    use crate::color::InterpSpace;
    // B1#9: a non-finite t or out-of-range alpha must not leak NaN
    // into every space; alphas clamp to the unit domain.
    let t = if t.is_finite() { t } else { 0.0 };
    let a0 = sanitize_unit(c0.a);
    let a1 = sanitize_unit(c1.a);
    let (c0, c1) = (
        Color::rgba(c0.r, c0.g, c0.b, a0),
        Color::rgba(c1.r, c1.g, c1.b, a1),
    );
    match space {
        InterpSpace::Srgb => {
            let a = c0.a + (c1.a - c0.a) * t;
            let mix_pm = |x0: f32, x1: f32| {
                let pm = x0 * c0.a + (x1 * c1.a - x0 * c0.a) * t;
                if a > 1e-12 {
                    pm / a
                } else {
                    0.0
                }
            };
            // B1#9: match the other spaces -- at/below the epsilon the
            // result is fully transparent black, alpha included.
            if a <= 1e-12 {
                return Color::rgba(0.0, 0.0, 0.0, 0.0);
            }
            Color::rgba(
                mix_pm(c0.r, c1.r),
                mix_pm(c0.g, c1.g),
                mix_pm(c0.b, c1.b),
                a,
            )
        }
        InterpSpace::Oklab => {
            let (mut p0, mut p1) = (srgb_to_oklab(c0), srgb_to_oklab(c1));
            for v in p0.iter_mut() {
                *v *= c0.a;
            }
            for v in p1.iter_mut() {
                *v *= c1.a;
            }
            let a = c0.a + (c1.a - c0.a) * t;
            let mixed = [
                p0[0] + (p1[0] - p0[0]) * t,
                p0[1] + (p1[1] - p0[1]) * t,
                p0[2] + (p1[2] - p0[2]) * t,
            ];
            if a > 1e-12 {
                let mut rgb = oklab_to_srgb([mixed[0] / a, mixed[1] / a, mixed[2] / a]);
                rgb.a = a;
                rgb
            } else {
                Color::rgba(0.0, 0.0, 0.0, 0.0)
            }
        }
        InterpSpace::Lab => {
            let (mut p0, mut p1) = (srgb_to_lab(c0), srgb_to_lab(c1));
            for v in p0.iter_mut() {
                *v *= c0.a;
            }
            for v in p1.iter_mut() {
                *v *= c1.a;
            }
            let a = c0.a + (c1.a - c0.a) * t;
            let mixed = [
                p0[0] + (p1[0] - p0[0]) * t,
                p0[1] + (p1[1] - p0[1]) * t,
                p0[2] + (p1[2] - p0[2]) * t,
            ];
            if a > 1e-12 {
                let mut rgb = lab_to_srgb([mixed[0] / a, mixed[1] / a, mixed[2] / a]);
                rgb.a = a;
                rgb
            } else {
                Color::rgba(0.0, 0.0, 0.0, 0.0)
            }
        }
        InterpSpace::Lch => mix_polar(srgb_to_lch(c0), srgb_to_lch(c1), c0.a, c1.a, t, lch_to_srgb),
        // B8#1: srgb_to_hsl/hwb return [hue, x, y] but mix_polar works
        // in [x, y, hue] order -- reorder here and reassemble in the
        // converter closure so hue/lightness are not swapped.
        InterpSpace::Hsl => {
            let (p0, p1) = (srgb_to_hsl(c0), srgb_to_hsl(c1));
            mix_polar(
                [p0[1], p0[2], p0[0]],
                [p1[1], p1[2], p1[0]],
                c0.a,
                c1.a,
                t,
                |m| hsl_to_srgb([m[2], m[0], m[1]]),
            )
        }
        InterpSpace::Hwb => {
            let (p0, p1) = (srgb_to_hwb(c0), srgb_to_hwb(c1));
            mix_polar(
                [p0[1], p0[2], p0[0]],
                [p1[1], p1[2], p1[0]],
                c0.a,
                c1.a,
                t,
                |m| hwb_to_srgb([m[2], m[0], m[1]]),
            )
        }
    }
}

fn mix_polar(
    p0: [f32; 3],
    p1: [f32; 3],
    a0: f32,
    a1: f32,
    t: f32,
    to_srgb: fn([f32; 3]) -> Color,
) -> Color {
    // CSS missing-hue: a powerless (NaN) hue takes the other
    // endpoint's hue (both NaN -> 0).
    let mut h0 = p0[2];
    let mut h1 = p1[2];
    if h0.is_nan() && h1.is_nan() {
        h0 = 0.0;
        h1 = 0.0;
    } else if h0.is_nan() {
        h0 = h1;
    } else if h1.is_nan() {
        h1 = h0;
    }
    h1 = hue_adjust(h0, h1);
    let a = a0 + (a1 - a0) * t;
    if a <= 1e-12 {
        return Color::rgba(0.0, 0.0, 0.0, 0.0);
    }
    // Premultiply chroma/sat components; hue is an angle (not
    // premultiplied), L/W/B premultiplied by alpha.
    let l0 = p0[0] * a0;
    let l1 = p1[0] * a1;
    let c0 = p0[1] * a0;
    let c1 = p1[1] * a1;
    let mixed = [
        (l0 + (l1 - l0) * t) / a,
        (c0 + (c1 - c0) * t) / a,
        h0 + (h1 - h0) * t,
    ];
    let mut rgb = to_srgb(mixed);
    rgb.a = a;
    rgb
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red() -> Color {
        Color::rgba(1.0, 0.0, 0.0, 1.0)
    }
    fn blue() -> Color {
        Color::rgba(0.0, 0.0, 1.0, 1.0)
    }

    #[test]
    fn oklab_roundtrip_and_midpoint() {
        let mid = mix_in_space(red(), blue(), 0.5, crate::color::InterpSpace::Oklab);
        // Oklab red->blue midpoint is a muted purple-gray, notably
        // different from the sRGB straight midpoint (0.5,0,0.5).
        assert!(
            (mid.r - 0.5).abs() > 0.05 || (mid.b - 0.5).abs() > 0.05,
            "oklab midpoint must differ from srgb midpoint: {mid:?}"
        );
        let back = oklab_to_srgb(srgb_to_oklab(red()));
        assert!((back.r - 1.0).abs() < 1e-4 && back.g.abs() < 1e-4 && back.b.abs() < 1e-4);
    }

    #[test]
    fn lab_hsl_hwb_roundtrips() {
        for c in [red(), blue(), Color::rgba(0.25, 0.5, 0.75, 1.0)] {
            let l = lab_to_srgb(srgb_to_lab(c));
            assert!(
                (l.r - c.r).abs() < 2e-3 && (l.g - c.g).abs() < 2e-3 && (l.b - c.b).abs() < 2e-3,
                "lab rt {c:?} -> {l:?}"
            );
            let h = hsl_to_srgb(srgb_to_hsl(c));
            assert!(
                (h.r - c.r).abs() < 2e-3 && (h.g - c.g).abs() < 2e-3 && (h.b - c.b).abs() < 2e-3,
                "hsl rt {c:?} -> {h:?}"
            );
            let w = hwb_to_srgb(srgb_to_hwb(c));
            assert!(
                (w.r - c.r).abs() < 2e-3 && (w.g - c.g).abs() < 2e-3 && (w.b - c.b).abs() < 2e-3,
                "hwb rt {c:?} -> {w:?}"
            );
            let ch = lch_to_srgb(srgb_to_lch(c));
            assert!(
                (ch.r - c.r).abs() < 2e-3 && (ch.g - c.g).abs() < 2e-3 && (ch.b - c.b).abs() < 2e-3,
                "lch rt {c:?} -> {ch:?}"
            );
        }
    }

    #[test]
    fn non_finite_and_out_of_range_guards() {
        // F2/B1#6/#7: NaN/Inf saturation, whiteness, and out-of-range
        // channels must stay finite.
        let c = hsl_to_srgb([120.0, f32::NAN, 0.5]);
        assert!(
            c.r.is_finite() && c.g.is_finite() && c.b.is_finite(),
            "{c:?}"
        );
        let c = hsl_to_srgb([f32::NAN, 0.5, f32::INFINITY]);
        assert!(
            c.r.is_finite() && c.g.is_finite() && c.b.is_finite(),
            "{c:?}"
        );
        let c = hwb_to_srgb([0.0, f32::INFINITY, f32::INFINITY]);
        assert!(
            c.r.is_finite() && c.g.is_finite() && c.b.is_finite(),
            "{c:?}"
        );
        let hsl = srgb_to_hsl(Color::rgba(2.0, -1.0, 3.0, 1.0));
        assert!(hsl.iter().all(|v| v.is_finite() || v.is_nan()), "{hsl:?}");
        assert!(
            hsl[1].is_finite() && (0.0..=1.0).contains(&hsl[1]),
            "{hsl:?}"
        );
        assert!((0.0..=1.0).contains(&hsl[2]), "{hsl:?}");
        // B1#8: hue_adjust wraps by more than one turn.
        let adj = hue_adjust(10.0, 10.0 + 720.0 + 90.0);
        assert!((adj - 100.0).abs() < 1e-4, "adj={adj}");
        assert!((adj - 10.0).abs() <= 180.0, "adj={adj}");
        // B1#9: fully transparent mix is transparent black in Srgb too.
        let m = mix_in_space(
            Color::rgba(1.0, 0.0, 0.0, 0.0),
            Color::rgba(0.0, 0.0, 1.0, 0.0),
            0.5,
            crate::color::InterpSpace::Srgb,
        );
        assert_eq!(m, Color::rgba(0.0, 0.0, 0.0, 0.0));
        // NaN t degrades to the first color, never NaN.
        let m = mix_in_space(red(), blue(), f32::NAN, crate::color::InterpSpace::Oklab);
        assert!(
            m.r.is_finite() && m.g.is_finite() && m.b.is_finite() && m.a.is_finite(),
            "{m:?}"
        );
    }

    #[test]
    fn hsl_mix_uses_hue_axis_not_lightness() {
        // B8#1: blue (hue 240) -> red (hue 0/360) shortest arc passes
        // hue 300 (magenta) at full saturation, lightness 0.5.
        let mid = mix_in_space(blue(), red(), 0.5, crate::color::InterpSpace::Hsl);
        assert!(
            mid.r > 0.9 && mid.b > 0.9 && mid.g < 0.1,
            "hsl midpoint: {mid:?}"
        );
        // HWB: white (w=1) -> red: midpoint is half-whitened red.
        let mid = mix_in_space(
            Color::rgba(1.0, 1.0, 1.0, 1.0),
            red(),
            0.5,
            crate::color::InterpSpace::Hwb,
        );
        assert!(
            mid.r > 0.9 && mid.g > 0.3 && mid.g < 0.7,
            "hwb midpoint: {mid:?}"
        );
    }

    #[test]
    fn polar_missing_hue_carries() {
        // Gray (powerless hue in HSL) to red: midpoint stays red-ish
        // (hue carried), never swinging through an arbitrary hue.
        let gray = Color::rgba(0.5, 0.5, 0.5, 1.0);
        let mid = mix_in_space(gray, red(), 0.5, crate::color::InterpSpace::Hsl);
        assert!(mid.r > 0.4 && mid.g < 0.4, "carried hue midpoint: {mid:?}");
    }
}
