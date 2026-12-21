//! Vulkan frame resources: images, pipelines, sets, staging, command buffer.
//!
//! [`VkFrame`] owns every per-size GPU object (built by [`VkFrame::build`],
//! rebuilt by [`VkFrame::resize`] via full rebuild, destroyed by [`Drop`]).
//! Subsystems live in child modules: [`desc`] (descriptors + uniform slots),
//! [`pipes`] (shaders + pipelines), [`record`] (command recording),
//! [`sync`] (barriers + small helpers). All device calls are `unsafe` with
//! SAFETY notes; no call panics -- failures become [`VulkanError::Other`]
//! and keep the previous pixels.

use std::collections::HashMap;

use ash::vk;

use super::context::VkContext;
use super::VulkanError;

pub(crate) mod cleanup;
mod desc;
mod drop;
pub(crate) mod pipes;
mod present;
pub(crate) mod record;
mod swapchain;
mod types;

use cleanup::Cleanup;
use types::align_up;

pub(crate) use types::{
    AtlasTex, AtlasUpload, AtlasUploadPack, CachedImage, ClipOp, CustomPipe, CustomShaderOp,
    GlassCacheEntry, GlassOp, ImageOp, LayerOp, LitGlassOp, MaskOp, PhysPyramid, SurfaceOp,
    SurfaceTarget, TextOp, FMT, GLASS_CACHE_MAX_BYTES, GLASS_CACHE_MAX_ENTRIES,
    MAX_IMAGE_TEXTURE_BYTES,
};

pub(crate) use swapchain::Swapchain;
pub(crate) mod sync;

pub(crate) use desc::Desc;
pub(crate) use pipes::Pipes;

/// 1 MiB host-visible vertex staging (test scenes are kilobytes; larger
/// frames fail gracefully instead of panicking).
pub(crate) const MAX_VERT_BYTES: usize = 1 << 20;

/// Host-visible staging for glyph-atlas uploads. 4 MiB covers a whole-atlas
/// re-upload at 2048^2; larger rects are split into row slabs by upload_atlas.
pub(crate) const ATLAS_STAGING_BYTES: usize = 4 << 20;

