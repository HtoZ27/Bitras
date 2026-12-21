//! `bitras-vello-cpu`: optional vello_cpu (sparse-strips) raster
//! backend for simple bitras scenes.
//!
//! The backend translates a [`RenderCommand`] stream into
//! vello_cpu recording calls (`fill_rect`, `fill_path`, gradients,
//! shadows, non-projective transforms, clip/blend/opacity layers)
//! and renders multithreaded into the surface pixmap. Anything it
//! cannot express faithfully --
//! custom shaders, layer filters beyond blur/morphology/convolve/displacement/lighting/turbulence (captured) and plain
//! Gaussian blur -- makes
//! the **whole frame** fall back to an embedded
//! [`SoftwareBackend`](bitras_software::SoftwareBackend)
//! (tiny-skia), so output is never partially wrong: a frame is
//! rendered by vello_cpu only when every command in it is
//! supported.
//!
//! This mirrors the upstream split used by iced 0.15-dev
//! (`iced_vello_cpu` next to the wgpu renderer) and anyrender
//! (parallel tiny-skia / vello_cpu backends): vello_cpu wins on
//! plain geometry, tiny-skia keeps the full feature surface.
//!
//! Scope notes (v1):
//! - Surface size is capped at `u16::MAX` per axis (vello_cpu API).
//! - `begin_frame_opaque` intentionally does NOT skip clearing:
//!   vello_cpu renders over the existing pixmap contents.
//! - `execute` without a preceding `begin_frame` accumulates onto
//!   the previous frame's pixels, matching the software backend's
//!   contract (the fallback receives the same call sequence).

use bitras_core::backend::{BackendSurface, RenderBackend};
use bitras_core::color::{Color, Gradient, GradientSpread, InterpSpace};
use bitras_core::command::RenderCommand;
use bitras_core::geometry::{DashPattern, Path2D, PathCommand, Rect};
use bitras_core::geometry::{StrokeCap, StrokeJoin};
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{
    BlendMode, ClipCombine, ClipRule, Convolve, Displacement, DisplacementMap, EllipsizeMode,
    ImageFilter, Lighting, MaskStyle, MorphOp, Morphology, TextAlign, TextDirection, TextHinting,
    TextSpan, TextWrap, TurbType, Turbulence, VerticalAlign,
};
use bitras_core::svg::{SvgDocument, SvgElement, SvgTransform};
use bitras_textlayout::{shape_run, text_layout_key, LayoutCache, ShapeParams};
use cosmic_text::{Buffer, CacheKey, CacheKeyFlags, Metrics, SwashCache, SwashContent};

use std::collections::HashMap;
use std::sync::Arc;

use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::filter_effects::{Filter, FilterFunction};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Join, Point, Rect as KRect, Shape, Stroke, Vec2};
use vello_cpu::peniko::{
    BlendMode as PBlend, Blob, Brush, Compose, Extend, Fill, Gradient as PGradient, ImageAlphaType,
    ImageData as PImageData, ImageFormat, ImageQuality, ImageSampler, Mix,
};
use vello_cpu::{Image as VImage, ImageSource};
use vello_cpu::{
    Pixmap, RasterizerSettings, RenderContext, RenderSettings, ResetOptions, Resources,
};

/// vello_cpu surface limit (u16 dimensions in its API).
const MAX_DIM: u32 = u16::MAX as u32;

/// WP-05b: cap on pooled per-slot surface contexts in
/// `translate` (mirrors the software surface-pool bound).
const MAX_SURFACE_POOL_ENTRIES: usize = 16;

/// Hybrid CPU backend: vello_cpu for simple frames, tiny-skia
/// fallback for everything else (per frame, never mixed).
pub struct VelloCpuBackend {
    ctx: Option<RenderContext>,
    resources: Resources,
    pixmap: Pixmap,
    /// WP-05b: lazily created on the first fallback frame (saves a
    /// full `wxhx4` software surface per backend instance until
    /// one is actually needed). Invariant: `Some` whenever
    /// `last_frame_fell_back` is set and creation succeeded.
    fallback: Option<Box<bitras_software::SoftwareBackend>>,
    width: u32,
    height: u32,
    /// F-277: native mono-text path state (shared shaping via
    /// bitras-textlayout; outlines via swash).
    buffer: Buffer,
    swash_cache: SwashCache,
    scale_ctx: swash::scale::ScaleContext,
    layout_cache: LayoutCache,
    /// Bounded cache of glyph-space outlines keyed by face, glyph,
    /// size, variations, weight and hinting flags. Outlines are
    /// independent of pen position and subpixel bins.
    glyph_outline_cache: GlyphOutlineCache,
    /// F-278: decoded-image pixmap cache by store id (mirrors the
    /// software backend's F-197 cache; store ids are monotonic and
    /// entries are immutable, so no invalidation is needed beyond
    /// the dims liveness check on each draw).
    image_cache: HashMap<u64, Arc<Pixmap>>,
    /// F-279: parked alternate context. vello_cpu filter effects
    /// panic in the multi-threaded dispatcher, so blur-layer
    /// frames swap in a single-threaded context (this slot then
    /// parks the main one) and plain frames swap back.
    ctx_alt: Option<RenderContext>,
    /// F-286: pooled per-slot surface contexts (single-threaded;
    /// swapped with the main context at PushSurface/PopSurface).
    surface_pool: HashMap<u16, RenderContext>,
    /// F-286: rendered surface pixmaps by slot (blitted by
    /// DrawSurface like the software pool).
    surface_pixmaps: HashMap<u16, Arc<Pixmap>>,
    /// F-287/F-305: masked-layer capture context pools (free
    /// lists; stacks of parked contexts live in the captures).
    capture_ctx_pool: Vec<RenderContext>,
    capture_mask_pool: Vec<RenderContext>,
    capture_elem_pm_pool: Vec<Arc<Pixmap>>,
    capture_mask_pm_pool: Vec<Arc<Pixmap>>,
    /// F-299: color-glyph bitmap cache by cosmic CacheKey.
    glyph_pm_cache: HashMap<CacheKey, Arc<Pixmap>>,
    /// F-301: SDF glyph bitmap cache by (CacheKey, tint rgba).
    sdf_pm_cache: HashMap<(CacheKey, [u8; 4]), Arc<Pixmap>>,
    /// Set when the current frame fell back (telemetry/tests).
    last_frame_fell_back: bool,
    /// An earlier `execute()` batch this frame was recorded into the
    /// vello context (used to preserve it across a fallback transition).
    native_recorded: bool,
    /// `execute()` calls seen this frame (the backend assumes one).
    executes_this_frame: u32,
}

