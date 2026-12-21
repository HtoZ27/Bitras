//! Frame recording for the Vulkan pipe: passes, submit, readback.
//!
//! Child of [`super`]: implements [`VkFrame::render_frame`]. Passes use the
//! [`super::sync`] helpers; layout tracking locals keep every transition
//! explicit. Failures keep the previous pixels -- this module never panics.

use ash::vk;
use ash::vk::Handle;
use bitras_core::blur::kawase_offsets;

use super::pipes::{pd_blend_index, sep_mode_index};
use super::sync::{
    barrier_level, begin_on, blit_mip_level, copy_buffer_to_image, copy_image,
    full_viewport_scissor, ortho, transition, transition_mip, transition_stencil,
};
use super::{
    AtlasUpload, ClipOp, CustomShaderOp, GlassOp, ImageOp, LitGlassOp, PhysPyramid, TextOp,
    VkFrame, MAX_VERT_BYTES,
};

/// F-123: vertex stage prepended to user WGSL for custom shaders
/// on Vulkan (NDC y-down, hence the non-inverted Y).
const CUSTOM_VS_WGSL_VK: &str = r#"
struct BitrasFrame { rect: vec4<f32>, viewport: vec4<f32> };
@group(0) @binding(1) var<uniform> bitras_frame: BitrasFrame;
struct BitrasVsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn bitras_vs(@builtin(vertex_index) vi: u32) -> BitrasVsOut {
    var corners = array<vec2<f32>, 3>(vec2<f32>(0.0, 0.0), vec2<f32>(2.0, 0.0), vec2<f32>(0.0, 2.0));
    let c = corners[vi];
    let px = bitras_frame.rect.xy + c * bitras_frame.rect.zw;
    var out: BitrasVsOut;
    out.pos = vec4<f32>(
        px.x / bitras_frame.viewport.x * 2.0 - 1.0,
        px.y / bitras_frame.viewport.y * 2.0 - 1.0,
        0.0, 1.0);
    out.uv = c;
    return out;
}
"#;
use crate::context::VkContext;
use crate::VulkanError;

/// Pack per-corner radii ([TL,TR,BR,BL], cosmic-comp PR#2819) into the
/// composite slot, clamping negatives (a negative SDF radius inverts the cut).
/// Replay render target (F-038): main surface, an isolated layer slot,
/// or the mask surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TargetKind {
    Main,
    Layer(usize),
    Mask,
    /// F-124: named surface slot (pool-indexed).
    Surface(usize),
    /// D-31: content-sized layer target (sized-pool indexed).
    Sized(usize),
}

/// D-31: content-sized layer extent `(lw, lh, ox, oy)` in surface px.
type LayerDims = (u32, u32, f32, f32);

/// D-31: owned clones of the four vertex sets (color, clip, text, image).
type VertSets = (Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>);

/// Saved target state at a PushLayer/PushMask boundary (F-038).
enum StackEntry {
    Layer {
        parent: TargetKind,
        saved_depth: u32,
        slot: usize,
        /// The push record (opacity/blend/blur/offset) -- pop records
        /// carry placeholder values, so composite reads these.
        /// Boxed (F-060): LayerOp grew with convolve/turbulence.
        op: Box<super::LayerOp>,
        blur_slot_base: Option<u32>,
        /// D-31: this entry target's extent (sized rect or the
        /// inherited parent extent) and its sized-pool checkout
        /// when pooled (`None` = slot-backed full-surface target).
        dims: LayerDims,
        pool_idx: Option<usize>,
    },
    Mask {
        parent: TargetKind,
        saved_depth: u32,
        /// F-052: alpha-mode mask pending composite.
        alpha: bool,
    },
    /// F-124: named-surface boundary.
    Surface {
        parent: TargetKind,
        saved_depth: u32,
        slot: usize,
    },
    /// Nesting beyond the allocated targets: content draws into the
    /// current target un-isolated (documented depth limit).
    Pass,
}

