//! WebGPU rendering backend for BITRAS Render.
//!
//! This module provides a WebGPU-based rendering backend using the `wgpu` crate.
//! It implements the [`RenderBackend`] trait from `bitras-core`.
//!
//! # Architecture
//!
//! The WebGPU backend uses:
//! - **Render pipelines**: color, clip stencil, glass composite, sampled
//!   images and glyph-atlas text
//! - **Shaders**: WGSL vertex transformation plus color/sample fragments
//! - **Texture views**: For the render target, glyph atlas and images
//! - **Bind groups**: For uniform buffers and texture bindings
//!
//! # Platform Support
//!
//! Native desktop only (Linux X11/Wayland in this tree), through the
//! platform `wgpu` adapter.
//!
//! Browser/WebAssembly targets are **not supported**: the crate has no
//! `wasm-bindgen`/`web-sys` dependencies, and initialization uses
//! `pollster::block_on`, which is native-only.
//!
//! # Status
//!
//! The backend runs a real `wgpu` pipe: vector/color, clip stencil, glass,
//! sampled images and atlas text all record into one frame and read back to
//! CPU pixels. When no adapter is available, `init` fails and the backend
//! keeps the CPU-side vertices with zero pixels instead of panicking.

use bitras_core::backend::{BackendSurface, FrameTiming, NativeWindowHandles, RenderBackend};
use bitras_core::color::Color;
use bitras_core::command::RenderCommand;
use bitras_core::geometry::{Path2D, Rect};
use bitras_core::scene::ClipRule;

mod pipeline;
use pipeline::{
    frame_pixel_bytes, AtlasUpload, ClipOp, CustomShaderOp, GlassOp, GpuPipe, ImageOp, LayerOp,
    LitGlassOp, MaskOp, SurfaceOp, TextOp,
};

mod shaders;
pub use shaders::{
    BLIT_WGSL, COMPOSITE_WGSL, FULLSCREEN_WGSL, IMAGE_WGSL, KAWASE_WGSL, LIT_COMPOSITE_WGSL,
    PHYS_DOWN_WGSL, PHYS_WGSL, SEP_WGSL, STYLE_WGSL, SURFACE_BLIT_WGSL, TEXT_SDF_WGSL, TEXT_WGSL,
};

mod text;
use text::TextState;

/// WebGPU rendering backend.
///
/// Renders all [`RenderCommand`]s using the WebGPU API via `wgpu`.
/// F-119: DrawSvg tessellation cache budgets (LRU).
const SVG_VERT_CACHE_MAX_ENTRIES: usize = 32;
const SVG_VERT_CACHE_MAX_BYTES: u64 = 64 << 20;
/// D24S8 gives the clip counter 8 bits: 0 is "no clip", so up to 255
/// nested path clips are representable. The counter is a stencil value,
/// not a bitmask; deeper pushes are ignored with one warning.
const MAX_CLIP_DEPTH: u8 = 255;

pub struct WebGpuBackend {
    /// Surface width in pixels.
    width: u32,
    /// Surface height in pixels.
    height: u32,
    /// Per-frame vertex buffer.
    vertices: Vec<f32>,
    /// F-115 (#53): DrawSvg tessellation cache -- (doc Arc ptr,
    /// rect bits, rotation bits, active-matrix bits) -> vertices.
    /// Exact (same verts replayed); rasterization is deferred GPU
    /// replay on these backends, so vertex caching captures the
    /// flatten+tessellate cost that repeats per frame.
    #[allow(clippy::type_complexity)]
    svg_vert_cache: Vec<(
        std::sync::Arc<bitras_core::svg::SvgDocument>,
        [u32; 4],
        u32,
        [u32; 16],
        Vec<f32>,
    )>,
    svg_vert_hits: u64,
    /// Glass composites recorded during `execute`, applied in order.
    ops: Vec<GlassOp>,
    /// Lit-glass composites (opt-in GI path); kept separate so the
    /// legacy glass replay and its cache stay untouched.
    lit_ops: Vec<LitGlassOp>,
    custom_ops: Vec<CustomShaderOp>,
    surface_ops: Vec<SurfaceOp>,
    /// F-039 layer/mask boundary events, replayed in command order.
    layer_ops: Vec<LayerOp>,
    mask_ops: Vec<MaskOp>,
    /// Image draws recorded during `execute` (textured quads, replayed at
    /// their painter position with the active clip).
    image_ops: Vec<ImageOp>,
    /// 8-float vertices for the recorded image quads (`ImageOp::first`
    /// indexes this buffer, not `vertices`).
    image_vertices: Vec<f32>,
    /// F-086 (#62): atlas packer/map + queued pack uploads
    /// (non-MipMap images; overflow falls back to per-image).
    image_atlas_pack: bitras_core::image_store::ShelfPacker,
    image_atlas_map: std::collections::HashMap<u64, (u32, u32, u32, u32)>,
    pending_atlas_uploads: Vec<pipeline::frame::AtlasUploadPack>,
    /// Text runs recorded during `execute` (textured quads replayed at their
    /// painter position with the clip active at record time).
    text_ops: Vec<TextOp>,
    /// Shaping + glyph atlas + 8-float text quads for `DrawTextRun`.
    text: TextState,
    /// Clip-mask triangles (8 floats each, same layout as color verts).
    clip_vertices: Vec<f32>,
    /// Clip push/reset events, replayed with the glass ops in command order.
    clip_ops: Vec<ClipOp>,
    /// Active clip levels, innermost last: `(first_clip_vertex, count)`.
    clip_stack: Vec<(u32, u32)>,
    /// Number of active clip levels.
    clip_depth: u8,
    /// F-031 partial damage union bbox (device px), consumed by end_frame.
    damage_bbox: Option<Rect>,
    /// Translucent-background damage: zero the damage rect first.
    damage_clear_translucent: bool,
    /// WP-22: the caller guaranteed full opaque coverage this
    /// frame (`begin_frame_opaque`), so the first pass may load
    /// instead of clearing the persistent offscreen target.
    frame_opaque: bool,
    /// D5: active text/image/SVG matrix stack pushed by the batcher.
    transform_stack: Vec<[f32; 16]>,
    /// Monotonic command counter, shared by glass and clip events.
    seq: u32,
    /// Live GPU context once [`WebGpuBackend::init`] succeeds.
    gpu: Option<GpuPipe>,
    /// Last read-back frame (zeros until the first GPU frame lands).
    frame_pixels: Vec<u8>,
    /// Last GPU error, if any (rendering keeps previous pixels, no panic).
    gpu_error: Option<String>,
    /// Whether the backend has been initialized.
    initialized: bool,
}

impl WebGpuBackend {
    /// F-086 (#62): place one store image into the shared atlas and
    /// return its remapped UVs (half-texel inset against bleed).
    /// Queues the pixel upload for `render_frame`. `None` -> the
    /// caller falls back to the per-image path (oversize images
    /// and a full atlas both land here; fill-once by design).
    fn atlas_place(&mut self, id: u64, iw: u32, ih: u32, uv_rect: [f32; 4]) -> Option<[f32; 4]> {
        const ATLAS: u32 = 2048;
        let remap = |ax: u32, ay: u32, w: u32, h: u32| -> [f32; 4] {
            [
                (ax as f32 + 0.5 + uv_rect[0] * (w as f32 - 1.0).max(0.0)) / ATLAS as f32,
                (ay as f32 + 0.5 + uv_rect[1] * (h as f32 - 1.0).max(0.0)) / ATLAS as f32,
                (ax as f32 + 0.5 + uv_rect[2] * (w as f32 - 1.0).max(0.0)) / ATLAS as f32,
                (ay as f32 + 0.5 + uv_rect[3] * (h as f32 - 1.0).max(0.0)) / ATLAS as f32,
            ]
        };
        if let Some(&(ax, ay, w, h)) = self.image_atlas_map.get(&id) {
            return Some(remap(ax, ay, w, h));
        }
        if iw > ATLAS || ih > ATLAS {
            return None;
        }
        let (ax, ay) = self.image_atlas_pack.pack(iw, ih)?;
        let (_, _, pixels) = bitras_core::image_store::get_image(id)?;
        self.pending_atlas_uploads
            .push(pipeline::frame::AtlasUploadPack {
                ax,
                ay,
                width: iw,
                height: ih,
                pixels,
            });
        self.image_atlas_map.insert(id, (ax, ay, iw, ih));
        Some(remap(ax, ay, iw, ih))
    }

