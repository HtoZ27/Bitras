use crate::command::RenderCommand;
use crate::geometry::Rect;

/// Per-frame timing breakdown collected by a backend. Lives in core so a
/// [`BackendSurface`] can hand compositors the same statistical summary
/// regardless of which backend is behind the trait object.
///
/// # Field contract (0.3.x)
///
/// The shared counters have one meaning across backends; fields whose
/// measurement is backend-specific or kept as a compatibility alias state
/// that explicitly and read `0` where the backend does not populate them.
/// Adding to or splitting this type would change a public contract, so the
/// 0.3.x line keeps these fields; splitting backend-only diagnostics out is
/// tracked for the next breaking release (0.4).
#[derive(Default, Clone, Debug)]
pub struct FrameTiming {
    /// Microseconds spent filling rectangles.
    pub rect_us: u64,
    /// Microseconds spent stroking borders.
    pub border_us: u64,
    /// Microseconds spent shaping text.
    pub text_shape_us: u64,
    /// Microseconds spent rasterizing glyphs with Swash.
    pub swash_us: u64,
    /// Microseconds spent blitting glyphs.
    pub blit_us: u64,
    /// Number of glyphs rendered in the frame.
    pub glyph_count: usize,
    /// Number of Swash rasterization calls.
    pub swash_calls: usize,
    /// Number of unique glyph cache keys created.
    pub unique_cache_keys: usize,
    /// Number of clip path operations.
    pub clip_commands: usize,
    /// Glyph cache hits.
    pub cache_hits: u64,
    /// Glyph cache misses.
    pub cache_misses: u64,
    /// L1 shape cache hits.
    pub l1_hits: u64,
    /// L1 shape cache misses.
    pub l1_misses: u64,
    /// D11: shaped text-run cache hits.
    pub layout_cache_hits: u64,
    /// D11: shaped text-run cache misses (a full re-shape).
    pub layout_cache_misses: u64,
    /// Glyph cache entries at end of frame.
    pub glyph_cache_entries: usize,
    /// Accounted L2 glyph-cache bytes at end of frame (G9 budget monitoring).
    pub glyph_cache_bytes: u64,
    /// Shape cache entries at end of frame.
    pub shape_cache_entries: usize,
    /// Accounted shape-cache bytes at end of frame (R1 budget monitoring).
    pub shape_cache_bytes: u64,
    /// DrawImage commands skipped (unknown handle / undecodable pixmap).
    pub dropped_images: u64,
    /// Text glyphs skipped (shaping produced no image). Mirrors the
    /// glyph-absence subset of `cache_misses` as a dedicated drop signal.
    pub glyph_misses: u64,
    /// Microseconds spent building the command batch (compositor-owned
    /// in iced; backends leave 0). Perf-plan phase 0 (F-145).
    pub build_us: u64,
    /// Microseconds spent in text layout (offsets/ink measurement).
    pub layout_us: u64,
    /// Microseconds in `present()` only (compositor-owned).
    pub present_us: u64,
    /// WP-22: microseconds spent copying the framebuffer out (readback).
    pub readback_us: u64,
    /// WP-22: microseconds in the GPU frame-assembly pre-scan
    /// (sizing/rewrite) of the last Vulkan frame -- a sub-phase of
    /// `gpu_record_us`. Backend-specific: non-Vulkan backends leave 0.
    pub gpu_assemble_us: u64,
    /// WP-22: microseconds spent recording + submitting the frame
    /// on GPU backends (command recording, uploads, submit and
    /// fence wait as measured around the frame record call).
    /// CPU raster backends leave this 0 (their phases above cover
    /// the work).
    pub gpu_record_us: u64,
    /// Text shaping (`set_text`/`shape_until_scroll`) invocations.
    pub shape_calls: u64,
    /// Layout-cache hits (shaping avoided) as reported by backends
    /// that populate the compatibility aliases below (software, OpenGL);
    /// Vulkan/WebGPU report them in `layout_cache_hits` instead.
    pub shape_hits: u64,
    /// Layout computations (hits + misses) where the backend populates
    /// the compatibility counters; otherwise 0 (see `layout_cache_hits` /
    /// `layout_cache_misses` for the portable per-backend counters).
    pub layout_calls: u64,
    /// Compatibility alias of `shape_hits` populated by software/OpenGL;
    /// other backends leave 0.
    pub layout_hits: u64,
    /// Glyph rasterization calls (software and OpenGL mirror
    /// `swash_calls`; other backends leave 0).
    pub raster_calls: u64,
    /// Glyph blit operations.
    pub blit_calls: u64,
    /// Glyphs dropped because the GL atlas stayed full (must be 0);
    /// measured by OpenGL, other backends leave 0.
    pub atlas_drops: u64,
    /// Cache entries evicted by budgeted LRU policies this frame.
    pub cache_evictions: u64,
    /// Texture uploads (GL image/glyph atlas uploads).
    pub texture_uploads: u64,
    /// Bytes uploaded by those textures.
    pub upload_bytes: u64,
    /// Image decode time aggregated this frame (microseconds).
    pub decode_us: u64,
    /// Image registrations (new store entries) this frame.
    pub registrations: u64,
    /// Image store LRU evictions this frame.
    pub store_evictions: u64,
}

