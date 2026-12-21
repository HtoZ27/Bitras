//! Replay draw-range helpers (color/clip/text/image ranges,
//! atlas packs, glass cache) for `VkFrame` (split from
//! `record.rs`, WP-19 pure move).

use super::*;

impl VkFrame {
    /// Draw `count` color vertices starting at `first` in one render pass.
    /// Replaying ranges lets glass composites sit between geometry exactly
    /// where the command stream put them (painter's order on the GPU).
    ///
    /// # Safety
    /// The caller must be inside an active command buffer; the target is in
    /// COLOR_ATTACHMENT_OPTIMAL after the initial clear / composite pass.
    pub(super) unsafe fn draw_color_range(
        &self,
        ctx: &VkContext,
        fb: vk::Framebuffer,
        first: u32,
        count: u32,
        stencil_ref: u32,
    ) {
        if count == 0 {
            return;
        }
        let device = ctx.device();
        let (w, h) = self.cur_dims;
        begin_on(device, self.cmd, self.render_pass, fb, w, h);
        device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, self.pipes.color);
        device.cmd_bind_descriptor_sets(
            self.cmd,
            vk::PipelineBindPoint::GRAPHICS,
            self.pipes.color_layout,
            0,
            &[self.desc.set_p],
            &[],
        );
        device.cmd_bind_vertex_buffers(self.cmd, 0, &[self.vert_buf], &[0]);
        full_viewport_scissor(device, self.cmd, w, h, self.damage_scissor);
        device.cmd_set_stencil_reference(
            self.cmd,
            vk::StencilFaceFlags::FRONT_AND_BACK,
            stencil_ref,
        );
        device.cmd_draw(self.cmd, count, 1, first, 0);
        device.cmd_end_render_pass(self.cmd);
    }

    /// Draw a clip-mask triangle range. Push tests `== stencil_ref` then
    /// increments; pop tests `== stencil_ref` then decrements. The same
    /// vertices are replayed on pop (mask triangles never overlap, so one
    /// increment/decrement per covered pixel is exact).
    ///
    /// # Safety
    /// Same frame-recording contract as [`Self::draw_color_range`].
    pub(super) unsafe fn draw_clip_range(
        &self,
        ctx: &VkContext,
        fb: vk::Framebuffer,
        first: u32,
        count: u32,
        push: bool,
        stencil_ref: u32,
    ) {
        if count == 0 {
            return;
        }
        let device = ctx.device();
        let (w, h) = self.cur_dims;
        begin_on(device, self.cmd, self.render_pass, fb, w, h);
        let pipe = if push {
            self.pipes.clip_push
        } else {
            self.pipes.clip_pop
        };
        device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
        device.cmd_bind_descriptor_sets(
            self.cmd,
            vk::PipelineBindPoint::GRAPHICS,
            self.pipes.color_layout,
            0,
            &[self.desc.set_p],
            &[],
        );
        device.cmd_bind_vertex_buffers(self.cmd, 0, &[self.vert_buf], &[0]);
        full_viewport_scissor(device, self.cmd, w, h, self.damage_scissor);
        device.cmd_set_stencil_reference(
            self.cmd,
            vk::StencilFaceFlags::FRONT_AND_BACK,
            stencil_ref,
        );
        device.cmd_draw(self.cmd, count, 1, first, 0);
        device.cmd_end_render_pass(self.cmd);
    }

    /// Zero the clip stencil and move every stencil image into the render
    /// pass attachment layout. T is cleared; A/B only need the layout (they
    /// are blur scratch targets and never read the mask).
    ///
    /// # Safety
    /// Caller is inside an active command buffer, before any render pass.
    pub(super) unsafe fn clear_clip_stencil(&mut self, ctx: &VkContext) {
        let device = ctx.device();
        let range = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::STENCIL,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };
        let clear = vk::ClearDepthStencilValue {
            depth: 1.0,
            stencil: 0,
        };
        transition_stencil(
            device,
            self.cmd,
            self.stencil_t,
            &mut self.lst,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        device.cmd_clear_depth_stencil_image(
            self.cmd,
            self.stencil_t,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &clear,
            &[range],
        );
        transition_stencil(
            device,
            self.cmd,
            self.stencil_t,
            &mut self.lst,
            vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
        );
        for (img, layout) in [
            (self.stencil_a, &mut self.lsa),
            (self.stencil_b, &mut self.lsb),
            (self.stencil_l0, &mut self.lsl0),
            (self.stencil_l1, &mut self.lsl1),
            (self.stencil_m, &mut self.lsm),
        ] {
            transition_stencil(
                device,
                self.cmd,
                img,
                layout,
                vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
            );
        }
    }

    /// Drop cached textures whose store entry is gone. Runs between frames,
    /// when the device is idle (every frame fence-waits), so no command
    /// buffer can still reference the retired views.
    pub(super) fn prune_image_cache(&mut self, ctx: &VkContext) {
        let store = bitras_core::image_store::lock_store();
        let stale: Vec<u64> = self
            .image_cache
            .keys()
            .copied()
            .filter(|id| !store.contains_key(id))
            .collect();
        drop(store);
        for id in stale {
            if let Some(img) = self.image_cache.remove(&id) {
                self.image_bytes = self.image_bytes.saturating_sub(img.bytes);
                self.desc.free_image_set(ctx.device(), img.set);
                self.desc.free_image_set(ctx.device(), img.set_nearest);
                self.desc.free_image_set(ctx.device(), img.set_mipmap);
                // SAFETY: device idle (between fence-waited frames); the view
                // and image are not referenced by any pending command buffer.
                unsafe {
                    ctx.device().destroy_image_view(img.view, None);
                    ctx.device().destroy_image(img.image, None);
                    ctx.device().free_memory(img.mem, None);
                }
            }
        }
    }

    /// Create the GPU mirror for one store entry and queue its staging
    /// upload. The copy itself is recorded later, after the command buffer
    /// starts. Skips (returns `Ok`) when the texture budget is exhausted.
    pub(super) fn cache_image(
        &mut self,
        ctx: &VkContext,
        id: u64,
        w: u32,
        h: u32,
        pixels: &[u8],
    ) -> Result<(), VulkanError> {
        use crate::frame::MAX_IMAGE_TEXTURE_BYTES;
        if self.image_cache.contains_key(&id) {
            return Ok(());
        }
        let bytes = pixels.len();
        let expected = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        if w == 0 || h == 0 || bytes != expected {
            return Ok(());
        }
        // F-072: full mip chain (~ +33% bytes) in the budget.
        let mip_levels = bitras_core::image_store::mip_level_count(w, h);
        let chain_bytes = if mip_levels > 1 {
            bytes.saturating_add(bytes / 3).saturating_add(64)
        } else {
            bytes
        };
        if self.image_cache.len() >= bitras_core::image_store::MAX_STORE_ENTRIES
            || self.image_bytes.saturating_add(chain_bytes) > MAX_IMAGE_TEXTURE_BYTES
        {
            bitras_core::bitras_warn!(
                "[bitras/vulkan] image texture budget full ({} bytes resident), skipping handle {id}",
                self.image_bytes
            );
            return Ok(());
        }

        let device = ctx.device();
        let (image, mem) = ctx.create_image_mip(w, h, mip_levels)?;
        // SAFETY: image is live and tightly owned until the cache entry is
        // published; every failure path retires what it created.
        let view = match unsafe {
            device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(vk::Format::R8G8B8A8_UNORM)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: mip_levels,
                        base_array_layer: 0,
                        layer_count: 1,
                    }),
                None,
            )
        } {
            Ok(v) => v,
            Err(e) => {
                // SAFETY: the handle was created above, never published to a descriptor set or command buffer, and is destroyed exactly once on this error path.
                unsafe {
                    device.destroy_image(image, None);
                    device.free_memory(mem, None);
                }
                return Err(VulkanError::Other(format!("image_view: {e}")));
            }
        };
        let set = match self.desc.alloc_image_set(device, view, self.desc.sampler) {
            Ok(s) => s,
            Err(e) => {
                // SAFETY: the handle was created above, never published to a descriptor set or command buffer, and is destroyed exactly once on this error path.
                unsafe {
                    device.destroy_image_view(view, None);
                    device.destroy_image(image, None);
                    device.free_memory(mem, None);
                }
                return Err(e);
            }
        };
        // F-010: allocate the NEAREST twin set up front (same view, only
        // the sampler differs) so `filter_method` is a bind-time choice.
        let set_nearest = match self
            .desc
            .alloc_image_set(device, view, self.desc.sampler_nearest)
        {
            Ok(s) => s,
            Err(e) => {
                self.desc.free_image_set(device, set);
                // SAFETY: the handle was created above, never published to a descriptor set or command buffer, and is destroyed exactly once on this error path.
                unsafe {
                    device.destroy_image_view(view, None);
                    device.destroy_image(image, None);
                    device.free_memory(mem, None);
                }
                return Err(e);
            }
        };
        // F-072: trilinear twin set (same view, mipmap sampler).
        let set_mipmap = match self
            .desc
            .alloc_image_set(device, view, self.desc.sampler_mipmap)
        {
            Ok(s) => s,
            Err(e) => {
                self.desc.free_image_set(device, set);
                self.desc.free_image_set(device, set_nearest);
                // SAFETY: the handle was created above, never published to a descriptor set or command buffer, and is destroyed exactly once on this error path.
                unsafe {
                    device.destroy_image_view(view, None);
                    device.destroy_image(image, None);
                    device.free_memory(mem, None);
                }
                return Err(e);
            }
        };
        let host_flags =
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let (staging, staging_mem) =
            match ctx.create_buffer(bytes as u64, vk::BufferUsageFlags::TRANSFER_SRC, host_flags) {
                Ok(pair) => pair,
                Err(e) => {
                    self.desc.free_image_set(device, set);
                    self.desc.free_image_set(device, set_nearest);
                    self.desc.free_image_set(device, set_mipmap);
                    // SAFETY: the handle was created above, never published to a descriptor set or command buffer, and is destroyed exactly once on this error path.
                    unsafe {
                        device.destroy_image_view(view, None);
                        device.destroy_image(image, None);
                        device.free_memory(mem, None);
                    }
                    return Err(e);
                }
            };
        if let Err(e) = ctx.write_mapped(staging_mem, pixels) {
            // SAFETY: the staging buffer was never submitted (its write failed before recording); destroying it here is exact-once.
            unsafe {
                device.destroy_buffer(staging, None);
                device.free_memory(staging_mem, None);
            }
            self.desc.free_image_set(device, set);
            self.desc.free_image_set(device, set_nearest);
            self.desc.free_image_set(device, set_mipmap);
            // SAFETY: the handle was created above, never published to a descriptor set or command buffer, and is destroyed exactly once on this error path.
            unsafe {
                device.destroy_image_view(view, None);
                device.destroy_image(image, None);
                device.free_memory(mem, None);
            }
            return Err(e);
        }

        self.image_cache.insert(
            id,
            crate::frame::CachedImage {
                image,
                mem,
                view,
                set,
                set_nearest,
                set_mipmap,
                mip_levels,
                layout: vk::ImageLayout::UNDEFINED,
                width: w,
                height: h,
                bytes: chain_bytes,
            },
        );
        self.image_bytes += chain_bytes;
        self.pending_image_staging.push((staging, staging_mem, id));
        Ok(())
    }

    /// Draw one text run range from the shared vertex buffer, sampling the
    /// glyph atlas. Replayed between vector/image ranges so text obeys
    /// painter order.
    ///
    /// # Safety
    /// Same frame-recording contract as [`Self::draw_color_range`].
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn draw_text_range(
        &self,
        ctx: &VkContext,
        fb: vk::Framebuffer,
        first: u32,
        count: u32,
        stencil_ref: u32,
        sdf: bool,
        color: bool,
    ) {
        if count == 0 {
            return;
        }
        let device = ctx.device();
        let (w, h) = self.cur_dims;
        begin_on(device, self.cmd, self.render_pass, fb, w, h);
        // F-084: SDF runs replay through the distance-field pipeline.
        let pipe = if sdf {
            self.pipes.text_sdf
        } else {
            self.pipes.text
        };
        device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
        device.cmd_bind_descriptor_sets(
            self.cmd,
            vk::PipelineBindPoint::GRAPHICS,
            self.pipes.text_layout,
            0,
            &[if color {
                self.desc.set_t_color
            } else {
                self.desc.set_t
            }],
            &[],
        );
        device.cmd_bind_vertex_buffers(self.cmd, 0, &[self.vert_buf], &[0]);
        full_viewport_scissor(device, self.cmd, w, h, self.damage_scissor);
        device.cmd_set_stencil_reference(
            self.cmd,
            vk::StencilFaceFlags::FRONT_AND_BACK,
            stencil_ref,
        );
        device.cmd_draw(self.cmd, count, 1, first, 0);
        device.cmd_end_render_pass(self.cmd);
    }

    /// F-086 (#62): materialize the shared atlas texture on first
    /// use and copy this frame's pack uploads into it.
    pub(super) fn upload_atlas_packs(
        &mut self,
        ctx: &VkContext,
        uploads: &mut Vec<crate::frame::AtlasUploadPack>,
    ) -> Result<(), VulkanError> {
        if uploads.is_empty() {
            return Ok(());
        }
        if self.image_atlas.is_none() {
            const ATLAS: u32 = 2048;
            let device = ctx.device();
            let (image, mem) = ctx.create_image_mip(ATLAS, ATLAS, 1)?;
            // SAFETY: device is the live VkContext device; the create-info references only stack values valid for the call.
            let view = match unsafe {
                device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(vk::Format::R8G8B8A8_UNORM)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        }),
                    None,
                )
            } {
                Ok(v) => v,
                Err(e) => {
                    // SAFETY: the handle was created above, never published to a descriptor set or command buffer, and is destroyed exactly once on this error path.
                    unsafe {
                        device.destroy_image(image, None);
                        device.free_memory(mem, None);
                    }
                    return Err(VulkanError::Other(format!("atlas view: {e}")));
                }
            };
            let set = match self.desc.alloc_image_set(device, view, self.desc.sampler) {
                Ok(s) => s,
                Err(e) => {
                    // SAFETY: the handle was created above, never published to a descriptor set or command buffer, and is destroyed exactly once on this error path.
                    unsafe {
                        device.destroy_image_view(view, None);
                        device.destroy_image(image, None);
                        device.free_memory(mem, None);
                    }
                    return Err(e);
                }
            };
            let set_nearest =
                match self
                    .desc
                    .alloc_image_set(device, view, self.desc.sampler_nearest)
                {
                    Ok(s) => s,
                    Err(e) => {
                        self.desc.free_image_set(device, set);
                        // SAFETY: the handle was created above, never published to a descriptor set or command buffer, and is destroyed exactly once on this error path.
                        unsafe {
                            device.destroy_image_view(view, None);
                            device.destroy_image(image, None);
                            device.free_memory(mem, None);
                        }
                        return Err(e);
                    }
                };
            self.image_atlas = Some(crate::frame::AtlasTex {
                image,
                mem,
                view,
                set,
                set_nearest,
                layout: vk::ImageLayout::UNDEFINED,
            });
        }
        let device = ctx.device();
        let cmd = self.cmd;
        let host_flags =
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let drained: Vec<crate::frame::AtlasUploadPack> = std::mem::take(uploads);
        let (img_handle, mut layout) = {
            let a = self.image_atlas.as_mut().expect("atlas just created");
            (a.image, a.layout)
        };
        transition(
            device,
            cmd,
            img_handle,
            &mut layout,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        for up in &drained {
            let bytes = up.pixels.len() as u64;
            let (staging, staging_mem) =
                match ctx.create_buffer(bytes, vk::BufferUsageFlags::TRANSFER_SRC, host_flags) {
                    Ok(pair) => pair,
                    Err(e) => {
                        bitras_core::bitras_warn!(
                            "[bitras/vulkan] atlas staging failed ({e}); skipping pack"
                        );
                        continue;
                    }
                };
            if let Err(e) = ctx.write_mapped(staging_mem, &up.pixels) {
                bitras_core::bitras_warn!(
                    "[bitras/vulkan] atlas staging write failed ({e}); skipping pack"
                );
                // SAFETY: the staging buffer was never submitted (its write failed before recording); destroying it here is exact-once.
                unsafe {
                    device.destroy_buffer(staging, None);
                    device.free_memory(staging_mem, None);
                }
                continue;
            }
            copy_buffer_to_image(
                device, cmd, staging, img_handle, 0, up.width, up.ax, up.ay, up.width, up.height,
            );
            self.pending_atlas_staging.push((staging, staging_mem));
        }
        transition(
            device,
            cmd,
            img_handle,
            &mut layout,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
        if let Some(a) = self.image_atlas.as_mut() {
            a.layout = layout;
        }
        Ok(())
    }

    /// F-086: draw one atlas image quad range (shared descriptor set).
    ///
    /// # Safety
    /// Same frame-recording contract as [`Self::draw_color_range`].
    pub(super) unsafe fn draw_image_range_atlas(
        &self,
        ctx: &VkContext,
        fb: vk::Framebuffer,
        first: u32,
        count: u32,
        stencil_ref: u32,
        nearest: bool,
    ) {
        if count == 0 {
            return;
        }
        let Some(atlas) = self.image_atlas.as_ref() else {
            return;
        };
        let device = ctx.device();
        let (w, h) = self.cur_dims;
        begin_on(device, self.cmd, self.render_pass, fb, w, h);
        device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, self.pipes.image);
        let set = if nearest {
            atlas.set_nearest
        } else {
            atlas.set
        };
        device.cmd_bind_descriptor_sets(
            self.cmd,
            vk::PipelineBindPoint::GRAPHICS,
            self.pipes.image_layout,
            0,
            &[set],
            &[],
        );
        device.cmd_bind_vertex_buffers(self.cmd, 0, &[self.vert_buf], &[0]);
        full_viewport_scissor(device, self.cmd, w, h, self.damage_scissor);
        device.cmd_set_stencil_reference(
            self.cmd,
            vk::StencilFaceFlags::FRONT_AND_BACK,
            stencil_ref,
        );
        device.cmd_draw(self.cmd, count, 1, first, 0);
        device.cmd_end_render_pass(self.cmd);
    }

    /// Draw one image quad range. The texture must be SHADER_READ_ONLY
    /// (uploads transition it before any event is replayed).
    ///
    /// # Safety
    /// Same frame-recording contract as [`Self::draw_color_range`].
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn draw_image_range(
        &self,
        ctx: &VkContext,
        fb: vk::Framebuffer,
        img: &crate::frame::CachedImage,
        first: u32,
        count: u32,
        stencil_ref: u32,
        nearest: bool,
        mipmapped: bool,
    ) {
        if count == 0 {
            return;
        }
        let device = ctx.device();
        let (w, h) = self.cur_dims;
        begin_on(device, self.cmd, self.render_pass, fb, w, h);
        device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, self.pipes.image);
        // F-010/F-072: bind the twin set matching the draw's filter.
        let set = if mipmapped {
            img.set_mipmap
        } else if nearest {
            img.set_nearest
        } else {
            img.set
        };
        device.cmd_bind_descriptor_sets(
            self.cmd,
            vk::PipelineBindPoint::GRAPHICS,
            self.pipes.image_layout,
            0,
            &[set],
            &[],
        );
        device.cmd_bind_vertex_buffers(self.cmd, 0, &[self.vert_buf], &[0]);
        full_viewport_scissor(device, self.cmd, w, h, self.damage_scissor);
        device.cmd_set_stencil_reference(
            self.cmd,
            vk::StencilFaceFlags::FRONT_AND_BACK,
            stencil_ref,
        );
        device.cmd_draw(self.cmd, count, 1, first, 0);
        device.cmd_end_render_pass(self.cmd);
    }

    /// Record + submit one frame (F-158: no immediate fence wait --
    /// the previous frame is retired at the top of the next call,
    /// and readback publishes then or on demand).
    /// `verts` are 9-float Vulkan color verts; `clip_verts` are replayed
    /// stencil masks; `text_verts` are 9-float glyph quads replayed at their
    /// recorded painter position; `image_verts` are 9-float textured quads
    /// replayed at their recorded painter position; `atlas` carries the CPU
    /// glyph atlas + dirty rects for upload; `ops`, `clip_ops`, `image_ops`
    /// and `text_ops` apply in command order.
    /// F-119: fetch-or-create the backdrop cache entry for `key`
    /// (LRU touch, byte-budgeted eviction). Returns its index, or
    /// None when the surface exceeds the budget / allocation fails
    /// (caller then simply skips caching this frame).
    ///
    /// # Safety
    /// `ctx` must be this backend's live Vulkan context, and no
    /// frame may be in flight on another thread (the record path
    /// is single-threaded per backend).
    pub(super) unsafe fn glass_cache_ensure(
        &mut self,
        ctx: &VkContext,
        key: u64,
        w: u32,
        h: u32,
    ) -> Option<usize> {
        if let Some(pos) = self.glass_cache.iter().position(|e| e.key == key) {
            let entry = self.glass_cache.remove(pos);
            self.glass_cache.push(entry);
            return Some(self.glass_cache.len() - 1);
        }
        let cost = w as u64 * h as u64 * 4;
        if cost > crate::frame::GLASS_CACHE_MAX_BYTES {
            return None;
        }
        let device = ctx.device();
        let mut total: u64 = self.glass_cache.iter().map(|e| e.bytes).sum();
        while !self.glass_cache.is_empty()
            && (self.glass_cache.len() >= crate::frame::GLASS_CACHE_MAX_ENTRIES
                || total + cost > crate::frame::GLASS_CACHE_MAX_BYTES)
        {
            let e = self.glass_cache.remove(0);
            total -= e.bytes;
            device.destroy_image_view(e.view, None);
            device.destroy_image(e.img, None);
            device.free_memory(e.mem, None);
        }
        let (img, mem) = ctx.create_image(w, h).ok()?;
        let view = match device.create_image_view(
            &vk::ImageViewCreateInfo::default()
                .image(img)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(crate::frame::FMT)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                }),
            None,
        ) {
            Ok(v) => v,
            Err(_) => {
                device.destroy_image(img, None);
                device.free_memory(mem, None);
                return None;
            }
        };
        self.glass_cache.push(crate::frame::GlassCacheEntry {
            key,
            bytes: cost,
            img,
            mem,
            view,
            lc: vk::ImageLayout::UNDEFINED,
        });
        Some(self.glass_cache.len() - 1)
    }
}

