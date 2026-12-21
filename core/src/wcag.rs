//! WCAG contrast utilities (G27).
//!
//! Pure functions (no I/O, no globals): relative luminance + contrast ratio
//! per WCAG 2.1 (threshold 0.04045, exponent 2.4), plus the AA/AAA pass
//! thresholds. Alpha is ignored -- callers must flatten translucent layers
//! (e.g. text over blurred glass) to an effective opaque color first.

use crate::color::Color;

/// WCAG AA threshold for normal text (4.5:1).
pub const AA_NORMAL: f32 = 4.5;
/// WCAG AA threshold for large text (3.0:1).
pub const AA_LARGE: f32 = 3.0;
/// WCAG AAA threshold for normal text (7.0:1).
pub const AAA_NORMAL: f32 = 7.0;

/// sRGB channel (0..1) -> linear light (WCAG 2.1 sec.1.4.3 note).
fn linearize(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Relative luminance of an opaque color (0.0 black ... 1.0 white).
pub fn luminance(c: Color) -> f32 {
    0.2126 * linearize(c.r) + 0.7152 * linearize(c.g) + 0.0722 * linearize(c.b)
}

/// WCAG contrast ratio of two opaque colors (1.0 identical ... 21.0 black/white).
/// Symmetric: argument order does not matter.
pub fn contrast_ratio(a: Color, b: Color) -> f32 {
    let (l1, l2) = (luminance(a), luminance(b));
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Flatten foreground-over-background alpha compositing ("over") to the
/// effective opaque color a contrast check must use.
pub fn flatten_over(fg: Color, bg: Color) -> Color {
    let a = fg.a.clamp(0.0, 1.0);
    Color::rgba(
        fg.r * a + bg.r * (1.0 - a),
        fg.g * a + bg.g * (1.0 - a),
        fg.b * a + bg.b * (1.0 - a),
        1.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_white_is_21() {
        let r = contrast_ratio(
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        );
        assert!((r - 21.0).abs() < 0.05, "black/white must be 21:1, got {r}");
    }

    #[test]
    fn identical_is_1_and_symmetric() {
        let c = Color::rgba(0.2, 0.4, 0.6, 1.0);
        assert_eq!(contrast_ratio(c, c), 1.0);
        let (a, b) = (
            Color::rgba(1.0, 1.0, 1.0, 1.0),
            Color::rgba(0.04, 0.04, 0.10, 1.0),
        );
        assert_eq!(contrast_ratio(a, b), contrast_ratio(b, a));
    }

    /// G27 acceptance: white text over dark blurred-glass shell passes AA.
    #[test]
    fn white_over_dark_glass_passes_aa() {
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        let shell = Color::rgba(0.04, 0.04, 0.10, 1.0);
        let r = contrast_ratio(white, shell);
        assert!(r >= AA_NORMAL, "white-on-shell must pass AA, got {r}");
    }

    #[test]
    fn flatten_over_matches_manual() {
        let fg = Color::rgba(1.0, 1.0, 1.0, 0.5);
        let bg = Color::rgba(0.0, 0.0, 0.0, 1.0);
        let out = flatten_over(fg, bg);
        assert!((out.r - 0.5).abs() < 1e-6 && out.a == 1.0);
        // Opaque foreground ignores the background entirely.
        let out2 = flatten_over(Color::rgba(0.2, 0.3, 0.4, 1.0), bg);
        assert!((out2.r - 0.2).abs() < 1e-6);
    }
}