/// Trait abstracting a rasterization backend.
///
/// Implementors process [`RenderCommand`]s and produce pixel output.
pub trait RenderBackend {
    /// Start a new frame (clears timing accumulators).
    fn begin_frame(&mut self);
    /// Start a frame whose entire surface will be covered by an opaque draw,
    /// so the backend may skip clearing the framebuffer. Defaults to a normal
    /// `begin_frame` (safe for every backend).
    fn begin_frame_opaque(&mut self) {
        self.begin_frame();
    }
    /// Finish the current frame (presents the pixmap).
    fn end_frame(&mut self);
    /// Execute a batch of render commands.
    fn execute(&mut self, commands: &[RenderCommand]);
    /// Resize the backing surface.
    fn resize(&mut self, width: u32, height: u32);
    /// Return the current surface dimensions `(width, height)`.
    fn surface_size(&self) -> (u32, u32);
    /// Read back the rendered pixels as RGBA8 `(width, height, pixels)`.
    ///
    /// The returned pixel buffer has `width * height * 4` bytes in RGBA order.
    /// Backends that do not support readback may return a zero-filled buffer.
    fn pixels(&self) -> (u32, u32, Vec<u8>);
}

/// F-158: native window handles for [`BackendSurface::attach_window_surface`].
///
/// Platform-neutral raw pointers extracted from a windowing handle
/// (e.g. `raw-window-handle` via iced). Which fields are meaningful
/// depends on `platform`:
///
/// - `Xlib`: `display` = `Display*`, `window` = X11 Window id.
/// - `Xcb`: `display` = `xcb_connection_t*`, `window` = xcb window id.
/// - `Wayland`: `display` = `wl_display*`, `wl_surface` = `wl_surface*`.
///
/// The pointers are borrowed from the caller's window and must stay
/// alive while the attached surface is in use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NativeWindowPlatform {
    Xlib,
    Xcb,
    Wayland,
}

/// See [`NativeWindowHandles`].
///
/// Fields are private so safe code cannot fabricate a handle set with a
/// null connection, a zero window id, or an id that would truncate in the
/// platform ABI; use [`NativeWindowHandles::new`] /
/// [`NativeWindowHandles::wayland`] (both `unsafe`, because pointer
/// validity is the caller's contract).
#[derive(Clone, Copy)]
pub struct NativeWindowHandles {
    platform: NativeWindowPlatform,
    display: *mut std::ffi::c_void,
    window: u64,
    wl_surface: *mut std::ffi::c_void,
}

impl NativeWindowHandles {
    /// X11/XCB-style handles (display connection + native window id).
    ///
    /// Rejects `platform == Wayland` (use [`Self::wayland`]), a null
    /// `display`, a zero `window`, and a `window` id that does not fit
    /// the platform's native type (`u32` for Xcb, `c_ulong` for Xlib).
    ///
    /// # Safety
    /// `display` must point to a live Xlib `Display` / xcb connection
    /// and `window` must be a live window on it. Both must stay valid
    /// for as long as any surface attached from these handles exists.
    pub unsafe fn new(
        platform: NativeWindowPlatform,
        display: *mut std::ffi::c_void,
        window: u64,
    ) -> Option<Self> {
        if display.is_null() || window == 0 {
            return None;
        }
        let fits = match platform {
            NativeWindowPlatform::Xlib => u128::from(window) <= u128::from(std::ffi::c_ulong::MAX),
            NativeWindowPlatform::Xcb => window <= u32::MAX as u64,
            // The Wayland pair carries a `wl_surface`, not a window id;
            // `new` cannot build a valid Wayland handle set.
            NativeWindowPlatform::Wayland => return None,
        };
        if !fits {
            return None;
        }
        Some(Self {
            platform,
            display,
            window,
            wl_surface: std::ptr::null_mut(),
        })
    }

