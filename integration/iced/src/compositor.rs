use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[cfg(feature = "opengl")]
use std::rc::Rc;

use iced_core::backend::{self, Error, Reason};
use iced_core::renderer;
use iced_core::Color;
use iced_graphics::compositor::{self, Compositor as CompositorTrait, Information, SurfaceError};
use iced_graphics::{Shell, Viewport};

use bitras_core::adaptive::{FrameStats as AdaptiveFrameStats, QualityLevel};
use bitras_core::backend::{BackendSurface, FrameTiming};
use bitras_core::color::Color as BitrasColor;
use bitras_core::command::{scale_commands, RenderCommand};
use bitras_core::geometry::Rect;
use bitras_core::render_graph;

#[cfg(feature = "software")]
use bitras_software::SoftwareBackend;

#[cfg(feature = "vello-cpu")]
use bitras_vello_cpu::VelloCpuBackend;

use crate::renderer::{BitrasRenderer, ScreenshotError};

/// Per-compositor layout-detection metadata (F-215, eval D-05):
/// the app's boot/detection bridge records the active layout here
/// for screenshot sidecars. Formerly a process-global static, so
/// two compositors (or parallel tests) bled into each other.
#[derive(Default)]
struct LayoutMeta {
    name: String,
    source: String,
}

impl LayoutMeta {
    fn set(&mut self, name: &str, source: &str) {
        self.name = name.to_string();
        self.source = source.to_string();
    }
}
/// Damage generation counter. Each surface remembers the epoch it
/// last presented at; a mismatch means its prev_commands/prev_size
/// must be dropped so the frame is fully redrawn and its pixels
/// re-copied. Used after a window unmap/map (X11) where the server
/// discarded the surface pixels. A per-surface epoch (instead of a
/// one-shot boolean) keeps multi-window apps correct: presenting one
/// window no longer consumes another window's invalidation.
static DAMAGE_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Monotonic id for compositor surfaces. The shared backend framebuffer
/// can only hold one surface's pixels at a time, so `present` uses this
/// to detect a surface switch and force a full redraw instead of a
/// partial-damage copy over another surface's pixels.
static NEXT_SURFACE_ID: AtomicU64 = AtomicU64::new(1);

/// Checked RGBA byte count for a frame/screenshot of `width x height`.
/// Performs the multiply in `usize` so u32 wraparound cannot yield a
/// too-small buffer that readback then mismatches.
fn checked_frame_bytes(width: u32, height: u32) -> Option<usize> {
    let bytes = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    // Backend readback paths index with u32 byte counts; reject frames
    // that would wrap that range (e.g. 65536x65536x4 = 16 GiB).
    (bytes <= u32::MAX as usize).then_some(bytes)
}

/// Force the next frame on every surface to be rasterized and
/// presented in full, bypassing the damage tracker. Call after the
/// window's backing pixels were discarded (e.g. X11 unmap/map) so
/// the compositor does not keep showing stale pixels or a blank
/// buffer.
pub fn invalidate_damage() {
    DAMAGE_EPOCH.fetch_add(1, Ordering::AcqRel);
}

