//! Animation data, property tracks, and one-time validation.
//!
//! [`Animation`] is raw, untrusted data. [`ValidatedAnimation`]
//! can only be built through `TryFrom`, which runs the full check
//! suite once (structure, domains, easing handles, kind/property
//! matrix) -- evaluation afterwards never re-validates.

use alloc::vec::Vec;
use core::fmt;

use crate::keyframe::{find_segment, Keyframe};
use crate::scene::{validate_scene, NodeId, NodeKind, Scene};
use crate::time::Time;
use crate::value::{paths_compatible, AnimValue};

/// An animatable property of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Property {
    Position,
    Anchor,
    Scale,
    Rotation,
    Opacity,
    FillColor,
    StrokeColor,
    StrokeWidth,
    Path,
    FillGradient,
    /// Gradient stroke (F-232, eval D-43).
    StrokeGradient,
    ClipRect,
    /// Shear amount, radians (Lottie `sk`).
    Skew,
    /// Shear axis, radians (Lottie `sa`).
    SkewAxis,
    /// Visibility flag (0/1 number; hold-stepped by convention).
    /// Effective visibility accumulates down the hierarchy.
    Visible,
    /// Animated mask geometry (F-262, eval D-43; additive masks
    /// only at the compiler level for now).
    MaskPath,
    /// Layer blur radius in px (F-266, eval D-43; own value only,
    /// never accumulated down the hierarchy).
    Blur,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    Number,
    Vec2,
    Color,
    Path,
    Gradient,
    Rect,
}

impl Property {
    fn expected(self) -> ValueKind {
        match self {
            Property::Position | Property::Anchor | Property::Scale => ValueKind::Vec2,
            Property::Rotation
            | Property::Opacity
            | Property::StrokeWidth
            | Property::Visible
            | Property::Blur
            | Property::Skew
            | Property::SkewAxis => ValueKind::Number,
            Property::FillColor | Property::StrokeColor => ValueKind::Color,
            Property::Path => ValueKind::Path,
            Property::MaskPath => ValueKind::Path,
            Property::FillGradient | Property::StrokeGradient => ValueKind::Gradient,
            Property::ClipRect => ValueKind::Rect,
        }
    }

    /// Frozen kindxproperty matrix (plan sec.16.4): transforms and
    /// opacity apply everywhere; paint properties only on shapes.
    pub fn applies_to(self, kind: &NodeKind) -> bool {
        match self {
            Property::FillColor
            | Property::StrokeColor
            | Property::StrokeWidth
            | Property::Path
            | Property::FillGradient
            | Property::StrokeGradient => matches!(kind, NodeKind::Shape { .. }),
            Property::ClipRect => matches!(
                kind,
                NodeKind::Shape { .. } | NodeKind::Image { .. } | NodeKind::Text { .. }
            ),
            _ => true,
        }
    }

    fn tag(self) -> u8 {
        match self {
            Property::Position => 0,
            Property::Anchor => 1,
            Property::Scale => 2,
            Property::Rotation => 3,
            Property::Opacity => 4,
            Property::FillColor => 5,
            Property::StrokeColor => 6,
            Property::StrokeWidth => 7,
            Property::Path => 8,
            Property::FillGradient => 9,
            Property::StrokeGradient => 13,
            Property::ClipRect => 10,
            Property::Skew => 11,
            Property::SkewAxis => 12,
            Property::Visible => 14,
            Property::MaskPath => 15,
            Property::Blur => 16,
        }
    }
}

/// A keyframe track bound to one node's one property.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Track {
    pub node: NodeId,
    pub property: Property,
    pub keyframes: Vec<Keyframe>,
}

impl Track {
    pub fn new(node: NodeId, property: Property, keyframes: Vec<Keyframe>) -> Self {
        Self {
            node,
            property,
            keyframes,
        }
    }

    /// Sample the track at `time`. Before the first keyframe the
    /// first value holds; at/after the last, the last value holds.
    /// Returns `None` only for an empty track, or (impossible in a
    /// validated animation) a value-type mismatch mid-lerp.
    pub fn sample(&self, time: Time) -> Option<AnimValue> {
        let frames = &self.keyframes;
        let first = frames.first()?;
        if time <= first.time {
            return Some(first.value.clone());
        }
        let last = frames.last().expect("non-empty checked above");
        if time >= last.time {
            return Some(last.value.clone());
        }
        let seg = find_segment(frames, time)?;
        let a = &frames[seg];
        let b = &frames[seg + 1];
        let raw = (time.0 - a.time.0) / (b.time.0 - a.time.0);
        let eased = a.interpolation.sample(raw);
        a.value.lerp(&b.value, eased)
    }

