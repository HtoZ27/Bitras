//! GPU context for the WebGPU backend: device, pipelines, textures.
//!
//! [`GpuPipe::build`] acquires a fallback-capable adapter and constructs the
//! Kawase + SDF-composite + color + clip + image + text pipelines;
//! [`GpuPipe::resize`] rebuilds the surface-sized resources. Frame execution
//! lives in [`frame`], shared resource constructors in [`res`]. Pass counts
//! come from [`bitras_core::blur`].
//!
//! RAM: target + two `w*h*4` textures + one padded readback buffer, all
//! bounded by the surface size and recreated (not leaked) on resize.

use std::collections::HashMap;

use super::{
    WebGpuError, BLIT_WGSL, COMPOSITE_WGSL, FULLSCREEN_WGSL, IMAGE_WGSL, KAWASE_WGSL,
    LIT_COMPOSITE_WGSL, PHYS_DOWN_WGSL, PHYS_WGSL, SEP_WGSL, STYLE_WGSL, SURFACE_BLIT_WGSL,
    TEXT_SDF_WGSL, TEXT_WGSL,
};
use res::{
    blit_layout, buf, down_tex_layout, lit_tex_sample_layout, make_stencil, make_target,
    phys_tex_sample_layout, tex_sample_layout, STENCIL_FMT, TEX_FMT,
};

pub(crate) mod frame;
mod layer_target;
mod present;
mod res;

pub(crate) use frame::{
    ClipOp, CustomShaderOp, FrameInputs, GlassOp, ImageOp, LayerOp, LitGlassOp, MaskOp, SurfaceOp,
    TextOp,
};

/// Conservative CPU-side cap for frame extents before a device exists.
/// Mirrors the default WebGPU texture dimension limit; real device limits
/// are enforced again in [`surface_metrics`] whenever a pipe exists.
pub(crate) const MAX_CPU_SURFACE_DIM: u32 = 16384;
/// Conservative cap on the CPU fallback frame buffer (bytes).
pub(crate) const MAX_CPU_SURFACE_BYTES: u64 = 256 << 20;

/// Checked RGBA8 frame byte length for the CPU mirror before a device exists.
/// Returns `None` on overflow, oversized dimensions or an oversized buffer.
pub(crate) fn frame_pixel_bytes(width: u32, height: u32) -> Option<usize> {
    if width > MAX_CPU_SURFACE_DIM || height > MAX_CPU_SURFACE_DIM {
        return None;
    }
    let bytes = (width.max(1) as u64)
        .checked_mul(height.max(1) as u64)?
        .checked_mul(4)?;
    if bytes > MAX_CPU_SURFACE_BYTES {
        return None;
    }
    usize::try_from(bytes).ok()
}

/// WG-1: validate a surface extent against the device limits and compute
/// the padded readback pitch / byte sizes with checked arithmetic. Returns
/// `(w, h, row_pitch, readback_bytes, frame_bytes)` where `w`/`h` are the
/// `max(1)` GPU extents.
fn surface_metrics(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> Result<(u32, u32, u32, u64, usize), WebGpuError> {
    let limits = device.limits();
    let max_dim = limits.max_texture_dimension_2d;
    if width > max_dim || height > max_dim {
        return Err(WebGpuError::Other(format!(
            "surface {width}x{height} exceeds max texture dimension {max_dim}"
        )));
    }
    let w = width.max(1);
    let h = height.max(1);
    let row_bytes = (w as u64)
        .checked_mul(4)
        .ok_or_else(|| WebGpuError::Other("surface row overflow".to_string()))?;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64;
    let row_pitch64 = row_bytes
        .div_ceil(align)
        .checked_mul(align)
        .ok_or_else(|| WebGpuError::Other("surface row pitch overflow".to_string()))?;
    let row_pitch = u32::try_from(row_pitch64)
        .map_err(|_| WebGpuError::Other("surface row pitch exceeds u32".to_string()))?;
    let readback_bytes = row_pitch64
        .checked_mul(h as u64)
        .ok_or_else(|| WebGpuError::Other("readback size overflow".to_string()))?
        .max(256);
    if readback_bytes > limits.max_buffer_size {
        return Err(WebGpuError::Other(format!(
            "readback {readback_bytes} exceeds max buffer size {}",
            limits.max_buffer_size
        )));
    }
    let frame_bytes64 = (w as u64)
        .checked_mul(h as u64)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| WebGpuError::Other("frame byte size overflow".to_string()))?;
    if frame_bytes64 > limits.max_buffer_size || frame_bytes64 > MAX_CPU_SURFACE_BYTES {
        return Err(WebGpuError::Other(format!(
            "frame buffer {frame_bytes64} exceeds budget or max buffer size {}",
            limits.max_buffer_size
        )));
    }
    let frame_bytes = usize::try_from(frame_bytes64)
        .map_err(|_| WebGpuError::Other("frame byte size exceeds usize".to_string()))?;
    Ok((w, h, row_pitch, readback_bytes, frame_bytes))
}

/// Bound for the GPU-side image mirror (same pixel budget as the global
/// store). Entries over budget are skipped and stale entries are pruned
/// between frames.
pub(crate) const MAX_IMAGE_TEXTURE_BYTES: usize = 256 * 1024 * 1024;

/// Side of the fixed glyph-atlas texture. The CPU atlas starts and caps at
/// this size, so dirty-rect uploads never need a texture rebuild.
pub(crate) const ATLAS_SIZE: u32 = 2048;