fn pixmap_bytes(p: &Pixmap) -> usize {
    p.data_as_u8_slice().len()
}

fn cache_total_bytes<K>(map: &std::collections::HashMap<K, Arc<Pixmap>>) -> usize {
    map.values().map(|p| pixmap_bytes(p)).sum()
}

fn render_settings() -> RenderSettings {
    // WP-05b: cap the dispatcher at 8 threads (oversubscription
    // past that measured worse on the target machines); the
    // `BITRAS_VELLO_THREADS` override stays respected, clamped.
    let from_env = std::env::var("BITRAS_VELLO_THREADS")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|n| *n > 0);
    let threads = from_env.unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| (n.get().saturating_sub(1).max(1)) as u16)
            .unwrap_or(1)
    });
    RenderSettings {
        num_threads: threads.clamp(1, 8),
        ..Default::default()
    }
}

impl VelloCpuBackend {
    /// Create a backend for a `width`x`height` surface. Returns
    /// `None` for zero or oversized dimensions.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM {
            return None;
        }
        let buffer = {
            let mut fs = bitras_fonts::font_system()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            Buffer::new(&mut fs, Metrics::new(14.0, 18.0))
        };
        let mut glyph_outline_cache = GlyphOutlineCache::default();
        glyph_outline_cache.set_atlas_enabled(glyph_atlas_enabled_from_env());
        Some(VelloCpuBackend {
            ctx: Some(RenderContext::new_with(
                width as u16,
                height as u16,
                render_settings(),
            )),
            resources: Resources::new(),
            pixmap: Pixmap::new(width as u16, height as u16),
            fallback: None,
            width,
            height,
            buffer,
            swash_cache: SwashCache::new(),
            scale_ctx: swash::scale::ScaleContext::default(),
            layout_cache: LayoutCache::new(),
            glyph_outline_cache,
            image_cache: HashMap::new(),
            ctx_alt: None,
            surface_pool: HashMap::new(),
            surface_pixmaps: HashMap::new(),
            capture_ctx_pool: Vec::new(),
            capture_mask_pool: Vec::new(),
            capture_elem_pm_pool: Vec::new(),
            capture_mask_pm_pool: Vec::new(),
            glyph_pm_cache: HashMap::new(),
            sdf_pm_cache: HashMap::new(),
            last_frame_fell_back: false,
            native_recorded: false,
            executes_this_frame: 0,
        })
    }

    /// Whether the most recent `execute` used the tiny-skia
    /// fallback (frame had unsupported commands).
    pub fn last_frame_fell_back(&self) -> bool {
        self.last_frame_fell_back
    }

    /// Swap between the main (multi-threaded) context and the
    /// parked single-threaded one (F-279 filter support). The
    /// inactive context is parked in `ctx_alt`.
    fn swap_context_kind(&mut self, single: bool) {
        let is_single = self.ctx.as_ref().is_some_and(|c| !c.is_multi_threaded());
        if is_single == single {
            return;
        }
        let alt = self.ctx_alt.take();
        self.ctx_alt = self.ctx.take();
        self.ctx = alt;
        if self.ctx.is_none() {
            self.ctx = Some(RenderContext::new_with(
                self.width as u16,
                self.height as u16,
                if single {
                    // vello_cpu: 0 selects the single-threaded
                    // dispatcher (with filter support).
                    RenderSettings {
                        num_threads: 0,
                        ..Default::default()
                    }
                } else {
                    render_settings()
                },
            ));
        }
        if let Some(ctx) = self.ctx.as_mut() {
            ctx.reset();
        }
    }

    fn fresh_context(&mut self) {
        // Reuse the dispatcher (thread pool) across frames:
        // reset() clears recording state without recreating it.
        // (Recreating the context per frame re-spawns the pool.)
        match self.ctx.as_mut() {
            Some(ctx) => ctx.reset(),
            None => {
                self.ctx = Some(RenderContext::new_with(
                    self.width as u16,
                    self.height as u16,
                    render_settings(),
                ));
            }
        }
    }

    /// Route `commands` to the embedded software backend for this
    /// frame. When an earlier batch was already recorded natively and
    /// this batch was rejected *before* recording (`partial == false`),
    /// rasterize that prefix and seed the fallback with it so no
    /// earlier work is lost. A mid-recording rejection (`partial`)
    /// cannot be separated from the prefix in the same context, so
    /// the context is discarded and only this batch is replayed
    /// (the single-execute-per-frame contract; see `execute`).
    fn fall_back(&mut self, commands: &[RenderCommand], partial: bool) {
        self.last_frame_fell_back = true;
        let mut snapshot: Option<Vec<u8>> = None;
        if self.native_recorded && !partial {
            self.render_into();
            snapshot = Some(self.pixmap.data_as_u8_slice().to_vec());
            self.native_recorded = false;
        } else if partial {
            if self.native_recorded {
                bitras_core::bitras_warn!(
                    "[bitras-vello-cpu] mid-frame fallback after native recording; \
                     earlier batches in this frame cannot be recovered (single execute() per frame assumed)"
                );
            }
            self.fresh_context();
            self.native_recorded = false;
        }
        // WP-05b: create the software backend on first use and
        // begin it (later frames begin it in `begin_frame`).
        let created = self.fallback.is_none();
        let Some(fb) = self.ensure_fallback() else {
            bitras_core::bitras_warn!(
                "[bitras-vello-cpu] software fallback unavailable at {}x{}; frame dropped",
                self.width,
                self.height
            );
            return;
        };
        if created {
            fb.begin_frame();
        }
        if let Some(snapshot) = snapshot {
            let _ = fb.replace_framebuffer_rgba8(&snapshot);
        }
        fb.execute(commands);
    }

    /// Create the embedded software backend on first use (at the
    /// current surface size); `None` only if it rejects the size.
    fn ensure_fallback(&mut self) -> Option<&mut bitras_software::SoftwareBackend> {
        if self.fallback.is_none() {
            self.fallback =
                bitras_software::SoftwareBackend::new(self.width, self.height).map(Box::new);
        }
        self.fallback.as_deref_mut()
    }

    fn render_into(&mut self) {
        if let Some(ctx) = self.ctx.as_mut() {
            // The multithreaded dispatcher requires an explicit
            // flush before rasterization (single-threaded does not).
            ctx.flush();
            // TargetInit::Clear (default): measured faster than
            // SrcOver on this setup (the packer clears as it goes).
            // begin_frame's own clear is then redundant but cheap
            // insurance for accumulate-without-begin_frame callers.
            ctx.render_with(
                &mut self.pixmap,
                &mut self.resources,
                RasterizerSettings::default(),
            );
        }
    }
}

