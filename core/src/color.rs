// F-210 (eval D-45): `Color` lives in the leaf crate `bitras-types`
// (shared with bitras-animation); re-exported here so every
// existing `bitras_core::color::Color` path is unchanged.
pub use bitras_types::Color;

/// How a gradient extends beyond its `[0, 1]` parameter range (SVG
/// `spreadMethod`, peniko `Extend`, tiny-skia `SpreadMode`).
///
/// `Pad` clamps to the edge stops (the historical default). `Repeat`
/// tiles the ramp with period 1 (parameter `1.25` samples `0.25`).
/// `Reflect` mirrors it every period (parameter `1.25` samples `0.75`,
/// `2.25` samples `0.25`). Sweep gradients have no spread: their angle
/// domain is inherently periodic, so [`Gradient::spread`] reports `Pad`
/// for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradientSpread {
    /// Clamp to the first/last stop outside `[0, 1]`.
    #[default]
    Pad,
    /// Tile the ramp every period.
    Repeat,
    /// Mirror the ramp at every period boundary.
    Reflect,
    /// Transparent outside the gradient domain (`t` outside `[0, 1]`;
    /// skia `TileMode::Decal`, F-042). Inside the domain it behaves
    /// like [`GradientSpread::Pad`].
    Decal,
}

/// Color space stops interpolate in (F-062, audit #25; CSS Color 4
/// `interpolation-method`). `Srgb` (default) keeps the historical
/// premultiplied-sRGB behavior bit-for-bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InterpSpace {
    /// sRGB channels, premultiplied alpha (default).
    #[default]
    Srgb,
    /// OKLab (perceptual; alpha premultiplied in Lab space).
    Oklab,
    /// CIE Lab (D65), premultiplied.
    Lab,
    /// CIE LCH (polar Lab), premultiplied; hue via shortest-arc.
    Lch,
    /// HSL (polar), premultiplied; hue via shortest-arc.
    Hsl,
    /// HWB (polar), premultiplied; hue via shortest-arc.
    Hwb,
}

/// A fill gradient -- linear, radial or sweep.
#[derive(Debug, Clone, PartialEq)]
pub enum Gradient {
    /// Linear gradient between two points.
    Linear(LinearGradient),
    /// Radial gradient from a center point.
    Radial(RadialGradient),
    /// Sweep (conic) gradient rotating around a center point.
    Sweep(SweepGradient),
}

impl Gradient {
    /// Number of stops in the gradient.
    pub fn stop_count(&self) -> usize {
        match self {
            Gradient::Linear(g) => g.stops.len(),
            Gradient::Radial(g) => g.stops.len(),
            Gradient::Sweep(g) => g.stops.len(),
        }
    }

    /// The gradient's stops in authored order.
    ///
    /// Gradients hold an open list of stops (no fixed cap); callers that
    /// rasterize stops themselves should consume the slice as-is.
    pub fn stops(&self) -> &[GradientStop] {
        match self {
            Gradient::Linear(g) => &g.stops,
            Gradient::Radial(g) => &g.stops,
            Gradient::Sweep(g) => &g.stops,
        }
    }

    /// Interpolation color space (F-062).
    pub fn interp_space(&self) -> InterpSpace {
        match self {
            Gradient::Linear(g) => g.interp,
            Gradient::Radial(g) => g.interp,
            Gradient::Sweep(g) => g.interp,
        }
    }

    /// Ordered-dither flag (F-109): see the per-variant `dither` fields.
    pub fn dither(&self) -> bool {
        match self {
            Gradient::Linear(g) => g.dither,
            Gradient::Radial(g) => g.dither,
            Gradient::Sweep(g) => g.dither,
        }
    }

    /// Return this gradient with a different interpolation space.
    pub fn with_interp(mut self, interp: InterpSpace) -> Self {
        match &mut self {
            Gradient::Linear(g) => g.interp = interp,
            Gradient::Radial(g) => g.interp = interp,
            Gradient::Sweep(g) => g.interp = interp,
        }
        self
    }

    /// Spread mode of this gradient. Sweep gradients have no spread and
    /// always report [`GradientSpread::Pad`].
    pub fn spread(&self) -> GradientSpread {
        match self {
            Gradient::Linear(g) => g.spread,
            Gradient::Radial(g) => g.spread,
            Gradient::Sweep(_) => GradientSpread::Pad,
        }
    }