// Layer compositing lives in `composite.rs` (WP-19 split).
mod assemble;
mod composite;
mod draw;
mod replay;

use draw::build_replay_events;
mod prepare;
mod upload;

fn comp_slot_radius(border_radius: [f32; 4]) -> [f32; 4] {
    [
        border_radius[0].max(0.0),
        border_radius[1].max(0.0),
        border_radius[2].max(0.0),
        border_radius[3].max(0.0),
    ]
}

/// Size of the blit/sep/style composite uniform (`Push` in the
/// compose shaders: 16B header + 16B radius/texel + 32B conv + 208B
/// kernel = 272B).
pub(super) const BLIT_UNIFORM_SIZE: u32 = 272;

/// Lazily create the per-frame descriptor pool shared by surface blits
/// and layer composites. Its lifetime ends with the frame submission
/// (parked on `pending_surface_pool` and destroyed at retire).
pub(super) fn frame_blit_pool(
    device: &ash::Device,
    pool: &mut Option<vk::DescriptorPool>,
) -> Result<vk::DescriptorPool, VulkanError> {
    if let Some(p) = *pool {
        return Ok(p);
    }
    // SAFETY: device is live while recording a frame; the pool is
    // destroyed only after the frame fence has been waited.
    let p = unsafe {
        device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default()
                .max_sets(1024)
                .pool_sizes(&[
                    vk::DescriptorPoolSize {
                        ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
                        descriptor_count: 2048,
                    },
                    vk::DescriptorPoolSize {
                        ty: vk::DescriptorType::SAMPLED_IMAGE,
                        descriptor_count: 4096,
                    },
                    vk::DescriptorPoolSize {
                        ty: vk::DescriptorType::SAMPLER,
                        descriptor_count: 2048,
                    },
                ]),
            None,
        )
    }
    .map_err(|e| VulkanError::Other(format!("frame blit pool: {e}")))?;
    *pool = Some(p);
    Ok(p)
}

/// Allocate a fresh descriptor set from the per-frame blit pool.
/// Composites must not share a set: descriptor bindings resolve at
/// execution time, so rewriting one set between recorded draws makes
/// every draw sample the last image written (visible on Lavapipe).
pub(super) fn alloc_frame_blit_set(
    device: &ash::Device,
    layout: vk::DescriptorSetLayout,
    pool: &mut Option<vk::DescriptorPool>,
) -> Result<vk::DescriptorSet, VulkanError> {
    let p = frame_blit_pool(device, pool)?;
    // SAFETY: pool and layout are live for this frame.
    let mut sets = unsafe {
        device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(p)
                .set_layouts(std::slice::from_ref(&layout)),
        )
    }
    .map_err(|e| VulkanError::Other(format!("frame blit set: {e}")))?;
    if sets.is_empty() {
        return Err(VulkanError::Other("frame blit set: empty".into()));
    }
    Ok(sets.remove(0))
}

/// Write the dynamic-uniform + sampled-image + sampler bindings of a
/// fresh blit/sep/style descriptor set.
pub(super) fn write_frame_blit_bindings(
    device: &ash::Device,
    set: vk::DescriptorSet,
    ubuf: vk::Buffer,
    images: &[(u32, vk::ImageView)],
    sampler: vk::Sampler,
    sampler_binding: u32,
) {
    let buf_info = vk::DescriptorBufferInfo::default()
        .buffer(ubuf)
        .offset(0)
        .range(u64::from(BLIT_UNIFORM_SIZE));
    let img_infos: Vec<vk::DescriptorImageInfo> = images
        .iter()
        .map(|&(_, view)| {
            vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
        })
        .collect();
    let smp_info = vk::DescriptorImageInfo::default()
        .sampler(sampler)
        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
    let mut writes = Vec::with_capacity(images.len() + 2);
    writes.push(
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .buffer_info(std::slice::from_ref(&buf_info)),
    );
    for (i, &(binding, _)) in images.iter().enumerate() {
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(binding)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .image_info(std::slice::from_ref(&img_infos[i])),
        );
    }
    writes.push(
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(sampler_binding)
            .descriptor_type(vk::DescriptorType::SAMPLER)
            .image_info(std::slice::from_ref(&smp_info)),
    );
    // SAFETY: the fresh set belongs to this frame's pool and is not
    // referenced by any submitted command buffer.
    unsafe {
        device.update_descriptor_sets(&writes, &[]);
    }
}