#[derive(Default, Clone, Debug)]
pub struct CompositorFrameStats {
    pub scene_nodes: usize,
    pub commands: usize,
    /// D16: command-graph build + background insertion, previously excluded
    /// from every reported duration and silently attributed to wall time.
    pub build_us: u64,
    pub raster_us: u64,
    /// D16: framebuffer -> softbuffer copy, previously folded into
    /// `present_us`.
    pub readback_us: u64,
    /// D16: `buffer.present()` only (the copy lives in `readback_us`).
    pub present_us: u64,
    pub width: u32,
    pub height: u32,
    pub pixels_copied: usize,
    pub rect_us: u64,
    pub border_us: u64,
    pub text_shape_us: u64,
    pub swash_us: u64,
    pub blit_us: u64,
    pub glyph_count: usize,
    pub swash_calls: usize,
    pub unique_cache_keys: usize,
    pub clip_commands: usize,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub glyph_cache_entries: usize,
    pub dropped_images: u64,
    pub glyph_misses: u64,
    /// F-149: image-store registrations/evictions this frame.
    pub registrations: u64,
    pub store_evictions: u64,
    /// R3/G11: this frame was identical to the previous one and skipped
    /// rasterization + the framebuffer copy (zero-cost present).
    pub skipped: bool,
    /// F-151/F-158: how the frame reached the window -- `"egl"` (GPU blit +
    /// swap), `"vulkan"` (WSI swapchain present),
    /// `"copy"` (softbuffer readback), or `"skipped"`.
    pub present_path: &'static str,
    /// F-037 (#63): adaptive quality level from the rolling raster-cost
    /// window (16.6ms budget thresholds in `bitras_core::adaptive`).
    pub quality: QualityLevel,
}

/// Legacy name for [`CompositorFrameStats`]. The short name collided
/// with `bitras_core::adaptive::FrameStats`, which is a different
/// type (the rolling raster-cost accumulator this report reads).
#[deprecated(
    note = "use CompositorFrameStats; `FrameStats` is also the name of bitras_core::adaptive::FrameStats"
)]
pub type FrameStats = CompositorFrameStats;

type SoftbufferSurface =
    softbuffer::Surface<Box<dyn compositor::Display>, Box<dyn compositor::Window>>;

/// F-158/F-209: shared liveness token for a surface's native window.
///
/// `BitrasSurface::drop` marks it dead; the compositor keeps a clone
/// for the one surface whose window owns the backend's single WSI
/// surface (Vulkan/WebGPU share that slot) and detaches the backend
/// surface before the next use when the window has gone away. Without
/// this, dropping the owner window left the backend presenting into a
/// freed native window and blocked every other window from attaching.
#[cfg(any(feature = "vulkan", feature = "webgpu"))]
pub(crate) struct SurfaceLiveness {
    alive: std::sync::atomic::AtomicBool,
}

#[cfg(any(feature = "vulkan", feature = "webgpu"))]
impl SurfaceLiveness {
    fn new() -> Self {
        Self {
            alive: std::sync::atomic::AtomicBool::new(true),
        }
    }

    fn alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    fn mark_dead(&self) {
        self.alive.store(false, Ordering::Release);
    }
}

pub struct BitrasSurface {
    /// Softbuffer backing for the copy present path. `None` when
    /// the backend presents without it (EGL window surfaces) or
    /// allocation failed -- present then reports `Lost` instead of
    /// panicking (D-03: softbuffer used to be created eagerly,
    /// with `expect`, for every backend).
    pub(crate) window: Option<SoftbufferSurface>,
    /// F-151: per-window EGL window surface; present falls back to softbuffer
    /// when this is absent, disabled, or fails.
    #[cfg(feature = "opengl")]
    pub(crate) egl_window: Option<crate::opengl_context::EglWindow>,
    /// F-158: this surface's window is the one attached to the
    /// Vulkan backend for WSI present. The backend holds a single
    /// surface at a time (the OSK product window); further surfaces
    /// present through the copy path.
    ///
    /// iced 0.15 creates the surface before it is configured, so the
    /// native handles are captured here and the attach is deferred to
    /// `configure_surface`, where the dimensions are known.
    #[cfg(feature = "vulkan")]
    pub(crate) vk_attached: bool,
    /// Raw window handles for the deferred Vulkan attach (see
    /// `configure_surface`).
    #[cfg(feature = "vulkan")]
    pub(crate) vk_handles: Option<bitras_core::backend::NativeWindowHandles>,
    /// F-209: this surface's window is the one attached to the
    /// WebGPU backend for window-surface present (single-surface
    /// backend, like Vulkan; further surfaces copy-present).
    /// Handles are captured at creation and attached in
    /// `configure_surface`, exactly as for `vk_attached`.
    #[cfg(feature = "webgpu")]
    pub(crate) wg_attached: bool,
    /// Raw window handles for the deferred WebGPU attach (see
    /// `configure_surface`).
    #[cfg(feature = "webgpu")]
    pub(crate) wg_handles: Option<bitras_core::backend::NativeWindowHandles>,
    /// F-158/F-209: liveness token for the window behind this surface.
    /// The compositor clones it when this surface owns the attached
    /// WSI surface, and `Drop` marks the window gone so the backend is
    /// detached before its next use.
    #[cfg(any(feature = "vulkan", feature = "webgpu"))]
    pub(crate) liveness: Arc<SurfaceLiveness>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    // R3/G11: damage tracking is PER SURFACE. Sharing it at the compositor
    // level let a freshly-created surface (or a second window) skip its
    // first draw when its commands happened to match another surface's.
    prev_size: Option<(u32, u32)>,
    /// Shared with `BitrasCompositor::last_commands` (one allocation
    /// per presented frame; F-218).
    prev_commands: Option<Arc<Vec<RenderCommand>>>,
    /// `DAMAGE_EPOCH` value this surface last presented at; a
    /// mismatch forces a full redraw on the next present.
    damage_epoch_seen: u64,
    /// Stable identity used to detect shared-backend surface switches.
    surface_id: u64,
}

