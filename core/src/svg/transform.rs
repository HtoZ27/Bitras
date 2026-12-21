//! SVG `transform` attribute parsing and 2D affine composition.
//!
//! The parser accepts the full transform list grammar icons actually use:
//! `matrix`, `translate`, `scale`, `rotate` (with optional centre) and
//! `skewX`/`skewY`, separated by whitespace and/or commas. A malformed or
//! unsupported function makes the whole attribute identity, matching SVG's
//! error-recovery rule that a bad transform must not hide the element.

use crate::geometry::{Path2D, PathCommand};

/// 2D affine transform in SVG's `matrix(a b c d e f)` order.
///
/// Maps `(x, y)` to `(a*x + c*y + e, b*x + d*y + f)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SvgTransform {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Default for SvgTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl SvgTransform {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub const fn translate(tx: f32, ty: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    pub fn rotate(degrees: f32, cx: f32, cy: f32) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let rot = Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: 0.0,
            f: 0.0,
        };
        Self::translate(cx, cy)
            .then(rot)
            .then(Self::translate(-cx, -cy))
    }

    pub fn skew_x(degrees: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: degrees.to_radians().tan(),
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    pub fn skew_y(degrees: f32) -> Self {
        Self {
            a: 1.0,
            b: degrees.to_radians().tan(),
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Compose `self` (parent) with `child`: the child is applied first, the
    /// parent second -- SVG's nested-coordinate-system rule.
    pub fn then(self, child: Self) -> Self {
        Self {
            a: self.a * child.a + self.c * child.b,
            b: self.b * child.a + self.d * child.b,
            c: self.a * child.c + self.c * child.d,
            d: self.b * child.c + self.d * child.d,
            e: self.a * child.e + self.c * child.f + self.e,
            f: self.b * child.e + self.d * child.f + self.f,
        }
    }

    pub fn apply(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// Uniform scale factor for stroke widths: `sqrt(|det|)`.
    pub fn scale_factor(self) -> f32 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }

    pub fn is_identity(self) -> bool {
        self == Self::IDENTITY
    }

    /// Apply this transform to every point of a path (control points
    /// included, so curves stay curves under affinities).
    pub fn apply_path(self, path: &Path2D) -> Path2D {
        if self.is_identity() {
            return path.clone();
        }
        let mut out = Path2D::new();
        for cmd in &path.commands {
            match *cmd {
                PathCommand::MoveTo(x, y) => {
                    let (px, py) = self.apply(x, y);
                    out.move_to(px, py);
                }
                PathCommand::LineTo(x, y) => {
                    let (px, py) = self.apply(x, y);
                    out.line_to(px, py);
                }
                PathCommand::QuadTo(cx, cy, x, y) => {
                    let (a, b) = self.apply(cx, cy);
                    let (px, py) = self.apply(x, y);
                    out.quad_to(a, b, px, py);
                }
                PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    let (a, b) = self.apply(c1x, c1y);
                    let (c, d) = self.apply(c2x, c2y);
                    let (px, py) = self.apply(x, y);
                    out.cubic_to(a, b, c, d, px, py);
                }
                PathCommand::ConicTo(cx, cy, x, y, w) => {
                    let (a, b) = self.apply(cx, cy);
                    let (px, py) = self.apply(x, y);
                    out.conic_to(a, b, px, py, w);
                }
                PathCommand::Close => {
                    out.close();
                }
            }
        }
        out
    }

    /// Parse an SVG `transform` list. Returns `None` for a missing/empty or
    /// malformed attribute (callers treat `None` as identity).
    pub fn parse(input: &str) -> Option<Self> {
        let mut out = Self::IDENTITY;
        let mut rest = input.trim();
        let mut seen = false;
        while !rest.is_empty() {
            let open = rest.find('(')?;
            let name = rest[..open].trim();
            let close = rest[open + 1..].find(')')? + open + 1;
            let args = parse_numbers(&rest[open + 1..close]);
            rest = rest[close + 1..].trim_start_matches(|c: char| c == ',' || c.is_whitespace());
            let m = match name {
                "matrix" if args.len() == 6 => Self {
                    a: args[0],
                    b: args[1],
                    c: args[2],
                    d: args[3],
                    e: args[4],
                    f: args[5],
                },
                "translate" if args.len() == 1 => Self::translate(args[0], 0.0),
                "translate" if args.len() == 2 => Self::translate(args[0], args[1]),
                "scale" if args.len() == 1 => Self::scale(args[0], args[0]),
                "scale" if args.len() == 2 => Self::scale(args[0], args[1]),
                "rotate" if args.len() == 1 => Self::rotate(args[0], 0.0, 0.0),
                "rotate" if args.len() == 3 => Self::rotate(args[0], args[1], args[2]),
                "skewX" if args.len() == 1 => Self::skew_x(args[0]),
                "skewY" if args.len() == 1 => Self::skew_y(args[0]),
                _ => return None,
            };
            out = out.then(m);
            seen = true;
        }
        seen.then_some(out)
    }
}

/// Scan SVG number list syntax: signs, decimals and exponents, with commas
/// and whitespace as separators. Consecutive numbers may be glued
/// (`translate(10-20)`), which the sign branch handles.
fn parse_numbers(input: &str) -> Vec<f32> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b',' || b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if b == b'+' || b == b'-' {
            i += 1;
        }
        let mut digits = false;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            digits = true;
        }
        if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
                digits = true;
            }
        }
        if !digits {
            return Vec::new();
        }
        if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
            let exp_start = i;
            i += 1;
            if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                i += 1;
            }
            let mut exp_digits = false;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
                exp_digits = true;
            }
            if !exp_digits {
                i = exp_start;
            }
        }
        match input[start..i].parse::<f32>() {
            Ok(v) if v.is_finite() => out.push(v),
            _ => return Vec::new(),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_translate_scale_order() {
        // SVG applies list items left-to-right: scale, then translate.
        let t = SvgTransform::parse("translate(10,20) scale(2)").unwrap();
        assert_eq!(t.apply(1.0, 1.0), (12.0, 22.0));
    }

    #[test]
    fn test_parse_rotate_about_point() {
        let t = SvgTransform::parse("rotate(90 50 50)").unwrap();
        let (x, y) = t.apply(10.0, 10.0);
        assert!(
            (x - 90.0).abs() < 1e-4 && (y - 10.0).abs() < 1e-4,
            "({x},{y})"
        );
    }

    #[test]
    fn test_parse_glued_negative_numbers() {
        let t = SvgTransform::parse("translate(10-20)").unwrap();
        assert_eq!(t.apply(0.0, 0.0), (10.0, -20.0));
    }

    #[test]
    fn test_parse_rejects_malformed() {
        assert!(SvgTransform::parse("translate(").is_none());
        assert!(SvgTransform::parse("bogus(1)").is_none());
        assert!(SvgTransform::parse("").is_none());
    }

    #[test]
    fn test_then_composes_parent_times_child() {
        let parent = SvgTransform::translate(10.0, 0.0);
        let child = SvgTransform::scale(2.0, 2.0);
        // Child applies first: 1 -> 2 -> 12.
        assert_eq!(parent.then(child).apply(1.0, 0.0), (12.0, 0.0));
    }
}
