//! Authoring-time curve generation (plan sec.19.2).
//!
//! Springs are deliberately NOT an IR interpolation kind: surveyed
//! implementations keep interactive springs in stateful drivers,
//! and authored timelines bake them. This module bakes a spring
//! response into ordinary linear keyframes at authoring time, so
//! the runtime stays a pure function of time. The bake is fully
//! deterministic: classic RK4 with a fixed 480 Hz step over a step
//! count derived only from the duration, then recursive midpoint
//! subdivision until the dense curve deviates from each segment
//! chord by at most `epsilon`. No `exp`/`sin`/`cos`, no libm, no
//! host dependence beyond IEEE f64 arithmetic.

use alloc::vec::Vec;
use core::fmt;

use crate::animation::{Property, Track};
use crate::keyframe::Keyframe;
use crate::math::Vec2;
use crate::scene::NodeId;
use crate::time::Time;
use crate::value::AnimValue;

/// Physical spring parameters: x'' = (-k(x - target) - c x') / m.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringParams {
    pub stiffness: f64,
    pub damping: f64,
    pub mass: f64,
}

impl SpringParams {
    pub const fn new(stiffness: f64, damping: f64, mass: f64) -> Self {
        Self {
            stiffness,
            damping,
            mass,
        }
    }

    /// Perceptual spring (SwiftUI `Spring(duration:bounce:)` /
    /// Flutter `SpringDescription.withDurationAndBounce` tuning):
    /// `duration` is the undamped period in seconds and `bounce`
    ///  in  (-1, 1) trades overshoot for sluggishness -- 0 is critically
    /// damped, > 0 underdamped (overshoots), < 0 overdamped. Maps to
    /// unit mass with omega = 2pi/duration, k = omega^2, damping ratio
    /// zeta = 1 - bounce for bounce >= 0 and zeta = 1/(1 + bounce) for
    /// bounce < 0, c = 2zetaomega (the same mapping Rune's motion crate
    /// uses, so tuned values port between the two).
    pub fn from_duration_bounce(duration: f64, bounce: f64) -> Result<Self, BakeError> {
        if !duration.is_finite() || !(1e-6..1e4).contains(&duration) {
            return Err(BakeError::InvalidDuration);
        }
        if !bounce.is_finite() || bounce <= -1.0 || bounce >= 1.0 {
            return Err(BakeError::InvalidBounce);
        }
        let omega = core::f64::consts::TAU / duration;
        let zeta = if bounce >= 0.0 {
            1.0 - bounce
        } else {
            1.0 / (1.0 + bounce)
        };
        Self::new(omega * omega, 2.0 * zeta * omega, 1.0).validate()
    }

    fn validate(self) -> Result<Self, BakeError> {
        if !self.stiffness.is_finite() || self.stiffness <= 0.0 {
            return Err(BakeError::InvalidStiffness);
        }
        if !self.damping.is_finite() || self.damping < 0.0 {
            return Err(BakeError::InvalidDamping);
        }
        if !self.mass.is_finite() || self.mass <= 0.0 {
            return Err(BakeError::InvalidMass);
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BakeError {
    InvalidStiffness,
    InvalidDamping,
    InvalidMass,
    InvalidDuration,
    InvalidEpsilon,
    InvalidProperty,
    TooManySegments,
    /// The dense response has not settled to the target within
    /// epsilon by `duration`; forcing the endpoint would silently
    /// break the epsilon guarantee, so the bake refuses instead.
    NotSettled,
    /// Non-finite initial/target value for a driver.
    InvalidValue,
    /// Bounce outside (-1, 1) for a perceptual duration/bounce spring.
    InvalidBounce,
}

impl fmt::Display for BakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            BakeError::InvalidStiffness => "spring stiffness must be finite and > 0",
            BakeError::InvalidDamping => "spring damping must be finite and >= 0",
            BakeError::InvalidMass => "spring mass must be finite and > 0",
            BakeError::InvalidDuration => "spring duration must be finite and > 0",
            BakeError::InvalidEpsilon => "bake epsilon must be finite and > 0",
            BakeError::InvalidProperty => "property does not match the baked value kind",
            BakeError::TooManySegments => "spring bake exceeded the segment cap",
            BakeError::NotSettled => "spring has not settled within epsilon by the duration",
            BakeError::InvalidValue => "spring value must be finite",
            BakeError::InvalidBounce => "spring bounce must be finite and in (-1, 1)",
        };
        f.write_str(msg)
    }
}

