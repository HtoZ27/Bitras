//! `VkFrame` teardown (split from `frame.rs`, WP-19 pure
//! move).

use super::*;

impl Drop for VkFrame {
    fn drop(&mut self) {
        unsafe {
            // SAFETY: every frame fence-waits before returning, so the device
            // is idle with respect to our work; wait_idle is belt-and-braces.
            // Strict reverse creation order; the context (device) still lives
            // -- the backend drops the frame before the context.
            let _ = self.device.device_wait_idle();
            let d = &self.device;
            for (_, entry) in self.custom_pipes.drain() {
                if let Some(p) = entry {
                    d.destroy_pipeline(p.pipe, None);
                    d.destroy_pipeline_layout(p.layout, None);
                    d.destroy_shader_module(p.vs_module, None);
                    d.destroy_shader_module(p.fs_module, None);
                }
            }
            if let Some(layout) = self.custom_layout.take() {
                d.destroy_descriptor_set_layout(layout, None);
            }
            for t in self.surface_pool.drain(..) {
                d.destroy_framebuffer(t.fb, None);
                d.destroy_image_view(t.view, None);
                d.destroy_image(t.img, None);
                d.free_memory(t.mem, None);
                d.destroy_image_view(t.stencil_view, None);
                d.destroy_image(t.stencil, None);
                d.free_memory(t.stencil_mem, None);
            }
            for t in self.layer_pool.drain(..) {
                d.destroy_framebuffer(t.fb, None);
                d.destroy_image_view(t.view, None);
                d.destroy_image(t.img, None);
                d.free_memory(t.mem, None);
                d.destroy_image_view(t.stencil_view, None);
                d.destroy_image(t.stencil, None);
                d.free_memory(t.stencil_mem, None);
            }
            for t in self.sized_pool.drain(..) {
                d.destroy_framebuffer(t.fb, None);
                d.destroy_image_view(t.view, None);
                d.destroy_image(t.img, None);
                d.free_memory(t.mem, None);
                d.destroy_image_view(t.stencil_view, None);
                d.destroy_image(t.stencil, None);
                d.free_memory(t.stencil_mem, None);
            }
            for t in self.scratch_pool.drain(..) {
                d.destroy_framebuffer(t.fb, None);
                d.destroy_image_view(t.view, None);
                d.destroy_image(t.img, None);
                d.free_memory(t.mem, None);
                d.destroy_image_view(t.stencil_view, None);
                d.destroy_image(t.stencil, None);
                d.free_memory(t.stencil_mem, None);
            }
            // Image cache first: return descriptor sets, then views/images.
            for (_, img) in self.image_cache.drain() {
                self.desc.free_image_set(d, img.set);
                self.desc.free_image_set(d, img.set_nearest);
                d.destroy_image_view(img.view, None);
                d.destroy_image(img.image, None);
                d.free_memory(img.mem, None);
            }
            for (buf, mem, _) in self.pending_image_staging.drain(..) {
                d.destroy_buffer(buf, None);
                d.free_memory(mem, None);
            }
            if let Some(atlas) = self.image_atlas.take() {
                self.desc.free_image_set(d, atlas.set);
                self.desc.free_image_set(d, atlas.set_nearest);
                d.destroy_image_view(atlas.view, None);
                d.destroy_image(atlas.image, None);
                d.free_memory(atlas.mem, None);
            }
            for (buf, mem) in self.pending_atlas_staging.drain(..) {
                d.destroy_buffer(buf, None);
                d.free_memory(mem, None);
            }
            // F-158: deferred per-frame allocations + WSI present state.
            for (buf, mem) in self.pending_custom.drain(..) {
                d.destroy_buffer(buf, None);
                d.free_memory(mem, None);
            }
            if let Some(pool) = self.pending_custom_pool.take() {
                d.destroy_descriptor_pool(pool, None);
            }
            if let Some(pool) = self.pending_surface_pool.take() {
                d.destroy_descriptor_pool(pool, None);
            }
            for (buf, mem) in self.pending_lit_staging.drain(..) {
                d.destroy_buffer(buf, None);
                d.free_memory(mem, None);
            }
            for (img, mem, view) in self.pending_lit_images.drain(..) {
                d.destroy_image_view(view, None);
                d.destroy_image(img, None);
                d.free_memory(mem, None);
            }
            if let Some(sc) = self.swapchain.take() {
                sc.destroy(d);
            }
            d.destroy_fence(self.present_fence, None);
            d.destroy_fence(self.fence, None);
            d.destroy_command_pool(self.cmd_pool, None);
            d.destroy_buffer(self.vert_buf, None);
            d.free_memory(self.vert_mem, None);
            d.destroy_buffer(self.staging_buf, None);
            d.free_memory(self.staging_mem, None);
            d.destroy_buffer(self.atlas_staging, None);
            d.free_memory(self.atlas_staging_mem, None);
            // The frame is idle; destroying Desc / Pipes handles here is safe.
            // SAFETY: owned on `d`, no in-flight work.
            self.desc.destroy(d);
            self.pipes.destroy(d);
            for fb in [
                self.fb_t, self.fb_a, self.fb_b, self.fb_l0, self.fb_l1, self.fb_l2, self.fb_l3,
                self.fb_m,
            ] {
                d.destroy_framebuffer(fb, None);
            }
            for mut pyr in self.phys_pyramids.drain(..) {
                pyr.destroy(d);
            }
            d.destroy_render_pass(self.render_pass16, None);
            d.destroy_render_pass(self.render_pass, None);
            let atlas_view = self.atlas_view;
            d.destroy_image_view(atlas_view, None);
            d.destroy_image(self.atlas_img, None);
            d.free_memory(self.atlas_mem, None);
            d.destroy_image_view(self.color_atlas_view, None);
            d.destroy_image(self.color_atlas_img, None);
            d.free_memory(self.color_atlas_mem, None);
            for e in self.glass_cache.drain(..) {
                d.destroy_image_view(e.view, None);
                d.destroy_image(e.img, None);
                d.free_memory(e.mem, None);
            }
            for (v, i, m) in [
                (self.view_t, self.img_t, self.mem_t),
                (self.view_a, self.img_a, self.mem_a),
                (self.view_b, self.img_b, self.mem_b),
                (self.stencil_view_t, self.stencil_t, self.stencil_mem_t),
                (self.stencil_view_a, self.stencil_a, self.stencil_mem_a),
                (self.stencil_view_b, self.stencil_b, self.stencil_mem_b),
                (self.view_l0, self.img_l0, self.mem_l0),
                (self.view_l1, self.img_l1, self.mem_l1),
                (self.view_l2, self.img_l2, self.mem_l2),
                (self.view_l3, self.img_l3, self.mem_l3),
                (self.view_m, self.img_m, self.mem_m),
                (self.stencil_view_l0, self.stencil_l0, self.stencil_mem_l0),
                (self.stencil_view_l1, self.stencil_l1, self.stencil_mem_l1),
                (self.stencil_view_l2, self.stencil_l2, self.stencil_mem_l2),
                (self.stencil_view_l3, self.stencil_l3, self.stencil_mem_l3),
                (self.stencil_view_m, self.stencil_m, self.stencil_mem_m),
            ] {
                d.destroy_image_view(v, None);
                d.destroy_image(i, None);
                d.free_memory(m, None);
            }
        }
    }
}