impl RenderBackend for VelloCpuBackend {
    fn begin_frame(&mut self) {
        self.fresh_context();
        self.pixmap.data_as_u8_slice_mut().fill(0);
        self.last_frame_fell_back = false;
        self.native_recorded = false;
        self.executes_this_frame = 0;
        if let Some(fb) = self.fallback.as_deref_mut() {
            fb.begin_frame();
        }
    }

    fn begin_frame_opaque(&mut self) {
        // Deliberately NOT skipping the clear (see crate docs):
        // vello_cpu renders over the existing pixmap contents, so
        // an opaque frame that does not cover the surface would
        // show stale pixels. Always do a full clear.
        self.begin_frame();
    }

    fn end_frame(&mut self) {
        if self.last_frame_fell_back {
            if let Some(fb) = self.fallback.as_deref_mut() {
                fb.end_frame();
            }
        } else {
            self.render_into();
        }
    }

    fn execute(&mut self, commands: &[RenderCommand]) {
        self.executes_this_frame = self.executes_this_frame.saturating_add(1);
        if self.executes_this_frame > 1 {
            bitras_core::bitras_warn!(
                "[bitras-vello-cpu] multiple execute() calls in one frame; \
                 single-execute-per-frame is the supported contract (later batches may fall back)"
            );
        }
        if !translate_supported(commands) {
            self.fall_back(commands, false);
            return;
        }
        if self.ctx.is_none() {
            self.fresh_context();
        }
        // F-279: filter-effect layers panic in vello_cpu's
        // multi-threaded dispatcher; route such frames through
        // the single-threaded context (and back for plain ones).
        // Like the whole-frame fallback, this assumes the
        // recorded stream arrives in a single execute per frame.
        let needs_filter = commands
            .iter()
            .any(|c| matches!(c, RenderCommand::PushLayer { blur, .. } if *blur > 0.0));
        self.swap_context_kind(needs_filter);
        // F-277: one font-system lock for the whole execute when
        // text is present (shaping + glyph raster peeks).
        let needs_fs = commands.iter().any(|c| {
            matches!(
                c,
                RenderCommand::DrawTextRun { .. } | RenderCommand::DrawTextRunOnPath { .. }
            )
        });
        let mut fs_guard = if needs_fs {
            Some(
                bitras_fonts::font_system()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()),
            )
        } else {
            None
        };
        let fs = fs_guard.as_deref_mut();
        let ctx = self.ctx.as_mut().expect("context present");
        // Always run (not debug_assert): the recording side
        // effects ARE the render; eliding them in release would
        // silently produce blank frames.
        if !translate(
            ctx,
            commands,
            &mut TranslateCtx {
                fs,
                swash_cache: &mut self.swash_cache,
                scale_ctx: &mut self.scale_ctx,
                layout_cache: &mut self.layout_cache,
                glyph_outline_cache: &mut self.glyph_outline_cache,
                buffer: &mut self.buffer,
                image_cache: &mut self.image_cache,
                resources: &mut self.resources,
                surface_pool: &mut self.surface_pool,
                surface_pixmaps: &mut self.surface_pixmaps,
                capture_ctx_pool: &mut self.capture_ctx_pool,
                capture_mask_pool: &mut self.capture_mask_pool,
                capture_elem_pm_pool: &mut self.capture_elem_pm_pool,
                capture_mask_pm_pool: &mut self.capture_mask_pm_pool,
                glyph_pm_cache: &mut self.glyph_pm_cache,
                sdf_pm_cache: &mut self.sdf_pm_cache,
                replay_depth: 0,
                transform_stack: Vec::new(),
                layer_prev_transforms: Vec::new(),
                surface_stack: Vec::new(),
                clip_depth: 0,
                layer_depth: 0,
                captures: Vec::new(),
                clip_captures: Vec::new(),
                clip_stack: Vec::new(),
                surface_coverages: Vec::new(),
            },
        ) {
            self.fall_back(commands, true);
        } else {
            self.native_recorded = true;
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM {
            return;
        }
        self.width = width;
        self.height = height;
        self.ctx_alt = None;
        self.surface_pool.clear();
        self.surface_pixmaps.clear();
        self.capture_ctx_pool.clear();
        self.capture_mask_pool.clear();
        self.capture_elem_pm_pool.clear();
        self.capture_mask_pm_pool.clear();
        self.pixmap = Pixmap::new(width as u16, height as u16);
        // `fresh_context`/`reset()` keeps the context's creation size;
        // a resized surface needs the explicit re-dimensioning call
        // (`reset_with` replaced `reset_and_resize` in vello_cpu 0.5).
        match self.ctx.as_mut() {
            Some(ctx) => ctx.reset_with(ResetOptions {
                size: Some((width as u16, height as u16)),
                shrink: false,
            }),
            None => self.fresh_context(),
        }
        if let Some(fb) = self.fallback.as_deref_mut() {
            fb.resize(width, height);
        }
    }

