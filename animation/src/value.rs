//! Animatable values and static path geometry.
//!
//! [`AnimValue`] is the closed set a keyframe can hold. [`Path`]
//! types exist from v0.1 for shape geometry and morph-compatibility
//! checks; evaluating a path *track* is v0.2 (validation rejects
//! path-valued tracks until then). Morphing is allowed only between
//! topologically identical paths (same command count, kinds, and
//! order) -- never a silent resample.

use alloc::vec::Vec;

use crate::math::{Color, Rect, Vec2};

/// A 2D point in path space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    fn lerp_f64(self, other: Self, t: f64) -> Self {
        Self {
            x: (f64::from(self.x) + (f64::from(other.x) - f64::from(self.x)) * t) as f32,
            y: (f64::from(self.y) + (f64::from(other.y) - f64::from(self.y)) * t) as f32,
        }
    }

    fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// One path segment step. The set is deliberately narrower than
/// bitras's internal `Path2D` (no quad/conic): morphing needs a
/// fixed topology, and importers elevate curves to cubics.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathCommand {
    MoveTo(Point),
    LineTo(Point),
    CubicTo {
        control1: Point,
        control2: Point,
        end: Point,
    },
    Close,
}

impl PathCommand {
    /// Structural kind tag for topology comparison.
    fn kind(&self) -> u8 {
        match self {
            PathCommand::MoveTo(_) => 0,
            PathCommand::LineTo(_) => 1,
            PathCommand::CubicTo { .. } => 2,
            PathCommand::Close => 3,
        }
    }

    pub(crate) fn lerp_f64(self, other: Self, t: f64) -> Option<Self> {
        match (self, other) {
            (PathCommand::MoveTo(a), PathCommand::MoveTo(b)) => {
                Some(PathCommand::MoveTo(a.lerp_f64(b, t)))
            }
            (PathCommand::LineTo(a), PathCommand::LineTo(b)) => {
                Some(PathCommand::LineTo(a.lerp_f64(b, t)))
            }
            (
                PathCommand::CubicTo {
                    control1: a1,
                    control2: a2,
                    end: ae,
                },
                PathCommand::CubicTo {
                    control1: b1,
                    control2: b2,
                    end: be,
                },
            ) => Some(PathCommand::CubicTo {
                control1: a1.lerp_f64(b1, t),
                control2: a2.lerp_f64(b2, t),
                end: ae.lerp_f64(be, t),
            }),
            (PathCommand::Close, PathCommand::Close) => Some(PathCommand::Close),
            _ => None,
        }
    }

    fn is_finite(&self) -> bool {
        match self {
            PathCommand::MoveTo(p) | PathCommand::LineTo(p) => p.is_finite(),
            PathCommand::CubicTo {
                control1,
                control2,
                end,
            } => control1.is_finite() && control2.is_finite() && end.is_finite(),
            PathCommand::Close => true,
        }
    }
}

/// A static path: an ordered command list.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Path {
    pub commands: Vec<PathCommand>,
}

impl Path {
    pub fn new(commands: Vec<PathCommand>) -> Self {
        Self { commands }
    }

    pub fn is_finite(&self) -> bool {
        self.commands.iter().all(PathCommand::is_finite)
    }
}

/// True when two paths may morph into each other: identical command
/// count, kinds, and order (which also fixes closed subpaths).
pub fn paths_compatible(a: &Path, b: &Path) -> bool {
    a.commands.len() == b.commands.len()
        && a.commands
            .iter()
            .zip(&b.commands)
            .all(|(x, y)| x.kind() == y.kind())
}

/// A dash pattern: on/off segment lengths plus a start offset.
/// Validity mirrors bitras core (`DashPattern::new`): non-empty,
/// every segment finite and >= 0, positive total period, finite offset.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DashPattern {
    pub segments: Vec<f32>,
    pub offset: f32,
}

impl DashPattern {
    pub fn is_valid(&self) -> bool {
        !self.segments.is_empty()
            && self.offset.is_finite()
            && self.segments.iter().all(|s| s.is_finite() && *s >= 0.0)
            && self.segments.iter().sum::<f32>() > 0.0
    }
}

/// Stroke appearance of a shape (base style; animated overrides
/// replace color/width only -- see `NodeOverrides`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct StrokeStyle {
    pub color: Color,
    pub width: f32,
    pub dash: Option<DashPattern>,
    /// Gradient paint (F-232, eval D-43/D-17): when set, strokes
    /// render through the outline-clip gradient fill; `color`
    /// remains the solid fallback.
    #[cfg_attr(feature = "serde", serde(default))]
    pub gradient: Option<Gradient>,
}