    /// Wayland handles (`wl_display` + `wl_surface`).
    ///
    /// Rejects null pointers: both objects are required for a surface.
    ///
    /// # Safety
    /// `display` and `wl_surface` must point to live Wayland objects
    /// and stay valid for as long as any surface attached from these
    /// handles exists.
    pub unsafe fn wayland(
        display: *mut std::ffi::c_void,
        wl_surface: *mut std::ffi::c_void,
    ) -> Option<Self> {
        if display.is_null() || wl_surface.is_null() {
            return None;
        }
        Some(Self {
            platform: NativeWindowPlatform::Wayland,
            display,
            window: 0,
            wl_surface,
        })
    }

    /// Platform tag these handles were built for.
    pub fn platform(&self) -> NativeWindowPlatform {
        self.platform
    }

    /// Native display connection (`Display*` / `xcb_connection_t*` /
    /// `wl_display*`, per [`Self::platform`]).
    pub fn display(&self) -> *mut std::ffi::c_void {
        self.display
    }

    /// Native window id (Xlib/Xcb only; `0` for Wayland).
    pub fn window(&self) -> u64 {
        self.window
    }

    /// `wl_surface*` (Wayland only; null for Xlib/Xcb).
    pub fn wl_surface(&self) -> *mut std::ffi::c_void {
        self.wl_surface
    }

    /// Defensive re-validation of the handle invariants before FFI.
    ///
    /// Handles built through the constructors always pass; backends call
    /// this anyway so a `Copy` handle smuggled through `mem::transmute`
    /// (or a future field regression) fails closed instead of reaching
    /// Vulkan/wgpu with null or truncated values.
    pub fn validate(&self) -> bool {
        match self.platform {
            NativeWindowPlatform::Xlib => {
                !self.display.is_null()
                    && self.window != 0
                    && u128::from(self.window) <= u128::from(std::ffi::c_ulong::MAX)
            }
            NativeWindowPlatform::Xcb => {
                !self.display.is_null() && self.window != 0 && self.window <= u32::MAX as u64
            }
            NativeWindowPlatform::Wayland => !self.display.is_null() && !self.wl_surface.is_null(),
        }
    }
}

/// Surface-facing contract a compositor needs from a render backend (G12).
///
/// This sits *above* [`RenderBackend`]: a framebuffer plus the present-facing
/// support (font registration, frame timing, framebuffer read-back for window
/// blits) that a windowing compositor relies on. The iced compositor holds a
/// `Box<dyn BackendSurface>` instead of a concrete backend, so an OpenGL (or
/// WebGPU/Vulkan, given a context provider) backend can be swapped in without
/// touching presentation code.
pub trait BackendSurface: RenderBackend {
    /// Human-readable adapter name (shown in `iced`'s graphics information).
    fn name(&self) -> &'static str;

    /// Load font bytes (TTF/OTF) into the backend's shaping/atlas machinery.
    fn load_font_data(&mut self, data: &[u8]);

    /// Take the per-frame timing breakdown, resetting accumulators.
    fn take_frame_timing(&mut self) -> FrameTiming;

    /// Copy the current framebuffer RGBA8 (premultiplied) into `dst`.
    ///
    /// `dst` must be exactly `width * height * 4` bytes. Returns `false` on a
    /// size mismatch so the compositor can degrade rather than panic.
    fn copy_framebuffer(&self, dst: &mut [u8]) -> bool;

    /// Copy the framebuffer into `dst` as premultiplied **BGRA8** (the byte
    /// order softbuffer/X11 expects), fusing the R<->B swap into the copy.
    /// The default implementation falls back to `copy_framebuffer` plus an
    /// in-place swap; backends should override it to avoid the second pass.
    fn copy_framebuffer_bgra(&self, dst: &mut [u8]) -> bool {
        if !self.copy_framebuffer(dst) {
            return false;
        }
        for px in dst.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        true
    }

