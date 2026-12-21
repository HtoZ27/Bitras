//! Keyframes and binary-search segment lookup.
//!
//! Duplicate times are *rejected by validation* (strictly
//! increasing times); a hold is expressed with
//! [`Interpolation::Hold`](crate::easing::Interpolation::Hold), so
//! the sampling denominator can never be zero at runtime.

use crate::easing::Interpolation;
use crate::time::Time;
use crate::value::AnimValue;

/// One keyframe: a value at a time, plus how to leave it toward
/// the next keyframe.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Keyframe {
    pub time: Time,
    pub value: AnimValue,
    pub interpolation: Interpolation,
}

impl Keyframe {
    /// A keyframe with linear outgoing interpolation.
    pub fn new(time: Time, value: AnimValue) -> Self {
        Self {
            time,
            value,
            interpolation: Interpolation::Linear,
        }
    }

    pub fn with_interpolation(time: Time, value: AnimValue, interpolation: Interpolation) -> Self {
        Self {
            time,
            value,
            interpolation,
        }
    }
}

/// Index of the segment containing `time`: the last frame at or
/// before it, clamped to the final segment. `None` with fewer
/// than two frames (single-frame tracks sample as constant).
pub fn find_segment(frames: &[Keyframe], time: Time) -> Option<usize> {
    if frames.len() < 2 {
        return None;
    }
    let index = frames.partition_point(|f| f.time <= time);
    Some(index.saturating_sub(1).min(frames.len() - 2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::AnimValue;

    fn frames() -> alloc::vec::Vec<Keyframe> {
        alloc::vec![
            Keyframe::new(Time::from_seconds(0.0), AnimValue::Number(0.0)),
            Keyframe::new(Time::from_seconds(1.0), AnimValue::Number(1.0)),
            Keyframe::new(Time::from_seconds(2.0), AnimValue::Number(2.0)),
        ]
    }

    #[test]
    fn find_segment_boundaries() {
        let f = frames();
        assert_eq!(find_segment(&f, Time::from_seconds(-1.0)), Some(0));
        assert_eq!(find_segment(&f, Time::from_seconds(0.0)), Some(0));
        assert_eq!(find_segment(&f, Time::from_seconds(0.5)), Some(0));
        assert_eq!(find_segment(&f, Time::from_seconds(1.0)), Some(1));
        assert_eq!(find_segment(&f, Time::from_seconds(1.99)), Some(1));
        assert_eq!(find_segment(&f, Time::from_seconds(2.0)), Some(1));
        assert_eq!(find_segment(&f, Time::from_seconds(99.0)), Some(1));
        assert_eq!(find_segment(&f[..1], Time::ZERO), None);
        assert_eq!(find_segment(&[], Time::ZERO), None);
    }
}
