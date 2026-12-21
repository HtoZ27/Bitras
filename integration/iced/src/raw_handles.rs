//! Raw display-connection capture for the GPU present paths.
//!
//! iced 0.15 keeps `HasDisplayHandle` on the compositor's `Display`
//! (the window no longer exposes it), so the EGL and Vulkan WSI paths
//! capture the display connection once, when the compositor is created,
//! and pair it with each window's raw handle when a surface is created.

use iced_graphics::compositor;
use raw_window_handle::RawDisplayHandle;
use std::ffi::c_void;

/// Display connection platform + raw pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawPlatform {
    X11,
    Xcb,
    Wayland,
}

/// Raw display connection captured from the `Display` handed to the
/// compositor constructor. `Copy` so per-window code can pass it around
/// cheaply; raw pointers are not owned and stay borrowed from the live
/// display connection.
#[derive(Clone, Copy, Debug)]
pub struct RawDisplayHandles {
    pub platform: RawPlatform,
    pub display: *mut c_void,
}

/// Capture the raw display connection from the `Display` passed to the
/// compositor. Returns `None` on platforms we don't drive (or when the
/// handle is unavailable); callers then fall back to the copy present
/// path rather than failing window creation.
pub(crate) fn capture_display(display: &dyn compositor::Display) -> Option<RawDisplayHandles> {
    match display.display_handle().ok()?.as_raw() {
        RawDisplayHandle::Xlib(h) => Some(RawDisplayHandles {
            platform: RawPlatform::X11,
            display: h
                .display
                .map(|d| d.as_ptr())
                .unwrap_or(std::ptr::null_mut()),
        }),
        RawDisplayHandle::Xcb(h) => Some(RawDisplayHandles {
            platform: RawPlatform::Xcb,
            display: h
                .connection
                .map(|c| c.as_ptr())
                .unwrap_or(std::ptr::null_mut()),
        }),
        RawDisplayHandle::Wayland(h) => Some(RawDisplayHandles {
            platform: RawPlatform::Wayland,
            display: h.display.as_ptr(),
        }),
        _ => None,
    }
}