impl Drop for BitrasSurface {
    fn drop(&mut self) {
        // F-158/F-209: the compositor may still hold a backend WSI
        // surface created from this window's handles. Flag the window
        // gone; the compositor detaches at its next entry point before
        // any present/configure touches the native surface.
        #[cfg(any(feature = "vulkan", feature = "webgpu"))]
        self.liveness.mark_dead();
    }
}

pub struct BitrasCompositor {
    /// Backs the copy present path (also the EGL fallback).
    /// `None` only when its creation failed for an OpenGL backend
    /// that can still present via EGL alone (D-03).
    context: Option<softbuffer::Context<Box<dyn compositor::Display>>>,
    frame_count: u64,
    backend: Box<dyn BackendSurface>,
    // G1: owns the EGL display/surface/context while an OpenGL backend is in
    // use (kept current for the window thread providing it).
    #[cfg(feature = "opengl")]
    gl_host: Option<Rc<crate::opengl_context::EglGlHost>>,
    pending_screenshot: Option<PathBuf>,
    pending_exit: Option<u64>,
    // Outcome of the latest screenshot attempt. Persisted across
    // presents: the write happens on the first present, the
    // pending_exit check on a later one (BITRAS_FRAMES > 1), so a
    // per-present local would report failure for a written PNG.
    screenshot_written: bool,
    layout_meta: LayoutMeta,
    // Last presented command list (any surface), replayed by `screenshot`
    // after `present` has cleared `renderer.scene` (bounded by the OSK
    // scene size, ~tens of KB, far below the 1MB RAM gate).
    last_commands: Option<Arc<Vec<RenderCommand>>>,
    skipped_frames: u64,
    /// F-037: rolling raster-cost stats feeding `CompositorFrameStats.quality`.
    adaptive: AdaptiveFrameStats,
    /// F-151: stats of the most recent present, so callers and tests can
    /// assert which present path actually ran without parsing `[prof]` logs.
    last_stats: Option<CompositorFrameStats>,
    /// Raw display connection captured from the `Display` passed to the
    /// compositor constructor -- iced 0.15 keeps `HasDisplayHandle` off the
    /// window, so per-surface GPU setup pairs this with the window's raw
    /// handle. Not owned; borrows the live display connection.
    #[cfg(any(feature = "opengl", feature = "vulkan", feature = "webgpu"))]
    raw_display: Option<crate::raw_handles::RawDisplayHandles>,
    /// F-158/F-209: liveness token of the surface whose window owns the
    /// single attached WSI surface (Vulkan/WebGPU share the backend's
    /// one-surface slot). `None` on the copy present path.
    #[cfg(any(feature = "vulkan", feature = "webgpu"))]
    wsi_owner: Option<Arc<SurfaceLiveness>>,
    /// Surface whose pixels currently occupy the shared backend
    /// framebuffer; `None` until the first rasterized present.
    backend_frame_owner: Option<u64>,
}

