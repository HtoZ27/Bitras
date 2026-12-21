//! Render pipelines for the Vulkan pipe: shaders, layouts, pipelines.
//!
//! Child of [`super`]: compiles the WGSL sources to SPIR-V (pure CPU via
//! `naga`), then builds the Kawase, SDF-composite, and color pipelines.
//! Shader modules stay alive in [`Pipes`] until Drop -- destroying them
//! earlier is legal per spec but crashes drivers that touch module memory
//! at pipeline-destroy time (observed on Lavapipe).

use ash::vk;

use super::super::shaders;
use crate::VulkanError;

/// Owned pipelines and everything they reference (layouts, modules).
/// Destroyed by [`super::VkFrame`] after the pipelines themselves.
#[derive(Clone, Copy)]
pub(crate) struct Pipes {
    pub kawase: vk::Pipeline,
    pub comp: vk::Pipeline,
    /// Lit-glass composite pipeline (separate layout with fluence binding).
    pub lit_comp: vk::Pipeline,
    /// Physical slab composite (replace blending, main render pass).
    pub phys_comp: vk::Pipeline,
    /// Pyramid downsample (16F pyramid render pass).
    pub phys_down: vk::Pipeline,
    pub color: vk::Pipeline,
    pub text: vk::Pipeline,
    /// F-084: SDF text pipeline (distance-field atlas alpha).
    pub text_sdf: vk::Pipeline,
    /// Sampled-image pipeline for `DrawImage`: same vertex layout as color,
    /// premultiplied-alpha fragment output.
    pub image: vk::Pipeline,
    /// Clip-mask pipelines: same vertex layout, color writes masked off.
    /// `clip_push` increments the stencil value inside the mask,
    /// `clip_pop` decrements it when the matching `ResetClipPath` arrives.
    pub clip_push: vk::Pipeline,
    pub clip_pop: vk::Pipeline,
    /// F-038 layer-composite pipelines: 11 Porter-Duff variants (index by
    /// `pd_blend_index`) + the separable shader pipeline.
    pub blit_pd: [vk::Pipeline; 11],
    pub blit_sep: vk::Pipeline,
    /// Mask-style pass pipeline (F-107; sep layout, style shader).
    pub blit_style: vk::Pipeline,
    pub blit_layout: vk::PipelineLayout,
    pub sep_layout: vk::PipelineLayout,
    pub tex_layout: vk::PipelineLayout,
    pub lit_layout: vk::PipelineLayout,
    pub phys_layout: vk::PipelineLayout,
    pub down_layout: vk::PipelineLayout,
    pub color_layout: vk::PipelineLayout,
    pub text_layout: vk::PipelineLayout,
    pub image_layout: vk::PipelineLayout,
    pub mods: [vk::ShaderModule; 14],
}

/// Tracks Vulkan objects created during [`Pipes::build`] so a failure in
/// the middle of the sequence destroys them instead of leaking. Disarmed
/// once owned by the returned [`Pipes`].
struct PipesBuildGuard<'a> {
    device: &'a ash::Device,
    mods: Vec<vk::ShaderModule>,
    layouts: Vec<vk::PipelineLayout>,
    pipes: Vec<vk::Pipeline>,
}

impl PipesBuildGuard<'_> {
    fn disarm(mut self) {
        self.mods.clear();
        self.layouts.clear();
        self.pipes.clear();
    }
}

impl Drop for PipesBuildGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: handles were created on this live device and are not
        // referenced by any published pipeline struct.
        unsafe {
            for p in self.pipes.drain(..) {
                self.device.destroy_pipeline(p, None);
            }
            for l in self.layouts.drain(..) {
                self.device.destroy_pipeline_layout(l, None);
            }
            for m in self.mods.drain(..) {
                self.device.destroy_shader_module(m, None);
            }
        }
    }
}