    /// Sample a Path track directly into `out` (appended), for the
    /// evaluator's preallocated path buffer. Returns false when the
    /// segment cannot interpolate (incompatible topology -- which
    /// validation rejects, so unreachable for validated tracks).
    pub fn sample_path_into(&self, time: Time, out: &mut Vec<crate::value::PathCommand>) -> bool {
        fn path_of(v: &AnimValue) -> Option<&crate::value::Path> {
            match v {
                AnimValue::Path(p) => Some(p),
                _ => None,
            }
        }
        let frames = &self.keyframes;
        let Some(first) = frames.first() else {
            return false;
        };
        let Some(first_path) = path_of(&first.value) else {
            return false;
        };
        if time <= first.time {
            out.extend(first_path.commands.iter().copied());
            return true;
        }
        let last = frames.last().expect("non-empty checked above");
        let Some(last_path) = path_of(&last.value) else {
            return false;
        };
        if time >= last.time {
            out.extend(last_path.commands.iter().copied());
            return true;
        }
        let Some(seg) = find_segment(frames, time) else {
            return false;
        };
        let (a, b) = (&frames[seg], &frames[seg + 1]);
        let (Some(pa), Some(pb)) = (path_of(&a.value), path_of(&b.value)) else {
            return false;
        };
        if !paths_compatible(pa, pb) {
            return false;
        }
        let raw = (time.0 - a.time.0) / (b.time.0 - a.time.0);
        let eased = a.interpolation.sample(raw);
        for (x, y) in pa.commands.iter().zip(&pb.commands) {
            match x.lerp_f64(*y, eased) {
                Some(cmd) => out.push(cmd),
                None => return false,
            }
        }
        true
    }
}

/// Raw animation: duration, source frame rate (metadata only in
/// v0.1 -- evaluation is continuous-time; the field records where
/// the data came from, e.g. a Lottie file), scene, and tracks.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Animation {
    pub duration: Time,
    pub frame_rate: f32,
    pub scene: Scene,
    pub tracks: Vec<Track>,
}

/// An [`Animation`] that passed the full validation suite.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidatedAnimation {
    animation: Animation,
}

impl ValidatedAnimation {
    pub fn scene(&self) -> &Scene {
        &self.animation.scene
    }

    pub fn tracks(&self) -> &[Track] {
        &self.animation.tracks
    }

    pub fn duration(&self) -> Time {
        self.animation.duration
    }

    /// Source frame rate (metadata; unused by evaluation).
    pub fn frame_rate(&self) -> f32 {
        self.animation.frame_rate
    }

    /// Unwrap back into raw (unvalidated) data.
    pub fn into_animation(self) -> Animation {
        self.animation
    }
}

impl TryFrom<Animation> for ValidatedAnimation {
    type Error = ValidationError;

    fn try_from(animation: Animation) -> Result<Self, Self::Error> {
        validate_animation(&animation)?;
        Ok(Self { animation })
    }
}