/// One frame's glyph-atlas upload: the mirrored CPU rows plus the rects
/// packed this frame (empty when no new glyph was rasterized).
pub(crate) struct AtlasUpload<'a> {
    pub data: &'a [u8],
    pub w: u32,
    pub h: u32,
    pub rects: Vec<(u32, u32, u32, u32)>,
}

/// One GPU mirror of an image-store entry: texture, view and the bind group
/// that samples it with the shared projection uniform + sampler.
pub(crate) struct CachedImage {
    /// The bind group retains the texture and view (`wgpu` handles are
    /// reference-counted), so this entry owns them through the binding.
    pub bind_group: wgpu::BindGroup,
    /// F-010: NEAREST-sampler twin of `bind_group` (same texture/view).
    pub bind_group_nearest: wgpu::BindGroup,
    /// F-072: trilinear-mipmap twin of `bind_group`.
    pub bind_group_mipmap: wgpu::BindGroup,
    pub bytes: usize,
}

/// The live GPU context. Created once by `init`, rebuilt on `resize`.
/// One offscreen layer/mask target (F-039): color + stencil pair,
/// created lazily by the replay and pooled across frames.
pub(crate) struct LayerTarget {
    pub color_tex: wgpu::Texture,
    pub view: wgpu::TextureView,
    // Kept alive for the stencil view's backing store (never sampled).
    #[allow(dead_code)]
    pub stencil_tex: wgpu::Texture,
    pub stencil_view: wgpu::TextureView,
    /// D-31: target extent (content-sized layer targets differ from
    /// the surface size; pool slots validate against it).
    pub w: u32,
    pub h: u32,
    /// F-272: surface-space origin of texel (0, 0) for surface/mask
    /// targets (texel alignment across differently-sized targets).
    pub ox: f32,
    pub oy: f32,
}

