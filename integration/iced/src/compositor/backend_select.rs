//! Backend selection helpers: damage epoch/profiling env
//! gates, native-window handle capture, softbuffer resize
//! and auto-backend resolution (split from `compositor.rs`,
//! WP-19 pure move).

use super::*;

pub(super) fn damage_epoch() -> u64 {
    DAMAGE_EPOCH.load(Ordering::Acquire)
}

/// `BITRAS_PROF_ALL=1` prints every frame's stats (latency work);
/// default keeps the periodic sampling (1, <=5, every 60th).
pub(super) fn prof_all_frames() -> bool {
    static ALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALL.get_or_init(|| std::env::var_os("BITRAS_PROF_ALL").is_some())
}

/// F-151: `BITRAS_GPU_PRESENT` controls the EGL window-surface present path.
/// It is on by default after the X11, Weston, Sway, GNOME, and KDE gates
/// passed. D-8: enable explicitly with `1`/`true`/`on`/`yes`; anything else
/// (including `0`/`false`/`off`/`no` and unrecognised values) keeps the
/// softbuffer copy path -- fail closed instead of enabling on a typo.
/// Hosts without a usable EGL window surface already fall back to copy
/// automatically.
#[cfg(feature = "opengl")]
pub(super) fn gpu_present_requested() -> bool {
    static REQUESTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *REQUESTED.get_or_init(|| match std::env::var("BITRAS_GPU_PRESENT") {
        Ok(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        ),
        Err(_) => true,
    })
}

/// F-158/F-159: `BITRAS_VULKAN_PRESENT` controls the Vulkan WSI
/// present path (offscreen->swapchain copy + `queue_present`, no
/// readback). On by default after the X11, Weston, Sway, GNOME, and
/// KDE live gates passed. D-8: enable explicitly with
/// `1`/`true`/`on`/`yes`; anything else keeps the proven softbuffer
/// copy path. Hosts without a usable WSI surface fall back to copy
/// automatically in the same frame.
/// `BITRAS_GPU_PRESENT=0` does not affect it -- the two GPU paths
/// belong to different backends.
#[cfg(feature = "vulkan")]
pub(super) fn vk_present_requested() -> bool {
    static REQUESTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *REQUESTED.get_or_init(|| match std::env::var("BITRAS_VULKAN_PRESENT") {
        Ok(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        ),
        Err(_) => true,
    })
}

/// F-209: `BITRAS_WEBGPU_PRESENT` controls the WebGPU window-surface
/// present path (offscreen target blit + `queue.present`, no
/// synchronous readback) -- the WebGPU twin of F-158. On by default,
/// mirroring the Vulkan path; explicit `1`/`true`/`on`/`yes` enables,
/// anything else keeps the proven softbuffer copy path (fail closed
/// on typos, D-8). Hosts without a usable window surface fall back
/// to copy automatically in the same frame. `BITRAS_GPU_PRESENT=0`
/// and `BITRAS_VULKAN_PRESENT=0` do not affect it -- the paths belong
/// to different backends. Proven end-to-end by
/// `examples/webgpu_present_x11`.
#[cfg(feature = "webgpu")]
pub(super) fn wg_present_requested() -> bool {
    static REQUESTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *REQUESTED.get_or_init(|| match std::env::var("BITRAS_WEBGPU_PRESENT") {
        Ok(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        ),
        Err(_) => true,
    })
}

