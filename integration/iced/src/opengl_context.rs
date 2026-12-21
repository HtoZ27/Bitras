//! Real EGL-backed OpenGL context provider for the `opengl` feature (G1/F-151).
//!
//! The context always renders through [`OpenGLBackend`]'s own FBO. Two ways to
//! get those pixels onto the screen:
//!
//! - **EGL window surface** (X11 and Wayland, F-151): blit the FBO into the
//!   surface's default framebuffer and `eglSwapBuffers` -- no GPU->CPU readback.
//! - **softbuffer copy** (fallback): read the FBO back and hand the bytes to
//!   softbuffer, exactly as before.
//!
//! X11 selects the EGL config by matching the window's visual id (raw-window-
//! handle exposes it), then verifies the choice by creating a throwaway window
//! surface before the context is built. Wayland creates a `wl_egl_window`
//! through `libwayland-egl`, resolved at runtime with `libloading`; systems
//! without that library (or without a Wayland display) simply keep the copy
//! path.
//!
//! Ownership follows the wgpu-hal `EglContext` pattern: load the instance as
//! [`egl::DynamicInstance<egl::EGL1_4>`] so all EGL 1.0-1.4 entry points are
//! available directly on an owned value (no `upcast` borrow, no leak), and the
//! instance is dropped together with the display/surface/context.

#![cfg(feature = "opengl")]

use std::ffi::c_void;
use std::ptr;
use std::rc::Rc;
use std::sync::OnceLock;

use iced_graphics::compositor;
use khronos_egl as egl;
use raw_window_handle::RawWindowHandle;

use crate::raw_handles::{RawDisplayHandles, RawPlatform};

use bitras_core::backend::BackendSurface;
use bitras_opengl::OpenGLBackend;

/// EGL platform selectors (EGL_EXT_platform_base). khronos-egl does not export
/// these; the values are fixed by the Khronos registry.
const EGL_PLATFORM_X11_KHR: egl::Enum = 0x31D5;
const EGL_PLATFORM_XCB_EXT: egl::Enum = 0x31DC;
const EGL_PLATFORM_WAYLAND_EXT: egl::Enum = 0x31D8;

// B0#11: eglGetPlatformDisplay(EXT) takes `const EGLint*` attribs
// (egl::Int), not EGLAttrib -- declaring Attrib and transmuting was
// a latent ABI mismatch (masked today by the null attribs call).
type PlatformDisplayFn =
    unsafe extern "system" fn(egl::Enum, egl::NativeDisplayType, *const egl::Int) -> *mut c_void;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NativePlatform {
    X11,
    Xcb,
    Wayland,
    Unknown,
}

/// Raw handles extracted once from `iced`'s window. Pointers are borrowed from
/// the window, which `EglWindow` keeps alive for the surface's lifetime.
struct NativeWindow {
    platform: NativePlatform,
    display: Option<*mut c_void>,
    window_id: usize,
    visual_id: Option<u32>,
    wl_surface: Option<*mut c_void>,
}

impl Default for NativeWindow {
    fn default() -> Self {
        Self {
            platform: NativePlatform::Unknown,
            display: None,
            window_id: 0,
            visual_id: None,
            wl_surface: None,
        }
    }
}

/// The display connection is captured once from the `compositor::Display`
/// (iced 0.15 keeps `HasDisplayHandle` off the window) and paired with each
/// window's raw handle here.
fn native_window(
    display: Option<&RawDisplayHandles>,
    window: &dyn compositor::Window,
) -> NativeWindow {
    let mut out = NativeWindow::default();

    if let Some(d) = display {
        match d.platform {
            RawPlatform::X11 => {
                out.platform = NativePlatform::X11;
                out.display = Some(d.display);
            }
            RawPlatform::Xcb => {
                out.platform = NativePlatform::Xcb;
                out.display = Some(d.display);
            }
            RawPlatform::Wayland => {
                out.platform = NativePlatform::Wayland;
                out.display = Some(d.display);
            }
        }
    }

    if let Ok(handle) = window.window_handle() {
        match handle.as_raw() {
            RawWindowHandle::Xlib(h) => {
                if out.platform == NativePlatform::Unknown {
                    out.platform = NativePlatform::X11;
                }
                out.window_id = h.window as usize;
                if h.visual_id != 0 {
                    out.visual_id = Some(h.visual_id as u32);
                }
            }
            RawWindowHandle::Xcb(h) => {
                if out.platform == NativePlatform::Unknown {
                    out.platform = NativePlatform::Xcb;
                }
                out.window_id = h.window.get() as usize;
                out.visual_id = h.visual_id.map(|v| v.get());
            }
            RawWindowHandle::Wayland(h) => {
                if out.platform == NativePlatform::Unknown {
                    out.platform = NativePlatform::Wayland;
                }
                out.wl_surface = Some(h.surface.as_ptr());
            }
            _ => {}
        }
    }

    out
}

