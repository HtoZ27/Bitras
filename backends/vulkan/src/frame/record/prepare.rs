//! Vertex-buffer and uniform-slot preparation for
//! `VkFrame::render_frame` (split from `record.rs`, WP-19
//! pure move; phase 2 of the frame record).

use super::*;

/// Effective vertex slices after optional sized rewriting,
/// plus per-layer blur slot bases and lit-glass descriptor sets.
type PreparedFrame<'a> = (
    &'a [f32],
    &'a [f32],
    &'a [f32],
    Vec<Option<u32>>,
    Vec<vk::DescriptorSet>,
);

impl VkFrame {
    /// Combine the effective vertex slices into the host-visible
    /// vertex buffer, retire the previous submission, resolve new
    /// image-store entries and pre-write every uniform slot.
    /// Returns the effective (possibly rewritten) slices.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_buffers<'a>(
        &mut self,
        ctx: &VkContext,
        owned_verts: &'a Option<VertSets>,
        verts: &'a [f32],
        clip_verts: &'a [f32],
        text_verts: &'a [f32],
        image_verts: &'a [f32],
        ops: &[GlassOp],
        lit_ops: &[LitGlassOp],
        image_ops: &[ImageOp],
        layer_ops: &[crate::frame::LayerOp],
        sized_takes: &std::collections::HashMap<usize, (Option<usize>, LayerDims)>,
    ) -> Result<PreparedFrame<'a>, VulkanError> {
        let (w, h) = (self.width.max(1), self.height.max(1));
        let verts: &[f32] = owned_verts
            .as_ref()
            .map(|o| o.0.as_slice())
            .unwrap_or(verts);
        let clip_verts: &[f32] = owned_verts
            .as_ref()
            .map(|o| o.1.as_slice())
            .unwrap_or(clip_verts);
        let text_verts: &[f32] = owned_verts
            .as_ref()
            .map(|o| o.2.as_slice())
            .unwrap_or(text_verts);
        let image_verts: &[f32] = owned_verts
            .as_ref()
            .map(|o| o.3.as_slice())
            .unwrap_or(image_verts);

        let vert_bytes = bytemuck::cast_slice::<f32, u8>(verts);
        let clip_bytes = bytemuck::cast_slice::<f32, u8>(clip_verts);
        let text_bytes = bytemuck::cast_slice::<f32, u8>(text_verts);
        let image_bytes = bytemuck::cast_slice::<f32, u8>(image_verts);
        let all_verts = vert_bytes.len() + clip_bytes.len() + text_bytes.len() + image_bytes.len();
        if all_verts > MAX_VERT_BYTES {
            return Err(VulkanError::Other(format!(
                "frame has {all_verts} vertex bytes (cap {MAX_VERT_BYTES})"
            )));
        }
        // Vertex buffer layout: color verts, clip verts, text verts, image
        // verts. Each consumer derives its first vertex from the lengths.
        let mut combined = Vec::with_capacity(all_verts);
        combined.extend_from_slice(vert_bytes);
        combined.extend_from_slice(clip_bytes);
        combined.extend_from_slice(text_bytes);
        combined.extend_from_slice(image_bytes);
        // F-158 frames-in-flight: retire the previous submission
        // (fence wait + readback publish + per-frame allocation
        // teardown) BEFORE rewriting any host-visible buffer. The
        // CPU command-stream build that preceded this call overlapped
        // the previous GPU frame instead of stalling on it.
        self.retire_previous(ctx)?;
        // Bound the physical-pyramid pool: keep the 4 most recent
        // backdrop sizes (the previous submission has retired, so
        // destroying the evicted pyramids cannot strand recorded uses).
        let device = ctx.device();
        if self.phys_pyramids.len() > 4 {
            let excess = self.phys_pyramids.len() - 4;
            let mut evicted: Vec<_> = self.phys_pyramids.drain(..excess).collect();
            for pyr in evicted.iter_mut() {
                pyr.destroy(device);
            }
        }
        // SAFETY: retire_previous waited the previous scene fence, so no
        // submitted command buffer references sets from this pool.
        unsafe {
            device
                .reset_descriptor_pool(self.desc.lit_pool, vk::DescriptorPoolResetFlags::empty())
                .map_err(|e| VulkanError::Other(format!("reset lit_pool: {e:?}")))?;
            device
                .reset_descriptor_pool(self.desc.phys_pool, vk::DescriptorPoolResetFlags::empty())
                .map_err(|e| VulkanError::Other(format!("reset phys_pool: {e:?}")))?;
        }
        ctx.write_mapped(self.vert_mem, &combined)?;

        // Resolve any new image-store entries before recording: the copies
        // are recorded below, right after the command buffer starts.
        self.prune_image_cache(ctx);
        let mut seen = std::collections::HashSet::new();
        for op in image_ops {
            // F-086: atlas ops upload through the pack queue, not here.
            if op.atlas {
                continue;
            }
            if self.image_cache.contains_key(&op.handle) || !seen.insert(op.handle) {
                continue;
            }
            let data = bitras_core::image_store::get_image(op.handle);
            if let Some((iw, ih, pixels)) = data {
                if let Err(e) = self.cache_image(ctx, op.handle, iw, ih, &pixels) {
                    bitras_core::bitras_warn!(
                        "[bitras/vulkan] image upload failed for handle {} ({e}); skipping",
                        op.handle
                    );
                }
            }
        }

        // Pre-write every uniform slot (values are fixed before submit, so no
        // pass ever reads another pass's values). Kawase: 7 slots per op
        // (schedule offsets + an offset-0 parity slot); composite: 1 per op.
        // F-038: layer blur ops get Kawase slots after the glass slots.
        let blur_layer_slots: Vec<Option<u32>> = {
            let mut base = ops.len() as u32;
            layer_ops
                .iter()
                .map(|op| {
                    if op.push && op.blur > 0.0 {
                        let b = base;
                        base += 1;
                        Some(b)
                    } else {
                        None
                    }
                })
                .collect()
        };
        let lit_base: u32 =
            ops.len() as u32 + blur_layer_slots.iter().filter(|b| b.is_some()).count() as u32;
        let total_slots = lit_base as usize + lit_ops.len();
        let grew_slots = self
            .desc
            .ensure_slots(ctx, self.view_a, self.view_b, total_slots)?;
        if grew_slots {
            // Every persistent Kawase set must follow the new buffer:
            // fixed layer sets, pooled layer sets, and pooled scratch/sized
            // sets all bound the previous (now destroyed) kawase_buf.
            let device = ctx.device();
            let d = &self.desc;
            d.rebind_kawase_set(device, d.set_l0k, self.view_l0);
            d.rebind_kawase_set(device, d.set_l1k, self.view_l1);
            d.rebind_kawase_set(device, d.set_l2k, self.view_l2);
            d.rebind_kawase_set(device, d.set_l3k, self.view_l3);
            for (set, t) in self.layer_pool_sets.iter().zip(self.layer_pool.iter()) {
                d.rebind_kawase_set(device, *set, t.view);
            }
            for (set, t) in self.scratch_sets.iter().zip(self.scratch_pool.iter()) {
                d.rebind_kawase_set(device, *set, t.view);
            }
            for (set, t) in self.sized_pool_sets.iter().zip(self.sized_pool.iter()) {
                d.rebind_kawase_set(device, *set, t.view);
            }
        }
        // Each composited layer consumes two push-constant slots (composite
        // + mask-style). Size the buffer for every pop this frame can run so
        // >64 layers never alias one dynamic offset.
        let composites = layer_ops.iter().filter(|op| !op.push).count();
        self.desc.ensure_blit_slots(ctx, composites)?;
        let lit_sets: Vec<vk::DescriptorSet> = if lit_ops.is_empty() {
            Vec::new()
        } else {
            let layouts = vec![self.desc.lit_set_layout; lit_ops.len()];
            // SAFETY: lit_pool was just reset after retire_previous; the
            // allocation only uses live pool/layout handles.
            unsafe {
                device
                    .allocate_descriptor_sets(
                        &vk::DescriptorSetAllocateInfo::default()
                            .descriptor_pool(self.desc.lit_pool)
                            .set_layouts(&layouts),
                    )
                    .map_err(|e| VulkanError::Other(format!("lit sets: {e:?}")))?
            }
        };
        let proj = ortho(w as f32, h as f32);
        ctx.write_mapped(self.desc.proj_mem, bytemuck::cast_slice(&proj))?;
        {
            let mut kslots = vec![0u8; (self.desc.kawase_stride as usize) * 7 * total_slots.max(1)];
            let mut cslots = vec![0u8; (self.desc.comp_stride as usize) * total_slots.max(1)];
            let mut pslots = vec![0u8; (self.desc.phys_stride as usize) * total_slots.max(1)];
            for (j, op) in ops.iter().enumerate() {
                let offsets = kawase_offsets(op.blur_radius.max(0.0));
                for (i, off) in offsets.iter().enumerate().take(7) {
                    let slot = [1.0 / w as f32, 1.0 / h as f32, *off, 0.0f32];
                    let at = (j * 7 + i) * self.desc.kawase_stride as usize;
                    kslots[at..at + 16].copy_from_slice(bytemuck::cast_slice(&slot));
                }
                let radii = comp_slot_radius(op.border_radius);
                let c: [f32; 20] = [
                    op.rect.x,
                    op.rect.y,
                    op.rect.width,
                    op.rect.height,
                    op.tint.r,
                    op.tint.g,
                    op.tint.b,
                    op.tint.a,
                    op.border_radius[0].max(0.0),
                    1.0 / w as f32,
                    1.0 / h as f32,
                    1.0,
                    w as f32,
                    h as f32,
                    // F-064: surface.z carries the fresnel rim flag
                    // (0 for backdrop filters).
                    if op.fresnel { 1.0 } else { 0.0 },
                    0.0,
                    radii[0],
                    radii[1],
                    radii[2],
                    radii[3],
                ];
                let at = j * self.desc.comp_stride as usize;
                cslots[at..at + 80].copy_from_slice(bytemuck::cast_slice(&c));
            }
            for (li, op) in layer_ops.iter().enumerate() {
                if let Some(base) = blur_layer_slots[li] {
                    // F-270: sized blur layers sample at their own
                    // texel size, not the surface's.
                    let (tw, th) = sized_takes
                        .get(&li)
                        .map(|&(_, d)| (d.0, d.1))
                        .unwrap_or((w, h));
                    let offsets = kawase_offsets(op.blur.max(0.0));
                    for (i, off) in offsets.iter().enumerate().take(7) {
                        let slot = [1.0 / tw.max(1) as f32, 1.0 / th.max(1) as f32, *off, 0.0f32];
                        let at = ((base as usize) * 7 + i) * self.desc.kawase_stride as usize;
                        kslots[at..at + 16].copy_from_slice(bytemuck::cast_slice(&slot));
                    }
                }
            }
            for (j, op) in lit_ops.iter().enumerate() {
                let slot_idx = lit_base as usize + j;
                let offsets = kawase_offsets(op.blur_radius.max(0.0));
                for (i, off) in offsets.iter().enumerate().take(7) {
                    let slot = [1.0 / w as f32, 1.0 / h as f32, *off, 0.0f32];
                    let at = (slot_idx * 7 + i) * self.desc.kawase_stride as usize;
                    kslots[at..at + 16].copy_from_slice(bytemuck::cast_slice(&slot));
                }
                let u = lit_comp_uniforms(op, w, h);
                let at = slot_idx * self.desc.comp_stride as usize;
                cslots[at..at + 144].copy_from_slice(bytemuck::cast_slice(&u));
                if op.optics.sanitized().physical {
                    let pu = phys_uniforms(op, w, h, (0.0, 0.0));
                    let pat = slot_idx * self.desc.phys_stride as usize;
                    let bytes = bytemuck::bytes_of(&pu);
                    pslots[pat..pat + bytes.len()].copy_from_slice(bytes);
                }
            }
            ctx.write_mapped(self.desc.kawase_mem, &kslots)?;
            ctx.write_mapped(self.desc.comp_mem, &cslots)?;
            ctx.write_mapped(self.desc.phys_mem, &pslots)?;
        }

        // Tracked layouts live in `self` (persist across frames -- see
        // the field docs); every transition goes through `transition()`.

        Ok((verts, clip_verts, text_verts, blur_layer_slots, lit_sets))
    }
}