pub(crate) struct VkFrame {
    device: ash::Device,
    /// Borrowed handle from the owning `VkContext` (destroyed there).
    pipeline_cache: vk::PipelineCache,
    queue: vk::Queue,
    width: u32,
    height: u32,
    render_pass: vk::RenderPass,
    /// 16F pyramid render pass (downsample targets).
    render_pass16: vk::RenderPass,
    /// Lazy frost-pyramid pool for physical glass, keyed by backdrop
    /// size (kept across ops in a frame; destroyed in Drop).
    phys_pyramids: Vec<PhysPyramid>,
    /// F-031 partial damage scissor for the frame being recorded
    /// (set at render_frame entry; None = full surface).
    damage_scissor: Option<(u32, u32, u32, u32)>,
    desc: Desc,
    pipes: Pipes,
    img_t: vk::Image,
    mem_t: vk::DeviceMemory,
    view_t: vk::ImageView,
    fb_t: vk::Framebuffer,
    img_a: vk::Image,
    mem_a: vk::DeviceMemory,
    view_a: vk::ImageView,
    fb_a: vk::Framebuffer,
    img_b: vk::Image,
    mem_b: vk::DeviceMemory,
    view_b: vk::ImageView,
    fb_b: vk::Framebuffer,
    /// Per-target D24S8 clip masks. Stencil is written by `SetClipPath`
    /// geometry and read by every draw between it and its `ResetClipPath`.
    stencil_t: vk::Image,
    stencil_mem_t: vk::DeviceMemory,
    stencil_view_t: vk::ImageView,
    stencil_a: vk::Image,
    stencil_mem_a: vk::DeviceMemory,
    stencil_view_a: vk::ImageView,
    stencil_b: vk::Image,
    stencil_mem_b: vk::DeviceMemory,
    stencil_view_b: vk::ImageView,
    /// F-038 isolated-layer targets (three nesting levels, F-066:
    /// chain prims nest inside the group layer).
    /// F-110/F-119: backdrop-blur cache entries (surface-sized,
    /// copy-only; never render targets), LRU byte-budgeted.
    glass_cache: Vec<GlassCacheEntry>,
    pub(crate) glass_cache_hits: u64,
    /// F-123: custom-shader pipelines by wrapped-source hash
    /// (None = known-invalid). Destroyed in Drop.
    custom_pipes: std::collections::HashMap<u64, Option<CustomPipe>>,
    custom_layout: Option<vk::DescriptorSetLayout>,
    /// F-124: named-surface target pool (slot-indexed, lazy).
    surface_pool: Vec<SurfaceTarget>,
    /// Extended isolated-layer targets for slots >= 4 (the first
    /// four keep their fixed fields above), created lazily by
    /// `ensure_layer`; `layer_pool_sets[i]` is the Kawase set for
    /// `layer_pool[i]`.
    layer_pool: Vec<SurfaceTarget>,
    layer_pool_sets: Vec<vk::DescriptorSet>,
    /// D-31: content-sized layer target pool (exact-size entries;
    /// `sized_in_use` marks entries checked out by a live layer).
    sized_pool: Vec<SurfaceTarget>,
    sized_in_use: Vec<bool>,
    /// Per-entry Kawase descriptor sets for `sized_pool` (F-270).
    sized_pool_sets: Vec<vk::DescriptorSet>,
    /// F-270: exact-size scratch pool for filter destinations
    /// (Kawase ping-pong, mask-style snapshot, separable dst),
    /// with per-entry Kawase sets in `scratch_sets`.
    scratch_pool: Vec<SurfaceTarget>,
    scratch_in_use: Vec<bool>,
    scratch_sets: Vec<vk::DescriptorSet>,
    /// D-31: extent of the target currently being recorded into
    /// (surface size, or the live sized layer's bounds).
    cur_dims: (u32, u32),
    /// F-272: surface-space origin of the current target's texel
    /// (0, 0) (sized-layer origins; (0, 0) at the surface).
    cur_origin: (f32, f32),
    img_l0: vk::Image,
    mem_l0: vk::DeviceMemory,
    view_l0: vk::ImageView,
    fb_l0: vk::Framebuffer,
    stencil_l0: vk::Image,
    stencil_mem_l0: vk::DeviceMemory,
    stencil_view_l0: vk::ImageView,
    img_l1: vk::Image,
    mem_l1: vk::DeviceMemory,
    view_l1: vk::ImageView,
    fb_l1: vk::Framebuffer,
    stencil_l1: vk::Image,
    stencil_mem_l1: vk::DeviceMemory,
    stencil_view_l1: vk::ImageView,
    img_l2: vk::Image,
    mem_l2: vk::DeviceMemory,
    view_l2: vk::ImageView,
    fb_l2: vk::Framebuffer,
    stencil_l2: vk::Image,
    stencil_mem_l2: vk::DeviceMemory,
    stencil_view_l2: vk::ImageView,
    /// F-120: fourth isolated-layer slot (depth cap 4, was 3).
    img_l3: vk::Image,
    mem_l3: vk::DeviceMemory,
    view_l3: vk::ImageView,
    fb_l3: vk::Framebuffer,
    stencil_l3: vk::Image,
    stencil_mem_l3: vk::DeviceMemory,
    stencil_view_l3: vk::ImageView,
    /// F-038 mask target.
    img_m: vk::Image,
    mem_m: vk::DeviceMemory,
    view_m: vk::ImageView,
    fb_m: vk::Framebuffer,
    stencil_m: vk::Image,
    stencil_mem_m: vk::DeviceMemory,
    stencil_view_m: vk::ImageView,
    vert_buf: vk::Buffer,
    vert_mem: vk::DeviceMemory,
    staging_buf: vk::Buffer,
    staging_mem: vk::DeviceMemory,
    cmd_pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    /// F-158 frames-in-flight: the scene submission's fence is no
    /// longer waited at the end of `render_frame`. It is waited at
    /// the START of the next `render_frame` (retire), after the CPU
    /// has built the next command stream -- the host overlaps the
    /// previous GPU frame instead of stalling on it. Host-visible
    /// buffers are shared, so this wait-before-rewrite is what keeps
    /// the pipelining race-free (one scene in flight at a time from
    /// the host's perspective; the GPU queue stays busy).
    frame_in_flight: bool,
    /// F-158: dedicated present-copy command buffer + fence (the
    /// offscreen->swapchain copy submitted by `present_frame`).
    present_cmd: vk::CommandBuffer,
    present_fence: vk::Fence,
    /// A present-copy submission is (or may still be) executing.
    present_in_flight: bool,
    /// Alternating WSI slot (index into
    /// [`Swapchain::image_available`]).
    present_slot: usize,
    /// Consecutive WSI present failures (disabled at 3, mirroring
    /// the GL EGL window-surface policy): afterwards present falls
    /// back to the copy path permanently for this surface.
    wsi_failures: u32,
    /// F-158: live swapchain when a native window is attached.
    swapchain: Option<Swapchain>,
    /// Per-frame allocations retired together with the scene fence
    /// of the frame that created them (previously destroyed right
    /// after the immediate fence wait).
    pending_custom: Vec<(vk::Buffer, vk::DeviceMemory)>,
    pending_custom_pool: Option<vk::DescriptorPool>,
    pending_surface_pool: Option<vk::DescriptorPool>,
    /// Per-frame lit-glass fluence images + views (destroyed at retire).
    pending_lit_images: Vec<(vk::Image, vk::DeviceMemory, vk::ImageView)>,
    /// Per-frame fluence staging buffers (destroyed at retire).
    pending_lit_staging: Vec<(vk::Buffer, vk::DeviceMemory)>,
    /// Glyph atlas texture (SAMPLED | TRANSFER_DST), written from the CPU
    /// atlas each frame for dirty glyph rects.
    atlas_img: vk::Image,
    atlas_mem: vk::DeviceMemory,
    atlas_view: vk::ImageView,
    atlas_staging: vk::Buffer,
    atlas_staging_mem: vk::DeviceMemory,
    /// Per-handle GPU mirror of the global image store.
    image_cache: HashMap<u64, CachedImage>,
    /// F-086 (#62): shared atlas texture for non-MipMap images.
    image_atlas: Option<AtlasTex>,
    /// Staging buffers for this frame's atlas pack uploads.
    pending_atlas_staging: Vec<(vk::Buffer, vk::DeviceMemory)>,
    /// Total pixel bytes resident in `image_cache`.
    image_bytes: usize,
    /// Staging buffers allocated for this frame's new image textures. They
    /// are destroyed after the fence wait (the GPU copy is complete then).
    pending_image_staging: Vec<(vk::Buffer, vk::DeviceMemory, u64)>,
    last_pixels: Vec<u8>,
    /// V2: readback already published for the in-flight frame by
    /// `finish_pending`; `retire_previous` adopts it instead of mapping
    /// and copying the staging buffer a second time.
    pending_pixels: std::cell::RefCell<Option<Vec<u8>>>,
    /// WP-22: assembly (pre-scan/rewrite) time of the last
    /// `render_frame` call, and fence-wait + readback time of the
    /// last `finish_pending` (Cell: measured from `&self`).
    pub(crate) last_assemble_us: u64,
    pub(crate) last_readback_us: std::cell::Cell<u64>,
    /// Tracked image layouts, PERSISTED across frames (not reset per frame:
    /// after frame N the target is COLOR_ATTACHMENT and A is SHADER_READ,
    /// and frame N+1 must transition from those, not from UNDEFINED --
    /// otherwise the first barrier drops a real layout dependency).
    lt: vk::ImageLayout,
    la: vk::ImageLayout,
    lb: vk::ImageLayout,
    /// Tracked glyph-atlas layout (persisted across frames, like lt/la/lb).
    latlas: vk::ImageLayout,
    /// Colour glyph atlas (straight RGBA), uploaded like `atlas_img`.
    color_atlas_img: vk::Image,
    color_atlas_mem: vk::DeviceMemory,
    color_atlas_view: vk::ImageView,
    /// Tracked colour-atlas layout.
    lcolor_atlas: vk::ImageLayout,
    /// Tracked stencil layouts for the T/A/B targets.
    lst: vk::ImageLayout,
    lsa: vk::ImageLayout,
    lsb: vk::ImageLayout,
    /// Tracked layouts for layer/mask targets (F-038).
    ll0: vk::ImageLayout,
    ll1: vk::ImageLayout,
    ll2: vk::ImageLayout,
    ll3: vk::ImageLayout,
    lm: vk::ImageLayout,
    lsl0: vk::ImageLayout,
    lsl1: vk::ImageLayout,
    lsl2: vk::ImageLayout,
    lsl3: vk::ImageLayout,
    lsm: vk::ImageLayout,
}