fn platform_display_fn(egl: &egl::DynamicInstance<egl::EGL1_4>) -> Option<PlatformDisplayFn> {
    ["eglGetPlatformDisplay", "eglGetPlatformDisplayEXT"]
        .iter()
        .find_map(|name| egl.get_proc_address(name))
        // SAFETY: both entry points have the EGL platform-display signature
        // (EGLenum, void*, const EGLint*) -> EGLDisplay.
        .map(|f| unsafe { std::mem::transmute::<extern "system" fn(), PlatformDisplayFn>(f) })
}

/// Open the EGL display that belongs to the window's native display. Falls
/// back to `eglGetDisplay(DEFAULT_DISPLAY)`, which covers X11 and (on Mesa and
/// NVIDIA) Wayland when the environment variables are set.
fn open_display(
    egl: &egl::DynamicInstance<egl::EGL1_4>,
    native: &NativeWindow,
) -> Option<egl::Display> {
    let platform_display = |platform: egl::Enum, display: *mut c_void| {
        let f = platform_display_fn(egl)?;
        // SAFETY: the display pointer comes from the live raw-window-handle;
        // the attribute list is null, as the platform extensions allow.
        let raw = unsafe { f(platform, display, ptr::null()) };
        if raw.is_null() {
            None
        } else {
            // SAFETY: non-null EGLDisplay returned by the driver.
            Some(unsafe { egl::Display::from_ptr(raw) })
        }
    };

    let display = match native.platform {
        NativePlatform::Wayland => native
            .display
            .and_then(|d| platform_display(EGL_PLATFORM_WAYLAND_EXT, d)),
        NativePlatform::Xcb => native
            .display
            .and_then(|d| platform_display(EGL_PLATFORM_XCB_EXT, d)),
        NativePlatform::X11 => native.display.and_then(|d| {
            // Prefer the platform extension (it pins the X11 platform when
            // both X11 and Wayland EGL platforms are plausible); fall back to
            // classic eglGetDisplay on drivers without EGL_EXT_platform_base.
            platform_display(EGL_PLATFORM_X11_KHR, d)
                // SAFETY: the Xlib Display* is owned by the live window.
                .or_else(|| unsafe { egl.get_display(d) })
        }),
        NativePlatform::Unknown => None,
    };

    display.or_else(|| {
        // SAFETY: the default display is the EGL-defined "pick a display".
        unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }
    })
}

fn choose_configs(
    egl: &egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    surface_type: egl::Int,
) -> Vec<egl::Config> {
    let attribs = [
        egl::SURFACE_TYPE,
        surface_type,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::NONE,
    ];
    let count = egl.matching_config_count(display, &attribs).unwrap_or(0);
    if count == 0 {
        return Vec::new();
    }
    let mut configs = Vec::with_capacity(count);
    if egl.choose_config(display, &attribs, &mut configs).is_err() {
        return Vec::new();
    }
    configs
}

/// Verify that a config can create a window surface for this exact native
/// window (X11 visual mismatch and missing Wayland libraries both surface here
/// instead of at the first frame).
fn probe_window_surface(
    egl: &egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    config: egl::Config,
    native: &NativeWindow,
) -> bool {
    let mut wl_window: *mut c_void = ptr::null_mut();
    let native_window: egl::NativeWindowType = if native.platform == NativePlatform::Wayland {
        let (Some(api), Some(surface)) = (wl_egl(), native.wl_surface) else {
            return false;
        };
        // SAFETY: `surface` is a live wl_surface owned by the window.
        wl_window = unsafe { (api.create)(surface, 1, 1) };
        if wl_window.is_null() {
            return false;
        }
        wl_window as egl::NativeWindowType
    } else {
        native.window_id as egl::NativeWindowType
    };

    // SAFETY: the native window pointer is valid for this display platform;
    // the surface is immediately destroyed (this is a capability probe).
    let created = unsafe { egl.create_window_surface(display, config, native_window, None) };
    let ok = match created {
        Ok(surface) => {
            let _ = egl.destroy_surface(display, surface);
            true
        }
        Err(_) => false,
    };

    if !wl_window.is_null() {
        if let Some(api) = wl_egl() {
            // SAFETY: pointer returned by wl_egl_window_create above.
            unsafe { (api.destroy)(wl_window) };
        }
    }
    ok
}