impl Pipes {
    /// Destroy all pipelines, layouts and shader modules. Caller guarantees
    /// the device is idle and nothing references these handles any more.
    pub(crate) unsafe fn destroy(&self, d: &ash::Device) {
        // SAFETY: every handle is owned by this Pipes on `d`; caller
        // guarantees no in-flight work references them.
        unsafe {
            d.destroy_pipeline(self.kawase, None);
            d.destroy_pipeline(self.comp, None);
            d.destroy_pipeline(self.lit_comp, None);
            d.destroy_pipeline(self.phys_down, None);
            d.destroy_pipeline(self.phys_comp, None);
            d.destroy_pipeline(self.color, None);
            d.destroy_pipeline(self.text, None);
            d.destroy_pipeline(self.text_sdf, None);
            d.destroy_pipeline(self.image, None);
            for pipe in self.blit_pd {
                d.destroy_pipeline(pipe, None);
            }
            d.destroy_pipeline(self.blit_sep, None);
            d.destroy_pipeline(self.blit_style, None);
            d.destroy_pipeline(self.clip_push, None);
            d.destroy_pipeline(self.clip_pop, None);
            d.destroy_pipeline_layout(self.blit_layout, None);
            d.destroy_pipeline_layout(self.sep_layout, None);
            d.destroy_pipeline_layout(self.color_layout, None);
            d.destroy_pipeline_layout(self.tex_layout, None);
            d.destroy_pipeline_layout(self.lit_layout, None);
            d.destroy_pipeline_layout(self.down_layout, None);
            d.destroy_pipeline_layout(self.phys_layout, None);
            d.destroy_pipeline_layout(self.text_layout, None);
            d.destroy_pipeline_layout(self.image_layout, None);
            for m in self.mods {
                d.destroy_shader_module(m, None);
            }
        }
    }

