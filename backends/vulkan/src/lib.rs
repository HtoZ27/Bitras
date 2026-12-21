//! Vulkan rendering backend for BITRAS Render.
//!
//! This module provides a Vulkan-based rendering backend using the `ash` crate.
//! It implements the [`RenderBackend`] trait from `bitras-core`.
//!
//! # Architecture
//!
//! The Vulkan backend uses:
//! - **Render pass**: one LOAD/STORE color pass reused for the target and
//!   both blur ping-pong textures (explicit layout transitions, no clears
//!   inside passes except the frame-start clear)
//! - **Pipelines**: fullscreen Kawase blur + SDF/tint/grade composite +
//!   color (9-float verts: position, color, UV, type)
//! - **Descriptor sets**: per-pass dynamic uniform slots + sampled images
//! - **Command buffers**: one one-time recording per frame, fence-waited
//!
//! # Status
//!
//! Fully implemented: real instance/device init, Kawase backdrop blur driven
//! by the shared [`bitras_core::blur`] schedule, SDF composite, pixel
//! readback. Covered by `test_vulkan_kawase_glass_roundtrip` (real GPU) and
//! `test_vulkan_shaders_compile` (pure-CPU SPIR-V check).
//!
//! # Safety
//!
//! This backend uses `unsafe` for Vulkan API calls. All unsafe blocks are
//! annotated with SAFETY comments explaining the invariants.

use bitras_core::backend::{
    BackendSurface, FrameTiming, NativeWindowHandles, NativeWindowPlatform, RenderBackend,
};
use bitras_core::color::Color;
use bitras_core::command::RenderCommand;
use bitras_core::geometry::{Path2D, Rect};
use bitras_core::scene::ClipRule;

mod context;
mod frame;
mod shaders;
mod text;
use context::VkContext;
use frame::{
    AtlasUpload, ClipOp, CustomShaderOp, GlassOp, ImageOp, LayerOp, LitGlassOp, MaskOp, SurfaceOp,
    TextOp, VkFrame,
};
use text::TextState;

/// F-158: owned native window surface for WSI present. Dropped
/// after the frame (whose swapchain references it) and before the
/// context (which owns the instance the loader talks to) -- see the
/// field order on [`VulkanBackend`].
struct NativeSurface {
    handle: ash::vk::SurfaceKHR,
    loader: ash::khr::surface::Instance,
}

impl Drop for NativeSurface {
    fn drop(&mut self) {
        // SAFETY: surface came from this loader's instance; the
        // instance/context outlives us by field order.
        unsafe { self.loader.destroy_surface(self.handle, None) };
    }
}

/// Vulkan rendering backend.
///
/// Renders all [`RenderCommand`]s using the Vulkan API via `ash`.
/// F-119: DrawSvg tessellation cache budgets (LRU).
const SVG_VERT_CACHE_MAX_ENTRIES: usize = 32;
const SVG_VERT_CACHE_MAX_BYTES: u64 = 64 << 20;
/// D24S8 gives the clip counter 8 bits: 0 is "no clip", so up to 255
/// nested path clips are representable. The counter is a stencil value,
/// not a bitmask; deeper pushes are ignored with one warning.
const MAX_CLIP_DEPTH: u8 = 255;

/// Pixel byte length of a `width x height` RGBA8 frame, `None` on overflow
/// (0 extents clamp to 1, matching the render targets).
fn frame_pixel_bytes(width: u32, height: u32) -> Option<usize> {
    (width.max(1) as usize)
        .checked_mul(height.max(1) as usize)?
        .checked_mul(4)
}

