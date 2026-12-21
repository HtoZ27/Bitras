//! Shared leaf value types for the BITRAS workspace (F-210, eval D-45).
//!
//! `bitras-core` is zero-dependency by design and `bitras-animation`
//! is a dependency-light deterministic IR; both need the same plain
//! [`Color`] and [`Rect`] values. Defining them once here (the
//! peniko/kurbo-style leaf crate both depend on) removes the copies
//! that used to live in `core/src/color.rs`, `core/src/geometry.rs`
//! and `animation/src/math.rs`, and the boundary conversions between
//! two distinct `Color` structs. All existing paths stay valid:
//! core re-exports these as `bitras_core::color::Color` /
//! `bitras_core::geometry::Rect`, animation as `crate::math::{Color, Rect}`.

pub mod color;
pub mod dither;
pub mod geometry;
pub mod text;

pub use color::Color;
pub use geometry::Rect;
pub use text::EllipsizeMode;
