//! Frame op records, WGSL snippets and replay helpers
//! (split from `frame.rs`, WP-19 pure move).

use super::*;

/// One frosted-glass composite recorded during `execute`, applied in order
/// during `end_frame` so it blurs the backdrop drawn so far.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GlassOp {
    pub rect: Rect,
    pub tint: Color,
    pub blur_radius: f32,
    pub border_radius: [f32; 4],
    /// Color vertices recorded before this op (8 floats each). The recorder
    /// replays vector ranges around the composite to keep painter's order.
    pub vert_offset: usize,
    /// Monotonic command order, shared with clip events (ties at one offset).
    pub order: u32,
    /// Fresnel rim on/off (F-064: backdrop filters disable it).
    pub fresnel: bool,
    /// F-110: command-prefix hash at record time (0 = untracked).
    pub backdrop_key: u64,
}

/// One lit-glass composite recorded during `execute`: like
/// [`GlassOp`] plus sanitized glass optics and an optional fluence
/// grid. Replay kind 12; taints sized layers exactly like glass.
#[derive(Clone, Debug)]
pub(crate) struct LitGlassOp {
    pub rect: Rect,
    pub tint: Color,
    pub blur_radius: f32,
    pub border_radius: [f32; 4],
    pub vert_offset: usize,
    pub order: u32,
    pub backdrop_key: u64,
    pub optics: bitras_core::lighting::GlassOptics,
    pub fluence_grid: Option<bitras_core::lighting::FluenceGrid>,
    pub glass_lights: Vec<bitras_core::lighting::GlassLight>,
}

/// F-124: one named-surface boundary/draw event (kind 0 = push,
/// 1 = pop, 2 = draw) interleaved with geometry by order.
pub(crate) struct SurfaceOp {
    pub kind: u8,
    pub slot: u16,
    pub vert_offset: usize,
    pub order: u32,
}

/// F-123: one user WGSL fragment shader draw (audit #43 narrow
/// reopening), recorded at `execute` and compiled lazily by the
/// frame pipe (naga-validated; invalid modules skip).
#[derive(Clone, Debug)]
pub(crate) struct CustomShaderOp {
    pub rect: Rect,
    pub wgsl: std::sync::Arc<str>,
    pub uniforms: [f32; 16],
    /// Color vertices recorded before this op.
    pub vert_offset: usize,
    /// Monotonic command order, shared with other events.
    pub order: u32,
}

/// Backend vertex stage prepended to user WGSL for custom shaders
/// (F-123): a fullscreen-triangle variant clipped to the target
/// rect; `uv` is rect-local (0,0 top-left, y down). WebGPU NDC is
/// y-up, hence the inverted Y.
pub(super) const CUSTOM_VS_WGSL: &str = r#"
struct BitrasFrame { rect: vec4<f32>, viewport: vec4<f32> };
@group(0) @binding(1) var<uniform> bitras_frame: BitrasFrame;
struct BitrasVsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn bitras_vs(@builtin(vertex_index) vi: u32) -> BitrasVsOut {
    var corners = array<vec2<f32>, 3>(vec2<f32>(0.0, 0.0), vec2<f32>(2.0, 0.0), vec2<f32>(0.0, 2.0));
    let c = corners[vi];
    let px = bitras_frame.rect.xy + c * bitras_frame.rect.zw;
    var out: BitrasVsOut;
    out.pos = vec4<f32>(
        px.x / bitras_frame.viewport.x * 2.0 - 1.0,
        1.0 - px.y / bitras_frame.viewport.y * 2.0,
        0.0, 1.0);
    out.uv = c;
    return out;
}
"#;

/// One clip-stencil event recorded during `execute`. `first`/`count` index
/// the clip vertex buffer; push increments the mask, reset decrements every
/// active level back to zero.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClipOp {
    pub push: bool,
    pub first: u32,
    pub count: u32,
    pub vert_offset: usize,
    pub order: u32,
}