/// Every way validation can reject an animation. Variants carry
/// the offending node id where one applies.
#[derive(Clone, Debug, PartialEq)]
pub enum ValidationError {
    NonFiniteDuration,
    NegativeDuration,
    InvalidFrameRate,
    DuplicateNodeId(NodeId),
    NonDenseNodeIds,
    UnknownParent(NodeId),
    SelfParent(NodeId),
    HierarchyCycle(NodeId),
    HierarchyTooDeep(NodeId),
    InvalidOpacity(NodeId),
    NonFiniteNodeValue(NodeId),
    InvalidStrokeWidth(NodeId),
    InvalidDash(NodeId),
    InvalidRect(NodeId),
    InvalidTextSize(NodeId),
    UnknownNode(NodeId),
    EmptyTrack(NodeId),
    DuplicateTrack(NodeId),
    PropertyNotOnKind(NodeId),
    TopologyIncompatible(NodeId),
    InvalidGroupClip(NodeId),
    InvalidBlur(NodeId),
    NonIncreasingKeyframeTimes(NodeId),
    KeyframeOutsideDuration(NodeId),
    ValueTypeMismatch(NodeId),
    NonFiniteKeyframeValue(NodeId),
    ValueOutOfDomain(NodeId),
    InvalidEasingHandles(NodeId),
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValidationError::NonFiniteDuration => write!(f, "duration is not finite"),
            ValidationError::NegativeDuration => write!(f, "duration is negative"),
            ValidationError::InvalidFrameRate => write!(f, "frame_rate must be finite and > 0"),
            ValidationError::DuplicateNodeId(id) => write!(f, "duplicate node id {}", id.0),
            ValidationError::NonDenseNodeIds => {
                write!(f, "node ids must be a dense permutation of 0..n")
            }
            ValidationError::UnknownParent(id) => write!(f, "unknown parent id {}", id.0),
            ValidationError::SelfParent(id) => write!(f, "node {} is its own parent", id.0),
            ValidationError::HierarchyCycle(id) => write!(f, "parent cycle through node {}", id.0),
            ValidationError::HierarchyTooDeep(id) => {
                write!(f, "hierarchy deeper than 1024 at node {}", id.0)
            }
            ValidationError::InvalidOpacity(id) => {
                write!(f, "node {} opacity outside [0, 1]", id.0)
            }
            ValidationError::NonFiniteNodeValue(id) => {
                write!(f, "node {} holds a non-finite value", id.0)
            }
            ValidationError::InvalidStrokeWidth(id) => {
                write!(f, "node {} stroke width must be finite and >= 0", id.0)
            }
            ValidationError::InvalidDash(id) => {
                write!(f, "node {} has an invalid dash pattern", id.0)
            }
            ValidationError::InvalidRect(id) => write!(f, "node {} has an invalid rect", id.0),
            ValidationError::InvalidTextSize(id) => {
                write!(f, "node {} font size must be finite and > 0", id.0)
            }
            ValidationError::UnknownNode(id) => write!(f, "track targets unknown node {}", id.0),
            ValidationError::EmptyTrack(id) => write!(f, "track on node {} has no keyframes", id.0),
            ValidationError::DuplicateTrack(id) => {
                write!(f, "duplicate track for node {}", id.0)
            }
            ValidationError::PropertyNotOnKind(id) => {
                write!(f, "property does not apply to node {} kind", id.0)
            }
            ValidationError::TopologyIncompatible(id) => {
                write!(f, "incompatible keyframe topology on node {}", id.0)
            }
            ValidationError::InvalidBlur(id) => {
                write!(f, "node {} blur radius must be finite and >= 0", id.0)
            }
            ValidationError::InvalidGroupClip(id) => {
                write!(f, "group node {} cannot carry a clip", id.0)
            }
            ValidationError::NonIncreasingKeyframeTimes(id) => {
                write!(
                    f,
                    "keyframe times on node {} are not strictly increasing",
                    id.0
                )
            }
            ValidationError::KeyframeOutsideDuration(id) => {
                write!(f, "keyframe time outside [0, duration] on node {}", id.0)
            }
            ValidationError::ValueTypeMismatch(id) => {
                write!(f, "keyframe value type mismatch on node {}", id.0)
            }
            ValidationError::NonFiniteKeyframeValue(id) => {
                write!(f, "non-finite keyframe value on node {}", id.0)
            }
            ValidationError::ValueOutOfDomain(id) => {
                write!(f, "keyframe value outside its domain on node {}", id.0)
            }
            ValidationError::InvalidEasingHandles(id) => {
                write!(f, "invalid easing handles on node {}", id.0)
            }
        }
    }
}

impl core::error::Error for ValidationError {}

pub(crate) fn gradient_value_valid(g: &crate::value::Gradient) -> bool {
    use crate::value::Gradient;
    let stops = g.stops();
    if stops.is_empty() {
        return false;
    }
    let mut prev: Option<f32> = None;
    for s in stops {
        if !(0.0..=1.0).contains(&s.offset) || !s.color.in_unit_domain() {
            return false;
        }
        if prev.is_some_and(|p| s.offset < p) {
            return false;
        }
        prev = Some(s.offset);
    }
    match g {
        Gradient::Linear { start, end, .. } => start.is_finite() && end.is_finite(),
        Gradient::Radial { center, radius, .. } => {
            center.is_finite() && radius.is_finite() && *radius >= 0.0
        }
        Gradient::Sweep {
            center,
            start_angle,
            end_angle,
            ..
        } => {
            center.is_finite()
                && start_angle.is_finite()
                && end_angle.is_finite()
                && end_angle > start_angle
        }
    }
}

