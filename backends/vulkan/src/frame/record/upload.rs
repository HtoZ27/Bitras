//! Glyph-atlas staging uploads for `VkFrame` (split from
//! `record.rs`, WP-19 pure move).

use super::*;

/// Destroy every part of a pool target that has been created so far.
/// Used by the build guard below and by callers that drop a fresh target.
///
/// # Safety
/// The handles must belong to `device` and not be referenced elsewhere.
#[allow(clippy::too_many_arguments)]
unsafe fn destroy_target_parts(
    device: &ash::Device,
    img: Option<vk::Image>,
    mem: Option<vk::DeviceMemory>,
    view: Option<vk::ImageView>,
    stencil: Option<vk::Image>,
    stencil_mem: Option<vk::DeviceMemory>,
    stencil_view: Option<vk::ImageView>,
    fb: Option<vk::Framebuffer>,
) {
    if let Some(v) = fb {
        device.destroy_framebuffer(v, None);
    }
    if let Some(v) = view {
        device.destroy_image_view(v, None);
    }
    if let Some(v) = img {
        device.destroy_image(v, None);
    }
    if let Some(v) = mem {
        device.free_memory(v, None);
    }
    if let Some(v) = stencil_view {
        device.destroy_image_view(v, None);
    }
    if let Some(v) = stencil {
        device.destroy_image(v, None);
    }
    if let Some(v) = stencil_mem {
        device.free_memory(v, None);
    }
}

/// Destroys a partially built target on every early `?` path in
/// `make_pool_target`; fields are taken out before returning `Some`.
struct TargetBuild<'a> {
    device: &'a ash::Device,
    img: Option<vk::Image>,
    mem: Option<vk::DeviceMemory>,
    view: Option<vk::ImageView>,
    stencil: Option<vk::Image>,
    stencil_mem: Option<vk::DeviceMemory>,
    stencil_view: Option<vk::ImageView>,
    fb: Option<vk::Framebuffer>,
}

impl Drop for TargetBuild<'_> {
    fn drop(&mut self) {
        // SAFETY: all handles were created on `device` and are owned here;
        // Drop runs exactly once per field value.
        unsafe {
            destroy_target_parts(
                self.device,
                self.img.take(),
                self.mem.take(),
                self.view.take(),
                self.stencil.take(),
                self.stencil_mem.take(),
                self.stencil_view.take(),
                self.fb.take(),
            );
        }
    }
}