/// One `DrawImage` recorded during `execute`, replayed in command order
/// between vector ranges so it obeys painter's order and the active clip.
/// F-086 (#62): one packed atlas upload queued during execute.
pub(crate) struct AtlasUploadPack {
    pub ax: u32,
    pub ay: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageOp {
    pub handle: u64,
    /// F-010: sample with the NEAREST bind group when true.
    pub nearest: bool,
    /// F-072: sample with the trilinear mipmap bind group when true.
    pub mipmapped: bool,
    /// F-086: sample the shared atlas texture (UVs pre-remapped).
    pub atlas: bool,
    /// First vertex (8 floats each) in the image vertex buffer.
    pub first: u32,
    /// Color vertices recorded before this op.
    pub vert_offset: usize,
    /// Monotonic command order (ties with glass/clip events).
    pub order: u32,
}

/// One `DrawTextRun` recorded during `execute`, replayed in command order
/// with the atlas pipeline. Recording the clip depth at draw time is not
/// needed: the event sits between the clip push/reset events that were
/// active when the run was issued, so `clip_depth` in the replay is exact.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TextOp {
    /// First vertex (8 floats each) in the text vertex buffer.
    pub first: u32,
    /// Vertex count (six per glyph quad).
    pub count: u32,
    /// Color vertices recorded before this op.
    pub vert_offset: usize,
    /// Monotonic command order (ties with glass/clip/image events).
    pub order: u32,
    /// F-084: SDF pipeline (distance-field atlas) when true.
    pub sdf: bool,
    /// Colour-glyph segment: binds the RGBA colour atlas.
    pub color: bool,
}

/// One isolated-layer boundary recorded during `execute` (F-039),
/// replayed in command order: content between push/pop renders into a
/// layer target and composites over the parent at pop.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayerOp {
    pub push: bool,
    pub opacity: f32,
    pub blend: bitras_core::scene::BlendMode,
    pub blur: f32,
    pub offset: [f32; 2],
    /// Morphology filter applied at pop (push only, F-054).
    pub morphology: Option<bitras_core::scene::Morphology>,
    /// Convolution kernel applied at pop after morphology (F-055).
    pub convolve: Option<bitras_core::scene::Convolve>,
    /// Turbulence replacing the surface at pop (F-060).
    pub turbulence: Option<bitras_core::scene::Turbulence>,
    /// Displacement resampling at pop (F-060).
    pub displacement: Option<bitras_core::scene::Displacement>,
    /// Alpha-heightmap lighting at pop (F-076).
    pub lighting: Option<bitras_core::scene::Lighting>,
    /// Mask coverage style (F-105; recorded, currently passed
    /// through on WebGPU with a once-warning at record time).
    #[allow(dead_code)] // recorded for the declared passthrough (F-105)
    pub mask_style: bitras_core::scene::MaskStyle,
    /// D-31: content bounds from the batcher's recording pass
    /// (push records only; `None` = full-surface fallback).
    pub rect: Option<bitras_core::geometry::Rect>,
    /// Color vertices recorded before this event (8 floats each).
    pub vert_offset: usize,
    pub order: u32,
}

/// One mask-surface boundary (F-039): content between push/pop renders
/// into the mask target; the enclosing PopLayer multiplies by it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MaskOp {
    pub push: bool,
    /// F-052: alpha mask (push records only; pop records false).
    pub alpha: bool,
    pub vert_offset: usize,
    pub order: u32,
}

/// Pack per-corner radii ([TL,TR,BR,BL], cosmic-comp PR#2819) into the
/// composite slot, clamping negatives (a negative SDF radius inverts the cut).
/// Porter-Duff pipeline index for a blend mode (separable modes map to
/// SourceOver here; `sep_mode_index` handles them instead).
pub(super) fn pd_blend_index(m: bitras_core::scene::BlendMode) -> usize {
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

/// Separable shader mode index (see SEP_WGSL) or None for PD modes.
pub(super) fn sep_mode_index(m: bitras_core::scene::BlendMode) -> Option<u32> {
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
        // F-078: arithmetic rides the sep pipeline (mode 15).
        B::Arithmetic { .. } => 15,
        _ => return None,
    })
}

