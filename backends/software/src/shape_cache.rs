//! Byte-budgeted L1 shape cache with Clock (second-chance) eviction.
//!
//! R1: `shape_cache` grew unbounded -- one entry per unique glyph/size/font
//! encountered over the backend lifetime. This wrapper keeps exact byte
//! accounting (`data.len()` + fixed per-entry overhead) and evicts cold
//! entries once over [`MAX_SHAPE_CACHE_BYTES`].
//!
//! Eviction is always correctness-safe: Swash is the source of truth, so a
//! dropped entry is simply re-rasterized on next use (one `swash_calls`).
//! The just-inserted key is never evicted by its own insert -- a single
//! giant glyph may transiently overshoot the budget by one entry rather
//! than thrash every frame.

use rustc_hash::FxHashMap;

use crate::RawGlyph;

/// Hard byte budget for cached glyph shapes. Steady-state keyboard load is
/// tens of KB (R2 baseline: 67 entries); the cap only binds pathological
/// growth (huge documents / unbounded font sweeps).
pub(crate) const MAX_SHAPE_CACHE_BYTES: u64 = 4 * 1024 * 1024;

/// Estimated fixed overhead per entry: HashMap node + struct fields +
/// allocator rounding. `data.len()` is counted exactly; this covers the rest.
const PER_ENTRY_OVERHEAD: u64 = 64;

/// A cached glyph shape returned by [`ShapeCache::get`]:
/// `(w, h, left, top, content, mask_bytes)`.
pub(crate) type CachedShape<'a> = (u32, u32, i32, i32, cosmic_text::SwashContent, &'a [u8]);

struct ShapeEntry {
    glyph: RawGlyph,
    referenced: bool,
}

/// L1 glyph-shape store. Leaf module: one `crate::` import, no hot-path
/// allocation beyond the glyph bytes themselves.
pub(crate) struct ShapeCache {
    map: FxHashMap<u64, ShapeEntry>,
    /// Insertion-ordered key ring for the Clock hand. Entries are removed
    /// from both structures together, so no stale slots accumulate.
    ring: Vec<u64>,
    hand: usize,
    bytes: u64,
    budget: u64,
}

impl ShapeCache {
    /// Production cache with the [`MAX_SHAPE_CACHE_BYTES`] budget.
    pub(crate) fn with_budget(budget: u64) -> Self {
        Self {
            map: FxHashMap::default(),
            ring: Vec::new(),
            hand: 0,
            bytes: 0,
            budget,
        }
    }

    fn entry_bytes(glyph: &RawGlyph) -> u64 {
        glyph.data.len() as u64 + PER_ENTRY_OVERHEAD
    }

    /// Look up a shape, marking it referenced (Clock second chance).
    /// Returns `(w, h, left, top, content, mask_bytes)`.
    pub(crate) fn get(&mut self, key: u64) -> Option<CachedShape<'_>> {
        self.map.get_mut(&key).map(|e| {
            e.referenced = true;
            let g = &e.glyph;
            (g.w, g.h, g.left, g.top, g.content, g.data.as_slice())
        })
    }

    /// Insert (or replace) a shape, evicting cold entries while over budget.
    /// The inserted `key` itself is spared (see module docs).
    pub(crate) fn insert(&mut self, key: u64, glyph: RawGlyph) {
        let size = Self::entry_bytes(&glyph);
        if let Some(old) = self.map.insert(
            key,
            ShapeEntry {
                glyph,
                referenced: true,
            },
        ) {
            self.bytes = self.bytes.saturating_sub(Self::entry_bytes(&old.glyph));
        } else {
            self.ring.push(key);
        }
        self.bytes += size;
        while self.bytes > self.budget {
            if !self.evict_one(key) {
                break;
            }
        }
    }

    /// One Clock step. Returns false when nothing is evictable (ring holds
    /// only `except`, or is empty) -- the loop in `insert` then stops.
    fn evict_one(&mut self, except: u64) -> bool {
        if self.ring.is_empty() {
            return false;
        }
        // Bound: one full sweep clears every ref-bit, the next sweep evicts.
        // Always terminates; `except` is spared every pass.
        let mut scanned = 0usize;
        while scanned < self.ring.len() * 2 + 1 {
            if self.ring.is_empty() {
                return false;
            }
            if self.hand >= self.ring.len() {
                self.hand = 0;
            }
            let key = self.ring[self.hand];
            let mut victim = key != except;
            if victim {
                match self.map.get_mut(&key) {
                    Some(e) if e.referenced => {
                        e.referenced = false;
                        victim = false;
                    }
                    _ => {}
                }
            }
            if victim {
                // swap_remove reorders the ring; hand stays to examine the
                // element swapped into this slot next step.
                self.ring.swap_remove(self.hand);
                if let Some(old) = self.map.remove(&key) {
                    self.bytes = self.bytes.saturating_sub(Self::entry_bytes(&old.glyph));
                }
                if self.hand >= self.ring.len() && !self.ring.is_empty() {
                    self.hand = 0;
                }
                return true;
            }
            self.hand += 1;
            scanned += 1;
        }
        false
    }

    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Test-only presence check (both callers are `#[cfg(test)]`).
    #[cfg(test)]
    pub(crate) fn contains_key(&self, key: &u64) -> bool {
        self.map.contains_key(key)
    }
}

