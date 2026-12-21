//! Vulkan backend provider for the `vulkan` feature (V1).
//!
//! Creates a [`VulkanBackend`] (own instance/device/pipe -- no external host
//! required, unlike OpenGL's EGL pbuffer context). The backend renders into its
//! own framebuffer, so presentation still goes through the existing softbuffer
//! path via [`BackendSurface::copy_framebuffer`]; there is nothing for the
//! compositor to keep alive besides the boxed backend itself.

#![cfg(feature = "vulkan")]

use bitras_core::backend::BackendSurface;
use bitras_vulkan::VulkanBackend;

/// Create a self-contained Vulkan backend wrapped as the compositor's
/// `BackendSurface`. Returns an error string if no Vulkan loader/GPU exists.
pub fn create_vulkan_backend(width: u32, height: u32) -> Result<Box<dyn BackendSurface>, String> {
    let mut backend = VulkanBackend::new(width, height);
    backend.init().map_err(|e| e.to_string())?;
    Ok(Box::new(backend))
}