/// Replay render target (F-039): main surface, a pooled layer slot,
/// or the mask surface.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TargetKind {
    Main,
    Layer(usize),
    Mask,
    /// F-124: named surface slot (pool-indexed).
    Surface(usize),
}

/// Saved target state at a PushLayer/PushMask boundary (F-039).
pub(super) enum StackEntry {
    Layer {
        parent: TargetKind,
        saved_depth: u32,
        slot: usize,
        /// The push record (pop records carry placeholders).
        /// Boxed (F-060): LayerOp grew with convolve/turbulence.
        op: Box<LayerOp>,
        /// D-31: `(w, h, ox, oy)` of this entry's target (sized
        /// layer bounds, or the inherited parent extent).
        dims: (u32, u32, f32, f32),
    },
    Mask {
        parent: TargetKind,
        saved_depth: u32,
        /// F-052: alpha-mode mask pending composite.
        alpha: bool,
    },
    /// F-124: named-surface boundary.
    Surface {
        parent: TargetKind,
        saved_depth: u32,
        slot: usize,
    },
    /// Nesting beyond the allocated targets: content draws into the
    /// current target un-isolated (documented depth limit).
    Pass,
}

pub(super) fn comp_slot_radius(border_radius: [f32; 4]) -> [f32; 4] {
    [
        border_radius[0].max(0.0),
        border_radius[1].max(0.0),
        border_radius[2].max(0.0),
        border_radius[3].max(0.0),
    ]
}

/// 16-byte aligned Kawase pass uniforms (matches `PassUniforms` in WGSL).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct KawaseUniforms {
    pub(super) texel: [f32; 2],
    pub(super) offset: f32,
    pub(super) _pad: f32,
}

/// 80-byte composite uniforms (matches `CompUniforms` in WGSL).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct CompUniforms {
    pub(super) rect: [f32; 4],
    pub(super) tint: [f32; 4],
    /// (legacy scalar radius, texel_x, texel_y, grade amount).
    pub(super) params: [f32; 4],
    /// (surface width, surface height, 0, 0).
    pub(super) surface: [f32; 4],
    /// Per-corner radii ([TL,TR,BR,BL]) -- the composite cut uses this.
    pub(super) radius: [f32; 4],
}

/// 144-byte lit composite uniforms (matches `LitCompUniforms` in WGSL).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct LitCompUniforms {
    rect: [f32; 4],
    tint: [f32; 4],
    params: [f32; 4],
    surface: [f32; 4],
    radius: [f32; 4],
    opt0: [f32; 4],
    opt1: [f32; 4],
    opt2: [f32; 4],
    mode_pad: [f32; 4],
}

impl LitCompUniforms {
    pub(super) fn from_op(op: &LitGlassOp, width: u32, height: u32) -> Self {
        let s = op.optics.sanitized();
        let photometric = s.thickness_px > 0.0
            || s.bevel_px > 0.0
            || s.dispersion != 0.0
            || s.frost > 0.0
            || s.absorption_rgb_per_px != [0.0; 3]
            || s.normal_tilt_deg > 0.0;
        let mut opt2 = s.pack_opt2();
        opt2[3] = if photometric { 1.0 } else { 0.0 };
        Self {
            rect: [op.rect.x, op.rect.y, op.rect.width, op.rect.height],
            tint: [op.tint.r, op.tint.g, op.tint.b, op.tint.a],
            params: [
                op.border_radius[0].max(0.0),
                1.0 / width.max(1) as f32,
                1.0 / height.max(1) as f32,
                1.0,
            ],
            surface: [width as f32, height as f32, 1.0, 0.0],
            radius: comp_slot_radius(op.border_radius),
            opt0: s.pack_opt0(),
            opt1: s.pack_opt1(),
            opt2,
            mode_pad: [0.0; 4],
        }
    }
}

/// Physical slab uniforms (matches `PhysU` in `PHYS_WGSL`):
/// size/misc/shadow + slab (a,b,r,p0,p1,tint) + 64 sphere lights.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct PhysLightPod {
    pos: [f32; 4],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct PhysUniforms {
    size: [f32; 4],
    misc: [f32; 4],
    shadow: [f32; 4],
    a: [f32; 4],
    b: [f32; 4],
    r: [f32; 4],
    p0: [f32; 4],
    p1: [f32; 4],
    tint: [f32; 4],
    lights: [PhysLightPod; 64],
}

