//! Deterministic, format-independent animation IR for bitras.
//!
//! The crate is `no_std + alloc` with zero default dependencies. It
//! knows nothing about Lottie files, windowing, or GPUs: an
//! [`Animation`] (scene graph + keyframe tracks) is validated once
//! into a [`ValidatedAnimation`], then an [`Evaluator`] samples it
//! at any time `t` into a flat [`EvaluatedScene`] indexed by node id.
//! The deterministic contract is `evaluate(t)` on the same platform
//! and binary (see crate docs in `evaluator`); the [`AnimationPlayer`]
//! is a convenience clock on top of it.
//!
//! # Example
//!
//! Build a one-node animation, validate it, and sample it:
//!
//! ```
//! use bitras_animation::{
//!     Animation, NodeId, NodeKind, Scene, SceneNode, Time, ValidatedAnimation,
//! };
//!
//! let scene = Scene {
//!     nodes: vec![SceneNode::new(NodeId(0), NodeKind::Group)],
//! };
//! let animation = Animation {
//!     duration: Time::from_seconds(1.0),
//!     frame_rate: 60.0,
//!     scene,
//!     tracks: Vec::new(),
//! };
//! let validated = ValidatedAnimation::try_from(animation).unwrap();
//! let mut evaluator = validated.evaluator();
//! let evaluated = evaluator.evaluate(Time::ZERO).clone();
//! assert_eq!(evaluated.states.len(), 1);
//! assert_eq!(validated.duration(), Time::from_seconds(1.0));
//! ```
#![no_std]

extern crate alloc;

pub mod animation;
pub mod authoring;
pub mod easing;
pub mod evaluator;
pub mod keyframe;
pub mod math;
pub mod player;
pub mod scene;
pub mod time;
pub mod value;

pub use animation::{Animation, Property, Track, ValidatedAnimation, ValidationError};
pub use authoring::{BakeError, SpringBake, SpringDriver, SpringDriver2, SpringParams};
pub use easing::Interpolation;
pub use evaluator::{
    EvaluatedScene, Evaluator, MixError, MixMode, Mixer, NodeOverrides, NodeState, PathBufferRange,
};
pub use keyframe::{find_segment, Keyframe};
pub use math::{Color, Matrix2D, Rect, Transform, Vec2};
pub use player::{AnimationPlayer, PlaybackState};
pub use scene::{AssetId, FontRef, NodeId, NodeKind, Scene, SceneNode};
pub use time::Time;
pub use value::{
    paths_compatible, AnimValue, DashPattern, Gradient, GradientStop, Path, PathCommand, Point,
    StrokeStyle,
};
