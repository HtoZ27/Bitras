//! Frame replay loop for `VkFrame::render_frame` (split
//! from `record.rs`, WP-19 pure move).

use super::draw::ReplayHeads;
use super::*;

impl VkFrame {
    /// Replay the sorted event stream and submit (split from
    /// `render_frame`, WP-19 pure move; phase 3 of the frame
    /// record).
    ///
    /// # Safety
    /// Caller is inside the frame's unsafe recording block on a
    /// live device with `self.cmd` begun; `heads`/`ops` slices
    /// borrow the caller's frame inputs for the call duration.
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn replay_events(
        &mut self,
        ctx: &VkContext,
        device: &ash::Device,
        heads: ReplayHeads,
        ops: &[GlassOp],
        lit_ops: &[LitGlassOp],
        custom_ops: &[CustomShaderOp],
        surface_ops: &[crate::frame::SurfaceOp],
        clip_ops: &[ClipOp],
        image_ops: &[ImageOp],
        text_ops: &[TextOp],
        layer_ops: &[crate::frame::LayerOp],
        mask_ops: &[crate::frame::MaskOp],
        sized_takes: &std::collections::HashMap<usize, (Option<usize>, LayerDims)>,
        blur_layer_slots: &[Option<u32>],
        lit_sets: &[vk::DescriptorSet],
        w: u32,
        h: u32,
    ) -> Result<(), VulkanError> {
        // F-123: per-frame descriptor pool + uniform buffers for
        // custom draws (destroyed after the fence wait below).
        let mut custom_pool: Option<vk::DescriptorPool> = None;
        let mut surface_blit_pool: Option<vk::DescriptorPool> = None;
        let mut custom_ubos: Vec<(vk::Buffer, vk::DeviceMemory)> = Vec::new();
        let ReplayHeads {
            total_verts,
            clip_first,
            text_first,
            image_first,
            events,
        } = heads;
        let mut drawn_verts = 0u32;
        let mut clip_depth = 0u32;
        let sr = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
        let ca = vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL;
        let lit_base: u32 =
            ops.len() as u32 + blur_layer_slots.iter().filter(|b| b.is_some()).count() as u32;

        // F-038 layer/mask target stack over the replay.
        let mut cur_kind = TargetKind::Main;
        let mut target_stack: Vec<StackEntry> = Vec::new();
        // F-269: extent of the target to restore after a pop
        // (nearest Layer entry below the top; mask/surface and
        // pass-through entries carry the surface extent unless
        // a sized layer sits beneath them).
        let stack_dims = |stack: &[StackEntry]| -> LayerDims {
            for e in stack.iter().rev() {
                if let StackEntry::Layer { dims, .. } = e {
                    return *dims;
                }
            }
            (w, h, 0.0, 0.0)
        };
        let mut pending_mask: u8 = 0;
        let mut blit_slot: u32 = 0;

        for &(offset, _order, kind, idx) in &events {
            let end = (offset as u32).min(total_verts);
            if end > drawn_verts {
                let fb = self.target_fb(cur_kind);
                self.draw_color_range(ctx, fb, drawn_verts, end - drawn_verts, clip_depth);
                drawn_verts = end;
            }

            if kind == 0 {
                let c = clip_ops[idx];
                let first = clip_first + c.first;
                if c.push {
                    self.draw_clip_range(
                        ctx,
                        self.target_fb(cur_kind),
                        first,
                        c.count,
                        true,
                        clip_depth,
                    );
                    clip_depth += 1;
                } else if clip_depth > 0 {
                    self.draw_clip_range(
                        ctx,
                        self.target_fb(cur_kind),
                        first,
                        c.count,
                        false,
                        clip_depth,
                    );
                    clip_depth -= 1;
                }
                continue;
            }

            if kind == 2 {
                let op = image_ops[idx];
                // F-086: atlas ops bind the shared atlas set.
                if op.atlas {
                    let first = image_first + op.first;
                    self.draw_image_range_atlas(
                        ctx,
                        self.target_fb(cur_kind),
                        first,
                        6,
                        clip_depth,
                        op.nearest,
                    );
                } else if let Some(img) = self.image_cache.get(&op.handle) {
                    let first = image_first + op.first;
                    self.draw_image_range(
                        ctx,
                        self.target_fb(cur_kind),
                        img,
                        first,
                        6,
                        clip_depth,
                        op.nearest,
                        op.mipmapped,
                    );
                }
                continue;
            }

            if kind == 3 {
                let op = text_ops[idx];
                let first = text_first + op.first;
                self.draw_text_range(
                    ctx,
                    self.target_fb(cur_kind),
                    first,
                    op.count,
                    clip_depth,
                    op.sdf,
                    op.color,
                );
                continue;
            }

            if kind == 4 {
                let depth_layers = target_stack
                    .iter()
                    .filter(|e| matches!(e, StackEntry::Layer { .. }))
                    .count();
                let entry_take = sized_takes.get(&idx).copied();
                let (pool_idx, entry_dims) = match entry_take {
                    Some((pool, dims)) => (pool, dims),
                    None => (None, stack_dims(&target_stack)),
                };
                let use_pool = depth_layers < 16 && pool_idx.is_some();
                if depth_layers >= 16 || (!use_pool && !self.ensure_layer(ctx, depth_layers)) {
                    static WARNED: std::sync::Once = std::sync::Once::new();
                    WARNED.call_once(|| {
                        bitras_core::bitras_warn!(
                            "[bitras/vulkan] layer nesting deeper than 16; layer drawn unisolated"
                        );
                    });
                    target_stack.push(StackEntry::Pass);
                } else if let Some(pool_idx) = pool_idx {
                    // D-31: verts for this subtree were rewritten
                    // into target texel coords during assembly.
                    self.cur_dims = (entry_dims.0, entry_dims.1);
                    self.cur_origin = (entry_dims.2, entry_dims.3);
                    self.clear_target(device, TargetKind::Sized(pool_idx));
                    target_stack.push(StackEntry::Layer {
                        parent: cur_kind,
                        saved_depth: clip_depth,
                        slot: depth_layers,
                        op: Box::new(layer_ops[idx]),
                        blur_slot_base: blur_layer_slots[idx],
                        dims: entry_dims,
                        pool_idx: Some(pool_idx),
                    });
                    cur_kind = TargetKind::Sized(pool_idx);
                    clip_depth = 0;
                } else {
                    self.cur_dims = (w, h);
                    self.cur_origin = (0.0, 0.0);
                    self.clear_target(device, TargetKind::Layer(depth_layers));
                    target_stack.push(StackEntry::Layer {
                        parent: cur_kind,
                        saved_depth: clip_depth,
                        slot: depth_layers,
                        op: Box::new(layer_ops[idx]),
                        blur_slot_base: blur_layer_slots[idx],
                        dims: entry_dims,
                        pool_idx: None,
                    });
                    cur_kind = TargetKind::Layer(depth_layers);
                    clip_depth = 0;
                }
                continue;
            }

            if kind == 5 {
                if let Some(StackEntry::Layer {
                    parent,
                    saved_depth,
                    slot,
                    op,
                    blur_slot_base,
                    dims,
                    pool_idx,
                }) = target_stack.pop()
                {
                    // Pending masks are aligned at any extent:
                    // mask content renders top-left texel-aligned
                    // (transformed verts) into the full-size mask
                    // target and samples back across the layer
                    // viewport (F-272).
                    let parent_dims = stack_dims(&target_stack);
                    self.composite_layer(
                        ctx,
                        device,
                        blit_slot,
                        &op,
                        slot,
                        parent,
                        saved_depth,
                        blur_slot_base,
                        pending_mask,
                        dims,
                        parent_dims,
                        pool_idx,
                        &mut surface_blit_pool,
                        &mut custom_ubos,
                    )?;
                    if let Some(pi) = pool_idx {
                        self.release_sized_target(pi);
                    }
                    self.cur_dims = (parent_dims.0, parent_dims.1);
                    self.cur_origin = (parent_dims.2, parent_dims.3);
                    pending_mask = 0;
                    blit_slot = blit_slot.saturating_add(1);
                    cur_kind = parent;
                    clip_depth = saved_depth;
                }
                continue;
            }

            if kind == 6 {
                if target_stack
                    .iter()
                    .any(|e| matches!(e, StackEntry::Mask { .. }))
                {
                    target_stack.push(StackEntry::Pass);
                } else {
                    self.clear_target(device, TargetKind::Mask);
                    target_stack.push(StackEntry::Mask {
                        parent: cur_kind,
                        saved_depth: clip_depth,
                        alpha: mask_ops[idx].alpha,
                    });
                    cur_kind = TargetKind::Mask;
                    clip_depth = 0;
                }
                continue;
            }

            if kind == 7 {
                if let Some(StackEntry::Mask {
                    parent,
                    saved_depth,
                    alpha,
                }) = target_stack.pop()
                {
                    let mimg = self.target_img(TargetKind::Mask);
                    transition(device, self.cmd, mimg, self.layout_for(mimg), sr);
                    cur_kind = parent;
                    clip_depth = saved_depth;
                    self.cur_dims = {
                        let d = stack_dims(&target_stack);
                        (d.0, d.1)
                    };
                    self.cur_origin = {
                        let d = stack_dims(&target_stack);
                        (d.2, d.3)
                    };
                    pending_mask = if alpha { 2 } else { 1 };
                }
                continue;
            }

            if kind == 8 {
                let op = &custom_ops[idx];
                let fb = self.target_fb(cur_kind);
                self.draw_custom_shader(
                    ctx,
                    fb,
                    op,
                    clip_depth,
                    w,
                    h,
                    &mut custom_pool,
                    &mut custom_ubos,
                );
                continue;
            }

            if kind == 9 {
                let slot = surface_ops[idx].slot as usize;
                if self.ensure_surface(
                    ctx,
                    slot,
                    (
                        self.cur_dims.0,
                        self.cur_dims.1,
                        self.cur_origin.0,
                        self.cur_origin.1,
                    ),
                ) {
                    self.clear_target(device, TargetKind::Surface(slot));
                    target_stack.push(StackEntry::Surface {
                        parent: cur_kind,
                        saved_depth: clip_depth,
                        slot,
                    });
                    cur_kind = TargetKind::Surface(slot);
                    clip_depth = 0;
                } else {
                    // Keep the stack balanced so the matching close (kind 10)
                    // pops this pass-through entry instead of an enclosing
                    // layer/mask entry.
                    target_stack.push(StackEntry::Pass);
                }
                continue;
            }

            if kind == 10 {
                if let Some(StackEntry::Surface {
                    parent,
                    saved_depth,
                    slot,
                }) = target_stack.pop()
                {
                    let _ = slot;
                    cur_kind = parent;
                    clip_depth = saved_depth;
                    self.cur_dims = {
                        let d = stack_dims(&target_stack);
                        (d.0, d.1)
                    };
                    self.cur_origin = {
                        let d = stack_dims(&target_stack);
                        (d.2, d.3)
                    };
                }
                continue;
            }

            if kind == 11 {
                let slot = surface_ops[idx].slot as usize;
                let fb = self.target_fb(cur_kind);
                self.draw_surface_blit(
                    ctx,
                    fb,
                    slot,
                    clip_depth,
                    (
                        self.cur_dims.0,
                        self.cur_dims.1,
                        self.cur_origin.0,
                        self.cur_origin.1,
                    ),
                    &mut surface_blit_pool,
                    &mut custom_ubos,
                );
                continue;
            }

            // Glass (kind 1) and lit glass (kind 12) share the
            // backdrop blur; only the composite pass differs.
            let lit = kind == 12;
            let (op_rect, op_blur, op_backdrop_key) = if lit {
                let op = &lit_ops[idx];
                (op.rect, op.blur_radius, op.backdrop_key)
            } else {
                let op = &ops[idx];
                (op.rect, op.blur_radius, op.backdrop_key)
            };
            let slot_idx = if lit { lit_base as usize + idx } else { idx };
            let src_img = self.target_img(cur_kind);
            let src_fb = self.target_fb(cur_kind);
            // F-110: backdrop blur cache (command-prefix key).
            let cache_key = {
                let mut h = op_backdrop_key;
                for v in [op_rect.x, op_rect.y, op_rect.width, op_rect.height, op_blur] {
                    h ^= u64::from(v.to_bits());
                    h = h.wrapping_mul(0x100000001b3);
                }
                h ^= (u64::from(w) << 32) | h;
                h
            };
            // F-119: multi-entry LRU lookup (was single-entry).
            let hit_pos = if cache_key != 0 {
                self.glass_cache.iter().position(|e| e.key == cache_key)
            } else {
                None
            };
            let physical = lit && lit_ops[idx].optics.sanitized().physical;
            if physical {
                // Sharp full-frame backdrop copy into A (no Kawase,
                // no cache): the slab traces against it directly.
                transition(
                    device,
                    self.cmd,
                    src_img,
                    self.layout_for(src_img),
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                );
                transition(
                    device,
                    self.cmd,
                    self.img_a,
                    &mut self.la,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                );
                copy_image(device, self.cmd, src_img, self.img_a, w, h);
                transition(device, self.cmd, self.img_a, &mut self.la, sr);
                transition(device, self.cmd, src_img, self.layout_for(src_img), ca);
                self.build_phys_pyramid(ctx, device, w, h)?;
                let op = &lit_ops[idx];
                self.composite_physical_pass(ctx, device, src_fb, op, slot_idx, w, h, clip_depth)?;
            } else if let Some(pos) = hit_pos {
                self.glass_cache_hits += 1;
                let entry = self.glass_cache.remove(pos);
                self.glass_cache.push(entry);
                let ei = self.glass_cache.len() - 1;
                let cimg = self.glass_cache[ei].img;
                transition(
                    device,
                    self.cmd,
                    cimg,
                    &mut self.glass_cache[ei].lc,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                );
                transition(
                    device,
                    self.cmd,
                    self.img_a,
                    &mut self.la,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                );
                copy_image(device, self.cmd, cimg, self.img_a, w, h);
                transition(device, self.cmd, self.img_a, &mut self.la, sr);
                transition(device, self.cmd, cimg, &mut self.glass_cache[ei].lc, sr);
            } else {
                transition(
                    device,
                    self.cmd,
                    src_img,
                    self.layout_for(src_img),
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                );
                transition(
                    device,
                    self.cmd,
                    self.img_a,
                    &mut self.la,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                );
                copy_image(device, self.cmd, src_img, self.img_a, w, h);
                transition(device, self.cmd, self.img_a, &mut self.la, sr);
                transition(device, self.cmd, src_img, self.layout_for(src_img), ca);

                let offsets = kawase_offsets(op_blur.max(0.0));
                let mut src_is_a = true;
                // Every read sees SHADER_READ, every write COLOR_ATTACHMENT --
                // `transition` skips no-ops, so this stays correct for any
                // pass count without manual case analysis.
                for i in 0..offsets.len() {
                    let slot = ((slot_idx * 7 + i) as u32) * self.desc.kawase_stride;
                    if src_is_a {
                        transition(device, self.cmd, self.img_a, &mut self.la, sr);
                        transition(device, self.cmd, self.img_b, &mut self.lb, ca);
                        self.kawase_pass(device, self.desc.set_a, self.fb_b, slot, w, h);
                    } else {
                        transition(device, self.cmd, self.img_b, &mut self.lb, sr);
                        transition(device, self.cmd, self.img_a, &mut self.la, ca);
                        self.kawase_pass(device, self.desc.set_b, self.fb_a, slot, w, h);
                    }
                    src_is_a = !src_is_a;
                }
                if !src_is_a {
                    // Odd count: result sits in B -- identity-blit into A
                    // (slot 6 holds offset 0.0).
                    let slot = ((slot_idx * 7 + 6) as u32) * self.desc.kawase_stride;
                    transition(device, self.cmd, self.img_b, &mut self.lb, sr);
                    transition(device, self.cmd, self.img_a, &mut self.la, ca);
                    self.kawase_pass(device, self.desc.set_b, self.fb_a, slot, w, h);
                }
                // The blur result sits in A: move it to SHADER_READ for sampling.
                transition(device, self.cmd, self.img_a, &mut self.la, sr);
                if cache_key != 0 {
                    if let Some(ei) = self.glass_cache_ensure(ctx, cache_key, w, h) {
                        let cimg = self.glass_cache[ei].img;
                        transition(
                            device,
                            self.cmd,
                            self.img_a,
                            &mut self.la,
                            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        );
                        transition(
                            device,
                            self.cmd,
                            cimg,
                            &mut self.glass_cache[ei].lc,
                            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        );
                        copy_image(device, self.cmd, self.img_a, cimg, w, h);
                        transition(device, self.cmd, cimg, &mut self.glass_cache[ei].lc, sr);
                        transition(device, self.cmd, self.img_a, &mut self.la, sr);
                    }
                }
            }
            if physical {
                // Physical composite already drawn above; the
                // stylized lit composite must not overwrite it.
            } else if lit {
                let op = &lit_ops[idx];
                let set = lit_sets
                    .get(idx)
                    .copied()
                    .unwrap_or(vk::DescriptorSet::null());
                self.composite_lit_pass(ctx, device, src_fb, op, slot_idx, set, w, h, clip_depth)?;
            } else {
                let op = &ops[idx];
                self.composite_pass(device, src_fb, op, idx, w, h, clip_depth)?;
            }
        }

        // Geometry recorded after the last event stays on top.
        if total_verts > drawn_verts {
            let fb = self.target_fb(cur_kind);
            self.draw_color_range(ctx, fb, drawn_verts, total_verts - drawn_verts, clip_depth);
        }

        // Readback: target -> tight staging buffer.
        transition(
            device,
            self.cmd,
            self.img_t,
            &mut self.lt,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        );
        let region = vk::BufferImageCopy::default()
            .buffer_offset(0)
            .buffer_row_length(0)
            .buffer_image_height(0)
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_extent(vk::Extent3D {
                width: w,
                height: h,
                depth: 1,
            });
        device.cmd_copy_image_to_buffer(
            self.cmd,
            self.img_t,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            self.staging_buf,
            std::slice::from_ref(&region),
        );
        transition(
            device,
            self.cmd,
            self.img_t,
            &mut self.lt,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        );

        device
            .end_command_buffer(self.cmd)
            .map_err(|e| VulkanError::Other(format!("end_cmd: {e}")))?;
        device
            .queue_submit(
                self.queue,
                &[vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&self.cmd))],
                self.fence,
            )
            .map_err(|e| VulkanError::Other(format!("submit: {e}")))?;

        // F-158 frames-in-flight: do NOT fence-wait here. The
        // per-frame allocations this submission references are
        // parked on `self` and destroyed by `retire_previous`
        // once the fence signals (start of the next frame, or
        // frame Drop). `pending_image_staging` /
        // `pending_atlas_staging` already live on `self` in
        // exactly that state. Readback publishes at retire (or
        // on demand via `finish_pending`).
        self.pending_custom = std::mem::take(&mut custom_ubos);
        self.pending_custom_pool = custom_pool.take();
        self.pending_surface_pool = surface_blit_pool.take();
        Ok(())
    }
}