impl Default for ShapeCache {
    fn default() -> Self {
        Self::with_budget(MAX_SHAPE_CACHE_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(size: usize) -> RawGlyph {
        RawGlyph {
            w: 10,
            h: 10,
            left: 0,
            top: 0,
            content: cosmic_text::SwashContent::Mask,
            data: vec![0xAAu8; size],
        }
    }

    /// Per-entry cost with 100 payload bytes.
    const E: u64 = 100 + PER_ENTRY_OVERHEAD;

    #[test]
    fn oldest_cold_evicts_first() {
        let mut c = ShapeCache::with_budget(2 * E);
        c.insert(1, glyph(100));
        c.insert(2, glyph(100));
        assert_eq!(c.bytes(), 2 * E);
        c.insert(3, glyph(100)); // sweep clears ref-bits, evicts key 1
        assert!(!c.contains_key(&1), "oldest cold entry evicted");
        assert!(c.contains_key(&2));
        assert!(c.contains_key(&3), "newest spared");
        assert!(c.bytes() <= 2 * E);
    }

    #[test]
    fn hot_entry_survives_one_sweep() {
        let mut c = ShapeCache::with_budget(2 * E);
        c.insert(1, glyph(100));
        c.insert(2, glyph(100));
        c.insert(3, glyph(100)); // evicts 1; ring=[3,2], ref-bits cleared
        assert!(!c.contains_key(&1));
        c.get(2); // re-mark hot
        c.insert(4, glyph(100)); // sweep: 3 cleared+evicted, 2 spared by get()
        assert!(c.contains_key(&2), "re-referenced entry survives");
        assert!(c.contains_key(&4));
        assert!(!c.contains_key(&3));
    }

    #[test]
    fn newest_never_evicts_itself() {
        // Budget below a single entry: must retain, not thrash.
        let mut c = ShapeCache::with_budget(10);
        c.insert(1, glyph(100));
        assert!(c.contains_key(&1), "oversize single entry retained");
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn replace_updates_bytes() {
        let mut c = ShapeCache::with_budget(10 * E);
        c.insert(1, glyph(100));
        c.insert(1, glyph(200));
        assert_eq!(c.len(), 1);
        assert_eq!(c.bytes(), 200 + PER_ENTRY_OVERHEAD);
    }

    #[test]
    fn get_marks_and_returns_shape() {
        let mut c = ShapeCache::with_budget(10 * E);
        c.insert(7, glyph(50));
        let (w, h, _, _, content, data) = c.get(7).expect("present");
        assert_eq!((w, h), (10, 10));
        assert_eq!(content, cosmic_text::SwashContent::Mask);
        assert_eq!(data.len(), 50);
        assert!(c.get(999).is_none());
    }

    #[test]
    fn sustained_churn_stays_bounded() {
        let mut c = ShapeCache::with_budget(10 * E);
        for i in 0..1000u64 {
            c.insert(i, glyph(100));
            assert!(c.bytes() <= 10 * E, "byte counter drift at insert {i}");
            assert!(c.contains_key(&i), "own insert spared at {i}");
        }
        assert!(c.len() <= 10, "len bounded by budget, got {}", c.len());
    }

    /// R1 closure (rope at the production budget): the real 4MiB cap must
    /// bind under a sustained sweep of realistic ~2KiB glyphs -- twice the
    /// fill count -- with exact byte accounting and the newest entry spared.
    #[test]
    fn production_budget_binds_rope() {
        let mut c = ShapeCache::default();
        assert_eq!(c.bytes(), 0);
        let per = 2048u64 + PER_ENTRY_OVERHEAD;
        let fill = MAX_SHAPE_CACHE_BYTES / per;
        assert!(fill > 100, "sanity: realistic fill count, got {fill}");
        for i in 0..2 * fill {
            c.insert(i, glyph(2048));
            assert!(c.contains_key(&i), "own insert spared at rope {i}");
        }
        assert!(
            c.bytes() <= MAX_SHAPE_CACHE_BYTES + per,
            "production budget binds (overshoot <= one entry): {}",
            c.bytes()
        );
        assert!((c.len() as u64) <= fill + 1, "len bounded, got {}", c.len());
    }
}
