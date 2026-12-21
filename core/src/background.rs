//! Opt-in animated backgrounds built from the portable gradient contract.
//!
//! The command stream is immediate-mode: a time-varying background is a
//! fresh scene every frame. This module owns the look so apps do not
//! hand-roll moving stops, and so every backend evaluates the same portable
//! rounded-rect gradient scene, up to each backend's rasterization,
//! tessellation and quantization error.
//!
//! Reference: Raven's `effects.h` (aurora, shimmer, spotlight). Raven
//! evaluates them per fragment; that would need a shader pipeline in each
//! backend. Layering gradients instead keeps one contract across software,
//! OpenGL, Vulkan and WebGPU, at the cost of smoother (less noisy) light.
//!
//! The default palette is intentionally neutral: apps pass their own theme
//! colors, and no consumer is forced to adopt the look.

use crate::color::{Color, Gradient, GradientStop, LinearGradient, RadialGradient};
use crate::geometry::Rect;
use crate::scene::{Fill, Material, Node, RectNode};

/// Which animated background to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    /// Drifting coloured curtains over a dark sky.
    Aurora,
    /// A sheen sweeping across the surface.
    Shimmer,
    /// A soft light that follows the pointer.
    Spotlight,
}

/// Per-background appearance. Derived from the app's theme; the module
/// never reads a global palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// Palette `[low, high]`. Only RGB channels are used: alpha is ignored
    /// because the base is always opaque and light strength is controlled by
    /// `intensity`.
    ///
    /// Base fills: Aurora ramps `low` (top) to `high` (bottom); Shimmer ramps
    /// `high` (top) to `low` (bottom); Spotlight ramps `low` (centre) to
    /// `high` (edge). Moving light: Aurora uses both colours, while Shimmer
    /// and Spotlight tint `high` toward white.
    pub colors: [Color; 2],
    /// Time multiplier. `1.0` is the reference pace, `0.0` freezes the
    /// animation; negative values clamp to `0.0` and non-finite values read
    /// as `1.0`.
    pub speed: f32,
    /// Light strength in `[0, 1]`; `0` leaves the static base only. Values
    /// outside the range clamp; non-finite values read as `0`.
    pub intensity: f32,
    /// Per-corner radii `[tl, tr, br, bl]` shared by every layer, clamped to
    /// `[0, min(width, height) / 2]`; non-finite values read as `0`.
    pub radius: [f32; 4],
}

impl Look {
    /// A look with the given light colours and the reference pace.
    pub fn new(colors: [Color; 2]) -> Self {
        Self {
            colors,
            speed: 1.0,
            intensity: 1.0,
            radius: [0.0; 4],
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Self::new([
            Color::rgba(0.235, 0.235, 0.255, 1.0),
            Color::rgba(0.36, 0.36, 0.42, 1.0),
        ])
    }
}

/// One moment of the animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Seconds since the animation started. Non-finite values read as `0`.
    pub time: f32,
    /// Pointer position in screen coordinates, when the window has one.
    pub pointer: Option<(f32, f32)>,
}

impl Frame {
    /// A frame at `time` with no pointer.
    pub fn at(time: f32) -> Self {
        Self {
            time,
            pointer: None,
        }
    }
}

/// Build the back-to-front layers for `rect`. The first layer is always an
/// opaque base, so the returned list fully covers the rect; the remaining
/// layers are translucent light. Empty, non-finite or overflowing rects emit
/// nothing.
pub fn layers(background: Background, rect: Rect, look: Look, frame: Frame) -> Vec<Node> {
    if !finite_rect(rect) || rect.width <= 0.0 || rect.height <= 0.0 {
        return Vec::new();
    }
    let look = sanitize_look(look, rect);
    let base = base_layer(background, rect, look);
    let mut out = vec![base];
    out.extend(animated_layers(background, rect, look, frame));
    out
}

fn finite_rect(rect: Rect) -> bool {
    rect.x.is_finite()
        && rect.y.is_finite()
        && rect.width.is_finite()
        && rect.height.is_finite()
        && (rect.x + rect.width).is_finite()
        && (rect.y + rect.height).is_finite()
        // Aurora centres extend up to 0.29 * height above the rect;
        // reject rects whose finite fields would still overflow there or at
        // the gradient endpoints.
        && (rect.y - rect.height * 0.3).is_finite()
}