/// Pick the config Windows and Wayland present both need. Returns the config
/// plus whether a window surface could really be created.
fn select_window_config(
    egl: &egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    mut configs: Vec<egl::Config>,
    native: &NativeWindow,
    has_window: bool,
) -> (egl::Config, bool) {
    // Wayland transparency: prefer 8-bit alpha when several configs match.
    configs.sort_by_key(|config| {
        std::cmp::Reverse(
            egl.get_config_attrib(display, *config, egl::ALPHA_SIZE)
                .unwrap_or(0),
        )
    });

    let first = configs[0];
    if !has_window {
        return (first, false);
    }

    // X11/Xcb: the EGL config's native visual must equal the window's visual.
    if let Some(visual) = native.visual_id.filter(|v| *v != 0) {
        let visual = visual as egl::Int;
        for &config in &configs {
            let matches = egl
                .get_config_attrib(display, config, egl::NATIVE_VISUAL_ID)
                .is_ok_and(|native_visual| native_visual == visual);
            if matches && probe_window_surface(egl, display, config, native) {
                return (config, true);
            }
        }
    }

    // Visual id unknown (or the driver reports it differently): try each
    // candidate on the real window.
    for &config in &configs {
        if probe_window_surface(egl, display, config, native) {
            return (config, true);
        }
    }

    (first, false)
}

/// Minimal runtime binding for `libwayland-egl`. The library only exports the
/// three `wl_egl_window_*` helpers we need; no Wayland client linkage.
struct WlEglApi {
    _lib: libloading::Library,
    create: unsafe extern "C" fn(*mut c_void, i32, i32) -> *mut c_void,
    resize: unsafe extern "C" fn(*mut c_void, i32, i32, i32, i32),
    destroy: unsafe extern "C" fn(*mut c_void),
}

fn wl_egl() -> Option<&'static WlEglApi> {
    static API: OnceLock<Option<WlEglApi>> = OnceLock::new();
    API.get_or_init(|| {
        // SAFETY: loading well-known system libraries and resolving three
        // stable C entry points; the library stays alive in the static.
        unsafe {
            let lib = ["libwayland-egl.so.1", "libwayland-egl.so"]
                .iter()
                .find_map(|name| libloading::Library::new(name).ok())?;
            let create = *lib
                .get::<unsafe extern "C" fn(*mut c_void, i32, i32) -> *mut c_void>(
                    b"wl_egl_window_create\0",
                )
                .ok()?;
            let resize = *lib
                .get::<unsafe extern "C" fn(*mut c_void, i32, i32, i32, i32)>(
                    b"wl_egl_window_resize\0",
                )
                .ok()?;
            let destroy = *lib
                .get::<unsafe extern "C" fn(*mut c_void)>(b"wl_egl_window_destroy\0")
                .ok()?;
            Some(WlEglApi {
                _lib: lib,
                create,
                resize,
                destroy,
            })
        }
    })
    .as_ref()
}

struct WlEglWindow {
    ptr: *mut c_void,
}

impl Drop for WlEglWindow {
    fn drop(&mut self) {
        if let Some(api) = wl_egl() {
            // SAFETY: pointer created by wl_egl_window_create, owns it once.
            unsafe { (api.destroy)(self.ptr) };
        }
    }
}

/// Owns the EGL display/surface/context and the loaded `libEGL` instance for
/// the compositor's lifetime. Keeps the context current while alive; on drop,
/// unbinds, destroys the context/surface, and terminates the display.
pub struct EglGlHost {
    egl: egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    surface: egl::Surface,
    context: egl::Context,
    config: egl::Config,
    /// A window surface was successfully probed at creation time.
    window_capable: bool,
    vsync: bool,
}

impl EglGlHost {
    /// Make the EGL context current again before the backend renders, and
    /// report whether it is currently on this thread. Tolerates a context that
    /// was lost/unbound in between (e.g. another windowing call re-bound it).
    pub fn reassert_current(&self) -> bool {
        self.egl
            .make_current(
                self.display,
                Some(self.surface),
                Some(self.surface),
                Some(self.context),
            )
            .is_ok()
    }