pub(crate) struct GpuPipe {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// F-209: instance/adapter retained so a window surface can be
    /// created after the backend exists (attach is deferred to
    /// compositor `configure_surface`, mirroring Vulkan F-158).
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    width: u32,
    height: u32,
    kawase_pipe: wgpu::RenderPipeline,
    comp_pipe: wgpu::RenderPipeline,
    lit_comp_pipe: wgpu::RenderPipeline,
    lit_tex_bg_layout: wgpu::BindGroupLayout,
    /// Full physical slab pipelines (separate from the stylized lit
    /// path so default pixels stay byte-identical).
    phys_comp_pipe: wgpu::RenderPipeline,
    phys_down_pipe: wgpu::RenderPipeline,
    phys_tex_bg_layout: wgpu::BindGroupLayout,
    down_tex_bg_layout: wgpu::BindGroupLayout,
    sampler_phys: wgpu::Sampler,
    /// Single-entry frost-pyramid cache keyed by backdrop size:
    /// (w, h, texture, full-mip view).
    phys_pyramid: std::cell::RefCell<Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>>,
    // Lit composites allocate a fresh 144-byte uniform buffer and
    // fluence texture per op (queue-ordered writes to one shared
    // buffer would let the last op win for every draw in a frame).
    /// F-039 layer-composite pipelines: 11 Porter-Duff variants +
    /// separable shader pipeline, sharing one bind-group layout.
    blit_pd: [wgpu::RenderPipeline; 11],
    blit_sep: wgpu::RenderPipeline,
    /// Mask-style pass pipeline (F-107; blit layout, style shader).
    blit_style: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    /// F-039 pooled layer targets (slot = nesting depth index).
    /// RefCell: the replay's draw closures hold `&self` across events.
    layer_targets: std::cell::RefCell<Vec<LayerTarget>>,
    /// F-039 dedicated mask target.
    mask_target: std::cell::RefCell<Option<LayerTarget>>,
    color_pipe: wgpu::RenderPipeline,
    /// Sampled-image pipeline for `DrawImage` (same vertex layout as color,
    /// premultiplied-alpha fragment output).
    image_pipe: wgpu::RenderPipeline,
    /// Glyph-atlas pipeline for `DrawTextRun` (same vertex layout as color,
    /// standard alpha-over fragment output).
    text_pipe: wgpu::RenderPipeline,
    /// F-084: SDF glyph pipeline (distance-field atlas alpha).
    text_sdf_pipe: wgpu::RenderPipeline,
    /// Clip-mask pipelines: color writes are masked off, stencil increments
    /// on push and decrements on reset. Same vertex layout as color.
    clip_push_pipe: wgpu::RenderPipeline,
    clip_pop_pipe: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// F-010: NEAREST twin of `sampler`, bound per image by `filter_method`.
    sampler_nearest: wgpu::Sampler,
    /// F-072: trilinear mipmap twin of `sampler` (`ImageFilter::MipMap`).
    sampler_mipmap: wgpu::Sampler,
    tex_bg_layout: wgpu::BindGroupLayout,
    /// Projection + sampled texture + sampler layout shared by the image and
    /// text pipelines (both sample one RGBA texture with the linear sampler).
    image_bg_layout: wgpu::BindGroupLayout,
    /// F-086 (#62): shared image-atlas texture + twin bind groups
    /// (created lazily on first pack upload).
    image_atlas: Option<wgpu::Texture>,
    image_atlas_bg: Option<wgpu::BindGroup>,
    image_atlas_bg_nearest: Option<wgpu::BindGroup>,
    /// Per-handle GPU mirror of the global image store.
    image_cache: HashMap<u64, CachedImage>,
    /// Total pixel bytes resident in `image_cache`.
    image_bytes: usize,
    /// Fixed glyph atlas written by `DrawTextRun` dirty rects each frame.
    atlas_tex: wgpu::Texture,
    /// Projection + atlas + sampler binding for the text pipeline.
    atlas_bg: wgpu::BindGroup,
    /// Colour-glyph atlas (straight RGBA) + twin bind group.
    color_atlas_tex: wgpu::Texture,
    color_atlas_bg: wgpu::BindGroup,
    tex_t: wgpu::Texture,
    view_t: wgpu::TextureView,
    /// Translucent-damage zeroing: surface-sized transparent texture
    /// copied over the damage rect before the frame replay (WebGPU
    /// render-pass clears cannot be scissored after begin). Lazily
    /// created and cleared once per surface size.
    clear_tex: Option<(u32, u32, wgpu::Texture)>,
    /// F-236 (eval D-37): primary scratch target, allocated lazily
    /// on first blur/composite use (plain frames allocate neither
    /// scratch texture). Same `RefCell` pattern as `tex_b`.
    tex_a: std::cell::RefCell<Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>>,
    /// F-228 (eval D-37): secondary scratch target, allocated lazily
    /// on first mask-style/backdrop-pin/surface-chain use (plain
    /// frames and single-blur glass never allocate it). `RefCell`
    /// because the replay helpers hold `&self` (layer-targets precedent).
    tex_b: std::cell::RefCell<Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>>,
    /// F-110/F-119: backdrop-blur cache entries (surface-sized),
    /// LRU byte-budgeted (front = least recent).
    glass_cache: std::cell::RefCell<Vec<(u64, wgpu::Texture, wgpu::TextureView)>>,
    /// F-124: named-surface target pool (slot-indexed, lazy).
    surface_targets: std::cell::RefCell<Vec<LayerTarget>>,
    surface_pipe: wgpu::RenderPipeline,
    surface_layout: wgpu::BindGroupLayout,
    /// F-123: custom-shader pipelines by wrapped-source hash.
    /// L7: keyed by the full wrapped WGSL source (a hash-only key
    /// could alias two different shaders onto one pipeline).
    /// Bounded: clears wholesale past 64 distinct shaders.
    custom_pipes: std::cell::RefCell<
        std::collections::HashMap<Box<str>, (wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    >,
    pub(crate) glass_cache_hits: std::cell::Cell<u64>,
    /// Stencil attachment used by every pass that renders into `view_t`.
    tex_s: wgpu::Texture,
    view_s: wgpu::TextureView,
    proj_ub: wgpu::Buffer,
    proj_bg: wgpu::BindGroup,
    readback: wgpu::Buffer,
    row_pitch: u32,
    /// Last published readback frame. `RefCell` so the on-demand
    /// `readback_now` (an `&self` copy/screenshot path, like Vulkan's
    /// `finish_pending`) can publish into it.
    last_pixels: std::cell::RefCell<Vec<u8>>,
    /// F-209: attached window surface + its live configuration.
    surface: Option<wgpu::Surface<'static>>,
    surface_config: Option<wgpu::SurfaceConfiguration>,
    /// F-209: offscreen-target -> swapchain blitter (surface format).
    blitter: Option<wgpu::util::TextureBlitter>,
    /// F-209: consecutive present failures (disabled at 3, the
    /// Vulkan/GL WSI policy).
    wsi_failures: u32,
    /// F-209: the last submitted frame skipped its synchronous
    /// readback because a window surface was attached; publish it
    /// on demand via `readback_now`.
    readback_pending: std::cell::Cell<bool>,
}

/// Request a device with default limits first (real GPUs), falling back to
/// downlevel limits for headless/software adapters.
async fn request_device_pair(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError> {
    let base = wgpu::DeviceDescriptor {
        label: Some("bitras"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        memory_hints: wgpu::MemoryHints::default(),
        ..Default::default()
    };
    match adapter.request_device(&base).await {
        Ok(pair) => Ok(pair),
        Err(_) => {
            let down = wgpu::DeviceDescriptor {
                label: Some("bitras"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults(),
                memory_hints: wgpu::MemoryHints::default(),
                ..Default::default()
            };
            adapter.request_device(&down).await
        }
    }
}

/// F-311: build the instance descriptor without Vulkan debug-utils naming.
///
/// The debug-profile default sets `DEBUG`, which makes wgpu-hal request
/// `VK_EXT_debug_utils` and call `vkSetDebugUtilsObjectNameEXT` from user
/// labels and internal timeline-semaphore fences (`new_timeline_semaphore`
/// does not check `DISCARD_HAL_LABELS`). Concurrent test threads crash inside
/// the Vulkan loader on loader 1.4.341 (KhronosGroup/Vulkan-Loader#1863;
/// gfx-rs/wgpu#5270), observed as SIGSEGV in `ash`'s
/// `set_debug_utils_object_name`. Object names are diagnostic only, so clear
/// the debug-utils flags and also discard HAL labels at the wgpu-core
/// boundary; naming is then never requested and parallel tests stay safe
/// while core error messages keep their own labels.
pub(crate) fn instance_descriptor() -> wgpu::InstanceDescriptor {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::all();
    desc.flags
        .remove(wgpu::InstanceFlags::DEBUG | wgpu::InstanceFlags::DEBUG_PRINTF);
    desc.flags.insert(wgpu::InstanceFlags::DISCARD_HAL_LABELS);
    desc
}

impl GpuPipe {
    /// Acquire the best available adapter and build every pipeline.
    ///
    /// F-151: prefer a real high-performance adapter. The old code forced the
    /// fallback adapter (Lavapipe/llvmpipe on desktop), so every WebGPU user
    /// paid CPU rendering. `BITRAS_WGPU_ADAPTER=low|cpu|fallback` selects the
    /// old behaviour explicitly; when no hardware adapter exists the build
    /// still falls back to the software adapter instead of failing.
    pub async fn build(width: u32, height: u32) -> Result<Self, WebGpuError> {
        let instance = wgpu::Instance::new(instance_descriptor());

        let requested = std::env::var("BITRAS_WGPU_ADAPTER")
            .ok()
            .map(|v| v.to_ascii_lowercase());
        let force_software = matches!(
            requested.as_deref(),
            Some("cpu") | Some("fallback") | Some("software") | Some("llvmpipe")
        );
        let power_preference = if requested.as_deref() == Some("low") || force_software {
            wgpu::PowerPreference::LowPower
        } else {
            wgpu::PowerPreference::HighPerformance
        };

        let options = wgpu::RequestAdapterOptions {
            power_preference,
            force_fallback_adapter: force_software,
            compatible_surface: None,
            apply_limit_buckets: false,
        };
        let mut adapter = instance.request_adapter(&options).await;
        if adapter.is_err() && !force_software {
            // Headless CI hosts without a hardware Vulkan/GL adapter still
            // need to build; keep the documented software escape hatch.
            adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    force_fallback_adapter: true,
                    compatible_surface: None,
                    apply_limit_buckets: false,
                })
                .await;
        }
        let adapter = adapter.map_err(|_| WebGpuError::NoAdapter)?;

        let (device, queue) = match request_device_pair(&adapter).await {
            Ok(pair) => pair,
            Err(_) => {
                // Adapter enumeration can succeed on a software device that
                // still rejects device creation on the preferred path (for
                // example Lavapipe without an explicit fallback request).
                // Retry with the forced fallback adapter before giving up.
                let fallback = instance
                    .request_adapter(&wgpu::RequestAdapterOptions {
                        power_preference: wgpu::PowerPreference::LowPower,
                        force_fallback_adapter: true,
                        compatible_surface: None,
                        apply_limit_buckets: false,
                    })
                    .await
                    .map_err(|_| WebGpuError::DeviceCreationFailed)?;
                request_device_pair(&fallback)
                    .await
                    .map_err(|_| WebGpuError::DeviceCreationFailed)?
            }
        };

        // WG-1: reject extents beyond device limits / buffer budgets
        // before creating any pipeline or surface-sized allocation.
        let (w, h, row_pitch, readback_bytes, frame_bytes) =
            surface_metrics(&device, width, height)?;

        let kawase_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-kawase"),
            source: wgpu::ShaderSource::Wgsl(KAWASE_WGSL.into()),
        });
        let full_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-fullscreen"),
            source: wgpu::ShaderSource::Wgsl(FULLSCREEN_WGSL.into()),
        });
        let comp_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-composite"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITE_WGSL.into()),
        });
        let lit_comp_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-lit-composite"),
            source: wgpu::ShaderSource::Wgsl(LIT_COMPOSITE_WGSL.into()),
        });
        let phys_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-phys-composite"),
            source: wgpu::ShaderSource::Wgsl(PHYS_WGSL.into()),
        });
        let phys_down_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-phys-downsample"),
            source: wgpu::ShaderSource::Wgsl(PHYS_DOWN_WGSL.into()),
        });
        let color_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-color"),
            source: wgpu::ShaderSource::Wgsl(super::WebGpuBackend::shader_source().into()),
        });
        let image_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-image"),
            source: wgpu::ShaderSource::Wgsl(IMAGE_WGSL.into()),
        });
        let text_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-text"),
            source: wgpu::ShaderSource::Wgsl(TEXT_WGSL.into()),
        });
        let text_sdf_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-text-sdf"),
            source: wgpu::ShaderSource::Wgsl(TEXT_SDF_WGSL.into()),
        });
        let blit_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
        });
        let sep_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-sep-blend"),
            source: wgpu::ShaderSource::Wgsl(SEP_WGSL.into()),
        });
        let style_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-style"),
            source: wgpu::ShaderSource::Wgsl(STYLE_WGSL.into()),
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bitras-linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            // F-072: pin LOD 0 (bilinear must not mip; matches VK max_lod).
            lod_max_clamp: 0.0,
            ..Default::default()
        });
        // F-010: NEAREST twin for `ImageFilter::Nearest` draws.
        let sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bitras-nearest"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            lod_max_clamp: 0.0,
            ..Default::default()
        });
        // Physical pyramid sampler: explicit LODs must not be clamped
        // to 0 like the shared linear sampler.
        let sampler_phys = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bitras-phys"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            lod_max_clamp: 32.0,
            ..Default::default()
        });
        // F-072: trilinear twin for `ImageFilter::MipMap` draws.
        let sampler_mipmap = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bitras-mipmap"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            lod_max_clamp: 32.0,
            ..Default::default()
        });

        let tex_bg_layout = tex_sample_layout(&device);
        let tex_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bitras-tex-pipe"),
            bind_group_layouts: &[Some(&tex_bg_layout)],
            immediate_size: 0,
        });
        let lit_tex_bg_layout = lit_tex_sample_layout(&device);
        let lit_tex_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bitras-lit-tex-pipe"),
            bind_group_layouts: &[Some(&lit_tex_bg_layout)],
            immediate_size: 0,
        });
        let phys_tex_bg_layout = phys_tex_sample_layout(&device);
        let phys_tex_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bitras-phys-tex-pipe"),
            bind_group_layouts: &[Some(&phys_tex_bg_layout)],
            immediate_size: 0,
        });
        let down_tex_bg_layout = down_tex_layout(&device);
        let down_tex_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bitras-down-tex-pipe"),
            bind_group_layouts: &[Some(&down_tex_bg_layout)],
            immediate_size: 0,
        });

        let prim = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        };
        let msaa = wgpu::MultisampleState::default();
        let replace_target = Some(wgpu::ColorTargetState {
            format: TEX_FMT,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        let blend_target = Some(wgpu::ColorTargetState {
            format: TEX_FMT,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        });
        // Image-store pixels are premultiplied (tiny-skia decoder), so the
        // image pipeline must use ONE instead of SRC_ALPHA.
        let premul_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let premul_target = Some(wgpu::ColorTargetState {
            format: TEX_FMT,
            blend: Some(premul_blend),
            write_mask: wgpu::ColorWrites::ALL,
        });
        let clip_target = Some(wgpu::ColorTargetState {
            format: TEX_FMT,
            blend: None,
            write_mask: wgpu::ColorWrites::empty(),
        });
        // Content passes where the stencil equals the current clip level;
        // the reference is dynamic (`set_stencil_reference`), so one pipeline
        // serves every nesting depth.
        let ds_content = wgpu::DepthStencilState {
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
        };
        let ds_clip = |op: wgpu::StencilOperation| wgpu::DepthStencilState {
            format: STENCIL_FMT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState {
                front: wgpu::StencilFaceState {
                    compare: wgpu::CompareFunction::Equal,
                    fail_op: wgpu::StencilOperation::Keep,
                    depth_fail_op: wgpu::StencilOperation::Keep,
                    pass_op: op,
                },
                back: wgpu::StencilFaceState {
                    compare: wgpu::CompareFunction::Equal,
                    fail_op: wgpu::StencilOperation::Keep,
                    depth_fail_op: wgpu::StencilOperation::Keep,
                    pass_op: op,
                },
                read_mask: 0xFF,
                write_mask: 0xFF,
            },
            bias: wgpu::DepthBiasState::default(),
        };

        let kawase_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-kawase-pipe"),
            layout: Some(&tex_pipe_layout),
            vertex: wgpu::VertexState {
                module: &full_mod,
                entry_point: Some("fullscreen"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: None,
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &kawase_mod,
                entry_point: Some("kawase_pass"),
                targets: std::slice::from_ref(&replace_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let comp_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-comp-pipe"),
            layout: Some(&tex_pipe_layout),
            vertex: wgpu::VertexState {
                module: &full_mod,
                entry_point: Some("fullscreen"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_content.clone()),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &comp_mod,
                entry_point: Some("composite"),
                targets: std::slice::from_ref(&blend_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let lit_comp_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-lit-comp-pipe"),
            layout: Some(&lit_tex_pipe_layout),
            vertex: wgpu::VertexState {
                module: &full_mod,
                entry_point: Some("fullscreen"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_content.clone()),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &lit_comp_mod,
                entry_point: Some("composite"),
                targets: std::slice::from_ref(&blend_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let phys_comp_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-phys-comp-pipe"),
            layout: Some(&phys_tex_pipe_layout),
            vertex: wgpu::VertexState {
                module: &phys_mod,
                entry_point: Some("vs_phys"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_content.clone()),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &phys_mod,
                entry_point: Some("phys_fs"),
                targets: std::slice::from_ref(&replace_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let phys16_target = Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba16Float,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        let phys_down_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-phys-down-pipe"),
            layout: Some(&down_tex_pipe_layout),
            vertex: wgpu::VertexState {
                module: &full_mod,
                entry_point: Some("fullscreen"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: None,
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &phys_down_mod,
                entry_point: Some("phys_down"),
                targets: std::slice::from_ref(&phys16_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        // F-039: layer-composite pipelines. One bind-group layout serves
        // both the Porter-Duff blit (blend state per op) and the
        // separable shader (replace blending, dst copy sampled).
        let blit_layout = blit_layout(&device);
        let blit_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bitras-blit-pipe-layout"),
            bind_group_layouts: &[Some(&blit_layout)],
            immediate_size: 0,
        });
        let pd_blend = |srgb: wgpu::BlendFactor, drgb: wgpu::BlendFactor| {
            Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: srgb,
                    dst_factor: drgb,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: srgb,
                    dst_factor: drgb,
                    operation: wgpu::BlendOperation::Add,
                },
            })
        };
        use wgpu::BlendFactor as BF;
        let pd_factors: [(BF, BF); 11] = [
            (BF::One, BF::OneMinusSrcAlpha),
            (BF::One, BF::Zero),
            (BF::Zero, BF::One),
            (BF::DstAlpha, BF::Zero),
            (BF::Zero, BF::SrcAlpha),
            (BF::OneMinusDstAlpha, BF::Zero),
            (BF::Zero, BF::OneMinusSrcAlpha),
            (BF::DstAlpha, BF::OneMinusSrcAlpha),
            (BF::OneMinusDstAlpha, BF::SrcAlpha),
            (BF::OneMinusDstAlpha, BF::OneMinusSrcAlpha),
            (BF::One, BF::One),
        ];
        let mut blit_pd: [wgpu::RenderPipeline; 11] = [
            comp_pipe.clone(),
            comp_pipe.clone(),
            comp_pipe.clone(),
            comp_pipe.clone(),
            comp_pipe.clone(),
            comp_pipe.clone(),
            comp_pipe.clone(),
            comp_pipe.clone(),
            comp_pipe.clone(),
            comp_pipe.clone(),
            comp_pipe.clone(),
        ];
        for (i, &(srgb, drgb)) in pd_factors.iter().enumerate() {
            blit_pd[i] = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("bitras-blit-pd"),
                layout: Some(&blit_pipe_layout),
                vertex: wgpu::VertexState {
                    module: &full_mod,
                    entry_point: Some("fullscreen"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: prim,
                depth_stencil: Some(ds_content.clone()),
                multisample: msaa,
                fragment: Some(wgpu::FragmentState {
                    module: &blit_mod,
                    entry_point: Some("blit_pass"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: TEX_FMT,
                        blend: pd_blend(srgb, drgb),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            });
        }
        let blit_sep = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-sep-pipe"),
            layout: Some(&blit_pipe_layout),
            vertex: wgpu::VertexState {
                module: &full_mod,
                entry_point: Some("fullscreen"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_content.clone()),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &sep_mod,
                entry_point: Some("sep_pass"),
                targets: std::slice::from_ref(&replace_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let blit_style = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-style-pipe"),
            layout: Some(&blit_pipe_layout),
            vertex: wgpu::VertexState {
                module: &full_mod,
                entry_point: Some("fullscreen"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: None,
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &style_mod,
                entry_point: Some("style_pass"),
                targets: std::slice::from_ref(&replace_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        // F-124: named-surface blit pipeline (premultiplied
        // source-over, fullscreen triangle, stencil-clipped).
        let surface_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bitras-surface-blit"),
            source: wgpu::ShaderSource::Wgsl(SURFACE_BLIT_WGSL.into()),
        });
        let surface_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bitras-surface-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let surface_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bitras-surface-pipe-layout"),
            bind_group_layouts: &[Some(&surface_layout)],
            immediate_size: 0,
        });
        let surface_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-surface-pipe"),
            layout: Some(&surface_pipe_layout),
            vertex: wgpu::VertexState {
                module: &full_mod,
                entry_point: Some("fullscreen"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_content.clone()),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &surface_mod,
                entry_point: Some("surf_main"),
                targets: std::slice::from_ref(&premul_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        // Color pipeline: per-vertex x/y/r/g/b/a/u/v + ortho projection.
        let color_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bitras-proj"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let color_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bitras-color-pipe"),
            bind_group_layouts: &[Some(&color_bgl)],
            immediate_size: 0,
        });
        // Shared 32-byte color vertex layout: pos.xy, color.rgba, uv.xy.
        let color_vertex_layout = wgpu::VertexBufferLayout {
            array_stride: 32,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 8,
                    shader_location: 1,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 24,
                    shader_location: 2,
                },
            ],
        };
        let color_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-color-pipe"),
            layout: Some(&color_layout),
            vertex: wgpu::VertexState {
                module: &color_mod,
                entry_point: Some("vs_main"),
                buffers: &[Some(color_vertex_layout.clone())],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_content.clone()),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &color_mod,
                entry_point: Some("fs_main"),
                targets: std::slice::from_ref(&blend_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let clip_vertex_layout = wgpu::VertexBufferLayout {
            array_stride: 32,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 8,
                    shader_location: 1,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 24,
                    shader_location: 2,
                },
            ],
        };
        let clip_push_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-clip-push-pipe"),
            layout: Some(&color_layout),
            vertex: wgpu::VertexState {
                module: &color_mod,
                entry_point: Some("vs_main"),
                buffers: &[Some(clip_vertex_layout.clone())],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_clip(wgpu::StencilOperation::IncrementClamp)),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &color_mod,
                entry_point: Some("fs_main"),
                targets: std::slice::from_ref(&clip_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let clip_pop_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-clip-pop-pipe"),
            layout: Some(&color_layout),
            vertex: wgpu::VertexState {
                module: &color_mod,
                entry_point: Some("vs_main"),
                buffers: &[Some(clip_vertex_layout)],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_clip(wgpu::StencilOperation::DecrementClamp)),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &color_mod,
                entry_point: Some("fs_main"),
                targets: std::slice::from_ref(&clip_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        // Image bind group: projection uniform (vertex) + sampled RGBA image
        // + linear sampler (fragment).
        let image_bg_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bitras-image-bg"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let image_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bitras-image-pipe"),
            bind_group_layouts: &[Some(&image_bg_layout)],
            immediate_size: 0,
        });
        let image_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-image-pipe"),
            layout: Some(&image_layout),
            vertex: wgpu::VertexState {
                module: &color_mod,
                entry_point: Some("vs_main"),
                buffers: &[Some(color_vertex_layout.clone())],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_content.clone()),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &image_mod,
                entry_point: Some("fs_image"),
                targets: std::slice::from_ref(&premul_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        // Text pipeline: the color vertex stage feeds a fragment that samples
        // the glyph atlas. Output is non-premultiplied (atlas RGB is white),
        // so standard SRC_ALPHA alpha-over matches the Vulkan text pass.
        let text_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-text-pipe"),
            layout: Some(&image_layout),
            vertex: wgpu::VertexState {
                module: &color_mod,
                entry_point: Some("vs_main"),
                buffers: &[Some(color_vertex_layout.clone())],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_content.clone()),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &text_mod,
                entry_point: Some("fs_text"),
                targets: std::slice::from_ref(&blend_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        // F-084: SDF text twin (same layout/blend, distance alpha).
        let text_sdf_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bitras-text-sdf-pipe"),
            layout: Some(&image_layout),
            vertex: wgpu::VertexState {
                module: &color_mod,
                entry_point: Some("vs_main"),
                buffers: &[Some(color_vertex_layout)],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: prim,
            depth_stencil: Some(ds_content),
            multisample: msaa,
            fragment: Some(wgpu::FragmentState {
                module: &text_sdf_mod,
                entry_point: Some("fs_text"),
                targets: std::slice::from_ref(&blend_target),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let proj_ub = buf(
            &device,
            "bitras-proj-ub",
            64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let proj_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitras-proj-bg"),
            layout: &color_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: proj_ub.as_entire_binding(),
            }],
        });
        // Atlas texture is independent of the surface size, so it survives
        // `resize`; only its dirty rects are uploaded per frame.
        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bitras-atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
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
        let atlas_view = atlas_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let atlas_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitras-atlas-bg"),
            layout: &image_bg_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: proj_ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        drop(atlas_view);
        let color_atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bitras-color-atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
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
        let color_atlas_view = color_atlas_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let color_atlas_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bitras-color-atlas-bg"),
            layout: &image_bg_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: proj_ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&color_atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        drop(color_atlas_view);

        let (tex_t, view_t) = make_target(&device, "bitras-target", w, h);
        let (tex_s, view_s) = make_stencil(&device, "bitras-stencil", w, h);
        let readback = buf(
            &device,
            "bitras-readback",
            readback_bytes,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );

        Ok(Self {
            device,
            queue,
            instance,
            adapter,
            width,
            height,
            kawase_pipe,
            comp_pipe,
            lit_comp_pipe,
            lit_tex_bg_layout,
            phys_comp_pipe,
            phys_down_pipe,
            phys_tex_bg_layout,
            down_tex_bg_layout,
            sampler_phys,
            phys_pyramid: std::cell::RefCell::new(None),
            blit_pd,
            blit_sep,
            blit_style,
            blit_layout,
            layer_targets: std::cell::RefCell::new(Vec::new()),
            mask_target: std::cell::RefCell::new(None),
            color_pipe,
            image_pipe,
            text_pipe,
            text_sdf_pipe,
            clip_push_pipe,
            clip_pop_pipe,
            sampler,
            sampler_nearest,
            sampler_mipmap,
            tex_bg_layout,
            image_bg_layout,
            image_atlas: None,
            image_atlas_bg: None,
            image_atlas_bg_nearest: None,
            image_cache: HashMap::new(),
            image_bytes: 0,
            atlas_tex,
            atlas_bg,
            color_atlas_tex,
            color_atlas_bg,
            tex_t,
            view_t,
            clear_tex: None,
            tex_a: std::cell::RefCell::new(None),
            tex_b: std::cell::RefCell::new(None),
            glass_cache_hits: std::cell::Cell::new(0),
            glass_cache: std::cell::RefCell::new(Vec::new()),
            surface_targets: std::cell::RefCell::new(Vec::new()),
            surface_pipe,
            surface_layout,
            custom_pipes: std::cell::RefCell::new(std::collections::HashMap::new()),
            tex_s,
            view_s,
            proj_ub,
            proj_bg,
            readback,
            row_pitch,
            last_pixels: std::cell::RefCell::new(vec![0u8; frame_bytes]),
            surface: None,
            surface_config: None,
            blitter: None,
            wsi_failures: 0,
            readback_pending: std::cell::Cell::new(false),
        })
    }

    /// Recreate target/pair/readback for a new size. Old textures drop here --
    /// wgpu frees them; nothing leaks.
    ///
    /// WG-1: validates the new extent before touching any field, so a
    /// rejected resize leaves the previous size and resources intact.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), WebGpuError> {
        if self.width == width && self.height == height {
            return Ok(());
        }
        let (w, h, row_pitch, readback_bytes, frame_bytes) =
            surface_metrics(&self.device, width, height)?;
        let (tex_t, view_t) = make_target(&self.device, "bitras-target", w, h);
        let (tex_s, view_s) = make_stencil(&self.device, "bitras-stencil", w, h);
        let readback = buf(
            &self.device,
            "bitras-readback",
            readback_bytes,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        self.width = width;
        self.height = height;
        self.tex_t = tex_t;
        self.view_t = view_t;
        self.tex_s = tex_s;
        self.view_s = view_s;
        self.row_pitch = row_pitch;
        self.readback = readback;
        self.glass_cache.borrow_mut().clear();
        // F-228/F-236: lazy scratch targets follow the new size.
        *self.tex_a.borrow_mut() = None;
        *self.tex_b.borrow_mut() = None;
        *self.phys_pyramid.borrow_mut() = None;
        self.surface_targets.borrow_mut().clear();
        // F-039: pooled layer/mask targets are sized to the old surface.
        self.layer_targets.borrow_mut().clear();
        *self.mask_target.borrow_mut() = None;
        *self.last_pixels.get_mut() = vec![0u8; frame_bytes];
        // F-209: keep an attached window surface sized with the
        // target; the old frame's deferred readback is gone with
        // the textures it would have read.
        self.readback_pending.set(false);
        if let (Some(surface), Some(config)) = (&self.surface, self.surface_config.as_mut()) {
            config.width = w;
            config.height = h;
            surface.configure(&self.device, config);
        }
        Ok(())
    }

    /// F-236 (eval D-37): the primary scratch target, created
    /// lazily at the current size on first blur/composite use.
    /// F-268: sized variant -- replaces the cached entry when the
    /// requested extent differs (single-entry cache; dropping the
    /// old handle is safe under queue ordering).
    fn scratch_a_sized(&self, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
        if let Some((ew, eh, tex, view)) = self.tex_a.borrow().as_ref() {
            if *ew == w && *eh == h {
                return (tex.clone(), view.clone());
            }
        }
        let (tex, view) = res::make_target(&self.device, "bitras-a", w, h);
        *self.tex_a.borrow_mut() = Some((w, h, tex.clone(), view.clone()));
        (tex, view)
    }

    /// F-228 (eval D-37): the secondary scratch target, created
    /// lazily at the current size on first use (mask-style snapshot,
    /// separable-backdrop pin, or glass-cache ping-pong).
    /// F-268: sized variant of [`Self::scratch_b`] (see `scratch_a_sized`).
    fn scratch_b_sized(&self, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
        if let Some((ew, eh, tex, view)) = self.tex_b.borrow().as_ref() {
            if *ew == w && *eh == h {
                return (tex.clone(), view.clone());
            }
        }
        let (tex, view) = res::make_target(&self.device, "bitras-b", w, h);
        *self.tex_b.borrow_mut() = Some((w, h, tex.clone(), view.clone()));
        (tex, view)
    }
}

/// F-209: choose the swapchain format closest to the offscreen
/// target (`Rgba8Unorm`): exact matches first, then the sRGB twins,
/// then whatever the surface offers. The `TextureBlitter` samples
/// the source by channel name, so any of these is a faithful copy
/// (RGBA<->BGRA included, cf. the Vulkan converting blit).
pub(crate) fn pick_surface_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    const PREFERENCE: [wgpu::TextureFormat; 4] = [
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Bgra8UnormSrgb,
    ];
    PREFERENCE
        .iter()
        .find(|f| formats.contains(f))
        .copied()
        .or_else(|| formats.first().copied())
}

/// Copy `h` rows of `w*4` bytes out of a row-padded mapped readback buffer,
/// skipping the unused padding bytes without a zero-filled temporary.
pub(crate) fn strip_readback(view: &[u8], w: usize, h: usize, pitch: usize) -> Vec<u8> {
    let row = w * 4;
    if pitch == row {
        return view[..row * h].to_vec();
    }
    let mut px = Vec::with_capacity(row * h);
    for y in 0..h {
        let start = y * pitch;
        px.extend_from_slice(&view[start..start + row]);
    }
    px
}

#[cfg(test)]
mod present_format_tests {
    use super::{
        frame_pixel_bytes, instance_descriptor, pick_surface_format, MAX_CPU_SURFACE_BYTES,
        MAX_CPU_SURFACE_DIM,
    };
    use wgpu::TextureFormat as F;

    #[test]
    fn instance_descriptor_disables_vulkan_debug_utils() {
        let desc = instance_descriptor();
        assert_eq!(desc.backends, wgpu::Backends::all());
        assert!(!desc.flags.contains(wgpu::InstanceFlags::DEBUG));
        assert!(!desc.flags.contains(wgpu::InstanceFlags::DEBUG_PRINTF));
        assert!(desc.flags.contains(wgpu::InstanceFlags::DISCARD_HAL_LABELS));
    }

    #[test]
    fn frame_pixel_bytes_validates_extents_and_budget() {
        assert_eq!(frame_pixel_bytes(0, 0), Some(4));
        assert_eq!(frame_pixel_bytes(64, 48), Some(64 * 48 * 4));
        assert_eq!(frame_pixel_bytes(MAX_CPU_SURFACE_DIM + 1, 1), None);
        assert_eq!(frame_pixel_bytes(1, MAX_CPU_SURFACE_DIM + 1), None);
        assert_eq!(frame_pixel_bytes(u32::MAX, u32::MAX), None);
        // 16384 x 16384 x 4 = 1 GiB > 256 MiB budget.
        assert_eq!(
            frame_pixel_bytes(MAX_CPU_SURFACE_DIM, MAX_CPU_SURFACE_DIM),
            None
        );
        // Largest square that fits the budget is accepted; +1 row is not.
        let side = ((MAX_CPU_SURFACE_BYTES / 4) as f64).sqrt() as u32;
        assert!(frame_pixel_bytes(side, side).is_some());
    }

    #[test]
    fn exact_target_format_wins() {
        assert_eq!(
            pick_surface_format(&[F::Bgra8Unorm, F::Rgba8Unorm]),
            Some(F::Rgba8Unorm)
        );
    }

    #[test]
    fn bgra_beats_srgb() {
        assert_eq!(
            pick_surface_format(&[F::Rgba8UnormSrgb, F::Bgra8UnormSrgb, F::Bgra8Unorm]),
            Some(F::Bgra8Unorm)
        );
    }

    #[test]
    fn falls_back_to_first_offered() {
        assert_eq!(pick_surface_format(&[F::Rgba16Float]), Some(F::Rgba16Float));
        assert_eq!(pick_surface_format(&[]), None);
    }
}