impl Drop for BitrasCompositor {
    fn drop(&mut self) {
        // F-158/F-209: if the window that owned the attached WSI surface
        // was dropped and the compositor is torn down before another
        // entry point runs, detach before the backend fields drop so the
        // native surface is never destroyed against a dead window.
        #[cfg(any(feature = "vulkan", feature = "webgpu"))]
        self.release_dead_wsi();
    }
}

impl BitrasCompositor {
    /// F-158/F-209: detach the backend WSI surface when the window
    /// that owned it has been dropped, freeing the single slot for a
    /// live window. Called at the start of every `&mut` entry point
    /// that can touch the attached surface (`configure_surface`,
    /// `present`) so a dead window is never presented into.
    #[cfg(any(feature = "vulkan", feature = "webgpu"))]
    fn release_dead_wsi(&mut self) {
        if self.wsi_owner.as_ref().is_some_and(|owner| !owner.alive()) {
            self.backend.detach_window_surface();
            self.wsi_owner = None;
        }
    }

    /// Stats of the most recent presented frame (`None` before the first
    /// present). F-151 gates read `present_path`/`readback_us` from here.
    /// Record the active layout detection result (name + source,
    /// e.g. `"ara"`/`"detected"`) for screenshot sidecars. Per
    /// compositor (F-215, eval D-05) -- replaces the former
    /// process-global `set_layout_meta` free function.
    pub fn set_layout_meta(&mut self, name: &str, source: &str) {
        self.layout_meta.set(name, source);
    }

    pub fn last_frame_stats(&self) -> Option<&CompositorFrameStats> {
        self.last_stats.as_ref()
    }

    /// F-151/F-158: whether this compositor can present through a GPU
    /// window surface at all (EGL config probe for OpenGL, attached
    /// WSI swapchain for Vulkan). The runtime path can still fall
    /// back per frame; this is the capability check harnesses use to
    /// distinguish "unsupported host" from "bug".
    #[cfg(any(feature = "opengl", feature = "vulkan", feature = "webgpu"))]
    pub fn gpu_present_capable(&self) -> bool {
        // F-158/F-209: if the surface whose window owned the attached
        // WSI surface was dropped, report not-capable -- a `&self`
        // probe cannot detach; the next `&mut` entry point does.
        #[cfg(any(feature = "vulkan", feature = "webgpu"))]
        if self.wsi_owner.as_ref().is_some_and(|owner| !owner.alive()) {
            return false;
        }
        #[cfg(feature = "opengl")]
        if self
            .gl_host
            .as_ref()
            .is_some_and(|host| host.window_present_supported())
        {
            return true;
        }
        self.backend.window_present_capable()
    }