pub struct VulkanBackend {
    /// Surface width in pixels.
    width: u32,
    /// Surface height in pixels.
    height: u32,
    /// Per-frame vertex buffer (position.xy, color.rgba, uv.xy, type).
    vertices: Vec<f32>,
    /// Text shaping/rasterization/atlas state (font system, swash cache,
    /// glyph cache, text_vertices buffer).
    text: TextState,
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
    /// Lit-glass composites (opt-in GI path), separate from `ops`.
    lit_ops: Vec<LitGlassOp>,
    custom_ops: Vec<CustomShaderOp>,
    surface_ops: Vec<SurfaceOp>,
    /// F-038 layer/mask boundary events, replayed in command order.
    layer_ops: Vec<LayerOp>,
    mask_ops: Vec<MaskOp>,
    /// Image draws recorded during `execute` (textured quads, replayed at
    /// their painter position with the active clip).
    image_ops: Vec<ImageOp>,
    /// 9-float vertices for the recorded image quads (`ImageOp::first`
    /// indexes this buffer, not `vertices`).
    image_vertices: Vec<f32>,
    /// F-086 (#62): atlas packer/map + queued pack uploads
    /// (non-MipMap images; overflow falls back to per-image).
    image_atlas_pack: bitras_core::image_store::ShelfPacker,
    image_atlas_map: std::collections::HashMap<u64, (u32, u32, u32, u32)>,
    pending_atlas_uploads: Vec<crate::frame::AtlasUploadPack>,
    /// Text runs recorded during `execute` (9-float glyph quads replayed at
    /// their painter position with the clip active at record time).
    text_ops: Vec<TextOp>,
    /// Clip-mask triangles (9 floats each, same layout as color verts; the
    /// color is ignored by the stencil pipeline). Separate from `vertices`
    /// so masks are never replayed into the color ranges.
    clip_vertices: Vec<f32>,
    /// Clip push/pop events, replayed with the glass ops in command order.
    clip_ops: Vec<ClipOp>,
    /// Active clip levels, innermost last: `(first_clip_vertex, count)`.
    clip_stack: Vec<(u32, u32)>,
    /// Number of active clip levels (mirrors `clip_stack.len()`).
    clip_depth: u8,
    /// F-031 partial damage union bbox (device px), consumed by end_frame.
    damage_bbox: Option<Rect>,
    /// Translucent-background damage: zero the damage rect first.
    damage_clear_translucent: bool,
    /// WP-22: caller guaranteed full opaque coverage this frame
    /// (`begin_frame_opaque`); the record pass may skip clearing
    /// the persistent color target.
    frame_opaque: bool,
    /// WP-22 measured record+submit time of the last frame (us)
    /// and atlas upload bytes, reported via `FrameTiming`.
    last_raster_us: u64,
    last_upload_bytes: u64,
    /// D5: active text/image/SVG matrix stack pushed by the batcher.
    transform_stack: Vec<[f32; 16]>,
    /// Monotonic command counter, shared by glass and clip events.
    seq: u32,
    /// Per-size frame resources (images, pipelines, command buffer).
    /// Declared BEFORE `ctx`: Rust drops struct fields in declaration
    /// order, so the frame (which destroys device objects in its `Drop`)
    /// must die while the device is still alive. Reversing these two
    /// fields segfaults drivers at teardown (observed on Lavapipe+NVIDIA).
    frame: Option<VkFrame>,
    /// F-158: attached native window surface (WSI). Declared between
    /// `frame` and `ctx`: the frame's swapchain references the
    /// surface, so the frame dies first; the surface needs the
    /// instance, so it dies before `ctx`. DO NOT REORDER.
    native_surface: Option<NativeSurface>,
    /// Instance + device context once [`VulkanBackend::init`] succeeds.
    /// Declared AFTER `frame` so the device outlives it. DO NOT REORDER.
    ctx: Option<VkContext>,
    /// Last read-back frame (zeros until the first GPU frame lands).
    frame_pixels: Vec<u8>,
    /// Whether the backend has been initialized (Vulkan instance created).
    initialized: bool,
}

impl VulkanBackend {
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