    /// Begin a frame that repaints only `damage` (device-pixel rects) over
    /// the preserved previous framebuffer (F-028/F-031, partial damage
    /// #56). Returns `true` when the backend honors partial repaint
    /// (skips the clear and clips/scissors rasterization to the damage
    /// region); the default begins a normal full frame and returns
    /// `false`. All four backends honor it as of F-031.
    fn begin_frame_damage(&mut self, _damage: &[Rect]) -> bool {
        self.begin_frame();
        false
    }

    /// Like [`Self::begin_frame_damage`], but informs the backend
    /// whether the frame background is translucent (alpha < 1).
    /// Backends that preserve the previous framebuffer must clear
    /// the damage regions to transparent in that case: translucent
    /// content composites SourceOver over whatever is present, so
    /// stale pixels would double-blend (iced vello_cpu parity).
    /// With an opaque background the backdrop fill covers the
    /// damage, so preserving pixels is correct and cheaper.
    /// The default delegates to `begin_frame_damage`.
    fn begin_frame_damage_with_background(
        &mut self,
        damage: &[Rect],
        background_translucent: bool,
    ) -> bool {
        let _ = background_translucent;
        self.begin_frame_damage(damage)
    }

    /// Copy one device-pixel region of the framebuffer as BGRA8 into the
    /// full-surface `dst` (row stride = `surface_w * 4`). The default
    /// copies the whole frame (correct for any rect); backends that honor
    /// partial damage override it to read back only the region.
    fn copy_framebuffer_bgra_region(
        &self,
        dst: &mut [u8],
        _surface_w: u32,
        _surface_h: u32,
        _rect: Rect,
    ) -> bool {
        self.copy_framebuffer_bgra(dst)
    }

    /// Present the current frame into the default framebuffer of the
    /// platform's GPU context (OpenGL: the current EGL window surface).
    ///
    /// The compositor uses this to skip the GPU->CPU readback when an EGL
    /// window surface is available. Backends without a window surface, or
    /// without GL, keep the default `false` and present through
    /// [`Self::copy_framebuffer_bgra`] + softbuffer. Returning `false` is
    /// always safe: the caller falls back to the copy path for that frame.
    fn blit_to_default_framebuffer(&self, _width: u32, _height: u32) -> bool {
        false
    }

    /// F-158: attach a native window surface for direct GPU present
    /// (Vulkan WSI). `handles` are borrowed from the caller's live
    /// window (raw-window-handle semantics): the backend must only
    /// use them while that window exists, and attaching again
    /// replaces the previous surface. The default `false` keeps the
    /// softbuffer copy path for backends without WSI.
    ///
    /// # Safety
    /// `handles` must come from a window that is alive now and stays
    /// alive (and unmodified) until the attached surface is detached
    /// or the backend is dropped. The caller keeps that window owned
    /// for the surface's lifetime; passing handles to a window that
    /// dies first would leave the backend presenting into freed
    /// native objects.
    unsafe fn attach_window_surface(&mut self, _handles: &NativeWindowHandles) -> bool {
        false
    }

    /// F-158: detach the window surface previously attached with
    /// [`Self::attach_window_surface`], destroying its swapchain and
    /// native surface and returning to the copy present path.
    ///
    /// Idempotent; safe to call when nothing is attached. After this
    /// call [`Self::window_present_capable`] is `false` until a new
    /// attach succeeds. Backends without WSI keep the default no-op.
    fn detach_window_surface(&mut self) {}

    /// F-158: whether a native window surface is attached and the
    /// present path is currently usable (capability probe; per-frame
    /// failures can still fall back to copy).
    fn window_present_capable(&self) -> bool {
        false
    }

    /// F-158: present the most recently rendered frame directly to
    /// the attached native window (Vulkan: offscreen->swapchain copy +
    /// `queue_present`, chained behind the render submission on the
    /// same queue). Returns `false` -- always safe -- when no surface
    /// is attached or the present failed; the caller then falls back
    /// to the copy path for this frame. Unlike
    /// [`Self::blit_to_default_framebuffer`] this drives the whole
    /// present (acquire/copy/present for WSI), so it takes `&mut`.
    fn present_to_window(&mut self, _width: u32, _height: u32) -> bool {
        false
    }