/// F-158/F-209: extract platform window handles for the Vulkan WSI
/// and WebGPU window-surface attaches. The display connection is
/// captured once from the `compositor::Display` (iced 0.15 keeps
/// `HasDisplayHandle` off the window); only the window handle is
/// read per surface.
#[cfg(any(feature = "vulkan", feature = "webgpu"))]
pub(super) fn native_window_handles(
    display: Option<&crate::raw_handles::RawDisplayHandles>,
    window: &dyn compositor::Window,
) -> Option<bitras_core::backend::NativeWindowHandles> {
    use crate::raw_handles::RawPlatform;
    use bitras_core::backend::{NativeWindowHandles, NativeWindowPlatform};
    use raw_window_handle::RawWindowHandle;
    use std::ffi::c_void;

    let mut platform: Option<NativeWindowPlatform> = None;
    let mut display_ptr: *mut c_void = std::ptr::null_mut();
    let mut window_id: u64 = 0;
    let mut wl_surface: *mut c_void = std::ptr::null_mut();

    if let Some(d) = display {
        match d.platform {
            RawPlatform::X11 => {
                platform = Some(NativeWindowPlatform::Xlib);
                display_ptr = d.display;
            }
            RawPlatform::Xcb => {
                platform = Some(NativeWindowPlatform::Xcb);
                display_ptr = d.display;
            }
            RawPlatform::Wayland => {
                platform = Some(NativeWindowPlatform::Wayland);
                display_ptr = d.display;
            }
        }
    }
    if let Ok(handle) = window.window_handle() {
        match handle.as_raw() {
            RawWindowHandle::Xlib(h) => {
                if platform.is_none() {
                    platform = Some(NativeWindowPlatform::Xlib);
                }
                window_id = h.window;
            }
            RawWindowHandle::Xcb(h) => {
                if platform.is_none() {
                    platform = Some(NativeWindowPlatform::Xcb);
                }
                window_id = h.window.get() as u64;
            }
            RawWindowHandle::Wayland(h) => {
                if platform.is_none() {
                    platform = Some(NativeWindowPlatform::Wayland);
                }
                wl_surface = h.surface.as_ptr();
            }
            _ => {}
        }
    }

    match platform {
        Some(NativeWindowPlatform::Wayland) => {
            // SAFETY: `display_ptr`/`wl_surface` are read from the live
            // raw handles of the compositor display and the `window`
            // argument; iced keeps that window alive while the surface
            // holding these handles exists, and `configure_surface`
            // attaches before any present.
            unsafe { NativeWindowHandles::wayland(display_ptr, wl_surface) }
        }
        // SAFETY: as above; `new` rejects null display, zero window and
        // ids that would truncate to the platform type.
        Some(p) => unsafe { NativeWindowHandles::new(p, display_ptr, window_id) },
        None => None,
    }
}

/// Resize the softbuffer backing if one exists (D-03: a failed
/// resize must not panic -- presenting then reports `Lost`, and the
/// EGL present path is unaffected either way).
pub(super) fn resize_softbuffer(window: &mut Option<SoftbufferSurface>, width: u32, height: u32) {
    use std::num::NonZeroU32;
    if let (Some(w), Some(surface)) = (NonZeroU32::new(width), window.as_mut()) {
        if let Some(h) = NonZeroU32::new(height) {
            if surface.resize(w, h).is_err() {
                bitras_core::bitras_warn!("[bitras] softbuffer resize {width}x{height} failed");
            }
        }
    }
}

/// B-001: normalize a backend request. `None`/empty/`auto` mean auto-select;
/// anything else is an explicit backend name.
pub(super) fn resolve_backend_request(request: Option<&str>) -> Option<String> {
    request
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "auto")
}

/// B-001: the compiled GPU backend preferred during auto-selection.
pub(super) fn auto_gpu_backend() -> Option<&'static str> {
    if cfg!(feature = "opengl") {
        Some("opengl")
    } else if cfg!(feature = "vulkan") {
        Some("vulkan")
    } else if cfg!(feature = "webgpu") {
        Some("webgpu")
    } else {
        None
    }
}

/// Pure auto-selection policy (no environment reads, unit-testable):
/// with a display server, a compiled GPU backend wins; otherwise the
/// performance CPU backend (`vello-cpu`) wins over plain software
/// whenever it is compiled in. Headless runs never auto-pick a GPU
/// backend (no display to present to).
pub(super) fn resolve_auto_backend(
    auto: bool,
    display_present: bool,
    gpu: Option<&'static str>,
    has_vello_cpu: bool,
) -> Option<String> {
    if !auto {
        return None;
    }
    if display_present {
        if let Some(gpu) = gpu {
            return Some(gpu.to_string());
        }
    }
    if has_vello_cpu {
        Some("vello-cpu".to_string())
    } else {
        None
    }
}