fn validate_animation(anim: &Animation) -> Result<(), ValidationError> {
    if !anim.duration.is_finite() {
        return Err(ValidationError::NonFiniteDuration);
    }
    if anim.duration.0 < 0.0 {
        return Err(ValidationError::NegativeDuration);
    }
    if !anim.frame_rate.is_finite() || anim.frame_rate <= 0.0 {
        return Err(ValidationError::InvalidFrameRate);
    }
    validate_scene(&anim.scene)?;

    let mut seen_pairs: Vec<(u32, u8)> = Vec::new();
    for track in &anim.tracks {
        let node = anim
            .scene
            .node(track.node)
            .ok_or(ValidationError::UnknownNode(track.node))?;
        if !track.property.applies_to(&node.kind) {
            return Err(ValidationError::PropertyNotOnKind(track.node));
        }
        let pair = (track.node.0, track.property.tag());
        if seen_pairs.contains(&pair) {
            return Err(ValidationError::DuplicateTrack(track.node));
        }
        seen_pairs.push(pair);

        if track.keyframes.is_empty() {
            return Err(ValidationError::EmptyTrack(track.node));
        }
        let mut prev: Option<Time> = None;
        let mut prev_value: Option<&AnimValue> = None;
        for kf in &track.keyframes {
            if !kf.time.is_finite() || kf.time.0 < 0.0 || kf.time > anim.duration {
                return Err(ValidationError::KeyframeOutsideDuration(track.node));
            }
            if prev.is_some_and(|p| kf.time <= p) {
                return Err(ValidationError::NonIncreasingKeyframeTimes(track.node));
            }
            prev = Some(kf.time);
            validate_value(track, kf)?;
            if let Some(pv) = prev_value {
                let bad = match (pv, &kf.value) {
                    (AnimValue::Path(a), AnimValue::Path(b)) => !paths_compatible(a, b),
                    (AnimValue::Gradient(a), AnimValue::Gradient(b)) => {
                        !a.topologically_compatible(b)
                    }
                    _ => false,
                };
                if bad {
                    return Err(ValidationError::TopologyIncompatible(track.node));
                }
            }
            prev_value = Some(&kf.value);
            if !kf.interpolation.handles_valid() {
                return Err(ValidationError::InvalidEasingHandles(track.node));
            }
        }
    }
    Ok(())
}

