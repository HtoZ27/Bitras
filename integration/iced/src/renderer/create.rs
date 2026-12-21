//! `BitrasRenderer` surface creation (split from
//! `renderer.rs`, WP-19 pure move).

use super::*;

impl BitrasRenderer {
    pub fn new() -> Self {
        Self {
            scene: Scene::new(),
            default_font: Font::DEFAULT,
            default_size: Pixels(16.0),
            image_ids: HashMap::new(),
            image_scope: bitras_core::image_store::ImageScope::new(),
            pending_image_decodes: HashMap::new(),
            animated_images: HashMap::new(),
            image_last_used: HashMap::new(),
            image_frame: 0,
            surface_bounds: None,
            transform: None,
            clip: None,
            clip_stack: Vec::new(),
            transform_stack: Vec::new(),
            scale: None,
        }
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Applies the renderer defaults supplied by the compositor/iced
    /// (`Compositor::create_renderer`).
    pub(crate) fn apply_settings(&mut self, settings: renderer::Settings) {
        self.default_font = settings.font;
        self.default_size = settings.text_size;
    }

    /// Record that a handle was drawn in the current frame (D20).
    pub(crate) fn note_image_use(&mut self, id: image::Id) {
        self.image_last_used.insert(id, self.image_frame);
    }

    /// Drop handle->store mappings that have not been drawn for
    /// [`IMAGE_ID_TTL_FRAMES`], and enforce the hard cap by evicting the
    /// oldest mappings that were *not* used in the frame that just ended.
    /// Unregistering the store entry too means a transient image does not
    /// linger in either map.
    fn prune_image_ids(&mut self) {
        let current = self.image_frame;
        let mut victims: Vec<image::Id> = self
            .image_ids
            .keys()
            .copied()
            .filter(|id| {
                current.saturating_sub(self.image_last_used.get(id).copied().unwrap_or(0))
                    > IMAGE_ID_TTL_FRAMES
            })
            .collect();
        let excess = self
            .image_ids
            .len()
            .saturating_sub(victims.len())
            .saturating_sub(IMAGE_ID_CAP);
        if excess > 0 {
            let mut older: Vec<(image::Id, u64)> = self
                .image_ids
                .keys()
                .filter(|id| !victims.contains(id))
                .map(|id| (*id, self.image_last_used.get(id).copied().unwrap_or(0)))
                .filter(|(_, last)| *last < current)
                .collect();
            older.sort_by_key(|(_, last)| *last);
            victims.extend(older.into_iter().take(excess).map(|(id, _)| id));
        }
        for id in victims {
            // F-083: unregister every frame store id (frame 0 is
            // also the image_ids entry -- dedupe via the Vec).
            let mut store_ids: Vec<u64> = Vec::new();
            if let Some(store_id) = self.image_ids.remove(&id) {
                store_ids.push(store_id);
            }
            if let Some(anim) = self.animated_images.remove(&id) {
                for fid in anim.frame_ids {
                    if !store_ids.contains(&fid) {
                        store_ids.push(fid);
                    }
                }
            }
            for store_id in store_ids {
                bitras_core::image_store::unregister_image(store_id);
            }
            // F-082: drop any in-flight decode for the victim; its
            // result is discarded when the worker finishes.
            self.pending_image_decodes.remove(&id);
            self.image_last_used.remove(&id);
        }
    }

    pub fn clear(&mut self) {
        self.scene.clear();
    }

    /// D20: end-of-frame GC. iced's runtime calls `reset(viewport)` once per
    /// frame, so that is the production hook; keeping the body here lets the
    /// test drive frames the same way.
    pub(crate) fn advance_image_frame(&mut self) {
        // Prune against the frame that just ended, then advance the clock:
        // ids drawn in that frame have `last_used == current` and are never
        // victims of the cap sweep.
        self.prune_image_ids();
        self.image_frame = self.image_frame.wrapping_add(1);
    }

    /// D22: whether `clip` is exactly the viewport recorded by `reset`.
    /// Sub-pixel tolerance absorbs iced's f32 rounding; no other clip can
    /// match, regardless of its size or origin.
    pub(super) fn clip_is_full_surface(&self, clip: Rectangle) -> bool {
        const EPS: f32 = 0.5;
        let Some(surface) = self.surface_bounds else {
            return false;
        };
        (clip.x - surface.x).abs() <= EPS
            && (clip.y - surface.y).abs() <= EPS
            && (clip.width - surface.width).abs() <= EPS
            && (clip.height - surface.height).abs() <= EPS
    }
}
