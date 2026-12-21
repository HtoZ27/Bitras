//! Adaptive quality policy (ج2): pure decision logic over rolling stats.
//!
//! The controller NEVER touches rendering. It maps observed raster cost
//! to a [`QualityLevel`] that callers may query to shed work (shadow
//! resolution, Kawase iterations). Thresholds derive from the 60fps
//! frame budget (16_666us): Full while p95 raster stays under half a
//! budget, Reduced under one, Minimal above. Isolated by construction:
//! no I/O, no globals, no clock reads (callers push measured
//! microseconds).
//!
//! Wiring (audit #63, F-037): the iced compositor feeds it per-frame
//! raster microseconds and reports the level in its `FrameStats`;
//! rendering decisions from the level remain the caller's.

/// Quality level decided by the adaptive controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QualityLevel {
    /// Full quality: p95 raster <= 8ms (half a 60fps budget).
    #[default]
    Full,
    /// Reduced quality: p95 raster <= 16.6ms (one budget).
    Reduced,
    /// Minimal quality: p95 raster above one budget.
    Minimal,
}

/// Rolling window of recent per-frame raster microseconds (bounded).
#[derive(Debug, Clone, Default)]
pub struct FrameStats {
    window: Vec<u64>,
}

/// Samples kept for the p95 estimate (bounded, sorted copy per query).
pub const STATS_WINDOW: usize = 64;

impl FrameStats {
    /// Create an empty accumulator.
    pub fn new() -> Self {
        Self::default()
    }

    /// Push one frame's raster cost (microseconds). Oldest drops past the window.
    pub fn push(&mut self, raster_us: u64) {
        if self.window.len() >= STATS_WINDOW {
            self.window.remove(0);
        }
        self.window.push(raster_us);
    }

    /// Number of samples currently held.
    pub fn len(&self) -> usize {
        self.window.len()
    }

    /// True when no sample has been pushed yet.
    pub fn is_empty(&self) -> bool {
        self.window.is_empty()
    }

    /// p95 of the window (0.0 when empty). Sorting a <=64 copy: trivial cost,
    /// called once per frame at most.
    pub fn p95(&self) -> f64 {
        if self.window.is_empty() {
            return 0.0;
        }
        let mut sorted = self.window.clone();
        sorted.sort_unstable();
        let idx = ((sorted.len() as f64 * 0.95).ceil() as usize).saturating_sub(1);
        sorted[idx.min(sorted.len() - 1)] as f64
    }

    /// Decide the quality level from the current p95.
    pub fn level(&self) -> QualityLevel {
        level_for_raster_us(self.p95() as u64)
    }
}

/// Map a p95 raster cost to a quality level (pure function of the number).
pub fn level_for_raster_us(p95_us: u64) -> QualityLevel {
    if p95_us <= 8_000 {
        QualityLevel::Full
    } else if p95_us <= 16_666 {
        QualityLevel::Reduced
    } else {
        QualityLevel::Minimal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_stats_is_full() {
        let s = FrameStats::new();
        assert!(s.is_empty());
        assert_eq!(s.p95(), 0.0);
        assert_eq!(s.level(), QualityLevel::Full);
    }

    #[test]
    fn sustained_spike_degrades_and_recovery_restores() {
        let mut s = FrameStats::new();
        for _ in 0..STATS_WINDOW {
            s.push(20_000);
        }
        assert_eq!(s.p95(), 20_000.0);
        assert_eq!(s.level(), QualityLevel::Minimal);
        for _ in 0..STATS_WINDOW {
            s.push(1_000);
        }
        assert_eq!(s.level(), QualityLevel::Full);
    }

    #[test]
    fn window_is_bounded() {
        let mut s = FrameStats::new();
        for i in 0..3 * STATS_WINDOW {
            s.push(i as u64);
        }
        assert_eq!(s.len(), STATS_WINDOW);
    }

    #[test]
    fn thresholds_match_60fps_budget() {
        assert_eq!(level_for_raster_us(8_000), QualityLevel::Full);
        assert_eq!(level_for_raster_us(8_001), QualityLevel::Reduced);
        assert_eq!(level_for_raster_us(16_666), QualityLevel::Reduced);
        assert_eq!(level_for_raster_us(16_667), QualityLevel::Minimal);
    }
}
