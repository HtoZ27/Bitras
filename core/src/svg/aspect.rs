//! SVG `preserveAspectRatio` parsing and destination mapping (D18).
//!
//! The default is `xMidYMid meet`: a uniform scale that fits the whole
//! viewport, centered on both axes. `none` stretches each axis
//! independently; `slice` uses the larger uniform scale and crops the
//! overflow. `meet`/`slice` honour the nine alignment values.

use crate::geometry::Rect;

/// Horizontal alignment (`xMin`, `xMid`, `xMax`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SvgAlignX {
    /// Align the viewport to the left edge.
    Min,
    /// Centre horizontally (default).
    #[default]
    Mid,
    /// Align the viewport to the right edge.
    Max,
}

/// Vertical alignment (`YMin`, `YMid`, `YMax`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SvgAlignY {
    /// Align the viewport to the top edge.
    Min,
    /// Centre vertically (default).
    #[default]
    Mid,
    /// Align the viewport to the bottom edge.
    Max,
}

/// A parsed `x<...>Y<...>` alignment pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SvgAlign {
    /// Horizontal component.
    pub x: SvgAlignX,
    /// Vertical component.
    pub y: SvgAlignY,
}

/// Parsed `preserveAspectRatio` value for the root `<svg>` element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreserveAspectRatio {
    /// Stretch each axis independently (`preserveAspectRatio="none"`).
    None,
    /// Fit the whole viewport and leave letterbox space (default).
    Meet(SvgAlign),
    /// Cover the destination and crop the overflow.
    Slice(SvgAlign),
}

impl Default for PreserveAspectRatio {
    fn default() -> Self {
        Self::Meet(SvgAlign::default())
    }
}

impl PreserveAspectRatio {
    /// Parse a `preserveAspectRatio` value.
    ///
    /// Invalid values fall back to the SVG initial value
    /// (`xMidYMid meet`); an unknown alignment keeps the meet/slice token so
    /// a malformed alignment still letterboxes rather than stretches.
    pub fn parse(value: &str) -> Self {
        let mut tokens = value.split_whitespace();
        let Some(first) = tokens.next() else {
            return Self::default();
        };
        if first.eq_ignore_ascii_case("none") {
            return Self::None;
        }
        let align = parse_align(first).unwrap_or_default();
        let slice = tokens
            .next()
            .is_some_and(|t| t.eq_ignore_ascii_case("slice"));
        if slice {
            Self::Slice(align)
        } else {
            Self::Meet(align)
        }
    }

    /// Map a `viewBox`-sized viewport into `rect`.
    ///
    /// Returns `None` for degenerate or non-finite input. The caller maps a
    /// user-space point as `(point - viewport_origin) * scale + offset`.
    pub(crate) fn fit(self, rect: &Rect, vb_w: f32, vb_h: f32) -> Option<SvgFit> {
        if !vb_w.is_finite() || !vb_h.is_finite() || vb_w <= 0.0 || vb_h <= 0.0 {
            return None;
        }
        let sx = rect.width / vb_w;
        let sy = rect.height / vb_h;
        if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
            return None;
        }

        let (scale_x, scale_y, align) = match self {
            Self::None => {
                return SvgFit::new(rect.x, rect.y, sx, sy);
            }
            Self::Meet(align) => {
                let s = sx.min(sy);
                (s, s, align)
            }
            Self::Slice(align) => {
                let s = sx.max(sy);
                (s, s, align)
            }
        };

        let free_x = rect.width - vb_w * scale_x;
        let free_y = rect.height - vb_h * scale_y;
        let fx = match align.x {
            SvgAlignX::Min => 0.0,
            SvgAlignX::Mid => 0.5,
            SvgAlignX::Max => 1.0,
        };
        let fy = match align.y {
            SvgAlignY::Min => 0.0,
            SvgAlignY::Mid => 0.5,
            SvgAlignY::Max => 1.0,
        };
        SvgFit::new(rect.x + free_x * fx, rect.y + free_y * fy, scale_x, scale_y)
    }
}

fn parse_align(value: &str) -> Option<SvgAlign> {
    let lowered = value.to_ascii_lowercase();
    let (x_part, y_part) = lowered.split_once('y')?;
    let x = match x_part.strip_prefix('x')? {
        "min" => SvgAlignX::Min,
        "mid" => SvgAlignX::Mid,
        "max" => SvgAlignX::Max,
        _ => return None,
    };
    let y = match y_part {
        "min" => SvgAlignY::Min,
        "mid" => SvgAlignY::Mid,
        "max" => SvgAlignY::Max,
        _ => return None,
    };
    Some(SvgAlign { x, y })
}