    /// Return this gradient with a different spread mode. No-op for sweep
    /// gradients (their angle domain is inherently periodic).
    pub fn with_spread(mut self, spread: GradientSpread) -> Self {
        match &mut self {
            Gradient::Linear(g) => g.spread = spread,
            Gradient::Radial(g) => g.spread = spread,
            Gradient::Sweep(_) => {}
        }
        self
    }

    /// Scale the gradient's spatial geometry (HiDPI logical -> physical).
    /// Stop offsets and sweep angles are unit-less and stay unchanged.
    /// Translate gradient geometry by `(dx, dy)` (banding, F-112).
    pub fn translate_geometry(&mut self, dx: f32, dy: f32) {
        match self {
            Gradient::Linear(g) => {
                g.start.0 += dx;
                g.start.1 += dy;
                g.end.0 += dx;
                g.end.1 += dy;
            }
            Gradient::Radial(g) => {
                g.center.0 += dx;
                g.center.1 += dy;
                g.focal_center.0 += dx;
                g.focal_center.1 += dy;
            }
            Gradient::Sweep(g) => {
                g.center.0 += dx;
                g.center.1 += dy;
            }
        }
    }

    pub fn scale_geometry(&mut self, s: f32) {
        match self {
            Gradient::Linear(g) => {
                g.start.0 *= s;
                g.start.1 *= s;
                g.end.0 *= s;
                g.end.1 *= s;
            }
            Gradient::Radial(g) => {
                g.center.0 *= s;
                g.center.1 *= s;
                g.radius *= s;
                g.focal_center.0 *= s;
                g.focal_center.1 *= s;
                g.focal_radius *= s;
            }
            Gradient::Sweep(g) => {
                g.center.0 *= s;
                g.center.1 *= s;
            }
        }
    }

    /// Visit every stop, e.g. to apply node opacity once.
    pub fn for_each_stop_mut(&mut self, mut f: impl FnMut(&mut GradientStop)) {
        match self {
            Gradient::Linear(g) => g.stops.iter_mut().for_each(&mut f),
            Gradient::Radial(g) => g.stops.iter_mut().for_each(&mut f),
            Gradient::Sweep(g) => g.stops.iter_mut().for_each(&mut f),
        }
    }

    /// True when at least one stop contributes a non-zero alpha.
    pub fn is_visible(&self) -> bool {
        self.stops().iter().any(|s| s.color.a > 0.0)
    }
}

/// A linear gradient with start/end points and an open list of stops.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearGradient {
    /// Start point `(x, y)`.
    pub start: (f32, f32),
    /// End point `(x, y)`.
    pub end: (f32, f32),
    /// Spread beyond the start/end segment (default [`GradientSpread::Pad`]).
    pub spread: GradientSpread,
    /// Stop interpolation color space (F-062).
    pub interp: InterpSpace,
    /// Gradient stops in authored order (open list, no fixed cap).
    pub stops: Vec<GradientStop>,
    /// Ordered Bayer dithering (F-109, audit #28): when true,
    /// backends quantize gradient output with an 8x8 Bayer
    /// threshold (device-pixel anchored) instead of plain rounding,
    /// breaking smooth-ramp banding. Alpha is never dithered.
    pub dither: bool,
}

/// A radial gradient with center, radius, and an open list of stops.
#[derive(Debug, Clone, PartialEq)]
pub struct RadialGradient {
    /// Center `(x, y)` -- the START circle (peniko two-circle radial:
    /// stops interpolate along the cone from this circle to the
    /// end circle; see `focal_radius`).
    pub center: (f32, f32),
    /// Radius in pixels -- the END circle radius. The historical
    /// concentric behavior is `focal_radius == 0` (start circle
    /// shrinks to the focal point; see `focal_center`).
    pub radius: f32,
    /// Focal (start) circle radius in pixels (F-061, audit #24;
    /// peniko `TwoCircleRadialGradient.start_radius`). `0` (default)
    /// keeps the concentric fill (start circle shrinks to `center`).
    pub focal_radius: f32,
    /// Focal circle center (F-061). Ignored when `focal_radius == 0`
    /// (the focal point is then `center`).
    pub focal_center: (f32, f32),
    /// Spread beyond `radius` (default [`GradientSpread::Pad`]).
    pub spread: GradientSpread,
    /// Stop interpolation color space (F-062).
    pub interp: InterpSpace,
    /// Gradient stops in authored order (open list, no fixed cap).
    pub stops: Vec<GradientStop>,
    /// Ordered Bayer dithering (F-109, audit #28): when true,
    /// backends quantize gradient output with an 8x8 Bayer
    /// threshold (device-pixel anchored) instead of plain rounding,
    /// breaking smooth-ramp banding. Alpha is never dithered.
    pub dither: bool,
}

