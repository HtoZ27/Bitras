//! Animation time: seconds in an `f64`.
//!
//! Wall-clock `f32` elsewhere in the engine (background `Frame`)
//! loses precision over long-running animations; the IR keeps time
//! in `f64` and converts only at the sampling boundary. Fineness is
//! enforced by validation; the evaluator additionally sanitizes
//! arbitrary input times (NaN -> 0, clamp to duration).

/// A moment in seconds on an animation's timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Time(pub f64);

impl Time {
    /// The start of the timeline.
    pub const ZERO: Self = Self(0.0);

    /// Wrap a raw second count.
    pub fn from_seconds(seconds: f64) -> Self {
        Self(seconds)
    }

    /// The raw second count.
    pub fn seconds(self) -> f64 {
        self.0
    }

    /// True when the value is neither NaN nor infinite.
    pub fn is_finite(self) -> bool {
        self.0.is_finite()
    }

    /// The later of two moments (`f64::max` semantics: a NaN side
    /// loses to the finite one).
    pub fn max(self, other: Self) -> Self {
        Self(self.0.max(other.0))
    }

    /// Clamp into `[min, max]`. Panics when `min > max` or a bound
    /// is NaN, exactly like `f64::clamp`; callers that accept raw
    /// input sanitize first (the evaluator does).
    pub fn clamp(self, min: Self, max: Self) -> Self {
        Self(self.0.clamp(min.0, max.0))
    }
}