    /// Render the current frame to RGBA with an explicit failure contract.
    ///
    /// This is the same offscreen path as
    /// [`compositor::Renderer::screenshot`], but an unavailable offscreen
    /// backend or a failed readback is a typed error instead of an empty
    /// vector that looks like a valid transparent image. iced's trait
    /// signature stays `Vec<u8>`; the trait implementation delegates here
    /// and logs the error.
    pub fn try_screenshot(
        &mut self,
        renderer: &mut BitrasRenderer,
        viewport: &Viewport,
        background_color: Color,
    ) -> Result<Vec<u8>, ScreenshotError> {
        let physical = viewport.physical_size();
        let w = physical.width.max(1);
        let h = physical.height.max(1);
        let frame_bytes = checked_frame_bytes(w, h).ok_or(ScreenshotError::BackendUnavailable {
            width: w,
            height: h,
        })?;

        // G12: render the shot on a backend-provided offscreen surface so the
        // path stays backend-neutral. Software, Vulkan, WebGPU and (since
        // B-010) OpenGL all provide one; only a context-less host fails.
        // B-010: the OpenGL offscreen backend shares the live EGL context,
        // so make sure it is current on this thread before it builds its
        // FBO/programs (the same re-assert the present path performs).
        #[cfg(feature = "opengl")]
        if let Some(host) = &self.gl_host {
            let _ = host.reassert_current();
        }
        let Some(mut backend) = BackendSurface::new_offscreen(self.backend.as_ref(), w, h) else {
            return Err(ScreenshotError::BackendUnavailable {
                width: w,
                height: h,
            });
        };

        // `present` clears `renderer.scene` after every frame, so the async
        // `window::screenshot` action (iced_winit) arrives with an empty
        // scene and used to capture background-only images. Replay the last
        // presented command stream instead; it already carries the HiDPI
        // scaling and the background fill from the live present.
        let replay_last = renderer.scene.is_empty() && self.last_commands.is_some();
        let commands = if replay_last {
            self.last_commands.as_deref().cloned().unwrap_or_default()
        } else {
            let mut cmds = render_graph::build(&renderer.scene);
            scale_commands(&mut cmds, viewport.scale_factor());
            if background_color.a > 0.0 {
                cmds.insert(
                    0,
                    RenderCommand::fill_rect(
                        Rect::new(0.0, 0.0, w as f32, h as f32),
                        BitrasColor::rgba(
                            background_color.r,
                            background_color.g,
                            background_color.b,
                            background_color.a,
                        ),
                    ),
                );
            }
            cmds
        };

        backend.begin_frame();
        backend.execute(&commands);
        backend.end_frame();

        let mut rgba = vec![0u8; frame_bytes];
        if !backend.copy_framebuffer(&mut rgba) {
            return Err(ScreenshotError::ReadbackFailed {
                width: w,
                height: h,
            });
        }
        Ok(rgba)
    }
}

fn frames_identical(
    prev_size: Option<(u32, u32)>,
    prev_commands: Option<&Vec<RenderCommand>>,
    size: (u32, u32),
    commands: &Vec<RenderCommand>,
) -> bool {
    prev_size == Some(size) && prev_commands.is_some_and(|prev| prev == commands)
}

// Damage tracking lives in `damage.rs` (WP-19 split).
mod backend_select;
mod trait_impl;
#[cfg(feature = "opengl")]
use backend_select::gpu_present_requested;
#[cfg(any(feature = "vulkan", feature = "webgpu"))]
use backend_select::native_window_handles;
#[cfg(feature = "vulkan")]
use backend_select::vk_present_requested;
#[cfg(feature = "webgpu")]
use backend_select::wg_present_requested;
use backend_select::{
    auto_gpu_backend, damage_epoch, prof_all_frames, resize_softbuffer, resolve_auto_backend,
    resolve_backend_request,
};
mod create;
mod damage;
use damage::damage_rects;

// Per-surface damage invalidation is tracked by comparing the
// surface's seen epoch against `DAMAGE_EPOCH` (see `present`).
#[cfg(test)]
mod tests {
    use super::*;

    /// Decision: an explicit unknown backend name in
    /// `BITRAS_BACKEND` fails loudly instead of silently
    /// degrading to software (the `Some(other)` arm in
    /// `create`); auto-selection still never names it.
    #[test]
    fn unknown_explicit_backend_resolves_to_itself_for_rejection() {
        // resolve_backend_request passes unknown names through so
        // the caller can reject them with the name in the message;
        // only auto/empty are normalized away.
        assert_eq!(
            resolve_backend_request(Some("metal")).as_deref(),
            Some("metal")
        );
        assert_eq!(resolve_backend_request(Some("")), None);
        assert_eq!(resolve_backend_request(Some("AUTO")), None);
    }