impl PhysUniforms {
    /// Build from an op; `(w, h)` is the current target size and
    /// `origin` the target-local surface origin (layer offset), so the
    /// slab/lights land in target-local pixels like `@builtin(position)`.
    pub(super) fn from_op(op: &LitGlassOp, w: u32, h: u32, origin: (f32, f32)) -> Self {
        use bitras_core::physical_glass::{pyramid_mip_dims, GlassSlab};
        let o = op.optics.sanitized();
        let mut slab = GlassSlab::from_optics(op.rect, op.border_radius, &o);
        slab.a[0] -= origin.0;
        slab.a[1] -= origin.1;
        if slab.b[2] > 0.0 {
            slab.b[0] -= origin.0;
            slab.b[1] -= origin.1;
        }
        let levels = pyramid_mip_dims(w, h).len().max(1) as f32;
        let st = o.settings.sanitized();
        let mut lights = [PhysLightPod {
            pos: [0.0; 4],
            color: [0.0; 4],
        }; 64];
        let mut count = 0.0f32;
        for (i, l) in op.glass_lights.iter().take(64).enumerate() {
            let ls = l.sanitized();
            lights[i] = PhysLightPod {
                pos: [
                    ls.pos[0] - origin.0,
                    ls.pos[1] - origin.1,
                    ls.pos[2],
                    ls.pos[3],
                ],
                color: ls.color,
            };
            count = (i + 1) as f32;
        }
        Self {
            size: [w as f32, h as f32, 1.0, count],
            misc: [levels, st.env, st.shadow, st.caustic],
            shadow: [
                st.shadow_offset[0],
                st.shadow_offset[1],
                st.shadow_blur,
                0.0,
            ],
            a: slab.a,
            b: slab.b,
            r: slab.r,
            p0: slab.p0,
            p1: slab.p1,
            tint: slab.tint,
            lights,
        }
    }
}

/// 64-byte orthographic projection uniforms (matches `Uniforms` in WGSL).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct ProjUniforms {
    proj: [[f32; 4]; 4],
}

/// Pixel-space ortho projection (y-down) as column-major WGSL mat4.
pub(super) fn ortho_proj(w: f32, h: f32) -> ProjUniforms {
    ProjUniforms {
        proj: [
            [2.0 / w, 0.0, 0.0, 0.0],
            [0.0, -2.0 / h, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0, 1.0],
        ],
    }
}

/// D-31: ortho for a content-sized target whose texel (0, 0) is
/// surface-space `(ox, oy)`; geometry stays in surface coords.
pub(super) fn ortho_proj_offset(w: f32, h: f32, ox: f32, oy: f32) -> ProjUniforms {
    ProjUniforms {
        proj: [
            [2.0 / w, 0.0, 0.0, 0.0],
            [0.0, -2.0 / h, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [-1.0 - 2.0 * ox / w, 1.0 + 2.0 * oy / h, 0.0, 1.0],
        ],
    }
}

pub(super) fn begin_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &'a wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    damage: Option<(u32, u32, u32, u32)>,
) -> wgpu::RenderPass<'a> {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("bitras-pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    // F-031 partial damage: confine every pass to the damage rect.
    if let Some((x, y, w, h)) = damage {
        pass.set_scissor_rect(x, y, w, h);
    }
    pass
}

/// W1: one deferred draw belonging to a contiguous "simple" run (color
/// geometry, clip stencil, image or text draws) that shares a single render
/// pass as long as the target and clip state do not need an encoder-side
/// helper.
pub(super) enum SimpleDraw {
    Range {
        first: u32,
        count: u32,
        stencil_ref: u32,
    },
    Clip {
        first: u32,
        count: u32,
        push: bool,
        stencil_ref: u32,
    },
    Image {
        first: u32,
        bind: ImageBind,
        stencil_ref: u32,
    },
    Text {
        first: u32,
        count: u32,
        sdf: bool,
        color: bool,
        stencil_ref: u32,
    },
}