    /// D5: active matrix, if any.
    fn active_transform(&self) -> Option<[f32; 16]> {
        self.transform_stack.last().copied()
    }

    /// D5: column-major 4x4 multiply (`parent * child`).
    fn compose_transform(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
        let mut out = [0.0f32; 16];
        for col in 0..4 {
            for row in 0..4 {
                let mut sum = 0.0;
                for k in 0..4 {
                    sum += a[k * 4 + row] * b[col * 4 + k];
                }
                out[col * 4 + row] = sum;
            }
        }
        out
    }

    /// D5: transform a 2D point by a column-major matrix.
    fn transform_point(m: &[f32; 16], x: f32, y: f32) -> (f32, f32) {
        let w = m[3] * x + m[7] * y + m[15];
        let w = if w.abs() < 1e-6 { 1.0 } else { w };
        (
            (m[0] * x + m[4] * y + m[12]) / w,
            (m[1] * x + m[5] * y + m[13]) / w,
        )
    }

    /// D5: apply a matrix to every point of a path in place.
    fn with_active_transform<'a>(
        path: &'a bitras_core::geometry::Path2D,
        active: Option<[f32; 16]>,
    ) -> std::borrow::Cow<'a, bitras_core::geometry::Path2D> {
        match active {
            Some(m) => {
                let mut p = path.clone();
                Self::apply_matrix_to_path(&mut p, &m);
                std::borrow::Cow::Owned(p)
            }
            None => std::borrow::Cow::Borrowed(path),
        }
    }

    fn apply_matrix_to_path(path: &mut bitras_core::geometry::Path2D, m: &[f32; 16]) {
        use bitras_core::geometry::PathCommand;
        for cmd in path.commands.iter_mut() {
            match cmd {
                PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => {
                    let (nx, ny) = Self::transform_point(m, *x, *y);
                    *x = nx;
                    *y = ny;
                }
                PathCommand::QuadTo(c1x, c1y, x, y) => {
                    let (a, b) = Self::transform_point(m, *c1x, *c1y);
                    let (c, d) = Self::transform_point(m, *x, *y);
                    *c1x = a;
                    *c1y = b;
                    *x = c;
                    *y = d;
                }
                PathCommand::ConicTo(c1x, c1y, x, y, _w) => {
                    let (a, b) = Self::transform_point(m, *c1x, *c1y);
                    let (c, d) = Self::transform_point(m, *x, *y);
                    *c1x = a;
                    *c1y = b;
                    *x = c;
                    *y = d;
                }
                PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    let (a, b) = Self::transform_point(m, *c1x, *c1y);
                    let (c, d) = Self::transform_point(m, *c2x, *c2y);
                    let (e, f) = Self::transform_point(m, *x, *y);
                    *c1x = a;
                    *c1y = b;
                    *c2x = c;
                    *c2y = d;
                    *x = e;
                    *y = f;
                }
                PathCommand::Close => {}
            }
        }
    }

    /// Create a new WebGPU backend with the given surface dimensions.
    pub fn new(width: u32, height: u32) -> Self {
        // Same representable-frame clamp as the Vulkan backend.
        let (mut width, mut height) = (width, height);
        while frame_pixel_bytes(width, height).is_none() {
            if width >= height && width > 1 {
                width /= 2;
            } else if height > 1 {
                height /= 2;
            } else {
                break;
            }
        }
        Self {
            width,
            height,
            vertices: Vec::with_capacity(4096),
            ops: Vec::new(),
            lit_ops: Vec::new(),
            custom_ops: Vec::new(),
            surface_ops: Vec::new(),
            svg_vert_cache: Vec::new(),
            svg_vert_hits: 0,
            layer_ops: Vec::new(),
            mask_ops: Vec::new(),
            image_ops: Vec::new(),
            image_atlas_pack: bitras_core::image_store::ShelfPacker::new(2048, 2048),
            image_atlas_map: std::collections::HashMap::new(),
            pending_atlas_uploads: Vec::new(),
            image_vertices: Vec::new(),
            text_ops: Vec::new(),
            text: TextState::new(),
            clip_vertices: Vec::new(),
            clip_ops: Vec::new(),
            clip_stack: Vec::new(),
            clip_depth: 0,
            damage_bbox: None,
            damage_clear_translucent: false,
            frame_opaque: false,
            transform_stack: Vec::new(),
            seq: 0,
            gpu: None,
            frame_pixels: frame_pixel_bytes(width, height)
                .map(|n| vec![0u8; n])
                .unwrap_or_default(),
            gpu_error: None,
            initialized: false,
        }
    }

    /// Initialize the real GPU pipe: fallback-capable adapter, device/queue,
    /// and the Kawase + composite + color pipelines.
    ///
    /// `initialized` flips to `true` only on success; on failure the backend
    /// keeps working CPU-side (verts + zero pixels) and the error is kept in
    /// [`WebGpuBackend::gpu_error`].
    pub async fn init(&mut self) -> Result<(), WebGpuError> {
        match GpuPipe::build(self.width, self.height).await {
            Ok(pipe) => {
                self.gpu = Some(pipe);
                self.gpu_error = None;
                self.initialized = true;
                Ok(())
            }
            Err(e) => {
                self.gpu_error = Some(e.to_string());
                Err(e)
            }
        }
    }

    /// Last GPU error, if the pipe failed after init.
    pub fn gpu_error(&self) -> Option<&str> {
        self.gpu_error.as_deref()
    }

    /// Check if the backend is initialized.
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Get the pixel data from the render target.
    ///
    /// Zeros until the first successful GPU frame lands; after that, the
    /// last read-back RGBA8 frame. F-209: a frame that presented to a
    /// window surface skipped its synchronous readback -- this reads
    /// it back on demand (`readback_now`, the `&self` twin of
    /// Vulkan's `finish_pending`) so callers always observe the
    /// frame they just submitted.
    pub fn pixels(&self) -> (u32, u32, Vec<u8>) {
        (self.width, self.height, self.live_pixels())
    }

    /// Newest frame bytes: the on-demand readback while a
    /// present-path frame is pending, else the last published frame.
    fn live_pixels(&self) -> Vec<u8> {
        if let Some(pipe) = self.gpu.as_ref() {
            if pipe.readback_pending() {
                let _ = pipe.readback_now();
            }
            return pipe.pixels_cloned();
        }
        self.frame_pixels.clone()
    }

    /// Get the WGSL shader source for the main render pipeline.
    pub fn shader_source() -> &'static str {
        r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

struct Uniforms {
    projection: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

@vertex
fn vs_main(
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
) -> VertexOutput {
    var output: VertexOutput;
    output.position = uniforms.projection * vec4<f32>(position, 0.0, 1.0);
    output.color = color;
    output.uv = uv;
    return output;
}

fn bayer8(px: vec2<f32>) -> f32 {
    let m = array<u32, 64>(
        0u,32u,8u,40u,2u,34u,10u,42u, 48u,16u,56u,24u,50u,18u,58u,26u,
        12u,44u,4u,36u,14u,46u,6u,38u, 60u,28u,52u,20u,62u,30u,54u,22u,
        3u,35u,11u,43u,1u,33u,9u,41u, 51u,19u,59u,27u,49u,17u,57u,25u,
        15u,47u,7u,39u,13u,45u,5u,37u, 63u,31u,55u,23u,61u,29u,53u,21u);
    let ix = u32(px.x) & 7u;
    let iy = u32(px.y) & 7u;
    return (f32(m[iy * 8u + ix]) + 0.5) / 64.0;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    var c = input.color;
    if (input.uv.x > 0.5) {
        let b = bayer8(input.position.xy);
        c = vec4<f32>(clamp(c.rgb + vec3<f32>(b - 0.5) / 255.0, vec3<f32>(0.0), vec3<f32>(1.0)), c.a);
    }
    return c;
}
"#
    }
}

