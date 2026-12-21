//! Descriptor subsystem for the Vulkan pipe: sampler, set layouts, pool,
//! sets, and the dynamic uniform slot buffers they bind.
//!
//! Child of [`super`]: owns everything the Kawase/composite/color passes
//! sample or read through descriptors. Per-pass/per-op values live in
//! dynamic slots (a shared buffer cannot work -- every pass would read the
//! last write at submit time). Grows via [`Desc::ensure_slots`].

use ash::vk;

use super::align_up;
use super::cleanup::Cleanup;
use crate::context::VkContext;
use crate::VulkanError;

/// Physical slab uniform size (`PhysU` in `PHYS_FRAG_WGSL`):
/// 9 vec4 header/slab fields + 64 sphere lights (2 vec4 each).
pub(crate) const PHYS_UNIFORM_SIZE: u32 = 9 * 16 + 64 * 32;

/// Owned descriptor state. Destroyed by [`super::VkFrame`] in strict
/// reverse-creation order (pool before layouts; buffers before the pool
/// whose sets reference them -- order preserved from the inline version).
#[derive(Clone, Copy)]
pub(crate) struct Desc {
    pub sampler: vk::Sampler,
    /// F-010: NEAREST twin of `sampler`, bound per image by `filter_method`.
    pub sampler_nearest: vk::Sampler,
    /// F-072: trilinear mipmap twin for `ImageFilter::MipMap` draws.
    pub sampler_mipmap: vk::Sampler,
    pub set_layout: vk::DescriptorSetLayout,
    /// Lit-glass composite layout: dynamic uniform (144B), backdrop
    /// image, sampler, and the fluence grid at binding 3.
    pub lit_set_layout: vk::DescriptorSetLayout,
    /// Per-frame pool for lit-glass descriptor sets (reset each frame
    /// after the previous submission has retired).
    pub lit_pool: vk::DescriptorPool,
    /// Physical slab layout: dynamic uniform (2192B), backdrop (1),
    /// pyramid (2), fluence (3), sampler (4).
    pub phys_set_layout: vk::DescriptorSetLayout,
    /// Pyramid downsample layout: sampled image (0) + sampler (1).
    pub down_set_layout: vk::DescriptorSetLayout,
    /// Per-frame pool for physical/downsample sets (reset like lit_pool).
    pub phys_pool: vk::DescriptorPool,
    pub phys_buf: vk::Buffer,
    pub phys_mem: vk::DeviceMemory,
    pub phys_stride: u32,
    pub color_set_layout: vk::DescriptorSetLayout,
    pub text_set_layout: vk::DescriptorSetLayout,
    /// Image-paint layout: projection uniform + sampled RGBA image + sampler.
    /// One set is allocated per cached image texture (the descriptor points at
    /// a specific view, so a single shared set cannot be updated per draw).
    pub image_set_layout: vk::DescriptorSetLayout,
    pub pool: vk::DescriptorPool,
    /// Dedicated pool for per-image sets; `FREE_DESCRIPTOR_SET` lets the
    /// texture cache return sets when it evicts an entry.
    pub image_pool: vk::DescriptorPool,
    /// F-038 layer-composite layouts/sets (updated per composite).
    pub blit_set_layout: vk::DescriptorSetLayout,
    pub sep_set_layout: vk::DescriptorSetLayout,
    pub blit_pool: vk::DescriptorPool,
    pub blit_set: vk::DescriptorSet,
    pub sep_set: vk::DescriptorSet,
    /// Dedicated mask-style set (F-107): never rewritten by the
    /// composite path, so its bindings stay valid for the style
    /// draw recorded before the composite rewrites sep_set.
    pub style_set: vk::DescriptorSet,
    /// F-038 composite push uniforms (dynamic slots, 16B stride-aligned).
    pub blit_ub: vk::Buffer,
    pub blit_mem: vk::DeviceMemory,
    pub blit_stride: u32,
    /// Number of composite layers the blit uniform buffer can hold.
    /// Each composite uses two slots: `2*i` for the composite push
    /// constants and `2*i+1` for the mask-style pass, so more than 64
    /// composites in one frame grow the buffer instead of colliding.
    pub blit_cap: usize,
    pub set_a: vk::DescriptorSet,
    pub set_b: vk::DescriptorSet,
    pub set_c: vk::DescriptorSet,
    /// F-038 Kawase sets bound to the layer targets (blur samples them).
    pub set_l0k: vk::DescriptorSet,
    pub set_l1k: vk::DescriptorSet,
    pub set_l2k: vk::DescriptorSet,
    pub set_l3k: vk::DescriptorSet,
    pub set_p: vk::DescriptorSet,
    pub set_t: vk::DescriptorSet,
    /// Colour-glyph twin of `set_t` bound to the RGBA colour atlas.
    pub set_t_color: vk::DescriptorSet,
    pub kawase_buf: vk::Buffer,
    pub kawase_mem: vk::DeviceMemory,
    pub kawase_stride: u32,
    /// Operation capacity of the Kawase (x7 slots) + composite slot buffers.
    pub slot_cap: usize,
    pub comp_buf: vk::Buffer,
    pub comp_mem: vk::DeviceMemory,
    pub comp_stride: u32,
    pub proj_buf: vk::Buffer,
    pub proj_mem: vk::DeviceMemory,
}