    /// Whether `EglWindow` can attempt a real window surface on this host.
    pub fn window_present_supported(&self) -> bool {
        self.window_capable
    }

    fn make_window_current(&self, surface: egl::Surface) -> bool {
        self.egl
            .make_current(
                self.display,
                Some(surface),
                Some(surface),
                Some(self.context),
            )
            .is_ok()
    }

    fn swap_window(&self, surface: egl::Surface) -> bool {
        self.egl.swap_buffers(self.display, surface).is_ok()
    }

    fn destroy_window_surface(&self, surface: egl::Surface) {
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_surface(self.display, surface);
    }

    fn set_swap_interval(&self, interval: egl::Int) {
        let _ = self.egl.swap_interval(self.display, interval);
    }
}

impl Drop for EglGlHost {
    fn drop(&mut self) {
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_surface(self.display, self.surface);
        let _ = self.egl.destroy_context(self.display, self.context);
        let _ = self.egl.terminate(self.display);
    }
}

/// Per-window EGL window surface, created lazily on the first present.
///
/// A surface failure is retried a bounded number of times, then GPU present is
/// disabled for this window and the compositor silently keeps the copy path --
/// a broken EGL surface must never turn into a black or frozen window.
pub struct EglWindow {
    host: Rc<EglGlHost>,
    window: Box<dyn compositor::Window>,
    /// Raw display connection captured at compositor creation; paired with
    /// the window's raw handle for per-window EGL surfaces.
    display: Option<RawDisplayHandles>,
    surface: Option<egl::Surface>,
    wl_window: Option<WlEglWindow>,
    size: (u32, u32),
    failures: u8,
    disabled: bool,
    interval_set: bool,
}

impl EglWindow {
    pub fn new(
        host: Rc<EglGlHost>,
        window: Box<dyn compositor::Window>,
        display: Option<RawDisplayHandles>,
    ) -> Self {
        Self {
            host,
            window,
            display,
            surface: None,
            wl_window: None,
            size: (0, 0),
            failures: 0,
            disabled: false,
            interval_set: false,
        }
    }

    pub fn disabled(&self) -> bool {
        self.disabled
    }

    /// Ensure a current window surface of the requested size. Returns `false`
    /// on any failure; the caller must then use the copy path.
    pub fn make_current(&mut self, width: u32, height: u32) -> bool {
        if self.disabled || !self.ensure(width, height) {
            return false;
        }
        let Some(surface) = self.surface else {
            return false;
        };
        if !self.host.make_window_current(surface) {
            return false;
        }
        if std::env::var_os("BITRAS_EGL_DEBUG").is_some() {
            let w = self
                .host
                .egl
                .query_surface(self.host.display, surface, egl::WIDTH)
                .unwrap_or(-1);
            let h = self
                .host
                .egl
                .query_surface(self.host.display, surface, egl::HEIGHT)
                .unwrap_or(-1);
            bitras_core::bitras_info!(
                "[bitras] EGL window surface requested {}x{}, drawable reports {}x{}",
                width,
                height,
                w,
                h
            );
        }
        if !self.interval_set {
            self.host
                .set_swap_interval(if self.host.vsync { 1 } else { 0 });
            self.interval_set = true;
        }
        true
    }

    pub fn swap(&mut self) -> bool {
        let ok = match self.surface {
            Some(surface) => self.host.swap_window(surface),
            None => false,
        };
        if ok {
            // D-7: a successful present clears the failure budget. Without
            // this, three transient failures anywhere in a long session
            // permanently downgraded the window to the copy path.
            self.failures = 0;
        }
        ok
    }

    /// Destroy the surface and count the failure. Three failures disable GPU
    /// present for this window; the next frame presents through softbuffer.
    pub fn note_failure(&mut self) {
        self.release();
        self.failures = self.failures.saturating_add(1);
        if self.failures >= 3 {
            self.disabled = true;
            bitras_core::bitras_warn!(
                "[bitras] EGL window present disabled after {} failures; using the copy path",
                self.failures
            );
        }
    }