/// A sweep (conic) gradient rotating around a center point.
///
/// Angles are in radians, measured from the positive X axis. A positive
/// increase rotates a positive X direction into positive Y, i.e. clockwise
/// in a Y-down coordinate system -- the same convention as
/// `peniko::SweepGradientPosition` and tiny-skia's sweep shader.
///
/// The reference contract is `end_angle > start_angle`; angles are evaluated
/// against `atan2(y, x)` in `[0, TAU)` **without wrapping relative to
/// `start_angle`**, exactly like peniko/vello and tiny-skia. A sweep that
/// must cross the +X seam is moved with the node transform (the shader's
/// local frame rotates with it) rather than by passing `end_angle > TAU`.
/// A degenerate sweep (`end_angle <= start_angle`) paints the first stop.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepGradient {
    /// Center `(x, y)`.
    pub center: (f32, f32),
    /// Start angle of the sweep in radians.
    pub start_angle: f32,
    /// End angle of the sweep in radians. `end_angle - start_angle` is the
    /// swept arc. It must be greater than `start_angle`: a reversed or
    /// zero-width sweep is degenerate and paints the first stop, matching
    /// peniko/vello and tiny-skia.
    pub end_angle: f32,
    /// Stop interpolation color space (F-062).
    pub interp: InterpSpace,
    /// Gradient stops in authored order (open list, no fixed cap).
    pub stops: Vec<GradientStop>,
    /// Ordered Bayer dithering (F-109, audit #28): when true,
    /// backends quantize gradient output with an 8x8 Bayer
    /// threshold (device-pixel anchored) instead of plain rounding,
    /// breaking smooth-ramp banding. Alpha is never dithered.
    pub dither: bool,
}

/// A single gradient stop with offset and color.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    /// Position in [0.0, 1.0].
    pub offset: f32,
    /// Color at this offset.
    pub color: Color,
}