fn validate_value(track: &Track, kf: &Keyframe) -> Result<(), ValidationError> {
    let node = track.node;
    let type_ok = matches!(
        (track.property.expected(), &kf.value),
        (ValueKind::Number, AnimValue::Number(_))
            | (ValueKind::Vec2, AnimValue::Vec2(_))
            | (ValueKind::Color, AnimValue::Color(_))
            | (ValueKind::Path, AnimValue::Path(_))
            | (ValueKind::Gradient, AnimValue::Gradient(_))
            | (ValueKind::Rect, AnimValue::Rect(_))
    );
    if !type_ok {
        return Err(ValidationError::ValueTypeMismatch(node));
    }
    if !kf.value.is_finite() {
        return Err(ValidationError::NonFiniteKeyframeValue(node));
    }
    let in_domain = match (track.property, &kf.value) {
        (Property::Opacity, AnimValue::Number(v)) => (0.0..=1.0).contains(v),
        (Property::Visible, AnimValue::Number(v)) => *v == 0.0 || *v == 1.0,
        (Property::Blur, AnimValue::Number(v)) => *v >= 0.0,
        (Property::StrokeWidth, AnimValue::Number(v)) => *v >= 0.0,
        (Property::FillColor | Property::StrokeColor, AnimValue::Color(c)) => c.in_unit_domain(),
        (Property::ClipRect, AnimValue::Rect(r)) => r.width >= 0.0 && r.height >= 0.0,
        (Property::FillGradient | Property::StrokeGradient, AnimValue::Gradient(g)) => {
            gradient_value_valid(g)
        }
        _ => true,
    };
    if !in_domain {
        return Err(ValidationError::ValueOutOfDomain(node));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Color;
    use crate::math::Vec2;
    use crate::scene::SceneNode;
    use crate::value::AnimValue;
    use alloc::vec;

    fn two_nodes() -> Scene {
        let mut s = Scene::new();
        s.nodes.push(SceneNode::new(NodeId(0), NodeKind::Group));
        s.nodes.push(SceneNode::new(NodeId(1), NodeKind::Group));
        s
    }

    fn anim(scene: Scene, tracks: Vec<Track>) -> Animation {
        Animation {
            duration: Time::from_seconds(2.0),
            frame_rate: 30.0,
            scene,
            tracks,
        }
    }

    fn pos_track(node: u32, t: f64, v: f32) -> Track {
        Track::new(
            NodeId(node),
            Property::Position,
            alloc::vec![Keyframe::new(
                Time::from_seconds(t),
                AnimValue::Vec2(Vec2::new(v, 0.0)),
            )],
        )
    }

    #[test]
    fn rejects_non_dense_and_duplicate_ids() {
        let mut s = two_nodes();
        s.nodes[1].id = NodeId(7);
        assert_eq!(
            ValidatedAnimation::try_from(anim(s, vec![])),
            Err(ValidationError::NonDenseNodeIds)
        );
        let mut s = two_nodes();
        s.nodes[1].id = NodeId(0);
        assert_eq!(
            ValidatedAnimation::try_from(anim(s, vec![])),
            Err(ValidationError::DuplicateNodeId(NodeId(0)))
        );
    }

    #[test]
    fn rejects_cycle_and_unknown_parent() {
        let mut s = two_nodes();
        s.nodes[0].parent = Some(NodeId(1));
        s.nodes[1].parent = Some(NodeId(0));
        assert_eq!(
            ValidatedAnimation::try_from(anim(s, vec![])),
            Err(ValidationError::HierarchyCycle(NodeId(0)))
        );
        let mut s = two_nodes();
        s.nodes[1].parent = Some(NodeId(9));
        assert_eq!(
            ValidatedAnimation::try_from(anim(s, vec![])),
            Err(ValidationError::UnknownParent(NodeId(9)))
        );
    }

    /// #14: validate_scene must reject negative/non-finite blur, non-unit
    /// colors, non-finite masks and invalid stroke gradients.
    #[test]
    fn rejects_invalid_blur_masks_colors_and_stroke_gradient() {
        let mut s = two_nodes();
        s.nodes[0].blur = -1.0;
        assert_eq!(
            ValidatedAnimation::try_from(anim(s.clone(), vec![])),
            Err(ValidationError::InvalidBlur(NodeId(0)))
        );
        let mut s = two_nodes();
        s.nodes[0].blur = f32::NAN;
        assert_eq!(
            ValidatedAnimation::try_from(anim(s.clone(), vec![])),
            Err(ValidationError::InvalidBlur(NodeId(0)))
        );
        let mut s = two_nodes();
        s.nodes[0].mask_path = Some(crate::value::Path::new(vec![
            crate::value::PathCommand::MoveTo(crate::value::Point::new(f32::NAN, 0.0)),
        ]));
        assert_eq!(
            ValidatedAnimation::try_from(anim(s.clone(), vec![])),
            Err(ValidationError::NonFiniteNodeValue(NodeId(0)))
        );
        let mut s = two_nodes();
        s.nodes[0].mask_clips = vec![crate::value::Path::new(vec![
            crate::value::PathCommand::LineTo(crate::value::Point::new(0.0, f32::INFINITY)),
        ])];
        assert_eq!(
            ValidatedAnimation::try_from(anim(s.clone(), vec![])),
            Err(ValidationError::NonFiniteNodeValue(NodeId(0)))
        );
        let mut s = two_nodes();
        let gradient = crate::value::Gradient::Linear {
            start: Vec2::new(0.0, 0.0),
            end: Vec2::new(10.0, 0.0),
            stops: alloc::vec![crate::value::GradientStop {
                offset: 0.0,
                color: Color::rgba(2.0, 0.0, 0.0, 1.0),
            }],
        };
        s.nodes[1].kind = NodeKind::Shape {
            path: crate::value::Path::new(vec![]),
            fill: None,
            stroke: Some(crate::value::StrokeStyle {
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                width: 1.0,
                dash: None,
                gradient: Some(gradient),
            }),
        };
        assert_eq!(
            ValidatedAnimation::try_from(anim(s.clone(), vec![])),
            Err(ValidationError::NonFiniteNodeValue(NodeId(1)))
        );
        let mut s = two_nodes();
        s.nodes[1].kind = NodeKind::Shape {
            path: crate::value::Path::new(vec![]),
            fill: Some(Color::rgba(0.0, 0.0, 0.0, 0.5)),
            stroke: None,
        };
        assert!(
            ValidatedAnimation::try_from(anim(s, vec![])).is_ok(),
            "in-unit translucent fill is valid"
        );
    }

    #[test]
    fn rejects_duplicate_track_and_kind_mismatch() {
        let s = two_nodes();
        let dup = anim(
            s.clone(),
            alloc::vec![pos_track(1, 0.0, 0.0), pos_track(1, 1.0, 5.0)],
        );
        assert_eq!(
            ValidatedAnimation::try_from(dup),
            Err(ValidationError::DuplicateTrack(NodeId(1)))
        );
        let kind = Track::new(
            NodeId(1),
            Property::FillColor,
            alloc::vec![Keyframe::new(
                Time::ZERO,
                AnimValue::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            )],
        );
        assert_eq!(
            ValidatedAnimation::try_from(anim(s, alloc::vec![kind])),
            Err(ValidationError::PropertyNotOnKind(NodeId(1)))
        );
    }

    #[test]
    fn rejects_out_of_domain_and_incompatible_path() {
        let mut s = two_nodes();
        s.nodes[1].kind = NodeKind::Shape {
            path: crate::value::Path::new(vec![]),
            fill: None,
            stroke: None,
        };
        let opacity = Track::new(
            NodeId(1),
            Property::Opacity,
            alloc::vec![Keyframe::new(Time::ZERO, AnimValue::Number(2.0))],
        );
        assert_eq!(
            ValidatedAnimation::try_from(anim(s.clone(), alloc::vec![opacity])),
            Err(ValidationError::ValueOutOfDomain(NodeId(1)))
        );
        let one = AnimValue::Path(crate::value::Path::new(vec![]));
        let two = AnimValue::Path(crate::value::Path::new(alloc::vec![
            crate::value::PathCommand::Close
        ]));
        let path = Track::new(
            NodeId(1),
            Property::Path,
            alloc::vec![
                Keyframe::new(Time::ZERO, one),
                Keyframe::new(Time::from_seconds(1.0), two),
            ],
        );
        assert_eq!(
            ValidatedAnimation::try_from(anim(s.clone(), alloc::vec![path])),
            Err(ValidationError::TopologyIncompatible(NodeId(1)))
        );
        // A single-path track is valid in v0.2 (constant geometry source).
        let single = Track::new(
            NodeId(1),
            Property::Path,
            alloc::vec![Keyframe::new(
                Time::ZERO,
                AnimValue::Path(crate::value::Path::new(vec![])),
            )],
        );
        assert!(ValidatedAnimation::try_from(anim(s, alloc::vec![single])).is_ok());
    }

    #[test]
    fn valid_animation_passes_and_samples() {
        let s = two_nodes();
        let track = Track::new(
            NodeId(1),
            Property::Position,
            alloc::vec![
                Keyframe::new(
                    Time::from_seconds(0.0),
                    AnimValue::Vec2(Vec2::new(0.0, 0.0))
                ),
                Keyframe::new(
                    Time::from_seconds(2.0),
                    AnimValue::Vec2(Vec2::new(10.0, 0.0))
                ),
            ],
        );
        let validated = ValidatedAnimation::try_from(anim(s, alloc::vec![track])).unwrap();
        assert_eq!(
            validated.tracks()[0].sample(Time::from_seconds(1.0)),
            Some(AnimValue::Vec2(Vec2::new(5.0, 0.0)))
        );
        assert_eq!(
            validated.tracks()[0].sample(Time::from_seconds(-5.0)),
            Some(AnimValue::Vec2(Vec2::new(0.0, 0.0)))
        );
    }
}
