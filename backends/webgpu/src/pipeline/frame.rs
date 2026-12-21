//! Frame execution for the WebGPU pipe: clear, vector draw, glass ops, readback.
//!
//! Child of [`super`]: runs one frame on an already-built [`GpuPipe`]. Pass
//! counts and offsets come from [`bitras_core::blur`]; an odd pass count
//! ends with an offset-0 blit so the result always lands in texture A (same
//! parity rule as the GL backend). Never panics -- a mapping failure keeps the
//! previous frame's pixels.

use bitras_core::color::Color;
use bitras_core::geometry::Rect;

use super::res::{bind_down_tex, bind_lit_tex, bind_phys_tex, bind_tex, buf, STENCIL_FMT, TEX_FMT};
use super::{AtlasUpload, CachedImage, GpuPipe, LayerTarget, MAX_IMAGE_TEXTURE_BYTES};

mod composite;
mod helpers;
mod upload;

use helpers::*;

pub(crate) use helpers::{
    AtlasUploadPack, ClipOp, CustomShaderOp, GlassOp, ImageOp, LayerOp, LitGlassOp, MaskOp,
    SurfaceOp, TextOp,
};

/// All inputs for one `GpuPipe::render_frame` call (WP-19
/// context bundle; replaces the 19-parameter signature).
pub(crate) struct FrameInputs<'a> {
    pub verts: &'a [f32],
    pub clip_verts: &'a [f32],
    pub text_verts: &'a [f32],
    pub image_verts: &'a [f32],
    pub atlas: &'a AtlasUpload<'a>,
    pub color_atlas: &'a AtlasUpload<'a>,
    pub ops: &'a [GlassOp],
    pub lit_ops: &'a [LitGlassOp],
    pub custom_ops: &'a [CustomShaderOp],
    pub surface_ops: &'a [SurfaceOp],
    pub clip_ops: &'a [ClipOp],
    pub image_ops: &'a [ImageOp],
    pub text_ops: &'a [TextOp],
    pub layer_ops: &'a [LayerOp],
    pub mask_ops: &'a [MaskOp],
    pub damage: Option<(u32, u32, u32, u32)>,
    pub atlas_uploads: &'a mut Vec<AtlasUploadPack>,
    pub clear_damage: bool,
    pub skip_clear: bool,
}