/// Dense RK4 integration rate for the bake grid.
const BAKE_HZ: f64 = 480.0;
/// Hard cap on emitted segments (guards pathological parameters).
const MAX_SEGMENTS: usize = 4096;
/// Hard cap on the dense grid (2 minutes at BAKE_HZ).
const MAX_STEPS: usize = 57_600;

fn accel(params: SpringParams, x: f64, v: f64, target: f64) -> f64 {
    (-params.stiffness * (x - target) - params.damping * v) / params.mass
}

fn rk4_step(params: SpringParams, x: f64, v: f64, target: f64, h: f64) -> (f64, f64) {
    let k1x = v;
    let k1v = accel(params, x, v, target);
    let k2x = v + 0.5 * h * k1v;
    let k2v = accel(params, x + 0.5 * h * k1x, v + 0.5 * h * k1v, target);
    let k3x = v + 0.5 * h * k2v;
    let k3v = accel(params, x + 0.5 * h * k2x, v + 0.5 * h * k2v, target);
    let k4x = v + h * k3v;
    let k4v = accel(params, x + h * k3x, v + h * k3v, target);
    (
        x + h * (k1x + 2.0 * k2x + 2.0 * k3x + k4x) / 6.0,
        v + h * (k1v + 2.0 * k2v + 2.0 * k3v + k4v) / 6.0,
    )
}

/// Dense component series on a uniform grid of `steps + 1` samples.
struct Dense {
    values: Vec<f64>, // one component per sample, or interleaved pairs
    width: usize,     // 1 (scalar) or 2 (vec2: x,y interleaved)
}

fn dense_series(
    from: [f64; 2],
    to: [f64; 2],
    width: usize,
    steps: usize,
    h: f64,
    params: SpringParams,
) -> Dense {
    let mut values = Vec::with_capacity((steps + 1) * width);
    let mut state = [(from[0], 0.0_f64), (from[1], 0.0_f64)];
    for i in 0..=steps {
        if width == 1 {
            values.push(state[0].0);
        } else {
            values.push(state[0].0);
            values.push(state[1].0);
        }
        if i < steps {
            for c in 0..2 {
                let (x, v) = state[c];
                state[c] = rk4_step(params, x, v, to[c], h);
            }
        }
    }
    Dense { values, width }
}

impl Dense {
    fn at(&self, sample: usize, comp: usize) -> f64 {
        self.values[sample * self.width + comp]
    }

    /// Adaptive subdivision: boundary sample indices of accepted
    /// segments, ascending, always including 0 and the last sample.
    fn boundaries(&self, epsilon: f64) -> Vec<usize> {
        let last = self.values.len() / self.width - 1;
        let mut out = Vec::new();
        let mut stack = alloc::vec![(0_usize, last)];
        let mut accepted: Vec<(usize, usize)> = Vec::new();
        while let Some((lo, hi)) = stack.pop() {
            if hi - lo < 2 {
                accepted.push((lo, hi));
                continue;
            }
            // Check quarter points, not only the midpoint: for an
            // oscillatory response the midpoint alone can miss the
            // worst chord deviation.
            let mid = (lo + hi) / 2;
            let mut err = 0.0_f64;
            for q in [1_usize, 2, 3] {
                let idx = lo + (hi - lo) * q / 4;
                if idx <= lo || idx >= hi {
                    continue;
                }
                let frac = (idx - lo) as f64 / (hi - lo) as f64;
                for c in 0..self.width {
                    let chord = self.at(lo, c) + (self.at(hi, c) - self.at(lo, c)) * frac;
                    err = err.max((self.at(idx, c) - chord).abs());
                }
            }
            if err <= epsilon {
                accepted.push((lo, hi));
            } else {
                stack.push((mid, hi));
                stack.push((lo, mid));
            }
        }
        accepted.sort_unstable();
        out.push(0);
        for &(_lo, hi) in &accepted {
            out.push(hi);
        }
        out.dedup();
        out
    }
}

fn prepare(
    duration: f64,
    epsilon: f64,
    params: SpringParams,
) -> Result<(usize, f64, SpringParams), BakeError> {
    let params = params.validate()?;
    if !duration.is_finite() || duration <= 0.0 {
        return Err(BakeError::InvalidDuration);
    }
    if !epsilon.is_finite() || epsilon <= 0.0 {
        return Err(BakeError::InvalidEpsilon);
    }
    // Compute the step count in f64 with an explicit cap before any
    // integer cast: a huge finite duration*BAKE_HZ would otherwise
    // saturate the cast / overflow whole + 1.
    let scaled = duration * BAKE_HZ;
    if !scaled.is_finite() {
        return Err(BakeError::InvalidDuration);
    }
    let steps_f = scaled.ceil();
    if steps_f < 1.0 || steps_f > MAX_STEPS as f64 {
        return Err(BakeError::InvalidDuration);
    }
    let steps = steps_f as usize;
    Ok((steps, duration / steps as f64, params))
}