impl BackendSurface for WebGpuBackend {
    fn name(&self) -> &'static str {
        "BITRAS Render (WebGPU)"
    }

    fn load_font_data(&mut self, data: &[u8]) {
        let _ = bitras_fonts::load_font_data(data.to_vec());
    }

    fn take_frame_timing(&mut self) -> FrameTiming {
        // F-217 (eval D-36): parity with the Vulkan backend -- WebGPU
        // has no per-phase GPU timers yet, so report the same cache
        // counters (stats feed only the compositor's frame log, never
        // rendering). The synchronous copy-path readback remains;
        // the present path skips it since F-209.
        FrameTiming {
            glyph_cache_entries: self.text.glyph_cache.len(),
            glyph_cache_bytes: self.text.glyph_cache.len() as u64 * 16,
            shape_cache_entries: 0,
            shape_cache_bytes: 0,
            layout_cache_hits: self.text.layout_cache_hits,
            layout_cache_misses: self.text.layout_cache_misses,
            ..FrameTiming::default()
        }
    }

    fn copy_framebuffer(&self, dst: &mut [u8]) -> bool {
        // Compare against the actual published frame (the pipe owns it):
        // reachable sizes always match the surface size, so this only
        // refuses instead of panicking if they ever diverge.
        let src = self.live_pixels();
        if dst.len() != src.len() {
            return false;
        }
        dst.copy_from_slice(&src);
        true
    }

    /// WP-22: fused BGRA copy -- swap R<->B while copying out of the
    /// published RGBA frame, avoiding the default implementation's
    /// second full-surface pass over `dst`.
    fn copy_framebuffer_bgra(&self, dst: &mut [u8]) -> bool {
        let src = self.live_pixels();
        if dst.len() != src.len() {
            return false;
        }
        for (d, s) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<4>().0.iter())
        {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
        true
    }

    /// F-209: attach a native window surface for direct present
    /// (the compositor drives it via `present_to_window` with
    /// `present_path = "webgpu"`; failures stay on copy present).
    ///
    /// # Safety
    /// `handles` must have been built from a window that outlives the
    /// attached surface; see [`BackendSurface::attach_window_surface`].
    unsafe fn attach_window_surface(&mut self, handles: &NativeWindowHandles) -> bool {
        match self.gpu.as_mut() {
            // SAFETY: forwarded unchanged; the caller upholds the
            // window-lifetime contract and `GpuPipe` re-validates.
            Some(pipe) => unsafe { pipe.attach_window_surface(handles) },
            None => false,
        }
    }

    /// F-209: detach the attached window surface (if any) and return to
    /// the copy present path. Called when the owning window surface is
    /// dropped so a different live window can attach.
    fn detach_window_surface(&mut self) {
        if let Some(pipe) = self.gpu.as_mut() {
            pipe.detach_window_surface();
        }
    }

    fn window_present_capable(&self) -> bool {
        self.gpu
            .as_ref()
            .is_some_and(|pipe| pipe.window_present_capable())
    }

    fn present_to_window(&mut self, width: u32, height: u32) -> bool {
        match self.gpu.as_mut() {
            Some(pipe) => pipe.present_to_window(width, height),
            None => false,
        }
    }

    /// F-031 partial damage: preserve the target (first pass loads
    /// instead of clearing) and scissor every pass to the damage rect.
    fn begin_frame_damage(&mut self, damage: &[Rect]) -> bool {
        self.begin_frame();
        let mut bbox: Option<Rect> = None;
        for r in damage {
            if r.width <= 0.0 || r.height <= 0.0 {
                continue;
            }
            bbox = Some(match bbox {
                None => *r,
                Some(b) => {
                    let x0 = b.x.min(r.x);
                    let y0 = b.y.min(r.y);
                    let x1 = (b.x + b.width).max(r.x + r.width);
                    let y1 = (b.y + b.height).max(r.y + r.height);
                    Rect::new(x0, y0, x1 - x0, y1 - y0)
                }
            });
        }
        self.damage_bbox = bbox;
        self.damage_clear_translucent = false;
        bbox.is_some()
    }

    /// Translucent-background damage (iced parity): the frame pipe
    /// copies a transparent texture over the damage rect before the
    /// replay, so translucent content cannot double-blend stale
    /// pixels. Opaque backgrounds keep the preserved-frame path.
    fn begin_frame_damage_with_background(
        &mut self,
        damage: &[Rect],
        background_translucent: bool,
    ) -> bool {
        let honored = self.begin_frame_damage(damage);
        self.damage_clear_translucent = honored && background_translucent;
        honored
    }

    fn encode_frame_png(&self) -> Option<Vec<u8>> {
        // No PNG encoder in this crate (wgpu-only dependency set).
        None
    }

    fn new_offscreen(&self, width: u32, height: u32) -> Option<Box<dyn BackendSurface>> {
        let mut backend = WebGpuBackend::new(width, height);
        if pollster::block_on(backend.init()).is_ok() {
            Some(Box::new(backend))
        } else {
            None
        }
    }
}

impl RenderBackend for WebGpuBackend {
    fn begin_frame(&mut self) {
        // A full atlas is reclaimed here, before any quad is recorded. Doing
        // it mid-frame would invalidate UVs already queued for upload.
        self.text.reset_atlas_if_full();
        self.vertices.clear();
        self.clip_vertices.clear();
        self.ops.clear();
        self.lit_ops.clear();
        self.custom_ops.clear();
        self.surface_ops.clear();
        self.layer_ops.clear();
        self.mask_ops.clear();
        self.image_ops.clear();
        self.image_vertices.clear();
        self.text_ops.clear();
        self.text.text_vertices.clear();
        self.text.layout_cache_hits = 0;
        self.text.layout_cache_misses = 0;
        self.clip_ops.clear();
        self.clip_stack.clear();
        self.clip_depth = 0;
        self.damage_bbox = None;
        self.damage_clear_translucent = false;
        self.frame_opaque = false;
        self.transform_stack.clear();
        self.seq = 0;
    }

    fn begin_frame_opaque(&mut self) {
        self.begin_frame();
        self.frame_opaque = true;
    }