    fn surface_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn pixels(&self) -> (u32, u32, Vec<u8>) {
        if self.last_frame_fell_back {
            if let Some(fb) = self.fallback.as_ref() {
                let (w, h, px) = fb.pixels();
                return (w, h, px.to_vec());
            }
        }
        (
            self.width,
            self.height,
            self.pixmap.data_as_u8_slice().to_vec(),
        )
    }
}

impl BackendSurface for VelloCpuBackend {
    fn name(&self) -> &'static str {
        "BITRAS Render (vello_cpu hybrid)"
    }

    fn load_font_data(&mut self, data: &[u8]) {
        // Native text shapes through the global font system;
        // the fallback additionally needs the data for frames
        // that fall back wholesale. The software backend's
        // registration is exactly the global one, so an absent
        // (not yet created) fallback loses nothing by inlining it.
        match self.fallback.as_deref_mut() {
            Some(fb) => fb.load_font_data(data),
            None => {
                let _ = bitras_fonts::load_font_data(data.to_vec());
            }
        }
    }

    fn take_frame_timing(&mut self) -> bitras_core::backend::FrameTiming {
        if self.last_frame_fell_back {
            if let Some(fb) = self.fallback.as_deref_mut() {
                return fb.take_frame_timing();
            }
        }
        // WP-05b: basic native-path counters (glyph pixmap
        // cache + layout cache sizes). Phase timings are
        // measured externally by the bench harness wall clock.
        bitras_core::backend::FrameTiming {
            glyph_cache_entries: self.glyph_pm_cache.len(),
            glyph_cache_bytes: cache_total_bytes(&self.glyph_pm_cache) as u64,
            shape_cache_entries: self.layout_cache.entries.len(),
            shape_cache_bytes: self.layout_cache.bytes,
            ..Default::default()
        }
    }

    fn copy_framebuffer(&self, dst: &mut [u8]) -> bool {
        if self.last_frame_fell_back {
            return match self.fallback.as_ref() {
                Some(fb) => fb.copy_framebuffer(dst),
                None => false,
            };
        }
        let src = self.pixmap.data_as_u8_slice();
        if dst.len() != src.len() {
            return false;
        }
        dst.copy_from_slice(src);
        true
    }

    /// WP-05b: fused BGRA copy (single pass over the pixmap),
    /// instead of the default copy-then-swap second pass.
    fn copy_framebuffer_bgra(&self, dst: &mut [u8]) -> bool {
        if self.last_frame_fell_back {
            return match self.fallback.as_ref() {
                Some(fb) => fb.copy_framebuffer_bgra(dst),
                None => false,
            };
        }
        let src = self.pixmap.data_as_u8_slice();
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

    fn encode_frame_png(&self) -> Option<Vec<u8>> {
        if self.last_frame_fell_back {
            if let Some(fb) = self.fallback.as_ref() {
                // Delegate to the embedded backend's encoder over
                // the current pixels (screenshot parity with software).
                return fb.encode_frame_png();
            }
        }
        // F-251: encode the vello pixmap itself (premultiplied
        // RGBA8, same layout tiny-skia expects) instead of
        // reporting None; the fallback pixmap holds a stale frame.
        tiny_skia::PixmapRef::from_bytes(self.pixmap.data_as_u8_slice(), self.width, self.height)?
            .encode_png()
            .ok()
    }

    fn new_offscreen(&self, width: u32, height: u32) -> Option<Box<dyn BackendSurface>> {
        VelloCpuBackend::new(width, height).map(|b| Box::new(b) as Box<dyn BackendSurface>)
    }
}