/// 144-byte lit-glass composite uniform: the first 80 bytes mirror the
/// legacy composite (`rect`, `tint`, `params`, `surface`, `radius`),
/// followed by packed optics (`opt0`, `opt1`, `opt2` with the
/// photometric flag in `opt2.w`) and 16 bytes of padding.
fn lit_comp_uniforms(op: &LitGlassOp, w: u32, h: u32) -> [f32; 36] {
    let s = op.optics.sanitized();
    let photometric = s.thickness_px > 0.0
        || s.bevel_px > 0.0
        || s.dispersion != 0.0
        || s.frost > 0.0
        || s.absorption_rgb_per_px != [0.0; 3]
        || s.normal_tilt_deg > 0.0;
    let radii = comp_slot_radius(op.border_radius);
    let opt0 = s.pack_opt0();
    let opt1 = s.pack_opt1();
    let mut opt2 = s.pack_opt2();
    opt2[3] = if photometric { 1.0 } else { 0.0 };
    [
        op.rect.x,
        op.rect.y,
        op.rect.width,
        op.rect.height,
        op.tint.r,
        op.tint.g,
        op.tint.b,
        op.tint.a,
        op.border_radius[0].max(0.0),
        1.0 / w.max(1) as f32,
        1.0 / h.max(1) as f32,
        1.0,
        w as f32,
        h as f32,
        1.0,
        0.0,
        radii[0],
        radii[1],
        radii[2],
        radii[3],
        opt0[0],
        opt0[1],
        opt0[2],
        opt0[3],
        opt1[0],
        opt1[1],
        opt1[2],
        opt1[3],
        opt2[0],
        opt2[1],
        opt2[2],
        opt2[3],
        0.0,
        0.0,
        0.0,
        0.0,
    ]
}

/// Physical slab uniform (2192B, matches `PhysU` in `PHYS_FRAG_WGSL`):
/// size/misc/shadow + slab a/b/r/p0/p1/tint + 64 sphere lights.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PhysUniforms {
    size: [f32; 4],
    misc: [f32; 4],
    shadow: [f32; 4],
    a: [f32; 4],
    b: [f32; 4],
    r: [f32; 4],
    p0: [f32; 4],
    p1: [f32; 4],
    tint: [f32; 4],
    lights: [[f32; 8]; 64],
}

fn phys_uniforms(op: &LitGlassOp, w: u32, h: u32, origin: (f32, f32)) -> PhysUniforms {
    use bitras_core::physical_glass::{pyramid_mip_dims, GlassSlab};
    let o = op.optics.sanitized();
    let mut slab = GlassSlab::from_optics(op.rect, op.border_radius, &o);
    slab.a[0] -= origin.0;
    slab.a[1] -= origin.1;
    if slab.b[2] > 0.0 {
        slab.b[0] -= origin.0;
        slab.b[1] -= origin.1;
    }
    let levels = pyramid_mip_dims(w, h).len().max(1) as f32;
    let st = o.settings.sanitized();
    let mut lights = [[0.0f32; 8]; 64];
    let mut count = 0.0f32;
    for (i, l) in op.glass_lights.iter().take(64).enumerate() {
        let ls = l.sanitized();
        lights[i] = [
            ls.pos[0] - origin.0,
            ls.pos[1] - origin.1,
            ls.pos[2],
            ls.pos[3],
            ls.color[0],
            ls.color[1],
            ls.color[2],
            ls.color[3],
        ];
        count = (i + 1) as f32;
    }
    PhysUniforms {
        size: [w as f32, h as f32, 1.0, count],
        misc: [levels, st.env, st.shadow, st.caustic],
        shadow: [
            st.shadow_offset[0],
            st.shadow_offset[1],
            st.shadow_blur,
            0.0,
        ],
        a: slab.a,
        b: slab.b,
        r: slab.r,
        p0: slab.p0,
        p1: slab.p1,
        tint: slab.tint,
        lights,
    }
}

