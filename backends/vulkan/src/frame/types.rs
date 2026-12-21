//! Frame op records and GPU resource types (split from
//! `frame.rs`, WP-19 pure move).

use super::*;

/// CPU-side glyph atlas handed to `VkFrame::render_frame` each frame: a
/// borrow of the mirrored atlas rows plus the rects packed this frame that
/// need GPU upload (drained from the backend's `TextState`). Borrowed so a
/// large atlas (up to 4096^2 = 64 MiB) is never copied per frame.
pub(crate) struct AtlasUpload<'a> {
    pub data: &'a [u8],
    pub w: u32,
    pub h: u32,
    pub rects: Vec<(u32, u32, u32, u32)>,
}

/// One frosted-glass composite recorded during `execute`, applied in order
/// during `end_frame` so it blurs the backdrop drawn so far.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GlassOp {
    pub rect: bitras_core::geometry::Rect,
    pub tint: bitras_core::color::Color,
    pub blur_radius: f32,
    pub border_radius: [f32; 4],
    /// Color vertices recorded before this op. The recorder replays vector
    /// ranges around each composite so painter's order survives on the GPU.
    pub vert_offset: usize,
    /// Monotonic command order, used to break ties with clip ops recorded at
    /// the same vertex offset (glass then clip vs. clip then glass).
    pub order: u32,
    /// Fresnel rim on/off (F-064: backdrop filters disable it).
    pub fresnel: bool,
    /// F-110: command-prefix hash at record time (0 = untracked).
    pub backdrop_key: u64,
}

/// One lit-glass composite (opt-in GI path): like [`GlassOp`] plus
/// sanitized glass optics and an optional fluence grid.
#[derive(Clone, Debug)]
pub(crate) struct LitGlassOp {
    pub rect: bitras_core::geometry::Rect,
    pub tint: bitras_core::color::Color,
    pub blur_radius: f32,
    pub border_radius: [f32; 4],
    pub vert_offset: usize,
    pub order: u32,
    pub backdrop_key: u64,
    pub optics: bitras_core::lighting::GlassOptics,
    pub fluence_grid: Option<bitras_core::lighting::FluenceGrid>,
    pub glass_lights: Vec<bitras_core::lighting::GlassLight>,
}

/// Physical frost pyramid: one `R16G16B16A16_SFLOAT` mipmapped image
/// (half-res level 0, up to 7 levels) rebuilt per physical op from the
/// sharp backdrop copy. Per-level views/framebuffers/layouts tracked
/// for the downsample chain. Destroyed in Drop (before `render_pass16`).
pub(crate) struct PhysPyramid {
    pub(crate) img: vk::Image,
    pub(crate) mem: vk::DeviceMemory,
    /// Full-chain sampling view.
    pub(crate) view: vk::ImageView,
    pub(crate) level_views: Vec<vk::ImageView>,
    pub(crate) level_fbs: Vec<vk::Framebuffer>,
    pub(crate) layouts: Vec<vk::ImageLayout>,
    pub(crate) w: u32,
    pub(crate) h: u32,
}

impl PhysPyramid {
    pub(crate) fn destroy(&mut self, d: &ash::Device) {
        unsafe {
            for fb in self.level_fbs.drain(..) {
                d.destroy_framebuffer(fb, None);
            }
            for v in self.level_views.drain(..) {
                d.destroy_image_view(v, None);
            }
            d.destroy_image_view(self.view, None);
            d.destroy_image(self.img, None);
            d.free_memory(self.mem, None);
        }
    }
}

/// F-123: one user WGSL fragment shader draw (audit #43 narrow
/// reopening), compiled lazily by the frame pipe.
#[derive(Clone, Debug)]
pub(crate) struct CustomShaderOp {
    pub rect: bitras_core::geometry::Rect,
    pub wgsl: std::sync::Arc<str>,
    pub uniforms: [f32; 16],
    pub vert_offset: usize,
    pub order: u32,
}