// ---------------------------------------------------------------------
// Translation: RenderCommand stream -> vello_cpu recording.
// `translate_supported` is the pure gate; `translate` performs the
// recording and must agree (debug-asserted in execute).
// ---------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
/// Mutable state threaded through `translate` and its extracted
/// arm helpers (WP-19 context bundle; replaces the 19-parameter
/// signature). `ctx` stays the borrowed recording context; every
/// mutable cache/pool/stack lives here so arm helpers take
/// `&mut TranslateCtx` instead of long parameter lists.
pub(crate) struct TranslateCtx<'a> {
    pub fs: Option<&'a mut cosmic_text::FontSystem>,
    pub swash_cache: &'a mut SwashCache,
    pub scale_ctx: &'a mut swash::scale::ScaleContext,
    pub layout_cache: &'a mut LayoutCache,
    pub glyph_outline_cache: &'a mut GlyphOutlineCache,
    pub buffer: &'a mut Buffer,
    pub image_cache: &'a mut HashMap<u64, Arc<Pixmap>>,
    pub resources: &'a mut Resources,
    pub surface_pool: &'a mut HashMap<u16, RenderContext>,
    pub surface_pixmaps: &'a mut HashMap<u16, Arc<Pixmap>>,
    pub capture_ctx_pool: &'a mut Vec<RenderContext>,
    pub capture_mask_pool: &'a mut Vec<RenderContext>,
    pub capture_elem_pm_pool: &'a mut Vec<Arc<Pixmap>>,
    pub capture_mask_pm_pool: &'a mut Vec<Arc<Pixmap>>,
    pub glyph_pm_cache: &'a mut HashMap<CacheKey, Arc<Pixmap>>,
    pub sdf_pm_cache: &'a mut HashMap<(CacheKey, [u8; 4]), Arc<Pixmap>>,
    pub replay_depth: u8,
    pub transform_stack: Vec<Affine>,
    pub layer_prev_transforms: Vec<Affine>,
    pub surface_stack: Vec<SurfaceEntry>,
    pub clip_depth: usize,
    pub layer_depth: usize,
    pub captures: Vec<MaskCapture>,
    pub clip_captures: Vec<ClipCapture>,
    pub clip_stack: Vec<(Path2D, ClipRule)>,
    pub surface_coverages: Vec<Option<Vec<u8>>>,
}

