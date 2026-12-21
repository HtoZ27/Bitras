//! Shared headless-EGL test harness for `bitras-opengl` (G-004).
//!
//! Included via `#[path]` by the unit-test module (`src/tests.rs`) and by
//! the integration-test binaries (`tests/atomic_g1.rs`,
//! `tests/bench_sw_vs_gl.rs`) so every OpenGL test process uses one EGL
//! lifecycle instead of several slightly different copies:
//!
//! * **One lock per process.** EGL's default display, `eglBindAPI` and the
//!   current context are process-global (or thread-bound) state. Every EGL
//!   call for a test -- display lookup, pbuffer/context creation, drawing,
//!   teardown -- runs under `EGL_TEST_STATE`'s mutex, so parallel `#[test]`
//!   threads cannot race or invalidate each other's contexts.
//! * **Display initialized once, never terminated.** The process-default
//!   display is initialized on first successful use and kept alive for the
//!   lifetime of the test binary. `eglTerminate` invalidates every context
//!   made current on the display, and repeated terminate/re-init cycles
//!   under Xvfb/Mesa occasionally fail (`eglInitialize failed`). Teardown
//!   destroys only the per-test context and pbuffer surface.
//! * **No cached failures.** A failed initialization leaves the cache
//!   empty so the next test retries from scratch. A transient failure (for
//!   example an X server still starting) skips one test loudly instead of
//!   poisoning every later test in the process.
//! * **No `unsafe impl Send/Sync`.** The cached `EGLDisplay` handle is kept
//!   as a `usize` address and reconstructed only while the mutex is held and
//!   the `DynamicInstance` owning libEGL is alive.
//!
//! Skipping is loud and strict-mode aware: without
//! `BITRAS_STRICT_GPU_TESTS` a missing EGL/GPU prints `SKIP <what>: <reason>`
//! and returns `false`; with the variable set it panics so CI cannot
//! silently skip GPU coverage.

use std::sync::{Mutex, MutexGuard};

use khronos_egl as egl;

struct CachedDisplay {
    /// Keeps libEGL loaded for as long as `display_addr` is cached.
    lib: egl::DynamicInstance<egl::EGL1_0>,
    /// `EGLDisplay` stored as a raw address so `CachedDisplay` is `Send`
    /// without an `unsafe impl`; only read under the `EGL_TEST_STATE` guard.
    display_addr: usize,
}

/// Serializes every EGL call and owns the cached display. The guard is held
/// for the whole test callback in `with_headless_gl`.
static EGL_TEST_STATE: Mutex<Option<CachedDisplay>> = Mutex::new(None);

fn state_guard() -> MutexGuard<'static, Option<CachedDisplay>> {
    EGL_TEST_STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Store the result of `init` in `slot` only on success. A failed
/// initialization leaves `slot` empty so the next caller retries instead of
/// permanently caching the failure; a successful value is kept.
pub(crate) fn cache_on_success<T, E>(
    slot: &mut Option<T>,
    init: impl FnOnce() -> Result<T, E>,
) -> Result<(), E> {
    if slot.is_none() {
        *slot = Some(init()?);
    }
    Ok(())
}

/// Return the cached process-default display, initializing it on first use.
/// Errors are not cached: `state` is only written after `eglInitialize`
/// succeeds, so a transient failure can be retried by the next test.
fn ensure_display(state: &mut Option<CachedDisplay>) -> Result<egl::Display, &'static str> {
    cache_on_success(state, || {
        // SAFETY: khronos-egl dynamic loading dlopens libEGL.so.1; a load
        // failure returns Err and no function pointer is used.
        let lib = unsafe { egl::DynamicInstance::load() }.map_err(|_| "cannot load libEGL.so.1")?;
        let Some(egl) = lib.upcast::<egl::EGL1_4>() else {
            return Err("EGL 1.4 unavailable");
        };
        // SAFETY: DEFAULT_DISPLAY is an opaque native-display token;
        // eglGetDisplay dereferences no Rust pointer.
        let display =
            unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }.ok_or("eglGetDisplay failed")?;
        egl.initialize(display)
            .map_err(|_| "eglInitialize failed")?;
        Ok(CachedDisplay {
            lib,
            display_addr: display.as_ptr() as usize,
        })
    })?;
    let cached = state.as_ref().expect("display was just cached");
    // SAFETY: `display_addr` was produced by `eglGetDisplay` for the
    // libEGL instance kept alive in `CachedDisplay::lib`; the caller holds
    // the `EGL_TEST_STATE` guard for the entire use.
    Ok(unsafe { egl::Display::from_ptr(cached.display_addr as *mut std::ffi::c_void) })
}