    /// Encode the current frame as a PNG (screenshot paths). Backends without
    /// PNG encoding return `None`.
    fn encode_frame_png(&self) -> Option<Vec<u8>>;

    /// Build an offscreen surface at the given size (screenshot render path).
    fn new_offscreen(&self, width: u32, height: u32) -> Option<Box<dyn BackendSurface>>;
}

#[cfg(test)]
mod native_window_tests {
    use super::NativeWindowHandles;
    use super::NativeWindowPlatform;
    use std::ffi::c_void;
    use std::ptr;

    /// Stack storage standing in for a live native object (never
    /// dereferenced as one: only its non-null address is carried).
    fn anchor() -> (*mut u8, *mut c_void) {
        let mut storage = Box::new(0u8);
        let ptr = &mut *storage as *mut u8;
        (Box::leak(storage), ptr as *mut c_void)
    }

    #[test]
    fn new_rejects_null_zero_and_out_of_range() {
        let (keep, obj) = anchor();
        // SAFETY: `obj` is a live non-null pointer for the test's scope;
        // the rejected calls never store it.
        unsafe {
            assert!(
                NativeWindowHandles::new(NativeWindowPlatform::Xlib, ptr::null_mut(), 1).is_none()
            );
            assert!(
                NativeWindowHandles::new(NativeWindowPlatform::Xcb, ptr::null_mut(), 1).is_none()
            );
            assert!(NativeWindowHandles::new(NativeWindowPlatform::Xlib, obj, 0).is_none());
            assert!(NativeWindowHandles::new(NativeWindowPlatform::Xcb, obj, 0).is_none());
            assert!(
                NativeWindowHandles::new(NativeWindowPlatform::Xcb, obj, u32::MAX as u64 + 1)
                    .is_none(),
                "Xcb window ids are u32; higher values would truncate in FFI"
            );
            assert!(
                NativeWindowHandles::new(NativeWindowPlatform::Wayland, obj, 1).is_none(),
                "Wayland handles need a wl_surface and must use `wayland`"
            );
        }
        drop(unsafe { Box::from_raw(keep) });
    }

    #[test]
    fn constructors_accept_valid_handles_and_expose_read_only_accessors() {
        let (keep, obj) = anchor();
        // SAFETY: `obj` is a live non-null pointer; the handle is never
        // passed to FFI, only inspected.
        let handles = unsafe {
            NativeWindowHandles::new(NativeWindowPlatform::Xcb, obj, 42).expect("valid xcb handles")
        };
        assert_eq!(handles.platform(), NativeWindowPlatform::Xcb);
        assert_eq!(handles.display(), obj);
        assert_eq!(handles.window(), 42);
        assert!(handles.wl_surface().is_null());
        assert!(handles.validate());

        // SAFETY: `obj` is a live non-null pointer; the handle is never
        // passed to FFI, only inspected.
        let wl = unsafe { NativeWindowHandles::wayland(obj, obj).expect("valid wayland handles") };
        assert_eq!(wl.platform(), NativeWindowPlatform::Wayland);
        assert_eq!(wl.display(), obj);
        assert_eq!(wl.window(), 0);
        assert_eq!(wl.wl_surface(), obj);
        assert!(wl.validate());
        drop(unsafe { Box::from_raw(keep) });
    }

    #[test]
    fn wayland_and_xlib_boundaries() {
        let (keep, obj) = anchor();
        // SAFETY: `obj` stays live for the scope; no FFI is performed.
        unsafe {
            assert!(NativeWindowHandles::wayland(ptr::null_mut(), obj).is_none());
            assert!(NativeWindowHandles::wayland(obj, ptr::null_mut()).is_none());

            let max_xcb = NativeWindowHandles::new(NativeWindowPlatform::Xcb, obj, u32::MAX as u64)
                .expect("u32::MAX fits xcb");
            assert_eq!(max_xcb.window(), u32::MAX as u64);
            assert!(max_xcb.validate());

            let xlib64 = NativeWindowHandles::new(NativeWindowPlatform::Xlib, obj, u64::MAX)
                .expect("u64 window fits c_ulong on 64-bit hosts");
            assert_eq!(xlib64.window(), u64::MAX);
            assert!(xlib64.validate());
        }
        drop(unsafe { Box::from_raw(keep) });
    }
}
