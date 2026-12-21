//! Playback clock: state machine over `Time`.
//!
//! The player owns no evaluator and knows no animation content;
//! the host owns one [`crate::Evaluator`] per animation and feeds
//! it `player.time()`. Durations are passed per call (the player
//! is duration-agnostic and reusable across animations).
//!
//! Frozen semantics (plan sec.9/sec.16.6): negative speed plays in
//! reverse, zero speed freezes time while staying `Playing`;
//! looping wraps in both directions, non-looping stops at the
//! boundary crossed; `advance` is a no-op unless `Playing`, and
//! negative or non-finite `dt` counts as zero. Direct
//! `evaluator.evaluate(t)` remains the bit-deterministic path --
//! accumulated player time can drift by float addition over very
//! long runs, so tests and export should seek explicitly.

use crate::time::Time;

/// Playback state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

/// A duration-agnostic playback clock.
#[derive(Clone, Copy, Debug)]
pub struct AnimationPlayer {
    time: Time,
    speed: f64,
    looping: bool,
    state: PlaybackState,
}

fn sanitize_duration(duration: Time) -> f64 {
    if duration.0.is_finite() && duration.0 > 0.0 {
        duration.0
    } else {
        0.0
    }
}

fn sanitize_time(time: Time, duration: f64) -> f64 {
    if time.0.is_nan() || time.0 == f64::NEG_INFINITY {
        0.0
    } else if time.0 == f64::INFINITY {
        duration
    } else {
        time.0.clamp(0.0, duration)
    }
}

fn rem_euclid(x: f64, y: f64) -> f64 {
    let r = x % y;
    if r < 0.0 {
        r + y
    } else {
        r
    }
}

impl Default for AnimationPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimationPlayer {
    /// Stopped at time zero, speed 1.0, looping.
    pub fn new() -> Self {
        Self {
            time: Time::ZERO,
            speed: 1.0,
            looping: true,
            state: PlaybackState::Stopped,
        }
    }

    pub fn time(&self) -> Time {
        self.time
    }