impl VkFrame {
    /// Build every frame resource. Shader compile is pure CPU (naga), so a
    /// typo fails here with a message instead of a validation trap.
    pub fn build(ctx: &VkContext, width: u32, height: u32) -> Result<Self, VulkanError> {
        let device = ctx.device().clone();
        let (w, h) = (width.max(1), height.max(1));

        // SPIR-V target follows the device (wgpu's mapping); the (1,0)
        // default segfaults some drivers at pipeline creation. The actual
        // compile happens in [`Pipes::build`] below.
        let lang_version = match ctx.api_version() {
            v if v < ash::vk::API_VERSION_1_1 => (1, 0),
            v if v < ash::vk::API_VERSION_1_2 => (1, 3),
            v if v < ash::vk::API_VERSION_1_3 => (1, 5),
            _ => (1, 6),
        };

        // Destroy partially created objects if a later step fails; disarmed
        // once `Self` owns everything.
        let mut cleanup = Cleanup::new(&device);
        // SAFETY: from here on every ash call runs on a live device with
        // locally-built infos that outlive each call; objects are destroyed
        // in Drop in reverse order.
        unsafe {
            // One attachment, LOAD (callers transition explicitly), STORE.
            // NOTE: `samples` has no valid Default (empty flags = 0 samples
            // is illegal and crashes drivers without validation layers).
            let attach = vk::AttachmentDescription::default()
                .format(FMT)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            let color_ref = vk::AttachmentReference::default()
                .attachment(0)
                .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            // Clip masks live in a D24S8 attachment. Stencil is loaded and
            // stored so nested clip levels accumulate across the per-segment
            // render passes; depth is unused (DONT_CARE).
            let stencil_attach = vk::AttachmentDescription::default()
                .format(vk::Format::D24_UNORM_S8_UINT)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::DONT_CARE)
                .store_op(vk::AttachmentStoreOp::DONT_CARE)
                .stencil_load_op(vk::AttachmentLoadOp::LOAD)
                .stencil_store_op(vk::AttachmentStoreOp::STORE)
                .initial_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
                .final_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
            let stencil_ref = vk::AttachmentReference::default()
                .attachment(1)
                .layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
            let subpass = vk::SubpassDescription::default()
                .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                .color_attachments(std::slice::from_ref(&color_ref))
                .depth_stencil_attachment(&stencil_ref);
            let render_pass = device
                .create_render_pass(
                    &vk::RenderPassCreateInfo::default()
                        .attachments(&[attach, stencil_attach])
                        .subpasses(std::slice::from_ref(&subpass)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("render_pass: {e}")))?;
            cleanup.defer(move |d| d.destroy_render_pass(render_pass, None));
            // 16F single-attachment pass for pyramid downsample levels.
            let attach16 = vk::AttachmentDescription::default()
                .format(vk::Format::R16G16B16A16_SFLOAT)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::LOAD)
                .store_op(vk::AttachmentStoreOp::STORE)
                .initial_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .final_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            let color16_ref = vk::AttachmentReference::default()
                .attachment(0)
                .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
            let subpass16 = vk::SubpassDescription::default()
                .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                .color_attachments(std::slice::from_ref(&color16_ref));
            let render_pass16 = device
                .create_render_pass(
                    &vk::RenderPassCreateInfo::default()
                        .attachments(std::slice::from_ref(&attach16))
                        .subpasses(std::slice::from_ref(&subpass16)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("render_pass16: {e}")))?;
            cleanup.defer(move |d| d.destroy_render_pass(render_pass16, None));

