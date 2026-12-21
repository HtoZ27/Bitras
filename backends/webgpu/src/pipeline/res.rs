//! Shared GPU resource constructors for the WebGPU pipe.
//!
//! Child of [`super`]: texture/buffer/bind-group helpers used by both the
//! context build and frame execution.

pub(crate) const TEX_FMT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Clip masks live in the stencil aspect; depth is never written or tested.
pub(crate) const STENCIL_FMT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

pub(crate) fn tex_usage() -> wgpu::TextureUsages {
    wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC
        | wgpu::TextureUsages::COPY_DST
        | wgpu::TextureUsages::RENDER_ATTACHMENT
}

#[allow(dead_code)]
pub(crate) fn align_up(v: u32, align: u32) -> u32 {
    let a = align.max(1);
    let rem = v % a;
    if rem == 0 {
        v
    } else {
        v.saturating_add(a - rem)
    }
}

pub(crate) fn make_target(
    device: &wgpu::Device,
    label: &'static str,
    w: u32,
    h: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    // C-2 defence in depth: never hand an extent beyond the device's
    // texture limit to wgpu even if a caller skipped validation.
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w.clamp(1, max_dim),
            height: h.clamp(1, max_dim),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TEX_FMT,
        usage: tex_usage(),
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

/// Depth/stencil attachment for clip masks (one per live target).
pub(crate) fn make_stencil(
    device: &wgpu::Device,
    label: &'static str,
    w: u32,
    h: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let max_dim = device.limits().max_texture_dimension_2d.max(1);
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w.clamp(1, max_dim),
            height: h.clamp(1, max_dim),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: STENCIL_FMT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

/// Sampled-texture bind group layout: uniform + 2D texture + sampler.
pub(crate) fn tex_sample_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use wgpu::BindGroupLayoutEntry as E;
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bitras-tex-sample"),
        entries: &[
            E {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            E {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            E {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

/// Layer-composite bind group layout (F-039): push-like uniform +
/// layer texture + aux (mask/dst) texture + mask texture + sampler.
/// One layout serves both the Porter-Duff blit and separable shaders
/// (unused bindings are simply bound to a dummy view).
pub(crate) fn blit_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use wgpu::BindGroupLayoutEntry as E;
    let tex = |binding: u32| E {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bitras-blit"),
        entries: &[
            E {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            tex(1),
            tex(2),
            tex(3),
            E {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

/// Lit-composite bind group layout: legacy tex-sample entries plus
/// the fluence grid at binding 3. Kept separate from
/// [`tex_sample_layout`] so the legacy composite layout stays
/// byte-identical for existing pipelines.
pub(crate) fn lit_tex_sample_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use wgpu::BindGroupLayoutEntry as E;
    let tex = |binding: u32| E {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bitras-lit-tex-sample"),
        entries: &[
            E {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            tex(1),
            E {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            tex(3),
        ],
    })
}

pub(crate) fn bind_lit_tex(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label: &'static str,
    uniform: &wgpu::Buffer,
    view: &wgpu::TextureView,
    fluence_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(fluence_view),
            },
        ],
    })
}

pub(crate) fn bind_tex(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label: &'static str,
    uniform: &wgpu::Buffer,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

pub(crate) fn buf(
    device: &wgpu::Device,
    label: &'static str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}

/// Physical-composite layout: uniform (0), backdrop (1), frost pyramid
/// (2), fluence (3), sampler (4). Separate from the lit layout so the
/// stylized path stays byte-identical.
pub(crate) fn phys_tex_sample_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use wgpu::BindGroupLayoutEntry as E;
    let tex = |binding: u32| E {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bitras-phys-tex-sample"),
        entries: &[
            E {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            tex(1),
            tex(2),
            tex(3),
            E {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn bind_phys_tex(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label: &'static str,
    uniform: &wgpu::Buffer,
    backdrop_view: &wgpu::TextureView,
    pyramid_view: &wgpu::TextureView,
    fluence_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(backdrop_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(pyramid_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(fluence_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// Pyramid downsample layout: source texture (0) + sampler (1).
pub(crate) fn down_tex_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use wgpu::BindGroupLayoutEntry as E;
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bitras-down-tex"),
        entries: &[
            E {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            E {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

pub(crate) fn bind_down_tex(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label: &'static str,
    src_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(src_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}