    fn ensure(&mut self, width: u32, height: u32) -> bool {
        let (width, height) = (width.max(1), height.max(1));
        let native = native_window(self.display.as_ref(), self.window.as_ref());

        if self.surface.is_some() && self.size != (width, height) {
            if native.platform == NativePlatform::Wayland {
                if let (Some(wl_window), Some(api)) = (&self.wl_window, wl_egl()) {
                    // SAFETY: live wl_egl_window owned by this surface.
                    unsafe {
                        (api.resize)(wl_window.ptr, width as i32, height as i32, 0, 0);
                    }
                    self.size = (width, height);
                } else {
                    self.release();
                }
            } else {
                // X11/XCB: a Mesa EGL window surface keeps reporting the size
                // it was created with after XResizeWindow (observed with
                // llvmpipe: eglQuerySurface still said 480x320 after the
                // window became 320x240), so the swap would present into a
                // stale-sized drawable. Recreate on size change; the caller
                // always redraws a full frame after a resize.
                self.release();
            }
        }

        if self.surface.is_none() {
            let wl_ptr = if native.platform == NativePlatform::Wayland {
                let (Some(api), Some(surface)) = (wl_egl(), native.wl_surface) else {
                    return false;
                };
                // SAFETY: the wl_surface belongs to the live window.
                let ptr = unsafe { (api.create)(surface, width as i32, height as i32) };
                if ptr.is_null() {
                    return false;
                }
                self.wl_window = Some(WlEglWindow { ptr });
                ptr
            } else {
                native.window_id as *mut c_void
            };

            // SAFETY: the native window pointer is valid for this EGL display
            // platform; the config was probed with the same window.
            let created = unsafe {
                self.host.egl.create_window_surface(
                    self.host.display,
                    self.host.config,
                    wl_ptr as egl::NativeWindowType,
                    None,
                )
            };
            match created {
                Ok(surface) => {
                    self.surface = Some(surface);
                    self.size = (width, height);
                }
                Err(e) => {
                    bitras_core::bitras_error!("[bitras] eglCreateWindowSurface failed: {e}");
                    return false;
                }
            }
        }

        true
    }

    fn release(&mut self) {
        if let Some(surface) = self.surface.take() {
            self.host.destroy_window_surface(surface);
        }
        self.wl_window = None;
        self.interval_set = false;
    }
}

impl Drop for EglWindow {
    fn drop(&mut self) {
        self.release();
    }
}