impl VkFrame {
    /// Upload the dirty rects of the CPU atlas into `atlas_img`, returning
    /// it to SHADER_READ_ONLY_OPTIMAL. Rect rows are packed tight (RGBA,
    /// `gw` texels wide) so each copy points at a dense region in staging.
    /// Overseize rects (full-atlas re-upload after growth > the 4 MiB
    /// staging) are split into row slabs that each fit.
    ///
    /// Every slab is written to its OWN offset in the single staging buffer
    /// (that buffer is transferred once after the whole command records).
    /// Writing each slab at offset 0 would overwrite the previous slab before
    /// ANY copy starts -- every copy would then read the LAST slab's bytes,
    /// shredding every atlas slot into the same glyph (observed on the live
    /// OSK; the 1-frame unit test with a lone rect masked it).
    ///
    /// The offset is owned by the caller so the mono and colour atlas uploads
    /// share one rolling offset per frame (D-1): two atlases each starting at
    /// 0 would clobber each other the same way.
    // Vulkan resource handles are naturally separate parameters; grouping
    // them would add a one-use struct.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn upload_atlas(
        ctx: &VkContext,
        cmd: vk::CommandBuffer,
        staging: vk::Buffer,
        staging_mem: vk::DeviceMemory,
        staging_offset: &mut u64,
        atlas: &AtlasUpload<'_>,
        image: vk::Image,
        layout: &mut vk::ImageLayout,
    ) {
        let device = ctx.device();
        let (aw, ah) = (atlas.w.max(1), atlas.h.max(1));
        let Some(pitch) = (aw as usize).checked_mul(4) else {
            return;
        };
        // The CPU atlas must hold a full awxah image; a short buffer (e.g.
        // from a failed initialization) must not index past its rows.
        let Some(expected) = pitch.checked_mul(ah as usize) else {
            return;
        };
        if atlas.data.len() < expected {
            return;
        }
        let staging_total = crate::frame::ATLAS_STAGING_BYTES;

        // SAFETY: self.atlas_img is live; self.cmd is recording; staging is
        // HOST_VISIBLE + TRANSFER_SRC; copies are bracketed by tracked layout
        // transitions; gw/gh are clamped to valid bounds.
        transition(
            device,
            cmd,
            image,
            layout,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        for &(ax, ay, gw, gh) in &atlas.rects {
            if gw == 0 || gh == 0 || ax >= aw || ay >= ah {
                continue;
            }
            let gw = gw.min(aw - ax);
            let gh = gh.min(ah - ay);
            let row_bytes: u64 = (gw as u64) * 4;
            let mut start: u32 = 0;
            while start < gh {
                if *staging_offset >= staging_total as u64 {
                    bitras_core::bitras_warn!(
                        "[bitras/vulkan] atlas staging full, dropping remaining rect rows"
                    );
                    break;
                }
                // Rows that fit the remaining staging space.
                let remaining_rows =
                    ((staging_total as u64 - *staging_offset) / row_bytes.max(1)) as u32;
                if remaining_rows == 0 {
                    break;
                }
                let rows: u32 = remaining_rows.min(gh - start);
                let row_bytes = (gw as usize) * 4;
                let Some(bytes) = (rows as usize).checked_mul(row_bytes) else {
                    break;
                };
                let mut dense = vec![0u8; bytes];
                for r in 0..rows {
                    let Some(src) = ((ay + start + r) as usize)
                        .checked_mul(pitch)
                        .and_then(|v| v.checked_add(ax as usize * 4))
                    else {
                        break;
                    };
                    let Some(src_slice) = atlas.data.get(src..src + row_bytes) else {
                        break;
                    };
                    let dst = r as usize * row_bytes;
                    dense[dst..dst + row_bytes].copy_from_slice(src_slice);
                }
                if let Err(e) = ctx.write_mapped_at(staging_mem, *staging_offset, &dense) {
                    bitras_core::bitras_warn!(
                        "[bitras/vulkan] atlas upload write failed ({e}), dropping rect"
                    );
                    break;
                }
                copy_buffer_to_image(
                    device,
                    cmd,
                    staging,
                    image,
                    *staging_offset,
                    gw,
                    ax,
                    ay + start,
                    gw,
                    rows,
                );
                *staging_offset += bytes as u64;
                start += rows;
            }
        }
        transition(
            device,
            cmd,
            image,
            layout,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
    }

    /// One Kawase pass: sample `set` at `dyn_offset`, draw the fullscreen
    /// triangle into `dst_fb`. Caller transitions layouts (dst must already
    /// be COLOR_ATTACHMENT, src SHADER_READ).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn kawase_pass(
        &self,
        device: &ash::Device,
        set: vk::DescriptorSet,
        dst_fb: vk::Framebuffer,
        dyn_offset: u32,
        w: u32,
        h: u32,
    ) {
        // SAFETY: same frame-recording contract as `render_frame`.
        unsafe {
            begin_on(device, self.cmd, self.render_pass, dst_fb, w, h);
            device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, self.pipes.kawase);
            device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.tex_layout,
                0,
                &[set],
                &[dyn_offset],
            );
            // Kawase blur writes a temp texture: keep the full scissor so
            // the blur halo around damage-edge glass stays correct.
            full_viewport_scissor(device, self.cmd, w, h, None);
            device.cmd_draw(self.cmd, 3, 1, 0, 0);
            device.cmd_end_render_pass(self.cmd);
        }
    }

    pub(super) fn target_fb(&self, kind: TargetKind) -> vk::Framebuffer {
        match kind {
            TargetKind::Main => self.fb_t,
            TargetKind::Layer(0) => self.fb_l0,
            TargetKind::Layer(1) => self.fb_l1,
            TargetKind::Layer(2) => self.fb_l2,
            TargetKind::Layer(3) => self.fb_l3,
            TargetKind::Layer(slot) => self.layer_pool[slot - 4].fb,
            TargetKind::Surface(slot) => self.surface_pool[slot].fb,
            TargetKind::Sized(idx) => self.sized_pool[idx].fb,
            TargetKind::Mask => self.fb_m,
        }
    }

    pub(super) fn target_img(&self, kind: TargetKind) -> vk::Image {
        match kind {
            TargetKind::Main => self.img_t,
            TargetKind::Layer(0) => self.img_l0,
            TargetKind::Layer(1) => self.img_l1,
            TargetKind::Layer(2) => self.img_l2,
            TargetKind::Layer(3) => self.img_l3,
            TargetKind::Layer(slot) => self.layer_pool[slot - 4].img,
            TargetKind::Surface(slot) => self.surface_pool[slot].img,
            TargetKind::Sized(idx) => self.sized_pool[idx].img,
            TargetKind::Mask => self.img_m,
        }
    }

    pub(super) fn target_view(&self, kind: TargetKind) -> vk::ImageView {
        match kind {
            TargetKind::Main => self.view_t,
            TargetKind::Layer(0) => self.view_l0,
            TargetKind::Layer(1) => self.view_l1,
            TargetKind::Layer(2) => self.view_l2,
            TargetKind::Layer(3) => self.view_l3,
            TargetKind::Layer(slot) => self.layer_pool[slot - 4].view,
            TargetKind::Surface(slot) => self.surface_pool[slot].view,
            TargetKind::Sized(idx) => self.sized_pool[idx].view,
            TargetKind::Mask => self.view_m,
        }
    }

    pub(super) fn stencil_img_for(&self, kind: TargetKind) -> vk::Image {
        match kind {
            TargetKind::Main => self.stencil_t,
            TargetKind::Layer(0) => self.stencil_l0,
            TargetKind::Layer(1) => self.stencil_l1,
            TargetKind::Layer(2) => self.stencil_l2,
            TargetKind::Layer(3) => self.stencil_l3,
            TargetKind::Layer(slot) => self.layer_pool[slot - 4].stencil,
            TargetKind::Surface(slot) => self.surface_pool[slot].stencil,
            TargetKind::Sized(idx) => self.sized_pool[idx].stencil,
            TargetKind::Mask => self.stencil_m,
        }
    }

    /// F-124: lazily create surface pool entries up to `slot`
    /// (full-surface color+stencil targets, frame-init pattern).
    /// F-272 (eval D-43): named-surface targets validated to an
    /// exact extent (slot replaced on mismatch, mirroring
    /// `ensure_layer` creation via `make_pool_target`).
    pub(super) fn ensure_surface(&mut self, ctx: &VkContext, slot: usize, dims: LayerDims) -> bool {
        while self.surface_pool.len() <= slot {
            match self.make_pool_target(ctx, dims.0, dims.1, dims.2, dims.3) {
                Some(t) => self.surface_pool.push(t),
                None => return false,
            }
        }
        let stale = {
            let t = &self.surface_pool[slot];
            t.w != dims.0.max(1) || t.h != dims.1.max(1) || t.ox != dims.2 || t.oy != dims.3
        };
        if stale {
            // Build the replacement first so a failed allocation keeps the
            // existing target intact instead of leaving a dangling entry.
            let Some(t) = self.make_pool_target(ctx, dims.0, dims.1, dims.2, dims.3) else {
                return false;
            };
            // SAFETY: device live; handles owned by the replaced entry.
            unsafe {
                let old = &self.surface_pool[slot];
                destroy_target_parts(
                    ctx.device(),
                    Some(old.img),
                    Some(old.mem),
                    Some(old.view),
                    Some(old.stencil),
                    Some(old.stencil_mem),
                    Some(old.stencil_view),
                    Some(old.fb),
                );
            }
            self.surface_pool[slot] = t;
        }
        true
    }

    /// Lazily create extended layer-pool targets (slots >= 4)
    /// up to `slot`, mirroring `ensure_surface`; slots 0..4 use the
    /// fixed fields. The Kawase set for each pooled target is
    /// allocated on creation. Returns false on allocation failure
    /// (caller draws the layer unisolated).
    pub(super) fn ensure_layer(&mut self, ctx: &VkContext, slot: usize) -> bool {
        if slot < 4 {
            return true;
        }
        let device = ctx.device();
        let (w, h) = (self.width.max(1), self.height.max(1));
        while self.layer_pool.len() <= slot - 4 {
            let Some(t) = self.make_pool_target(ctx, w, h, 0.0, 0.0) else {
                return false;
            };
            let view = t.view;
            match self.desc.alloc_kawase_set(device, view) {
                Some(set) => {
                    self.layer_pool_sets.push(set);
                    self.layer_pool.push(t);
                }
                None => {
                    // SAFETY: handles were just created here and are not
                    // referenced by any other object.
                    unsafe {
                        destroy_target_parts(
                            device,
                            Some(t.img),
                            Some(t.mem),
                            Some(t.view),
                            Some(t.stencil),
                            Some(t.stencil_mem),
                            Some(t.stencil_view),
                            Some(t.fb),
                        );
                    }
                    return false;
                }
            }
        }
        true
    }

    /// D-31: create one color+stencil pool target at an exact size
    /// (mirrors the `ensure_layer` creation pattern).
    fn make_pool_target(
        &self,
        ctx: &VkContext,
        w: u32,
        h: u32,
        ox: f32,
        oy: f32,
    ) -> Option<crate::frame::SurfaceTarget> {
        let device = ctx.device();
        let mut guard = TargetBuild {
            device,
            img: None,
            mem: None,
            view: None,
            stencil: None,
            stencil_mem: None,
            stencil_view: None,
            fb: None,
        };
        // SAFETY: device live; objects owned by the returned entry, and the
        // guard destroys the partial set on any early `?` below.
        unsafe {
            let (img, mem) = ctx.create_image(w, h).ok()?;
            guard.img = Some(img);
            guard.mem = Some(mem);
            let view = device
                .create_image_view(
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
                )
                .ok()?;
            guard.view = Some(view);
            let (stencil, stencil_mem) = ctx.create_stencil_image(w, h).ok()?;
            guard.stencil = Some(stencil);
            guard.stencil_mem = Some(stencil_mem);
            let stencil_view = device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(stencil)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(vk::Format::D24_UNORM_S8_UINT)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::DEPTH
                                | vk::ImageAspectFlags::STENCIL,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        }),
                    None,
                )
                .ok()?;
            guard.stencil_view = Some(stencil_view);
            let fb = device
                .create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(self.render_pass)
                        .attachments(&[view, stencil_view])
                        .width(w)
                        .height(h)
                        .layers(1),
                    None,
                )
                .ok()?;
            // Every field is taken, so the guard's Drop becomes a no-op.
            // `?` avoids a panic path; all fields were set above.
            Some(crate::frame::SurfaceTarget {
                img: guard.img.take()?,
                mem: guard.mem.take()?,
                view: guard.view.take()?,
                fb: guard.fb.take().unwrap_or(fb),
                stencil: guard.stencil.take()?,
                stencil_mem: guard.stencil_mem.take()?,
                stencil_view: guard.stencil_view.take()?,
                lc: vk::ImageLayout::UNDEFINED,
                lslc: vk::ImageLayout::UNDEFINED,
                w,
                h,
                ox,
                oy,
            })
        }
    }

    /// D-31: check out an exact-size sized-pool entry (creating it
    /// when no free entry of that size exists).
    /// F-270: check out an exact-size scratch entry (creating it
    /// with its Kawase set when no free entry of that size exists).
    pub(super) fn take_scratch(&mut self, ctx: &VkContext, w: u32, h: u32) -> Option<usize> {
        if let Some(idx) = self
            .scratch_pool
            .iter()
            .enumerate()
            .find(|(i, t)| !self.scratch_in_use[*i] && t.w == w && t.h == h)
            .map(|(i, _)| i)
        {
            self.scratch_in_use[idx] = true;
            return Some(idx);
        }
        let t = self.make_pool_target(ctx, w, h, 0.0, 0.0)?;
        let Some(set) = self.desc.alloc_kawase_set(ctx.device(), t.view) else {
            // SAFETY: handles just created above; destroy on alloc failure.
            unsafe {
                destroy_target_parts(
                    ctx.device(),
                    Some(t.img),
                    Some(t.mem),
                    Some(t.view),
                    Some(t.stencil),
                    Some(t.stencil_mem),
                    Some(t.stencil_view),
                    Some(t.fb),
                );
            }
            return None;
        };
        self.scratch_pool.push(t);
        self.scratch_sets.push(set);
        self.scratch_in_use.push(true);
        Some(self.scratch_pool.len() - 1)
    }

    pub(super) fn release_scratch(&mut self, idx: usize) {
        if let Some(u) = self.scratch_in_use.get_mut(idx) {
            *u = false;
        }
    }

    pub(super) fn take_sized_target(&mut self, ctx: &VkContext, dims: LayerDims) -> Option<usize> {
        let (w, h, ox, oy) = dims;
        if let Some(idx) = self
            .sized_pool
            .iter()
            .enumerate()
            .find(|(i, t)| {
                !self.sized_in_use[*i] && t.w == w && t.h == h && t.ox == ox && t.oy == oy
            })
            .map(|(i, _)| i)
        {
            self.sized_in_use[idx] = true;
            return Some(idx);
        }
        let t = self.make_pool_target(ctx, w, h, ox, oy)?;
        let Some(set) = self.desc.alloc_kawase_set(ctx.device(), t.view) else {
            // SAFETY: handles just created above; destroy on alloc failure.
            unsafe {
                destroy_target_parts(
                    ctx.device(),
                    Some(t.img),
                    Some(t.mem),
                    Some(t.view),
                    Some(t.stencil),
                    Some(t.stencil_mem),
                    Some(t.stencil_view),
                    Some(t.fb),
                );
            }
            return None;
        };
        self.sized_pool.push(t);
        self.sized_pool_sets.push(set);
        self.sized_in_use.push(true);
        Some(self.sized_pool.len() - 1)
    }

    pub(super) fn release_sized_target(&mut self, idx: usize) {
        if let Some(u) = self.sized_in_use.get_mut(idx) {
            *u = false;
        }
    }

    /// F-124: source-over blit of a pooled surface onto the
    /// current target via the PD blit pipeline (per-draw ubo +
    /// per-frame descriptor pool, destroyed after fence wait).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_surface_blit(
        &mut self,
        ctx: &VkContext,
        fb: vk::Framebuffer,
        slot: usize,
        stencil_ref: u32,
        dst_dims: LayerDims,
        blit_pool: &mut Option<vk::DescriptorPool>,
        custom_ubos: &mut Vec<(vk::Buffer, vk::DeviceMemory)>,
    ) {
        let device = ctx.device();
        let Some(entry) = self.surface_pool.get(slot) else {
            return;
        };
        let (src_img, src_view, sw, sh, sox, soy) =
            (entry.img, entry.view, entry.w, entry.h, entry.ox, entry.oy);
        let (w, h) = (dst_dims.0, dst_dims.1);
        // SAFETY: recording contract as in composite_pass.
        unsafe {
            transition(
                device,
                self.cmd,
                src_img,
                self.layout_for(src_img),
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            );
            // Push struct: kind 0 plain sample, opacity 1.
            let mut pc = [0u32; 68];
            pc[1] = 1.0f32.to_bits();
            pc[6] = (1.0 / dst_dims.0.max(1) as f32).to_bits();
            pc[7] = (1.0 / dst_dims.1.max(1) as f32).to_bits();
            let ubo = match ctx.create_buffer(
                176,
                vk::BufferUsageFlags::UNIFORM_BUFFER,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            ) {
                Ok(pair) => pair,
                Err(_) => return,
            };
            if ctx.write_mapped(ubo.1, bytemuck::cast_slice(&pc)).is_err() {
                device.destroy_buffer(ubo.0, None);
                device.free_memory(ubo.1, None);
                return;
            }
            custom_ubos.push(ubo);
            if blit_pool.is_none() {
                let pool = device.create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(64)
                        .pool_sizes(&[
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::UNIFORM_BUFFER,
                                descriptor_count: 64,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLED_IMAGE,
                                descriptor_count: 192,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLER,
                                descriptor_count: 64,
                            },
                        ]),
                    None,
                );
                match pool {
                    Ok(p) => *blit_pool = Some(p),
                    Err(_) => return,
                }
            }
            let pool = match *blit_pool {
                Some(p) => p,
                None => return,
            };
            let sets = match device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pool)
                    .set_layouts(std::slice::from_ref(&self.desc.blit_set_layout)),
            ) {
                Ok(mut s) if !s.is_empty() => s.remove(0),
                _ => return,
            };
            let ubo_info = vk::DescriptorBufferInfo::default()
                .buffer(ubo.0)
                .offset(0)
                .range(176);
            let img_info = vk::DescriptorImageInfo::default()
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .image_view(src_view)
                .sampler(self.desc.sampler);
            device.update_descriptor_sets(
                &[
                    vk::WriteDescriptorSet::default()
                        .dst_set(sets)
                        .dst_binding(0)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                        .buffer_info(std::slice::from_ref(&ubo_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(sets)
                        .dst_binding(1)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(std::slice::from_ref(&img_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(sets)
                        .dst_binding(2)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(std::slice::from_ref(&img_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(sets)
                        .dst_binding(3)
                        .descriptor_type(vk::DescriptorType::SAMPLER)
                        .image_info(std::slice::from_ref(&img_info)),
                ],
                &[],
            );
            begin_on(device, self.cmd, self.render_pass, fb, w, h);
            device.cmd_bind_pipeline(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.blit_pd[pd_blend_index(bitras_core::scene::BlendMode::SourceOver)],
            );
            device.cmd_set_stencil_reference(
                self.cmd,
                vk::StencilFaceFlags::FRONT_AND_BACK,
                stencil_ref,
            );
            device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.blit_layout,
                0,
                &[sets],
                &[0],
            );
            // F-272: blit at the surface's recorded origin rect
            // expressed in dst texels (texel-aligned at any extent).
            device.cmd_set_viewport(
                self.cmd,
                0,
                &[vk::Viewport {
                    x: sox - dst_dims.2,
                    y: soy - dst_dims.3,
                    width: sw as f32,
                    height: sh as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            let (x0, y0) = ((sox - dst_dims.2).max(0.0), (soy - dst_dims.3).max(0.0));
            let (x1, y1) = (
                (sox - dst_dims.2 + sw as f32).min(dst_dims.0 as f32),
                (soy - dst_dims.3 + sh as f32).min(dst_dims.1 as f32),
            );
            let (mut sx0, mut sy0, mut sx1, mut sy1) = (x0, y0, x1, y1);
            if let Some((dx2, dy2, dw2, dh2)) = self.damage_scissor {
                sx0 = sx0.max(dx2 as f32 - dst_dims.2);
                sy0 = sy0.max(dy2 as f32 - dst_dims.3);
                sx1 = sx1.min(dx2 as f32 - dst_dims.2 + dw2 as f32);
                sy1 = sy1.min(dy2 as f32 - dst_dims.3 + dh2 as f32);
            }
            if sx1 > sx0 && sy1 > sy0 {
                device.cmd_set_scissor(
                    self.cmd,
                    0,
                    &[vk::Rect2D {
                        offset: vk::Offset2D {
                            x: sx0 as i32,
                            y: sy0 as i32,
                        },
                        extent: vk::Extent2D {
                            width: (sx1 - sx0) as u32,
                            height: (sy1 - sy0) as u32,
                        },
                    }],
                );
                device.cmd_draw(self.cmd, 3, 1, 0, 0);
            }
            device.cmd_end_render_pass(self.cmd);
            transition(
                device,
                self.cmd,
                src_img,
                self.layout_for(src_img),
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            );
        }
    }

    pub(super) fn layout_for(&mut self, img: vk::Image) -> &mut vk::ImageLayout {
        if let Some(e) = self
            .surface_pool
            .iter_mut()
            .find(|e| e.img.as_raw() == img.as_raw())
        {
            return &mut e.lc;
        }
        if let Some(e) = self
            .layer_pool
            .iter_mut()
            .find(|e| e.img.as_raw() == img.as_raw())
        {
            return &mut e.lc;
        }
        if let Some(e) = self
            .sized_pool
            .iter_mut()
            .find(|e| e.img.as_raw() == img.as_raw())
        {
            return &mut e.lc;
        }
        if let Some(e) = self
            .scratch_pool
            .iter_mut()
            .find(|e| e.img.as_raw() == img.as_raw())
        {
            return &mut e.lc;
        }
        match img.as_raw() {
            v if v == self.img_a.as_raw() => &mut self.la,
            v if v == self.img_b.as_raw() => &mut self.lb,
            v if v == self.img_l0.as_raw() => &mut self.ll0,
            v if v == self.img_l1.as_raw() => &mut self.ll1,
            v if v == self.img_l2.as_raw() => &mut self.ll2,
            v if v == self.img_l3.as_raw() => &mut self.ll3,
            v if v == self.img_m.as_raw() => &mut self.lm,
            _ => &mut self.lt,
        }
    }

    pub(super) fn stencil_layout_for(&mut self, img: vk::Image) -> &mut vk::ImageLayout {
        if let Some(e) = self
            .surface_pool
            .iter_mut()
            .find(|e| e.stencil.as_raw() == img.as_raw())
        {
            return &mut e.lslc;
        }
        if let Some(e) = self
            .layer_pool
            .iter_mut()
            .find(|e| e.stencil.as_raw() == img.as_raw())
        {
            return &mut e.lslc;
        }
        if let Some(e) = self
            .sized_pool
            .iter_mut()
            .find(|e| e.stencil.as_raw() == img.as_raw())
        {
            return &mut e.lslc;
        }
        if let Some(e) = self
            .scratch_pool
            .iter_mut()
            .find(|e| e.stencil.as_raw() == img.as_raw())
        {
            return &mut e.lslc;
        }
        match img.as_raw() {
            v if v == self.stencil_a.as_raw() => &mut self.lsa,
            v if v == self.stencil_b.as_raw() => &mut self.lsb,
            v if v == self.stencil_l0.as_raw() => &mut self.lsl0,
            v if v == self.stencil_l1.as_raw() => &mut self.lsl1,
            v if v == self.stencil_l2.as_raw() => &mut self.lsl2,
            v if v == self.stencil_l3.as_raw() => &mut self.lsl3,
            v if v == self.stencil_m.as_raw() => &mut self.lsm,
            _ => &mut self.lst,
        }
    }

    pub(super) fn kawase_set_for_layer(&self, slot: usize) -> vk::DescriptorSet {
        match slot {
            0 => self.desc.set_l0k,
            1 => self.desc.set_l1k,
            2 => self.desc.set_l2k,
            3 => self.desc.set_l3k,
            _ => self.layer_pool_sets[slot - 4],
        }
    }
    /// Record glyph-atlas uploads + stencil clear for this frame
    /// (split from `render_frame`, WP-19 pure move).
    pub(super) fn record_atlas_uploads(
        &mut self,
        ctx: &VkContext,
        atlas: &AtlasUpload<'_>,
        color_atlas: &AtlasUpload<'_>,
        atlas_uploads: &mut Vec<crate::frame::AtlasUploadPack>,
    ) {
        // Clip masks start at zero every frame. This must precede the
        // first render pass: the attachment layout is declared (not
        // transitioned) by the pass, so the barrier happens here.
        // SAFETY: live device, command buffer is recording (see
        // `clear_clip_stencil`'s contract).
        unsafe { self.clear_clip_stencil(ctx) }

        // Glyph atlases: upload dirty rects (transition -> copy -> back
        // to SHADER_READ) so the text pass can sample them.
        let (cmd, staging, staging_mem) = (self.cmd, self.atlas_staging, self.atlas_staging_mem);
        // D-1: both atlases share one staging buffer, so they must share
        // one rolling offset. Resetting it per atlas let the second
        // upload overwrite the first atlas's staged bytes before submit
        // (the mono copies then read colour-atlas bytes).
        let mut atlas_staging_offset: u64 = 0;
        Self::upload_atlas(
            ctx,
            cmd,
            staging,
            staging_mem,
            &mut atlas_staging_offset,
            atlas,
            self.atlas_img,
            &mut self.latlas,
        );
        Self::upload_atlas(
            ctx,
            cmd,
            staging,
            staging_mem,
            &mut atlas_staging_offset,
            color_atlas,
            self.color_atlas_img,
            &mut self.lcolor_atlas,
        );

        // F-086: shared image-atlas pack uploads for this frame.
        if let Err(e) = self.upload_atlas_packs(ctx, atlas_uploads) {
            bitras_core::bitras_warn!(
                "[bitras/vulkan] atlas pack upload failed ({e}); atlas draws skipped"
            );
        }
    }
    /// Upload newly cached image textures (transition -> copy ->
    /// SHADER_READ) for this frame (split from `render_frame`).
    ///
    /// # Safety
    /// Caller must be recording `self.cmd` on a live device (the
    /// render_frame unsafe block guarantees both).
    pub(super) unsafe fn record_pending_images(&mut self, device: &ash::Device) {
        // SAFETY: same contract as the caller (see above).
        // New image textures: transition -> buffer copy -> SHADER_READ.
        for i in 0..self.pending_image_staging.len() {
            let (staging, _, id) = self.pending_image_staging[i];
            if let Some(img) = self.image_cache.get_mut(&id) {
                transition(
                    device,
                    self.cmd,
                    img.image,
                    &mut img.layout,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                );
                copy_buffer_to_image(
                    device, self.cmd, staging, img.image, 0, img.width, 0, 0, img.width, img.height,
                );
                if img.mip_levels > 1 {
                    // F-072: generate the chain level by level;
                    // per-level barriers leave every level in
                    // SHADER_READ (tracked layout updated by hand).
                    let (iw, ih, levels) = (img.width, img.height, img.mip_levels);
                    for level in 1..levels {
                        let (sw, sh) = ((iw >> (level - 1)).max(1), (ih >> (level - 1)).max(1));
                        let (dw, dh) = ((iw >> level).max(1), (ih >> level).max(1));
                        barrier_level(
                            device,
                            self.cmd,
                            img.image,
                            level - 1,
                            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        );
                        barrier_level(
                            device,
                            self.cmd,
                            img.image,
                            level,
                            vk::ImageLayout::UNDEFINED,
                            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        );
                        blit_mip_level(device, self.cmd, img.image, level - 1, sw, sh, dw, dh);
                        barrier_level(
                            device,
                            self.cmd,
                            img.image,
                            level - 1,
                            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        );
                    }
                    barrier_level(
                        device,
                        self.cmd,
                        img.image,
                        levels - 1,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    );
                    img.layout = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
                } else {
                    transition(
                        device,
                        self.cmd,
                        img.image,
                        &mut img.layout,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    );
                }
            }
        }
    }
}