    fn end_frame(&mut self) {
        // Run the recorded frame on the GPU when initialized; otherwise the
        // CPU-side verts stand alone and pixels stay as they were (no panic).
        if let Some(pipe) = self.gpu.as_mut() {
            let atlas_rects = self.text.atlas.take_dirty();
            let atlas = AtlasUpload {
                data: &self.text.atlas.data,
                w: self.text.atlas.w,
                h: self.text.atlas.h,
                rects: atlas_rects,
            };
            let color_atlas_rects = self.text.color_atlas.take_dirty();
            let color_atlas = AtlasUpload {
                data: &self.text.color_atlas.data,
                w: self.text.color_atlas.w,
                h: self.text.color_atlas.h,
                rects: color_atlas_rects,
            };
            // L12: snapshot (do not consume) damage state until the
            // frame has rendered, so a failed render keeps it for
            // the encoding uploads/present below to retry against.
            let damage = self.damage_bbox.and_then(|r| {
                let x0 = (r.x.floor().max(0.0)) as u32;
                let y0 = (r.y.floor().max(0.0)) as u32;
                let x1 = ((r.x + r.width).ceil().max(0.0) as u32).min(self.width);
                let y1 = ((r.y + r.height).ceil().max(0.0) as u32).min(self.height);
                (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
            });
            let clear_damage = self.damage_clear_translucent;
            let skip_clear = self.frame_opaque;
            pipe.render_frame(pipeline::FrameInputs {
                verts: &self.vertices,
                clip_verts: &self.clip_vertices,
                text_verts: &self.text.text_vertices,
                image_verts: &self.image_vertices,
                atlas: &atlas,
                color_atlas: &color_atlas,
                ops: &self.ops,
                lit_ops: &self.lit_ops,
                custom_ops: &self.custom_ops,
                surface_ops: &self.surface_ops,
                clip_ops: &self.clip_ops,
                image_ops: &self.image_ops,
                text_ops: &self.text_ops,
                layer_ops: &self.layer_ops,
                mask_ops: &self.mask_ops,
                damage,
                atlas_uploads: &mut self.pending_atlas_uploads,
                clear_damage,
                skip_clear,
            });
            self.damage_bbox = None;
            self.damage_clear_translucent = false;
            self.frame_opaque = false;
            // W2: the pipe owns the published frame; `live_pixels` reads
            // it directly (no per-frame Vec copy into `frame_pixels`).
        }
    }

    fn execute(&mut self, commands: &[RenderCommand]) {
        // F-110: command-prefix hash for glass cache keys (only
        // maintained when the stream contains glass/backdrop ops).
        let track_hash = commands.iter().any(|c| {
            matches!(
                c,
                RenderCommand::DrawGlass { .. }
                    | RenderCommand::DrawLitGlass { .. }
                    | RenderCommand::BackdropFilter { .. }
            )
        });
        let mut cmd_hash: u64 = if track_hash { 0xcbf29ce484222325 } else { 0 };
        // Damage culling: skip recording commands whose bounds miss
        // the damage bbox (state commands with no bounds always run).
        // The glass prefix hash still advances over culled commands.
        let damage_bounds: Option<Vec<Option<Rect>>> = self
            .damage_bbox
            .is_some()
            .then(|| bitras_core::render_graph::command_bounds(commands));
        for (idx, cmd) in commands.iter().enumerate() {
            if let Some(bounds) = &damage_bounds {
                if let Some(r) = bounds[idx] {
                    let bb = self.damage_bbox.expect("damage bounds imply bbox");
                    let (x0, y0) = (bb.x, bb.y);
                    let (x1, y1) = (bb.x + bb.width, bb.y + bb.height);
                    if !(matches!(
                        cmd,
                        RenderCommand::DrawTextRunOnPath { .. }
                            | RenderCommand::DrawSvg { .. }
                            | RenderCommand::DrawGlass { .. }
                            | RenderCommand::BackdropFilter { .. }
                            | RenderCommand::DrawShadow { .. }
                    ) || (r.x - 4.0 < x1
                        && r.x + r.width + 4.0 > x0
                        && r.y - 4.0 < y1
                        && r.y + r.height + 4.0 > y0))
                    {
                        if track_hash {
                            cmd_hash = bitras_core::command::hash_render_command(cmd_hash, cmd);
                        }
                        continue;
                    }
                }
            }
            match cmd {
                RenderCommand::FillRect {
                    rect,
                    color,
                    border_radius,
                } => {
                    self.emit_rect_verts(rect, color, border_radius);
                }
                RenderCommand::FillGradient {
                    rect,
                    gradient,
                    border_radius,
                } => {
                    self.emit_gradient_verts(rect, gradient, border_radius);
                }
                RenderCommand::FillGradientTransformed {
                    rect,
                    gradient,
                    border_radius,
                    transform,
                } => {
                    self.emit_transformed_gradient_verts(rect, gradient, border_radius, transform);
                }
                RenderCommand::StrokeRect {
                    rect,
                    color,
                    width,
                    border_radius,
                } => {
                    self.emit_stroke_rect_verts(rect, color, *width, border_radius);
                }
                RenderCommand::DrawTextRun {
                    text,
                    rect,
                    font,
                    font_size,
                    color,
                    horizontal_align,
                    vertical_align,
                    direction,
                    line_height,
                    wrapping,
                    letter_spacing,
                    ellipsize,
                    spans,
                    fill_gradient,
                    sdf,
                    hinting,
                    pattern_fill,
                } => {
                    // Shape + rasterize into the glyph atlas and emit textured
                    // quads. Record where they belong in the command stream so
                    // painter order and the clip active at draw time survive.
                    let first = (self.text.text_vertices.len() / 8) as u32;
                    let transform = self.active_transform();
                    self.text.render_text_run(
                        text,
                        *rect,
                        font,
                        *font_size,
                        *color,
                        *horizontal_align,
                        *vertical_align,
                        *direction,
                        *line_height,
                        *wrapping,
                        *letter_spacing,
                        *ellipsize,
                        spans,
                        transform,
                        fill_gradient.as_ref(),
                        *sdf,
                        *hinting,
                        *pattern_fill,
                        None,
                    );
                    let count = (self.text.text_vertices.len() / 8) as u32 - first;
                    if count > 0 {
                        let order = self.next_order();
                        let segments = self.text.text_color_segments.clone();
                        if segments.is_empty() {
                            self.text_ops.push(TextOp {
                                first,
                                count,
                                vert_offset: self.vertices.len() / 8,
                                order,
                                sdf: *sdf,
                                color: false,
                            });
                        } else {
                            for (seg_first, seg_count, seg_color) in segments {
                                self.text_ops.push(TextOp {
                                    first: first + seg_first,
                                    count: seg_count,
                                    vert_offset: self.vertices.len() / 8,
                                    order,
                                    sdf: *sdf && !seg_color,
                                    color: seg_color,
                                });
                            }
                        }
                    }
                }
                // F-131: text on a path (per-glyph arc placement).
                RenderCommand::DrawTextRunOnPath {
                    text,
                    rect,
                    font,
                    font_size,
                    color,
                    path,
                    start_offset,
                    right_side,
                } => {
                    let first = (self.text.text_vertices.len() / 8) as u32;
                    let transform = self.active_transform();
                    self.text.render_text_run(
                        text,
                        *rect,
                        font,
                        *font_size,
                        *color,
                        bitras_core::scene::TextAlign::Left,
                        bitras_core::scene::VerticalAlign::Baseline,
                        bitras_core::scene::TextDirection::Auto,
                        None,
                        bitras_core::scene::TextWrap::None,
                        0.0,
                        bitras_core::scene::EllipsizeMode::Off,
                        &[],
                        transform,
                        None,
                        false,
                        bitras_core::scene::TextHinting::Default,
                        None,
                        Some((path, *start_offset, *right_side)),
                    );
                    let count = (self.text.text_vertices.len() / 8) as u32 - first;
                    if count > 0 {
                        let order = self.next_order();
                        let segments = self.text.text_color_segments.clone();
                        if segments.is_empty() {
                            self.text_ops.push(TextOp {
                                first,
                                count,
                                vert_offset: self.vertices.len() / 8,
                                order,
                                sdf: false,
                                color: false,
                            });
                        } else {
                            for (seg_first, seg_count, seg_color) in segments {
                                self.text_ops.push(TextOp {
                                    first: first + seg_first,
                                    count: seg_count,
                                    vert_offset: self.vertices.len() / 8,
                                    order,
                                    sdf: false,
                                    color: seg_color,
                                });
                            }
                        }
                    }
                }
                RenderCommand::DrawImage {
                    rect,
                    handle,
                    opacity,
                    rotation,
                    // F-010: NEAREST binds the twin bind group.
                    filter,
                    // F-069: UV subrect for repeat/nine-slice cells.
                    uv_rect,
                } => {
                    // Missing / malformed images draw nothing (software and
                    // OpenGL skip them too); the white placeholder this arm
                    // used to emit was silent wrong output.
                    if !rect.x.is_finite()
                        || !rect.y.is_finite()
                        || !rect.width.is_finite()
                        || !rect.height.is_finite()
                        || rect.width <= 0.0
                        || rect.height <= 0.0
                    {
                        continue;
                    }
                    // D19: dims lookup also refreshes the LRU clock.
                    let dims = bitras_core::image_store::get_image_dims(handle.0);
                    let Some((iw, ih)) = dims else {
                        continue;
                    };
                    if iw == 0 || ih == 0 {
                        continue;
                    }
                    // F-086 (#62): atlas placement for non-MipMap draws
                    // (overflow falls back to the per-image path).
                    let mipmapped = matches!(filter, bitras_core::scene::ImageFilter::MipMap);
                    let (eff_uv, atlas_op) = if mipmapped {
                        (*uv_rect, false)
                    } else {
                        match self.atlas_place(handle.0, iw, ih, *uv_rect) {
                            Some(uv) => (uv, true),
                            None => (*uv_rect, false),
                        }
                    };

                    let a = opacity.clamp(0.0, 1.0);
                    let (x, y, w, h) = (rect.x, rect.y, rect.width, rect.height);
                    let first = (self.image_vertices.len() / 8) as u32;
                    // D5: transform all four quad corners in local space; a
                    // diagonal-only AABB would silently drop rotation.
                    // F-008: compose the image rotation (about the
                    // destination center) with the active node transform.
                    let m = match (
                        self.active_transform(),
                        rect.rotation_about_center(*rotation),
                    ) {
                        (Some(active), Some(r)) => {
                            Some(bitras_core::geometry::mat4_mul(&active, &r))
                        }
                        (Some(active), None) => Some(active),
                        (None, Some(r)) => Some(r),
                        (None, None) => None,
                    };
                    let map = |px: f32, py: f32| match m {
                        Some(m) => Self::transform_point(&m, px, py),
                        None => (px, py),
                    };
                    let (tl_x, tl_y) = map(x, y);
                    let (tr_x, tr_y) = map(x + w, y);
                    let (br_x, br_y) = map(x + w, y + h);
                    let (bl_x, bl_y) = map(x, y + h);
                    // pos.xy, color.rgba (rgb = bicubic texel/flag pack
                    // F-077; alpha = opacity), uv.xy. F-069: uv from uv_rect.
                    // F-086: eff_uv is atlas-remapped when atlas_op.
                    let [u0, v0, u1, v1] = eff_uv;
                    let (cr, cg, cb) = match filter {
                        bitras_core::scene::ImageFilter::Bicubic => {
                            if atlas_op {
                                (1.0 / 2048.0, 1.0 / 2048.0, 1.0)
                            } else {
                                (1.0 / iw as f32, 1.0 / ih as f32, 1.0)
                            }
                        }
                        _ => (1.0, 1.0, 0.0),
                    };
                    let verts: [f32; 48] = [
                        tl_x, tl_y, cr, cg, cb, a, u0, v0, // TL
                        tr_x, tr_y, cr, cg, cb, a, u1, v0, // TR
                        br_x, br_y, cr, cg, cb, a, u1, v1, // BR
                        tl_x, tl_y, cr, cg, cb, a, u0, v0, // TL
                        br_x, br_y, cr, cg, cb, a, u1, v1, // BR
                        bl_x, bl_y, cr, cg, cb, a, u0, v1, // BL
                    ];
                    self.image_vertices.extend_from_slice(&verts);
                    let order = self.next_order();
                    self.image_ops.push(ImageOp {
                        handle: handle.0,
                        nearest: matches!(filter, bitras_core::scene::ImageFilter::Nearest),
                        mipmapped,
                        atlas: atlas_op,
                        first,
                        vert_offset: self.vertices.len() / 8,
                        order,
                    });
                }
                RenderCommand::DrawShadow { rect, shadow } => {
                    // Raven models a shadow as an SDF feather
                    // (`1 - smoothstep(-blur, blur, d)`); the vertex-colour
                    // pipeline has no per-fragment shadow shader, so bake the
                    // same field into concentric rings. A solid rect here
                    // ignored `blur_radius` entirely.
                    let mesh = bitras_core::shadow::shadow_mesh_styled(
                        *rect,
                        shadow.color,
                        shadow.blur_radius,
                        shadow.style,
                    );
                    for v in mesh {
                        self.vertices.extend_from_slice(&[
                            v.x, v.y, v.color.r, v.color.g, v.color.b, v.color.a, 0.0, 0.0,
                        ]);
                    }
                }
                RenderCommand::DrawGlass {
                    rect,
                    tint,
                    blur_radius,
                    border_radius,
                } => {
                    // No tint verts: the glass rect is a GPU op (Kawase blur
                    // of the backdrop-so-far + SDF/tint composite), applied in
                    // order during `end_frame`. Without init the op is kept
                    // but has no visible effect (documented fallback).
                    let order = self.next_order();
                    self.ops.push(GlassOp {
                        rect: *rect,
                        tint: *tint,
                        blur_radius: *blur_radius,
                        border_radius: *border_radius,
                        vert_offset: self.vertices.len() / 8,
                        order,
                        fresnel: true,
                        backdrop_key: cmd_hash,
                    });
                }
                RenderCommand::DrawLitGlass {
                    rect,
                    tint,
                    blur_radius,
                    border_radius,
                    optics,
                    fluence_grid,
                    glass_lights,
                } => {
                    // Opt-in GI path: same backdrop blur, separate
                    // 144-byte composite with the fluence grid. The
                    // grid is cloned so the replay owns it.
                    let order = self.next_order();
                    self.lit_ops.push(LitGlassOp {
                        rect: *rect,
                        tint: *tint,
                        blur_radius: *blur_radius,
                        border_radius: *border_radius,
                        vert_offset: self.vertices.len() / 8,
                        order,
                        backdrop_key: cmd_hash,
                        optics: optics.sanitized(),
                        fluence_grid: fluence_grid.clone(),
                        glass_lights: glass_lights.clone(),
                    });
                }
                // F-124: named-surface boundary/draw events.
                RenderCommand::PushSurface { slot } => {
                    let order = self.next_order();
                    self.surface_ops.push(SurfaceOp {
                        kind: 0,
                        slot: *slot,
                        vert_offset: self.vertices.len() / 8,
                        order,
                    });
                }
                RenderCommand::PopSurface => {
                    let order = self.next_order();
                    self.surface_ops.push(SurfaceOp {
                        kind: 1,
                        slot: 0,
                        vert_offset: self.vertices.len() / 8,
                        order,
                    });
                }
                RenderCommand::DrawSurface { slot } => {
                    let order = self.next_order();
                    self.surface_ops.push(SurfaceOp {
                        kind: 2,
                        slot: *slot,
                        vert_offset: self.vertices.len() / 8,
                        order,
                    });
                }
                // F-123: custom WGSL shader (recorded; compiled
                // lazily in the frame pipe, skipped when invalid).
                RenderCommand::DrawCustomShader {
                    rect,
                    wgsl,
                    uniforms,
                } => {
                    let order = self.next_order();
                    self.custom_ops.push(CustomShaderOp {
                        rect: *rect,
                        wgsl: wgsl.clone(),
                        uniforms: *uniforms,
                        vert_offset: self.vertices.len() / 8,
                        order,
                    });
                }
                // F-064: backdrop filter rides the glass op with a
                // fully transparent tint (identity blur composite).
                RenderCommand::BackdropFilter {
                    rect,
                    blur_radius,
                    border_radius,
                } => {
                    let order = self.next_order();
                    self.ops.push(GlassOp {
                        rect: *rect,
                        tint: bitras_core::color::Color::rgba(0.0, 0.0, 0.0, 0.0),
                        blur_radius: *blur_radius,
                        border_radius: *border_radius,
                        vert_offset: self.vertices.len() / 8,
                        order,
                        fresnel: false,
                        backdrop_key: cmd_hash,
                    });
                }
                RenderCommand::FillPath { path, color, rule } => {
                    let path = Self::with_active_transform(path, self.active_transform());
                    self.emit_fill_path_verts(&path, color, *rule);
                }
                RenderCommand::StrokePath { path, stroke } => {
                    self.emit_stroke_path_verts(path, stroke);
                }
                RenderCommand::DrawSvg {
                    rect,
                    document,
                    rotation,
                } => {
                    // WP-04 root clip (balanced push/pop): SVG
                    // elements overflowing the viewBox must not
                    // paint outside the destination rect.
                    let pushed_svg_clip = self.push_svg_clip(rect, *rotation);
                    // Flatten once in core so SVG geometry and group opacity
                    // match the path renderers on every backend. Gradient
                    // paints arrive as separate FillGradient commands via
                    // `render_graph::svg_split`; solid shapes are tessellated
                    // with the same FillPath/StrokePath pipeline used by
                    // regular vector nodes.
                    // F-115 (#53): tessellation cache -- primitives are a
                    // pure function of (document, rect, rotation, active
                    // matrix), so replaying cached vertices is exact.
                    let active = self.active_transform();
                    // L10: the cache keeps the Arc itself alive so a
                    // freed document's address can never alias a new one.
                    let cache_key = (
                        [
                            rect.x.to_bits(),
                            rect.y.to_bits(),
                            rect.width.to_bits(),
                            rect.height.to_bits(),
                        ],
                        rotation.to_bits(),
                        active.map(|m| m.map(f32::to_bits)).unwrap_or([0; 16]),
                    );
                    // F-119: LRU touch on hit (was: clear-all at 8).
                    let hit_pos = self.svg_vert_cache.iter().position(|(doc, r, rot, m, _)| {
                        std::sync::Arc::ptr_eq(doc, document)
                            && *r == cache_key.0
                            && *rot == cache_key.1
                            && *m == cache_key.2
                    });
                    let cached = match hit_pos {
                        Some(pos) => {
                            let entry = self.svg_vert_cache.remove(pos);
                            let verts = entry.4.clone();
                            self.svg_vert_cache.push(entry);
                            Some(verts)
                        }
                        None => None,
                    };
                    if let Some(verts) = cached {
                        self.svg_vert_hits += 1;
                        self.vertices.extend_from_slice(&verts);
                    } else {
                        let vert_start = self.vertices.len();
                        for mut prim in document.primitives(rect, *rotation) {
                            // D5: primitives arrive in destination space; apply
                            // the node matrix before tessellation.
                            let mut stroke_scale = 1.0f32;
                            if let Some(m) = &active {
                                Self::apply_matrix_to_path(&mut prim.path, m);
                                stroke_scale = (m[0] * m[5] - m[1] * m[4]).abs().sqrt().max(1e-6);
                            }
                            if let Some(fill) = prim.fill {
                                self.emit_fill_path_verts(&prim.path, &fill, prim.rule);
                            }
                            if let Some((color, width)) = prim.stroke {
                                // D18/F-019: SVG strokes honour linecap,
                                // linejoin and dasharray; primitives carry the
                                // dash in destination space, so scale it with
                                // the node matrix like the width.
                                let dash = prim.dash.as_ref().map(|d| d.scaled(stroke_scale));
                                self.emit_svg_stroke_verts(
                                    &prim.path,
                                    &color,
                                    width * stroke_scale,
                                    prim.line_cap,
                                    prim.line_join,
                                    prim.miter_limit,
                                    dash.as_ref(),
                                );
                            }
                        }
                        if self.vertices.len() > vert_start
                            && self.vertices.len() - vert_start <= 1_000_000
                        {
                            // F-119: byte-budgeted LRU eviction.
                            let cost = (self.vertices.len() - vert_start) as u64 * 4;
                            if cost <= SVG_VERT_CACHE_MAX_BYTES {
                                let mut total: u64 = self
                                    .svg_vert_cache
                                    .iter()
                                    .map(|e| e.4.len() as u64 * 4)
                                    .sum();
                                while !self.svg_vert_cache.is_empty()
                                    && (self.svg_vert_cache.len() >= SVG_VERT_CACHE_MAX_ENTRIES
                                        || total + cost > SVG_VERT_CACHE_MAX_BYTES)
                                {
                                    total -= self.svg_vert_cache.remove(0).4.len() as u64 * 4;
                                }
                                self.svg_vert_cache.push((
                                    document.clone(),
                                    cache_key.0,
                                    cache_key.1,
                                    cache_key.2,
                                    self.vertices[vert_start..].to_vec(),
                                ));
                            }
                        }
                    }
                    if pushed_svg_clip {
                        self.pop_svg_clip();
                    }
                }
                RenderCommand::PushLayer {
                    opacity,
                    blend,
                    blur,
                    offset,
                    morphology,
                    convolve,
                    turbulence,
                    displacement,
                    lighting,
                    mask_style,
                    rect,
                } => {
                    let order = self.next_order();
                    self.layer_ops.push(LayerOp {
                        push: true,
                        opacity: *opacity,
                        blend: *blend,
                        blur: *blur,
                        offset: *offset,
                        morphology: *morphology,
                        convolve: convolve.map(|c| c.sanitized()),
                        turbulence: turbulence.map(|t| t.sanitized()),
                        displacement: displacement.map(|d| d.sanitized()),
                        lighting: *lighting,
                        mask_style: *mask_style,
                        rect: *rect,
                        vert_offset: self.vertices.len() / 8,
                        order,
                    });
                }
                RenderCommand::PopLayer => {
                    let order = self.next_order();
                    self.layer_ops.push(LayerOp {
                        push: false,
                        opacity: 1.0,
                        blend: bitras_core::scene::BlendMode::SourceOver,
                        blur: 0.0,
                        offset: [0.0, 0.0],
                        morphology: None,
                        convolve: None,
                        turbulence: None,
                        displacement: None,
                        lighting: None,
                        mask_style: bitras_core::scene::MaskStyle::Normal,
                        rect: None,
                        vert_offset: self.vertices.len() / 8,
                        order,
                    });
                }
                RenderCommand::PushMask { alpha } => {
                    let order = self.next_order();
                    self.mask_ops.push(MaskOp {
                        push: true,
                        alpha: *alpha,
                        vert_offset: self.vertices.len() / 8,
                        order,
                    });
                }
                RenderCommand::PopMask => {
                    let order = self.next_order();
                    self.mask_ops.push(MaskOp {
                        push: false,
                        alpha: false,
                        vert_offset: self.vertices.len() / 8,
                        order,
                    });
                }
                RenderCommand::PushTransform { matrix } => {
                    let composed = match self.active_transform() {
                        Some(parent) => Self::compose_transform(parent, *matrix),
                        None => *matrix,
                    };
                    self.transform_stack.push(composed);
                }
                RenderCommand::PopTransform => {
                    self.transform_stack.pop();
                }
                RenderCommand::SetClipPath { path, rule, op } => {
                    // One stencil level per clip: push increments the mask
                    // only where the current level already passes, reset
                    // decrements every active level. Content tests `== depth`,
                    // so nested clips intersect exactly. D24S8 has an
                    // 8-bit counter, so 255 levels fit; deeper clips are
                    // ignored.
                    // F-134 (F-01): deeper clips ignored, frame continues.
                    if self.clip_depth == MAX_CLIP_DEPTH {
                        static WARNED: std::sync::Once = std::sync::Once::new();
                        WARNED.call_once(|| {
                            bitras_core::bitras_warn!(
                                "[bitras/webgpu] clip nesting deeper than {MAX_CLIP_DEPTH}; SetClipPath ignored"
                            );
                        });
                    } else {
                        let first = (self.clip_vertices.len() / 8) as u32;
                        // F-065: Difference subtracts = intersect with
                        // the inverse rule (frame-cover emission).
                        let eff_rule = if *op == bitras_core::scene::ClipCombine::Difference {
                            rule.inverse()
                        } else {
                            *rule
                        };
                        self.emit_clip_mask_verts(path, eff_rule);
                        let count = (self.clip_vertices.len() / 8) as u32 - first;
                        let order = self.next_order();
                        self.clip_ops.push(ClipOp {
                            push: true,
                            first,
                            count,
                            vert_offset: self.vertices.len() / 8,
                            order,
                        });
                        self.clip_stack.push((first, count));
                        self.clip_depth += 1;
                    }
                }
                RenderCommand::ResetClipPath => {
                    // "Back to the full surface", not "pop one level":
                    // unwind every active mask, innermost first.
                    while let Some((first, count)) = self.clip_stack.pop() {
                        let order = self.next_order();
                        self.clip_ops.push(ClipOp {
                            push: false,
                            first,
                            count,
                            vert_offset: self.vertices.len() / 8,
                            order,
                        });
                    }
                    self.clip_depth = 0;
                }
            }
            if track_hash {
                cmd_hash = bitras_core::command::hash_render_command(cmd_hash, cmd);
            }
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        let Some(bytes) = frame_pixel_bytes(width, height) else {
            bitras_core::bitras_warn!(
                "[bitras/webgpu] resize rejected: {}x{} exceeds CPU surface budget",
                width,
                height
            );
            return;
        };
        if let Some(pipe) = self.gpu.as_mut() {
            if let Err(e) = pipe.resize(width, height) {
                bitras_core::bitras_warn!("[bitras/webgpu] resize rejected: {e}");
                return;
            }
        }
        self.width = width;
        self.height = height;
        self.frame_pixels = vec![0u8; bytes];
    }

    fn surface_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn pixels(&self) -> (u32, u32, Vec<u8>) {
        WebGpuBackend::pixels(self)
    }
}

impl WebGpuBackend {
    /// Emit rectangle vertices for a solid fill.
    fn emit_rect_verts(&mut self, rect: &Rect, color: &Color, border_radius: &[f32; 4]) {
        if border_radius.iter().any(|&r| r > 0.5) {
            self.emit_rounded_rect_verts(rect, color, border_radius);
            return;
        }
        let x = rect.x;
        let y = rect.y;
        let w = rect.width;
        let h = rect.height;
        let (r, g, b, a) = (color.r, color.g, color.b, color.a);

        // Two triangles: 6 vertices x 8 floats each (x, y, r, g, b, a, u, v)
        let verts = [
            x,
            y,
            r,
            g,
            b,
            a,
            0.0,
            0.0,
            x + w,
            y,
            r,
            g,
            b,
            a,
            1.0,
            0.0,
            x + w,
            y + h,
            r,
            g,
            b,
            a,
            1.0,
            1.0,
            x,
            y,
            r,
            g,
            b,
            a,
            0.0,
            0.0,
            x + w,
            y + h,
            r,
            g,
            b,
            a,
            1.0,
            1.0,
            x,
            y + h,
            r,
            g,
            b,
            a,
            0.0,
            1.0,
        ];
        self.vertices.extend_from_slice(&verts);
    }

    /// Emit a border ring for `StrokeRect`.
    ///
    /// Square corners match OpenGL's four inset edges; rounded corners follow
    /// the same centered path stroke OpenGL uses. The old arm emitted a filled
    /// rect, so every bordered node covered its own interior.
    fn emit_stroke_rect_verts(
        &mut self,
        rect: &Rect,
        color: &Color,
        width: f32,
        border_radius: &[f32; 4],
    ) {
        if !width.is_finite() || width <= 0.0 {
            return;
        }
        let fit = rect.width.min(rect.height).abs() * 0.5;
        let radii = border_radius.map(|r| {
            if r.is_finite() {
                r.max(0.0).min(fit)
            } else {
                0.0
            }
        });
        if radii.iter().all(|r| *r <= 0.5) {
            let edges = [
                Rect::new(rect.x, rect.y, rect.width, width),
                Rect::new(rect.x, rect.y + rect.height - width, rect.width, width),
                Rect::new(rect.x, rect.y + width, width, rect.height - 2.0 * width),
                Rect::new(
                    rect.x + rect.width - width,
                    rect.y + width,
                    width,
                    rect.height - 2.0 * width,
                ),
            ];
            for edge in edges {
                if edge.width > 0.0 && edge.height > 0.0 {
                    self.emit_rect_verts(&edge, color, &[0.0; 4]);
                }
            }
            return;
        }
        let mut path = Path2D::new();
        path.add_rounded_rect(*rect, radii);
        let style = bitras_core::scene::PathStroke::solid(*color, width);
        self.emit_stroke_path_verts(&path, &style);
    }

    /// Emit a tessellated solid rounded rect (`[TL,TR,BR,BL]` radii).
    fn emit_rounded_rect_verts(&mut self, rect: &Rect, color: &Color, border_radius: &[f32; 4]) {
        let fit = rect.width.min(rect.height).abs() * 0.5;
        let radii = border_radius.map(|r| {
            if r.is_finite() {
                r.max(0.0).min(fit)
            } else {
                0.0
            }
        });
        let mut path = Path2D::new();
        path.add_rounded_rect(*rect, radii);
        let contours = bitras_core::tessellate::flatten_contours(&path);
        let Some(contour) = contours.first() else {
            return;
        };
        let coords: Vec<[f64; 2]> = contour.iter().map(|&(x, y)| [x as f64, y as f64]).collect();
        let mut earcutter = earcut::Earcut::new();
        let mut triangles: Vec<u32> = Vec::new();
        earcutter.earcut(coords.iter().copied(), &[] as &[u32], &mut triangles);
        let (r, g, b, a) = (color.r, color.g, color.b, color.a);
        for &idx in &triangles {
            let [px, py] = coords[idx as usize];
            self.vertices
                .extend_from_slice(&[px as f32, py as f32, r, g, b, a, 0.0, 0.0]);
        }
    }

    /// Emit rectangle vertices for a gradient fill. Gradients are baked into
    /// a triangle mesh with per-vertex colours (the pipeline has no gradient
    /// shader): linear ramps are split at every stop, radial ramps use
    /// stop-aligned rings, and both honour per-corner radii.
    fn emit_gradient_verts(
        &mut self,
        rect: &Rect,
        gradient: &bitras_core::color::Gradient,
        border_radius: &[f32; 4],
    ) {
        let mesh = match gradient {
            bitras_core::color::Gradient::Linear(lg) => {
                bitras_core::gradient::linear_mesh(*rect, *border_radius, lg)
            }
            bitras_core::color::Gradient::Radial(rg) => {
                bitras_core::gradient::radial_mesh(*rect, *border_radius, rg)
            }
            bitras_core::color::Gradient::Sweep(sg) => {
                bitras_core::gradient::sweep_mesh(*rect, *border_radius, sg)
            }
        };
        let duv = if gradient.dither() { 1.0 } else { 0.0 };
        for v in mesh {
            self.vertices.extend_from_slice(&[
                v.x, v.y, v.color.r, v.color.g, v.color.b, v.color.a, duv, 0.0,
            ]);
        }
    }

    /// Emit a gradient mesh whose local paint coordinates are mapped by a
    /// node transform (affine exact; projective subdivided and horizon-clipped
    /// by the shared core mesh).
    fn emit_transformed_gradient_verts(
        &mut self,
        rect: &Rect,
        gradient: &bitras_core::color::Gradient,
        border_radius: &[f32; 4],
        transform: &[f32; 16],
    ) {
        let mesh =
            bitras_core::gradient::transformed_mesh(*rect, *border_radius, gradient, transform);
        let duv = if gradient.dither() { 1.0 } else { 0.0 };
        for v in mesh {
            self.vertices.extend_from_slice(&[
                v.x, v.y, v.color.r, v.color.g, v.color.b, v.color.a, duv, 0.0,
            ]);
        }
    }

    /// Flatten a Path2D into a list of 2D points (flattening curves).
    #[cfg(test)]
    fn flatten_path(path: &Path2D) -> Vec<(f32, f32)> {
        use bitras_core::geometry::PathCommand;
        let mut points = Vec::new();
        for cmd in &path.commands {
            match cmd {
                PathCommand::MoveTo(x, y) => {
                    points.push((*x, *y));
                }
                PathCommand::LineTo(x, y) => {
                    points.push((*x, *y));
                }
                PathCommand::QuadTo(x1, y1, x2, y2) => {
                    let (px, py) = points.last().copied().unwrap_or((0.0, 0.0));
                    for i in 1..=8 {
                        let t = i as f32 / 8.0;
                        let it = 1.0 - t;
                        let x = it * it * px + 2.0 * it * t * x1 + t * t * x2;
                        let y = it * it * py + 2.0 * it * t * y1 + t * t * y2;
                        points.push((x, y));
                    }
                }
                PathCommand::ConicTo(cx, cy, x, y, w) => {
                    let (px, py) = points.last().copied().unwrap_or((0.0, 0.0));
                    for i in 1..=12 {
                        let t = i as f32 / 12.0;
                        points.push(bitras_core::geometry::conic_point(
                            (px, py),
                            (*cx, *cy),
                            (*x, *y),
                            *w,
                            t,
                        ));
                    }
                }
                PathCommand::CubicTo(x1, y1, x2, y2, x3, y3) => {
                    let (px, py) = points.last().copied().unwrap_or((0.0, 0.0));
                    for i in 1..=12 {
                        let t = i as f32 / 12.0;
                        let it = 1.0 - t;
                        let x = it * it * it * px
                            + 3.0 * it * it * t * x1
                            + 3.0 * it * t * t * x2
                            + t * t * t * x3;
                        let y = it * it * it * py
                            + 3.0 * it * it * t * y1
                            + 3.0 * it * t * t * y2
                            + t * t * t * y3;
                        points.push((x, y));
                    }
                }
                PathCommand::Close => {
                    if let Some(first) = points.first().copied() {
                        points.push(first);
                    }
                }
            }
        }
        points
    }

    /// Emit tessellated triangles for a filled path using earcut.
    /// Monotonic event order for this frame (glass vs. clip ties).
    fn next_order(&mut self) -> u32 {
        let order = self.seq;
        self.seq = self.seq.wrapping_add(1);
        order
    }

    /// Tessellate a clip path into the clip vertex buffer. Fills use the
    /// shared core classifier so EvenOdd holes and NonZero winding match
    /// `FillPath` exactly.
    /// Inverse-rule cover (F-063): the frame between the surface
    /// rect and the contours' bounds rect (padded 1px), emitted
    /// with base-rule grouping on [outer frame rect, bounds rect
    /// (reversed)] so earcut fills exactly the complement strips.
    /// Callers emit base groups first, then this frame -- together
    /// they tile the surface minus the base interior under
    /// NonZero classification (the frame's inner contour winds
    /// opposite, cancelling inside the bounds).
    fn emit_inverse_frame(&mut self, contours: &[Vec<(f32, f32)>], color: [f32; 4], is_clip: bool) {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for c in contours {
            for &(x, y) in c {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
        if !(min_x.is_finite() && max_x.is_finite()) {
            return;
        }
        let (w, h) = (self.width as f32, self.height as f32);
        let (x0, y0, x1, y1) = (
            (min_x - 1.0).max(0.0),
            (min_y - 1.0).max(0.0),
            (max_x + 1.0).min(w),
            (max_y + 1.0).min(h),
        );
        // Outer rect (CCW in y-down: signed area positive with the
        // codebase's area convention continues below) + inner rect
        // reversed: classify_fill groups inner as hole of outer.
        let outer = vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
        let inner = vec![(x0, y0), (x0, y1), (x1, y1), (x1, y0)];
        let all: Vec<Vec<(f32, f32)>> = vec![outer, inner];
        let groups = bitras_core::tessellate::classify_fill(&all, ClipRule::NonZero);
        for group in groups {
            let mut coords: Vec<[f64; 2]> = all[group.outer]
                .iter()
                .map(|&(x, y)| [x as f64, y as f64])
                .collect();
            let mut holes: Vec<u32> = Vec::with_capacity(group.holes.len());
            for &hh in &group.holes {
                holes.push(coords.len() as u32);
                coords.extend(all[hh].iter().map(|&(x, y)| [x as f64, y as f64]));
            }
            let mut earcutter = earcut::Earcut::new();
            let mut triangles: Vec<u32> = Vec::new();
            earcutter.earcut(coords.iter().copied(), &holes, &mut triangles);
            for &idx in &triangles {
                let [px, py] = coords[idx as usize];
                if is_clip {
                    self.clip_vertices
                        .extend_from_slice(&[px as f32, py as f32, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
                } else {
                    self.vertices.extend_from_slice(&[
                        px as f32, py as f32, color[0], color[1], color[2], color[3], 0.0, 0.0,
                    ]);
                }
            }
        }
    }

    /// WP-04 root clip: push one stencil level for the `DrawSvg`
    /// destination rect (device-space polygon, corners rotated
    /// about the center when geometric rotation applies), popped
    /// symmetrically by [`Self::pop_svg_clip`] at the end of the
    /// DrawSvg arm so command-level clip depth is unchanged.
    fn push_svg_clip(&mut self, rect: &Rect, rotation: f32) -> bool {
        if self.clip_depth == MAX_CLIP_DEPTH {
            return false;
        }
        let Some(path) = Self::svg_destination_clip(rect, rotation, self.active_transform()) else {
            return false;
        };
        let first = (self.clip_vertices.len() / 8) as u32;
        self.emit_clip_mask_verts(&path, ClipRule::NonZero);
        let count = (self.clip_vertices.len() / 8) as u32 - first;
        if count == 0 {
            return false;
        }
        let order = self.next_order();
        self.clip_ops.push(ClipOp {
            push: true,
            first,
            count,
            vert_offset: self.vertices.len() / 8,
            order,
        });
        self.clip_stack.push((first, count));
        self.clip_depth += 1;
        true
    }

    fn pop_svg_clip(&mut self) {
        if let Some((first, count)) = self.clip_stack.pop() {
            let order = self.next_order();
            self.clip_ops.push(ClipOp {
                push: false,
                first,
                count,
                vert_offset: self.vertices.len() / 8,
                order,
            });
            self.clip_depth = self.clip_depth.saturating_sub(1);
        }
    }

    fn svg_destination_clip(
        rect: &Rect,
        rotation: f32,
        active: Option<[f32; 16]>,
    ) -> Option<Path2D> {
        if !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.width.is_finite()
            || !rect.height.is_finite()
            || rect.width < 0.0
            || rect.height < 0.0
        {
            return None;
        }
        let eff = if cfg!(feature = "svg-color-rotation") && rotation.is_finite() {
            rotation
        } else {
            0.0
        };
        let (sin, cos) = if eff != 0.0 {
            eff.sin_cos()
        } else {
            (0.0, 1.0)
        };
        let cx = rect.x + rect.width * 0.5;
        let cy = rect.y + rect.height * 0.5;
        let corners = [
            (rect.x, rect.y),
            (rect.x + rect.width, rect.y),
            (rect.x + rect.width, rect.y + rect.height),
            (rect.x, rect.y + rect.height),
        ];
        let mut path = Path2D::new();
        for (i, &(x, y)) in corners.iter().enumerate() {
            let (dx, dy) = (x - cx, y - cy);
            let (rx, ry) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
            let (px, py) = match &active {
                Some(m) => Self::transform_point(m, rx, ry),
                None => (rx, ry),
            };
            if i == 0 {
                path.move_to(px, py);
            } else {
                path.line_to(px, py);
            }
        }
        path.close();
        Some(path)
    }

    fn emit_clip_mask_verts(&mut self, path: &Path2D, rule: ClipRule) {
        let contours = bitras_core::tessellate::split_self_intersecting(
            &bitras_core::tessellate::flatten_contours(path),
        );
        // F-063: inverse rules skip base groups (frame tiles complement).
        let groups = if rule.is_inverse() {
            Vec::new()
        } else {
            bitras_core::tessellate::classify_fill(&contours, rule)
        };
        for group in groups {
            let mut coords: Vec<[f64; 2]> = contours[group.outer]
                .iter()
                .map(|&(x, y)| [x as f64, y as f64])
                .collect();
            let mut holes: Vec<u32> = Vec::with_capacity(group.holes.len());
            for &h in &group.holes {
                holes.push(coords.len() as u32);
                coords.extend(contours[h].iter().map(|&(x, y)| [x as f64, y as f64]));
            }
            let mut earcutter = earcut::Earcut::new();
            let mut triangles: Vec<u32> = Vec::new();
            earcutter.earcut(coords.iter().copied(), &holes, &mut triangles);
            for &idx in &triangles {
                let [px, py] = coords[idx as usize];
                self.clip_vertices
                    .extend_from_slice(&[px as f32, py as f32, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
            }
        }
        if rule.is_inverse() {
            let col = [1.0, 1.0, 1.0, 1.0];
            self.emit_inverse_frame(&contours, col, true);
        }
    }

    fn emit_fill_path_verts(&mut self, path: &Path2D, color: &Color, rule: ClipRule) {
        let contours = bitras_core::tessellate::split_self_intersecting(
            &bitras_core::tessellate::flatten_contours(path),
        );
        // F-063: inverse rules skip base groups (frame tiles complement).
        let groups = if rule.is_inverse() {
            Vec::new()
        } else {
            bitras_core::tessellate::classify_fill(&contours, rule)
        };
        let (r, g, b, a) = (color.r, color.g, color.b, color.a);

        for group in groups {
            let mut coords: Vec<[f64; 2]> = contours[group.outer]
                .iter()
                .map(|&(x, y)| [x as f64, y as f64])
                .collect();
            let mut holes: Vec<u32> = Vec::with_capacity(group.holes.len());
            for &h in &group.holes {
                holes.push(coords.len() as u32);
                coords.extend(contours[h].iter().map(|&(x, y)| [x as f64, y as f64]));
            }
            let mut earcutter = earcut::Earcut::new();
            let mut triangles: Vec<u32> = Vec::new();
            earcutter.earcut(coords.iter().copied(), &holes, &mut triangles);
            for &idx in &triangles {
                let [px, py] = coords[idx as usize];
                self.vertices
                    .extend_from_slice(&[px as f32, py as f32, r, g, b, a, 0.0, 0.0]);
            }
        }
        if rule.is_inverse() {
            self.emit_inverse_frame(&contours, [r, g, b, a], false);
        }
    }

    /// Emit an SVG stroke with caps, joins and dashes (D18/F-019).
    #[allow(clippy::too_many_arguments)] // path + paint + cap/join/limit + dash
    fn emit_svg_stroke_verts(
        &mut self,
        path: &Path2D,
        color: &Color,
        width: f32,
        cap: bitras_core::svg::SvgLineCap,
        join: bitras_core::svg::SvgLineJoin,
        miter_limit: f32,
        dash: Option<&bitras_core::geometry::DashPattern>,
    ) {
        let triangles = bitras_core::tessellate::stroke_triangles(
            path,
            width,
            cap,
            cap,
            join,
            miter_limit,
            dash,
        );
        if triangles.is_empty() {
            return;
        }
        let (r, g, b, a) = (color.r, color.g, color.b, color.a);
        for p in triangles {
            self.vertices
                .extend_from_slice(&[p[0], p[1], r, g, b, a, 0.0, 0.0]);
        }
    }

    /// Emit a tessellated stroked path with caps, joins and a dash pattern.
    ///
    /// Uses the shared CPU tessellator so `StrokePath` commands get the same
    /// joins, caps and dashes as batched SVG strokes (F-018).
    fn emit_stroke_path_verts(&mut self, path: &Path2D, stroke: &bitras_core::scene::PathStroke) {
        let triangles = bitras_core::tessellate::stroke_triangles(
            path,
            stroke.width,
            stroke.cap_start,
            stroke.cap_end,
            stroke.join,
            stroke.miter_limit,
            stroke.dash.as_ref(),
        );
        if triangles.is_empty() {
            return;
        }
        let (r, g, b, a) = (
            stroke.color.r,
            stroke.color.g,
            stroke.color.b,
            stroke.color.a,
        );
        let active = self.active_transform();
        for p in triangles {
            // Local-space tessellation; the pushed transform maps
            // the outline to device space (software/vello parity).
            let (x, y) = match active {
                Some(m) => Self::transform_point(&m, p[0], p[1]),
                None => (p[0], p[1]),
            };
            self.vertices
                .extend_from_slice(&[x, y, r, g, b, a, 0.0, 0.0]);
        }
    }
}

mod error;

pub use error::WebGpuError;

#[cfg(test)]
mod tests;