/// Reduce `stops` to at most `max` entries by keeping evenly
/// spaced stops (always including the first and last).
///
/// Retained as an explicit opt-in helper for callers that want a
/// bounded stop list; core no longer resamples or truncates authored
/// gradients (D-11: gradients hold an open `Vec<GradientStop>`).
pub fn resample_stops(stops: &[GradientStop], max: usize) -> Vec<GradientStop> {
    if max == 0 || stops.len() <= max {
        return stops.to_vec();
    }
    if max == 1 {
        return vec![stops[0]];
    }
    let last = stops.len() - 1;
    let mut out = Vec::with_capacity(max);
    let mut prev_idx = usize::MAX;
    for i in 0..max {
        let idx = (i as f64 * last as f64 / (max - 1) as f64).round() as usize;
        if idx != prev_idx {
            out.push(stops[idx]);
            prev_idx = idx;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rgba() {
        let c = Color::rgba(0.5, 0.25, 0.75, 1.0);
        assert_eq!(c.r, 0.5);
        assert_eq!(c.g, 0.25);
        assert_eq!(c.b, 0.75);
        assert_eq!(c.a, 1.0);
    }

    #[test]
    fn test_to_rgba8() {
        let c = Color::rgba(1.0, 0.5, 0.0, 1.0);
        let (r, g, b, a) = c.to_rgba8();
        assert_eq!(r, 255);
        // Round-half-up like tiny-skia: 0.5 * 255 + 0.5 = 128.
        assert_eq!(g, 128);
        assert_eq!(b, 0);
        assert_eq!(a, 255);
    }

    #[test]
    fn test_to_rgba8_matches_reference_parity() {
        // A2 case: 47/255 round-trips exactly (was 46 under truncation).
        let c = Color::rgba(47.0 / 255.0, 47.0 / 255.0, 57.0 / 255.0, 1.0);
        assert_eq!(c.to_rgba8(), (47, 47, 57, 255));
    }

    #[test]
    fn test_clamp() {
        let c = Color::rgba(1.5, -0.5, 0.0, 1.0);
        let (r, g, b, _) = c.to_rgba8();
        assert_eq!(r, 255);
        assert_eq!(g, 0);
        assert_eq!(b, 0);
    }

    #[test]
    fn test_transparent() {
        let c = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let (r, g, b, a) = c.to_rgba8();
        assert_eq!(r, 0);
        assert_eq!(g, 0);
        assert_eq!(b, 0);
        assert_eq!(a, 0);
    }

    #[test]
    fn test_linear_gradient_create() {
        let stops = vec![
            GradientStop {
                offset: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            };
            2
        ];
        match Gradient::Linear(LinearGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops,
            dither: false,
        }) {
            Gradient::Linear(lg) => assert_eq!(lg.stops.len(), 2),
            _ => panic!("expected Linear"),
        }
    }

    #[test]
    fn test_gradient_stop() {
        let s = GradientStop {
            offset: 0.5,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        };
        assert_eq!(s.offset, 0.5);
        assert_eq!(s.color, Color::rgba(1.0, 1.0, 1.0, 1.0));
    }

    #[test]
    fn test_radial_gradient_create() {
        let rg = RadialGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            center: (50.0, 50.0),
            radius: 100.0,
            focal_radius: 0.0,
            focal_center: (50.0, 50.0),
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 1.0, 1.0, 1.0),
                },
                GradientStop {
                    offset: 1.0,
                    color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                },
            ],
            dither: false,
        };
        let g = Gradient::Radial(rg);
        match g {
            Gradient::Radial(r) => {
                assert_eq!(r.center, (50.0, 50.0));
                assert_eq!(r.radius, 100.0);
                assert_eq!(r.stops.len(), 2);
            }
            _ => panic!("expected Radial"),
        }
    }

    #[test]
    fn test_to_rgba8_boundary_values() {
        // Test exact 0.0 and 1.0 boundaries
        let c0 = Color::rgba(0.0, 0.0, 0.0, 0.0);
        assert_eq!(c0.to_rgba8(), (0, 0, 0, 0));
        let c1 = Color::rgba(1.0, 1.0, 1.0, 1.0);
        assert_eq!(c1.to_rgba8(), (255, 255, 255, 255));
    }

    #[test]
    fn test_to_rgba8_clamp_above_and_below() {
        let c = Color::rgba(2.0, -1.0, 0.5, 3.0);
        let (r, g, b, a) = c.to_rgba8();
        assert_eq!(r, 255); // clamped from 2.0
        assert_eq!(g, 0); // clamped from -1.0
        assert_eq!(b, 128); // 0.5 * 255 + 0.5, round-half-up
        assert_eq!(a, 255); // clamped from 3.0
    }

    #[test]
    fn test_color_equality() {
        let a = Color::rgba(0.1, 0.2, 0.3, 0.4);
        let b = Color::rgba(0.1, 0.2, 0.3, 0.4);
        let c = Color::rgba(0.1, 0.2, 0.3, 0.5);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn test_gradient_equality() {
        let stops = vec![
            GradientStop {
                offset: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            };
            2
        ];
        let g1 = Gradient::Linear(LinearGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops: stops.clone(),
            dither: false,
        });
        let g2 = Gradient::Linear(LinearGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops,
            dither: false,
        });
        assert_eq!(g1, g2);
    }

    #[test]
    fn test_gradient_24_stops_sample() {
        // F-127 (#29): 24 stops accepted; sampling interpolates
        // across the full range.
        let stops: Vec<GradientStop> = (0..24)
            .map(|i| GradientStop {
                offset: i as f32 / 23.0,
                color: Color::rgba(i as f32 / 23.0, 0.0, 1.0 - i as f32 / 23.0, 1.0),
            })
            .collect();
        let g = Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops: stops.clone(),
            dither: false,
        });
        assert_eq!(g.stops().len(), 24);
        let mid = crate::gradient::sample_stops(&stops, 21.5 / 23.0);
        assert!((mid.r - 21.5 / 23.0).abs() < 0.02, "r={}", mid.r);
        assert!((mid.b - (1.0 - 21.5 / 23.0)).abs() < 0.02, "b={}", mid.b);
    }

    #[test]
    fn test_gradient_accepts_more_than_32_stops() {
        // D-11: open stop list; a 40-stop ramp keeps every stop that
        // the old fixed `[GradientStop; 32]` buffer truncated away.
        let stops: Vec<GradientStop> = (0..40)
            .map(|i| GradientStop {
                offset: i as f32 / 39.0,
                color: Color::rgba(i as f32 / 39.0, 0.0, 0.0, 1.0),
            })
            .collect();
        let g = Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops,
            dither: false,
        });
        assert_eq!(g.stop_count(), 40);
        let view = g.stops();
        assert_eq!(view.len(), 40);
        assert!((view[39].offset - 1.0).abs() < 1e-6);
        assert!(view[39].color.r > 0.99);
        let late = crate::gradient::sample_stops(view, 36.5 / 39.0);
        assert!(
            (late.r - 36.5 / 39.0).abs() < 0.01,
            "late stop sample was truncated: r={}",
            late.r
        );
    }

    #[test]
    fn test_gradient_keeps_stops_beyond_eight() {
        // F-041 (#29): a 12-stop gradient retains every stop.
        let stops: Vec<GradientStop> = (0..12)
            .map(|i| GradientStop {
                offset: i as f32 / 11.0,
                color: Color::rgba(i as f32 / 11.0, 0.0, 0.0, 1.0),
            })
            .collect();
        let g = Gradient::Linear(crate::color::LinearGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (1.0, 0.0),
            stops,
            dither: false,
        });
        let view = g.stops();
        assert_eq!(view.len(), 12);
        assert!((view[11].offset - 1.0).abs() < 1e-6);
        assert!(view[11].color.r > 0.95);
    }
    #[test]
    fn test_sweep_gradient_create() {
        let sg = SweepGradient {
            center: (32.0, 32.0),
            start_angle: 0.0,
            end_angle: std::f32::consts::TAU,
            interp: crate::color::InterpSpace::Srgb,
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                },
                GradientStop {
                    offset: 1.0,
                    color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                },
            ],
            dither: false,
        };
        let g = Gradient::Sweep(sg);
        assert_eq!(g.stop_count(), 2);
        assert_eq!(g.stops().len(), 2);
        assert!(g.is_visible());
        match g {
            Gradient::Sweep(s) => {
                assert_eq!(s.center, (32.0, 32.0));
                assert_eq!(s.start_angle, 0.0);
                assert_eq!(s.end_angle, std::f32::consts::TAU);
            }
            _ => panic!("expected Sweep"),
        }
    }

    #[test]
    fn test_gradient_stop_helpers_cover_all_kinds() {
        let gradient = |kind: u8| {
            let stops = vec![GradientStop {
                offset: 0.0,
                color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            }];
            match kind {
                0 => Gradient::Linear(LinearGradient {
                    spread: crate::color::GradientSpread::Pad,
                    interp: crate::color::InterpSpace::Srgb,
                    start: (0.0, 0.0),
                    end: (1.0, 0.0),
                    stops,
                    dither: false,
                }),
                1 => Gradient::Radial(RadialGradient {
                    spread: crate::color::GradientSpread::Pad,
                    interp: crate::color::InterpSpace::Srgb,
                    center: (0.0, 0.0),
                    radius: 1.0,
                    focal_radius: 0.0,
                    focal_center: (0.0, 0.0),
                    stops,
                    dither: false,
                }),
                _ => Gradient::Sweep(SweepGradient {
                    center: (0.0, 0.0),
                    start_angle: 0.0,
                    end_angle: std::f32::consts::TAU,
                    interp: crate::color::InterpSpace::Srgb,
                    stops,
                    dither: false,
                }),
            }
        };
        let mut gradients = [gradient(0), gradient(1), gradient(2)];
        for g in &mut gradients {
            assert_eq!(g.stop_count(), 1);
            assert_eq!(g.stops().len(), 1);
            assert!(!g.is_visible(), "fully transparent ramp is invisible");
            g.for_each_stop_mut(|s| s.color.a = 1.0);
            assert!(g.is_visible());
        }
    }
}