impl VkFrame {
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(
        &mut self,
        ctx: &VkContext,
        verts: &[f32],
        clip_verts: &[f32],
        text_verts: &[f32],
        image_verts: &[f32],
        atlas: &AtlasUpload<'_>,
        color_atlas: &AtlasUpload<'_>,
        ops: &[GlassOp],
        lit_ops: &[LitGlassOp],
        custom_ops: &[CustomShaderOp],
        surface_ops: &[super::SurfaceOp],
        clip_ops: &[ClipOp],
        image_ops: &[ImageOp],
        text_ops: &[TextOp],
        layer_ops: &[super::LayerOp],
        mask_ops: &[super::MaskOp],
        damage: Option<(u32, u32, u32, u32)>,
        atlas_uploads: &mut Vec<super::AtlasUploadPack>,
        clear_damage: bool,
        skip_clear: bool,
    ) -> Result<(), VulkanError> {
        // F-031 partial damage: recorded once per frame; the target
        // passes scissor to it via full_viewport_scissor below.
        self.damage_scissor = damage;
        let t0 = std::time::Instant::now();
        let device = ctx.device();
        let (w, h) = (self.width.max(1), self.height.max(1));

        let (owned_verts, sized_takes) = self.assemble_sized(
            ctx,
            verts,
            clip_verts,
            text_verts,
            image_verts,
            ops,
            lit_ops,
            custom_ops,
            surface_ops,
            clip_ops,
            image_ops,
            text_ops,
            layer_ops,
            mask_ops,
            damage,
        );
        let (verts, clip_verts, text_verts, blur_layer_slots, lit_sets) = self.prepare_buffers(
            ctx,
            &owned_verts,
            verts,
            clip_verts,
            text_verts,
            image_verts,
            ops,
            lit_ops,
            image_ops,
            layer_ops,
            &sized_takes,
        )?;
        // SAFETY: the whole block runs on a live device; every object is
        // owned by `self`, the command buffer was reset, and the fence wait
        // at the end makes GPU writes visible before the host readback.
        unsafe {
            device
                .reset_fences(std::slice::from_ref(&self.fence))
                .map_err(|e| VulkanError::Other(format!("reset_fences: {e}")))?;
            device
                .reset_command_buffer(self.cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| VulkanError::Other(format!("reset_cmd: {e}")))?;
            device
                .begin_command_buffer(
                    self.cmd,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|e| VulkanError::Other(format!("begin_cmd: {e}")))?;
            self.last_assemble_us = t0.elapsed().as_nanos().div_ceil(1000) as u64;

            // Fresh clear of the target.
            transition(
                device,
                self.cmd,
                self.img_t,
                &mut self.lt,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            );
            let mut cleared_via_pass = false;
            if damage.is_none() && !skip_clear {
                device.cmd_clear_color_image(
                    self.cmd,
                    self.img_t,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &vk::ClearColorValue {
                        float32: [0.0, 0.0, 0.0, 0.0],
                    },
                    &[vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    }],
                );
            } else if clear_damage {
                // Translucent-background damage: zero only the damage
                // rect via a clear-attachments pass whose ClearRect is
                // the damage rect itself (the transfer clear above
                // cannot subrect, and clear attachments ignore the
                // scissor rect on this path).
                transition(
                    device,
                    self.cmd,
                    self.img_t,
                    &mut self.lt,
                    vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                );
                begin_on(device, self.cmd, self.render_pass, self.fb_t, w, h);
                full_viewport_scissor(device, self.cmd, w, h, damage);
                device.cmd_clear_attachments(
                    self.cmd,
                    &[vk::ClearAttachment {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        color_attachment: 0,
                        clear_value: vk::ClearValue {
                            color: vk::ClearColorValue {
                                float32: [0.0, 0.0, 0.0, 0.0],
                            },
                        },
                    }],
                    &[vk::ClearRect {
                        rect: vk::Rect2D {
                            offset: vk::Offset2D {
                                x: damage.map_or(0, |(x, _, _, _)| x as i32),
                                y: damage.map_or(0, |(_, y, _, _)| y as i32),
                            },
                            extent: vk::Extent2D {
                                width: damage.map_or(w, |(_, _, dw, _)| dw),
                                height: damage.map_or(h, |(_, _, _, dh)| dh),
                            },
                        },
                        base_array_layer: 0,
                        layer_count: 1,
                    }],
                );
                device.cmd_end_render_pass(self.cmd);
                cleared_via_pass = true;
            }
            if !cleared_via_pass {
                transition(
                    device,
                    self.cmd,
                    self.img_t,
                    &mut self.lt,
                    vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                );
            }

            self.record_atlas_uploads(ctx, atlas, color_atlas, atlas_uploads);

            // SAFETY: recording `self.cmd` on a live device (see
            // `record_pending_images`' contract).
            self.record_pending_images(device);
            // Vector geometry, glass composites, clip-mask events and image
            // draws are replayed in one ordered stream: every event splits
            // the color range, so a composite blurs exactly the backdrop
            // drawn before it and clips apply only to commands recorded while
            // active.
            let heads = build_replay_events(
                verts,
                clip_verts,
                text_verts,
                ops,
                lit_ops,
                custom_ops,
                surface_ops,
                clip_ops,
                image_ops,
                text_ops,
                layer_ops,
                mask_ops,
            );
            // SAFETY: see `replay_events`' contract (live device,
            // recording command buffer).
            self.replay_events(
                ctx,
                device,
                heads,
                ops,
                lit_ops,
                custom_ops,
                surface_ops,
                clip_ops,
                image_ops,
                text_ops,
                layer_ops,
                mask_ops,
                &sized_takes,
                &blur_layer_slots,
                &lit_sets,
                w,
                h,
            )?;
        }
        *self.pending_pixels.get_mut() = None;
        self.frame_in_flight = true;
        Ok(())
    }

    /// Clear one replay target (color + stencil) for layer/mask entry.
    ///
    /// # Safety
    /// Caller is inside an active command buffer, before any render pass.
    unsafe fn clear_target(&mut self, device: &ash::Device, kind: TargetKind) {
        let img = self.target_img(kind);
        transition(
            device,
            self.cmd,
            img,
            self.layout_for(img),
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        device.cmd_clear_color_image(
            self.cmd,
            img,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &vk::ClearColorValue {
                float32: [0.0, 0.0, 0.0, 0.0],
            },
            &[vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            }],
        );
        transition(
            device,
            self.cmd,
            img,
            self.layout_for(img),
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        );
        let simg = self.stencil_img_for(kind);
        transition_stencil(
            device,
            self.cmd,
            simg,
            self.stencil_layout_for(simg),
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        device.cmd_clear_depth_stencil_image(
            self.cmd,
            simg,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &vk::ClearDepthStencilValue {
                depth: 1.0,
                stencil: 0,
            },
            &[vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::STENCIL,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            }],
        );
        transition_stencil(
            device,
            self.cmd,
            simg,
            self.stencil_layout_for(simg),
            vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::comp_slot_radius;

    #[test]
    fn comp_slot_keeps_tl_tr_br_bl_order() {
        assert_eq!(
            comp_slot_radius([16.0, 16.0, 0.0, 0.0]),
            [16.0, 16.0, 0.0, 0.0]
        );
        assert_eq!(comp_slot_radius([1.0, 2.0, 3.0, 4.0]), [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn comp_slot_clamps_negative_radii() {
        assert_eq!(
            comp_slot_radius([-5.0, 8.0, -0.0, 3.0]),
            [0.0, 8.0, 0.0, 3.0]
        );
    }
}