/// Replay event-stream heads computed by `build_replay_events`.
pub(super) struct ReplayHeads {
    pub total_verts: u32,
    pub clip_first: u32,
    pub text_first: u32,
    pub image_first: u32,
    pub events: Vec<(usize, u32, u8, usize)>,
}

/// Build the sorted replay event stream (kind 0 = clip, 1 = glass,
/// 2 = image, 3 = text, 4/5 = layer push/pop, 6/7 = mask push/pop,
/// 8 = custom shader, 9/10/11 = surface push/pop/draw).
#[allow(clippy::too_many_arguments)]
pub(super) fn build_replay_events(
    verts: &[f32],
    clip_verts: &[f32],
    text_verts: &[f32],
    ops: &[GlassOp],
    lit_ops: &[LitGlassOp],
    custom_ops: &[CustomShaderOp],
    surface_ops: &[crate::frame::SurfaceOp],
    clip_ops: &[ClipOp],
    image_ops: &[ImageOp],
    text_ops: &[TextOp],
    layer_ops: &[crate::frame::LayerOp],
    mask_ops: &[crate::frame::MaskOp],
) -> ReplayHeads {
    let total_verts = (verts.len() / 9) as u32;
    let clip_first = total_verts;
    // Text verts follow color + clip; image verts follow text.
    let text_first = ((verts.len() + clip_verts.len()) / 9) as u32;
    let image_first = ((verts.len() + clip_verts.len() + text_verts.len()) / 9) as u32;

    // (vertex offset, command order, kind, index): kind 0 = clip,
    // 1 = glass, 2 = image, 3 = text. Order breaks ties when several
    // events land at one offset.
    let mut events: Vec<(usize, u32, u8, usize)> = Vec::with_capacity(
        ops.len()
            + lit_ops.len()
            + custom_ops.len()
            + clip_ops.len()
            + image_ops.len()
            + text_ops.len()
            + layer_ops.len()
            + mask_ops.len(),
    );
    for (i, op) in ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 1, i));
    }
    for (i, op) in lit_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 12, i));
    }
    for (i, op) in clip_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 0, i));
    }
    for (i, op) in image_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 2, i));
    }
    for (i, op) in text_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 3, i));
    }
    // F-038: kind 4 = layer push, 5 = layer pop, 6 = mask push,
    // 7 = mask pop.
    for (i, op) in layer_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, if op.push { 4 } else { 5 }, i));
    }
    for (i, op) in mask_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, if op.push { 6 } else { 7 }, i));
    }
    // F-123: kind 8 = custom shader.
    for (i, op) in custom_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 8, i));
    }
    // F-124: kinds 9/10/11 = surface push/pop/draw.
    for (i, op) in surface_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 9 + op.kind, i));
    }
    // custom draws (destroyed after the fence wait below).
    events.sort_by_key(|&(offset, order, _, _)| (offset, order));
    ReplayHeads {
        total_verts,
        clip_first,
        text_first,
        image_first,
        events,
    }
}
