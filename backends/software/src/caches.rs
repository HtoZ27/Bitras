//! Glyph/shadow/image-pixmap cache management for
//! `SoftwareBackend` (split from `lib.rs`, WP-19 pure move).

use super::*;

impl SoftwareBackend {
    /// Insert into the L2 glyph cache under the G9 byte budget. On overflow
    /// the whole map is flushed (reset policy matches `mask_tiles`);
    /// correctness stays safe because entries are pure functions of their key
    /// and re-derive from L1/Swash on next use.
    pub(crate) fn insert_glyph_cache(&mut self, key: u64, entry: GlyphEntry) {
        let bytes = entry.data.len() as u64 + GLYPH_ENTRY_OVERHEAD;
        if let Some(old) = self.glyph_cache.remove(&key) {
            self.glyph_cache_bytes = self
                .glyph_cache_bytes
                .saturating_sub(old.data.len() as u64 + GLYPH_ENTRY_OVERHEAD);
            self.glyph_cache_last_used.remove(&key);
        }
        // LRU eviction (F-145): evict least-recently-used entries
        // until the new entry fits; never flush the whole cache.
        while self.glyph_cache_bytes.saturating_add(bytes) > MAX_GLYPH_CACHE_BYTES
            && !self.glyph_cache.is_empty()
        {
            let victim = self
                .glyph_cache
                .keys()
                .min_by_key(|k| self.glyph_cache_last_used.get(*k).copied().unwrap_or(0))
                .copied();
            let Some(victim) = victim else { break };
            if let Some(old) = self.glyph_cache.remove(&victim) {
                self.glyph_cache_bytes = self
                    .glyph_cache_bytes
                    .saturating_sub(old.data.len() as u64 + GLYPH_ENTRY_OVERHEAD);
                self.cache_evictions += 1;
            }
            self.glyph_cache_last_used.remove(&victim);
        }
        self.glyph_cache.insert(key, Arc::new(entry));
        self.glyph_cache_bytes += bytes;
        self.glyph_cache_seq += 1;
        let seq = self.glyph_cache_seq;
        self.glyph_cache_last_used.insert(key, seq);
    }

    /// Insert into the L2b shadow cache under the G36 byte budget,
    /// LRU-evicting oldest entries (F-145).
    pub(crate) fn insert_shadow_cache(&mut self, key: u64, pixmap: sk::Pixmap) {
        let bytes = pixmap.data().len() as u64 + GLYPH_ENTRY_OVERHEAD;
        if let Some(old) = self.shadow_cache.remove(&key) {
            self.shadow_cache_bytes = self
                .shadow_cache_bytes
                .saturating_sub(old.data().len() as u64 + GLYPH_ENTRY_OVERHEAD);
            self.shadow_cache_last_used.remove(&key);
        }
        while self.shadow_cache_bytes.saturating_add(bytes) > MAX_SHADOW_CACHE_BYTES
            && !self.shadow_cache.is_empty()
        {
            let victim = self
                .shadow_cache
                .keys()
                .min_by_key(|k| self.shadow_cache_last_used.get(*k).copied().unwrap_or(0))
                .copied();
            let Some(victim) = victim else { break };
            if let Some(old) = self.shadow_cache.remove(&victim) {
                self.shadow_cache_bytes = self
                    .shadow_cache_bytes
                    .saturating_sub(old.data().len() as u64 + GLYPH_ENTRY_OVERHEAD);
                self.cache_evictions += 1;
            }
            self.shadow_cache_last_used.remove(&victim);
        }
        self.shadow_cache.insert(key, pixmap);
        self.shadow_cache_bytes += bytes;
        self.shadow_cache_seq += 1;
        let seq = self.shadow_cache_seq;
        self.shadow_cache_last_used.insert(key, seq);
    }

    /// F-197: remember a decoded image pixmap for later frames, evicting the
    /// least-recently-used entries to stay within the count/byte budget.
    pub(super) fn cache_image_pixmap(&mut self, id: u64, pm: sk::Pixmap) {
        let bytes = pm.data().len() as u64;
        if bytes > MAX_IMAGE_PIXMAP_BYTES {
            return;
        }
        self.drop_image_pixmap(id);
        self.image_pixmap_bytes += bytes;
        self.image_pixmaps.insert(id, pm);
        self.image_pixmap_order.push_back(id);
        while self.image_pixmaps.len() > MAX_IMAGE_PIXMAPS
            || self.image_pixmap_bytes > MAX_IMAGE_PIXMAP_BYTES
        {
            let Some(oldest) = self.image_pixmap_order.pop_front() else {
                break;
            };
            if let Some(old) = self.image_pixmaps.remove(&oldest) {
                self.image_pixmap_bytes = self
                    .image_pixmap_bytes
                    .saturating_sub(old.data().len() as u64);
            }
        }
    }

    /// F-197: mark a cached image as recently used.
    pub(super) fn touch_image_pixmap(&mut self, id: u64) {
        if self.image_pixmaps.contains_key(&id) {
            self.image_pixmap_order.retain(|k| *k != id);
            self.image_pixmap_order.push_back(id);
        }
    }

    /// F-197: forget a cached image (store entry evicted/unregistered).
    pub(super) fn drop_image_pixmap(&mut self, id: u64) {
        self.image_pixmap_order.retain(|k| *k != id);
        if let Some(old) = self.image_pixmaps.remove(&id) {
            self.image_pixmap_bytes = self
                .image_pixmap_bytes
                .saturating_sub(old.data().len() as u64);
        }
    }
}