    /// Compile shaders, then build the three pipelines against `rp` and the
    /// descriptor set layouts (owned by the caller).
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        device: &ash::Device,
        pipeline_cache: vk::PipelineCache,
        lang_version: (u8, u8),
        rp: vk::RenderPass,
        rp16: vk::RenderPass,
        set_layout: vk::DescriptorSetLayout,
        lit_set_layout: vk::DescriptorSetLayout,
        phys_set_layout: vk::DescriptorSetLayout,
        down_set_layout: vk::DescriptorSetLayout,
        color_set_layout: vk::DescriptorSetLayout,
        text_set_layout: vk::DescriptorSetLayout,
        image_set_layout: vk::DescriptorSetLayout,
        blit_set_layout: vk::DescriptorSetLayout,
        sep_set_layout: vk::DescriptorSetLayout,
    ) -> Result<Self, VulkanError> {
        // SAFETY: every ash call runs on a live device with locally-built
        // infos that outlive each call (same contract as the frame build).
        unsafe {
            let mut guard = PipesBuildGuard {
                device,
                mods: Vec::new(),
                layouts: Vec::new(),
                pipes: Vec::new(),
            };
            let full_spv =
                shaders::compile_wgsl("fullscreen", shaders::FULLSCREEN_VERT_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let kawase_spv =
                shaders::compile_wgsl("kawase_pass", shaders::KAWASE_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let comp_spv =
                shaders::compile_wgsl("composite", shaders::COMP_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let lit_comp_spv =
                shaders::compile_wgsl("composite", shaders::LIT_COMP_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let phys_spv = shaders::compile_wgsl("phys_fs", shaders::PHYS_FRAG_WGSL, lang_version)
                .map_err(VulkanError::Other)?;
            let phys_down_spv =
                shaders::compile_wgsl("phys_down", shaders::PHYS_DOWN_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let color_vert_spv =
                shaders::compile_wgsl("vs_main", shaders::COLOR_VERT_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let color_frag_spv =
                shaders::compile_wgsl("fs_main", shaders::COLOR_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let text_frag_spv =
                shaders::compile_wgsl("fs_main", shaders::TEXT_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let text_sdf_frag_spv =
                shaders::compile_wgsl("fs_main", shaders::TEXT_SDF_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let image_frag_spv =
                shaders::compile_wgsl("fs_main", shaders::IMAGE_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let blit_spv =
                shaders::compile_wgsl("blit_pass", shaders::BLIT_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;
            let sep_spv = shaders::compile_wgsl("sep_pass", shaders::SEP_FRAG_WGSL, lang_version)
                .map_err(VulkanError::Other)?;
            let style_spv =
                shaders::compile_wgsl("style_pass", shaders::STYLE_FRAG_WGSL, lang_version)
                    .map_err(VulkanError::Other)?;

            let mod_of = |d: &ash::Device, words: &[u32], name: &std::ffi::CStr| {
                d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(words), None)
                    .map_err(|e| VulkanError::Other(format!("{}: {e}", name.to_string_lossy())))
            };
            let full_mod = mod_of(device, &full_spv, c"fullscreen")?;
            guard.mods.push(full_mod);
            let kawase_mod = mod_of(device, &kawase_spv, c"kawase")?;
            guard.mods.push(kawase_mod);
            let comp_mod = mod_of(device, &comp_spv, c"composite")?;
            guard.mods.push(comp_mod);
            let lit_comp_mod = mod_of(device, &lit_comp_spv, c"lit-composite")?;
            guard.mods.push(lit_comp_mod);
            let phys_mod = mod_of(device, &phys_spv, c"phys")?;
            guard.mods.push(phys_mod);
            let phys_down_mod = mod_of(device, &phys_down_spv, c"phys-down")?;
            guard.mods.push(phys_down_mod);
            let color_vert_mod = mod_of(device, &color_vert_spv, c"color-vert")?;
            guard.mods.push(color_vert_mod);
            let color_frag_mod = mod_of(device, &color_frag_spv, c"color-frag")?;
            guard.mods.push(color_frag_mod);
            let text_frag_mod = mod_of(device, &text_frag_spv, c"text-frag")?;
            guard.mods.push(text_frag_mod);
            let text_sdf_frag_mod = mod_of(device, &text_sdf_frag_spv, c"text-sdf-frag")?;
            guard.mods.push(text_sdf_frag_mod);
            let image_frag_mod = mod_of(device, &image_frag_spv, c"image-frag")?;
            guard.mods.push(image_frag_mod);
            let blit_mod = mod_of(device, &blit_spv, c"blit-frag")?;
            guard.mods.push(blit_mod);
            let sep_mod = mod_of(device, &sep_spv, c"sep-frag")?;
            guard.mods.push(sep_mod);
            let style_mod = mod_of(device, &style_spv, c"style-frag")?;
            guard.mods.push(style_mod);

            let tex_layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(std::slice::from_ref(&set_layout)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("tex_layout: {e}")))?;
            guard.layouts.push(tex_layout);
            let lit_layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(std::slice::from_ref(&lit_set_layout)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("lit_layout: {e}")))?;
            guard.layouts.push(lit_layout);
            let phys_layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(std::slice::from_ref(&phys_set_layout)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("phys_layout: {e}")))?;
            guard.layouts.push(phys_layout);
            let down_layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(std::slice::from_ref(&down_set_layout)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("down_layout: {e}")))?;
            guard.layouts.push(down_layout);
            let color_layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(std::slice::from_ref(&color_set_layout)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("color_layout: {e}")))?;
            guard.layouts.push(color_layout);
            let text_layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(std::slice::from_ref(&text_set_layout)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("text_layout: {e}")))?;
            guard.layouts.push(text_layout);
            let image_layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(std::slice::from_ref(&image_set_layout)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("image_layout: {e}")))?;
            guard.layouts.push(image_layout);

            let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
                .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let raster = vk::PipelineRasterizationStateCreateInfo::default()
                .polygon_mode(vk::PolygonMode::FILL)
                .cull_mode(vk::CullModeFlags::NONE)
                .line_width(1.0);
            let msaa = vk::PipelineMultisampleStateCreateInfo::default()
                .rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let vp_state = vk::PipelineViewportStateCreateInfo::default()
                .viewport_count(1)
                .scissor_count(1);
            let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&[
                vk::DynamicState::VIEWPORT,
                vk::DynamicState::SCISSOR,
                // Clip level changes every push/pop, so the stencil
                // reference lives in dynamic state instead of one
                // pipeline per nesting level.
                vk::DynamicState::STENCIL_REFERENCE,
            ]);

            let stage_of = |module: vk::ShaderModule,
                            stage: vk::ShaderStageFlags,
                            entry: &'static std::ffi::CStr|
             -> vk::PipelineShaderStageCreateInfo {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(stage)
                    .module(module)
                    .name(entry)
            };
            let mk_pipe = |d: &ash::Device,
                           vert: vk::PipelineShaderStageCreateInfo,
                           frag: vk::PipelineShaderStageCreateInfo,
                           layout: vk::PipelineLayout,
                           vertex_input: &vk::PipelineVertexInputStateCreateInfo,
                           blend_attach: &vk::PipelineColorBlendAttachmentState,
                           ds: &vk::PipelineDepthStencilStateCreateInfo<'_>,
                           name: &std::ffi::CStr| {
                let blend_state = vk::PipelineColorBlendStateCreateInfo::default()
                    .attachments(std::slice::from_ref(blend_attach));
                d.create_graphics_pipelines(
                    pipeline_cache,
                    &[vk::GraphicsPipelineCreateInfo::default()
                        .stages(&[vert, frag])
                        .vertex_input_state(vertex_input)
                        .input_assembly_state(&input_assembly)
                        .viewport_state(&vp_state)
                        .rasterization_state(&raster)
                        .multisample_state(&msaa)
                        .depth_stencil_state(ds)
                        .dynamic_state(&dynamic)
                        .color_blend_state(&blend_state)
                        .layout(layout)
                        .render_pass(rp)
                        // NOTE: ash's Default gives 0, but the spec mandates
                        // -1 without DERIVATIVE_BIT.
                        .base_pipeline_index(-1)
                        .subpass(0)],
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("{}: {e:?}", name.to_string_lossy())))
                .and_then(|mut v| {
                    v.pop().ok_or_else(|| {
                        VulkanError::Other(format!(
                            "{}: driver returned no pipeline",
                            name.to_string_lossy()
                        ))
                    })
                })
            };
            // Same builder against the 16F pyramid render pass.
            let mk_pipe16 = |d: &ash::Device,
                             vert: vk::PipelineShaderStageCreateInfo,
                             frag: vk::PipelineShaderStageCreateInfo,
                             layout: vk::PipelineLayout,
                             vertex_input: &vk::PipelineVertexInputStateCreateInfo,
                             blend_attach: &vk::PipelineColorBlendAttachmentState,
                             ds: &vk::PipelineDepthStencilStateCreateInfo<'_>,
                             name: &std::ffi::CStr| {
                let blend_state = vk::PipelineColorBlendStateCreateInfo::default()
                    .attachments(std::slice::from_ref(blend_attach));
                d.create_graphics_pipelines(
                    pipeline_cache,
                    &[vk::GraphicsPipelineCreateInfo::default()
                        .stages(&[vert, frag])
                        .vertex_input_state(vertex_input)
                        .input_assembly_state(&input_assembly)
                        .viewport_state(&vp_state)
                        .rasterization_state(&raster)
                        .multisample_state(&msaa)
                        .depth_stencil_state(ds)
                        .dynamic_state(&dynamic)
                        .color_blend_state(&blend_state)
                        .layout(layout)
                        .render_pass(rp16)
                        .base_pipeline_index(-1)
                        .subpass(0)],
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("{}: {e:?}", name.to_string_lossy())))
                .and_then(|mut v| {
                    v.pop().ok_or_else(|| {
                        VulkanError::Other(format!(
                            "{}: driver returned no pipeline",
                            name.to_string_lossy()
                        ))
                    })
                })
            };
            let empty_vi = vk::PipelineVertexInputStateCreateInfo::default();
            let kawase = mk_pipe(
                device,
                stage_of(full_mod, vk::ShaderStageFlags::VERTEX, c"fullscreen"),
                stage_of(kawase_mod, vk::ShaderStageFlags::FRAGMENT, c"kawase_pass"),
                tex_layout,
                &empty_vi,
                &blend_off(),
                &ds_off(),
                c"kawase-pipe",
            )?;
            guard.pipes.push(kawase);
            let comp = mk_pipe(
                device,
                stage_of(full_mod, vk::ShaderStageFlags::VERTEX, c"fullscreen"),
                stage_of(comp_mod, vk::ShaderStageFlags::FRAGMENT, c"composite"),
                tex_layout,
                &empty_vi,
                &blend_on(),
                &ds_content(),
                c"comp-pipe",
            )?;
            guard.pipes.push(comp);
            let lit_comp = mk_pipe(
                device,
                stage_of(full_mod, vk::ShaderStageFlags::VERTEX, c"fullscreen"),
                stage_of(lit_comp_mod, vk::ShaderStageFlags::FRAGMENT, c"composite"),
                lit_layout,
                &empty_vi,
                &blend_on(),
                &ds_content(),
                c"lit-comp-pipe",
            )?;
            guard.pipes.push(lit_comp);
            let phys_comp = mk_pipe(
                device,
                stage_of(full_mod, vk::ShaderStageFlags::VERTEX, c"fullscreen"),
                stage_of(phys_mod, vk::ShaderStageFlags::FRAGMENT, c"phys_fs"),
                phys_layout,
                &empty_vi,
                &blend_off(),
                &ds_content(),
                c"phys-comp-pipe",
            )?;
            guard.pipes.push(phys_comp);
            let phys_down = mk_pipe16(
                device,
                stage_of(full_mod, vk::ShaderStageFlags::VERTEX, c"fullscreen"),
                stage_of(phys_down_mod, vk::ShaderStageFlags::FRAGMENT, c"phys_down"),
                down_layout,
                &empty_vi,
                &blend_off(),
                &ds_off(),
                c"phys-down-pipe",
            )?;
            guard.pipes.push(phys_down);

            // Color pipeline: 36-byte verts (pos/color/uv/type).
            let ec_binding = vk::VertexInputBindingDescription::default()
                .binding(0)
                .stride(36)
                .input_rate(vk::VertexInputRate::VERTEX);
            let attrs = [
                vk::VertexInputAttributeDescription::default()
                    .binding(0)
                    .location(0)
                    .format(vk::Format::R32G32_SFLOAT)
                    .offset(0),
                vk::VertexInputAttributeDescription::default()
                    .binding(0)
                    .location(1)
                    .format(vk::Format::R32G32B32A32_SFLOAT)
                    .offset(8),
                vk::VertexInputAttributeDescription::default()
                    .binding(0)
                    .location(2)
                    .format(vk::Format::R32G32_SFLOAT)
                    .offset(24),
                vk::VertexInputAttributeDescription::default()
                    .binding(0)
                    .location(3)
                    .format(vk::Format::R32_SFLOAT)
                    .offset(32),
            ];
            let color_vi = vk::PipelineVertexInputStateCreateInfo::default()
                .vertex_binding_descriptions(std::slice::from_ref(&ec_binding))
                .vertex_attribute_descriptions(&attrs);
            let color = mk_pipe(
                device,
                stage_of(color_vert_mod, vk::ShaderStageFlags::VERTEX, c"vs_main"),
                stage_of(color_frag_mod, vk::ShaderStageFlags::FRAGMENT, c"fs_main"),
                color_layout,
                &color_vi,
                &blend_on(),
                &ds_content(),
                c"color-pipe",
            )?;
            guard.pipes.push(color);
            // Text pipeline: same 9-float vertex layout, samples the glyph atlas.
            let text = mk_pipe(
                device,
                stage_of(color_vert_mod, vk::ShaderStageFlags::VERTEX, c"vs_main"),
                stage_of(text_frag_mod, vk::ShaderStageFlags::FRAGMENT, c"fs_main"),
                text_layout,
                &color_vi,
                &blend_on(),
                &ds_content(),
                c"text-pipe",
            )?;
            guard.pipes.push(text);
            // F-084: SDF text pipeline (same layout/blend, distance alpha).
            let text_sdf = mk_pipe(
                device,
                stage_of(color_vert_mod, vk::ShaderStageFlags::VERTEX, c"vs_main"),
                stage_of(
                    text_sdf_frag_mod,
                    vk::ShaderStageFlags::FRAGMENT,
                    c"fs_main",
                ),
                text_layout,
                &color_vi,
                &blend_on(),
                &ds_content(),
                c"text-sdf-pipe",
            )?;
            guard.pipes.push(text_sdf);
            // Image pipeline: same vertex layout, samples the image-store
            // texture. Image-store pixels are premultiplied, so blend with
            // ONE instead of SRC_ALPHA.
            let image = mk_pipe(
                device,
                stage_of(color_vert_mod, vk::ShaderStageFlags::VERTEX, c"vs_main"),
                stage_of(image_frag_mod, vk::ShaderStageFlags::FRAGMENT, c"fs_main"),
                image_layout,
                &color_vi,
                &blend_premul(),
                &ds_content(),
                c"image-pipe",
            )?;
            guard.pipes.push(image);
            // Clip masks write stencil only (empty color mask). Push uses
            // INCREMENT, pop DECREMENT; both test `== current level` so a
            // nested clip can never touch pixels outside its parent.
            let clip_push = mk_pipe(
                device,
                stage_of(color_vert_mod, vk::ShaderStageFlags::VERTEX, c"vs_main"),
                stage_of(color_frag_mod, vk::ShaderStageFlags::FRAGMENT, c"fs_main"),
                color_layout,
                &color_vi,
                &blend_none(),
                &ds_clip(vk::StencilOp::INCREMENT_AND_CLAMP),
                c"clip-push-pipe",
            )?;
            guard.pipes.push(clip_push);
            let clip_pop = mk_pipe(
                device,
                stage_of(color_vert_mod, vk::ShaderStageFlags::VERTEX, c"vs_main"),
                stage_of(color_frag_mod, vk::ShaderStageFlags::FRAGMENT, c"fs_main"),
                color_layout,
                &color_vi,
                &blend_none(),
                &ds_clip(vk::StencilOp::DECREMENT_AND_CLAMP),
                c"clip-pop-pipe",
            )?;
            guard.pipes.push(clip_pop);

            // F-038: blit pipeline layouts (set + push constants) and the
            // 11 Porter-Duff variants + separable composite pipeline.
            let push_range = vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .offset(0)
                .size(16);
            let blit_layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(std::slice::from_ref(&blit_set_layout))
                        .push_constant_ranges(std::slice::from_ref(&push_range)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("blit_layout: {e}")))?;
            guard.layouts.push(blit_layout);
            let sep_layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(std::slice::from_ref(&sep_set_layout))
                        .push_constant_ranges(std::slice::from_ref(&push_range)),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("sep_layout: {e}")))?;
            guard.layouts.push(sep_layout);
            let mut blit_pd: [vk::Pipeline; 11] = [vk::Pipeline::null(); 11];
            for (i, &(srgb, drgb)) in PD_FACTORS.iter().enumerate() {
                let attach = vk::PipelineColorBlendAttachmentState::default()
                    .blend_enable(true)
                    .src_color_blend_factor(srgb)
                    .dst_color_blend_factor(drgb)
                    .color_blend_op(vk::BlendOp::ADD)
                    .src_alpha_blend_factor(srgb)
                    .dst_alpha_blend_factor(drgb)
                    .alpha_blend_op(vk::BlendOp::ADD)
                    .color_write_mask(vk::ColorComponentFlags::RGBA);
                blit_pd[i] = mk_pipe(
                    device,
                    stage_of(full_mod, vk::ShaderStageFlags::VERTEX, c"fullscreen"),
                    stage_of(blit_mod, vk::ShaderStageFlags::FRAGMENT, c"blit_pass"),
                    blit_layout,
                    &empty_vi,
                    &attach,
                    &ds_content(),
                    c"blit-pd-pipe",
                )?;
                guard.pipes.push(blit_pd[i]);
            }
            let blit_sep = mk_pipe(
                device,
                stage_of(full_mod, vk::ShaderStageFlags::VERTEX, c"fullscreen"),
                stage_of(sep_mod, vk::ShaderStageFlags::FRAGMENT, c"sep_pass"),
                sep_layout,
                &empty_vi,
                &blend_off(),
                &ds_content(),
                c"blit-sep-pipe",
            )?;
            guard.pipes.push(blit_sep);
            let blit_style = mk_pipe(
                device,
                stage_of(full_mod, vk::ShaderStageFlags::VERTEX, c"fullscreen"),
                stage_of(style_mod, vk::ShaderStageFlags::FRAGMENT, c"style_pass"),
                sep_layout,
                &empty_vi,
                &blend_off(),
                &ds_content(),
                c"blit-style-pipe",
            )?;
            guard.pipes.push(blit_style);

            // Ownership moves into the returned Pipes (all handles are Copy).
            guard.disarm();

            Ok(Self {
                blit_pd,
                blit_sep,
                blit_style,
                blit_layout,
                sep_layout,
                kawase,
                comp,
                lit_comp,
                phys_comp,
                phys_down,
                color,
                text,
                text_sdf,
                image,
                clip_push,
                clip_pop,
                tex_layout,
                lit_layout,
                phys_layout,
                down_layout,
                color_layout,
                text_layout,
                image_layout,
                mods: [
                    full_mod,
                    kawase_mod,
                    comp_mod,
                    lit_comp_mod,
                    phys_mod,
                    phys_down_mod,
                    color_vert_mod,
                    color_frag_mod,
                    text_frag_mod,
                    text_sdf_frag_mod,
                    image_frag_mod,
                    blit_mod,
                    sep_mod,
                    style_mod,
                ],
            })
        }
    }
}