/// One spring bake job. `epsilon` is in value units: the emitted
/// linear segments stay within it of the dense RK4 response
/// (checked at quarter points).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringBake {
    pub node: NodeId,
    pub property: Property,
    pub start: Time,
    pub duration: f64,
    pub params: SpringParams,
    pub epsilon: f32,
}

impl SpringBake {
    pub const fn new(
        node: NodeId,
        property: Property,
        start: Time,
        duration: f64,
        params: SpringParams,
        epsilon: f32,
    ) -> Self {
        Self {
            node,
            property,
            start,
            duration,
            params,
            epsilon,
        }
    }

    /// Bake for a scalar property (`Rotation`, `Opacity`,
    /// `StrokeWidth`). The final keyframe equals `to` exactly;
    /// the bake refuses (`NotSettled`) when the dense response
    /// has not reached `to` within epsilon by `duration`.
    pub fn number(self, from: f32, to: f32) -> Result<Track, BakeError> {
        if !matches!(
            self.property,
            Property::Rotation
                | Property::Opacity
                | Property::StrokeWidth
                | Property::Skew
                | Property::SkewAxis
        ) {
            return Err(BakeError::InvalidProperty);
        }
        if !from.is_finite() || !to.is_finite() {
            return Err(BakeError::InvalidValue);
        }
        let (steps, h, params) = prepare(self.duration, f64::from(self.epsilon), self.params)?;
        let dense = dense_series(
            [f64::from(from), 0.0],
            [f64::from(to), 0.0],
            1,
            steps,
            h,
            params,
        );
        if (dense.at(steps, 0) - f64::from(to)).abs() > f64::from(self.epsilon) {
            return Err(BakeError::NotSettled);
        }
        let bounds = dense.boundaries(f64::from(self.epsilon));
        if bounds.len() > MAX_SEGMENTS + 1 {
            return Err(BakeError::TooManySegments);
        }
        let last = bounds.len() - 1;
        let keyframes = bounds
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let value = if i == last { to } else { dense.at(s, 0) as f32 };
                Keyframe::new(Time(self.start.0 + s as f64 * h), AnimValue::Number(value))
            })
            .collect();
        Ok(Track::new(self.node, self.property, keyframes))
    }

    /// Bake a 2D spring (`Position`, `Anchor`, `Scale`) into a linear
    /// keyframe track. Each component integrates independently with
    /// the same parameters; subdivision uses the max component error.
    /// Bake for a 2D property (`Position`, `Anchor`, `Scale`);
    /// components integrate independently, subdivision uses the
    /// max component error.
    pub fn vec2(self, from: Vec2, to: Vec2) -> Result<Track, BakeError> {
        if !matches!(
            self.property,
            Property::Position | Property::Anchor | Property::Scale
        ) {
            return Err(BakeError::InvalidProperty);
        }
        if !from.is_finite() || !to.is_finite() {
            return Err(BakeError::InvalidValue);
        }
        let (steps, h, params) = prepare(self.duration, f64::from(self.epsilon), self.params)?;
        let dense = dense_series(
            [f64::from(from.x), f64::from(from.y)],
            [f64::from(to.x), f64::from(to.y)],
            2,
            steps,
            h,
            params,
        );
        if (dense.at(steps, 0) - f64::from(to.x)).abs() > f64::from(self.epsilon)
            || (dense.at(steps, 1) - f64::from(to.y)).abs() > f64::from(self.epsilon)
        {
            return Err(BakeError::NotSettled);
        }
        let bounds = dense.boundaries(f64::from(self.epsilon));
        if bounds.len() > MAX_SEGMENTS + 1 {
            return Err(BakeError::TooManySegments);
        }
        let last = bounds.len() - 1;
        let keyframes = bounds
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let value = if i == last {
                    to
                } else {
                    Vec2::new(dense.at(s, 0) as f32, dense.at(s, 1) as f32)
                };
                Keyframe::new(Time(self.start.0 + s as f64 * h), AnimValue::Vec2(value))
            })
            .collect();
        Ok(Track::new(self.node, self.property, keyframes))
    }
}