fn translate(
    ctx: &mut RenderContext,
    commands: &[RenderCommand],
    t: &mut TranslateCtx<'_>,
) -> bool {
    let replay_depth = t.replay_depth;
    let mut layer_depth = t.layer_depth;
    for (idx, cmd) in commands.iter().enumerate() {
        match cmd {
            RenderCommand::FillRect {
                rect,
                color,
                border_radius,
            } => {
                ctx.set_paint(vello_color(*color));
                if has_radius(*border_radius) {
                    ctx.fill_path(&rounded_path(kurbo_rect(*rect), *border_radius));
                } else {
                    ctx.fill_rect(&kurbo_rect(*rect));
                }
            }
            RenderCommand::StrokeRect {
                rect,
                color,
                width,
                border_radius,
            } => {
                ctx.set_paint(vello_color(*color));
                // Mirror the software backend's contract (see
                // stroke_rect_impl): sharp borders are inset
                // (inside the rect), rounded ones use the
                // centered path stroke.
                let max_r = border_radius.iter().cloned().fold(0.0f32, f32::max);
                if max_r <= 0.5 && width.is_finite() && *width > 0.0 {
                    let w = *width;
                    let edges = [
                        Rect::new(rect.x, rect.y, rect.width, w),
                        Rect::new(rect.x, rect.y + rect.height - w, rect.width, w),
                        Rect::new(rect.x, rect.y + w, w, rect.height - 2.0 * w),
                        Rect::new(
                            rect.x + rect.width - w,
                            rect.y + w,
                            w,
                            rect.height - 2.0 * w,
                        ),
                    ];
                    for edge in edges {
                        if edge.width > 0.0 && edge.height > 0.0 {
                            ctx.fill_rect(&kurbo_rect(edge));
                        }
                    }
                } else {
                    ctx.set_stroke(stroke_style(
                        *width,
                        StrokeCap::Butt,
                        StrokeCap::Butt,
                        StrokeJoin::Bevel,
                        4.0,
                        None,
                    ));
                    ctx.stroke_path(&rounded_path(kurbo_rect(*rect), *border_radius));
                }
            }
            RenderCommand::FillGradient {
                rect,
                gradient,
                border_radius,
            } => {
                let Some(paint) = vello_gradient(gradient) else {
                    return false;
                };
                ctx.set_paint(Brush::from(paint));
                if has_radius(*border_radius) {
                    ctx.fill_path(&rounded_path(kurbo_rect(*rect), *border_radius));
                } else {
                    ctx.fill_rect(&kurbo_rect(*rect));
                }
            }
            RenderCommand::FillGradientTransformed {
                rect,
                gradient,
                border_radius,
                transform,
            } => {
                let Some(paint) = vello_gradient(gradient) else {
                    return false;
                };
                let Some(affine) = affine_from_mat4(transform) else {
                    return false;
                };
                let base = *ctx.transform();
                ctx.set_transform(base * affine);
                ctx.set_paint(Brush::from(paint));
                if has_radius(*border_radius) {
                    ctx.fill_path(&rounded_path(kurbo_rect(*rect), *border_radius));
                } else {
                    ctx.fill_rect(&kurbo_rect(*rect));
                }
                ctx.set_transform(base);
            }
            RenderCommand::FillPath { path, color, rule } => {
                let Some(bez) = path_to_bez(path) else {
                    return false;
                };
                ctx.set_paint(vello_color(*color));
                if matches!(rule, ClipRule::InverseEvenOdd) {
                    // F-282: EvenOdd-fill of (user-space viewport
                    // AABB + path) paints exactly outside the path.
                    if !fill_inverse_evenodd(ctx, &bez, *color) {
                        return false;
                    }
                } else if matches!(rule, ClipRule::InverseNonZero) {
                    // F-295/F-305: capture -- NZ coverage raster,
                    // AABB fill in a pooled element context,
                    // multiply by inverted coverage alpha, blit.
                    // Pool stacks make this safe in any phase.
                    {
                        let (vw, vh) = (ctx.width(), ctx.height());
                        let mut parked = swap_in_ctx(ctx, acquire_ctx(t.capture_mask_pool, vw, vh));
                        let cov_arc =
                            rasterize_nz_coverage(ctx, &bez, t.capture_mask_pm_pool, t.resources);
                        std::mem::swap(ctx, &mut parked);
                        release_ctx(t.capture_mask_pool, parked);
                        let cov_bytes: Vec<u8> = cov_arc.data_as_u8_slice().to_vec();
                        release_pm(t.capture_mask_pm_pool, cov_arc);
                        let mut parked2 = swap_in_ctx(ctx, acquire_ctx(t.capture_ctx_pool, vw, vh));
                        let Some(aabb) = viewport_aabb_path(ctx) else {
                            return false;
                        };
                        ctx.set_paint(vello_color(*color));
                        ctx.fill_path(&aabb);
                        let mut elem_arc =
                            rasterize_to_arc(ctx, t.capture_elem_pm_pool, t.resources);
                        std::mem::swap(ctx, &mut parked2);
                        release_ctx(t.capture_ctx_pool, parked2);
                        if let Some(elem) = Arc::get_mut(&mut elem_arc) {
                            let dst = elem.data_as_u8_slice_mut();
                            if dst.len() == cov_bytes.len() {
                                for (d, m) in dst
                                    .as_chunks_mut::<4>()
                                    .0
                                    .iter_mut()
                                    .zip(cov_bytes.as_chunks::<4>().0.iter())
                                {
                                    let f = 255 - u16::from(m[3]);
                                    for c in d.iter_mut() {
                                        *c = ((*c as u16 * f + 127) / 255) as u8;
                                    }
                                }
                            }
                        }
                        blit_pm(ctx, &elem_arc);
                        release_pm(t.capture_elem_pm_pool, elem_arc);
                    }
                } else {
                    ctx.set_fill_rule(match rule {
                        ClipRule::NonZero | ClipRule::InverseNonZero => Fill::NonZero,
                        ClipRule::EvenOdd | ClipRule::InverseEvenOdd => Fill::EvenOdd,
                    });
                    ctx.fill_path(&bez);
                    ctx.set_fill_rule(Fill::NonZero);
                }
            }
            RenderCommand::StrokePath { path, stroke } => {
                let Some(bez) = path_to_bez(path) else {
                    return false;
                };
                // F-279: gradient strokes paint with the
                // gradient brush; dashed strokes ride kurbo
                // dashing (segments/phase from DashPattern).
                match &stroke.gradient {
                    Some(g) => {
                        let Some(paint) = vello_gradient(g) else {
                            return false;
                        };
                        ctx.set_paint(Brush::from(paint));
                    }
                    None => ctx.set_paint(vello_color(stroke.color)),
                }
                ctx.set_stroke(stroke_style(
                    stroke.width,
                    stroke.cap_start,
                    stroke.cap_end,
                    stroke.join,
                    stroke.miter_limit,
                    stroke.dash.as_ref(),
                ));
                ctx.stroke_path(&bez);
            }
            RenderCommand::DrawShadow { rect, shadow } => {
                // `rect` already includes `shadow.offset` (the batcher
                // applies it before emitting, and `command.rs` documents
                // that contract); adding it again here painted every
                // shadow at twice the intended offset.
                let shifted = kurbo_rect(*rect);
                ctx.set_paint(vello_color(shadow.color));
                if shadow.blur_radius > 0.0 {
                    ctx.fill_blurred_rounded_rect(&shifted, 0.0, shadow.blur_radius);
                } else {
                    ctx.fill_rect(&shifted);
                }
            }
            RenderCommand::PushTransform { matrix } => {
                let Some(affine) = affine_from_mat4(matrix) else {
                    return false;
                };
                t.transform_stack.push(*ctx.transform());
                ctx.set_transform(*ctx.transform() * affine);
            }
            RenderCommand::PopTransform => {
                if let Some(prev) = t.transform_stack.pop() {
                    ctx.set_transform(prev);
                }
            }
            RenderCommand::SetClipPath { path, rule, op } => {
                let (ok, d) = translate_set_clip(ctx, path, rule, op, t);
                let _ = d;
                if !ok {
                    return false;
                }
            }
            RenderCommand::ResetClipPath => {
                if !translate_reset_clip(ctx, t) {
                    return false;
                }
            }
            RenderCommand::PushLayer {
                opacity,
                blend,
                blur,
                offset,
                mask_style,
                morphology,
                convolve,
                displacement,
                lighting,
                turbulence,
                ..
            } => {
                let (ok, d) = translate_push_layer(
                    ctx,
                    opacity,
                    blend,
                    blur,
                    offset,
                    mask_style,
                    morphology,
                    convolve,
                    displacement,
                    lighting,
                    turbulence,
                    commands,
                    idx,
                    t,
                );
                layer_depth = d;
                if !ok {
                    return false;
                }
            }
            RenderCommand::PopLayer => {
                let (ok, d) = translate_pop_layer(ctx, commands, t);
                layer_depth = d;
                if !ok {
                    return false;
                }
            }
            RenderCommand::PushMask { alpha } => {
                // F-287/F-305: inside the top capture, swap to a
                // mask recording context from the pool stack;
                // anywhere else (including a non-capturable
                // masked layer) fall back whole.
                let Some(cap) = t.captures.last_mut() else {
                    return false;
                };
                if cap.elem_parked.is_some() {
                    return false;
                }
                cap.alpha_mode = *alpha;
                let (vw, vh) = (ctx.width(), ctx.height());
                let parked = swap_in_ctx(ctx, acquire_ctx(t.capture_mask_pool, vw, vh));
                if let Some(cap) = t.captures.last_mut() {
                    cap.elem_parked = Some(parked);
                }
            }
            RenderCommand::PopMask => {
                let Some(cap) = t.captures.last_mut() else {
                    return false;
                };
                if cap.elem_parked.is_none() {
                    return false;
                }
                let arc = rasterize_to_arc(ctx, t.capture_mask_pm_pool, t.resources);
                if let Some(cap) = t.captures.last_mut() {
                    cap.mask_pm = Some(arc);
                }
                let mut elem_ctx = t
                    .captures
                    .last_mut()
                    .expect("checked above")
                    .elem_parked
                    .take()
                    .expect("checked above");
                std::mem::swap(ctx, &mut elem_ctx);
                release_ctx(t.capture_mask_pool, elem_ctx);
            }
            RenderCommand::DrawImage {
                rect,
                handle,
                opacity,
                rotation,
                filter,
                uv_rect,
            } => {
                // Store miss / bad crop: the software backend drops
                // the draw and counts it -- skipping stays native
                // and pixel-identical (F-278).
                let Some((src, src_w, src_h)) =
                    resolve_image_source(t.image_cache, handle.0, *uv_rect, *filter, *rect)
                else {
                    continue;
                };
                let quality = match filter {
                    ImageFilter::Nearest => ImageQuality::Low,
                    ImageFilter::Bilinear | ImageFilter::MipMap => ImageQuality::Medium,
                    ImageFilter::Bicubic => ImageQuality::High,
                };
                let image = VImage {
                    image: ImageSource::Pixmap(src),
                    sampler: ImageSampler {
                        x_extend: Extend::Pad,
                        y_extend: Extend::Pad,
                        quality,
                        alpha: opacity.clamp(0.0, 1.0),
                    },
                };
                // Paint transform maps image texels into the dest
                // rect (pre-scene-transform); rotation about the
                // rect center rides the scene transform exactly
                // like the software backend's dest matrix (F-008).
                let prev_paint = *ctx.paint_transform();
                let prev_transform = *ctx.transform();
                ctx.set_paint_transform(
                    Affine::translate((rect.x as f64, rect.y as f64))
                        * Affine::scale_non_uniform(
                            rect.width as f64 / src_w as f64,
                            rect.height as f64 / src_h as f64,
                        ),
                );
                if rotation.is_finite() && rotation.abs() > f32::EPSILON {
                    let cx = rect.x as f64 + rect.width as f64 * 0.5;
                    let cy = rect.y as f64 + rect.height as f64 * 0.5;
                    let rot = Affine::translate((cx, cy))
                        * Affine::rotate((*rotation) as f64)
                        * Affine::translate((-cx, -cy));
                    ctx.set_transform(prev_transform * rot);
                }
                ctx.set_paint(Brush::Image(image));
                ctx.fill_rect(&kurbo_rect(*rect));
                ctx.set_paint_transform(prev_paint);
                ctx.set_transform(prev_transform);
            }
            RenderCommand::DrawSvg {
                rect,
                document,
                rotation,
            } => {
                if !translate_svg(ctx, *rect, document, *rotation) {
                    return false;
                }
            }
            RenderCommand::PushSurface { slot } => {
                if !translate_push_surface(ctx, *slot, t) {
                    return false;
                }
            }
            RenderCommand::PopSurface => {
                if t.surface_stack.is_empty() {
                    continue;
                }
                if !translate_pop_surface(ctx, t) {
                    return false;
                }
            }
            RenderCommand::DrawSurface { slot } => {
                // F-286: identity-space blit (software parity:
                // active transform ignored, clip layers still
                // apply in device space).
                if let Some(pm) = t.surface_pixmaps.get(slot) {
                    blit_pm(ctx, pm);
                }
            }
            RenderCommand::DrawGlass {
                rect,
                blur_radius,
                tint,
                border_radius,
            } => {
                if replay_depth > 0
                    || !t.captures.is_empty()
                    || !t.clip_captures.is_empty()
                    || !t.surface_stack.is_empty()
                    || layer_depth > 0
                {
                    return false;
                }
                if !translate_glass(
                    ctx,
                    commands,
                    idx,
                    *rect,
                    *blur_radius,
                    Some(*tint),
                    *border_radius,
                    t.fs.as_deref_mut(),
                    t.swash_cache,
                    t.scale_ctx,
                    t.layout_cache,
                    t.glyph_outline_cache,
                    t.buffer,
                    t.image_cache,
                    t.resources,
                    t.surface_pool,
                    t.surface_pixmaps,
                    t.capture_ctx_pool,
                    t.capture_mask_pool,
                    t.capture_elem_pm_pool,
                    t.capture_mask_pm_pool,
                    t.glyph_pm_cache,
                    t.sdf_pm_cache,
                    replay_depth,
                ) {
                    return false;
                }
            }
            RenderCommand::BackdropFilter {
                rect,
                blur_radius,
                border_radius,
            } => {
                if replay_depth > 0
                    || !t.captures.is_empty()
                    || !t.clip_captures.is_empty()
                    || !t.surface_stack.is_empty()
                    || layer_depth > 0
                {
                    return false;
                }
                if !translate_glass(
                    ctx,
                    commands,
                    idx,
                    *rect,
                    *blur_radius,
                    None,
                    *border_radius,
                    t.fs.as_deref_mut(),
                    t.swash_cache,
                    t.scale_ctx,
                    t.layout_cache,
                    t.glyph_outline_cache,
                    t.buffer,
                    t.image_cache,
                    t.resources,
                    t.surface_pool,
                    t.surface_pixmaps,
                    t.capture_ctx_pool,
                    t.capture_mask_pool,
                    t.capture_elem_pm_pool,
                    t.capture_mask_pm_pool,
                    t.glyph_pm_cache,
                    t.sdf_pm_cache,
                    replay_depth,
                ) {
                    return false;
                }
            }
            RenderCommand::DrawTextRun { .. } | RenderCommand::DrawTextRunOnPath { .. } => {
                let Some(fs) = t.fs.as_deref_mut() else {
                    return false;
                };
                let allow_atlas = t.replay_depth == 0
                    && t.captures.is_empty()
                    && t.clip_captures.is_empty()
                    && t.surface_stack.is_empty()
                    && layer_depth == 0
                    && t.clip_depth == 0;
                if !translate_text_run(
                    ctx,
                    t.resources,
                    allow_atlas,
                    fs,
                    t.swash_cache,
                    t.scale_ctx,
                    t.layout_cache,
                    t.glyph_outline_cache,
                    t.buffer,
                    t.glyph_pm_cache,
                    t.sdf_pm_cache,
                    cmd,
                ) {
                    return false;
                }
            }
            _ => return false,
        }
        let _ = Vec2::ZERO;
    }
    // Unterminated capture/clip-capture regions are malformed
    // streams; fall the frame back rather than emit partial work.
    t.captures.is_empty() && t.clip_captures.is_empty()
}

mod convert;

use convert::*;
mod capture;

use capture::*;
mod svg;

use svg::*;
mod images;

use images::*;
mod text;

use text::*;

#[cfg(test)]
mod tests;
