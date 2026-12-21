//! Image-cache and glyph-atlas uploads for `GpuPipe`
//! (split from `frame.rs`, WP-19 pure move).

use super::helpers::*;
use super::*;

impl GpuPipe {
    /// Drop cached textures whose store entry is gone (the store evicted it
    /// or the integration unregistered it). Runs between frames, when no
    /// submitted work references the textures.
    pub(super) fn prune_image_cache(&mut self) {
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
            }
        }
    }

    /// F-086 (#62): materialize the shared atlas texture on first
    /// use and write this frame's pack uploads into it.
    pub(super) fn upload_atlas_packs(&mut self, uploads: &mut Vec<AtlasUploadPack>) {
        if uploads.is_empty() {
            return;
        }
        const ATLAS: u32 = 2048;
        if self.image_atlas.is_none() {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bitras-image-atlas"),
                size: wgpu::Extent3d {
                    width: ATLAS,
                    height: ATLAS,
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
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let make_bg = |sampler: &wgpu::Sampler| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("bitras-image-atlas-bg"),
                    layout: &self.image_bg_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.proj_ub.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                })
            };
            // Clone samplers' handles via references before assigning.
            let bg = make_bg(&self.sampler);
            let bg_nearest = make_bg(&self.sampler_nearest);
            self.image_atlas_bg = Some(bg);
            self.image_atlas_bg_nearest = Some(bg_nearest);
            self.image_atlas = Some(texture);
        }
        let Some(texture) = self.image_atlas.as_ref() else {
            return;
        };
        for up in uploads.drain(..) {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: up.ax,
                        y: up.ay,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &up.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(up.width * 4),
                    rows_per_image: Some(up.height),
                },
                wgpu::Extent3d {
                    width: up.width,
                    height: up.height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    /// Create the GPU mirror for one store entry. Returns false when the
    /// texture budget or the adapter limit rejects it (the image is skipped,
    /// matching a store miss).
    pub(super) fn cache_image(&mut self, id: u64, w: u32, h: u32, pixels: &[u8]) -> bool {
        if self.image_cache.contains_key(&id) {
            return true;
        }
        let bytes = pixels.len();
        let expected = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        if w == 0 || h == 0 || bytes != expected {
            return false;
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
                "[bitras/webgpu] image texture budget full ({} bytes resident), skipping handle {id}",
                self.image_bytes
            );
            return false;
        }
        let max_dim = self.device.limits().max_texture_dimension_2d;
        if w > max_dim || h > max_dim {
            bitras_core::bitras_warn!(
                "[bitras/webgpu] image {w}x{h} exceeds max texture dimension {max_dim}, skipping handle {id}"
            );
            return false;
        }

        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bitras-image"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: mip_levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TEX_FMT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitras-image-bg"),
            layout: &self.image_bg_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.proj_ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        // F-010: NEAREST twin bind group (same texture/view, other sampler).
        let bind_group_nearest = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitras-image-bg-nearest"),
            layout: &self.image_bg_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.proj_ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_nearest),
                },
            ],
        });
        // F-072: trilinear twin bind group (same texture/view).
        let bind_group_mipmap = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitras-image-bg-mipmap"),
            layout: &self.image_bg_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.proj_ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_mipmap),
                },
            ],
        });
        // Premultiplied RGBA rows are tightly packed; `write_texture` does
        // not require row-pitch alignment (it stages internally).
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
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
        // F-072: CPU box pyramid for levels 1.. (upload-time only;
        // successive halving through the shared core helper).
        if mip_levels > 1 {
            let mut cur: Vec<u8> = pixels.to_vec();
            let (mut cw, mut ch) = (w, h);
            for level in 1..mip_levels {
                let (nw, nh) = ((cw / 2).max(1), (ch / 2).max(1));
                let small = bitras_core::image_store::downscale_rgba8_box(&cur, cw, ch, nw, nh);
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: level,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &small,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(nw * 4),
                        rows_per_image: Some(nh),
                    },
                    wgpu::Extent3d {
                        width: nw,
                        height: nh,
                        depth_or_array_layers: 1,
                    },
                );
                cur = small;
                cw = nw;
                ch = nh;
            }
        }
        // `bind_group` retains `texture`/`view`; dropping the locals here is
        // safe because wgpu reference-counts the underlying resources.
        drop(texture);
        drop(view);
        self.image_cache.insert(
            id,
            CachedImage {
                bind_group,
                bind_group_nearest,
                bind_group_mipmap,
                bytes: chain_bytes,
            },
        );
        self.image_bytes += chain_bytes;
        true
    }

    /// Copy the atlas dirty rects into the fixed glyph texture. Rows are
    /// packed tightly (the source pitch is the atlas width), so the upload
    /// never reads neighbouring glyph rows.
    pub(super) fn upload_atlas(&self, atlas: &AtlasUpload<'_>, texture: &wgpu::Texture) {
        let (aw, ah) = (atlas.w.max(1), atlas.h.max(1));
        let pitch = (aw * 4) as usize;
        for &(ax, ay, gw, gh) in &atlas.rects {
            if gw == 0 || gh == 0 || ax >= aw || ay >= ah {
                continue;
            }
            let gw = gw.min(aw - ax);
            let gh = gh.min(ah - ay);
            let mut dense = vec![0u8; (gw * gh * 4) as usize];
            for row in 0..gh {
                let src = ((ay + row) as usize * pitch) + (ax as usize * 4);
                let dst = row as usize * (gw * 4) as usize;
                let Some(bytes) = atlas.data.get(src..src + (gw * 4) as usize) else {
                    break;
                };
                dense[dst..dst + (gw * 4) as usize].copy_from_slice(bytes);
            }
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: ax, y: ay, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &dense,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(gw * 4),
                    rows_per_image: Some(gh),
                },
                wgpu::Extent3d {
                    width: gw,
                    height: gh,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}