            // Images + views + framebuffers (T/A/B + layer0/layer1/mask).
            let mut imgs = Vec::with_capacity(8);
            for _ in 0..8 {
                let (img, mem) = ctx.create_image(w, h)?;
                cleanup.defer_image(img, mem);
                let view = device
                    .create_image_view(
                        &vk::ImageViewCreateInfo::default()
                            .image(img)
                            .view_type(vk::ImageViewType::TYPE_2D)
                            .format(FMT)
                            .subresource_range(vk::ImageSubresourceRange {
                                aspect_mask: vk::ImageAspectFlags::COLOR,
                                base_mip_level: 0,
                                level_count: 1,
                                base_array_layer: 0,
                                layer_count: 1,
                            }),
                        None,
                    )
                    .map_err(|e| VulkanError::Other(format!("image_view: {e}")))?;
                cleanup.defer(move |d| d.destroy_image_view(view, None));
                let (stencil, stencil_mem) = ctx.create_stencil_image(w, h)?;
                cleanup.defer_image(stencil, stencil_mem);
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
                    .map_err(|e| VulkanError::Other(format!("stencil_view: {e}")))?;
                cleanup.defer(move |d| d.destroy_image_view(stencil_view, None));
                let fb = device
                    .create_framebuffer(
                        &vk::FramebufferCreateInfo::default()
                            .render_pass(render_pass)
                            .attachments(&[view, stencil_view])
                            .width(w)
                            .height(h)
                            .layers(1),
                        None,
                    )
                    .map_err(|e| VulkanError::Other(format!("framebuffer: {e}")))?;
                cleanup.defer(move |d| d.destroy_framebuffer(fb, None));
                imgs.push((img, mem, view, fb, stencil, stencil_mem, stencil_view));
            }
            let [(img_t, mem_t, view_t, fb_t, stencil_t, stencil_mem_t, stencil_view_t), (img_a, mem_a, view_a, fb_a, stencil_a, stencil_mem_a, stencil_view_a), (img_b, mem_b, view_b, fb_b, stencil_b, stencil_mem_b, stencil_view_b), (img_l0, mem_l0, view_l0, fb_l0, stencil_l0, stencil_mem_l0, stencil_view_l0), (img_l1, mem_l1, view_l1, fb_l1, stencil_l1, stencil_mem_l1, stencil_view_l1), (img_l2, mem_l2, view_l2, fb_l2, stencil_l2, stencil_mem_l2, stencil_view_l2), (img_l3, mem_l3, view_l3, fb_l3, stencil_l3, stencil_mem_l3, stencil_view_l3), (img_m, mem_m, view_m, fb_m, stencil_m, stencil_mem_m, stencil_view_m)] =
                imgs.try_into()
                    .map_err(|_| VulkanError::Other("image vec".to_string()))?;