    /// Create a new Vulkan backend with the given surface dimensions.
    ///
    /// # Arguments
    /// * `width` - Surface width in pixels
    /// * `height` - Surface height in pixels
    pub fn new(width: u32, height: u32) -> Self {
        // Overflow extents clamp down to a representable frame
        // (halving the larger side) instead of storing an empty
        // mirror against huge reported dims.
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
            text: TextState::new(),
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
            clip_vertices: Vec::new(),
            clip_ops: Vec::new(),
            clip_stack: Vec::new(),
            clip_depth: 0,
            damage_bbox: None,
            damage_clear_translucent: false,
            frame_opaque: false,
            last_raster_us: 0,
            last_upload_bytes: 0,
            transform_stack: Vec::new(),
            seq: 0,
            ctx: None,
            frame: None,
            native_surface: None,
            frame_pixels: vec![0u8; frame_pixel_bytes(width, height).unwrap_or(0)],
            initialized: false,
        }
    }

    /// Initialize the real Vulkan pipe: loader, instance, graphics device,
    /// and the Kawase + composite + color frame resources.
    ///
    /// `initialized` flips to `true` only on success; otherwise the backend
    /// keeps working CPU-side (verts + zero pixels).
    ///
    /// # Errors
    ///
    /// Returns an error if Vulkan initialization fails (no loader, no
    /// graphics device, shader compile failure, etc.).
    pub fn init(&mut self) -> Result<(), VulkanError> {
        // Idempotent: re-init must not drop a live frame after killing its
        // device (assigning ctx first would do exactly that). Early return
        // keeps the existing pipe intact.
        if self.initialized {
            return Ok(());
        }
        let ctx = VkContext::build()?;
        let frame = VkFrame::build(&ctx, self.width, self.height)?;
        self.text.mark_cached_glyphs_dirty();
        self.ctx = Some(ctx);
        self.frame = Some(frame);
        self.initialized = true;
        Ok(())
    }

    /// Check if the backend is initialized.
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Get the pixel data from the render target.
    ///
    /// Zeros until the first successful GPU frame lands; after that, the
    /// last read-back RGBA8 frame. With F-158 frames-in-flight the
    /// just-submitted frame may still be executing: this waits it
    /// (via `finish_pending`) so callers always observe the frame
    /// they just submitted, never a stale one.
    pub fn pixels(&self) -> (u32, u32, Vec<u8>) {
        (self.width, self.height, self.live_pixels())
    }

    /// Current framebuffer bytes: the in-flight frame read back on
    /// demand, else the last retired frame, else the zero buffer.
    fn live_pixels(&self) -> Vec<u8> {
        if let (Some(ctx), Some(frame)) = (self.ctx.as_ref(), self.frame.as_ref()) {
            if let Some(px) = frame.finish_pending(ctx) {
                return px;
            }
            return frame.take_pixels();
        }
        self.frame_pixels.clone()
    }

    /// Load a font (TTF/OTF bytes) into the shared process-wide font system (M1
    /// box) -- needed for the `BackendSurface` contract: fonts arrive after
    /// construction and land live in the SINGLE database every backend shapes
    /// from.
    pub fn load_font_data(&mut self, data: &[u8]) {
        let _ = bitras_fonts::load_font_data(data.to_vec());
    }

    /// Per-frame timing breakdown with reset. WP-22: reports the
    /// measured record+submit time (`gpu_record_us`) and atlas
    /// upload bytes of the last completed frame, plus cache
    /// counters. Per-phase GPU timestamps remain future work.
    pub fn take_frame_timing(&mut self) -> FrameTiming {
        let (assemble_us, readback_us) = match self.frame.as_mut() {
            Some(frame) => (
                std::mem::take(&mut frame.last_assemble_us),
                frame.last_readback_us.take(),
            ),
            None => (0, 0),
        };
        FrameTiming {
            gpu_record_us: std::mem::take(&mut self.last_raster_us),
            gpu_assemble_us: assemble_us,
            readback_us,
            upload_bytes: std::mem::take(&mut self.last_upload_bytes),
            glyph_cache_entries: self.text.glyph_cache.len(),
            glyph_cache_bytes: self.text.glyph_cache.len() as u64 * 16,
            shape_cache_entries: 0,
            shape_cache_bytes: 0,
            layout_cache_hits: self.text.layout_cache_hits,
            layout_cache_misses: self.text.layout_cache_misses,
            ..FrameTiming::default()
        }
    }
}