/// One gradient stop.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GradientStop {
    /// Position in [0, 1].
    pub offset: f32,
    pub color: Color,
}

/// A gradient paint (animatable form; converters map it to the
/// engine's open-list gradient).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Gradient {
    Linear {
        start: Vec2,
        end: Vec2,
        stops: Vec<GradientStop>,
    },
    Radial {
        center: Vec2,
        radius: f32,
        stops: Vec<GradientStop>,
    },
    Sweep {
        center: Vec2,
        start_angle: f32,
        end_angle: f32,
        stops: Vec<GradientStop>,
    },
}

impl Gradient {
    pub fn stops(&self) -> &[GradientStop] {
        match self {
            Gradient::Linear { stops, .. }
            | Gradient::Radial { stops, .. }
            | Gradient::Sweep { stops, .. } => stops,
        }
    }

    pub(crate) fn stops_mut(&mut self) -> &mut [GradientStop] {
        match self {
            Gradient::Linear { stops, .. }
            | Gradient::Radial { stops, .. }
            | Gradient::Sweep { stops, .. } => stops,
        }
    }

    /// Same variant, same stop count, identical offsets.
    pub(crate) fn topologically_compatible(&self, other: &Self) -> bool {
        let stops = self.stops();
        let other_stops = other.stops();
        let same_variant = matches!(
            (self, other),
            (Gradient::Linear { .. }, Gradient::Linear { .. })
                | (Gradient::Radial { .. }, Gradient::Radial { .. })
                | (Gradient::Sweep { .. }, Gradient::Sweep { .. })
        );
        same_variant
            && stops.len() == other_stops.len()
            && stops
                .iter()
                .zip(other_stops)
                .all(|(a, b)| a.offset == b.offset)
    }

    pub(crate) fn lerp_f64(&self, other: &Self, t: f64) -> Option<Self> {
        if !self.topologically_compatible(other) {
            return None;
        }
        let stops: Vec<GradientStop> = self
            .stops()
            .iter()
            .zip(other.stops())
            .map(|(a, b)| GradientStop {
                offset: a.offset,
                color: a.color.lerp_f64(b.color, t),
            })
            .collect();
        Some(match (self, other) {
            (
                Gradient::Linear {
                    start: s1, end: e1, ..
                },
                Gradient::Linear {
                    start: s2, end: e2, ..
                },
            ) => Gradient::Linear {
                start: s1.lerp_f64(*s2, t),
                end: e1.lerp_f64(*e2, t),
                stops,
            },
            (
                Gradient::Radial {
                    center: c1,
                    radius: r1,
                    ..
                },
                Gradient::Radial {
                    center: c2,
                    radius: r2,
                    ..
                },
            ) => Gradient::Radial {
                center: c1.lerp_f64(*c2, t),
                radius: (f64::from(*r1) + (f64::from(*r2) - f64::from(*r1)) * t) as f32,
                stops,
            },
            (
                Gradient::Sweep {
                    center: c1,
                    start_angle: a1,
                    end_angle: e1,
                    ..
                },
                Gradient::Sweep {
                    center: c2,
                    start_angle: a2,
                    end_angle: e2,
                    ..
                },
            ) => Gradient::Sweep {
                center: c1.lerp_f64(*c2, t),
                start_angle: (f64::from(*a1) + (f64::from(*a2) - f64::from(*a1)) * t) as f32,
                end_angle: (f64::from(*e1) + (f64::from(*e2) - f64::from(*e1)) * t) as f32,
                stops,
            },
            _ => return None,
        })
    }

    pub(crate) fn is_finite(&self) -> bool {
        let geometry_ok = match self {
            Gradient::Linear { start, end, .. } => start.is_finite() && end.is_finite(),
            Gradient::Radial { center, radius, .. } => center.is_finite() && radius.is_finite(),
            Gradient::Sweep {
                center,
                start_angle,
                end_angle,
                ..
            } => center.is_finite() && start_angle.is_finite() && end_angle.is_finite(),
        };
        geometry_ok
            && self
                .stops()
                .iter()
                .all(|s| s.offset.is_finite() && s.color.is_finite())
    }
}

/// The closed value set a keyframe can hold.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AnimValue {
    Number(f32),
    Vec2(Vec2),
    Color(Color),
    Path(Path),
    Gradient(Gradient),
    Rect(Rect),
}