/// Stateful interactive spring driver (the runtime counterpart of
/// the baker above): carries velocity across `set_target` calls so
/// retargeting mid-flight keeps momentum -- the surveyed pattern
/// (vyfor/animate, spreen). Unlike the baker, results depend on
/// the dt sequence supplied; fixed 480 Hz RK4 substeps keep each
/// step accurate and stable. Typical use: UI hover/drag feedback.
#[derive(Clone, Debug)]
pub struct SpringDriver {
    params: SpringParams,
    value: f64,
    velocity: f64,
    target: f64,
}

impl SpringDriver {
    pub fn new(params: SpringParams, initial: f64) -> Result<Self, BakeError> {
        let params = params.validate()?;
        if !initial.is_finite() {
            return Err(BakeError::InvalidValue);
        }
        Ok(Self {
            params,
            value: initial,
            velocity: 0.0,
            target: initial,
        })
    }

    /// Interactive scalar spring tuned perceptually by duration and
    /// bounce (see [`SpringParams::from_duration_bounce`]).
    pub fn from_duration_bounce(
        duration: f64,
        bounce: f64,
        initial: f64,
    ) -> Result<Self, BakeError> {
        Self::new(
            SpringParams::from_duration_bounce(duration, bounce)?,
            initial,
        )
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    pub fn velocity(&self) -> f64 {
        self.velocity
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    /// Retarget mid-flight; value and velocity are preserved.
    /// Non-finite targets are ignored.
    pub fn set_target(&mut self, target: f64) {
        if target.is_finite() {
            self.target = target;
        }
    }

    /// Teleport: set value, zero velocity.
    pub fn snap(&mut self, value: f64) {
        if value.is_finite() {
            self.value = value;
            self.velocity = 0.0;
        }
    }

    /// Advance by `dt` seconds (RK4 substeps at the bake rate);
    /// returns the new value. Non-positive/non-finite dt is a no-op.
    pub fn advance(&mut self, dt: f64) -> f64 {
        if !dt.is_finite() || dt <= 0.0 {
            return self.value;
        }
        let scaled = dt * BAKE_HZ;
        let steps = if scaled.is_finite() {
            scaled.ceil().clamp(1.0, 4800.0) as usize
        } else {
            4800
        };
        let h = dt / steps as f64;
        for _ in 0..steps {
            let (v, vel) = rk4_step(self.params, self.value, self.velocity, self.target, h);
            self.value = v;
            self.velocity = vel;
        }
        self.value
    }

    /// Settled when both position error and velocity are within
    /// `epsilon` (value units and value-units/second respectively).
    pub fn is_settled(&self, epsilon: f64) -> bool {
        (self.value - self.target).abs() <= epsilon && self.velocity.abs() <= epsilon
    }
}

/// Two-axis interactive spring (independent scalar drivers sharing
/// parameters), for `Position`/`Scale`-style properties.
#[derive(Clone, Debug)]
pub struct SpringDriver2 {
    x: SpringDriver,
    y: SpringDriver,
}

impl SpringDriver2 {
    pub fn new(params: SpringParams, initial: Vec2) -> Result<Self, BakeError> {
        if !initial.is_finite() {
            return Err(BakeError::InvalidValue);
        }
        Ok(Self {
            x: SpringDriver::new(params, f64::from(initial.x))?,
            y: SpringDriver::new(params, f64::from(initial.y))?,
        })
    }

    pub fn value(&self) -> Vec2 {
        Vec2::new(self.x.value() as f32, self.y.value() as f32)
    }

    pub fn velocity(&self) -> Vec2 {
        Vec2::new(self.x.velocity() as f32, self.y.velocity() as f32)
    }

    pub fn set_target(&mut self, target: Vec2) {
        self.x.set_target(f64::from(target.x));
        self.y.set_target(f64::from(target.y));
    }

    pub fn advance(&mut self, dt: f64) -> Vec2 {
        self.x.advance(dt);
        self.y.advance(dt);
        self.value()
    }

    pub fn is_settled(&self, epsilon: f64) -> bool {
        self.x.is_settled(epsilon) && self.y.is_settled(epsilon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bake_rejects_invalid_parameters() {
        let good = SpringParams::new(25.0, 3.0, 1.0);
        let mk = |p: SpringParams, d: f64, e: f32| {
            SpringBake::new(NodeId(0), Property::Rotation, Time::ZERO, d, p, e).number(0.0, 1.0)
        };
        assert_eq!(
            mk(SpringParams::new(0.0, 3.0, 1.0), 1.0, 0.01),
            Err(BakeError::InvalidStiffness)
        );
        assert_eq!(
            mk(SpringParams::new(25.0, -1.0, 1.0), 1.0, 0.01),
            Err(BakeError::InvalidDamping)
        );
        assert_eq!(
            mk(SpringParams::new(25.0, 3.0, 0.0), 1.0, 0.01),
            Err(BakeError::InvalidMass)
        );
        assert_eq!(mk(good, 0.0, 0.01), Err(BakeError::InvalidDuration));
        assert_eq!(mk(good, 1.0, 0.0), Err(BakeError::InvalidEpsilon));
        assert_eq!(
            SpringBake::new(NodeId(0), Property::Position, Time::ZERO, 1.0, good, 0.01)
                .number(0.0, 1.0),
            Err(BakeError::InvalidProperty)
        );
        // 0.5 s is far too short to settle within 0.01: refused
        // rather than silently forcing the endpoint.
        assert_eq!(mk(good, 0.5, 0.01), Err(BakeError::NotSettled));
    }

    #[test]
    fn bake_endpoints_exact_and_overshoot_present() {
        // Underdamped: k=25, c=3, m=1 -> zeta = 0.3, overshoot > 30%.
        // Duration 4 s lets the response settle well within epsilon.
        let track = SpringBake::new(
            NodeId(0),
            Property::Rotation,
            Time::from_seconds(0.5),
            4.0,
            SpringParams::new(25.0, 3.0, 1.0),
            0.01,
        )
        .number(0.0, 1.0)
        .unwrap();
        let frames = &track.keyframes;
        assert_eq!(frames.first().unwrap().time, Time::from_seconds(0.5));
        assert_eq!(frames.first().unwrap().value, AnimValue::Number(0.0));
        assert_eq!(frames.last().unwrap().value, AnimValue::Number(1.0));
        assert!((frames.last().unwrap().time.0 - 4.5).abs() < 1e-9);
        let peak = frames
            .iter()
            .filter_map(|f| match f.value {
                AnimValue::Number(v) => Some(v),
                _ => None,
            })
            .fold(f32::MIN, f32::max);
        assert!(peak > 1.3, "expected overshoot, peak={peak}");
        // Strictly increasing times (validation-ready).
        assert!(frames.windows(2).all(|w| w[0].time < w[1].time));
        assert!(
            frames.len() < 400,
            "adaptive bake too dense: {}",
            frames.len()
        );
    }

    #[test]
    fn bake_is_deterministic() {
        let a = SpringBake::new(
            NodeId(1),
            Property::Position,
            Time::ZERO,
            5.0,
            SpringParams::new(40.0, 6.0, 2.0),
            0.05,
        )
        .vec2(Vec2::ZERO, Vec2::new(10.0, -4.0))
        .unwrap();
        let b = SpringBake::new(
            NodeId(1),
            Property::Position,
            Time::ZERO,
            5.0,
            SpringParams::new(40.0, 6.0, 2.0),
            0.05,
        )
        .vec2(Vec2::ZERO, Vec2::new(10.0, -4.0))
        .unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn driver_overshoots_and_settles() {
        let mut d = SpringDriver::new(SpringParams::new(25.0, 3.0, 1.0), 0.0).unwrap();
        d.set_target(1.0);
        let mut peak = f64::MIN;
        for _ in 0..240 {
            peak = peak.max(d.advance(1.0 / 60.0));
        }
        assert!(peak > 1.3, "overshoot peak={peak}");
        assert!(
            d.is_settled(0.01),
            "settled value={} vel={}",
            d.value(),
            d.velocity()
        );
        assert!((d.value() - 1.0).abs() < 0.01);
    }

    #[test]
    fn driver_retarget_preserves_velocity() {
        let mut d = SpringDriver::new(SpringParams::new(40.0, 4.0, 1.0), 0.0).unwrap();
        d.set_target(10.0);
        for _ in 0..18 {
            d.advance(1.0 / 60.0);
        }
        let (v, vel) = (d.value(), d.velocity());
        assert!(vel > 0.0);
        d.set_target(-5.0);
        assert_eq!(d.value(), v);
        assert_eq!(d.velocity(), vel);
        for _ in 0..600 {
            d.advance(1.0 / 60.0);
        }
        assert!(
            d.is_settled(0.01) && (d.value() + 5.0).abs() < 0.01,
            "value={}",
            d.value()
        );
    }

    #[test]
    fn driver_invalid_dt_is_noop_and_dt_robust() {
        let mut d = SpringDriver::new(SpringParams::new(25.0, 3.0, 1.0), 2.0).unwrap();
        d.set_target(3.0);
        let before = d.value();
        assert_eq!(d.advance(0.0), before);
        assert_eq!(d.advance(-1.0), before);
        assert_eq!(d.advance(f64::NAN), before);
        // One large dt reaches roughly the same settled end state
        // as many small steps (RK4 substeps keep it stable).
        let stepped = d.advance(4.0);
        assert!((stepped - 3.0).abs() < 0.01, "value={stepped}");
        assert!(matches!(
            SpringDriver::new(SpringParams::new(25.0, 3.0, 1.0), f64::NAN),
            Err(BakeError::InvalidValue)
        ));
        assert!(matches!(
            SpringDriver::new(SpringParams::new(0.0, 3.0, 1.0), 0.0),
            Err(BakeError::InvalidStiffness)
        ));
    }

    #[test]
    fn duration_bounce_mapping_and_validation() {
        // omega = 2pi/1s; bounce 0 is critically damped (zeta=1, c=2omega),
        // bounce 0.5 underdamped (zeta=0.5, c=omega), bounce -0.5
        // overdamped (zeta=2, c=4omega); unit mass throughout.
        let tau = core::f64::consts::TAU;
        let critical = SpringParams::from_duration_bounce(1.0, 0.0).unwrap();
        assert!((critical.stiffness - tau * tau).abs() < 1e-12);
        assert!((critical.damping - 2.0 * tau).abs() < 1e-12);
        assert_eq!(critical.mass, 1.0);
        let under = SpringParams::from_duration_bounce(1.0, 0.5).unwrap();
        assert!((under.damping - tau).abs() < 1e-12);
        let over = SpringParams::from_duration_bounce(1.0, -0.5).unwrap();
        assert!((over.damping - 4.0 * tau).abs() < 1e-12);

        for bad_duration in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e5] {
            assert_eq!(
                SpringParams::from_duration_bounce(bad_duration, 0.0),
                Err(BakeError::InvalidDuration),
                "duration={bad_duration}"
            );
        }
        for bad_bounce in [-1.0, 1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                SpringParams::from_duration_bounce(1.0, bad_bounce),
                Err(BakeError::InvalidBounce),
                "bounce={bad_bounce}"
            );
        }
    }

    #[test]
    fn duration_bounce_driver_behavior() {
        // Runs a driver toward 1.0 for `seconds` at 240 Hz and
        // returns (peak value, final value).
        let run = |bounce: f64, seconds: f64| {
            let mut d = SpringDriver::from_duration_bounce(1.0, bounce, 0.0).unwrap();
            d.set_target(1.0);
            let steps = (seconds * 240.0) as usize;
            let mut peak = 0.0f64;
            for _ in 0..steps {
                peak = peak.max(d.advance(1.0 / 240.0));
            }
            (peak, d.value())
        };
        // Critically damped: approaches without overshoot, settled.
        let (peak, end) = run(0.0, 3.0);
        assert!(peak <= 1.0 + 1e-9, "critical overshoot peak={peak}");
        assert!((end - 1.0).abs() < 1e-3, "critical end={end}");
        // Underdamped (bounce 0.6): visible overshoot, still settles.
        let (peak, end) = run(0.6, 4.0);
        assert!(peak > 1.05, "underdamped peak={peak}");
        assert!((end - 1.0).abs() < 1e-3, "underdamped end={end}");
        // Overdamped (bounce -0.5): no overshoot, slower than critical.
        let (peak, end) = run(-0.5, 1.0);
        assert!(peak <= 1.0 + 1e-9, "overdamped peak={peak}");
        assert!(end < 0.95, "overdamped should be slow at t=1s, end={end}");
    }

    #[test]
    fn driver2_moves_both_axes() {
        let mut d = SpringDriver2::new(SpringParams::new(30.0, 5.0, 1.0), Vec2::ZERO).unwrap();
        d.set_target(Vec2::new(10.0, -4.0));
        for _ in 0..360 {
            d.advance(1.0 / 60.0);
        }
        assert!(d.is_settled(0.01), "value={:?}", d.value());
        let v = d.value();
        assert!(
            (v.x - 10.0).abs() < 0.01 && (v.y + 4.0).abs() < 0.01,
            "v={v:?}"
        );
    }
}