/// Replace-target color blend attachment (no blending, full write mask).
pub(crate) fn blend_off() -> vk::PipelineColorBlendAttachmentState {
    vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)
}

/// Color writes disabled: clip masks only touch the stencil attachment.
fn blend_none() -> vk::PipelineColorBlendAttachmentState {
    vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::empty())
}

/// Depth/stencil disabled (Kawase passes render to scratch targets).
fn ds_off() -> vk::PipelineDepthStencilStateCreateInfo<'static> {
    vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(false)
        .depth_write_enable(false)
        .stencil_test_enable(false)
}

/// Content state: pass only where the stencil equals the current clip level.
/// `compare_mask`/`write_mask` are static; the reference is dynamic state, so
/// the same pipeline serves every nesting depth.
pub(crate) fn ds_content() -> vk::PipelineDepthStencilStateCreateInfo<'static> {
    let face = vk::StencilOpState::default()
        .fail_op(vk::StencilOp::KEEP)
        .pass_op(vk::StencilOp::KEEP)
        .depth_fail_op(vk::StencilOp::KEEP)
        .compare_op(vk::CompareOp::EQUAL)
        .compare_mask(0xFF)
        .write_mask(0x00)
        .reference(0);
    vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(false)
        .depth_write_enable(false)
        .stencil_test_enable(true)
        .front(face)
        .back(face)
}