fn sanitize_look(look: Look, rect: Rect) -> Look {
    let speed = if look.speed.is_finite() {
        look.speed.max(0.0)
    } else {
        1.0
    };
    let intensity = if look.intensity.is_finite() {
        look.intensity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fit = rect.width.min(rect.height) * 0.5;
    let radius = look.radius.map(|r| {
        if r.is_finite() {
            r.clamp(0.0, fit)
        } else {
            0.0
        }
    });
    Look {
        colors: [
            sanitize_color(look.colors[0]),
            sanitize_color(look.colors[1]),
        ],
        speed,
        intensity,
        radius,
    }
}

fn sanitize_color(c: Color) -> Color {
    Color::rgba(
        sanitize_channel(c.r),
        sanitize_channel(c.g),
        sanitize_channel(c.b),
        sanitize_channel(c.a),
    )
}

fn sanitize_channel(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn base_layer(background: Background, rect: Rect, look: Look) -> Node {
    let low = opaque(look.colors[0]);
    let high = opaque(look.colors[1]);
    let fill = match background {
        Background::Spotlight => radial_gradient(
            (rect.x + rect.width * 0.5, rect.y + rect.height * 0.5),
            rect.width.max(rect.height) * 0.75,
            &[(0.0, low), (1.0, high)],
        ),
        // Raven's aurora is darkest at the top and carries a little of the
        // light colours low in the sky; shimmer has a flat vertical ramp.
        Background::Aurora => linear_gradient(
            (rect.x, rect.y),
            (rect.x, rect.y + rect.height),
            &[(0.0, low), (1.0, high)],
        ),
        Background::Shimmer => linear_gradient(
            (rect.x, rect.y),
            (rect.x, rect.y + rect.height),
            &[(0.0, high), (1.0, low)],
        ),
    };
    rect_node(rect, look.radius, fill)
}

/// The moving light on top of the base. Every layer is a full-rect gradient
/// whose alpha is zero outside the light, so source-over leaves the base
/// untouched where there is no light.
fn animated_layers(background: Background, rect: Rect, look: Look, frame: Frame) -> Vec<Node> {
    if look.intensity <= 0.0 {
        return Vec::new();
    }
    let time = if frame.time.is_finite() {
        frame.time
    } else {
        0.0
    };
    match background {
        Background::Aurora => aurora_layers(rect, look, time),
        Background::Shimmer => shimmer_layers(rect, look, time),
        Background::Spotlight => spotlight_layers(rect, look, time, frame.pointer),
    }
}

fn aurora_layers(rect: Rect, look: Look, time: f32) -> Vec<Node> {
    // Three soft curtains entering from above. Raven's fbm folds are not
    // reproducible with gradients; moving arcs keep the same silhouette.
    // Compute in f64: time and speed are finite f32 values, so their product
    // cannot overflow before it is wrapped to a finite angle.
    let phase = time as f64 * look.speed as f64 * 0.08;
    let w = rect.width;
    let h = rect.height;
    let mut out = Vec::with_capacity(3);
    for i in 0..3 {
        let k = i as f32;
        let kf = k as f64;
        let x_wave = (phase * 3.0 + kf * 1.7)
            .rem_euclid(std::f64::consts::TAU)
            .sin() as f32;
        let y_wave = (phase * 2.0 + kf * 0.9)
            .rem_euclid(std::f64::consts::TAU)
            .cos() as f32;
        let center = (
            rect.x + w * (0.28 + 0.22 * k + 0.10 * x_wave),
            rect.y - h * (0.15 + 0.05 * k) + h * 0.04 * y_wave,
        );
        let radius = h * (0.55 + 0.12 * k);
        let tone = if i % 2 == 0 {
            look.colors[0]
        } else {
            mix(look.colors[0], look.colors[1], 0.7)
        };
        let light = with_alpha(tone, 0.34 * look.intensity);
        let mid = with_alpha(tone, 0.16 * look.intensity);
        let fill = radial_gradient(
            center,
            radius,
            &[(0.0, light), (0.45, mid), (1.0, transparent())],
        );
        out.push(rect_node(rect, look.radius, fill));
    }
    out
}

fn shimmer_layers(rect: Rect, look: Look, time: f32) -> Vec<Node> {
    // Raven's shimmer is `fract(time * 0.45 * speed)`; the band leaves one
    // edge and re-enters at the other. Compute in f64 so finite f32 inputs
    // cannot overflow into a non-finite phase.
    let turns = (time as f64 * look.speed as f64 * 0.45).rem_euclid(1.0);
    // Cast before wrapping: f32 rounding can turn a value just below 1 into
    // 1.0, which would emit duplicate offset-1 stops. Wrap it to 0 instead.
    let center = if turns as f32 >= 1.0 {
        0.0
    } else {
        turns as f32
    };
    let sheen = with_alpha(
        mix(look.colors[1], Color::rgba(1.0, 1.0, 1.0, 1.0), 0.6),
        0.30 * look.intensity,
    );
    const HALF: f32 = 0.16;
    // Clip the band to the rect by evaluating the ramp at the clamped edge.
    // Passing out-of-range offsets to `stop_vec` would clamp the stops to the
    // edge instead, creating duplicate stops at 0 (visible as a dark notch)
    // and distorting the tail colour at either edge.
    let mut stops = Vec::with_capacity(3);
    if center > HALF {
        stops.push((center - HALF, transparent()));
    } else if center > 0.0 {
        stops.push((0.0, with_alpha(sheen, sheen.a * (1.0 - center / HALF))));
    }
    stops.push((center, sheen));
    if center + HALF < 1.0 {
        stops.push((center + HALF, transparent()));
    } else if center + HALF > 1.0 {
        stops.push((
            1.0,
            with_alpha(sheen, sheen.a * (1.0 - (1.0 - center) / HALF)),
        ));
    } else {
        stops.push((1.0, transparent()));
    }
    let fill = linear_gradient((rect.x, rect.y), (rect.x + rect.width, rect.y), &stops);
    vec![rect_node(rect, look.radius, fill)]
}

fn spotlight_layers(rect: Rect, look: Look, time: f32, pointer: Option<(f32, f32)>) -> Vec<Node> {
    let center = match pointer {
        Some((x, y)) if x.is_finite() && y.is_finite() => (x, y),
        _ => {
            // f64 keeps the derived phase finite for any finite f32 inputs.
            let phase = time as f64 * look.speed as f64;
            let x_angle = (phase * 0.35).rem_euclid(std::f64::consts::TAU);
            let y_angle = (phase * 0.27).rem_euclid(std::f64::consts::TAU);
            (
                rect.x + rect.width * (0.5 + 0.18 * x_angle.sin() as f32),
                rect.y + rect.height * (0.5 + 0.12 * y_angle.cos() as f32),
            )
        }
    };
    let light = with_alpha(
        mix(look.colors[1], Color::rgba(1.0, 1.0, 1.0, 1.0), 0.6),
        0.32 * look.intensity,
    );
    let fill = radial_gradient(
        center,
        rect.width.max(rect.height) * 0.42,
        &[
            (0.0, light),
            (0.55, with_alpha(light, light.a * 0.35)),
            (1.0, transparent()),
        ],
    );
    vec![rect_node(rect, look.radius, fill)]
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

fn with_alpha(c: Color, alpha: f32) -> Color {
    Color::rgba(c.r, c.g, c.b, alpha.clamp(0.0, 1.0))
}

fn transparent() -> Color {
    Color::rgba(0.0, 0.0, 0.0, 0.0)
}

fn rect_node(rect: Rect, radius: [f32; 4], fill: Gradient) -> Node {
    Node::rect(RectNode {
        rect,
        border_radius: radius,
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Gradient(fill),
        shadow: None,
    })
}

fn opaque(c: Color) -> Color {
    Color::rgba(c.r, c.g, c.b, 1.0)
}

fn linear_gradient(start: (f32, f32), end: (f32, f32), stops: &[(f32, Color)]) -> Gradient {
    Gradient::Linear(LinearGradient {
        spread: crate::color::GradientSpread::Pad,
        interp: crate::color::InterpSpace::Srgb,
        start,
        end,
        stops: stop_vec(stops),
        dither: false,
    })
}

fn radial_gradient(center: (f32, f32), radius: f32, stops: &[(f32, Color)]) -> Gradient {
    Gradient::Radial(RadialGradient {
        spread: crate::color::GradientSpread::Pad,
        interp: crate::color::InterpSpace::Srgb,
        center,
        radius: if radius.is_finite() && radius > 0.0 {
            radius
        } else {
            1.0
        },
        focal_radius: 0.0,
        focal_center: center,
        stops: stop_vec(stops),
        dither: false,
    })
}

/// Build the open stop list, sanitizing offsets and sorting it.
/// Every backend's sampler assumes sorted offsets; enforcing it here keeps
/// hand-built looks from silently rendering the wrong ramp.
fn stop_vec(stops: &[(f32, Color)]) -> Vec<GradientStop> {
    let mut out: Vec<GradientStop> = stops
        .iter()
        .map(|(offset, color)| GradientStop {
            offset: if offset.is_finite() {
                offset.clamp(0.0, 1.0)
            } else {
                0.0
            },
            color: sanitize_color(*color),
        })
        .collect();
    out.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::NodeKind;

    const RECT: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 120.0,
        height: 80.0,
    };

    fn look() -> Look {
        Look::new([
            Color::rgba(0.05, 0.12, 0.25, 1.0),
            Color::rgba(0.85, 0.35, 0.55, 1.0),
        ])
    }

    fn gradients_on(background: Background, rect: Rect, look: Look, frame: Frame) -> Vec<Gradient> {
        layers(background, rect, look, frame)
            .into_iter()
            .filter_map(|node| match node.kind {
                NodeKind::Rect(r) => match r.fill {
                    Fill::Gradient(g) => Some(g),
                    Fill::Color(_) => None,
                    Fill::Image { .. } | Fill::Pattern { .. } => None,
                },
                _ => None,
            })
            .collect()
    }

    fn gradients_with(background: Background, look: Look, frame: Frame) -> Vec<Gradient> {
        gradients_on(background, RECT, look, frame)
    }

    fn gradients(background: Background, time: f32) -> Vec<Gradient> {
        gradients_with(background, look(), Frame::at(time))
    }

    #[test]
    fn background_stays_on_portable_primitives() {
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            let nodes = layers(background, RECT, look(), Frame::at(0.0));
            assert!(!nodes.is_empty(), "{background:?} emitted no layers");
            for node in nodes {
                assert_eq!(node.opacity, 1.0);
                assert!(node.transform.is_none());
                assert!(node.clip.is_none());
                assert!(node.clip_path.is_none());
                let NodeKind::Rect(rect) = node.kind else {
                    panic!("{background:?} emitted a non-rect layer");
                };
                assert_eq!(rect.rect, RECT);
                assert_eq!(rect.border_radius, look().radius);
                assert_eq!(rect.border_width, 0.0);
                assert_eq!(rect.material, Material::Solid);
                assert!(rect.shadow.is_none());
                let Fill::Gradient(gradient) = &rect.fill else {
                    panic!("{background:?} emitted a solid layer");
                };
                let count = gradient.stop_count();
                assert!(count >= 2, "{background:?} needs a real ramp");
            }
        }
    }

    #[test]
    fn background_animates_over_time() {
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            let start = gradients(background, 0.0);
            let later = gradients(background, 1.1);
            assert_ne!(
                start, later,
                "{background:?} must change between two moments"
            );
        }
    }

    #[test]
    fn spotlight_follows_the_pointer() {
        let pointer = (37.0, 21.0);
        let nodes = layers(
            Background::Spotlight,
            RECT,
            look(),
            Frame {
                time: 0.5,
                pointer: Some(pointer),
            },
        );
        let last = nodes.last().expect("spotlight emits a light layer");
        let NodeKind::Rect(rect) = &last.kind else {
            panic!("spotlight layer must be a rect");
        };
        let Fill::Gradient(Gradient::Radial(light)) = &rect.fill else {
            panic!("spotlight layer must be radial");
        };
        assert!((light.center.0 - pointer.0).abs() < 0.01);
        assert!((light.center.1 - pointer.1).abs() < 0.01);
    }

    #[test]
    fn layers_cover_the_rect_with_an_opaque_base() {
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            let nodes = layers(background, RECT, look(), Frame::at(0.0));
            let base = nodes.first().expect("base layer");
            let NodeKind::Rect(rect) = &base.kind else {
                panic!("base must be a rect");
            };
            let Fill::Gradient(gradient) = &rect.fill else {
                panic!("base must be a gradient");
            };
            let opaque = gradient.stops().iter().any(|s| s.color.a >= 1.0);
            assert!(opaque, "{background:?} base must be opaque");
        }
    }

    #[test]
    fn non_finite_inputs_are_sanitized() {
        let bad = Look {
            colors: [
                Color::rgba(f32::NAN, 0.2, 0.3, 1.0),
                Color::rgba(0.4, f32::INFINITY, 0.6, 1.0),
            ],
            speed: f32::NAN,
            intensity: f32::NAN,
            radius: [f32::NAN, 4.0, f32::INFINITY, -2.0],
        };
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            for node in layers(
                background,
                RECT,
                bad,
                Frame {
                    time: f32::NAN,
                    pointer: Some((f32::NAN, f32::INFINITY)),
                },
            ) {
                let NodeKind::Rect(rect) = node.kind else {
                    panic!("non-rect layer");
                };
                for r in rect.border_radius {
                    assert!(r.is_finite() && r >= 0.0);
                }
                let Fill::Gradient(gradient) = &rect.fill else {
                    panic!("non-gradient layer");
                };
                let stops = gradient.stops();
                for stop in stops {
                    assert!(stop.offset.is_finite());
                    assert!(stop.offset >= 0.0 && stop.offset <= 1.0);
                    for channel in [stop.color.r, stop.color.g, stop.color.b, stop.color.a] {
                        assert!(channel.is_finite(), "non-finite colour channel");
                    }
                }
                assert!(
                    stops
                        .windows(2)
                        .all(|pair| pair[0].offset <= pair[1].offset),
                    "stops must stay sorted"
                );
            }
        }
    }

    #[test]
    fn empty_or_non_finite_rect_emits_nothing() {
        for rect in [
            Rect::new(0.0, 0.0, 0.0, 10.0),
            Rect::new(0.0, 0.0, 10.0, -1.0),
            Rect::new(f32::NAN, 0.0, 10.0, 10.0),
        ] {
            assert!(
                layers(Background::Aurora, rect, look(), Frame::at(0.0)).is_empty(),
                "rect {rect:?} must not emit"
            );
        }
    }

    #[test]
    fn overflowing_rect_emits_nothing() {
        for rect in [
            Rect::new(f32::MAX, 0.0, f32::MAX, 10.0),
            Rect::new(0.0, f32::MAX, 10.0, f32::MAX),
            Rect::new(0.0, -f32::MAX, 10.0, f32::MAX * 0.5),
        ] {
            for background in [
                Background::Aurora,
                Background::Shimmer,
                Background::Spotlight,
            ] {
                assert!(
                    layers(background, rect, look(), Frame::at(0.0)).is_empty(),
                    "{background:?} must not emit overflowing coordinates for {rect:?}"
                );
            }
        }
        // Extreme but still representable coordinates stay finite.
        let rect = Rect::new(0.0, 0.0, f32::MAX, f32::MAX);
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            let gradients = gradients_on(background, rect, look(), Frame::at(0.0));
            assert!(!gradients.is_empty());
            for gradient in gradients {
                assert_gradient_finite(&gradient);
            }
        }
    }

    #[test]
    fn same_frame_is_deterministic() {
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            assert_eq!(
                gradients(background, 2.5),
                gradients(background, 2.5),
                "{background:?} must be deterministic"
            );
        }
    }

    fn assert_stops_finite(stops: &[GradientStop]) {
        assert!(stops.len() >= 2);
        for stop in stops {
            assert!(stop.offset.is_finite());
            assert!((0.0..=1.0).contains(&stop.offset));
            for channel in [stop.color.r, stop.color.g, stop.color.b, stop.color.a] {
                assert!(channel.is_finite(), "non-finite stop colour channel");
            }
        }
        assert!(stops
            .windows(2)
            .all(|pair| pair[0].offset <= pair[1].offset));
    }

    fn assert_gradient_finite(gradient: &Gradient) {
        match gradient {
            Gradient::Linear(lg) => {
                assert!(lg.start.0.is_finite() && lg.start.1.is_finite());
                assert!(lg.end.0.is_finite() && lg.end.1.is_finite());
                assert_stops_finite(&lg.stops);
            }
            Gradient::Radial(rg) => {
                assert!(rg.center.0.is_finite() && rg.center.1.is_finite());
                assert!(rg.radius.is_finite() && rg.radius > 0.0);
                assert!(rg.focal_center.0.is_finite() && rg.focal_center.1.is_finite());
                assert!(rg.focal_radius.is_finite());
                assert_stops_finite(&rg.stops);
            }
            Gradient::Sweep(_) => panic!("backgrounds emit only linear/radial gradients"),
        }
    }

    #[test]
    fn large_finite_time_and_speed_stay_finite() {
        let cases = [
            (
                Look {
                    speed: f32::MAX,
                    ..look()
                },
                Frame::at(3.0),
            ),
            (look(), Frame::at(f32::MAX)),
            (
                Look {
                    speed: f32::MAX,
                    ..look()
                },
                Frame::at(f32::MAX),
            ),
        ];
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            for (look, frame) in cases {
                let gradients = gradients_with(background, look, frame);
                assert!(!gradients.is_empty());
                for gradient in &gradients {
                    assert_gradient_finite(gradient);
                }
                if background == Background::Shimmer {
                    let Gradient::Linear(light) = &gradients[1] else {
                        panic!("shimmer light layer must be linear");
                    };
                    assert!(
                        light
                            .stops
                            .windows(2)
                            .all(|pair| pair[0].offset < pair[1].offset),
                        "shimmer stops collapsed after phase wrap: {:?}",
                        light.stops
                    );
                }
            }
        }
    }

    #[test]
    fn zero_and_negative_speed_freeze_animation() {
        let still = Look {
            speed: 0.0,
            ..look()
        };
        let negative = Look {
            speed: -2.0,
            ..look()
        };
        let non_finite = Look {
            speed: f32::NAN,
            ..look()
        };
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            let start = gradients_with(background, still, Frame::at(0.0));
            assert_eq!(
                start,
                gradients_with(background, still, Frame::at(5.0)),
                "{background:?} must freeze at speed 0"
            );
            assert_eq!(
                start,
                gradients_with(background, negative, Frame::at(5.0)),
                "{background:?} must clamp negative speed to 0"
            );
            assert_eq!(
                gradients(background, 1.0),
                gradients_with(background, non_finite, Frame::at(1.0)),
                "{background:?} must read non-finite speed as 1.0"
            );
        }
    }

    #[test]
    fn shimmer_f32_rounding_at_wrap_does_not_duplicate_stops() {
        // The f64 phase is just below 1.0 but rounds to 1.0 as f32; it must
        // wrap to 0 instead of emitting two stops at offset 1.
        let time = f32::from_bits(0x4225_d24b);
        let speed = f32::from_bits(0x3f4d_d809);
        let look = Look { speed, ..look() };
        let gradients = gradients_with(Background::Shimmer, look, Frame::at(time));
        let Gradient::Linear(light) = &gradients[1] else {
            panic!("shimmer light layer must be linear");
        };
        assert!(
            light
                .stops
                .windows(2)
                .all(|pair| pair[0].offset < pair[1].offset),
            "rounded wrap phase must not duplicate offsets: {:?}",
            light.stops
        );
        assert!(light.stops[0].offset.abs() < 1e-6);
    }

    #[test]
    fn shimmer_clips_edges_without_duplicate_stops() {
        for center in [0.0f32, 0.05, 0.16, 0.5, 0.84, 0.95, 0.999] {
            let gradients = gradients(Background::Shimmer, center / 0.45);
            let Gradient::Linear(light) = &gradients[1] else {
                panic!("shimmer light layer must be linear");
            };
            assert!(light.stops.len() >= 2);
            assert!(
                light
                    .stops
                    .windows(2)
                    .all(|pair| pair[0].offset < pair[1].offset),
                "center {center}: duplicate or unsorted stops {:?}",
                light.stops
            );
            for stop in &light.stops {
                assert!((0.0..=1.0).contains(&stop.offset));
            }
        }

        // At the wrap frame the sheen sits at the left edge instead of
        // collapsing into a zero-width duplicate that samples transparent.
        let wrap = gradients(Background::Shimmer, 0.0);
        let left = crate::gradient::sample(&wrap[1], RECT.x, RECT.y + RECT.height * 0.5);
        assert!(
            (left.a - 0.30).abs() < 1e-5,
            "shimmer wrap must start at the sheen, got {left:?}"
        );
        let right =
            crate::gradient::sample(&wrap[1], RECT.x + RECT.width, RECT.y + RECT.height * 0.5);
        assert_eq!(right.a, 0.0);

        // Just before re-entry/exit the visible edge keeps the clipped tail
        // alpha instead of clamping to transparent.
        let left_center = 0.05f32;
        let left_gradients = gradients(Background::Shimmer, left_center / 0.45);
        let left = crate::gradient::sample(&left_gradients[1], RECT.x, RECT.y + RECT.height * 0.5);
        let expected = 0.30 * (1.0 - left_center / 0.16);
        assert!(
            (left.a - expected).abs() < 1e-4,
            "left tail alpha {} != {expected}",
            left.a
        );

        let right_center = 0.95f32;
        let right_gradients = gradients(Background::Shimmer, right_center / 0.45);
        let right = crate::gradient::sample(
            &right_gradients[1],
            RECT.x + RECT.width,
            RECT.y + RECT.height * 0.5,
        );
        let expected = 0.30 * (1.0 - (1.0 - right_center) / 0.16);
        assert!(
            (right.a - expected).abs() < 1e-4,
            "right tail alpha {} != {expected}",
            right.a
        );
    }

    #[test]
    fn palette_alpha_is_ignored() {
        let translucent = Look::new([
            Color::rgba(0.05, 0.12, 0.25, 0.0),
            Color::rgba(0.85, 0.35, 0.55, 0.1),
        ]);
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            assert_eq!(
                gradients_with(background, look(), Frame::at(0.37)),
                gradients_with(background, translucent, Frame::at(0.37)),
                "{background:?} must ignore palette alpha"
            );
        }
    }

    #[test]
    fn zero_intensity_keeps_only_the_base() {
        let stopped = Look {
            intensity: 0.0,
            ..look()
        };
        for background in [
            Background::Aurora,
            Background::Shimmer,
            Background::Spotlight,
        ] {
            assert_eq!(
                layers(background, RECT, stopped, Frame::at(1.0)).len(),
                1,
                "{background:?} must emit only the base at intensity 0"
            );
        }
    }

    #[test]
    fn base_ramps_match_documented_palette_roles() {
        let low = opaque(look().colors[0]);
        let high = opaque(look().colors[1]);

        for (background, first, last) in [
            (Background::Aurora, low, high),
            (Background::Shimmer, high, low),
        ] {
            let gradients = gradients(background, 0.0);
            let Gradient::Linear(base) = &gradients[0] else {
                panic!("{background:?} base must be linear");
            };
            assert_eq!((base.stops[0].offset, base.stops[0].color), (0.0, first));
            assert_eq!((base.stops[1].offset, base.stops[1].color), (1.0, last));
        }

        let gradients = gradients(Background::Spotlight, 0.0);
        let Gradient::Radial(base) = &gradients[0] else {
            panic!("spotlight base must be radial");
        };
        assert_eq!(base.stops[0].color, low);
        assert_eq!(base.stops[1].color, high);
    }
}