/// Affine viewport mapping: `(point - viewport_origin) * scale + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SvgFit {
    /// Destination offset of the viewport origin on the x axis.
    pub offset_x: f32,
    /// Destination offset of the viewport origin on the y axis.
    pub offset_y: f32,
    /// Horizontal scale (user units to pixels).
    pub scale_x: f32,
    /// Vertical scale (user units to pixels).
    pub scale_y: f32,
}

impl SvgFit {
    fn new(offset_x: f32, offset_y: f32, scale_x: f32, scale_y: f32) -> Option<Self> {
        let fit = Self {
            offset_x,
            offset_y,
            scale_x,
            scale_y,
        };
        (fit.offset_x.is_finite()
            && fit.offset_y.is_finite()
            && fit.scale_x.is_finite()
            && fit.scale_y.is_finite())
        .then_some(fit)
    }

    /// Average scale used for stroke widths and font sizes, which SVG
    /// renders as if the transform were uniform.
    pub fn stroke_scale(&self) -> f32 {
        (self.scale_x + self.scale_y) * 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_mid_meet() {
        assert_eq!(
            PreserveAspectRatio::default(),
            PreserveAspectRatio::Meet(SvgAlign {
                x: SvgAlignX::Mid,
                y: SvgAlignY::Mid
            })
        );
    }

    #[test]
    fn parses_none_and_alignment() {
        assert_eq!(
            PreserveAspectRatio::parse("none"),
            PreserveAspectRatio::None
        );
        assert_eq!(
            PreserveAspectRatio::parse("xMinYMax meet"),
            PreserveAspectRatio::Meet(SvgAlign {
                x: SvgAlignX::Min,
                y: SvgAlignY::Max
            })
        );
        assert_eq!(
            PreserveAspectRatio::parse("xMaxYMin slice"),
            PreserveAspectRatio::Slice(SvgAlign {
                x: SvgAlignX::Max,
                y: SvgAlignY::Min
            })
        );
        // Unknown alignment falls back to centred, keeping meet/slice.
        assert_eq!(
            PreserveAspectRatio::parse("bogus slice"),
            PreserveAspectRatio::Slice(SvgAlign::default())
        );
    }

    #[test]
    fn none_stretches_each_axis() {
        let fit = PreserveAspectRatio::None
            .fit(&Rect::new(10.0, 20.0, 200.0, 100.0), 100.0, 100.0)
            .unwrap();
        assert_eq!(fit.scale_x, 2.0);
        assert_eq!(fit.scale_y, 1.0);
        assert_eq!((fit.offset_x, fit.offset_y), (10.0, 20.0));
    }

    #[test]
    fn meet_letterboxes_and_alignment_moves_the_content() {
        let rect = Rect::new(0.0, 0.0, 200.0, 100.0);
        let mid = PreserveAspectRatio::default()
            .fit(&rect, 100.0, 100.0)
            .unwrap();
        assert_eq!(mid.scale_x, 1.0);
        assert_eq!((mid.offset_x, mid.offset_y), (50.0, 0.0));

        let left = PreserveAspectRatio::parse("xMinYMin meet")
            .fit(&rect, 100.0, 100.0)
            .unwrap();
        assert_eq!((left.offset_x, left.offset_y), (0.0, 0.0));

        let right = PreserveAspectRatio::parse("xMaxYMax meet")
            .fit(&rect, 100.0, 100.0)
            .unwrap();
        assert_eq!((right.offset_x, right.offset_y), (100.0, 0.0));
    }

    #[test]
    fn slice_covers_and_crops() {
        let fit = PreserveAspectRatio::parse("xMidYMid slice")
            .fit(&Rect::new(0.0, 0.0, 200.0, 100.0), 100.0, 100.0)
            .unwrap();
        assert_eq!(fit.scale_x, 2.0);
        assert_eq!(fit.scale_y, 2.0);
        assert_eq!((fit.offset_x, fit.offset_y), (0.0, -50.0));
    }

    #[test]
    fn degenerate_input_is_rejected() {
        let p = PreserveAspectRatio::default();
        assert!(p
            .fit(&Rect::new(0.0, 0.0, 0.0, 100.0), 100.0, 100.0)
            .is_none());
        assert!(p
            .fit(&Rect::new(0.0, 0.0, f32::NAN, 100.0), 100.0, 100.0)
            .is_none());
        assert!(p
            .fit(&Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, 100.0)
            .is_none());
    }
}
