//! Clip-mask management for `SoftwareBackend` (split from
//! `lib.rs`, WP-19 pure move).

use super::*;

impl SoftwareBackend {
    /// Set a clip path mask for subsequent rendering.
    pub(super) fn set_clip_path_impl(&mut self, path: &Path2D, rule: ClipRule) {
        self.set_clip_path_impl_op(path, rule, bitras_core::scene::ClipCombine::Intersect);
    }

    /// F-065: clip combine. Intersect = historical nested narrowing.
    /// Difference = current mask minus this path's coverage (the
    /// path's rule is inverted first, then intersected).
    pub(super) fn set_clip_path_impl_op(
        &mut self,
        path: &Path2D,
        rule: ClipRule,
        op: bitras_core::scene::ClipCombine,
    ) {
        self.clip_pure_damage = false;
        if op == bitras_core::scene::ClipCombine::Difference {
            let inv = rule.inverse();
            self.set_clip_path_impl(path, inv);
            return;
        }
        // F-238: band/sized-layer surfaces rasterize clips in
        // origin-local space (masks are surface-sized).
        let owned_path;
        let path = if self.origin != (0, 0) {
            let mut p = path.clone();
            p.translate(-(self.origin.0 as f32), -(self.origin.1 as f32));
            owned_path = p;
            &owned_path
        } else {
            path
        };
        let Some(sk_path) = Self::path2d_to_sk(path) else {
            if !rule.is_inverse() {
                // Empty/invalid forward clip masks everything out
                // (fail-closed, F-150 audit -- previously left the
                // previous/no clip in place, failing open).
                if let Some(mask) = self.clip_mask.as_mut() {
                    if let Some(dirty) = self.clip_dirty.take() {
                        Self::clear_mask_rect(mask, dirty);
                    }
                } else if let Some(mask) = self.take_clean_mask() {
                    self.clip_mask = Some(mask);
                    self.clip_dirty = None;
                }
                self.clip_commands += 1;
            }
            return;
        };
        let w = self.pixmap.width();
        let h = self.pixmap.height();
        let fill_rule = match rule.base() {
            ClipRule::NonZero => sk::FillRule::Winding,
            ClipRule::EvenOdd => sk::FillRule::EvenOdd,
            _ => unreachable!(),
        };

        // Work only inside the path's pixel bounds. AA coverage can bleed one
        // pixel past the geometric bounds, hence the outward padding.
        let Some(bbox) = Self::clip_path_bounds(&sk_path, w, h) else {
            // F-063: an off-screen inverse clip passes everything
            // (coverage of an empty path is empty; inverted = full).
            if rule.is_inverse() {
                self.clip_commands += 1;
                return;
            }
            // Fully off-screen clip: everything must be masked out. Keep the
            // mask (all-zero) so draws still consult it.
            if let Some(mask) = self.clip_mask.as_mut() {
                if let Some(dirty) = self.clip_dirty.take() {
                    Self::clear_mask_rect(mask, dirty);
                }
            } else if let Some(mask) = self.take_clean_mask() {
                self.clip_mask = Some(mask);
                self.clip_dirty = None;
            }
            self.clip_commands += 1;
            return;
        };

        // Nested clips intersect (vello's clip-stack semantics): a second
        // SetClipPath must narrow the current mask, not replace it. The
        // batcher resets after every node, but the command API is public and
        // direct users rely on intersection.
        if let Some(mask) = self.clip_mask.as_mut() {
            let old_dirty = self.clip_dirty.unwrap_or(bbox);
            // F-063: inverse clips keep everything outside their
            // bbox, so the surviving region is the whole old dirty
            // rect (the later per-pixel intersect handles it).
            let keep_opt = if rule.is_inverse() {
                Some(old_dirty)
            } else {
                old_dirty.intersect(&bbox)
            };
            let Some(keep) = keep_opt else {
                // Disjoint clips: nothing can survive. Clear the old region
                // and leave an all-zero mask behind.
                Self::clear_mask_rect(mask, old_dirty);
                self.clip_dirty = None;
                self.clip_commands += 1;
                return;
            };

            // Coverage of the new path. The scratch mask is surface-sized for
            // the same reason the clip mask is (tiny-skia requires matching
            // dimensions), but it is reused across clips and only the path's
            // own bounds are rasterized. Filling at the original coordinates
            // instead of translating into a bbox-sized mask keeps AA coverage
            // byte-identical to `Mask::intersect_path`.
            let Some(mut scratch) = self.clip_scratch.take().or_else(|| sk::Mask::new(w, h)) else {
                Self::warn_mask_alloc_failed(w, h);
                Self::clear_mask_rect(mask, old_dirty);
                self.clip_dirty = None;
                self.clip_commands += 1;
                return;
            };
            // P16: zero the region about to be read first so recycled
            // scratch coverage from earlier clips can never leak into
            // this multiply (fill_path only writes path-interior
            // pixels). Inverse clips read the whole kept region
            // (outside-the-path passes), forward clips only the bbox.
            let clear_rect = if rule.is_inverse() { keep } else { bbox };
            Self::clear_mask_rect(&mut scratch, clear_rect);
            scratch.fill_path(&sk_path, fill_rule, true, sk::Transform::identity());
            let stride = w as usize;
            if rule.is_inverse() {
                // F-063/F-065: within the kept region, outside the
                // path the inverse clip passes (255), inside it
                // blocks. The multiply below intersects with the
                // old mask.
                let sd = scratch.data_mut();
                for y in keep.top()..keep.bottom() {
                    let row = y as usize * stride + keep.left() as usize;
                    for col in 0..keep.width() as usize {
                        sd[row + col] = 255 - sd[row + col];
                    }
                }
            }
            let md = mask.data_mut();
            let sd = scratch.data();
            for y in keep.top()..keep.bottom() {
                let row = y as usize * stride + keep.left() as usize;
                for col in 0..keep.width() as usize {
                    let i = row + col;
                    md[i] = Self::premultiply_u8(md[i], sd[i]);
                }
            }

            // Pixels of the old mask outside the new path's bounds cannot
            // survive the intersection; clear only those, never the whole
            // window. (Inverse clips keep the outside: scoped invert
            // above left scratch=0 there, so the multiply already
            // zeroed them -- skip the extra clear in that case.)
            if !rule.is_inverse() {
                Self::clear_mask_rect_outside(mask, old_dirty, keep);
            }
            Self::clear_mask_rect(&mut scratch, clear_rect);
            self.clip_scratch = Some(scratch);
            self.clip_dirty = Some(keep);
        } else {
            let Some(mut mask) = self.take_clean_mask() else {
                return;
            };
            mask.fill_path(&sk_path, fill_rule, true, sk::Transform::identity());
            if rule.is_inverse() {
                // F-063: fresh inverse clip covers the whole surface
                // minus the path interior.
                for v in mask.data_mut().iter_mut() {
                    *v = 255 - *v;
                }
                // clip_dirty tracks the touched region for damage
                // bookkeeping; the inverted mask is full-surface.
                self.clip_mask = Some(mask);
                self.clip_dirty = sk::IntRect::from_xywh(0, 0, w, h).map(Some).unwrap_or(None);
                self.clip_commands += 1;
                return;
            }
            self.clip_mask = Some(mask);
            self.clip_dirty = Some(bbox);
        }
        self.clip_commands += 1;
    }

    /// A recycled mask that is guaranteed zero over its dirty region.
    fn take_clean_mask(&mut self) -> Option<sk::Mask> {
        // A recycled mask is only valid for the surface size it was
        // cleared at: layer/band swaps change the pixmap size, and
        // consulting a stale-sized mask against the current pixmap
        // silently drops fills. Validate before reuse.
        if let Some(mask) = self
            .clip_buffer
            .take()
            .filter(|m| m.width() == self.pixmap.width() && m.height() == self.pixmap.height())
        {
            return Some(mask);
        }
        let (w, h) = (self.pixmap.width(), self.pixmap.height());
        match sk::Mask::new(w, h) {
            Some(mask) => Some(mask),
            None => {
                Self::warn_mask_alloc_failed(w, h);
                None
            }
        }
    }

    /// Break the silence when a surface-sized mask cannot be allocated.
    /// Clipping/masking stays incomplete, but the failure is reported once.
    pub(super) fn warn_mask_alloc_failed(w: u32, h: u32) {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            bitras_core::bitras_warn!(
                "[bitras/software] mask allocation failed for {w}x{h}; clipping/masking is incomplete"
            );
        });
    }
}