impl Desc {
    /// Destroy every owned object. Caller guarantees the device is idle
    /// and nothing references these handles any more.
    pub(crate) unsafe fn destroy(&self, d: &ash::Device) {
        // SAFETY: all handles are owned by this Desc on `d`; caller
        // guarantees no in-flight work references them.
        unsafe {
            d.destroy_buffer(self.blit_ub, None);
            d.free_memory(self.blit_mem, None);
            d.destroy_buffer(self.kawase_buf, None);
            d.free_memory(self.kawase_mem, None);
            d.destroy_buffer(self.comp_buf, None);
            d.free_memory(self.comp_mem, None);
            d.destroy_buffer(self.phys_buf, None);
            d.free_memory(self.phys_mem, None);
            d.destroy_buffer(self.proj_buf, None);
            d.free_memory(self.proj_mem, None);
            d.destroy_descriptor_pool(self.image_pool, None);
            d.destroy_descriptor_pool(self.blit_pool, None);
            d.destroy_descriptor_pool(self.phys_pool, None);
            d.destroy_descriptor_pool(self.lit_pool, None);
            d.destroy_descriptor_pool(self.pool, None);
            d.destroy_descriptor_set_layout(self.lit_set_layout, None);
            d.destroy_descriptor_set_layout(self.down_set_layout, None);
            d.destroy_descriptor_set_layout(self.phys_set_layout, None);
            d.destroy_descriptor_set_layout(self.blit_set_layout, None);
            d.destroy_descriptor_set_layout(self.sep_set_layout, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
            d.destroy_descriptor_set_layout(self.color_set_layout, None);
            d.destroy_descriptor_set_layout(self.text_set_layout, None);
            d.destroy_descriptor_set_layout(self.image_set_layout, None);
            d.destroy_sampler(self.sampler, None);
            d.destroy_sampler(self.sampler_nearest, None);
            d.destroy_sampler(self.sampler_mipmap, None);
        }
    }

    /// Build sampler, layouts, pool, four sets, and all uniform buffers,
    /// and write the initial bindings. `view_a`/`view_b` are the Kawase
    /// ping-pong sources (kept alive by the caller).
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        device: &ash::Device,
        ctx: &VkContext,
        view_a: vk::ImageView,
        view_b: vk::ImageView,
        atlas_view: vk::ImageView,
        color_atlas_view: vk::ImageView,
        view_l0: vk::ImageView,
        view_l1: vk::ImageView,
        view_l2: vk::ImageView,
        view_l3: vk::ImageView,
    ) -> Result<Self, VulkanError> {
        let mut cleanup = Cleanup::new(device);
        // SAFETY: every ash call runs on a live device with locally-built
        // infos that outlive each call (same contract as the frame build).
        unsafe {
            let sampler = device
                .create_sampler(
                    &vk::SamplerCreateInfo::default()
                        .mag_filter(vk::Filter::LINEAR)
                        .min_filter(vk::Filter::LINEAR)
                        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
                        .max_lod(0.0),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("sampler: {e}")))?;
            cleanup.defer(move |d| d.destroy_sampler(sampler, None));
            let sampler_nearest = device
                .create_sampler(
                    &vk::SamplerCreateInfo::default()
                        .mag_filter(vk::Filter::NEAREST)
                        .min_filter(vk::Filter::NEAREST)
                        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
                        .max_lod(0.0),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("sampler_nearest: {e}")))?;
            cleanup.defer(move |d| d.destroy_sampler(sampler_nearest, None));
            let sampler_mipmap = device
                .create_sampler(
                    &vk::SamplerCreateInfo::default()
                        .mag_filter(vk::Filter::LINEAR)
                        .min_filter(vk::Filter::LINEAR)
                        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
                        .max_lod(100.0),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("sampler_mipmap: {e}")))?;
            cleanup.defer(move |d| d.destroy_sampler(sampler_mipmap, None));

            // Set layout shared by Kawase + composite: a dynamic uniform slot
            // (per-pass/per-op values), a sampled image, and a separate
            // sampler (naga's GLSL frontend has no combined `sampler2D`
            // uniforms).
            let set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                    ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("set_layout: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_set_layout(set_layout, None));
            // Lit-glass composite layout: same dynamic uniform/image/sampler
            // bindings as `set_layout`, plus the fluence texture at binding 3.
            let lit_set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(3)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                    ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("lit_set_layout: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_set_layout(lit_set_layout, None));
            // Physical slab layout: dynamic uniform + backdrop + pyramid
            // + fluence sampled images + sampler (5 bindings).
            let phys_set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(3)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(4)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                    ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("phys_set_layout: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_set_layout(phys_set_layout, None));
            // Pyramid downsample layout: source sampled image + sampler.
            let down_set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(0)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                    ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("down_set_layout: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_set_layout(down_set_layout, None));
            // Color set layout: one static projection uniform (vertex stage).
            let color_set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::VERTEX),
                    ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("color_set_layout: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_set_layout(color_set_layout, None));
            // Text set layout: projection uniform (vertex stage) + sampled
            // glyph atlas + sampler (fragment stage).  The text vertex shader
            // (`COLOR_VERT_WGSL`) reads projection at group(0)/binding(0);
            // the text fragment shader (`TEXT_FRAG_WGSL`) samples at
            // bindings 2 and 3.
            let text_set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::VERTEX),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(3)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                    ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("text_set_layout: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_set_layout(text_set_layout, None));
            // Image set layout: the color vertex shader reads the projection
            // uniform at binding 0; the image fragment shader samples at
            // bindings 1 and 2.
            let image_set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::VERTEX),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                    ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("image_set_layout: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_set_layout(image_set_layout, None));
            // F-038 blit layouts: layer tex + aux tex + sampler (PD blit);
            // sep adds a third sampled image (mask) for separable modes.
            let blit_set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(3)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                    ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("blit_set_layout: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_set_layout(blit_set_layout, None));
            let sep_set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&[
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(3)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                        vk::DescriptorSetLayoutBinding::default()
                            .binding(4)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .descriptor_count(1)
                            .stage_flags(vk::ShaderStageFlags::FRAGMENT),
                    ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("sep_set_layout: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_set_layout(sep_set_layout, None));
            let pool = device
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        // Audit: was max_sets(9) -- headroom for pass
                        // growth (Kawase chains, style/mask sets)
                        // without exhausting the pool mid-frame.
                        .max_sets(32)
                        .pool_sizes(&[
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
                                descriptor_count: 24,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::UNIFORM_BUFFER,
                                descriptor_count: 8,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLED_IMAGE,
                                descriptor_count: 32,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLER,
                                descriptor_count: 24,
                            },
                        ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("desc_pool: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_pool(pool, None));
            // The image texture cache is bounded by the global store budget,
            // so one set per resident image fits this pool.
            // F-010: two sets per cached texture (LINEAR + NEAREST).
            let image_sets = (bitras_core::image_store::MAX_STORE_ENTRIES * 2) as u32;
            let image_pool = device
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(image_sets)
                        .flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET)
                        .pool_sizes(&[
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::UNIFORM_BUFFER,
                                descriptor_count: image_sets,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLED_IMAGE,
                                descriptor_count: image_sets,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLER,
                                descriptor_count: image_sets,
                            },
                        ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("image_pool: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_pool(image_pool, None));
            let sets = device
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(pool)
                        .set_layouts(&[
                            set_layout,
                            set_layout,
                            set_layout,
                            color_set_layout,
                            text_set_layout,
                            set_layout,
                            set_layout,
                            set_layout,
                            set_layout,
                            text_set_layout,
                        ]),
                )
                .map_err(|e| VulkanError::Other(format!("alloc_sets: {e}")))?;

            // F-038: one blit set + one sep set, rewritten per composite
            // via vkUpdateDescriptorSets (single sequential submission).
            let blit_pool = device
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(3)
                        .pool_sizes(&[
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
                                descriptor_count: 3,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLED_IMAGE,
                                descriptor_count: 8,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLER,
                                descriptor_count: 3,
                            },
                        ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("blit_pool: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_pool(blit_pool, None));
            let blit_sets = device
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(blit_pool)
                        .set_layouts(&[blit_set_layout, sep_set_layout, sep_set_layout]),
                )
                .map_err(|e| VulkanError::Other(format!("blit_sets: {e}")))?;
            let (blit_set, sep_set, style_set) = (blit_sets[0], blit_sets[1], blit_sets[2]);
            let blit_stride = align_up(272, ctx.min_ubo_align().max(1));
            // 128 slots: composites use 0..63, mask-style passes
            // (F-107) use 64..127 so their UBO writes cannot be
            // overwritten by the composite's slot write (all host
            // writes land before submit; draws read final memory).
            let (blit_ub, blit_mem) = ctx.create_buffer(
                (blit_stride as u64) * 128,
                vk::BufferUsageFlags::UNIFORM_BUFFER,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            )?;
            cleanup.defer_buffer(blit_ub, blit_mem);
            {
                let img_write = |set: vk::DescriptorSet, binding: u32, view: vk::ImageView| {
                    let info = vk::DescriptorImageInfo::default()
                        .image_view(view)
                        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                    device.update_descriptor_sets(
                        &[vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(binding)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .image_info(std::slice::from_ref(&info))],
                        &[],
                    );
                };
                let smp_write = |set: vk::DescriptorSet, binding: u32| {
                    let info = vk::DescriptorImageInfo::default()
                        .sampler(sampler)
                        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                    device.update_descriptor_sets(
                        &[vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(binding)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .image_info(std::slice::from_ref(&info))],
                        &[],
                    );
                };
                img_write(blit_set, 1, view_a);
                img_write(blit_set, 2, view_a);
                smp_write(blit_set, 3);
                img_write(sep_set, 1, view_a);
                img_write(sep_set, 2, view_a);
                img_write(sep_set, 3, view_a);
                smp_write(sep_set, 4);
                img_write(style_set, 1, view_a);
                img_write(style_set, 2, view_a);
                img_write(style_set, 3, view_a);
                smp_write(style_set, 4);
                // Dynamic-uniform bindings (slots written per composite).
                for set in [blit_set, sep_set, style_set] {
                    let buf_info = vk::DescriptorBufferInfo::default()
                        .buffer(blit_ub)
                        .offset(0)
                        .range(176);
                    device.update_descriptor_sets(
                        &[vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                            .buffer_info(std::slice::from_ref(&buf_info))],
                        &[],
                    );
                }
            }

            // Dynamic slot strides honored against the device minimum.
            let min_align = ctx.min_ubo_align().max(1);
            let kawase_stride = align_up(16, min_align);
            // Per-op capacity: 7 Kawase slots (6 schedule + parity) each.
            let slot_cap = 4usize;
            // 144B stride holds the lit-glass uniform (the legacy 80B
            // composite descriptor range stays 80; only the stride grows).
            let comp_stride = align_up(144, min_align);
            let host_flags =
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let ubo_usage = vk::BufferUsageFlags::UNIFORM_BUFFER;
            let (kawase_buf, kawase_mem) = ctx.create_buffer(
                (kawase_stride as u64) * (7 * slot_cap as u32) as u64,
                ubo_usage,
                host_flags,
            )?;
            cleanup.defer_buffer(kawase_buf, kawase_mem);
            let (comp_buf, comp_mem) = ctx.create_buffer(
                (comp_stride as u64) * (slot_cap as u64),
                ubo_usage,
                host_flags,
            )?;
            cleanup.defer_buffer(comp_buf, comp_mem);
            let phys_stride = align_up(PHYS_UNIFORM_SIZE, min_align);
            let (phys_buf, phys_mem) = ctx.create_buffer(
                (phys_stride as u64) * (slot_cap as u64),
                ubo_usage,
                host_flags,
            )?;
            cleanup.defer_buffer(phys_buf, phys_mem);
            let phys_pool = device
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(1024)
                        .pool_sizes(&[
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
                                descriptor_count: 512,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLED_IMAGE,
                                descriptor_count: 2048,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLER,
                                descriptor_count: 1024,
                            },
                        ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("phys_pool: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_pool(phys_pool, None));
            let (proj_buf, proj_mem) = ctx.create_buffer(64, ubo_usage, host_flags)?;
            cleanup.defer_buffer(proj_buf, proj_mem);
            let lit_pool = device
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(256)
                        .pool_sizes(&[
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
                                descriptor_count: 256,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLED_IMAGE,
                                descriptor_count: 512,
                            },
                            vk::DescriptorPoolSize {
                                ty: vk::DescriptorType::SAMPLER,
                                descriptor_count: 256,
                            },
                        ]),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("lit_pool: {e}")))?;
            cleanup.defer(move |d| d.destroy_descriptor_pool(lit_pool, None));

            // Bind (buffer, range, view) triples into the four sets.
            let write_tex_set =
                |set: vk::DescriptorSet, ubuf: vk::Buffer, range: u64, view: vk::ImageView| {
                    let buf_info = vk::DescriptorBufferInfo::default()
                        .buffer(ubuf)
                        .offset(0)
                        .range(range);
                    let img_info = vk::DescriptorImageInfo::default()
                        .image_view(view)
                        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                    let smp_info = vk::DescriptorImageInfo::default()
                        .sampler(sampler)
                        .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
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
                                .image_info(std::slice::from_ref(&img_info)),
                            vk::WriteDescriptorSet::default()
                                .dst_set(set)
                                .dst_binding(2)
                                .descriptor_type(vk::DescriptorType::SAMPLER)
                                .image_info(std::slice::from_ref(&smp_info)),
                        ],
                        &[],
                    );
                };
            write_tex_set(sets[0], kawase_buf, 16, view_a);
            write_tex_set(sets[1], kawase_buf, 16, view_b);
            write_tex_set(sets[2], comp_buf, 80, view_a);
            write_tex_set(sets[5], kawase_buf, 16, view_l0);
            write_tex_set(sets[6], kawase_buf, 16, view_l1);
            write_tex_set(sets[7], kawase_buf, 16, view_l2);
            write_tex_set(sets[8], kawase_buf, 16, view_l3);
            {
                let buf_info = vk::DescriptorBufferInfo::default()
                    .buffer(proj_buf)
                    .offset(0)
                    .range(64);
                device.update_descriptor_sets(
                    &[vk::WriteDescriptorSet::default()
                        .dst_set(sets[3])
                        .dst_binding(0)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                        .buffer_info(std::slice::from_ref(&buf_info))],
                    &[],
                );
            }
            // Text set: projection uniform (binding 0) + atlas sampled image
            // (binding 2) + sampler (binding 3).
            {
                let buf_info = vk::DescriptorBufferInfo::default()
                    .buffer(proj_buf)
                    .offset(0)
                    .range(64);
                let img_info = vk::DescriptorImageInfo::default()
                    .image_view(atlas_view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                let smp_info = vk::DescriptorImageInfo::default()
                    .sampler(sampler)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                device.update_descriptor_sets(
                    &[
                        vk::WriteDescriptorSet::default()
                            .dst_set(sets[4])
                            .dst_binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                            .buffer_info(std::slice::from_ref(&buf_info)),
                        vk::WriteDescriptorSet::default()
                            .dst_set(sets[4])
                            .dst_binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .image_info(std::slice::from_ref(&img_info)),
                        vk::WriteDescriptorSet::default()
                            .dst_set(sets[4])
                            .dst_binding(3)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .image_info(std::slice::from_ref(&smp_info)),
                    ],
                    &[],
                );
            }
            // Colour text set: same bindings, colour atlas view.
            {
                let buf_info = vk::DescriptorBufferInfo::default()
                    .buffer(proj_buf)
                    .offset(0)
                    .range(64);
                let img_info = vk::DescriptorImageInfo::default()
                    .image_view(color_atlas_view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                let smp_info = vk::DescriptorImageInfo::default()
                    .sampler(sampler)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                device.update_descriptor_sets(
                    &[
                        vk::WriteDescriptorSet::default()
                            .dst_set(sets[9])
                            .dst_binding(0)
                            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                            .buffer_info(std::slice::from_ref(&buf_info)),
                        vk::WriteDescriptorSet::default()
                            .dst_set(sets[9])
                            .dst_binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .image_info(std::slice::from_ref(&img_info)),
                        vk::WriteDescriptorSet::default()
                            .dst_set(sets[9])
                            .dst_binding(3)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .image_info(std::slice::from_ref(&smp_info)),
                    ],
                    &[],
                );
            }

            cleanup.disarm();
            Ok(Self {
                blit_set_layout,
                sep_set_layout,
                lit_set_layout,
                blit_pool,
                lit_pool,
                phys_set_layout,
                down_set_layout,
                phys_pool,
                phys_buf,
                phys_mem,
                phys_stride,
                blit_set,
                sep_set,
                style_set,
                blit_ub,
                blit_mem,
                blit_stride,
                blit_cap: 64,
                sampler,
                sampler_nearest,
                sampler_mipmap,
                set_layout,
                color_set_layout,
                text_set_layout,
                image_set_layout,
                pool,
                image_pool,
                set_a: sets[0],
                set_b: sets[1],
                set_c: sets[2],
                set_l0k: sets[5],
                set_l1k: sets[6],
                set_l2k: sets[7],
                set_l3k: sets[8],
                set_p: sets[3],
                set_t: sets[4],
                set_t_color: sets[9],
                kawase_buf,
                kawase_mem,
                kawase_stride,
                slot_cap,
                comp_buf,
                comp_mem,
                comp_stride,
                proj_buf,
                proj_mem,
            })
        }
    }

    /// Allocate + write one Kawase set bound to `view` (same
    /// bindings as the fixed layer sets `set_l0k`..`set_l3k`), for
    /// lazily created extended layer targets beyond slot 3.
    pub fn alloc_kawase_set(
        &self,
        device: &ash::Device,
        view: vk::ImageView,
    ) -> Option<vk::DescriptorSet> {
        // SAFETY: pool/layout/buffer/sampler are live Desc-owned
        // resources; the set is freed implicitly when the pool is
        // destroyed with Desc.
        unsafe {
            let sets = device
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(self.pool)
                        .set_layouts(std::slice::from_ref(&self.set_layout)),
                )
                .ok()?;
            let set = sets[0];
            self.rebind_kawase_set(device, set, view);
            Some(set)
        }
    }

    /// Rewrite a Kawase descriptor set's bindings against the current
    /// `kawase_buf` and `sampler` (unchanged view). Used after
    /// `ensure_slots` grows the uniform buffer so every persistent set
    /// stops pointing at the retired buffer.
    pub fn rebind_kawase_set(
        &self,
        device: &ash::Device,
        set: vk::DescriptorSet,
        view: vk::ImageView,
    ) {
        let buf_info = vk::DescriptorBufferInfo::default()
            .buffer(self.kawase_buf)
            .offset(0)
            .range(16);
        let img_info = vk::DescriptorImageInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        let smp_info = vk::DescriptorImageInfo::default()
            .sampler(self.sampler)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        // SAFETY: sets were allocated from our pool for exactly this shape
        // and the frame is fence-waited between submissions.
        unsafe {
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
                        .image_info(std::slice::from_ref(&img_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(2)
                        .descriptor_type(vk::DescriptorType::SAMPLER)
                        .image_info(std::slice::from_ref(&smp_info)),
                ],
                &[],
            );
        }
    }

    /// Grow the blit push-constant uniform buffer so `need` composite
    /// layers fit (two slots each). Atomic: the replacement is allocated
    /// and bound to the three persistent sets before the old buffer is
    /// destroyed; callers ensure the previous submission has retired.
    pub fn ensure_blit_slots(&mut self, ctx: &VkContext, need: usize) -> Result<(), VulkanError> {
        let need = need.max(1);
        if need <= self.blit_cap {
            return Ok(());
        }
        // Dynamic offsets must fit maxDynamicUniformBufferRange:
        // slot i reads at 2*i*stride with a 176-byte range, so the
        // last slot's end must stay within the device limit.
        let stride = self.blit_stride as u64;
        let last_end = (2 * need as u64).saturating_mul(stride);
        if last_end > u64::from(ctx.max_dynamic_ubo_range) {
            return Err(VulkanError::Other(format!(
                "blit slots {need} exceed maxDynamicUniformBufferRange {}",
                ctx.max_dynamic_ubo_range
            )));
        }
        let slots = (need as u64)
            .checked_mul(2)
            .ok_or_else(|| VulkanError::Other("blit slots overflow".into()))?;
        let bytes = slots
            .checked_mul(self.blit_stride as u64)
            .ok_or_else(|| VulkanError::Other("blit buffer size overflow".into()))?;
        let device = ctx.device();
        let (new_buf, new_mem) = ctx.create_buffer(
            bytes,
            vk::BufferUsageFlags::UNIFORM_BUFFER,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        let buf_info = vk::DescriptorBufferInfo::default()
            .buffer(new_buf)
            .offset(0)
            .range(176);
        for set in [self.blit_set, self.sep_set, self.style_set] {
            // SAFETY: sets live in our pools with a dynamic uniform binding
            // at 0; replacing the buffer keeps the same descriptor type and
            // range while the old frame is already retired.
            unsafe {
                device.update_descriptor_sets(
                    &[vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(0)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                        .buffer_info(std::slice::from_ref(&buf_info))],
                    &[],
                );
            }
        }
        // SAFETY: the caller retired the previous submission; the old
        // buffer is no longer referenced by any pending work.
        unsafe {
            device.destroy_buffer(self.blit_ub, None);
            device.free_memory(self.blit_mem, None);
        }
        self.blit_ub = new_buf;
        self.blit_mem = new_mem;
        self.blit_cap = need;
        Ok(())
    }

    /// Allocate + write one image descriptor set for `view`. The set binds
    /// the shared projection buffer and sampler; only the sampled view is
    /// per-image.
    pub fn alloc_image_set(
        &self,
        device: &ash::Device,
        view: vk::ImageView,
        sampler: vk::Sampler,
    ) -> Result<vk::DescriptorSet, VulkanError> {
        // SAFETY: set layout + pool belong together; the view is live for at
        // least as long as the set (both owned by the frame/cache).
        unsafe {
            let sets = device
                .allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(self.image_pool)
                        .set_layouts(std::slice::from_ref(&self.image_set_layout)),
                )
                .map_err(|e| VulkanError::Other(format!("alloc_image_set: {e}")))?;
            let set = *sets
                .first()
                .ok_or_else(|| VulkanError::Other("alloc_image_set: empty".to_string()))?;
            let buf_info = vk::DescriptorBufferInfo::default()
                .buffer(self.proj_buf)
                .offset(0)
                .range(64);
            let img_info = vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            let smp_info = vk::DescriptorImageInfo::default()
                .sampler(sampler)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            device.update_descriptor_sets(
                &[
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(0)
                        .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                        .buffer_info(std::slice::from_ref(&buf_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(1)
                        .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                        .image_info(std::slice::from_ref(&img_info)),
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(2)
                        .descriptor_type(vk::DescriptorType::SAMPLER)
                        .image_info(std::slice::from_ref(&smp_info)),
                ],
                &[],
            );
            Ok(set)
        }
    }

    /// Return an image set to the pool (cache eviction). The caller must
    /// already have retired every command buffer that referenced it; the
    /// texture cache only evicts while the device is idle between frames.
    pub fn free_image_set(&self, device: &ash::Device, set: vk::DescriptorSet) {
        // SAFETY: pool was created with FREE_DESCRIPTOR_SET and the set came
        // from it. Device is idle (frames fence-wait before returning).
        unsafe {
            let _ = device.free_descriptor_sets(self.image_pool, &[set]);
        }
    }

    /// Grow the per-op slot buffers (Kawase x7 + composite) and rebind their
    /// sets when a frame needs more ops than currently allocated. Rare:
    /// test scenes use <=2 (initial capacity 4). Views come from the frame
    /// (unchanged by growth, only re-referenced).
    /// Atomicity: both replacements are allocated (and may fail) BEFORE any
    /// old object is destroyed, so a failure leaves `self` fully valid.
    pub fn ensure_slots(
        &mut self,
        ctx: &VkContext,
        view_a: vk::ImageView,
        view_b: vk::ImageView,
        need: usize,
    ) -> Result<bool, VulkanError> {
        let need = need.max(1);
        if need <= self.slot_cap {
            return Ok(false);
        }
        let device = ctx.device();
        let host_flags =
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let ubo_usage = vk::BufferUsageFlags::UNIFORM_BUFFER;
        // Allocate replacements first -- nothing is destroyed until both
        // succeed, so `?` here cannot strand dangling handles in `self`.
        let (new_kawase_buf, new_kawase_mem) = ctx.create_buffer(
            (self.kawase_stride as u64) * (7 * need as u32) as u64,
            ubo_usage,
            host_flags,
        )?;
        let (new_comp_buf, new_comp_mem) = ctx.create_buffer(
            (self.comp_stride as u64) * (need as u64),
            ubo_usage,
            host_flags,
        )?;
        let (new_phys_buf, new_phys_mem) = ctx.create_buffer(
            (self.phys_stride as u64) * (need as u64),
            ubo_usage,
            host_flags,
        )?;
        let rebind = |device: &ash::Device,
                      set: vk::DescriptorSet,
                      ubuf: vk::Buffer,
                      range: u64,
                      view: vk::ImageView,
                      sampler: vk::Sampler| {
            let buf_info = vk::DescriptorBufferInfo::default()
                .buffer(ubuf)
                .offset(0)
                .range(range);
            let img_info = vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            let smp_info = vk::DescriptorImageInfo::default()
                .sampler(sampler)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
            // SAFETY: sets were allocated from our pool for exactly this shape.
            unsafe {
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
                            .image_info(std::slice::from_ref(&img_info)),
                        vk::WriteDescriptorSet::default()
                            .dst_set(set)
                            .dst_binding(2)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .image_info(std::slice::from_ref(&smp_info)),
                    ],
                    &[],
                );
            }
        };
        // NOTE: views live in the frame; the caller passes the same views
        // this Desc was built with (resize rebuilds everything).
        rebind(device, self.set_a, new_kawase_buf, 16, view_a, self.sampler);
        rebind(device, self.set_b, new_kawase_buf, 16, view_b, self.sampler);
        rebind(device, self.set_c, new_comp_buf, 80, view_a, self.sampler);
        // Only now that everything succeeded: retire the old buffers, then
        // publish the new handles. Frames fence-wait, so they are idle.
        // SAFETY: per the fence-wait contract above the device is idle w.r.t. these buffers; new handles publish only after the old ones retire here.
        unsafe {
            device.destroy_buffer(self.kawase_buf, None);
            device.free_memory(self.kawase_mem, None);
            device.destroy_buffer(self.comp_buf, None);
            device.free_memory(self.comp_mem, None);
            device.destroy_buffer(self.phys_buf, None);
            device.free_memory(self.phys_mem, None);
        }
        self.kawase_buf = new_kawase_buf;
        self.kawase_mem = new_kawase_mem;
        self.comp_buf = new_comp_buf;
        self.comp_mem = new_comp_mem;
        self.phys_buf = new_phys_buf;
        self.phys_mem = new_phys_mem;
        self.slot_cap = need;
        Ok(true)
    }
}