impl GpuPipe {
    /// One Kawase pass: sample `src_view` with `offset`, render into `dst_view`.
    fn kawase_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src_view: &wgpu::TextureView,
        dst_view: &wgpu::TextureView,
        offset: f32,
        texel_w: u32,
        texel_h: u32,
    ) {
        let u = KawaseUniforms {
            texel: [1.0 / texel_w.max(1) as f32, 1.0 / texel_h.max(1) as f32],
            offset,
            _pad: 0.0,
        };
        // WG-2: per-pass uniform buffer. A shared buffer's queue.write
        // applies before the submission, so every Kawase pass recorded in
        // the same submit would read the last pass's offset/texel.
        let ub = buf(
            &self.device,
            "bitras-kawase-ub",
            std::mem::size_of::<KawaseUniforms>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        self.queue.write_buffer(&ub, 0, bytemuck::bytes_of(&u));
        let bg = bind_tex(
            &self.device,
            &self.tex_bg_layout,
            "bitras-kawase-bg",
            &ub,
            src_view,
            &self.sampler,
        );
        let mut pass = begin_pass(encoder, dst_view, wgpu::LoadOp::Load, None);
        pass.set_pipeline(&self.kawase_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }

    /// W1: replay a batch of simple draws inside one render pass with the
    /// supplied load ops (clear only on the frame's first target pass).
    #[allow(clippy::too_many_arguments)]
    fn run_simple_batch(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        stencil: &wgpu::TextureView,
        color_load: wgpu::LoadOp<wgpu::Color>,
        stencil_load: wgpu::LoadOp<u32>,
        damage: Option<(u32, u32, u32, u32)>,
        vert_buf: Option<&wgpu::Buffer>,
        batch: &[SimpleDraw],
    ) {
        let mut pass = begin_stencil_pass(encoder, view, stencil, color_load, stencil_load, damage);
        for action in batch {
            match *action {
                SimpleDraw::Range {
                    first,
                    count,
                    stencil_ref,
                } => {
                    if count == 0 {
                        continue;
                    }
                    if let Some(vb) = vert_buf {
                        pass.set_pipeline(&self.color_pipe);
                        pass.set_bind_group(0, &self.proj_bg, &[]);
                        pass.set_vertex_buffer(0, vb.slice(..));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(first..first + count, 0..1);
                    }
                }
                SimpleDraw::Clip {
                    first,
                    count,
                    push,
                    stencil_ref,
                } => {
                    if count == 0 {
                        continue;
                    }
                    if let Some(vb) = vert_buf {
                        pass.set_pipeline(if push {
                            &self.clip_push_pipe
                        } else {
                            &self.clip_pop_pipe
                        });
                        pass.set_bind_group(0, &self.proj_bg, &[]);
                        pass.set_vertex_buffer(0, vb.slice(..));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(first..first + count, 0..1);
                    }
                }
                SimpleDraw::Image {
                    first,
                    bind,
                    stencil_ref,
                } => {
                    let bg: Option<&wgpu::BindGroup> = match bind {
                        ImageBind::Atlas { nearest } => {
                            if nearest {
                                self.image_atlas_bg_nearest.as_ref()
                            } else {
                                self.image_atlas_bg.as_ref()
                            }
                        }
                        ImageBind::Cached {
                            handle,
                            nearest,
                            mipmapped,
                        } => self.image_cache.get(&handle).map(|img| {
                            if mipmapped {
                                &img.bind_group_mipmap
                            } else if nearest {
                                &img.bind_group_nearest
                            } else {
                                &img.bind_group
                            }
                        }),
                    };
                    if let Some(vb) = vert_buf {
                        let Some(bg) = bg else { continue };
                        pass.set_pipeline(&self.image_pipe);
                        pass.set_bind_group(0, bg, &[]);
                        pass.set_vertex_buffer(0, vb.slice(..));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(first..first + 6, 0..1);
                    }
                }
                SimpleDraw::Text {
                    first,
                    count,
                    sdf,
                    color,
                    stencil_ref,
                } => {
                    if count == 0 {
                        continue;
                    }
                    if let Some(vb) = vert_buf {
                        pass.set_pipeline(if sdf {
                            &self.text_sdf_pipe
                        } else {
                            &self.text_pipe
                        });
                        pass.set_bind_group(
                            0,
                            if color {
                                &self.color_atlas_bg
                            } else {
                                &self.atlas_bg
                            },
                            &[],
                        );
                        pass.set_vertex_buffer(0, vb.slice(..));
                        pass.set_stencil_reference(stencil_ref);
                        pass.draw(first..first + count, 0..1);
                    }
                }
            }
        }
    }

    fn target_views(
        &self,
        kind: TargetKind,
    ) -> (wgpu::TextureView, wgpu::TextureView, wgpu::Texture) {
        match kind {
            TargetKind::Main => (self.view_t.clone(), self.view_s.clone(), self.tex_t.clone()),
            TargetKind::Layer(slot) => self.layer_target_views(slot),
            TargetKind::Mask => self.mask_views_unchecked(),
            TargetKind::Surface(slot) => self.surface_views_unchecked(slot),
        }
    }

    /// F-124: named-surface targets (lazy pool, like layers).
    /// F-272: named-surface targets validated to an exact extent
    /// (pool slot replaced on mismatch -- surfaces are transient
    /// within a layer subtree, so same-scope reuse stays aligned).
    fn surface_target_views(
        &self,
        slot: usize,
        dims: (u32, u32, f32, f32),
    ) -> (wgpu::TextureView, wgpu::TextureView, wgpu::Texture) {
        let mut pool = self.surface_targets.borrow_mut();
        while pool.len() <= slot {
            pool.push(LayerTarget::new(
                &self.device,
                dims.0.max(1),
                dims.1.max(1),
                dims.2,
                dims.3,
            ));
        }
        if pool[slot].w != dims.0.max(1)
            || pool[slot].h != dims.1.max(1)
            || pool[slot].ox != dims.2
            || pool[slot].oy != dims.3
        {
            pool[slot] =
                LayerTarget::new(&self.device, dims.0.max(1), dims.1.max(1), dims.2, dims.3);
        }
        let t = &pool[slot];
        (t.view.clone(), t.stencil_view.clone(), t.color_tex.clone())
    }

    fn surface_entry_dims(&self, slot: usize) -> Option<(u32, u32, f32, f32)> {
        self.surface_targets
            .borrow()
            .get(slot)
            .map(|t| (t.w, t.h, t.ox, t.oy))
    }

    fn surface_views_unchecked(
        &self,
        slot: usize,
    ) -> (wgpu::TextureView, wgpu::TextureView, wgpu::Texture) {
        let mut pool = self.surface_targets.borrow_mut();
        while pool.len() <= slot {
            pool.push(LayerTarget::new(
                &self.device,
                self.width.max(1),
                self.height.max(1),
                0.0,
                0.0,
            ));
        }
        let t = &pool[slot];
        (t.view.clone(), t.stencil_view.clone(), t.color_tex.clone())
    }

    fn layer_target_views(
        &self,
        slot: usize,
    ) -> (wgpu::TextureView, wgpu::TextureView, wgpu::Texture) {
        let mut pool = self.layer_targets.borrow_mut();
        while pool.len() <= slot {
            pool.push(LayerTarget::new(
                &self.device,
                self.width.max(1),
                self.height.max(1),
                0.0,
                0.0,
            ));
        }
        let t = &pool[slot];
        (t.view.clone(), t.stencil_view.clone(), t.color_tex.clone())
    }

    /// D-31: finish+submit the in-progress encoder and start a fresh
    /// one, so swapping the shared projection buffer between submits
    /// is exact for every pass recorded on either side (queue order
    /// sequences submits; image/text bind groups reference the same
    /// buffer object, so they inherit the swap too).
    fn submit_split(&self, encoder: &mut wgpu::CommandEncoder) {
        let done = std::mem::replace(
            encoder,
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("bitras-frame"),
                }),
        );
        self.queue.submit(Some(done.finish()));
    }

    /// D-31 (F-267): submit-split + rewrite the shared projection
    /// when the recorded target's extent changes (nested sized
    /// layers); no-op when unchanged.
    fn ensure_proj(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        cur: &mut (u32, u32, f32, f32),
        target: (u32, u32, f32, f32),
    ) {
        if *cur == target {
            return;
        }
        self.submit_split(encoder);
        let (tw, th, ox, oy) = target;
        let proj = ortho_proj_offset(tw as f32, th as f32, ox, oy);
        self.queue
            .write_buffer(&self.proj_ub, 0, bytemuck::bytes_of(&proj));
        *cur = target;
    }

    /// D-31: slot views for a content-sized target of exactly
    /// `w`x`h`; a pooled slot target of another size is replaced
    /// (depth slots are LIFO, so this only churns when sibling
    /// branches alternate sizes at the same depth).
    fn layer_target_views_sized(
        &self,
        slot: usize,
        dims: (u32, u32, f32, f32),
    ) -> (wgpu::TextureView, wgpu::TextureView, wgpu::Texture) {
        let mut pool = self.layer_targets.borrow_mut();
        while pool.len() <= slot {
            pool.push(LayerTarget::new(
                &self.device,
                dims.0.max(1),
                dims.1.max(1),
                dims.2,
                dims.3,
            ));
        }
        if pool[slot].w != dims.0.max(1)
            || pool[slot].h != dims.1.max(1)
            || pool[slot].ox != dims.2
            || pool[slot].oy != dims.3
        {
            pool[slot] =
                LayerTarget::new(&self.device, dims.0.max(1), dims.1.max(1), dims.2, dims.3);
        }
        let t = &pool[slot];
        (t.view.clone(), t.stencil_view.clone(), t.color_tex.clone())
    }

    fn mask_target_views(
        &self,
        dims: (u32, u32, f32, f32),
    ) -> (wgpu::TextureView, wgpu::TextureView, wgpu::Texture) {
        let mut slot = self.mask_target.borrow_mut();
        let stale = match slot.as_ref() {
            None => false,
            Some(t) => {
                t.w != dims.0.max(1) || t.h != dims.1.max(1) || t.ox != dims.2 || t.oy != dims.3
            }
        };
        let t = slot.get_or_insert_with(|| {
            LayerTarget::new(&self.device, dims.0.max(1), dims.1.max(1), dims.2, dims.3)
        });
        if stale {
            *t = LayerTarget::new(&self.device, dims.0.max(1), dims.1.max(1), dims.2, dims.3);
        }
        (t.view.clone(), t.stencil_view.clone(), t.color_tex.clone())
    }

    fn mask_views_unchecked(&self) -> (wgpu::TextureView, wgpu::TextureView, wgpu::Texture) {
        let mut slot = self.mask_target.borrow_mut();
        let t = slot.get_or_insert_with(|| {
            LayerTarget::new(
                &self.device,
                self.width.max(1),
                self.height.max(1),
                0.0,
                0.0,
            )
        });
        (t.view.clone(), t.stencil_view.clone(), t.color_tex.clone())
    }

    /// Clear a layer/mask target by beginning+ending an empty pass with
    /// Clear load ops (F-039 entry).
    /// F-124: clear a named surface before rendering into it.
    fn clear_surface_target(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        slot: usize,
        dims: (u32, u32, f32, f32),
        damage: Option<(u32, u32, u32, u32)>,
    ) {
        let (view, stencil_view, _) = self.surface_target_views(slot, dims);
        let scissor = damage.map(|(x, y, dw, dh)| {
            let x0 = (x as f32 - dims.2).max(0.0);
            let y0 = (y as f32 - dims.3).max(0.0);
            let x1 = (x as f32 - dims.2 + dw as f32).min(dims.0 as f32);
            let y1 = (y as f32 - dims.3 + dh as f32).min(dims.1 as f32);
            (
                x0 as u32,
                y0 as u32,
                (x1 - x0).max(0.0) as u32,
                (y1 - y0).max(0.0) as u32,
            )
        });
        let _pass = begin_stencil_pass(
            encoder,
            &view,
            &stencil_view,
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            wgpu::LoadOp::Clear(0),
            scissor,
        );
    }

    /// F-124: source-over blit of a named surface onto the
    /// current target (premultiplied, stencil-clipped).
    fn draw_surface_blit(&self, encoder: &mut wgpu::CommandEncoder, blit: SurfaceBlit<'_>) {
        let SurfaceBlit {
            dst_view,
            dst_stencil,
            slot,
            stencil_ref,
            dst_dims,
            damage,
        } = blit;
        let Some((sw, sh, sox, soy)) = self.surface_entry_dims(slot) else {
            return;
        };
        let (_, _, tex) = self.surface_views_unchecked(slot);
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitras-surface-bg"),
            layout: &self.surface_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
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
        pass.set_pipeline(&self.surface_pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.set_stencil_reference(stencil_ref);
        // F-272/L8/L9: blit at the surface's recorded origin rect
        // expressed in dst texels (texel-aligned at any extent pair).
        // The viewport is only set when the guarded draw below runs
        // (zero/negative extents are validation errors).
        let (x0, y0) = ((sox - dst_dims.2).max(0.0), (soy - dst_dims.3).max(0.0));
        let (x1, y1) = (
            (sox - dst_dims.2 + sw as f32).min(dst_dims.0 as f32),
            (soy - dst_dims.3 + sh as f32).min(dst_dims.1 as f32),
        );
        let (mut sx0, mut sy0, mut sx1, mut sy1) = (x0, y0, x1, y1);
        if let Some((dx, dy, dw, dh)) = damage {
            sx0 = sx0.max(dx as f32 - dst_dims.2);
            sy0 = sy0.max(dy as f32 - dst_dims.3);
            sx1 = sx1.min(dx as f32 - dst_dims.2 + dw as f32);
            sy1 = sy1.min(dy as f32 - dst_dims.3 + dh as f32);
        }
        if sx1 > sx0 && sy1 > sy0 {
            pass.set_viewport(
                sox - dst_dims.2,
                soy - dst_dims.3,
                sw as f32,
                sh as f32,
                0.0,
                1.0,
            );
            pass.set_scissor_rect(
                sx0 as u32,
                sy0 as u32,
                (sx1 - sx0) as u32,
                (sy1 - sy0) as u32,
            );
            pass.draw(0..3, 0..1);
        }
    }

    fn clear_mask_target(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        dims: (u32, u32, f32, f32),
        damage: Option<(u32, u32, u32, u32)>,
    ) {
        let (view, stencil_view, _) = self.mask_target_views(dims);
        let damage = damage.map(|(x, y, dw, dh)| {
            let x0 = (x as f32 - dims.2).max(0.0);
            let y0 = (y as f32 - dims.3).max(0.0);
            let x1 = (x as f32 - dims.2 + dw as f32).min(dims.0 as f32);
            let y1 = (y as f32 - dims.3 + dh as f32).min(dims.1 as f32);
            (
                x0 as u32,
                y0 as u32,
                (x1 - x0).max(0.0) as u32,
                (y1 - y0).max(0.0) as u32,
            )
        });
        let _pass = begin_stencil_pass(
            encoder,
            &view,
            &stencil_view,
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            wgpu::LoadOp::Clear(0),
            damage,
        );
    }

    /// Render one frame: clear, replay vector verts, glass, clip and image
    /// events in painter order, interleave text runs at their recorded
    /// position, then read the target back to CPU pixels. Never panics -- a
    /// mapping failure keeps the previous frame's pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(&mut self, input: FrameInputs<'_>) {
        let FrameInputs {
            verts,
            clip_verts,
            text_verts,
            image_verts,
            atlas,
            color_atlas,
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
            atlas_uploads,
            clear_damage,
            skip_clear,
        } = input;
        let (w, h) = (self.width.max(1), self.height.max(1));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("bitras-frame"),
            });

        // Translucent-background damage: copy a transparent texture
        // over the damage rect before any draw (render-pass clears
        // cannot be scissored after begin in WebGPU). The first
        // target pass then Loads the zeroed rect as usual.
        if clear_damage {
            if let Some((x, y, dw, dh)) = damage {
                let needs_clear = match &self.clear_tex {
                    Some((cw, ch, _)) if *cw == w && *ch == h => false,
                    _ => {
                        self.clear_tex = Some((
                            w,
                            h,
                            self.device.create_texture(&wgpu::TextureDescriptor {
                                label: Some("bitras-clear"),
                                size: wgpu::Extent3d {
                                    width: w,
                                    height: h,
                                    depth_or_array_layers: 1,
                                },
                                mip_level_count: 1,
                                sample_count: 1,
                                dimension: wgpu::TextureDimension::D2,
                                format: TEX_FMT,
                                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                    | wgpu::TextureUsages::COPY_SRC,
                                view_formats: &[],
                                texture_binding_view_dimension: None,
                            }),
                        ));
                        true
                    }
                };
                let clear_tex = &self.clear_tex.as_ref().expect("clear tex just ensured").2;
                if needs_clear {
                    let view = clear_tex.create_view(&wgpu::TextureViewDescriptor::default());
                    let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("bitras-clear-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            resolve_target: None,
                            depth_slice: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                }
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: clear_tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.tex_t,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x, y, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: dw,
                        height: dh,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }

        // Upload vector + clip + image + text geometry (8 floats/vert) and
        // the projection. Clip verts follow the color verts, image verts
        // follow the clip verts, and text verts go last; each consumer
        // indexes past the preceding ranges.
        let vert_count = (verts.len() / 8) as u32;
        let clip_count = (clip_verts.len() / 8) as u32;
        let image_first = vert_count + clip_count;
        let image_count = (image_verts.len() / 8) as u32;
        let text_first = image_first + image_count;
        let text_count = (text_verts.len() / 8) as u32;
        let vert_buf = if vert_count + clip_count + image_count + text_count > 0 {
            let mut combined = Vec::with_capacity(
                verts.len() + clip_verts.len() + image_verts.len() + text_verts.len(),
            );
            combined.extend_from_slice(verts);
            combined.extend_from_slice(clip_verts);
            combined.extend_from_slice(image_verts);
            combined.extend_from_slice(text_verts);
            let vb = buf(
                &self.device,
                "bitras-verts",
                (combined.len() * 4).max(32) as u64,
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            );
            self.queue
                .write_buffer(&vb, 0, bytemuck::cast_slice(&combined));
            Some(vb)
        } else {
            None
        };
        let proj = ortho_proj(w as f32, h as f32);
        self.queue
            .write_buffer(&self.proj_ub, 0, bytemuck::bytes_of(&proj));
        self.upload_atlas(atlas, &self.atlas_tex);
        self.upload_atlas(color_atlas, &self.color_atlas_tex);

        // F-086: shared atlas pack uploads land before recording.
        self.upload_atlas_packs(atlas_uploads);

        // Resolve new image-store entries into GPU textures before recording.
        self.prune_image_cache();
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
                let _ = self.cache_image(op.handle, iw, ih, &pixels);
            }
        }

        // Vector geometry, glass composites and clip-mask events are replayed
        // in one ordered stream; simple draws accumulate in `batch` while the
        // target/helper state is unchanged.

        let events = build_events(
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

        // D-31 (F-252/F-267/F-272): pick content-sized layers by
        // simulating the replay stack over the sorted event stream.
        // A push is sized only when its whole subtree contains no
        // glass/custom op (layers, masks and surfaces may nest --
        // their targets size to the enclosing extent), no mask is
        // pending for it, and no clip is active at push. Sizing
        // runs by splitting the encoder submit whenever the target
        // extent changes and swapping the shared projection buffer
        // between submits (queue order makes the swap exact for
        // every pass, including image/text bind groups referencing
        // that buffer).
        let sized_map = self.compute_sized_map(&events, clip_ops, layer_ops);

        // W1: color/stencil clear happens in the frame's first target pass;
        // the pass is opened lazily on the first batch flush so contiguous
        // simple draws share one pass instead of one pass per segment/event.
        let first_end = events
            .first()
            .map(|&(offset, _, _, _)| (offset as u32).min(vert_count))
            .unwrap_or(vert_count);
        let mut batch: Vec<SimpleDraw> = Vec::new();
        if first_end > 0 {
            batch.push(SimpleDraw::Range {
                first: 0,
                count: first_end,
                stencil_ref: 0,
            });
        }
        let mut frame_first_pending = true;
        let flush_batch = |encoder: &mut wgpu::CommandEncoder,
                           view: &wgpu::TextureView,
                           stencil: &wgpu::TextureView,
                           batch: &mut Vec<SimpleDraw>,
                           frame_first_pending: &mut bool| {
            if batch.is_empty() && !*frame_first_pending {
                return;
            }
            let color_load = if *frame_first_pending {
                if damage.is_some() || skip_clear {
                    wgpu::LoadOp::Load
                } else {
                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                }
            } else {
                wgpu::LoadOp::Load
            };
            let stencil_load = if *frame_first_pending {
                wgpu::LoadOp::Clear(0)
            } else {
                wgpu::LoadOp::Load
            };
            self.run_simple_batch(
                encoder,
                view,
                stencil,
                color_load,
                stencil_load,
                damage,
                vert_buf.as_ref(),
                batch,
            );
            batch.clear();
            *frame_first_pending = false;
        };
        let mut drawn = first_end;
        let mut clip_depth = 0u32;
        // F-039 layer/mask target stack over the replay.
        let mut cur_kind = TargetKind::Main;
        // D-31 (F-267): extent+origin of the target being recorded
        // into, and the projection currently written to proj_ub.
        // Both start at the full surface; mask/surface targets are
        // always full-surface, layer entries carry their dims.
        let surface_dims = (w, h, 0.0f32, 0.0f32);
        let mut cur_dims = surface_dims;
        let mut cur_proj = surface_dims;
        let stack_dims = |stack: &[StackEntry]| -> (u32, u32, f32, f32) {
            match stack.last() {
                Some(StackEntry::Layer { dims, .. }) => *dims,
                _ => surface_dims,
            }
        };
        let mut cur_view = self.view_t.clone();
        let mut cur_stencil = self.view_s.clone();
        let mut cur_tex = self.tex_t.clone();
        let mut target_stack: Vec<StackEntry> = Vec::new();
        let mut pending_mask: u8 = 0;

        for &(offset, _order, kind, idx) in &events {
            let end = (offset as u32).min(vert_count);
            if end > drawn {
                batch.push(SimpleDraw::Range {
                    first: drawn,
                    count: end - drawn,
                    stencil_ref: clip_depth,
                });
                drawn = end;
            }

            if kind == 0 {
                clip_depth =
                    Self::queue_clip_event(&mut batch, clip_ops, idx, vert_count, clip_depth);
                continue;
            }

            if kind == 2 {
                self.queue_image_event(&mut batch, image_ops, idx, image_first, clip_depth);
                continue;
            }

            if kind == 3 {
                Self::queue_text_event(&mut batch, text_ops, idx, text_first, clip_depth);
                continue;
            }

            // Everything below needs an encoder-side helper, target switch,
            // or backdrop read: flush the pending simple draws first so they
            // land on the current target in painter order.
            flush_batch(
                &mut encoder,
                &cur_view,
                &cur_stencil,
                &mut batch,
                &mut frame_first_pending,
            );

            if kind == 4 {
                let depth_layers = target_stack
                    .iter()
                    .filter(|e| matches!(e, StackEntry::Layer { .. }))
                    .count();
                if depth_layers >= 16 {
                    static WARNED: std::sync::Once = std::sync::Once::new();
                    WARNED.call_once(|| {
                        bitras_core::bitras_warn!(
                            "[bitras/webgpu] layer nesting deeper than 16; layer drawn unisolated"
                        );
                    });
                    target_stack.push(StackEntry::Pass);
                } else {
                    let sized = sized_map
                        .get(&idx)
                        .copied()
                        .filter(|_| damage.is_none() && clip_depth == 0);
                    let entry_dims = sized.unwrap_or(cur_dims);
                    self.ensure_proj(&mut encoder, &mut cur_proj, entry_dims);
                    let (v, sv, ct) = self.layer_target_views_sized(depth_layers, entry_dims);
                    {
                        let scissor = damage.map(|(x, y, dw, dh)| {
                            let (ex, ey) = (entry_dims.2, entry_dims.3);
                            let x0 = (x as f32 - ex).max(0.0);
                            let y0 = (y as f32 - ey).max(0.0);
                            let x1 = (x as f32 - ex + dw as f32).min(entry_dims.0 as f32);
                            let y1 = (y as f32 - ey + dh as f32).min(entry_dims.1 as f32);
                            (
                                x0 as u32,
                                y0 as u32,
                                (x1 - x0).max(0.0) as u32,
                                (y1 - y0).max(0.0) as u32,
                            )
                        });
                        let _pass = begin_stencil_pass(
                            &mut encoder,
                            &v,
                            &sv,
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            wgpu::LoadOp::Clear(0),
                            scissor,
                        );
                    }
                    cur_view = v;
                    cur_stencil = sv;
                    cur_tex = ct;
                    cur_dims = entry_dims;
                    target_stack.push(StackEntry::Layer {
                        parent: cur_kind,
                        saved_depth: clip_depth,
                        slot: depth_layers,
                        op: Box::new(layer_ops[idx]),
                        dims: entry_dims,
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
                    dims,
                }) = target_stack.pop()
                {
                    // Pending masks are aligned at any extent now:
                    // the mask target sized itself to the enclosing
                    // extent at push time (F-272).
                    let parent_dims = stack_dims(&target_stack);
                    self.composite_layer(
                        &mut encoder,
                        &op,
                        slot,
                        parent,
                        saved_depth,
                        pending_mask,
                        dims,
                        parent_dims,
                        damage,
                    );
                    pending_mask = 0;
                    cur_dims = parent_dims;
                    self.ensure_proj(&mut encoder, &mut cur_proj, parent_dims);
                    cur_kind = parent;
                    let pv = self.target_views(parent);
                    cur_view = pv.0;
                    cur_stencil = pv.1;
                    cur_tex = pv.2;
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
                    self.clear_mask_target(&mut encoder, cur_dims, damage);
                    let (v, sv, ct) = self.mask_target_views(cur_dims);
                    cur_view = v;
                    cur_stencil = sv;
                    cur_tex = ct;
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
                    cur_kind = parent;
                    let pv = self.target_views(parent);
                    cur_view = pv.0;
                    cur_stencil = pv.1;
                    cur_tex = pv.2;
                    clip_depth = saved_depth;
                    cur_dims = stack_dims(&target_stack);
                    self.ensure_proj(&mut encoder, &mut cur_proj, cur_dims);
                    pending_mask = if alpha { 2 } else { 1 };
                }
                continue;
            }

            if kind == 9 {
                let slot = surface_ops[idx].slot as usize;
                self.clear_surface_target(&mut encoder, slot, cur_dims, damage);
                let (v, sv, ct) = self.surface_target_views(slot, cur_dims);
                cur_view = v;
                cur_stencil = sv;
                cur_tex = ct;
                target_stack.push(StackEntry::Surface {
                    parent: cur_kind,
                    saved_depth: clip_depth,
                    slot,
                });
                cur_kind = TargetKind::Surface(slot);
                clip_depth = 0;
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
                    let pv = self.target_views(parent);
                    cur_view = pv.0;
                    cur_stencil = pv.1;
                    cur_tex = pv.2;
                    clip_depth = saved_depth;
                    cur_dims = stack_dims(&target_stack);
                    self.ensure_proj(&mut encoder, &mut cur_proj, cur_dims);
                }
                continue;
            }

            if kind == 11 {
                let slot = surface_ops[idx].slot as usize;
                self.draw_surface_blit(
                    &mut encoder,
                    SurfaceBlit {
                        dst_view: &cur_view,
                        dst_stencil: &cur_stencil,
                        slot,
                        stencil_ref: clip_depth,
                        dst_dims: cur_dims,
                        damage,
                    },
                );
                continue;
            }

            if kind == 8 {
                let op = &custom_ops[idx];
                self.draw_custom_shader(
                    &mut encoder,
                    &cur_view,
                    &cur_stencil,
                    op,
                    clip_depth,
                    damage,
                );
                continue;
            }

            if kind == 12 {
                let op = &lit_ops[idx];
                if op.optics.sanitized().physical {
                    // Sharp full-frame backdrop copy (no Kawase): the
                    // slab traces against it and reads frost from the
                    // pyramid built over the same copy.
                    let (bd_tex, bd_view) = self.scratch_a_sized(w, h);
                    copy_full(&mut encoder, &cur_tex, &bd_tex, w, h);
                    let pyramid =
                        self.build_physical_pyramid(&mut encoder, &bd_tex.clone(), &bd_view, w, h);
                    let fluence = self.lit_fluence_view(op.fluence_grid.as_ref());
                    self.composite_physical_rect(
                        &mut encoder,
                        &bd_view,
                        &pyramid,
                        &fluence,
                        &cur_view,
                        &cur_stencil,
                        op,
                        clip_depth,
                        damage,
                        cur_dims,
                    );
                    continue;
                }
                let blurred = self.blurred_backdrop(
                    &mut encoder,
                    &cur_tex,
                    op.rect,
                    op.blur_radius,
                    op.backdrop_key,
                    w,
                    h,
                );
                let fluence = self.lit_fluence_view(op.fluence_grid.as_ref());
                self.composite_lit_rect(
                    &mut encoder,
                    &blurred,
                    &fluence,
                    &cur_view,
                    &cur_stencil,
                    op,
                    clip_depth,
                    damage,
                );
                continue;
            }

            let op = &ops[idx];
            let blurred = self.blurred_backdrop(
                &mut encoder,
                &cur_tex,
                op.rect,
                op.blur_radius,
                op.backdrop_key,
                w,
                h,
            );
            self.composite_rect(
                &mut encoder,
                &blurred,
                &cur_view,
                &cur_stencil,
                op,
                clip_depth,
                damage,
            );
        }

        // Geometry recorded after the last event stays on top.
        if vert_count > drawn {
            batch.push(SimpleDraw::Range {
                first: drawn,
                count: vert_count - drawn,
                stencil_ref: clip_depth,
            });
        }
        flush_batch(
            &mut encoder,
            &cur_view,
            &cur_stencil,
            &mut batch,
            &mut frame_first_pending,
        );

        self.finish_present_or_readback(encoder, w, h);
    }
    /// Queue one clip event into `batch` (split from the replay
    /// loop, WP-19 pure move); returns the new clip depth.
    fn queue_clip_event(
        batch: &mut Vec<SimpleDraw>,
        clip_ops: &[ClipOp],
        idx: usize,
        vert_count: u32,
        mut clip_depth: u32,
    ) -> u32 {
        let c = clip_ops[idx];
        let first = vert_count + c.first;
        if c.push {
            batch.push(SimpleDraw::Clip {
                first,
                count: c.count,
                push: true,
                stencil_ref: clip_depth,
            });
            clip_depth += 1;
        } else if clip_depth > 0 {
            batch.push(SimpleDraw::Clip {
                first,
                count: c.count,
                push: false,
                stencil_ref: clip_depth,
            });
            clip_depth -= 1;
        }
        clip_depth
    }

    /// Queue one image event into `batch` (split from the replay
    /// loop, WP-19 pure move); false = skip this event.
    fn queue_image_event(
        &self,
        batch: &mut Vec<SimpleDraw>,
        image_ops: &[ImageOp],
        idx: usize,
        image_first: u32,
        clip_depth: u32,
    ) -> bool {
        let op = image_ops[idx];
        // F-086: atlas ops bind the shared atlas group.
        let bind = if op.atlas {
            if op.nearest && self.image_atlas_bg_nearest.is_none() {
                return false;
            }
            if !op.nearest && self.image_atlas_bg.is_none() {
                return false;
            }
            ImageBind::Atlas {
                nearest: op.nearest,
            }
        } else {
            if !self.image_cache.contains_key(&op.handle) {
                return false;
            }
            ImageBind::Cached {
                handle: op.handle,
                nearest: op.nearest,
                mipmapped: op.mipmapped,
            }
        };
        batch.push(SimpleDraw::Image {
            first: image_first + op.first,
            bind,
            stencil_ref: clip_depth,
        });
        true
    }

    /// Queue one text event into `batch` (split from the replay
    /// loop, WP-19 pure move); false = skip this event.
    fn queue_text_event(
        batch: &mut Vec<SimpleDraw>,
        text_ops: &[TextOp],
        idx: usize,
        text_first: u32,
        clip_depth: u32,
    ) -> bool {
        let op = text_ops[idx];
        if op.count == 0 {
            return false;
        }
        batch.push(SimpleDraw::Text {
            first: text_first + op.first,
            count: op.count,
            sdf: op.sdf,
            color: op.color,
            stencil_ref: clip_depth,
        });
        true
    }

    /// D-31 sized-layer selection scan (split from
    /// `render_frame`, WP-19 pure move).
    fn compute_sized_map(
        &mut self,
        events: &[(usize, u32, u8, usize)],
        clip_ops: &[ClipOp],
        layer_ops: &[LayerOp],
    ) -> std::collections::HashMap<usize, (u32, u32, f32, f32)> {
        let sized_map: std::collections::HashMap<usize, (u32, u32, f32, f32)> = {
            #[derive(Clone, Copy)]
            enum ScanFrame {
                Layer {
                    idx: usize,
                    tainted: bool,
                    pending_at_push: bool,
                    clip_at_push: u32,
                },
                Mask,
                Surface,
                Pass,
            }
            fn taint_all(frames: &mut [ScanFrame]) {
                for f in frames.iter_mut() {
                    if let ScanFrame::Layer { tainted, .. } = f {
                        *tainted = true;
                    }
                }
            }
            let mut frames: Vec<ScanFrame> = Vec::new();
            let mut pending = false;
            let mut clip_scan = 0u32;
            let mut map: std::collections::HashMap<usize, (u32, u32, f32, f32)> =
                std::collections::HashMap::new();
            for &(_off, _ord, kind, idx) in events {
                match kind {
                    0 => {
                        if clip_ops[idx].push {
                            clip_scan += 1;
                        } else {
                            clip_scan = clip_scan.saturating_sub(1);
                        }
                    }
                    1 | 8 | 12 => taint_all(&mut frames),
                    4 => {
                        let depth_layers = frames
                            .iter()
                            .filter(|f| matches!(f, ScanFrame::Layer { .. }))
                            .count();
                        if depth_layers >= 16 {
                            frames.push(ScanFrame::Pass);
                        } else {
                            frames.push(ScanFrame::Layer {
                                idx,
                                tainted: false,
                                pending_at_push: pending,
                                clip_at_push: clip_scan,
                            });
                        }
                    }
                    5 => {
                        if let Some(ScanFrame::Layer {
                            idx: push_idx,
                            tainted,
                            pending_at_push,
                            clip_at_push,
                        }) = frames.last().copied()
                        {
                            frames.pop();
                            let op = &layer_ops[push_idx];
                            // F-272: every rect-carrying layer is
                            // a sized candidate (filters, blends,
                            // mask styles and surface displacement
                            // maps all size to the enclosing extent).
                            if !tainted && !pending_at_push && clip_at_push == 0 {
                                if let Some(r) = op.rect {
                                    // C-2: only size a layer whose rect is
                                    // finite/positive and fits the device's
                                    // texture limit; anything else falls
                                    // back to the enclosing extent.
                                    let max_dim =
                                        self.device.limits().max_texture_dimension_2d.max(1);
                                    let cw = r.width.ceil();
                                    let ch = r.height.ceil();
                                    if r.x.is_finite()
                                        && r.y.is_finite()
                                        && r.width.is_finite()
                                        && r.height.is_finite()
                                        && r.width > 0.0
                                        && r.height > 0.0
                                        && cw <= max_dim as f32
                                        && ch <= max_dim as f32
                                    {
                                        map.insert(
                                            push_idx,
                                            (
                                                cw.max(1.0) as u32,
                                                ch.max(1.0) as u32,
                                                r.x.round(),
                                                r.y.round(),
                                            ),
                                        );
                                    }
                                }
                            }
                            pending = false;
                        }
                    }
                    6 => {
                        if frames.iter().any(|f| matches!(f, ScanFrame::Mask)) {
                            frames.push(ScanFrame::Pass);
                        } else {
                            frames.push(ScanFrame::Mask);
                        }
                    }
                    7 => {
                        if matches!(frames.last(), Some(ScanFrame::Mask)) {
                            frames.pop();
                            pending = true;
                        }
                    }
                    9 => {
                        frames.push(ScanFrame::Surface);
                    }
                    10 => {
                        if matches!(frames.last(), Some(ScanFrame::Surface)) {
                            frames.pop();
                        }
                    }
                    _ => {}
                }
            }
            map
        };
        sized_map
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

    #[test]
    fn comp_uniforms_is_80_bytes() {
        assert_eq!(std::mem::size_of::<super::CompUniforms>(), 80);
    }
}