            // F-119: backdrop cache entries are created lazily by
            // `glass_cache_ensure` (record.rs), byte-budgeted.

            // Glyph atlas: SAMPLED | TRANSFER_DST (reuses the shared image
            // helper, whose extra COLOR_ATTACHMENT/TRANSFER_SRC flags are
            // harmless unused bits for a texture that never renders to).
            let (atlas_img, atlas_mem) = ctx.create_image(2048, 2048)?;
            cleanup.defer_image(atlas_img, atlas_mem);
            let atlas_view = device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(atlas_img)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(FMT)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        }),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("atlas_view: {e}")))?;
            cleanup.defer(move |d| d.destroy_image_view(atlas_view, None));
            let (color_atlas_img, color_atlas_mem) = ctx.create_image(2048, 2048)?;
            cleanup.defer_image(color_atlas_img, color_atlas_mem);
            let color_atlas_view = device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(color_atlas_img)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(FMT)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        }),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("color_atlas_view: {e}")))?;
            cleanup.defer(move |d| d.destroy_image_view(color_atlas_view, None));
            // Host-visible staging for dirty-glyph uploads; oversize rects
            // are split into row slabs by `upload_atlas`.
            let host_flags =
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let (atlas_staging, atlas_staging_mem) = ctx.create_buffer(
                ATLAS_STAGING_BYTES as u64,
                vk::BufferUsageFlags::TRANSFER_SRC,
                host_flags,
            )?;
            cleanup.defer_buffer(atlas_staging, atlas_staging_mem);

            let desc = Desc::build(
                &device,
                ctx,
                view_a,
                view_b,
                atlas_view,
                color_atlas_view,
                view_l0,
                view_l1,
                view_l2,
                view_l3,
            )?;
            let desc_for_cleanup = desc;
            cleanup.defer(move |d| desc_for_cleanup.destroy(d));
            let pipes = Pipes::build(
                &device,
                ctx.pipeline_cache(),
                lang_version,
                render_pass,
                render_pass16,
                desc.set_layout,
                desc.lit_set_layout,
                desc.phys_set_layout,
                desc.down_set_layout,
                desc.color_set_layout,
                desc.text_set_layout,
                desc.image_set_layout,
                desc.blit_set_layout,
                desc.sep_set_layout,
            )?;
            let pipes_for_cleanup = pipes;
            cleanup.defer(move |d| pipes_for_cleanup.destroy(d));

            // Fixed 1 MiB host-visible vertex staging + tight readback buffer.
            let (vert_buf, vert_mem) = ctx.create_buffer(
                MAX_VERT_BYTES as u64,
                vk::BufferUsageFlags::VERTEX_BUFFER,
                host_flags,
            )?;
            cleanup.defer_buffer(vert_buf, vert_mem);
            let frame_bytes = (w as usize)
                .checked_mul(h as usize)
                .and_then(|px| px.checked_mul(4))
                .ok_or_else(|| VulkanError::Other("frame extent overflow".to_string()))?;
            let (staging_buf, staging_mem) =
                ctx.create_readback_buffer(frame_bytes as u64, vk::BufferUsageFlags::TRANSFER_DST)?;
            cleanup.defer_buffer(staging_buf, staging_mem);

            let cmd_pool = device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default()
                        .queue_family_index(ctx.queue_family())
                        .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("cmd_pool: {e}")))?;
            cleanup.defer(move |d| d.destroy_command_pool(cmd_pool, None));
            let cmds = device
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::default()
                        .command_pool(cmd_pool)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(2),
                )
                .map_err(|e| VulkanError::Other(format!("alloc_cmd: {e}")))?;
            let (cmd, present_cmd) = (cmds[0], cmds[1]);
            let fence = device
                // SIGNALED: render_frame starts with reset_fences, which the
                // spec only allows on a signaled fence (VUID-01148).
                .create_fence(
                    &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("fence: {e}")))?;
            cleanup.defer(move |d| d.destroy_fence(fence, None));
            let present_fence = device
                .create_fence(
                    &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("present_fence: {e}")))?;
            cleanup.defer(move |d| d.destroy_fence(present_fence, None));

            cleanup.disarm();
            Ok(Self {
                device,
                pipeline_cache: ctx.pipeline_cache(),
                queue: ctx.queue(),
                width: w,
                height: h,
                render_pass,
                render_pass16,
                phys_pyramids: Vec::new(),
                damage_scissor: None,
                desc,
                pipes,
                img_t,
                mem_t,
                view_t,
                fb_t,
                img_a,
                mem_a,
                view_a,
                fb_a,
                img_b,
                mem_b,
                view_b,
                fb_b,
                stencil_t,
                stencil_mem_t,
                stencil_view_t,
                stencil_a,
                stencil_mem_a,
                stencil_view_a,
                stencil_b,
                stencil_mem_b,
                stencil_view_b,
                glass_cache: Vec::new(),
                glass_cache_hits: 0,
                custom_pipes: std::collections::HashMap::new(),
                custom_layout: None,
                surface_pool: Vec::new(),
                layer_pool: Vec::new(),
                layer_pool_sets: Vec::new(),
                sized_pool: Vec::new(),
                sized_in_use: Vec::new(),
                sized_pool_sets: Vec::new(),
                scratch_pool: Vec::new(),
                scratch_in_use: Vec::new(),
                scratch_sets: Vec::new(),
                cur_dims: (width.max(1), height.max(1)),
                cur_origin: (0.0, 0.0),
                img_l0,
                mem_l0,
                view_l0,
                fb_l0,
                stencil_l0,
                stencil_mem_l0,
                stencil_view_l0,
                img_l1,
                mem_l1,
                view_l1,
                fb_l1,
                stencil_l1,
                stencil_mem_l1,
                stencil_view_l1,
                img_l2,
                mem_l2,
                view_l2,
                fb_l2,
                stencil_l2,
                stencil_mem_l2,
                stencil_view_l2,
                img_l3,
                mem_l3,
                view_l3,
                fb_l3,
                stencil_l3,
                stencil_mem_l3,
                stencil_view_l3,
                img_m,
                mem_m,
                view_m,
                fb_m,
                stencil_m,
                stencil_mem_m,
                stencil_view_m,
                vert_buf,
                vert_mem,
                staging_buf,
                staging_mem,
                cmd_pool,
                cmd,
                fence,
                frame_in_flight: false,
                present_cmd,
                present_fence,
                present_in_flight: false,
                present_slot: 0,
                wsi_failures: 0,
                swapchain: None,
                pending_custom: Vec::new(),
                pending_custom_pool: None,
                pending_surface_pool: None,
                pending_lit_images: Vec::new(),
                pending_lit_staging: Vec::new(),
                atlas_img,
                atlas_mem,
                atlas_view,
                color_atlas_img,
                color_atlas_mem,
                color_atlas_view,
                lcolor_atlas: vk::ImageLayout::UNDEFINED,
                atlas_staging,
                atlas_staging_mem,
                image_cache: HashMap::new(),
                image_atlas: None,
                pending_atlas_staging: Vec::new(),
                image_bytes: 0,
                pending_image_staging: Vec::new(),
                last_pixels: vec![0u8; frame_bytes],
                pending_pixels: std::cell::RefCell::new(None),
                last_assemble_us: 0,
                last_readback_us: std::cell::Cell::new(0),
                lt: vk::ImageLayout::UNDEFINED,
                la: vk::ImageLayout::UNDEFINED,
                lb: vk::ImageLayout::UNDEFINED,
                latlas: vk::ImageLayout::UNDEFINED,
                lst: vk::ImageLayout::UNDEFINED,
                lsa: vk::ImageLayout::UNDEFINED,
                lsb: vk::ImageLayout::UNDEFINED,
                ll0: vk::ImageLayout::UNDEFINED,
                ll1: vk::ImageLayout::UNDEFINED,
                ll2: vk::ImageLayout::UNDEFINED,
                ll3: vk::ImageLayout::UNDEFINED,
                lm: vk::ImageLayout::UNDEFINED,
                lsl0: vk::ImageLayout::UNDEFINED,
                lsl1: vk::ImageLayout::UNDEFINED,
                lsl2: vk::ImageLayout::UNDEFINED,
                lsl3: vk::ImageLayout::UNDEFINED,
                lsm: vk::ImageLayout::UNDEFINED,
            })
        }
    }

    /// Full rebuild for a new size (old resources drop after the new build
    /// completes, so a failed rebuild keeps the previous frame working).
    pub fn resize(&mut self, ctx: &VkContext, width: u32, height: u32) -> Result<(), VulkanError> {
        if self.width == width && self.height == height {
            return Ok(());
        }
        let fresh = Self::build(ctx, width, height)?;
        *self = fresh;
        Ok(())
    }

    pub fn take_pixels(&self) -> Vec<u8> {
        self.last_pixels.clone()
    }

    /// F-158 frames-in-flight retire: wait the previous scene fence,
    /// publish its readback (`last_pixels`), and destroy every
    /// per-frame allocation that submission referenced. Called at
    /// the top of `render_frame`, before any host-visible buffer is
    /// rewritten -- this wait is what serializes buffer reuse, while
    /// the CPU work between submissions (command build, tessellation)
    /// overlaps the GPU work submitted last frame.
    pub(crate) fn retire_previous(&mut self, ctx: &VkContext) -> Result<(), VulkanError> {
        if !self.frame_in_flight {
            return Ok(());
        }
        let device = ctx.device();
        // SAFETY: fence belongs to this frame's scene submission;
        // waiting it makes all its writes (incl. the staging copy)
        // host-visible.
        unsafe {
            device
                .wait_for_fences(std::slice::from_ref(&self.fence), true, u64::MAX)
                .map_err(|e| VulkanError::Other(format!("fence_wait(retire): {e}")))?;
        }
        let frame_bytes = (self.width.max(1) as usize)
            .checked_mul(self.height.max(1) as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| VulkanError::Other("frame extent overflow".to_string()))?;
        self.last_pixels = match self.pending_pixels.get_mut().take() {
            Some(px) => px,
            None => ctx.read_mapped(self.staging_mem, frame_bytes)?,
        };
        // Only clear the in-flight flag once the readback succeeded, so a
        // failed readback still retries and retires the pending resources.
        self.frame_in_flight = false;
        // SAFETY: the GPU is done with every staging/custom buffer
        // recorded by the retired submission.
        unsafe {
            for (buf, mem, _) in self.pending_image_staging.drain(..) {
                device.destroy_buffer(buf, None);
                device.free_memory(mem, None);
            }
            for (buf, mem) in self.pending_atlas_staging.drain(..) {
                device.destroy_buffer(buf, None);
                device.free_memory(mem, None);
            }
            for (buf, mem) in self.pending_custom.drain(..) {
                device.destroy_buffer(buf, None);
                device.free_memory(mem, None);
            }
            if let Some(pool) = self.pending_custom_pool.take() {
                device.destroy_descriptor_pool(pool, None);
            }
            if let Some(pool) = self.pending_surface_pool.take() {
                device.destroy_descriptor_pool(pool, None);
            }
            for (buf, mem) in self.pending_lit_staging.drain(..) {
                device.destroy_buffer(buf, None);
                device.free_memory(mem, None);
            }
            for (img, mem, view) in self.pending_lit_images.drain(..) {
                device.destroy_image_view(view, None);
                device.destroy_image(img, None);
                device.free_memory(mem, None);
            }
        }
        Ok(())
    }

    /// Read back the in-flight (or last submitted) frame on demand:
    /// waits the scene fence, then maps the staging buffer. Used by
    /// the `&self` copy/screenshot paths, which must observe the
    /// frame that was just submitted even though `render_frame`
    /// returned without waiting. Returns `None` when nothing is in
    /// flight (callers fall back to the retired `last_pixels`).
    /// Does not retire: destruction stays with `retire_previous`
    /// (needs `&mut`), and a second wait on a signaled fence is a
    /// no-op.
    pub(crate) fn finish_pending(&self, ctx: &VkContext) -> Option<Vec<u8>> {
        if !self.frame_in_flight {
            return None;
        }
        if let Some(px) = self.pending_pixels.borrow().as_ref() {
            return Some(px.clone());
        }
        let t0 = std::time::Instant::now();
        let result = (|| {
            let device = ctx.device();
            // SAFETY: same fence contract as `retire_previous`.
            unsafe {
                device
                    .wait_for_fences(std::slice::from_ref(&self.fence), true, u64::MAX)
                    .ok()?;
            }
            let frame_bytes = (self.width.max(1) as usize)
                .checked_mul(self.height.max(1) as usize)
                .and_then(|px| px.checked_mul(4))?;
            let px = ctx.read_mapped(self.staging_mem, frame_bytes).ok()?;
            *self.pending_pixels.borrow_mut() = Some(px);
            self.pending_pixels.borrow().as_ref().cloned()
        })();
        self.last_readback_us
            .set(t0.elapsed().as_nanos().div_ceil(1000) as u64);
        result
    }
}
