//! Layer compositing and custom-shader draw helpers for
//! `VkFrame` (split from `record.rs`, WP-19 pure move).

use super::*;

impl VkFrame {
    /// Composite one finished layer over its parent target (F-038):
    /// optional Kawase blur ping-pong, optional parent copy for separable
    /// modes, then the blit/separable fullscreen pass at the layer offset.
    ///
    /// # Safety
    /// `ctx`/`device` must be this backend's live context/device,
    /// and the layer/slot targets referenced by `op` must still be
    /// alive (guaranteed by the replay stack discipline).
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn composite_layer(
        &mut self,
        ctx: &VkContext,
        device: &ash::Device,
        blit_slot: u32,
        op: &crate::frame::LayerOp,
        slot: usize,
        parent: TargetKind,
        stencil_ref: u32,
        blur_slot_base: Option<u32>,
        mask_mode: u8,
        layer_dims: LayerDims,
        parent_dims: LayerDims,
        pool_idx: Option<usize>,
        blit_pool: &mut Option<vk::DescriptorPool>,
        custom_ubos: &mut Vec<(vk::Buffer, vk::DeviceMemory)>,
    ) -> Result<(), VulkanError> {
        let (w, h) = (layer_dims.0, layer_dims.1);
        let sr = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
        let ca = vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL;
        let layer_kind = match pool_idx {
            Some(idx) => TargetKind::Sized(idx),
            None => TargetKind::Layer(slot),
        };
        let layer_img = self.target_img(layer_kind);
        let mut landed_view = self.target_view(layer_kind);
        let mut landed_is_layer = true;
        // F-107: sharp snapshot into img_b for the mask-style pass
        // (sep dst-copy later reuses img_b after the style pass).
        let styled = op.mask_style != bitras_core::scene::MaskStyle::Normal;
        // F-270: sized scratch checkouts for filter destinations
        // (released at every exit below; `?` error paths may leak
        // the in-use flags until the pool grows a replacement).
        let mut scratch_a_idx: Option<usize> = None;
        let mut scratch_b_idx: Option<usize> = None;
        if styled {
            scratch_b_idx = self.take_scratch(ctx, w, h);
        }
        if op.blur > 0.0 || styled {
            scratch_a_idx = self.take_scratch(ctx, w, h);
        }
        // The mask-style pass needs both the snapshot slot (b) and the
        // alternate destination (a); if either checkout failed, skip the
        // style pass instead of hitting a missing-slot expect below.
        let mut styled = styled;
        if styled && (scratch_a_idx.is_none() || scratch_b_idx.is_none()) {
            if let Some(i) = scratch_a_idx.take() {
                self.release_scratch(i);
            }
            if let Some(i) = scratch_b_idx.take() {
                self.release_scratch(i);
            }
            styled = false;
        }
        if styled {
            if let Some(b_idx) = scratch_b_idx {
                let b_img = self.scratch_pool[b_idx].img;
                transition(
                    device,
                    self.cmd,
                    layer_img,
                    self.layout_for(layer_img),
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                );
                transition(
                    device,
                    self.cmd,
                    b_img,
                    self.layout_for(b_img),
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                );
                copy_image(device, self.cmd, layer_img, b_img, w, h);
                transition(device, self.cmd, b_img, self.layout_for(b_img), sr);
                transition(device, self.cmd, layer_img, self.layout_for(layer_img), sr);
            }
        }
        if op.blur > 0.0 {
            if let (Some(base), Some(a_idx)) = (blur_slot_base, scratch_a_idx) {
                let (a_img, a_fb, a_view, a_set) = {
                    let e = &self.scratch_pool[a_idx];
                    (e.img, e.fb, e.view, self.scratch_sets[a_idx])
                };
                let layer_set = match pool_idx {
                    Some(pi) => self.sized_pool_sets[pi],
                    None => self.kawase_set_for_layer(slot),
                };
                let offsets = kawase_offsets(op.blur.max(0.0));
                transition(device, self.cmd, layer_img, self.layout_for(layer_img), sr);
                let mut src_is_layer = true;
                for i in 0..offsets.len() {
                    let dyn_off = ((base as usize * 7 + i) as u32) * self.desc.kawase_stride;
                    if src_is_layer {
                        transition(device, self.cmd, a_img, self.layout_for(a_img), ca);
                        self.kawase_pass(device, layer_set, a_fb, dyn_off, w, h);
                        transition(device, self.cmd, a_img, self.layout_for(a_img), sr);
                    } else {
                        transition(device, self.cmd, layer_img, self.layout_for(layer_img), ca);
                        self.kawase_pass(device, a_set, self.target_fb(layer_kind), dyn_off, w, h);
                        transition(device, self.cmd, layer_img, self.layout_for(layer_img), sr);
                    }
                    src_is_layer = !src_is_layer;
                }
                landed_is_layer = offsets.len().is_multiple_of(2);
                landed_view = if landed_is_layer {
                    self.target_view(layer_kind)
                } else {
                    a_view
                };
            }
        }
        if landed_is_layer {
            transition(device, self.cmd, layer_img, self.layout_for(layer_img), sr);
        }
        let styled_b =
            scratch_b_idx.filter(|_| styled && (!landed_is_layer || scratch_a_idx.is_some()));
        if let Some(b_idx) = styled_b {
            // F-107: style pass -- blurred (landed) restyled against
            // the sharp snapshot in img_b, written to the other
            // surface (img_a when landed is the layer, else layer).
            let mut pc = [0u32; 68];
            pc[0] = match op.mask_style {
                bitras_core::scene::MaskStyle::Outer => 1,
                bitras_core::scene::MaskStyle::Inner => 2,
                bitras_core::scene::MaskStyle::Solid => 3,
                bitras_core::scene::MaskStyle::Normal => 0,
            };
            pc[1] = 1.0f32.to_bits();
            if let Err(e) = ctx.write_mapped_at(
                self.desc.blit_mem,
                (2 * blit_slot as u64 + 1) * self.desc.blit_stride as u64,
                bytemuck::cast_slice(&pc),
            ) {
                if let Some(i) = scratch_a_idx {
                    self.release_scratch(i);
                }
                if let Some(i) = scratch_b_idx {
                    self.release_scratch(i);
                }
                return Err(e);
            }
            let b_view = self.scratch_pool[b_idx].view;
            let style_set = match alloc_frame_blit_set(device, self.desc.sep_set_layout, blit_pool)
            {
                Ok(s) => s,
                Err(e) => {
                    if let Some(i) = scratch_a_idx {
                        self.release_scratch(i);
                    }
                    if let Some(i) = scratch_b_idx {
                        self.release_scratch(i);
                    }
                    return Err(e);
                }
            };
            write_frame_blit_bindings(
                device,
                style_set,
                self.desc.blit_ub,
                &[(1, landed_view), (2, landed_view), (3, b_view)],
                self.desc.sampler,
                4,
            );
            let dst_is_layer = !landed_is_layer;
            let (dst_fb, dst_img) = if dst_is_layer {
                (self.target_fb(layer_kind), layer_img)
            } else {
                let e = &self.scratch_pool
                    [scratch_a_idx.expect("scratch slot present when destination is not a layer")];
                (e.fb, e.img)
            };
            transition(device, self.cmd, dst_img, self.layout_for(dst_img), ca);
            begin_on(device, self.cmd, self.render_pass, dst_fb, w, h);
            device.cmd_bind_pipeline(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.blit_style,
            );
            device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.sep_layout,
                0,
                &[style_set],
                &[(2 * blit_slot + 1) * self.desc.blit_stride],
            );
            device.cmd_set_viewport(
                self.cmd,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: w as f32,
                    height: h as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            device.cmd_set_scissor(
                self.cmd,
                0,
                &[vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: vk::Extent2D {
                        width: w,
                        height: h,
                    },
                }],
            );
            device.cmd_draw(self.cmd, 3, 1, 0, 0);
            device.cmd_end_render_pass(self.cmd);
            if dst_is_layer {
                landed_view = self.target_view(layer_kind);
            } else {
                landed_view = self.scratch_pool
                    [scratch_a_idx.expect("scratch slot present when destination is not a layer")]
                .view;
            }
            transition(device, self.cmd, dst_img, self.layout_for(dst_img), sr);
        }
        let sep = sep_mode_index(op.blend);
        let parent_fb = self.target_fb(parent);
        let parent_img = self.target_img(parent);
        if sep.is_some() && scratch_b_idx.is_none() {
            scratch_b_idx = self.take_scratch(ctx, parent_dims.0, parent_dims.1);
        }
        if sep.is_some() {
            if let Some(b_idx) = scratch_b_idx {
                let b_img = self.scratch_pool[b_idx].img;
                // Destination copy for the separable shader (binding 1).
                transition(
                    device,
                    self.cmd,
                    parent_img,
                    self.layout_for(parent_img),
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                );
                transition(
                    device,
                    self.cmd,
                    b_img,
                    self.layout_for(b_img),
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                );
                copy_image(
                    device,
                    self.cmd,
                    parent_img,
                    b_img,
                    parent_dims.0,
                    parent_dims.1,
                );
                transition(device, self.cmd, b_img, self.layout_for(b_img), sr);
                transition(
                    device,
                    self.cmd,
                    parent_img,
                    self.layout_for(parent_img),
                    ca,
                );
            }
        }
        let mask_view = self.view_m;
        // F-124: displacement surface map binds the aux slot
        // (blit binding 2 / sep binding 3) and wins over mask.
        let disp_surface_view = op.displacement.and_then(|d| match d.map {
            Some(bitras_core::scene::DisplacementMap::Surface(slot)) => {
                let slot = slot as usize;
                let entry_dims = self.surface_pool.get(slot).map(|e| (e.w, e.h, e.ox, e.oy));
                match entry_dims {
                    Some(d) if d == layer_dims => Some(self.surface_pool[slot].view),
                    Some(_) if sep.is_none() => {
                        // F-272: region-copy the surface rect into a
                        // sized scratch at layer extent (texel-aligned
                        // via the surface blit), then sample that.
                        if scratch_b_idx.is_none() {
                            scratch_b_idx = self.take_scratch(ctx, w, h);
                        }
                        scratch_b_idx.map(|b_idx| {
                            let b_fb = self.scratch_pool[b_idx].fb;
                            let b_img = self.scratch_pool[b_idx].img;
                            transition(
                                device,
                                self.cmd,
                                b_img,
                                self.layout_for(b_img),
                                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                            );
                            device.cmd_clear_color_image(
                                self.cmd,
                                b_img,
                                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                                &vk::ClearColorValue { float32: [0.0; 4] },
                                &[vk::ImageSubresourceRange {
                                    aspect_mask: vk::ImageAspectFlags::COLOR,
                                    base_mip_level: 0,
                                    level_count: 1,
                                    base_array_layer: 0,
                                    layer_count: 1,
                                }],
                            );
                            transition(device, self.cmd, b_img, self.layout_for(b_img), ca);
                            self.draw_surface_blit(
                                ctx,
                                b_fb,
                                slot,
                                0,
                                layer_dims,
                                blit_pool,
                                custom_ubos,
                            );
                            transition(device, self.cmd, b_img, self.layout_for(b_img), sr);
                            self.scratch_pool[b_idx].view
                        })
                    }
                    Some(_) => Some(self.surface_pool[slot].view),
                    None => None,
                }
            }
            _ => None,
        });
        let aux_view = disp_surface_view.unwrap_or(if mask_mode > 0 {
            mask_view
        } else {
            landed_view
        });
        let (pipe, layout, set, mode_bits) = match sep {
            Some(m) => {
                let set = match alloc_frame_blit_set(device, self.desc.sep_set_layout, blit_pool) {
                    Ok(s) => s,
                    Err(e) => {
                        if let Some(i) = scratch_a_idx {
                            self.release_scratch(i);
                        }
                        if let Some(i) = scratch_b_idx {
                            self.release_scratch(i);
                        }
                        return Err(e);
                    }
                };
                write_frame_blit_bindings(
                    device,
                    set,
                    self.desc.blit_ub,
                    &[
                        (1, landed_view),
                        (
                            2,
                            scratch_b_idx.map_or(self.view_b, |i| self.scratch_pool[i].view),
                        ),
                        (3, aux_view),
                    ],
                    self.desc.sampler,
                    4,
                );
                (self.pipes.blit_sep, self.pipes.sep_layout, set, m)
            }
            None => {
                let set = match alloc_frame_blit_set(device, self.desc.blit_set_layout, blit_pool) {
                    Ok(s) => s,
                    Err(e) => {
                        if let Some(i) = scratch_a_idx {
                            self.release_scratch(i);
                        }
                        if let Some(i) = scratch_b_idx {
                            self.release_scratch(i);
                        }
                        return Err(e);
                    }
                };
                write_frame_blit_bindings(
                    device,
                    set,
                    self.desc.blit_ub,
                    &[(1, landed_view), (2, aux_view)],
                    self.desc.sampler,
                    3,
                );
                (
                    self.pipes.blit_pd[pd_blend_index(op.blend)],
                    self.pipes.blit_layout,
                    set,
                    0,
                )
            }
        };
        // Offset viewport + scissor intersected with damage/parent.
        // D-31 (F-269): the layer texture blits through the viewport
        // at its extent origin (+ layer offset) expressed in parent
        // texels; damage (surface coords) converts by the parent
        // origin and is absent whenever a sized ancestor exists.
        let (dx, dy) = (op.offset[0], op.offset[1]);
        let (vx, vy, vw, vh) = (
            layer_dims.2 + dx - parent_dims.2,
            layer_dims.3 + dy - parent_dims.3,
            w as f32,
            h as f32,
        );
        let (mut sx0, mut sy0) = (vx.max(0.0), vy.max(0.0));
        let (mut sx1, mut sy1) = (
            (vx + vw).min(parent_dims.0 as f32),
            (vy + vh).min(parent_dims.1 as f32),
        );
        if let Some((ox, oy, ow, oh)) = self.damage_scissor {
            sx0 = sx0.max(ox as f32 - parent_dims.2);
            sy0 = sy0.max(oy as f32 - parent_dims.3);
            sx1 = sx1.min((ox + ow) as f32 - parent_dims.2);
            sy1 = sy1.min((oy + oh) as f32 - parent_dims.3);
        }
        if sx1 <= sx0 || sy1 <= sy0 {
            if let Some(i) = scratch_a_idx {
                self.release_scratch(i);
            }
            if let Some(i) = scratch_b_idx {
                self.release_scratch(i);
            }
            return Ok(());
        }
        // L8/L9: NaN viewport/scissor values are VUID violations.
        if !(vx.is_finite() && vy.is_finite() && vw.is_finite() && vh.is_finite()) {
            if let Some(i) = scratch_a_idx {
                self.release_scratch(i);
            }
            if let Some(i) = scratch_b_idx {
                self.release_scratch(i);
            }
            return Ok(());
        }
        begin_on(
            device,
            self.cmd,
            self.render_pass,
            parent_fb,
            parent_dims.0,
            parent_dims.1,
        );
        device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
        device.cmd_bind_descriptor_sets(
            self.cmd,
            vk::PipelineBindPoint::GRAPHICS,
            layout,
            0,
            &[set],
            &[2 * blit_slot * self.desc.blit_stride],
        );
        // F-054: push layout grew 16B -> 40B (filter_kind + radius +
        // texel); stride/range in desc.rs match.
        let (filter_kind, frx, fry) = match op.morphology {
            Some(m) => (
                match m.op {
                    bitras_core::scene::MorphOp::Erode => 1u32,
                    bitras_core::scene::MorphOp::Dilate => 2u32,
                },
                m.radius[0].clamp(0.0, 32.0),
                m.radius[1].clamp(0.0, 32.0),
            ),
            None => (0u32, 0.0, 0.0),
        };
        // F-055: 176B push layout adds conv scale/bias/preserve,
        // target/kdims and the 25-tap kernel (7 vec4 slots).
        let morph_kind = filter_kind;
        // F-060 kinds: 7 turbulence, 8+base displacement (8 plain,
        // 9 erode+disp, 10 dilate+disp); turb/disp words reuse the
        // conv slots (see shaders).
        let filter_kind = bitras_core::scene::layer_filter_kind(
            op.lighting.as_ref(),
            op.turbulence.is_some(),
            op.displacement.as_ref(),
            morph_kind,
            op.convolve.is_some(),
        );
        let mut pc = [0u32; 68];
        pc[0] = mode_bits;
        pc[1] = op.opacity.to_bits();
        pc[2] = (mask_mode as f32).to_bits();
        pc[3] = filter_kind;
        pc[4] = frx.to_bits();
        pc[5] = fry.to_bits();
        pc[6] = (1.0 / w.max(1) as f32).to_bits();
        pc[7] = (1.0 / h.max(1) as f32).to_bits();
        // F-270: layer origin in surface px (kernel[12].yz tail is
        // free: convolve taps occupy kernel words 0..49 = pc[16..65]).
        pc[65] = layer_dims.2.to_bits();
        pc[66] = layer_dims.3.to_bits();
        if let Some(t) = op.turbulence {
            pc[8] = t.base_frequency.0.to_bits();
            pc[9] = t.base_frequency.1.to_bits();
            pc[10] = t.seed;
            pc[11] = (t.octaves as f32).to_bits();
            pc[12] = (match t.turb_type {
                bitras_core::scene::TurbType::FractalNoise => 1.0f32,
                bitras_core::scene::TurbType::Turbulence => 0.0,
            })
            .to_bits();
        }
        if let Some(d) = op.displacement {
            pc[8] = d.scale.to_bits();
            pc[9] = (d.x_channel as f32).to_bits();
            pc[10] = (d.y_channel as f32).to_bits();
            if let Some(bitras_core::scene::DisplacementMap::Turbulence(t)) = d.map {
                // F-118 kernel[0] words (16..20): freq, seed, octaves;
                // conv.w (pc[11]) = turbulence type flag.
                pc[11] = (match t.turb_type {
                    bitras_core::scene::TurbType::FractalNoise => 1.0f32,
                    bitras_core::scene::TurbType::Turbulence => 0.0,
                })
                .to_bits();
                pc[16] = t.base_frequency.0.to_bits();
                pc[17] = t.base_frequency.1.to_bits();
                pc[18] = t.seed;
                pc[19] = (t.octaves as f32).to_bits();
            }
        }
        if let Some(l) = op.lighting {
            // F-076: params packed into kernel words (16..36):
            // [0] surfaceScale,constant,exponent,kernelUnit
            // [1] color rgba  [2] type,ax,ay,az  [3] bx,by,bz,coneRad
            // [4] spotExponent,0,0,0
            use bitras_core::scene::LightSource;
            let (ty, a, b, cone, sexp) = match l.light {
                LightSource::Distant { azimuth, elevation } => (
                    0.0f32,
                    (azimuth.to_radians(), elevation.to_radians(), 0.0),
                    (0.0, 0.0, 0.0),
                    0.0,
                    0.0,
                ),
                LightSource::Point { x, y, z } => (1.0, (x, y, z), (0.0, 0.0, 0.0), 0.0, 0.0),
                LightSource::Spot {
                    x,
                    y,
                    z,
                    points_at_x,
                    points_at_y,
                    points_at_z,
                    exponent,
                    limiting_cone_angle,
                } => (
                    2.0,
                    (x, y, z),
                    (points_at_x, points_at_y, points_at_z),
                    limiting_cone_angle.to_radians(),
                    exponent,
                ),
            };
            let words = [
                l.surface_scale,
                l.constant,
                l.exponent,
                l.kernel_unit_length,
                l.color.r,
                l.color.g,
                l.color.b,
                l.color.a,
                ty,
                a.0,
                a.1,
                a.2,
                b.0,
                b.1,
                b.2,
                cone,
                sexp,
                0.0,
                0.0,
                0.0,
            ];
            for (i, w) in words.iter().enumerate() {
                pc[16 + i] = w.to_bits();
            }
        }
        // F-078: arithmetic coefficients ride kernel[0].
        if let bitras_core::scene::BlendMode::Arithmetic { k1, k2, k3, k4 } = op.blend {
            pc[16] = k1.to_bits();
            pc[17] = k2.to_bits();
            pc[18] = k3.to_bits();
            pc[19] = k4.to_bits();
        }
        if let Some(c) = op.convolve {
            pc[8] = (if c.divisor != 0.0 { c.divisor } else { 1.0 }).to_bits();
            pc[9] = c.bias.to_bits();
            pc[10] = (if c.preserve_alpha { 1.0f32 } else { 0.0 }).to_bits();
            pc[12] = (c.target.0 as f32).to_bits();
            pc[13] = (c.target.1 as f32).to_bits();
            pc[14] = (c.order.0 as f32).to_bits();
            pc[15] = (c.order.1 as f32).to_bits();
            for (i, kv) in c.kernel.iter().enumerate().take(49) {
                pc[16 + i] = kv.to_bits();
            }
        }
        if let Err(e) = ctx.write_mapped_at(
            self.desc.blit_mem,
            2 * blit_slot as u64 * self.desc.blit_stride as u64,
            bytemuck::cast_slice(&pc),
        ) {
            if let Some(i) = scratch_a_idx {
                self.release_scratch(i);
            }
            if let Some(i) = scratch_b_idx {
                self.release_scratch(i);
            }
            return Err(e);
        }
        device.cmd_set_viewport(
            self.cmd,
            0,
            &[vk::Viewport {
                x: vx,
                y: vy,
                width: vw,
                height: vh,
                min_depth: 0.0,
                max_depth: 1.0,
            }],
        );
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
        device.cmd_set_stencil_reference(
            self.cmd,
            vk::StencilFaceFlags::FRONT_AND_BACK,
            stencil_ref,
        );
        device.cmd_draw(self.cmd, 3, 1, 0, 0);
        device.cmd_end_render_pass(self.cmd);
        if let Some(i) = scratch_a_idx {
            self.release_scratch(i);
        }
        if let Some(i) = scratch_b_idx {
            self.release_scratch(i);
        }
        Ok(())
    }

    /// SDF + tint + grade composite of texture A over the target,
    /// scissored to the glass rect. A must be SHADER_READ_ONLY on entry
    /// (guaranteed by the caller sequence); `slot` selects the op's values.
    /// F-123: fetch-or-compile the pipeline for a wrapped custom
    /// shader (naga-validated, SPIR-V per stage). Invalid modules
    /// cache as None and skip.
    fn custom_pipeline(
        &mut self,
        device: &ash::Device,
        wgsl: &str,
    ) -> Option<(vk::Pipeline, vk::PipelineLayout)> {
        let wrapped = format!("{CUSTOM_VS_WGSL_VK}\n{wgsl}");
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in wrapped.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        if let Some(cached) = self.custom_pipes.get(&h) {
            return cached.as_ref().map(|p| (p.pipe, p.layout));
        }
        let built = self.build_custom_pipeline(device, &wrapped);
        if built.is_none() {
            bitras_core::bitras_warn!("[bitras/vulkan] custom shader compile failed, draw skipped");
        }
        self.custom_pipes.insert(h, built);
        self.custom_pipes
            .get(&h)
            .and_then(|c| c.as_ref())
            .map(|p| (p.pipe, p.layout))
    }

    fn build_custom_pipeline(
        &mut self,
        device: &ash::Device,
        wrapped: &str,
    ) -> Option<crate::frame::CustomPipe> {
        let module = naga::front::wgsl::parse_str(wrapped).ok()?;
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        let info = validator.validate(&module).ok()?;
        let spv_options = naga::back::spv::Options {
            lang_version: (1, 3),
            flags: naga::back::spv::WriterFlags::LABEL_VARYINGS
                | naga::back::spv::WriterFlags::FORCE_POINT_SIZE,
            ..Default::default()
        };
        let to_spv = |stage: naga::ShaderStage, entry: &str| -> Option<Vec<u32>> {
            let po = naga::back::spv::PipelineOptions {
                shader_stage: stage,
                entry_point: entry.to_string(),
            };
            naga::back::spv::write_vec(&module, &info, &spv_options, Some(&po)).ok()
        };
        let vs_spv = to_spv(naga::ShaderStage::Vertex, "bitras_vs")?;
        let fs_spv = to_spv(naga::ShaderStage::Fragment, "fs_main")?;
        // SAFETY: device live; SPIR-V words outlive module creation.
        unsafe {
            let mk_mod = |words: &[u32]| -> Option<vk::ShaderModule> {
                device
                    .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(words), None)
                    .ok()
            };
            let vs_module = mk_mod(&vs_spv)?;
            let fs_module = match mk_mod(&fs_spv) {
                Some(m) => m,
                None => {
                    device.destroy_shader_module(vs_module, None);
                    return None;
                }
            };
            let layout = match self.custom_layout(device) {
                Some(l) => l,
                None => {
                    device.destroy_shader_module(vs_module, None);
                    device.destroy_shader_module(fs_module, None);
                    return None;
                }
            };
            let pipe_layout = match device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().set_layouts(std::slice::from_ref(&layout)),
                None,
            ) {
                Ok(l) => l,
                Err(_) => {
                    device.destroy_shader_module(vs_module, None);
                    device.destroy_shader_module(fs_module, None);
                    return None;
                }
            };
            let stage_of = |module: vk::ShaderModule,
                            stage: vk::ShaderStageFlags,
                            entry: &'static std::ffi::CStr| {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(stage)
                    .module(module)
                    .name(entry)
            };
            let stages = [
                stage_of(vs_module, vk::ShaderStageFlags::VERTEX, c"bitras_vs"),
                stage_of(fs_module, vk::ShaderStageFlags::FRAGMENT, c"fs_main"),
            ];
            let ia = vk::PipelineInputAssemblyStateCreateInfo::default()
                .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let vp = vk::PipelineViewportStateCreateInfo::default()
                .viewport_count(1)
                .scissor_count(1);
            let raster = vk::PipelineRasterizationStateCreateInfo::default()
                .polygon_mode(vk::PolygonMode::FILL)
                .cull_mode(vk::CullModeFlags::NONE)
                .line_width(1.0);
            let msaa = vk::PipelineMultisampleStateCreateInfo::default()
                .rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&[
                vk::DynamicState::VIEWPORT,
                vk::DynamicState::SCISSOR,
                vk::DynamicState::STENCIL_REFERENCE,
            ]);
            let blend_attach = crate::frame::pipes::blend_off();
            let blend_state = vk::PipelineColorBlendStateCreateInfo::default()
                .attachments(std::slice::from_ref(&blend_attach));
            let ds = crate::frame::pipes::ds_content();
            let empty_vi = vk::PipelineVertexInputStateCreateInfo::default();
            let pipe = device
                .create_graphics_pipelines(
                    self.pipeline_cache,
                    &[vk::GraphicsPipelineCreateInfo::default()
                        .stages(&stages)
                        .vertex_input_state(&empty_vi)
                        .input_assembly_state(&ia)
                        .viewport_state(&vp)
                        .rasterization_state(&raster)
                        .multisample_state(&msaa)
                        .depth_stencil_state(&ds)
                        .dynamic_state(&dynamic)
                        .color_blend_state(&blend_state)
                        .layout(pipe_layout)
                        .render_pass(self.render_pass)
                        .base_pipeline_index(-1)
                        .subpass(0)],
                    None,
                )
                .ok()
                .and_then(|mut v| v.pop());
            match pipe {
                Some(pipe) => Some(crate::frame::CustomPipe {
                    pipe,
                    layout: pipe_layout,
                    vs_module,
                    fs_module,
                }),
                None => {
                    device.destroy_pipeline_layout(pipe_layout, None);
                    device.destroy_shader_module(vs_module, None);
                    device.destroy_shader_module(fs_module, None);
                    None
                }
            }
        }
    }

    /// F-123: shared two-binding uniform layout for custom shaders
    /// (0 = user uniforms, fragment; 1 = rect/viewport, vertex).
    fn custom_layout(&mut self, device: &ash::Device) -> Option<vk::DescriptorSetLayout> {
        if let Some(l) = self.custom_layout {
            return Some(l);
        }
        let bindings = [
            vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default()
                .binding(1)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::VERTEX),
        ];
        // SAFETY: device live; layout outlives all sets allocated from it.
        let layout = unsafe {
            device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )
        }
        .ok()?;
        self.custom_layout = Some(layout);
        Some(layout)
    }

    /// F-123: draw one custom WGSL shader over its rect
    /// (replace blending, stencil-clipped). Per-draw uniform
    /// buffers + a per-frame pool (destroyed after fence wait).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_custom_shader(
        &mut self,
        ctx: &VkContext,
        fb: vk::Framebuffer,
        op: &CustomShaderOp,
        stencil_ref: u32,
        w: u32,
        h: u32,
        custom_pool: &mut Option<vk::DescriptorPool>,
        custom_ubos: &mut Vec<(vk::Buffer, vk::DeviceMemory)>,
    ) {
        let r = &op.rect;
        if r.width <= 0.0 || r.height <= 0.0 {
            return;
        }
        let device = ctx.device();
        let Some((pipe, pipe_layout)) = self.custom_pipeline(device, &op.wgsl) else {
            return;
        };
        let Some(set_layout) = self.custom_layout(device) else {
            return;
        };
        let mkubo = |data: &[u8]| -> Option<(vk::Buffer, vk::DeviceMemory)> {
            let (buf, mem) = ctx
                .create_buffer(
                    data.len() as u64,
                    vk::BufferUsageFlags::UNIFORM_BUFFER,
                    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
                )
                .ok()?;
            if ctx.write_mapped(mem, data).is_err() {
                // SAFETY: device live; buffer never submitted.
                unsafe {
                    device.destroy_buffer(buf, None);
                    device.free_memory(mem, None);
                }
                return None;
            }
            Some((buf, mem))
        };
        let frame_data: [f32; 8] = [
            r.x,
            r.y,
            r.width,
            r.height,
            w.max(1) as f32,
            h.max(1) as f32,
            0.0,
            0.0,
        ];
        let (user_ub, frame_ub) = match (
            mkubo(bytemuck::cast_slice(&op.uniforms)),
            mkubo(bytemuck::cast_slice(&frame_data)),
        ) {
            (Some(a), Some(b)) => (a, b),
            (Some((buf, mem)), None) | (None, Some((buf, mem))) => {
                // SAFETY: device live; buffer never submitted.
                unsafe {
                    device.destroy_buffer(buf, None);
                    device.free_memory(mem, None);
                }
                return;
            }
            _ => return,
        };
        custom_ubos.push(user_ub);
        custom_ubos.push(frame_ub);
        // SAFETY: recording contract as in composite_pass.
        unsafe {
            if custom_pool.is_none() {
                let pool = device.create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(64)
                        .pool_sizes(&[vk::DescriptorPoolSize {
                            ty: vk::DescriptorType::UNIFORM_BUFFER,
                            descriptor_count: 128,
                        }]),
                    None,
                );
                match pool {
                    Ok(p) => *custom_pool = Some(p),
                    Err(_) => return,
                }
            }
            let pool = custom_pool.expect("custom pool initialized above");
            let sets = match device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pool)
                    .set_layouts(std::slice::from_ref(&set_layout)),
            ) {
                Ok(mut s) if !s.is_empty() => s.remove(0),
                _ => return,
            };
            let info0 = vk::DescriptorBufferInfo::default()
                .buffer(user_ub.0)
                .offset(0)
                .range(64);
            let info1 = vk::DescriptorBufferInfo::default()
                .buffer(frame_ub.0)
                .offset(0)
                .range(32);
            device.update_descriptor_sets(
                &[
                    vk::WriteDescriptorSet::default()
                        .dst_set(sets)
                        .dst_binding(0)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                        .buffer_info(std::slice::from_ref(&info0)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(sets)
                        .dst_binding(1)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                        .buffer_info(std::slice::from_ref(&info1)),
                ],
                &[],
            );
            // Scissor = rect intersected with the frame damage rect
            // (mirror composite_pass).
            let (dsx, dsy, dsw, dsh) = (
                r.x.max(0.0) as u32,
                r.y.max(0.0) as u32,
                (r.width.max(0.0) as u32).min(w.saturating_sub(r.x.max(0.0) as u32)),
                (r.height.max(0.0) as u32).min(h.saturating_sub(r.y.max(0.0) as u32)),
            );
            let (sx, sy, sw, sh) = match self.damage_scissor {
                Some((dx, dy, dw, dh)) => {
                    let ix0 = dsx.max(dx);
                    let iy0 = dsy.max(dy);
                    let ix1 = (dsx + dsw).min(dx + dw);
                    let iy1 = (dsy + dsh).min(dy + dh);
                    if ix1 <= ix0 || iy1 <= iy0 {
                        return;
                    }
                    (ix0, iy0, ix1 - ix0, iy1 - iy0)
                }
                None => (dsx, dsy, dsw.max(1), dsh.max(1)),
            };
            begin_on(device, self.cmd, self.render_pass, fb, w, h);
            device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
            device.cmd_set_stencil_reference(
                self.cmd,
                vk::StencilFaceFlags::FRONT_AND_BACK,
                stencil_ref,
            );
            device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                pipe_layout,
                0,
                &[sets],
                &[],
            );
            device.cmd_set_viewport(
                self.cmd,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: w as f32,
                    height: h as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            device.cmd_set_scissor(
                self.cmd,
                0,
                &[vk::Rect2D {
                    offset: vk::Offset2D {
                        x: sx as i32,
                        y: sy as i32,
                    },
                    extent: vk::Extent2D {
                        width: sw,
                        height: sh,
                    },
                }],
            );
            device.cmd_draw(self.cmd, 3, 1, 0, 0);
            device.cmd_end_render_pass(self.cmd);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn composite_pass(
        &self,
        device: &ash::Device,
        fb: vk::Framebuffer,
        op: &GlassOp,
        slot: usize,
        w: u32,
        h: u32,
        stencil_ref: u32,
    ) -> Result<(), VulkanError> {
        let r = &op.rect;
        if r.x >= w as f32 || r.y >= h as f32 {
            return Ok(());
        }
        // F-031: glass scissor intersected with the damage rect; a glass
        // rect entirely outside damage skips its composite pass.
        let (dsx, dsy, dsw, dsh) = (
            r.x.max(0.0) as u32,
            r.y.max(0.0) as u32,
            (r.width.max(0.0) as u32).min(w.saturating_sub(r.x.max(0.0) as u32)),
            (r.height.max(0.0) as u32).min(h.saturating_sub(r.y.max(0.0) as u32)),
        );
        let (sx, sy, sw, sh) = match self.damage_scissor {
            Some((dx, dy, dw, dh)) => {
                let ix0 = dsx.max(dx);
                let iy0 = dsy.max(dy);
                let ix1 = (dsx + dsw).min(dx + dw);
                let iy1 = (dsy + dsh).min(dy + dh);
                if ix1 <= ix0 || iy1 <= iy0 {
                    return Ok(());
                }
                (ix0, iy0, ix1 - ix0, iy1 - iy0)
            }
            None => (dsx, dsy, dsw.max(1), dsh.max(1)),
        };
        // SAFETY: same frame-recording contract as `render_frame`.
        unsafe {
            begin_on(device, self.cmd, self.render_pass, fb, w, h);
            device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, self.pipes.comp);
            device.cmd_set_stencil_reference(
                self.cmd,
                vk::StencilFaceFlags::FRONT_AND_BACK,
                stencil_ref,
            );
            device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.tex_layout,
                0,
                &[self.desc.set_c],
                &[(slot as u32) * self.desc.comp_stride],
            );
            device.cmd_set_viewport(
                self.cmd,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: w as f32,
                    height: h as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            device.cmd_set_scissor(
                self.cmd,
                0,
                &[vk::Rect2D {
                    offset: vk::Offset2D {
                        x: sx as i32,
                        y: sy as i32,
                    },
                    extent: vk::Extent2D {
                        width: sw,
                        height: sh,
                    },
                }],
            );
            device.cmd_draw(self.cmd, 3, 1, 0, 0);
            device.cmd_end_render_pass(self.cmd);
        }
        Ok(())
    }

    /// Fetch-or-create the frost pyramid for backdrop size `(w, h)`:
    /// half-res `R16G16B16A16_SFLOAT` mip chain with per-level views
    /// and framebuffers against `render_pass16`.
    pub(super) fn ensure_phys_pyramid(
        &mut self,
        ctx: &VkContext,
        device: &ash::Device,
        w: u32,
        h: u32,
    ) -> Result<(), VulkanError> {
        use bitras_core::physical_glass::pyramid_mip_dims;
        if self.phys_pyramids.iter().any(|p| p.w == w && p.h == h) {
            return Ok(());
        }
        let dims = pyramid_mip_dims(w, h);
        let levels = dims.len().max(1) as u32;
        let (lw, lh) = dims.first().copied().unwrap_or((1, 1));
        let (img, mem) = ctx.create_image_fmt(
            lw.max(1),
            lh.max(1),
            levels,
            vk::Format::R16G16B16A16_SFLOAT,
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_DST,
        )?;
        // SAFETY: device live; views/fbs reference the fresh image.
        let mk_view = |device: &ash::Device, base: u32, count: u32| {
            // SAFETY: device live; view references the fresh image.
            unsafe {
                device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(img)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(vk::Format::R16G16B16A16_SFLOAT)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: base,
                            level_count: count,
                            base_array_layer: 0,
                            layer_count: 1,
                        }),
                    None,
                )
            }
        };
        let mut level_views = Vec::new();
        let mut level_fbs = Vec::new();
        let mut layouts = Vec::new();
        let mut created = true;
        for (k, &(dw, dh)) in dims.iter().enumerate() {
            match mk_view(device, k as u32, 1) {
                Ok(v) => {
                    level_views.push(v);
                    layouts.push(vk::ImageLayout::UNDEFINED);
                }
                Err(_) => {
                    created = false;
                    break;
                }
            }
            match unsafe {
                device.create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(self.render_pass16)
                        .attachments(std::slice::from_ref(&level_views[k]))
                        .width(dw.max(1))
                        .height(dh.max(1))
                        .layers(1),
                    None,
                )
            } {
                Ok(fb) => level_fbs.push(fb),
                Err(_) => {
                    created = false;
                    break;
                }
            }
        }
        if !created {
            unsafe {
                for fb in level_fbs {
                    device.destroy_framebuffer(fb, None);
                }
                for v in level_views {
                    device.destroy_image_view(v, None);
                }
                device.destroy_image(img, None);
                device.free_memory(mem, None);
            }
            return Err(VulkanError::Other("phys pyramid create failed".into()));
        }
        let view = match mk_view(device, 0, levels) {
            Ok(v) => v,
            Err(e) => {
                // SAFETY: every handle was created just above; nothing has
                // been published to self.phys_pyramids yet.
                unsafe {
                    for fb in level_fbs {
                        device.destroy_framebuffer(fb, None);
                    }
                    for v in level_views {
                        device.destroy_image_view(v, None);
                    }
                    device.destroy_image(img, None);
                    device.free_memory(mem, None);
                }
                return Err(VulkanError::Other(format!("phys pyramid view: {e:?}")));
            }
        };
        self.phys_pyramids.push(PhysPyramid {
            img,
            mem,
            view,
            level_views,
            level_fbs,
            layouts,
            w,
            h,
        });
        Ok(())
    }

    /// Downsample chain: sharp backdrop (`img_a`, SHADER_READ) ->
    /// pyramid level 0 -> level 1 ... Each level ends SHADER_READ.
    pub(super) fn build_phys_pyramid(
        &mut self,
        ctx: &VkContext,
        device: &ash::Device,
        w: u32,
        h: u32,
    ) -> Result<(), VulkanError> {
        use bitras_core::physical_glass::pyramid_mip_dims;
        self.ensure_phys_pyramid(ctx, device, w, h)?;
        let dims = pyramid_mip_dims(w, h);
        let idx = self
            .phys_pyramids
            .iter()
            .position(|p| p.w == w && p.h == h)
            .ok_or_else(|| VulkanError::Other("phys pyramid missing".into()))?;
        let sr = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
        let ca = vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL;
        let mut src_view = self.view_a;
        for (k, &(dw, dh)) in dims.iter().enumerate() {
            // Allocate + write a downsample set from the per-frame pool.
            let set = unsafe {
                let layouts = [self.desc.down_set_layout];
                device
                    .allocate_descriptor_sets(
                        &vk::DescriptorSetAllocateInfo::default()
                            .descriptor_pool(self.desc.phys_pool)
                            .set_layouts(&layouts),
                    )
                    .map_err(|e| VulkanError::Other(format!("phys down set: {e:?}")))?[0]
            };
            let src_info = vk::DescriptorImageInfo::default()
                .image_view(src_view)
                .image_layout(sr);
            let smp_info = vk::DescriptorImageInfo::default()
                .sampler(self.desc.sampler_mipmap)
                .image_layout(sr);
            unsafe {
                device.update_descriptor_sets(
                    &[
                        vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(0)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .image_info(std::slice::from_ref(&src_info)),
                        vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .image_info(std::slice::from_ref(&smp_info)),
                    ],
                    &[],
                );
            }
            let (img, fb) = {
                let pyr = &self.phys_pyramids[idx];
                (pyr.img, pyr.level_fbs[k])
            };
            transition_mip(
                device,
                self.cmd,
                img,
                k as u32,
                &mut self.phys_pyramids[idx].layouts[k],
                ca,
            );
            unsafe {
                begin_on(
                    device,
                    self.cmd,
                    self.render_pass16,
                    fb,
                    dw.max(1),
                    dh.max(1),
                );
                device.cmd_bind_pipeline(
                    self.cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    self.pipes.phys_down,
                );
                device.cmd_bind_descriptor_sets(
                    self.cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    self.pipes.down_layout,
                    0,
                    &[set],
                    &[],
                );
                device.cmd_set_viewport(
                    self.cmd,
                    0,
                    &[vk::Viewport {
                        x: 0.0,
                        y: 0.0,
                        width: dw.max(1) as f32,
                        height: dh.max(1) as f32,
                        min_depth: 0.0,
                        max_depth: 1.0,
                    }],
                );
                device.cmd_set_scissor(
                    self.cmd,
                    0,
                    &[vk::Rect2D {
                        offset: vk::Offset2D { x: 0, y: 0 },
                        extent: vk::Extent2D {
                            width: dw.max(1),
                            height: dh.max(1),
                        },
                    }],
                );
                device.cmd_draw(self.cmd, 3, 1, 0, 0);
                device.cmd_end_render_pass(self.cmd);
            }
            transition_mip(
                device,
                self.cmd,
                img,
                k as u32,
                &mut self.phys_pyramids[idx].layouts[k],
                sr,
            );
            src_view = self.phys_pyramids[idx].level_views[k];
        }
        Ok(())
    }

    /// Physical composite: fluence upload (like the lit pass) + expanded
    /// scissor + replace draw sampling backdrop/pyramid/fluence.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn composite_physical_pass(
        &mut self,
        ctx: &VkContext,
        device: &ash::Device,
        fb: vk::Framebuffer,
        op: &LitGlassOp,
        slot: usize,
        w: u32,
        h: u32,
        stencil_ref: u32,
    ) -> Result<(), VulkanError> {
        use bitras_core::physical_glass::{reach_for, GlassSlab};
        let o = op.optics.sanitized();
        let slab = GlassSlab::from_optics(op.rect, op.border_radius, &o);
        let reach = reach_for(&o.settings);
        let mut min_x = slab.a[0];
        let mut min_y = slab.a[1];
        let mut max_x = slab.a[0] + slab.a[2].max(0.0);
        let mut max_y = slab.a[1] + slab.a[3].max(0.0);
        if slab.b[2] > 0.0 {
            min_x = min_x.min(slab.b[0]);
            min_y = min_y.min(slab.b[1]);
            max_x = max_x.max(slab.b[0] + slab.b[2]);
            max_y = max_y.max(slab.b[1] + slab.b[3]);
        }
        let dsx = (min_x - reach).floor().max(0.0) as u32;
        let dsy = (min_y - reach).floor().max(0.0) as u32;
        let dex = ((max_x + reach).ceil() as i64).clamp(0, w as i64) as u32;
        let dey = ((max_y + reach).ceil() as i64).clamp(0, h as i64) as u32;
        if dex <= dsx || dey <= dsy {
            return Ok(());
        }
        let (dsw, dsh) = (dex - dsx, dey - dsy);
        let (sx, sy, sw, sh) = match self.damage_scissor {
            Some((dx, dy, dw, dh)) => {
                let ix0 = dsx.max(dx);
                let iy0 = dsy.max(dy);
                let ix1 = (dsx + dsw).min(dx + dw);
                let iy1 = (dsy + dsh).min(dy + dh);
                if ix1 <= ix0 || iy1 <= iy0 {
                    return Ok(());
                }
                (ix0, iy0, ix1 - ix0, iy1 - iy0)
            }
            None => (dsx, dsy, dsw.max(1), dsh.max(1)),
        };
        // Fluence image (same encoding as the lit pass).
        let (fw, fh, pixels, mut fluence_layout): (u32, u32, Vec<u8>, vk::ImageLayout) =
            match &op.fluence_grid {
                Some(grid) => {
                    let max = bitras_core::lighting::MAX_FLUENCE_RESOLUTION as u32;
                    let fw = grid.width.clamp(1, max);
                    let fh = grid.height.clamp(1, max);
                    let mut px = vec![0u8; (fw * fh) as usize * 4];
                    for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let v = grid
                            .values
                            .get(i)
                            .copied()
                            .filter(|v| v.is_finite())
                            .map(|v| v.clamp(0.0, 4.0))
                            .unwrap_or(0.0);
                        let b = (v * (255.0 / 4.0)).round() as u8;
                        p[0] = b;
                        p[1] = b;
                        p[2] = b;
                        p[3] = 255;
                    }
                    (fw, fh, px, vk::ImageLayout::UNDEFINED)
                }
                None => (1, 1, vec![64u8, 64, 64, 255], vk::ImageLayout::UNDEFINED),
            };
        let (img, mem) = ctx.create_image(fw, fh)?;
        let view = match unsafe {
            device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(img)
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
                unsafe {
                    device.destroy_image(img, None);
                    device.free_memory(mem, None);
                }
                return Err(VulkanError::Other(format!("phys fluence view: {e:?}")));
            }
        };
        let host_flags =
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let (stg, stg_mem) = match ctx.create_buffer(
            pixels.len() as u64,
            vk::BufferUsageFlags::TRANSFER_SRC,
            host_flags,
        ) {
            Ok(pair) => pair,
            Err(e) => {
                unsafe {
                    device.destroy_image_view(view, None);
                    device.destroy_image(img, None);
                    device.free_memory(mem, None);
                }
                return Err(e);
            }
        };
        if let Err(e) = ctx.write_mapped(stg_mem, &pixels) {
            unsafe {
                device.destroy_buffer(stg, None);
                device.free_memory(stg_mem, None);
                device.destroy_image_view(view, None);
                device.destroy_image(img, None);
                device.free_memory(mem, None);
            }
            return Err(e);
        }
        self.pending_lit_staging.push((stg, stg_mem));
        self.pending_lit_images.push((img, mem, view));
        let set = unsafe {
            let layouts = [self.desc.phys_set_layout];
            device
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(self.desc.phys_pool)
                        .set_layouts(&layouts),
                )
                .map_err(|e| VulkanError::Other(format!("phys set: {e:?}")))?[0]
        };
        let pyr_view = self
            .phys_pyramids
            .iter()
            .find(|p| p.w == w && p.h == h)
            .map(|p| p.view)
            .ok_or_else(|| VulkanError::Other("phys pyramid view missing".into()))?;
        unsafe {
            transition(
                device,
                self.cmd,
                img,
                &mut fluence_layout,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            );
            copy_buffer_to_image(device, self.cmd, stg, img, 0, fw, 0, 0, fw, fh);
            transition(
                device,
                self.cmd,
                img,
                &mut fluence_layout,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            );
            let sr = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
            let buf_info = vk::DescriptorBufferInfo::default()
                .buffer(self.desc.phys_buf)
                .offset(0)
                .range(crate::frame::desc::PHYS_UNIFORM_SIZE as u64);
            let back_info = vk::DescriptorImageInfo::default()
                .image_view(self.view_a)
                .image_layout(sr);
            let pyr_info = vk::DescriptorImageInfo::default()
                .image_view(pyr_view)
                .image_layout(sr);
            let flu_info = vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(sr);
            let smp_info = vk::DescriptorImageInfo::default()
                .sampler(self.desc.sampler_mipmap)
                .image_layout(sr);
            device.update_descriptor_sets(
                &[
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(0)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                        .buffer_info(std::slice::from_ref(&buf_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(1)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(std::slice::from_ref(&back_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(2)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(std::slice::from_ref(&pyr_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(3)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(std::slice::from_ref(&flu_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(4)
                        .descriptor_type(vk::DescriptorType::SAMPLER)
                        .image_info(std::slice::from_ref(&smp_info)),
                ],
                &[],
            );
            begin_on(device, self.cmd, self.render_pass, fb, w, h);
            device.cmd_bind_pipeline(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.phys_comp,
            );
            device.cmd_set_stencil_reference(
                self.cmd,
                vk::StencilFaceFlags::FRONT_AND_BACK,
                stencil_ref,
            );
            device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.phys_layout,
                0,
                &[set],
                &[(slot as u32) * self.desc.phys_stride],
            );
            device.cmd_set_viewport(
                self.cmd,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: w as f32,
                    height: h as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            device.cmd_set_scissor(
                self.cmd,
                0,
                &[vk::Rect2D {
                    offset: vk::Offset2D {
                        x: sx as i32,
                        y: sy as i32,
                    },
                    extent: vk::Extent2D {
                        width: sw,
                        height: sh,
                    },
                }],
            );
            device.cmd_draw(self.cmd, 3, 1, 0, 0);
            device.cmd_end_render_pass(self.cmd);
        }
        Ok(())
    }

    /// Lit-glass counterpart of [`Self::composite_pass`]: uploads the
    /// op's fluence grid (or a 1x1 value-1.0 fallback) into a per-frame
    /// image, updates the pre-allocated 4-binding set, and draws with the
    /// dedicated lit pipeline and 144-byte uniform slot.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn composite_lit_pass(
        &mut self,
        ctx: &VkContext,
        device: &ash::Device,
        fb: vk::Framebuffer,
        op: &LitGlassOp,
        slot: usize,
        set: vk::DescriptorSet,
        w: u32,
        h: u32,
        stencil_ref: u32,
    ) -> Result<(), VulkanError> {
        let r = &op.rect;
        if r.x >= w as f32 || r.y >= h as f32 {
            return Ok(());
        }
        let (dsx, dsy, dsw, dsh) = (
            r.x.max(0.0) as u32,
            r.y.max(0.0) as u32,
            (r.width.max(0.0) as u32).min(w.saturating_sub(r.x.max(0.0) as u32)),
            (r.height.max(0.0) as u32).min(h.saturating_sub(r.y.max(0.0) as u32)),
        );
        let (sx, sy, sw, sh) = match self.damage_scissor {
            Some((dx, dy, dw, dh)) => {
                let ix0 = dsx.max(dx);
                let iy0 = dsy.max(dy);
                let ix1 = (dsx + dsw).min(dx + dw);
                let iy1 = (dsy + dsh).min(dy + dh);
                if ix1 <= ix0 || iy1 <= iy0 {
                    return Ok(());
                }
                (ix0, iy0, ix1 - ix0, iy1 - iy0)
            }
            None => (dsx, dsy, dsw.max(1), dsh.max(1)),
        };
        // Encode the fluence grid: value/4 maps into 0..=255 so the shader
        // decodes with `sample * 4`. A missing grid is fluence 1.0 (64).
        let (fw, fh, pixels, mut fluence_layout): (u32, u32, Vec<u8>, vk::ImageLayout) =
            match &op.fluence_grid {
                Some(grid) => {
                    let max = bitras_core::lighting::MAX_FLUENCE_RESOLUTION as u32;
                    let fw = grid.width.clamp(1, max);
                    let fh = grid.height.clamp(1, max);
                    let mut px = vec![0u8; (fw * fh) as usize * 4];
                    for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let v = grid
                            .values
                            .get(i)
                            .copied()
                            .filter(|v| v.is_finite())
                            .map(|v| v.clamp(0.0, 4.0))
                            .unwrap_or(0.0);
                        let b = (v * (255.0 / 4.0)).round() as u8;
                        p[0] = b;
                        p[1] = b;
                        p[2] = b;
                        p[3] = 255;
                    }
                    (fw, fh, px, vk::ImageLayout::UNDEFINED)
                }
                None => (1, 1, vec![64u8, 64, 64, 255], vk::ImageLayout::UNDEFINED),
            };
        let (img, mem) = ctx.create_image(fw, fh)?;
        let view = match unsafe {
            device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(img)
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
                unsafe {
                    device.destroy_image(img, None);
                    device.free_memory(mem, None);
                }
                return Err(VulkanError::Other(format!("lit fluence view: {e:?}")));
            }
        };
        let host_flags =
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let (stg, stg_mem) = match ctx.create_buffer(
            pixels.len() as u64,
            vk::BufferUsageFlags::TRANSFER_SRC,
            host_flags,
        ) {
            Ok(pair) => pair,
            Err(e) => {
                unsafe {
                    device.destroy_image_view(view, None);
                    device.destroy_image(img, None);
                    device.free_memory(mem, None);
                }
                return Err(e);
            }
        };
        if let Err(e) = ctx.write_mapped(stg_mem, &pixels) {
            unsafe {
                device.destroy_buffer(stg, None);
                device.free_memory(stg_mem, None);
                device.destroy_image_view(view, None);
                device.destroy_image(img, None);
                device.free_memory(mem, None);
            }
            return Err(e);
        }
        self.pending_lit_staging.push((stg, stg_mem));
        self.pending_lit_images.push((img, mem, view));
        // SAFETY: live device; the image is per-frame and transitioned
        // explicitly; descriptor set was allocated from the reset pool.
        unsafe {
            transition(
                device,
                self.cmd,
                img,
                &mut fluence_layout,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            );
            copy_buffer_to_image(device, self.cmd, stg, img, 0, fw, 0, 0, fw, fh);
            transition(
                device,
                self.cmd,
                img,
                &mut fluence_layout,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            );
            let sr = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;
            let buf_info = vk::DescriptorBufferInfo::default()
                .buffer(self.desc.comp_buf)
                .offset(0)
                .range(144);
            let src_info = vk::DescriptorImageInfo::default()
                .image_view(self.view_a)
                .image_layout(sr);
            let smp_info = vk::DescriptorImageInfo::default()
                .sampler(self.desc.sampler)
                .image_layout(sr);
            let flu_info = vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(sr);
            device.update_descriptor_sets(
                &[
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(0)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                        .buffer_info(std::slice::from_ref(&buf_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(1)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(std::slice::from_ref(&src_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(2)
                        .descriptor_type(vk::DescriptorType::SAMPLER)
                        .image_info(std::slice::from_ref(&smp_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(3)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(std::slice::from_ref(&flu_info)),
                ],
                &[],
            );
            begin_on(device, self.cmd, self.render_pass, fb, w, h);
            device.cmd_bind_pipeline(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.lit_comp,
            );
            device.cmd_set_stencil_reference(
                self.cmd,
                vk::StencilFaceFlags::FRONT_AND_BACK,
                stencil_ref,
            );
            device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipes.lit_layout,
                0,
                &[set],
                &[(slot as u32) * self.desc.comp_stride],
            );
            device.cmd_set_viewport(
                self.cmd,
                0,
                &[vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: w as f32,
                    height: h as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }],
            );
            device.cmd_set_scissor(
                self.cmd,
                0,
                &[vk::Rect2D {
                    offset: vk::Offset2D {
                        x: sx as i32,
                        y: sy as i32,
                    },
                    extent: vk::Extent2D {
                        width: sw,
                        height: sh,
                    },
                }],
            );
            device.cmd_draw(self.cmd, 3, 1, 0, 0);
            device.cmd_end_render_pass(self.cmd);
        }
        Ok(())
    }
}