    #[test]
    fn layout_meta_last_writer_wins() {
        let mut meta = LayoutMeta::default();
        meta.set("ara", "detected");
        meta.set("fr", "override");
        assert_eq!(meta.name, "fr");
        assert_eq!(meta.source, "override");
    }

    /// B-001: explicit selection wins over auto; `auto`/empty/unset fall
    /// through to auto-selection instead of being treated as backend names.
    #[test]
    fn backend_request_normalizes_auto_and_explicit() {
        assert_eq!(
            resolve_backend_request(Some("opengl")).as_deref(),
            Some("opengl")
        );
        assert_eq!(
            resolve_backend_request(Some(" Vulkan ")).as_deref(),
            Some("vulkan")
        );
        assert_eq!(
            resolve_backend_request(Some("software")).as_deref(),
            Some("software")
        );
        assert_eq!(resolve_backend_request(Some("auto")), None);
        assert_eq!(resolve_backend_request(Some("  ")), None);
        assert_eq!(resolve_backend_request(None), None);
        #[cfg(feature = "opengl")]
        assert_eq!(auto_gpu_backend(), Some("opengl"));
        #[cfg(all(not(feature = "opengl"), feature = "vulkan"))]
        assert_eq!(auto_gpu_backend(), Some("vulkan"));
        #[cfg(all(not(feature = "opengl"), not(feature = "vulkan"), feature = "webgpu"))]
        assert_eq!(auto_gpu_backend(), Some("webgpu"));
        #[cfg(not(any(feature = "opengl", feature = "vulkan", feature = "webgpu")))]
        assert_eq!(auto_gpu_backend(), None);
        // Auto policy: GPU wins on a display server; without one (or
        // without any compiled GPU backend) vello-cpu wins over
        // plain software; explicit requests never auto-resolve.
        assert_eq!(
            resolve_auto_backend(true, true, Some("opengl"), true).as_deref(),
            Some("opengl")
        );
        assert_eq!(
            resolve_auto_backend(true, true, None, true).as_deref(),
            Some("vello-cpu")
        );
        assert_eq!(
            resolve_auto_backend(true, false, Some("opengl"), true).as_deref(),
            Some("vello-cpu")
        );
        assert_eq!(
            resolve_auto_backend(true, false, Some("opengl"), false),
            None
        );
        assert_eq!(resolve_auto_backend(true, true, None, false), None);
        assert_eq!(
            resolve_auto_backend(false, true, Some("opengl"), true),
            None
        );
    }

    /// WP-04: every backend clips `DrawSvg` to its destination
    /// rect (root clip), so a changed `DrawSvg` is bounded by
    /// that rect instead of degrading to a full redraw.
    #[test]
    fn damage_svg_change_is_rect_bounded() {
        let doc = |fill: &str| {
            Arc::new(
                bitras_core::svg::SvgDocument::parse(&format!(
                    r#"<svg viewBox="0 0 100 100"><rect x="0" y="0" width="100" height="100" fill="{fill}"/></svg>"#
                ))
                .expect("valid svg"),
            )
        };
        let prev = vec![RenderCommand::DrawSvg {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            document: doc("red"),
            rotation: 0.0,
        }];
        let cur = vec![RenderCommand::DrawSvg {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            document: doc("blue"),
            rotation: 0.0,
        }];
        let rects = damage_rects(&prev, &cur, (200, 200))
            .expect("changed DrawSvg must be rect-bounded after the root clip");
        assert!(
            rects.iter().any(|r| r.x <= 0.0
                && r.y <= 0.0
                && r.x + r.width >= 100.0
                && r.y + r.height >= 100.0),
            "damage must cover the destination rect: {rects:?}"
        );
    }