/// One clip-stencil event recorded during `execute`, replayed in command
/// order between vector ranges. The same triangle range is drawn on push
/// (increment) and pop (decrement); `first`/`count` index the clip vertex
/// buffer, not the color buffer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClipOp {
    /// `true` = push: test `== depth`, then increment.
    /// `false` = pop: test `== depth`, then decrement.
    pub push: bool,
    /// First clip vertex (9 floats each) in the clip vertex buffer.
    pub first: u32,
    /// Vertex count (multiple of 3).
    pub count: u32,
    /// Color vertices recorded before this event.
    pub vert_offset: usize,
    /// Monotonic command order (ties with [`GlassOp::order`]).
    pub order: u32,
}

/// One `DrawImage` recorded during `execute`, replayed in command order
/// between vector ranges so it obeys painter's order and the active clip.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageOp {
    pub handle: u64,
    /// F-010: sample with the NEAREST descriptor set when true.
    pub nearest: bool,
    /// F-072: sample with the trilinear mipmap set when true.
    pub mipmapped: bool,
    /// F-086: sample the shared atlas texture (UVs pre-remapped).
    pub atlas: bool,
    /// First vertex (9 floats each) in the image vertex buffer.
    pub first: u32,
    /// Color vertices recorded before this op.
    pub vert_offset: usize,
    /// Monotonic command order (ties with glass/clip events).
    pub order: u32,
}

/// One `DrawTextRun` recorded during `execute`, replayed in command order
/// with the atlas pipeline. The event sits between the clip push/reset
/// events active when the run was issued, so the replay's `clip_depth` is
/// exactly the depth at draw time.
/// F-086 (#62): one packed atlas upload queued during execute.
pub(crate) struct AtlasUploadPack {
    pub ax: u32,
    pub ay: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// F-086 (#62): shared image-atlas texture + twin descriptor sets.
pub(crate) struct AtlasTex {
    pub image: vk::Image,
    pub mem: vk::DeviceMemory,
    pub view: vk::ImageView,
    pub set: vk::DescriptorSet,
    pub set_nearest: vk::DescriptorSet,
    pub layout: vk::ImageLayout,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TextOp {
    /// First vertex (9 floats each) in the text vertex buffer.
    pub first: u32,
    /// Vertex count (six per glyph quad).
    pub count: u32,
    /// Color vertices recorded before this op.
    pub vert_offset: usize,
    /// Monotonic command order (ties with glass/clip/image events).
    pub order: u32,
    /// F-084: SDF pipeline (distance-field atlas) when true.
    pub sdf: bool,
    /// Colour-glyph segment: binds the RGBA colour atlas set.
    pub color: bool,
}

/// One isolated-layer boundary recorded during `execute` (F-038),
/// replayed in command order: content between push/pop renders into a
/// layer target and composites over the parent at pop.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayerOp {
    /// `true` = push (begin layer), `false` = pop (composite).
    pub push: bool,
    /// Group opacity (push only).
    pub opacity: f32,
    /// Composite blend mode (push only).
    pub blend: bitras_core::scene::BlendMode,
    /// Kawase blur radius applied at pop (push only).
    pub blur: f32,
    /// Composite translation in device px (push only).
    pub offset: [f32; 2],
    /// Morphology filter applied at pop (push only, F-054).
    pub morphology: Option<bitras_core::scene::Morphology>,
    /// Convolution kernel applied at pop after morphology (F-055).
    pub convolve: Option<bitras_core::scene::Convolve>,
    /// Turbulence replacing the surface at pop (F-060).
    pub turbulence: Option<bitras_core::scene::Turbulence>,
    /// Displacement resampling at pop (F-060).
    pub displacement: Option<bitras_core::scene::Displacement>,
    /// Mask coverage style (F-105; recorded, currently passed
    /// through on Vulkan with a once-warning at record time).
    #[allow(dead_code)] // recorded for the declared passthrough (F-105)
    pub mask_style: bitras_core::scene::MaskStyle,
    /// Alpha-heightmap lighting at pop (F-076).
    pub lighting: Option<bitras_core::scene::Lighting>,
    /// D-31: content bounds from the batcher's recording pass
    /// (push records only; `None` = full-surface fallback).
    pub rect: Option<bitras_core::geometry::Rect>,
    /// Color vertices recorded before this event.
    pub vert_offset: usize,
    pub order: u32,
}

/// One mask-surface boundary (F-038): content between push/pop renders
/// into the mask target; the enclosing PopLayer multiplies by it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MaskOp {
    pub push: bool,
    /// F-052: alpha mask (push records only; pop records false).
    pub alpha: bool,
    pub vert_offset: usize,
    pub order: u32,
}

