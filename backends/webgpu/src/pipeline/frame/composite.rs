//! Layer compositing and custom-shader draws for
//! `GpuPipe` (split from `frame.rs`, WP-19 pure move).

use super::helpers::*;
use super::*;

use bitras_core::blur::kawase_offsets;

impl GpuPipe {
    /// Composite one finished layer over its parent target (F-039):
    /// optional Kawase blur ping-pong (layer <-> view_a), optional parent
    /// copy for separable modes, then the blit/separable fullscreen pass
    /// at the layer offset with the layer's blend state.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn composite_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        op: &LayerOp,
        slot: usize,
        parent: TargetKind,
        stencil_ref: u32,
        mask_mode: u8,
        layer_dims: (u32, u32, f32, f32),
        parent_dims: (u32, u32, f32, f32),
        damage: Option<(u32, u32, u32, u32)>,
    ) {
        let (w, h) = (layer_dims.0, layer_dims.1);
        let layer_view0 = self.layer_target_views_sized(slot, layer_dims).0;
        let mut landed_view = layer_view0.clone();
        // F-107: sharp snapshot into tex_b for the mask-style pass
        // (sep dst-copy later reuses tex_b after the style pass).
        let styled = op.mask_style != bitras_core::scene::MaskStyle::Normal;
        if styled {
            let layer_tex = self.layer_target_views_sized(slot, layer_dims).2;
            copy_full(encoder, &layer_tex, &self.scratch_b_sized(w, h).0, w, h);
        }
        let mut landed_is_layer = true;
        if op.blur > 0.0 {
            let offsets = kawase_offsets(op.blur.max(0.0));
            let mut src_is_layer = true;
            for &off in &offsets {
                if src_is_layer {
                    let lv = self.layer_target_views_sized(slot, layer_dims).0;
                    self.kawase_pass(encoder, &lv, &self.scratch_a_sized(w, h).1, off, w, h);
                } else {
                    let lv = self.layer_target_views_sized(slot, layer_dims).0;
                    self.kawase_pass(encoder, &self.scratch_a_sized(w, h).1, &lv, off, w, h);
                }
                landed_view = if src_is_layer {
                    self.scratch_a_sized(w, h).1
                } else {
                    self.layer_target_views_sized(slot, layer_dims).0
                };
                landed_is_layer = !src_is_layer;
                src_is_layer = !src_is_layer;
            }
        }
        if styled {
            // F-107: style pass into the other surface (tex_a when
            // landed is the layer, else the layer texture).
            let mut pc = [0u32; 68];
            pc[0] = match op.mask_style {
                bitras_core::scene::MaskStyle::Outer => 1,
                bitras_core::scene::MaskStyle::Inner => 2,
                bitras_core::scene::MaskStyle::Solid => 3,
                bitras_core::scene::MaskStyle::Normal => 0,
            };
            pc[1] = 1.0f32.to_bits();
            // WG-2: fresh uniform buffer per style pass (a shared buffer
            // would expose the last write to every pass in this submit).
            let style_ub = buf(
                &self.device,
                "bitras-style-ub",
                272,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            );
            self.queue
                .write_buffer(&style_ub, 0, bytemuck::cast_slice(&pc));
            let dst_view = if landed_is_layer {
                self.scratch_a_sized(w, h).1
            } else {
                layer_view0.clone()
            };
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bitras-style-bg"),
                layout: &self.blit_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: style_ub.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&landed_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&landed_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&self.scratch_b_sized(w, h).1),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            let mut pass = begin_pass(encoder, &dst_view, wgpu::LoadOp::Load, None);
            pass.set_pipeline(&self.blit_style);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            landed_view = dst_view;
        }
        let (parent_view, parent_stencil, parent_tex) = self.target_views(parent);
        let sep = sep_mode_index(op.blend);
        if sep.is_some() {
            // Destination copy for the separable shader (binding 2).
            copy_full(
                encoder,
                &parent_tex,
                &self.scratch_b_sized(parent_dims.0, parent_dims.1).0,
                parent_dims.0,
                parent_dims.1,
            );
        }
        let mask_view = if mask_mode > 0 {
            self.mask_target_views(layer_dims).0
        } else {
            landed_view.clone()
        };
        let (pipe, mode_bits) = match sep {
            Some(m) => (&self.blit_sep, m),
            None => (&self.blit_pd[pd_blend_index(op.blend)], 0),
        };
        // F-124: displacement surface map binds the aux slot
        // (blit: u_aux; sep: u_mask) and wins over the mask there.
        // WG-3: a missing slot yields no map (mirrors Vulkan, never
        // lazily allocates a blank surface target), and the separable
        // path region-copies into a layer-sized target too instead of
        // binding a raw surface of a different extent as u_mask.
        let mut disp_temp_tex: Option<wgpu::Texture> = None;
        let disp_surface_view = op.displacement.and_then(|d| match d.map {
            Some(bitras_core::scene::DisplacementMap::Surface(slot)) => {
                let slot = slot as usize;
                match self.surface_entry_dims(slot) {
                    Some(d) if d == layer_dims => Some(self.surface_views_unchecked(slot).0),
                    Some((sw, sh, sox, soy)) => {
                        // F-272: region-copy the surface rect into a
                        // layer-sized target (texel-aligned), then
                        // sample that. Non-separable uses the dead
                        // B scratch; sep keeps B for the parent copy,
                        // so it gets a fresh temporary target.
                        let (btex, bview) = if sep.is_none() {
                            self.scratch_b_sized(w, h)
                        } else {
                            let (t, v) = crate::pipeline::res::make_target(
                                &self.device,
                                "bitras-disp-map",
                                w.max(1),
                                h.max(1),
                            );
                            let tex = t.clone();
                            disp_temp_tex = Some(t);
                            (tex, v)
                        };
                        {
                            let _pass = begin_pass(
                                encoder,
                                &bview,
                                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                None,
                            );
                        }
                        let (_, _, stex) = self.surface_views_unchecked(slot);
                        let (sx, sy) = (
                            (layer_dims.2 - sox).max(0.0) as u32,
                            (layer_dims.3 - soy).max(0.0) as u32,
                        );
                        let (dx, dy) = (
                            (sox - layer_dims.2).max(0.0) as u32,
                            (soy - layer_dims.3).max(0.0) as u32,
                        );
                        let cw = sw.saturating_sub(sx).min(w.saturating_sub(dx));
                        let ch = sh.saturating_sub(sy).min(h.saturating_sub(dy));
                        if cw > 0 && ch > 0 {
                            encoder.copy_texture_to_texture(
                                wgpu::TexelCopyTextureInfo {
                                    texture: &stex,
                                    mip_level: 0,
                                    origin: wgpu::Origin3d { x: sx, y: sy, z: 0 },
                                    aspect: wgpu::TextureAspect::All,
                                },
                                wgpu::TexelCopyTextureInfo {
                                    texture: &btex,
                                    mip_level: 0,
                                    origin: wgpu::Origin3d { x: dx, y: dy, z: 0 },
                                    aspect: wgpu::TextureAspect::All,
                                },
                                wgpu::Extent3d {
                                    width: cw,
                                    height: ch,
                                    depth_or_array_layers: 1,
                                },
                            );
                        }
                        Some(bview)
                    }
                    None => None,
                }
            }
            _ => None,
        });
        let aux_view = if sep.is_some() {
            self.scratch_b_sized(parent_dims.0, parent_dims.1).1
        } else if let Some(v) = &disp_surface_view {
            v.clone()
        } else if mask_mode > 0 {
            mask_view.clone()
        } else {
            landed_view.clone()
        };
        let mask_bind_view = if sep.is_some() {
            if let Some(v) = &disp_surface_view {
                v.clone()
            } else if mask_mode > 0 {
                mask_view.clone()
            } else {
                landed_view.clone()
            }
        } else {
            landed_view.clone()
        };
        // Push-like uniforms (40 bytes, F-054): mode, opacity,
        // use_mask, filter_kind, radius.xy, texel.xy, pad2.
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
        // F-055: 176B push layout (see Vulkan twin for the map).
        let morph_kind = filter_kind;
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
        // F-268: layer origin in surface px (kernel[12].yz tail is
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
            // F-076: params packed into kernel words (16..36), mirrors Vulkan record.rs.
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
        // F-118: fresh uniform buffer per composite -- pops recorded
        // into one encoder submit all read the shared buffer's final
        // contents, so nested filter pops would alias (the style_ub
        // precedent, F-107). Per-pop bind groups already allocate;
        // the buffer follows the same rhythm.
        let blit_ub = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bitras-blit-push"),
            size: 272,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&blit_ub, 0, bytemuck::cast_slice(&pc));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitras-blit-bg"),
            layout: &self.blit_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: blit_ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&landed_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&aux_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&mask_bind_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        // Offset viewport + scissor intersected with damage/parent.
        // D-31 (F-267): the layer texture blits through the viewport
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
        if let Some((ox, oy, ow, oh)) = damage {
            sx0 = sx0.max(ox as f32 - parent_dims.2);
            sy0 = sy0.max(oy as f32 - parent_dims.3);
            sx1 = sx1.min((ox + ow) as f32 - parent_dims.2);
            sy1 = sy1.min((oy + oh) as f32 - parent_dims.3);
        }
        if sx1 <= sx0 || sy1 <= sy0 {
            return;
        }
        // L8/L9: NaN viewport origins/extents are validation errors.
        if !(vx.is_finite() && vy.is_finite() && vw.is_finite() && vh.is_finite()) {
            return;
        }
        let mut pass = begin_stencil_pass(
            encoder,
            &parent_view,
            &parent_stencil,
            wgpu::LoadOp::Load,
            wgpu::LoadOp::Load,
            damage,
        );
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
        pass.set_scissor_rect(
            sx0 as u32,
            sy0 as u32,
            (sx1 - sx0) as u32,
            (sy1 - sy0) as u32,
        );
        pass.set_stencil_reference(stencil_ref);
        pass.draw(0..3, 0..1);
        drop(disp_temp_tex);
    }

    /// F-123: fetch-or-compile the pipeline for a wrapped custom
    /// shader module (naga-validated first; invalid modules
    /// return None and the draw is skipped).
    fn custom_pipeline(&self, wgsl: &str) -> Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)> {
        let wrapped = format!("{CUSTOM_VS_WGSL}\n{wgsl}");
        if let Some(hit) = self.custom_pipes.borrow().get(wrapped.as_str()) {
            return Some(hit.clone());
        }
        let module = match naga::front::wgsl::parse_str(&wrapped) {
            Ok(m) => m,
            Err(e) => {
                bitras_core::bitras_warn!(
                    "[bitras/webgpu] custom shader parse failed, draw skipped: {e}"
                );
                return None;
            }
        };
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        if let Err(e) = validator.validate(&module) {
            bitras_core::bitras_warn!(
                "[bitras/webgpu] custom shader validation failed, draw skipped: {e}"
            );
            return None;
        }
        let shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("bitras-custom-shader"),
                source: wgpu::ShaderSource::Wgsl(wrapped.clone().into()),
            });
        let layout = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("bitras-custom-layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(64),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(32),
                        },
                        count: None,
                    },
                ],
            });
        let pipe_layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("bitras-custom-pipe-layout"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
        let pipe = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("bitras-custom-pipe"),
                layout: Some(&pipe_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("bitras_vs"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: STENCIL_FMT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: wgpu::StencilState {
                        front: wgpu::StencilFaceState {
                            compare: wgpu::CompareFunction::Equal,
                            fail_op: wgpu::StencilOperation::Keep,
                            depth_fail_op: wgpu::StencilOperation::Keep,
                            pass_op: wgpu::StencilOperation::Keep,
                        },
                        back: wgpu::StencilFaceState {
                            compare: wgpu::CompareFunction::Equal,
                            fail_op: wgpu::StencilOperation::Keep,
                            depth_fail_op: wgpu::StencilOperation::Keep,
                            pass_op: wgpu::StencilOperation::Keep,
                        },
                        read_mask: 0xFF,
                        write_mask: 0x00,
                    },
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: TEX_FMT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            });
        {
            let mut pipes = self.custom_pipes.borrow_mut();
            if pipes.len() >= 64 {
                pipes.clear();
            }
            pipes.insert(
                wrapped.clone().into_boxed_str(),
                (pipe.clone(), layout.clone()),
            );
        }
        Some((pipe, layout))
    }

    /// F-123: draw one custom WGSL shader over its rect (replace
    /// blending, stencil-clipped like other composites). Uniform
    /// buffers are allocated per draw (shared-buffer aliasing
    /// across one submit, F-118).
    pub(super) fn draw_custom_shader(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        dst_view: &wgpu::TextureView,
        dst_stencil: &wgpu::TextureView,
        op: &CustomShaderOp,
        stencil_ref: u32,
        damage: Option<(u32, u32, u32, u32)>,
    ) {
        let r = &op.rect;
        if r.width <= 0.0 || r.height <= 0.0 {
            return;
        }
        let Some((pipe, layout)) = self.custom_pipeline(&op.wgsl) else {
            return;
        };
        let mkbuf = |data: &[u8]| {
            let b = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bitras-custom-ub"),
                size: data.len() as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: true,
            });
            b.slice(..)
                .get_mapped_range_mut()
                .expect("fresh buffer maps")
                .copy_from_slice(data);
            b.unmap();
            b
        };
        let user_ub = mkbuf(bytemuck::cast_slice(&op.uniforms));
        let frame_data: [f32; 8] = [
            r.x,
            r.y,
            r.width,
            r.height,
            self.width.max(1) as f32,
            self.height.max(1) as f32,
            0.0,
            0.0,
        ];
        let frame_ub = mkbuf(bytemuck::cast_slice(&frame_data));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitras-custom-bg"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: user_ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: frame_ub.as_entire_binding(),
                },
            ],
        });
        let mut pass = begin_stencil_pass(
            encoder,
            dst_view,
            dst_stencil,
            wgpu::LoadOp::Load,
            wgpu::LoadOp::Load,
            damage,
        );
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.set_stencil_reference(stencil_ref);
        pass.draw(0..3, 0..1);
    }

    /// SDF + tint + grade composite of the blurred texture over the target,
    /// scissored to the glass rect.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn composite_rect(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        dst_stencil: &wgpu::TextureView,
        op: &GlassOp,
        stencil_ref: u32,
        damage: Option<(u32, u32, u32, u32)>,
    ) {
        let r = &op.rect;
        if r.x >= self.width as f32 || r.y >= self.height as f32 {
            return;
        }
        let u = CompUniforms {
            rect: [r.x, r.y, r.width, r.height],
            tint: [op.tint.r, op.tint.g, op.tint.b, op.tint.a],
            params: [
                op.border_radius[0].max(0.0),
                1.0 / self.width.max(1) as f32,
                1.0 / self.height.max(1) as f32,
                1.0,
            ],
            // F-064: surface.z carries the fresnel rim flag.
            surface: [
                self.width as f32,
                self.height as f32,
                if op.fresnel { 1.0 } else { 0.0 },
                0.0,
            ],
            radius: comp_slot_radius(op.border_radius),
        };
        // WG-2: fresh per-op uniform buffer (same reason as lit below).
        let ub = buf(
            &self.device,
            "bitras-comp-ub",
            std::mem::size_of::<CompUniforms>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        self.queue.write_buffer(&ub, 0, bytemuck::bytes_of(&u));
        let bg = bind_tex(
            &self.device,
            &self.tex_bg_layout,
            "bitras-comp-bg",
            &ub,
            src_view,
            &self.sampler,
        );
        // Glass scissor intersected with the damage rect (F-031): the
        // composite must not repaint preserved pixels outside damage.
        let sx = r.x.max(0.0) as u32;
        let sy = r.y.max(0.0) as u32;
        let mut sw = (r.width.max(0.0) as u32)
            .min(self.width.saturating_sub(sx))
            .max(1);
        let mut sh = (r.height.max(0.0) as u32)
            .min(self.height.saturating_sub(sy))
            .max(1);
        let (sx, sy) = match damage {
            Some((dx, dy, dw, dh)) => {
                let ix0 = sx.max(dx);
                let iy0 = sy.max(dy);
                let ix1 = (sx + sw).min(dx + dw);
                let iy1 = (sy + sh).min(dy + dh);
                if ix1 <= ix0 || iy1 <= iy0 {
                    return;
                }
                sw = ix1 - ix0;
                sh = iy1 - iy0;
                (ix0, iy0)
            }
            None => (sx, sy),
        };
        let mut pass = begin_stencil_pass(
            encoder,
            dst_view,
            dst_stencil,
            wgpu::LoadOp::Load,
            wgpu::LoadOp::Load,
            None,
        );
        pass.set_scissor_rect(sx, sy, sw, sh);
        pass.set_pipeline(&self.comp_pipe);
        pass.set_stencil_reference(stencil_ref);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Lit counterpart of [`Self::composite_rect`]: same scissor and
    /// stencil contract, 144-byte uniforms, dedicated pipeline and
    /// fluence texture. `fluence_view` must be a valid 1x1-or-grid
    /// texture view (the replay supplies the uniform fallback).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn composite_lit_rect(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_view: &wgpu::TextureView,
        fluence_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        dst_stencil: &wgpu::TextureView,
        op: &LitGlassOp,
        stencil_ref: u32,
        damage: Option<(u32, u32, u32, u32)>,
    ) {
        let r = &op.rect;
        if r.x >= self.width as f32 || r.y >= self.height as f32 {
            return;
        }
        let u = LitCompUniforms::from_op(op, self.width, self.height);
        // Per-op uniform buffer: a shared buffer would take the last
        // write for every composite recorded in the same submit.
        let ub = buf(
            &self.device,
            "bitras-lit-comp-ub",
            144,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        self.queue.write_buffer(&ub, 0, bytemuck::bytes_of(&u));
        let bg = bind_lit_tex(
            &self.device,
            &self.lit_tex_bg_layout,
            "bitras-lit-comp-bg",
            &ub,
            src_view,
            fluence_view,
            &self.sampler,
        );
        let sx = r.x.max(0.0) as u32;
        let sy = r.y.max(0.0) as u32;
        let mut sw = (r.width.max(0.0) as u32)
            .min(self.width.saturating_sub(sx))
            .max(1);
        let mut sh = (r.height.max(0.0) as u32)
            .min(self.height.saturating_sub(sy))
            .max(1);
        let (sx, sy) = match damage {
            Some((dx, dy, dw, dh)) => {
                let ix0 = sx.max(dx);
                let iy0 = sy.max(dy);
                let ix1 = (sx + sw).min(dx + dw);
                let iy1 = (sy + sh).min(dy + dh);
                if ix1 <= ix0 || iy1 <= iy0 {
                    return;
                }
                sw = ix1 - ix0;
                sh = iy1 - iy0;
                (ix0, iy0)
            }
            None => (sx, sy),
        };
        let mut pass = begin_stencil_pass(
            encoder,
            dst_view,
            dst_stencil,
            wgpu::LoadOp::Load,
            wgpu::LoadOp::Load,
            None,
        );
        pass.set_scissor_rect(sx, sy, sw, sh);
        pass.set_pipeline(&self.lit_comp_pipe);
        pass.set_stencil_reference(stencil_ref);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Frost pyramid over the sharp backdrop copy: half-res first level
    /// (13-tap downsample), then level-by-level. Returns the full-mip
    /// pyramid view over the cached `Rgba16Float` texture.
    pub(super) fn build_physical_pyramid(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        backdrop_tex: &wgpu::Texture,
        backdrop_view: &wgpu::TextureView,
        w: u32,
        h: u32,
    ) -> wgpu::TextureView {
        use bitras_core::physical_glass::pyramid_mip_dims;
        let dims = pyramid_mip_dims(w, h);
        let levels = dims.len().max(1) as u32;
        let (lw, lh) = dims.first().copied().unwrap_or((1, 1));
        // Fetch-or-create the cached pyramid texture for this size.
        let tex = {
            let mut cache = self.phys_pyramid.borrow_mut();
            let fresh = !matches!(
                cache.as_ref(),
                Some((ew, eh, _, _)) if *ew == w && *eh == h
            );
            if fresh {
                let t = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("bitras-phys-pyramid"),
                    size: wgpu::Extent3d {
                        width: lw.max(1),
                        height: lh.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: levels,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let v = t.create_view(&wgpu::TextureViewDescriptor::default());
                *cache = Some((w, h, t.clone(), v));
            }
            cache.as_ref().expect("cache populated above").2.clone()
        };
        let _ = backdrop_tex;
        let level_view = |level: u32| {
            tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("bitras-phys-level"),
                format: None,
                dimension: None,
                aspect: wgpu::TextureAspect::All,
                base_mip_level: level,
                mip_level_count: Some(1),
                base_array_layer: 0,
                array_layer_count: None,
                swizzle: wgpu::TextureComponentSwizzle::default(),
                usage: None,
            })
        };
        let mut src_view = backdrop_view.clone();
        for k in 0..levels {
            let dst_view = level_view(k);
            let bg = bind_down_tex(
                &self.device,
                &self.down_tex_bg_layout,
                "bitras-phys-down-bg",
                &src_view,
                &self.sampler_phys,
            );
            let mut pass = begin_pass(encoder, &dst_view, wgpu::LoadOp::Load, None);
            pass.set_pipeline(&self.phys_down_pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            src_view = dst_view;
        }
        tex.create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// Physical counterpart of [`Self::composite_lit_rect`]: expanded
    /// scissor (shadow reach + union shape B), replace blending, the
    /// full-frame backdrop + pyramid sampled by the slab shader.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn composite_physical_rect(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        backdrop_view: &wgpu::TextureView,
        pyramid_view: &wgpu::TextureView,
        fluence_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        dst_stencil: &wgpu::TextureView,
        op: &LitGlassOp,
        stencil_ref: u32,
        damage: Option<(u32, u32, u32, u32)>,
        target_dims: (u32, u32, f32, f32),
    ) {
        use bitras_core::physical_glass::{reach_for, GlassSlab};
        let (tw, th, ox, oy) = target_dims;
        if tw == 0 || th == 0 {
            return;
        }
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
        // Surface -> target-local pixels.
        let x0 = (min_x - ox - reach).floor().max(0.0) as u32;
        let y0 = (min_y - oy - reach).floor().max(0.0) as u32;
        let x1 = ((max_x - ox + reach).ceil() as i64).clamp(0, tw as i64) as u32;
        let y1 = ((max_y - oy + reach).ceil() as i64).clamp(0, th as i64) as u32;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let (mut sx, mut sy, mut sw, mut sh) = (x0, y0, x1 - x0, y1 - y0);
        if let Some((dx, dy, dw, dh)) = damage {
            let ix0 = sx.max(dx);
            let iy0 = sy.max(dy);
            let ix1 = (sx + sw).min(dx + dw);
            let iy1 = (sy + sh).min(dy + dh);
            if ix1 <= ix0 || iy1 <= iy0 {
                return;
            }
            sx = ix0;
            sy = iy0;
            sw = ix1 - ix0;
            sh = iy1 - iy0;
        }
        let u = PhysUniforms::from_op(op, tw, th, (ox, oy));
        let ub = buf(
            &self.device,
            "bitras-phys-ub",
            std::mem::size_of::<PhysUniforms>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        self.queue.write_buffer(&ub, 0, bytemuck::bytes_of(&u));
        let bg = bind_phys_tex(
            &self.device,
            &self.phys_tex_bg_layout,
            "bitras-phys-bg",
            &ub,
            backdrop_view,
            pyramid_view,
            fluence_view,
            &self.sampler_phys,
        );
        let mut pass = begin_stencil_pass(
            encoder,
            dst_view,
            dst_stencil,
            wgpu::LoadOp::Load,
            wgpu::LoadOp::Load,
            None,
        );
        pass.set_scissor_rect(sx, sy, sw, sh);
        pass.set_pipeline(&self.phys_comp_pipe);
        pass.set_stencil_reference(stencil_ref);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Create the single-channel fluence texture for one lit op.
    /// Returns the view to bind at lit-composite binding 3; a missing
    /// grid falls back to a 1x1 texture holding fluence 1.0, matching
    /// the CPU reference. Values are encoded as `value / 4 * 255` so
    /// the shader decodes with `sample * 4`.
    pub(super) fn lit_fluence_view(
        &self,
        grid: Option<&bitras_core::lighting::FluenceGrid>,
    ) -> wgpu::TextureView {
        let Some(grid) = grid else {
            return self.lit_default_fluence_view();
        };
        let max = bitras_core::lighting::MAX_FLUENCE_RESOLUTION as u32;
        let w = grid.width.clamp(1, max);
        let h = grid.height.clamp(1, max);
        let count = (w * h) as usize;
        let mut pixels = vec![0u8; count * 4];
        for (i, px) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let value = grid
                .values
                .get(i)
                .copied()
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 4.0))
                .unwrap_or(0.0);
            let byte = (value * (255.0 / 4.0)).round() as u8;
            px[0] = byte;
            px[1] = byte;
            px[2] = byte;
            px[3] = 255;
        }
        // Fresh texture per lit op: a shared upload target would show
        // the last op's grid on every panel in the same submit.
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bitras-lit-fluence"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TEX_FMT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        tex.create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// 1x1 fluence texture encoding 1.0 (64/255 * 4). Created per op
    /// so the replay only needs `&self` while vector draw closures
    /// hold their borrow of the pipe.
    pub(super) fn lit_default_fluence_view(&self) -> wgpu::TextureView {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bitras-lit-fluence-default"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TEX_FMT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[64u8, 64, 64, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        tex.create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// Shared backdrop blur for glass and lit glass: copies `cur_tex`
    /// into scratch A, runs the Kawase chain, and maintains the F-110
    /// backdrop cache keyed by `backdrop_key`. Returns the scratch-A
    /// view holding the blurred backdrop.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn blurred_backdrop(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        cur_tex: &wgpu::Texture,
        rect: Rect,
        blur_radius: f32,
        backdrop_key: u64,
        w: u32,
        h: u32,
    ) -> wgpu::TextureView {
        // F-110: backdrop blur cache (command-prefix key).
        let cache_key = {
            let mut h = backdrop_key;
            for v in [rect.x, rect.y, rect.width, rect.height, blur_radius] {
                h ^= u64::from(v.to_bits());
                h = h.wrapping_mul(0x100000001b3);
            }
            h ^= (u64::from(w) << 32) | h;
            h
        };
        // F-119: multi-entry LRU lookup (was single-entry).
        let hit_tex = if cache_key != 0 {
            let mut cache = self.glass_cache.borrow_mut();
            match cache.iter().position(|(k, _, _)| *k == cache_key) {
                Some(pos) => {
                    let entry = cache.remove(pos);
                    let tex = entry.1.clone();
                    cache.push(entry);
                    Some(tex)
                }
                None => None,
            }
        } else {
            None
        };
        if let Some(tex) = hit_tex {
            self.glass_cache_hits.set(self.glass_cache_hits.get() + 1);
            copy_full(encoder, &tex, &self.scratch_a_sized(w, h).0, w, h);
        } else {
            copy_full(encoder, cur_tex, &self.scratch_a_sized(w, h).0, w, h);
            let offsets = kawase_offsets(blur_radius.max(0.0));
            // Ping-pong starting A->B; `src_is_a` tracks where the result is.
            let mut src_is_a = true;
            for &off in &offsets {
                // Borrow both views up front; the pass uses one as src.
                let (va, vb) = (self.scratch_a_sized(w, h).1, self.scratch_b_sized(w, h).1);
                if src_is_a {
                    self.kawase_pass(encoder, &va, &vb, off, w, h);
                } else {
                    self.kawase_pass(encoder, &vb, &va, off, w, h);
                }
                src_is_a = !src_is_a;
            }
            // Odd pass count leaves the result in B -- blit it back with a
            // zero offset (identity), mirroring the GL backend rule.
            if !src_is_a {
                let (va, vb) = (self.scratch_a_sized(w, h).1, self.scratch_b_sized(w, h).1);
                self.kawase_pass(encoder, &vb, &va, 0.0, w, h);
            }
            if cache_key != 0 {
                // F-119: fetch-or-create the cache entry (LRU,
                // byte-budgeted); oversize surfaces skip caching.
                let entry_tex = {
                    let mut cache = self.glass_cache.borrow_mut();
                    let cost = w as u64 * h as u64 * 4;
                    match cache.iter().position(|(k, _, _)| *k == cache_key) {
                        Some(pos) => {
                            let entry = cache.remove(pos);
                            let tex = entry.1.clone();
                            cache.push(entry);
                            Some(tex)
                        }
                        None if cost <= 128 << 20 => {
                            while !cache.is_empty()
                                && (cache.len() >= 4
                                    || cache.len() as u64 * cost + cost > (128 << 20))
                            {
                                cache.remove(0);
                            }
                            let (tex, view) = super::super::res::make_target(
                                &self.device,
                                "bitras-glass-cache",
                                w,
                                h,
                            );
                            cache.push((cache_key, tex.clone(), view));
                            Some(tex)
                        }
                        None => None,
                    }
                };
                if let Some(tex) = entry_tex {
                    copy_full(encoder, &self.scratch_a_sized(w, h).0, &tex, w, h);
                }
            }
        }
        self.scratch_a_sized(w, h).1
    }
}