    pub fn state(&self) -> PlaybackState {
        self.state
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    pub fn is_looping(&self) -> bool {
        self.looping
    }

    /// Set speed (negative = reverse, zero = freeze). Non-finite
    /// values are ignored, keeping the previous speed.
    pub fn set_speed(&mut self, speed: f64) {
        if speed.is_finite() {
            self.speed = speed;
        }
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    /// Start or resume. From `Stopped`, a position already at the
    /// boundary in the direction of travel restarts from the
    /// opposite end (positive speed at the end -> 0; negative
    /// speed at 0 -> end). Zero speed at a boundary stays put.
    pub fn play(&mut self, duration: Time) {
        let d = sanitize_duration(duration);
        match self.state {
            PlaybackState::Paused => {
                self.state = PlaybackState::Playing;
            }
            PlaybackState::Stopped => {
                if self.speed > 0.0 && self.time.0 >= d {
                    self.time = Time::ZERO;
                } else if self.speed < 0.0 && self.time.0 <= 0.0 {
                    self.time = Time(d);
                }
                self.state = PlaybackState::Playing;
            }
            PlaybackState::Playing => {}
        }
    }

    /// Pause (only from `Playing`).
    pub fn pause(&mut self) {
        if self.state == PlaybackState::Playing {
            self.state = PlaybackState::Paused;
        }
    }

    /// Stop and rewind to zero.
    pub fn stop(&mut self) {
        self.state = PlaybackState::Stopped;
        self.time = Time::ZERO;
    }

    /// Jump to `time` (sanitized against `duration`), keeping the
    /// current state.
    pub fn seek(&mut self, time: Time, duration: Time) {
        let d = sanitize_duration(duration);
        self.time = Time(sanitize_time(time, d));
    }

    /// Advance by `dt` seconds of wall time at the current speed.
    /// No-op unless `Playing`; `dt <= 0` or non-finite is ignored.
    /// Zero duration pins the clock at zero and stops.
    pub fn advance(&mut self, dt: f64, duration: Time) {
        if self.state != PlaybackState::Playing {
            return;
        }
        if !dt.is_finite() || dt <= 0.0 || self.speed == 0.0 {
            return;
        }
        let d = sanitize_duration(duration);
        if d <= 0.0 {
            self.time = Time::ZERO;
            self.state = PlaybackState::Stopped;
            return;
        }
        let raw_step = dt * self.speed;
        if raw_step.is_nan() {
            return;
        }
        // Finite dt * finite speed can still overflow to +/-inf with
        // extreme values; clamp the step to the duration instead
        // of letting inf/NaN poison the clock (F-146 audit).
        let step = if raw_step.is_finite() {
            raw_step
        } else if raw_step > 0.0 {
            d
        } else {
            -d
        };
        let next = self.time.0 + step;
        if self.looping {
            // Add the two residues without overflowing: time + step can be
            // +inf for large finite values even though each is finite.
            let r = rem_euclid(self.time.0, d);
            let s = rem_euclid(step, d);
            let wrapped = if r >= d - s { r - (d - s) } else { r + s };
            self.time = Time(wrapped.clamp(0.0, d));
        } else if next >= d {
            self.time = Time(d);
            self.state = PlaybackState::Stopped;
        } else if next <= 0.0 {
            self.time = Time::ZERO;
            self.state = PlaybackState::Stopped;
        } else {
            self.time = Time(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dur(s: f64) -> Time {
        Time::from_seconds(s)
    }

    #[test]
    fn forward_and_loop_wrap() {
        let mut p = AnimationPlayer::new();
        p.play(dur(2.0));
        p.advance(1.5, dur(2.0));
        assert_eq!(p.time(), dur(1.5));
        p.advance(1.0, dur(2.0));
        assert_eq!(p.time(), dur(0.5));
        assert_eq!(p.state(), PlaybackState::Playing);
    }

    #[test]
    fn reverse_playback_from_play_and_boundary() {
        let mut p = AnimationPlayer::new();
        p.set_speed(-1.0);
        p.play(dur(2.0)); // stopped at 0 with negative speed -> jump to end
        assert_eq!(p.time(), dur(2.0));
        p.advance(0.5, dur(2.0));
        assert_eq!(p.time(), dur(1.5));
        p.advance(2.0, dur(2.0)); // wraps below zero -> 1.5
        assert_eq!(p.time(), dur(1.5));
    }

    #[test]
    fn non_looping_stops_at_both_ends() {
        let mut p = AnimationPlayer::new();
        p.set_looping(false);
        p.play(dur(1.0));
        p.advance(2.0, dur(1.0));
        assert_eq!(p.time(), dur(1.0));
        assert_eq!(p.state(), PlaybackState::Stopped);
        // Restart from the end with positive speed wraps to zero.
        p.play(dur(1.0));
        assert_eq!(p.time(), dur(0.0));
        assert_eq!(p.state(), PlaybackState::Playing);
        p.set_speed(-1.0);
        p.advance(0.25, dur(1.0));
        assert_eq!(p.time(), dur(0.0));
        assert_eq!(p.state(), PlaybackState::Stopped);
    }

    #[test]
    fn guards_pause_seek_speed_and_dt() {
        let mut p = AnimationPlayer::new();
        p.advance(1.0, dur(2.0)); // stopped: no-op
        assert_eq!(p.time(), dur(0.0));
        p.play(dur(2.0));
        p.pause();
        p.advance(1.0, dur(2.0)); // paused: no-op
        assert_eq!(p.time(), dur(0.0));
        p.set_speed(f64::NAN);
        assert_eq!(p.speed(), 1.0);
        p.set_speed(0.0);
        p.play(dur(2.0));
        p.advance(1.0, dur(2.0)); // frozen at speed 0, still playing
        assert_eq!(p.time(), dur(0.0));
        assert_eq!(p.state(), PlaybackState::Playing);
        p.set_speed(1.0);
        p.advance(-1.0, dur(2.0)); // negative dt ignored
        assert_eq!(p.time(), dur(0.0));
        p.seek(Time(f64::NAN), dur(2.0));
        assert_eq!(p.time(), dur(0.0));
        p.seek(dur(99.0), dur(2.0));
        assert_eq!(p.time(), dur(2.0));
    }

    /// R-016: looping advance with huge finite time/step must wrap by
    /// adding residues instead of overflowing to +inf -> NaN.
    #[test]
    fn looping_advance_overflow_wraps_finite() {
        let mut p = AnimationPlayer::new();
        p.play(dur(2.0));
        p.seek(dur(1.5), dur(2.0));
        p.advance(f64::MAX, dur(2.0));
        let t = p.time().0;
        assert!(t.is_finite(), "looping time poisoned: {t}");
        assert!((0.0..=2.0).contains(&t), "time out of range: {t}");
        p.seek(dur(1.5), dur(2.0));
        // next = time + step overflows even though step alone is finite.
        p.advance(1.0e308, dur(2.0));
        let t = p.time().0;
        assert!(t.is_finite(), "looping time poisoned: {t}");
        assert!((0.0..=2.0).contains(&t), "time out of range: {t}");
        assert_eq!(p.state(), PlaybackState::Playing);
    }

    #[test]
    fn advance_overflow_clamps_instead_of_nan() {
        // F-146 audit: dt*speed could overflow to inf and poison
        // the clock with NaN (looping rem_euclid(inf) is NaN).
        let mut p = AnimationPlayer::new();
        p.set_looping(false);
        p.set_speed(1e308);
        p.play(dur(2.0));
        p.advance(10.0, dur(2.0));
        assert!(p.time().0.is_finite(), "time poisoned: {}", p.time().0);
        assert_eq!(p.time(), dur(2.0));
    }
}