/// One GPU-side mirror of an image-store entry. Owns its texture, view and
/// descriptor set; `layout` persists across frames like the target layouts.
pub(crate) struct CachedImage {
    pub(super) image: vk::Image,
    pub(super) mem: vk::DeviceMemory,
    pub(super) view: vk::ImageView,
    pub(super) set: vk::DescriptorSet,
    /// F-010: NEAREST-sampler twin of `set`, bound by `filter_method`.
    pub(super) set_nearest: vk::DescriptorSet,
    /// F-072: trilinear-mipmap twin of `set`.
    pub(super) set_mipmap: vk::DescriptorSet,
    /// F-072: mip chain length (view covers all levels).
    pub(super) mip_levels: u32,
    pub(super) layout: vk::ImageLayout,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) bytes: usize,
}

/// Bound for the GPU-side image mirror. The global store caps pixels at the
/// same size; a new entry that would exceed this budget is skipped (the draw
/// renders nothing, like a store miss) and stale entries are pruned between
/// frames, so the cache can recover budget without wholesale churn.
pub(crate) const MAX_IMAGE_TEXTURE_BYTES: usize = 256 * 1024 * 1024;

/// Target + pair format everywhere.
pub(crate) const FMT: vk::Format = vk::Format::R8G8B8A8_UNORM;

pub(super) fn align_up(v: u32, align: u32) -> u32 {
    v.div_ceil(align.max(1)) * align.max(1)
}

/// F-119: backdrop cache budgets (surface-sized entries).
pub(crate) const GLASS_CACHE_MAX_ENTRIES: usize = 4;

pub(crate) const GLASS_CACHE_MAX_BYTES: u64 = 128 << 20;

/// F-124: one named-surface boundary/draw event (kind 0 = push,
/// 1 = pop, 2 = draw) interleaved with geometry by order.
#[derive(Clone, Debug)]
pub(crate) struct SurfaceOp {
    pub kind: u8,
    pub slot: u16,
    pub vert_offset: usize,
    pub order: u32,
}

/// F-123: one compiled custom-shader pipeline (audit #43 narrow
/// slice). Modules are kept alive for the pipeline's lifetime.
pub(crate) struct CustomPipe {
    pub(super) pipe: vk::Pipeline,
    pub(super) layout: vk::PipelineLayout,
    pub(super) vs_module: vk::ShaderModule,
    pub(super) fs_module: vk::ShaderModule,
}

/// Everything the frame pass needs, sized to `width` x `height`.
/// Subsystems ([`Desc`], [`Pipes`]) own their objects; this struct only
/// orchestrates build/resize/teardown order.
/// F-124: one named-surface render target (lazy pool entry).
pub(crate) struct SurfaceTarget {
    pub(super) img: vk::Image,
    pub(super) mem: vk::DeviceMemory,
    pub(super) view: vk::ImageView,
    pub(super) fb: vk::Framebuffer,
    pub(super) stencil: vk::Image,
    pub(super) stencil_mem: vk::DeviceMemory,
    pub(super) stencil_view: vk::ImageView,
    pub(super) lc: vk::ImageLayout,
    pub(super) lslc: vk::ImageLayout,
    /// D-31: extent (sized-pool entries differ from surface size).
    pub(super) w: u32,
    pub(super) h: u32,
    /// F-272: surface-space origin of texel (0, 0).
    pub(super) ox: f32,
    pub(super) oy: f32,
}

/// F-119: one backdrop-blur cache entry (LRU vec, front = oldest).
pub(crate) struct GlassCacheEntry {
    pub(super) key: u64,
    pub(super) bytes: u64,
    pub(super) img: vk::Image,
    pub(super) mem: vk::DeviceMemory,
    pub(super) view: vk::ImageView,
    pub(super) lc: vk::ImageLayout,
}