impl AnimValue {
    /// Interpolate toward `other` at eased `t` (unclamped -- easing
    /// overshoot extrapolates; the evaluator clamps bounded
    /// properties afterwards). Returns `None` on type mismatch or
    /// incompatible path topology. In a validated animation the
    /// mismatch cases are unreachable for non-path tracks.
    pub fn lerp(&self, other: &Self, t: f64) -> Option<Self> {
        match (self, other) {
            (AnimValue::Number(a), AnimValue::Number(b)) => Some(AnimValue::Number(
                (f64::from(*a) + (f64::from(*b) - f64::from(*a)) * t) as f32,
            )),
            (AnimValue::Vec2(a), AnimValue::Vec2(b)) => Some(AnimValue::Vec2(a.lerp_f64(*b, t))),
            (AnimValue::Color(a), AnimValue::Color(b)) => Some(AnimValue::Color(a.lerp_f64(*b, t))),
            (AnimValue::Path(a), AnimValue::Path(b)) => {
                if !paths_compatible(a, b) {
                    return None;
                }
                let mut commands = Vec::with_capacity(a.commands.len());
                for (x, y) in a.commands.iter().zip(&b.commands) {
                    commands.push(x.lerp_f64(*y, t)?);
                }
                Some(AnimValue::Path(Path { commands }))
            }
            (AnimValue::Gradient(a), AnimValue::Gradient(b)) => {
                a.lerp_f64(b, t).map(AnimValue::Gradient)
            }
            (AnimValue::Rect(a), AnimValue::Rect(b)) => Some(AnimValue::Rect(Rect {
                x: (f64::from(a.x) + (f64::from(b.x) - f64::from(a.x)) * t) as f32,
                y: (f64::from(a.y) + (f64::from(b.y) - f64::from(a.y)) * t) as f32,
                width: (f64::from(a.width) + (f64::from(b.width) - f64::from(a.width)) * t) as f32,
                height: (f64::from(a.height) + (f64::from(b.height) - f64::from(a.height)) * t)
                    as f32,
            })),
            _ => None,
        }
    }

    pub(crate) fn is_finite(&self) -> bool {
        match self {
            AnimValue::Number(v) => v.is_finite(),
            AnimValue::Vec2(v) => v.is_finite(),
            AnimValue::Color(c) => c.is_finite(),
            AnimValue::Path(p) => p.is_finite(),
            AnimValue::Gradient(g) => g.is_finite(),
            AnimValue::Rect(r) => r.is_finite(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Path {
        let p = |x: f32, y: f32| Point::new(x, y);
        Path::new(alloc::vec![
            PathCommand::MoveTo(p(0.0, 0.0)),
            PathCommand::LineTo(p(10.0, 0.0)),
            PathCommand::LineTo(p(10.0, 10.0)),
            PathCommand::LineTo(p(0.0, 10.0)),
            PathCommand::Close,
        ])
    }

    #[test]
    fn paths_compatible_requires_same_topology() {
        let a = square();
        let mut b = square();
        b.commands[1] = PathCommand::CubicTo {
            control1: Point::new(1.0, 1.0),
            control2: Point::new(2.0, 2.0),
            end: Point::new(10.0, 0.0),
        };
        assert!(paths_compatible(&a, &square()));
        assert!(!paths_compatible(&a, &b), "kind mismatch");
        assert!(
            !paths_compatible(&a, &Path::new(alloc::vec![])),
            "count mismatch"
        );
    }

    #[test]
    fn path_lerp_interpolates_coordinates() {
        let mut big = square();
        for cmd in &mut big.commands {
            if let PathCommand::LineTo(p) | PathCommand::MoveTo(p) = cmd {
                p.x *= 2.0;
                p.y *= 2.0;
            }
        }
        let mid = AnimValue::Path(square())
            .lerp(&AnimValue::Path(big), 0.5)
            .unwrap();
        assert_eq!(
            mid,
            AnimValue::Path(Path::new(alloc::vec![
                PathCommand::MoveTo(Point::new(0.0, 0.0)),
                PathCommand::LineTo(Point::new(15.0, 0.0)),
                PathCommand::LineTo(Point::new(15.0, 15.0)),
                PathCommand::LineTo(Point::new(0.0, 15.0)),
                PathCommand::Close,
            ]))
        );
    }

    #[test]
    fn dash_validation_matches_core_rules() {
        assert!(DashPattern {
            segments: alloc::vec![4.0, 2.0],
            offset: 0.0
        }
        .is_valid());
        assert!(!DashPattern {
            segments: alloc::vec![0.0, 0.0],
            offset: 0.0
        }
        .is_valid());
        assert!(!DashPattern {
            segments: alloc::vec![-1.0],
            offset: 0.0
        }
        .is_valid());
        assert!(!DashPattern {
            segments: alloc::vec![],
            offset: 0.0
        }
        .is_valid());
    }
}