/// Run `f` against a backend built on a fresh headless OpenGL 3.3 core
/// context (EGL pbuffer). Returns `true` when the test body ran and `false`
/// when it skipped because EGL is unavailable (strict mode panics instead).
///
/// `build` receives the loaded glow context plus the requested dimensions
/// and returns the backend; the backend is dropped inside this function
/// before the EGL context/surface is destroyed (TS-1: deleting GL objects
/// after EGL teardown is UB) and while the context is still current.
pub fn with_headless_gl<B>(
    w: u32,
    h: u32,
    what: &str,
    build: impl FnOnce(glow::Context, u32, u32) -> B,
    f: impl FnOnce(&mut B),
) -> bool {
    let mut state = state_guard();

    macro_rules! skip {
        ($msg:expr) => {{
            eprintln!("SKIP {what}: {0}", $msg);
            if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
                panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
            }
            return false;
        }};
    }

    let display = match ensure_display(&mut state) {
        Ok(display) => display,
        Err(msg) => skip!(msg),
    };

    // `eglBindAPI` selects the rendering API for the calling thread; bind it
    // on every call even though the display itself is cached.
    let Some(egl) = state
        .as_ref()
        .and_then(|cached| cached.lib.upcast::<egl::EGL1_4>())
    else {
        skip!("EGL 1.4 unavailable");
    };
    if egl.bind_api(egl::OPENGL_API).is_err() {
        skip!("eglBindAPI(OPENGL) failed");
    }

    let cfg_attribs = [
        egl::SURFACE_TYPE,
        egl::PBUFFER_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::ALPHA_SIZE,
        8,
        egl::NONE,
    ];
    let count = egl
        .matching_config_count(display, &cfg_attribs)
        .unwrap_or(0);
    if count == 0 {
        skip!("no EGL configs match RGBA8888/pbuffer/OpenGL");
    }
    let mut configs = Vec::with_capacity(count);
    if egl
        .choose_config(display, &cfg_attribs, &mut configs)
        .is_err()
        || configs.is_empty()
    {
        skip!("eglChooseConfig failed");
    }
    let config = configs[0];

    let pb_attribs = [
        egl::WIDTH,
        w as egl::Int,
        egl::HEIGHT,
        h as egl::Int,
        egl::NONE,
    ];
    let Ok(surface) = egl.create_pbuffer_surface(display, config, &pb_attribs) else {
        skip!("eglCreatePbufferSurface failed");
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
    let Ok(ctx) = egl.create_context(display, config, None, &ctx_attribs) else {
        let _ = egl.destroy_surface(display, surface);
        skip!("eglCreateContext (GL 3.3 core) failed");
    };
    if egl
        .make_current(display, Some(surface), Some(surface), Some(ctx))
        .is_err()
    {
        let _ = egl.destroy_context(display, ctx);
        let _ = egl.destroy_surface(display, surface);
        skip!("eglMakeCurrent failed");
    }

    // SAFETY: symbols resolve via eglGetProcAddress on the context made
    // current above; glow tolerates null pointers for missing entry points.
    let gl = unsafe {
        glow::Context::from_loader_function(|s| {
            egl.get_proc_address(s)
                .map(|f| f as *const std::ffi::c_void)
                .unwrap_or(std::ptr::null())
        })
    };
    {
        // TS-1: drop the backend while the context is still current
        // (its Drop deletes GL objects; after EGL teardown that is UB).
        let mut backend = build(gl, w, h);
        f(&mut backend);
    }

    let _ = egl.make_current(display, None, None, None);
    let _ = egl.destroy_context(display, ctx);
    let _ = egl.destroy_surface(display, surface);
    true
}