    /// The black-frame guard stands on these two properties: only a
    /// byte-identical command list at the same size may skip the buffer
    /// present. Anything else must redraw, or a resize could leave the last
    /// good frame behind while the surface already has a new size.
    #[test]
    fn identical_frames_require_same_size_and_same_commands() {
        let cmds = vec![RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            BitrasColor::rgba(0.0, 0.0, 0.0, 1.0),
        )];
        // First frame ever: nothing to compare against, must draw.
        assert!(!frames_identical(None, None, (920, 320), &cmds));
        // Same size, same commands: safe to keep the last presented frame.
        assert!(frames_identical(
            Some((920, 320)),
            Some(&cmds),
            (920, 320),
            &cmds
        ));
        // Size changed (layer configure): must redraw even with same commands.
        assert!(!frames_identical(
            Some((920, 320)),
            Some(&cmds),
            (920, 322),
            &cmds
        ));
        // Commands changed at the same size: must redraw.
        let mut other = cmds.clone();
        other.push(RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 1.0, 1.0),
            BitrasColor::rgba(1.0, 1.0, 1.0, 1.0),
        ));
        assert!(!frames_identical(
            Some((920, 320)),
            Some(&cmds),
            (920, 320),
            &other
        ));
    }

    #[cfg(any(feature = "vulkan", feature = "webgpu"))]
    mod wsi_lifecycle_tests {
        use super::*;
        use bitras_core::backend::RenderBackend;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct RecordingBackend {
            capable: bool,
            detach_calls: Arc<AtomicUsize>,
        }

        impl RenderBackend for RecordingBackend {
            fn begin_frame(&mut self) {}
            fn end_frame(&mut self) {}
            fn execute(&mut self, _commands: &[RenderCommand]) {}
            fn resize(&mut self, _width: u32, _height: u32) {}
            fn surface_size(&self) -> (u32, u32) {
                (1, 1)
            }
            fn pixels(&self) -> (u32, u32, Vec<u8>) {
                (0, 0, Vec::new())
            }
        }

        impl BackendSurface for RecordingBackend {
            fn name(&self) -> &'static str {
                "recording"
            }
            fn load_font_data(&mut self, _data: &[u8]) {}
            fn take_frame_timing(&mut self) -> FrameTiming {
                FrameTiming::default()
            }
            fn copy_framebuffer(&self, _dst: &mut [u8]) -> bool {
                false
            }
            fn detach_window_surface(&mut self) {
                self.capable = false;
                self.detach_calls.fetch_add(1, Ordering::SeqCst);
            }
            fn window_present_capable(&self) -> bool {
                self.capable
            }
            fn encode_frame_png(&self) -> Option<Vec<u8>> {
                None
            }
            fn new_offscreen(&self, _width: u32, _height: u32) -> Option<Box<dyn BackendSurface>> {
                None
            }
        }

        fn recording_compositor(
            capable: bool,
            owner: Option<Arc<SurfaceLiveness>>,
        ) -> (BitrasCompositor, Arc<AtomicUsize>) {
            let detach_calls = Arc::new(AtomicUsize::new(0));
            let compositor = BitrasCompositor {
                context: None,
                frame_count: 0,
                backend: Box::new(RecordingBackend {
                    capable,
                    detach_calls: Arc::clone(&detach_calls),
                }),
                #[cfg(feature = "opengl")]
                gl_host: None,
                pending_screenshot: None,
                pending_exit: None,
                screenshot_written: false,
                layout_meta: LayoutMeta::default(),
                last_commands: None,
                skipped_frames: 0,
                adaptive: AdaptiveFrameStats::new(),
                last_stats: None,
                raw_display: None,
                wsi_owner: owner,
                backend_frame_owner: None,
            };
            (compositor, detach_calls)
        }

        /// F-158/F-209 regression: dropping the surface that owns the
        /// backend WSI slot marks its window dead, the `&self` capability
        /// probe stops reporting WSI, and the next `&mut` entry point
        /// detaches exactly once (freeing the slot for a live window).
        #[test]
        fn dead_owner_surface_detaches_wsi_exactly_once() {
            let owner = Arc::new(SurfaceLiveness::new());
            let (mut compositor, calls) = recording_compositor(true, Some(Arc::clone(&owner)));
            assert!(compositor.gpu_present_capable());
            assert!(owner.alive());

            owner.mark_dead();
            assert!(
                !compositor.gpu_present_capable(),
                "a dropped owner window must not be reported as WSI-capable"
            );
            assert_eq!(
                calls.load(Ordering::SeqCst),
                0,
                "the &self probe cannot detach"
            );

            compositor.release_dead_wsi();
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            assert!(compositor.wsi_owner.is_none());
            assert!(!compositor.gpu_present_capable());

            compositor.release_dead_wsi();
            assert_eq!(
                calls.load(Ordering::SeqCst),
                1,
                "detach must not repeat after the owner is cleared"
            );
        }

        #[test]
        fn compositor_drop_detaches_dead_wsi_owner_only() {
            let owner = Arc::new(SurfaceLiveness::new());
            let (compositor, calls) = recording_compositor(true, Some(Arc::clone(&owner)));
            drop(compositor);
            assert_eq!(
                calls.load(Ordering::SeqCst),
                0,
                "a live owner needs no detach on compositor drop"
            );

            let owner = Arc::new(SurfaceLiveness::new());
            let (compositor, calls) = recording_compositor(true, Some(Arc::clone(&owner)));
            owner.mark_dead();
            drop(compositor);
            assert_eq!(
                calls.load(Ordering::SeqCst),
                1,
                "teardown after the owner window died must detach the WSI slot"
            );
        }

        #[test]
        fn surface_drop_marks_shared_liveness_dead() {
            let owner = Arc::new(SurfaceLiveness::new());
            let clone = Arc::clone(&owner);
            let surface = BitrasSurface {
                window: None,
                #[cfg(feature = "opengl")]
                egl_window: None,
                #[cfg(feature = "vulkan")]
                vk_attached: false,
                #[cfg(feature = "vulkan")]
                vk_handles: None,
                #[cfg(feature = "webgpu")]
                wg_attached: false,
                #[cfg(feature = "webgpu")]
                wg_handles: None,
                liveness: Arc::clone(&owner),
                width: 0,
                height: 0,
                prev_size: None,
                prev_commands: None,
                damage_epoch_seen: 0,
                surface_id: 1,
            };
            assert!(clone.alive());
            drop(surface);
            assert!(!owner.alive());
            assert!(!clone.alive());
        }
    }

    /// A window that was unmapped (X11) comes back with discarded backing
    /// pixels; the very next frame must not be skipped as "identical".
    /// Invalidation is a per-surface epoch comparison, so presenting
    /// one surface does not consume another surface's invalidation.
    #[test]
    fn frame_byte_count_rejects_u32_wraparound() {
        // 65536 * 65536 wraps to 0 in u32; checked usize must reject it.
        assert_eq!(checked_frame_bytes(65_536, 65_536), None);
        assert_eq!(checked_frame_bytes(u32::MAX, u32::MAX), None);
        assert_eq!(checked_frame_bytes(2, 2), Some(16));
        assert_eq!(checked_frame_bytes(800, 600), Some(800 * 600 * 4));
    }

    #[test]
    fn invalidate_damage_bumps_epoch_for_all_surfaces() {
        let before = damage_epoch();
        invalidate_damage();
        assert_eq!(damage_epoch(), before + 1);
        // A surface that last presented at the old epoch sees a
        // mismatch; a surface already at the new epoch does not.
        let stale_seen = before;
        let fresh_seen = damage_epoch();
        assert_ne!(stale_seen, damage_epoch());
        assert_eq!(fresh_seen, damage_epoch());
    }
}