/// Clip-mask state: test `== current level`, then run `op` (increment on
/// push, decrement on pop), writing the stencil.
fn ds_clip(op: vk::StencilOp) -> vk::PipelineDepthStencilStateCreateInfo<'static> {
    let face = vk::StencilOpState::default()
        .fail_op(vk::StencilOp::KEEP)
        .pass_op(op)
        .depth_fail_op(vk::StencilOp::KEEP)
        .compare_op(vk::CompareOp::EQUAL)
        .compare_mask(0xFF)
        .write_mask(0xFF)
        .reference(0);
    vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(false)
        .depth_write_enable(false)
        .stencil_test_enable(true)
        .front(face)
        .back(face)
}

/// Premultiplied alpha-over (image-store pixels are already premultiplied by
/// tiny-skia's decoder, exactly like the software `PixmapPaint` reference).
fn blend_premul() -> vk::PipelineColorBlendAttachmentState {
    vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(true)
        .src_color_blend_factor(vk::BlendFactor::ONE)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(vk::ColorComponentFlags::RGBA)
}

/// Standard alpha-over blend attachment.
fn blend_on() -> vk::PipelineColorBlendAttachmentState {
    vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(true)
        .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(vk::ColorComponentFlags::RGBA)
}

/// F-038 Porter-Duff blend factors (src_rgb, dst_rgb) in `pd_blend_index`
/// order, for premultiplied sources.
pub(crate) const PD_FACTORS: [(vk::BlendFactor, vk::BlendFactor); 11] = [
    (vk::BlendFactor::ONE, vk::BlendFactor::ONE_MINUS_SRC_ALPHA), // SourceOver
    (vk::BlendFactor::ONE, vk::BlendFactor::ZERO),                // Src
    (vk::BlendFactor::ZERO, vk::BlendFactor::ONE),                // Dst
    (vk::BlendFactor::DST_ALPHA, vk::BlendFactor::ZERO),          // SrcIn
    (vk::BlendFactor::ZERO, vk::BlendFactor::SRC_ALPHA),          // DstIn
    (vk::BlendFactor::ONE_MINUS_DST_ALPHA, vk::BlendFactor::ZERO), // SrcOut
    (vk::BlendFactor::ZERO, vk::BlendFactor::ONE_MINUS_SRC_ALPHA), // DstOut
    (
        vk::BlendFactor::DST_ALPHA,
        vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
    ), // SrcAtop
    (
        vk::BlendFactor::ONE_MINUS_DST_ALPHA,
        vk::BlendFactor::SRC_ALPHA,
    ), // DstAtop
    (
        vk::BlendFactor::ONE_MINUS_DST_ALPHA,
        vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
    ), // Xor
    (vk::BlendFactor::ONE, vk::BlendFactor::ONE),                 // Plus
];