#[derive(Clone, Copy)]
pub(super) enum ImageBind {
    Atlas {
        nearest: bool,
    },
    Cached {
        handle: u64,
        nearest: bool,
        mipmapped: bool,
    },
}

/// Pass that renders into the color target and carries the clip stencil.
/// The first target pass of a frame clears stencil to 0; every later pass
/// loads it so nested masks persist across the segment splits.
pub(super) fn begin_stencil_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &'a wgpu::TextureView,
    stencil: &'a wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    stencil_load: wgpu::LoadOp<u32>,
    damage: Option<(u32, u32, u32, u32)>,
) -> wgpu::RenderPass<'a> {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("bitras-pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: stencil,
            // Depth is unused; only the stencil aspect carries clip masks.
            depth_ops: None,
            stencil_ops: Some(wgpu::Operations {
                load: stencil_load,
                store: wgpu::StoreOp::Store,
            }),
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    // F-031 partial damage: confine every pass to the damage rect.
    if let Some((x, y, w, h)) = damage {
        pass.set_scissor_rect(x, y, w, h);
    }
    pass
}

pub(super) fn copy_full(
    encoder: &mut wgpu::CommandEncoder,
    src: &wgpu::Texture,
    dst: &wgpu::Texture,
    w: u32,
    h: u32,
) {
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo {
            texture: src,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyTextureInfo {
            texture: dst,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
}

/// Parameters of one named-surface blit (F-124): destination views
/// plus the surface slot/stencil/dims/damage recorded for it.
pub(super) struct SurfaceBlit<'a> {
    pub(super) dst_view: &'a wgpu::TextureView,
    pub(super) dst_stencil: &'a wgpu::TextureView,
    pub(super) slot: usize,
    pub(super) stencil_ref: u32,
    pub(super) dst_dims: (u32, u32, f32, f32),
    pub(super) damage: Option<(u32, u32, u32, u32)>,
}

/// Build the sorted replay event stream (kind 0 = clip, 1 = glass,
/// 2 = image, 3 = text, 4/5 = layer push/pop, 6/7 = mask push/pop,
/// 8 = custom shader, 9/10/11 = surface push/pop/draw); order breaks
/// ties when several events land at one offset.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_events(
    ops: &[GlassOp],
    lit_ops: &[LitGlassOp],
    custom_ops: &[CustomShaderOp],
    surface_ops: &[SurfaceOp],
    clip_ops: &[ClipOp],
    image_ops: &[ImageOp],
    text_ops: &[TextOp],
    layer_ops: &[LayerOp],
    mask_ops: &[MaskOp],
) -> Vec<(usize, u32, u8, usize)> {
    // (vertex offset, command order, kind, index): kind 0 = clip,
    // 1 = glass, 2 = image, 3 = text. Order breaks ties when several
    // events land at one offset.
    let mut events: Vec<(usize, u32, u8, usize)> = Vec::with_capacity(
        ops.len()
            + lit_ops.len()
            + custom_ops.len()
            + surface_ops.len()
            + clip_ops.len()
            + image_ops.len()
            + text_ops.len()
            + layer_ops.len()
            + mask_ops.len(),
    );
    for (i, op) in ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 1, i));
    }
    for (i, op) in lit_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 12, i));
    }
    for (i, op) in clip_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 0, i));
    }
    for (i, op) in image_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 2, i));
    }
    for (i, op) in text_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 3, i));
    }
    // F-039: kind 4 = layer push, 5 = layer pop, 6 = mask push,
    // 7 = mask pop.
    for (i, op) in layer_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, if op.push { 4 } else { 5 }, i));
    }
    for (i, op) in mask_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, if op.push { 6 } else { 7 }, i));
    }
    // F-123: kind 8 = custom shader.
    for (i, op) in custom_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 8, i));
    }
    // F-124: kinds 9/10/11 = surface push/pop/draw.
    for (i, op) in surface_ops.iter().enumerate() {
        events.push((op.vert_offset, op.order, 9 + op.kind, i));
    }
    events.sort_by_key(|&(offset, order, _, _)| (offset, order));
    events
}