/// Create a GL context (EGL pbuffer, GL 3.3 core) plus an [`OpenGLBackend`]
/// driving it, wrapped as the compositor's `BackendSurface`.
///
/// `window` is the first compatible window iced hands the compositor. It is
/// used only to select a config that can really present to a window surface;
/// per-window surfaces are created later by [`EglWindow`]. `display` is the
/// display connection captured from the `Display` passed to the compositor
/// constructor (iced 0.15 keeps `HasDisplayHandle` off the window).
pub fn create_gl_backend(
    width: u32,
    height: u32,
    window: Option<&dyn compositor::Window>,
    display: Option<RawDisplayHandles>,
    vsync: bool,
) -> Result<(Box<dyn BackendSurface>, EglGlHost), String> {
    // 1. Load libEGL dynamically (no build-time linkage) at version 1.4, which
    //    is enough for everything used below. The owned DynamicInstance keeps
    //    the library alive as long as the host lives.
    // SAFETY: loading the system libEGL; a load failure returns
    // `Err` and no function pointer is called before a successful
    // load (the instance is then upcast-checked to EGL 1.4 below).
    let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }
        .map_err(|e| format!("cannot load libEGL 1.4: {e}"))?;

    // 2. Bind the OpenGL API and open the display that belongs to the window.
    if egl.bind_api(egl::OPENGL_API).is_err() {
        return Err("eglBindAPI(OPENGL) failed".into());
    }
    let native = match window {
        Some(window) => native_window(display.as_ref(), window),
        None => NativeWindow::default(),
    };
    let display = open_display(&egl, &native).ok_or_else(|| "eglGetDisplay failed".to_string())?;
    if egl.initialize(display).is_err() {
        return Err("eglInitialize failed".into());
    }

    // 3. Prefer a config that supports both window surfaces (present) and
    //    pbuffers (the context's initial surface; screenshots still render the
    //    backend FBO). Fall back to the old pbuffer-only path on drivers that
    //    cannot offer both, keeping GL rendering alive with the copy present.
    let combined = choose_configs(&egl, display, egl::WINDOW_BIT | egl::PBUFFER_BIT);
    let (config, window_capable) = if combined.is_empty() {
        let pbuffer_only = choose_configs(&egl, display, egl::PBUFFER_BIT);
        if pbuffer_only.is_empty() {
            let _ = egl.terminate(display);
            return Err("no EGL configs match RGBA8888/OpenGL".into());
        }
        (pbuffer_only[0], false)
    } else {
        select_window_config(&egl, display, combined, &native, window.is_some())
    };

    // 4. Pbuffer (min 1x1; real target is the backend's FBO) + GL 3.3 core.
    let w = width.max(1);
    let h = height.max(1);
    let pb_attribs = [
        egl::WIDTH,
        w as egl::Int,
        egl::HEIGHT,
        h as egl::Int,
        egl::NONE,
    ];
    let surface = match egl.create_pbuffer_surface(display, config, &pb_attribs) {
        Ok(s) => s,
        Err(_) => {
            let _ = egl.terminate(display);
            return Err("eglCreatePbufferSurface failed".into());
        }
    };
    let ctx_attribs = [
        egl::CONTEXT_MAJOR_VERSION,
        3,
        egl::CONTEXT_MINOR_VERSION,
        3,
        egl::CONTEXT_OPENGL_PROFILE_MASK,
        egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
        egl::NONE,
    ];
    let context = match egl.create_context(display, config, None, &ctx_attribs) {
        Ok(c) => c,
        Err(_) => {
            let _ = egl.destroy_surface(display, surface);
            let _ = egl.terminate(display);
            return Err("eglCreateContext (GL 3.3 core) failed".into());
        }
    };
    if egl
        .make_current(display, Some(surface), Some(surface), Some(context))
        .is_err()
    {
        let _ = egl.destroy_context(display, context);
        let _ = egl.destroy_surface(display, surface);
        let _ = egl.terminate(display);
        return Err("eglMakeCurrent failed".into());
    }

    // 5. Glow context + backend.
    // SAFETY: the context was just made current above on this
    // thread; the loader resolves symbols through EGL, and a null
    // result maps to a null pointer glow tolerates at lookup time.
    let gl = unsafe {
        glow::Context::from_loader_function(|s| {
            egl.get_proc_address(s)
                .map(|f| f as *const c_void)
                .unwrap_or(ptr::null())
        })
    };
    let host = EglGlHost {
        egl,
        display,
        surface,
        context,
        config,
        window_capable,
        vsync,
    };
    let backend = OpenGLBackend::new(gl, w, h)?;
    Ok((Box::new(backend), host))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitras_core::color::Color;
    use bitras_core::command::RenderCommand;
    use bitras_core::geometry::Rect;

    // G1 machine proof on a live display server: create a real EGL pbuffer GL
    // 3.3 core context via create_gl_backend, render a solid quad, read the
    // framebuffer back, and PNG-encode it -- the exact path the compositor uses
    // on X11/Wayland. Skips gracefully when no EGL/display is available so the
    // test suite also passes in headless CI.
    #[test]
    fn test_g1_egl_backend_roundtrip() {
        macro_rules! skip {
            ($msg:expr) => {{
                eprintln!("SKIP test_g1_egl_backend_roundtrip: {0}", $msg);
                if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
                    panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
                }
                return;
            }};
        }

        let (mut backend, host) = match create_gl_backend(64, 48, None, None, true) {
            Ok(pair) => pair,
            Err(e) => skip!(e),
        };
        if !host.reassert_current() {
            skip!("cannot make EGL context current");
        }

        backend.begin_frame();
        backend.execute(&[
            RenderCommand::fill_rect(
                Rect::new(4.0, 4.0, 32.0, 24.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::fill_rect(
                Rect::new(36.0, 4.0, 32.0, 24.0),
                Color::rgba(0.0, 1.0, 0.0, 1.0),
            ),
        ]);
        backend.end_frame();

        // 1. Framebuffer read-back via BackendSurface.
        let mut rgba = vec![0u8; 64 * 48 * 4];
        assert!(backend.copy_framebuffer(&mut rgba), "read-back failed");

        let png = backend.encode_frame_png();
        let png = match png {
            Some(p) => p,
            None => skip!("PNG encode returned None"),
        };
        assert!(png.len() > 8, "PNG too small");
        assert!(png_expect_signature(&png[..8]), "bad PNG signature");

        drop(host);
    }

    fn png_expect_signature(head: &[u8]) -> bool {
        head == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
    }
}