/// Index into [`PD_FACTORS`] / `Pipes::blit_pd` for a blend mode.
/// Separable modes map to SourceOver here (the sep pipeline handles them).
pub(crate) fn pd_blend_index(m: bitras_core::scene::BlendMode) -> usize {
    use bitras_core::scene::BlendMode as B;
    match m {
        B::SourceOver => 0,
        B::Src => 1,
        B::Dst => 2,
        B::SrcIn => 3,
        B::DstIn => 4,
        B::SrcOut => 5,
        B::DstOut => 6,
        B::SrcAtop => 7,
        B::DstAtop => 8,
        B::Xor => 9,
        B::Plus => 10,
        _ => 0,
    }
}

/// Separable shader mode index (see SEP_FRAG_WGSL) or None for PD modes.
pub(crate) fn sep_mode_index(m: bitras_core::scene::BlendMode) -> Option<u32> {
    use bitras_core::scene::BlendMode as B;
    Some(match m {
        B::Multiply => 0,
        B::Screen => 1,
        B::Overlay => 2,
        B::Darken => 3,
        B::Lighten => 4,
        B::ColorDodge => 5,
        B::ColorBurn => 6,
        B::HardLight => 7,
        B::SoftLight => 8,
        B::Difference => 9,
        B::Exclusion => 10,
        B::Hue => 11,
        B::Saturation => 12,
        B::Color => 13,
        B::Luminosity => 14,
        // F-078: arithmetic rides the sep pipeline (dst copy +
        // in-shader formula; mode 15 bypasses the W3C composite).
        B::Arithmetic { .. } => 15,
        _ => return None,
    })
}