impl RenderBackend for VulkanBackend {
    fn begin_frame(&mut self) {
        // A full atlas is reclaimed here, before any quad is recorded. Doing
        // it mid-frame would invalidate UVs already queued for upload.
        self.text.reset_atlas_if_full();
        self.vertices.clear();
        self.clip_vertices.clear();
        self.text.text_vertices.clear();
        self.text.layout_cache_hits = 0;
        self.text.layout_cache_misses = 0;
        self.ops.clear();
        self.lit_ops.clear();
        self.custom_ops.clear();
        self.surface_ops.clear();
        self.layer_ops.clear();
        self.mask_ops.clear();
        self.image_ops.clear();
        self.image_vertices.clear();
        self.text_ops.clear();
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
        // Run the recorded frame on the GPU when initialized; a frame
        // failure keeps the previous pixels instead of panicking.
        if let (Some(ctx), Some(frame)) = (self.ctx.as_ref(), self.frame.as_mut()) {
            if std::env::var_os("BITRAS_VULKAN_DIAG").is_some() {
                bitras_core::bitras_warn!(
                    "[vulkan-diag] frame {}x{} atlas={}x{} glyphs={} text_verts={} color_verts={} clip_verts={} ops={} clips={}",
                    self.width, self.height,
                    self.text.atlas.w, self.text.atlas.h,
                    self.text.glyph_cache.len(),
                    self.text.text_vertices.len() / 9,
                    self.vertices.len() / 9,
                    self.clip_vertices.len() / 9,
                    self.ops.len(),
                    self.clip_ops.len(),
                );
                bitras_core::bitras_warn!(
                    "[vulkan-diag] image_ops={} image_verts={}",
                    self.image_ops.len(),
                    self.image_vertices.len() / 9,
                );
            }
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
            let damage = self.damage_bbox.take().and_then(|r| {
                let x0 = (r.x.floor().max(0.0)) as u32;
                let y0 = (r.y.floor().max(0.0)) as u32;
                let x1 = ((r.x + r.width).ceil().max(0.0) as u32).min(self.width);
                let y1 = ((r.y + r.height).ceil().max(0.0) as u32).min(self.height);
                (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
            });
            let upload_bytes: u64 = atlas
                .rects
                .iter()
                .chain(color_atlas.rects.iter())
                .map(|&(_, _, w, h)| w as u64 * h as u64 * 4)
                .sum();
            let t0 = std::time::Instant::now();
            let render_result = frame.render_frame(
                ctx,
                &self.vertices,
                &self.clip_vertices,
                &self.text.text_vertices,
                &self.image_vertices,
                &atlas,
                &color_atlas,
                &self.ops,
                &self.lit_ops,
                &self.custom_ops,
                &self.surface_ops,
                &self.clip_ops,
                &self.image_ops,
                &self.text_ops,
                &self.layer_ops,
                &self.mask_ops,
                damage,
                &mut self.pending_atlas_uploads,
                std::mem::take(&mut self.damage_clear_translucent),
                std::mem::take(&mut self.frame_opaque),
            );
            self.last_raster_us = t0.elapsed().as_nanos().div_ceil(1000) as u64;
            self.last_upload_bytes = upload_bytes;
            if let Err(e) = render_result {
                bitras_core::bitras_warn!(
                    "[bitras/vulkan] frame failed ({e}); keeping previous pixels"
                );
            }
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
        // Surface-slot nesting, for the DrawSvg root clip: clip
        // mask verts are rewritten into sized-layer texel coords
        // during assembly, which does not match surface targets'
        // extent mapping (F-272), so the root clip is skipped
        // while a surface is active.
        let mut surface_depth: u32 = 0;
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
                            | RenderCommand::DrawLitGlass { .. }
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
                    self.emit_rect_verts(rect, color, border_radius, 0);
                }
                RenderCommand::FillGradient {
                    rect,
                    gradient,
                    border_radius,
                } => {
                    self.emit_rect_verts_gradient(rect, gradient, border_radius);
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
                    // Record where the glyph quads belong in the command
                    // stream so painter order and the clip active at draw
                    // time survive the event replay.
                    let first = (self.text.text_vertices.len() / 9) as u32;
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
                    let count = (self.text.text_vertices.len() / 9) as u32 - first;
                    if count > 0 {
                        let order = self.next_order();
                        let segments = self.text.text_color_segments.clone();
                        if segments.is_empty() {
                            self.text_ops.push(TextOp {
                                first,
                                count,
                                vert_offset: self.vertices.len() / 9,
                                order,
                                sdf: *sdf,
                                color: false,
                            });
                        } else {
                            for (seg_first, seg_count, seg_color) in segments {
                                self.text_ops.push(TextOp {
                                    first: first + seg_first,
                                    count: seg_count,
                                    vert_offset: self.vertices.len() / 9,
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
                    let first = (self.text.text_vertices.len() / 9) as u32;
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
                    let count = (self.text.text_vertices.len() / 9) as u32 - first;
                    if count > 0 {
                        let order = self.next_order();
                        let segments = self.text.text_color_segments.clone();
                        if segments.is_empty() {
                            self.text_ops.push(TextOp {
                                first,
                                count,
                                vert_offset: self.vertices.len() / 9,
                                order,
                                sdf: false,
                                color: false,
                            });
                        } else {
                            for (seg_first, seg_count, seg_color) in segments {
                                self.text_ops.push(TextOp {
                                    first: first + seg_first,
                                    count: seg_count,
                                    vert_offset: self.vertices.len() / 9,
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
                    // F-010: NEAREST binds the twin descriptor set.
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
                    let first = (self.image_vertices.len() / 9) as u32;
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
                    // F-077, previously unused; alpha = opacity),
                    // uv.xy, type. F-069: uv corners from uv_rect;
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
                    let verts: [f32; 54] = [
                        tl_x, tl_y, cr, cg, cb, a, u0, v0, 0.0, // TL
                        tr_x, tr_y, cr, cg, cb, a, u1, v0, 0.0, // TR
                        br_x, br_y, cr, cg, cb, a, u1, v1, 0.0, // BR
                        tl_x, tl_y, cr, cg, cb, a, u0, v0, 0.0, // TL
                        br_x, br_y, cr, cg, cb, a, u1, v1, 0.0, // BR
                        bl_x, bl_y, cr, cg, cb, a, u0, v1, 0.0, // BL
                    ];
                    self.image_vertices.extend_from_slice(&verts);
                    let order = self.next_order();
                    self.image_ops.push(ImageOp {
                        handle: handle.0,
                        nearest: matches!(filter, bitras_core::scene::ImageFilter::Nearest),
                        mipmapped,
                        atlas: atlas_op,
                        first,
                        vert_offset: self.vertices.len() / 9,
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
                            v.x, v.y, v.color.r, v.color.g, v.color.b, v.color.a, 0.0, 0.0, 0.0,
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
                        vert_offset: self.vertices.len() / 9,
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
                    // Opt-in GI path: same backdrop blur pipeline, with a
                    // dedicated 144-byte composite and per-op fluence image.
                    let order = self.next_order();
                    self.lit_ops.push(LitGlassOp {
                        rect: *rect,
                        tint: *tint,
                        blur_radius: *blur_radius,
                        border_radius: *border_radius,
                        vert_offset: self.vertices.len() / 9,
                        order,
                        backdrop_key: cmd_hash,
                        optics: optics.sanitized(),
                        fluence_grid: fluence_grid.clone(),
                        glass_lights: glass_lights.clone(),
                    });
                }
                // F-124: named-surface boundary/draw events.
                RenderCommand::PushSurface { slot } => {
                    surface_depth += 1;
                    let order = self.next_order();
                    self.surface_ops.push(SurfaceOp {
                        kind: 0,
                        slot: *slot,
                        vert_offset: self.vertices.len() / 9,
                        order,
                    });
                }
                RenderCommand::PopSurface => {
                    surface_depth = surface_depth.saturating_sub(1);
                    let order = self.next_order();
                    self.surface_ops.push(SurfaceOp {
                        kind: 1,
                        slot: 0,
                        vert_offset: self.vertices.len() / 9,
                        order,
                    });
                }
                RenderCommand::DrawSurface { slot } => {
                    let order = self.next_order();
                    self.surface_ops.push(SurfaceOp {
                        kind: 2,
                        slot: *slot,
                        vert_offset: self.vertices.len() / 9,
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
                        vert_offset: self.vertices.len() / 9,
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
                        vert_offset: self.vertices.len() / 9,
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
                    let pushed_svg_clip = surface_depth == 0 && self.push_svg_clip(rect, *rotation);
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
                        vert_offset: self.vertices.len() / 9,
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
                        vert_offset: self.vertices.len() / 9,
                        order,
                    });
                }
                RenderCommand::PushMask { alpha } => {
                    let order = self.next_order();
                    self.mask_ops.push(MaskOp {
                        push: true,
                        alpha: *alpha,
                        vert_offset: self.vertices.len() / 9,
                        order,
                    });
                }
                RenderCommand::PopMask => {
                    let order = self.next_order();
                    self.mask_ops.push(MaskOp {
                        push: false,
                        alpha: false,
                        vert_offset: self.vertices.len() / 9,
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
                    // only where the current level already passes, pop
                    // decrements the same range. Content tests `== depth`,
                    // so nested clips intersect exactly. D24S8 has an
                    // 8-bit counter, so 255 levels fit; deeper clips are
                    // ignored.
                    // F-134 (F-01): deeper clips are ignored but the
                    // frame continues (previously `return` aborted
                    // the whole execute loop, losing all later draws).
                    if self.clip_depth == MAX_CLIP_DEPTH {
                        static WARNED: std::sync::Once = std::sync::Once::new();
                        WARNED.call_once(|| {
                            bitras_core::bitras_warn!(
                                "[bitras/vulkan] clip nesting deeper than {MAX_CLIP_DEPTH}; SetClipPath ignored"
                            );
                        });
                    } else {
                        let first = (self.clip_vertices.len() / 9) as u32;
                        // F-065: Difference subtracts = intersect with
                        // the inverse rule (frame-cover emission).
                        let eff_rule = if *op == bitras_core::scene::ClipCombine::Difference {
                            rule.inverse()
                        } else {
                            *rule
                        };
                        self.emit_clip_mask_verts(path, eff_rule);
                        let count = (self.clip_vertices.len() / 9) as u32 - first;
                        let order = self.next_order();
                        self.clip_ops.push(ClipOp {
                            push: true,
                            first,
                            count,
                            vert_offset: self.vertices.len() / 9,
                            order,
                        });
                        self.clip_stack.push((first, count));
                        self.clip_depth += 1;
                    }
                }
                RenderCommand::ResetClipPath => {
                    // Command semantics are "back to the full surface", not
                    // "pop one level" (matches OpenGL/software): unwind every
                    // active mask, innermost first, so the counter returns
                    // to zero.
                    while let Some((first, count)) = self.clip_stack.pop() {
                        let order = self.next_order();
                        self.clip_ops.push(ClipOp {
                            push: false,
                            first,
                            count,
                            vert_offset: self.vertices.len() / 9,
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
            bitras_core::bitras_warn!("[bitras/vulkan] resize rejected: extent overflow");
            return;
        };
        let surface_handle = self.native_surface.as_ref().map(|s| s.handle);
        if let (Some(ctx), Some(frame)) = (self.ctx.as_ref(), self.frame.as_mut()) {
            if let Err(e) = frame.resize(ctx, width, height) {
                // Keep the previous size/state; a failed GPU rebuild must not
                // desynchronise the CPU mirror from the surviving frame.
                bitras_core::bitras_warn!("[bitras/vulkan] resize failed ({e})");
                return;
            }
            // Frame rebuild creates a fresh (empty) atlas image; the CPU
            // image survives, so re-upload exactly the cached glyph rects
            // (a full 4 MiB upload would starve the staging buffer).
            self.text.mark_cached_glyphs_dirty();
            // F-158: the rebuild dropped the old swapchain with
            // the old frame; recreate it over the surviving
            // surface at the new size.
            if let Some(surf) = surface_handle {
                if let Err(e) = frame.attach_swapchain(ctx, surf, width, height) {
                    bitras_core::bitras_warn!(
                        "[bitras/vulkan] swapchain reattach after resize failed ({e}); copy path"
                    );
                }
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
        VulkanBackend::pixels(self)
    }
}

impl BackendSurface for VulkanBackend {
    fn name(&self) -> &'static str {
        "BITRAS Render (Vulkan)"
    }

    fn load_font_data(&mut self, data: &[u8]) {
        VulkanBackend::load_font_data(self, data);
    }

    fn take_frame_timing(&mut self) -> FrameTiming {
        VulkanBackend::take_frame_timing(self)
    }

    /// F-031 partial damage: record ops normally; end_frame skips the
    /// target clear and scissors every target pass to the damage rect.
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
    /// clears the damage rect to transparent before recording, so
    /// translucent content cannot double-blend stale pixels. Opaque
    /// backgrounds keep the preserved-frame path.
    fn begin_frame_damage_with_background(
        &mut self,
        damage: &[Rect],
        background_translucent: bool,
    ) -> bool {
        let honored = self.begin_frame_damage(damage);
        self.damage_clear_translucent = honored && background_translucent;
        honored
    }

    fn copy_framebuffer(&self, dst: &mut [u8]) -> bool {
        let src = self.live_pixels();
        if dst.len() != src.len() {
            return false;
        }
        dst.copy_from_slice(&src);
        true
    }

    fn copy_framebuffer_bgra(&self, dst: &mut [u8]) -> bool {
        let live = self.live_pixels();
        let src = &live;
        if dst.len() != src.len() || !dst.len().is_multiple_of(4) {
            return false;
        }
        // Fused copy + R<->B swap: the present path would otherwise pay a
        // second full-surface pass after `copy_framebuffer`.
        match (
            bytemuck::try_cast_slice::<u8, u32>(src),
            bytemuck::try_cast_slice_mut::<u8, u32>(dst),
        ) {
            (Ok(src32), Ok(dst32)) => {
                for (d, s) in dst32.iter_mut().zip(src32) {
                    *d = (s & 0xFF00_FF00) | ((s & 0x00FF_0000) >> 16) | ((s & 0x0000_00FF) << 16);
                }
            }
            _ => {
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
            }
        }
        true
    }

    fn encode_frame_png(&self) -> Option<Vec<u8>> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().ok()?;
            let live = self.live_pixels();
            writer.write_image_data(&live).ok()?;
        }
        Some(out)
    }

    fn new_offscreen(&self, width: u32, height: u32) -> Option<Box<dyn BackendSurface>> {
        let mut backend = VulkanBackend::new(width, height);
        if backend.init().is_ok() {
            Some(Box::new(backend))
        } else {
            None
        }
    }

    /// F-158: attach the window's native surface and build a
    /// swapchain over it. Any previous surface is detached first
    /// (cold path: waits device idle). Failures leave the backend
    /// on the copy path -- the caller keeps presenting via softbuffer.
    ///
    /// # Safety
    /// `handles` must have been built from a window that outlives the
    /// attached surface; see [`BackendSurface::attach_window_surface`].
    unsafe fn attach_window_surface(&mut self, handles: &NativeWindowHandles) -> bool {
        // Fail closed on null/zero/truncating handles even though the
        // constructors already reject them (defensive FFI boundary).
        if !handles.validate() {
            return false;
        }
        let Some(ctx) = self.ctx.as_ref() else {
            return false;
        };
        if !ctx.wsi_supported() {
            return false;
        }
        // SAFETY: `validate()` rejected null/zero/truncating values and
        // the caller guarantees the native objects are live for the
        // attached surface's lifetime (raw-window-handle contract).
        let surface_res = unsafe {
            match handles.platform() {
                NativeWindowPlatform::Xlib => {
                    ctx.create_xlib_surface(handles.display(), handles.window())
                }
                NativeWindowPlatform::Xcb => {
                    // `validate()` bounds the id to u32; try_from keeps
                    // the boundary explicit if that ever changes.
                    let Ok(window) = u32::try_from(handles.window()) else {
                        return false;
                    };
                    ctx.create_xcb_surface(handles.display(), window)
                }
                NativeWindowPlatform::Wayland => {
                    ctx.create_wayland_surface(handles.display(), handles.wl_surface())
                }
            }
        };
        let surface = match surface_res {
            Ok(s) => s,
            Err(e) => {
                bitras_core::bitras_warn!(
                    "[bitras/vulkan] window surface create failed ({e}); copy path"
                );
                return false;
            }
        };
        if let (Some(ctx), Some(frame)) = (self.ctx.as_ref(), self.frame.as_mut()) {
            frame.detach_swapchain();
            match frame.attach_swapchain(ctx, surface, self.width, self.height) {
                Ok(()) => {
                    self.native_surface = Some(NativeSurface {
                        handle: surface,
                        loader: ctx.surface_loader(),
                    });
                    true
                }
                Err(e) => {
                    bitras_core::bitras_warn!(
                        "[bitras/vulkan] swapchain attach failed ({e}); copy path"
                    );
                    ctx.destroy_surface(surface);
                    false
                }
            }
        } else {
            ctx.destroy_surface(surface);
            false
        }
    }

    fn window_present_capable(&self) -> bool {
        self.native_surface.is_some()
            && self
                .frame
                .as_ref()
                .is_some_and(|f| f.swapchain_present_capable())
    }

    /// F-158: tear down the attached swapchain and VkSurfaceKHR and
    /// return to the copy present path. Idempotent. The compositor
    /// calls this when the window that owned the surface goes away,
    /// freeing the single WSI slot for another live window.
    fn detach_window_surface(&mut self) {
        // The swapchain references the VkSurfaceKHR: destroy it first
        // (detach_swapchain waits for device idle). `frame` owns its
        // device handle; `ctx` is still alive here.
        if let Some(frame) = self.frame.as_mut() {
            frame.detach_swapchain();
        }
        // `NativeSurface::drop` destroys the surface through the
        // instance loader; `ctx` (which owns the instance) is declared
        // after `native_surface` and outlives it.
        self.native_surface = None;
    }

    /// F-158: present the just-rendered frame via the swapchain.
    /// Must be called after `end_frame` for the same frame/size.
    fn present_to_window(&mut self, width: u32, height: u32) -> bool {
        if (width, height) != (self.width, self.height) {
            return false;
        }
        if let (Some(ctx), Some(frame)) = (self.ctx.as_ref(), self.frame.as_mut()) {
            frame.present_frame(ctx)
        } else {
            false
        }
    }
}

impl VulkanBackend {
    /// F-086 (#62): place one store image into the shared atlas and
    /// return its remapped UVs (half-texel inset against bleed).
    /// Queues the pixel upload for `render_frame`. `None` -> the
    /// caller falls back to the per-image texture path (oversize
    /// images and a full atlas both land here; the atlas is
    /// fill-once per backend lifetime by design).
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
            .push(crate::frame::AtlasUploadPack {
                ax,
                ay,
                width: iw,
                height: ih,
                pixels,
            });
        self.image_atlas_map.insert(id, (ax, ay, iw, ih));
        Some(remap(ax, ay, iw, ih))
    }

    /// Emit rectangle vertices for a solid fill, tessellating the outline
    /// when `border_radius` is non-zero so rounded rects stay rounded on the
    /// vertex-colour pipeline (the old code ignored the radii).
    fn emit_rect_verts(
        &mut self,
        rect: &Rect,
        color: &Color,
        border_radius: &[f32; 4],
        draw_type: u32,
    ) {
        if border_radius.iter().any(|&r| r > 0.5) {
            self.emit_rounded_rect_verts(rect, color, border_radius, draw_type);
            return;
        }
        let x = rect.x;
        let y = rect.y;
        let w = rect.width;
        let h = rect.height;
        let (r, g, b, a) = (color.r, color.g, color.b, color.a);
        let dt = draw_type as f32;

        // Two triangles for the rectangle
        // Vertex format: x, y, r, g, b, a, u, v, type.
        // F-161 (D-12): uv.x is the colour shader's dither flag (F-109), not
        // a texture coordinate: all solid-fill vertices must carry 0.0. The
        // old 0..1 ramp enabled Bayer dithering on the right half of every
        // solid rect (exact colours shifted by 1).
        let verts = [
            x,
            y,
            r,
            g,
            b,
            a,
            0.0,
            0.0,
            dt,
            x + w,
            y,
            r,
            g,
            b,
            a,
            0.0,
            0.0,
            dt,
            x + w,
            y + h,
            r,
            g,
            b,
            a,
            0.0,
            0.0,
            dt,
            x,
            y,
            r,
            g,
            b,
            a,
            0.0,
            0.0,
            dt,
            x + w,
            y + h,
            r,
            g,
            b,
            a,
            0.0,
            0.0,
            dt,
            x,
            y + h,
            r,
            g,
            b,
            a,
            0.0,
            0.0,
            dt,
        ];
        self.vertices.extend_from_slice(&verts);
    }

    /// Emit a border ring for `StrokeRect`.
    ///
    /// Square corners match OpenGL's four inset edges; rounded corners follow
    /// the same centered path stroke OpenGL uses. The old arm emitted a filled
    /// rect (`draw_type` is ignored by the shader), so every bordered node
    /// covered its own interior.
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
                    self.emit_rect_verts(&edge, color, &[0.0; 4], 0);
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
    fn emit_rounded_rect_verts(
        &mut self,
        rect: &Rect,
        color: &Color,
        border_radius: &[f32; 4],
        draw_type: u32,
    ) {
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
        let dt = draw_type as f32;
        for &idx in &triangles {
            let [px, py] = coords[idx as usize];
            self.vertices
                .extend_from_slice(&[px as f32, py as f32, r, g, b, a, 0.0, 0.0, dt]);
        }
    }

    /// Emit rectangle vertices for a gradient fill. Gradients are baked into
    /// a triangle mesh with per-vertex colours (the colour pipeline has no
    /// gradient shader): linear ramps are split at every stop, radial ramps
    /// use stop-aligned rings, and both honour per-corner radii.
    fn emit_rect_verts_gradient(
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
                v.x, v.y, v.color.r, v.color.g, v.color.b, v.color.a, duv, 0.0, 2.0,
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
                v.x, v.y, v.color.r, v.color.g, v.color.b, v.color.a, duv, 0.0, 2.0,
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

    /// Tessellate a clip path into the clip vertex buffer. The same range is
    /// replayed on push and reset; fills use the shared core classifier so
    /// EvenOdd holes and NonZero winding match `FillPath` exactly.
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
                    self.clip_vertices.extend_from_slice(&[
                        px as f32, py as f32, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0,
                    ]);
                } else {
                    self.vertices.extend_from_slice(&[
                        px as f32, py as f32, color[0], color[1], color[2], color[3], 0.0, 0.0, 1.0,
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
        let first = (self.clip_vertices.len() / 9) as u32;
        self.emit_clip_mask_verts(&path, ClipRule::NonZero);
        let count = (self.clip_vertices.len() / 9) as u32 - first;
        if count == 0 {
            return false;
        }
        let order = self.next_order();
        self.clip_ops.push(ClipOp {
            push: true,
            first,
            count,
            vert_offset: self.vertices.len() / 9,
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
                vert_offset: self.vertices.len() / 9,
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
                    .extend_from_slice(&[px as f32, py as f32, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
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
                    .extend_from_slice(&[px as f32, py as f32, r, g, b, a, 0.0, 0.0, 0.0]);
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
                .extend_from_slice(&[p[0], p[1], r, g, b, a, 0.0, 0.0, 1.0]);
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
                .extend_from_slice(&[x, y, r, g, b, a, 0.0, 0.0, 1.0]);
        }
    }
}

mod error;

pub use error::VulkanError;

#[cfg(test)]
mod tests;
