//! WebGPU backend provider for the `webgpu` feature (N5).
//!
//! Mirrors [`crate::vulkan_context`]: creates a self-contained
//! [`WebGpuBackend`] whose device init is blocked on once at creation. The
//! backend renders into its own framebuffer, so presentation still goes
//! through the existing softbuffer path via
//! [`BackendSurface::copy_framebuffer`].

#![cfg(feature = "webgpu")]

use bitras_core::backend::BackendSurface;
use bitras_webgpu::WebGpuBackend;

/// Create a self-contained WebGPU backend wrapped as the compositor's
/// `BackendSurface`. Returns an error string if no WebGPU adapter/device
/// exists (the async `init` is blocked on exactly once, never per frame).
pub fn create_webgpu_backend(width: u32, height: u32) -> Result<Box<dyn BackendSurface>, String> {
    let mut backend = WebGpuBackend::new(width, height);
    pollster::block_on(backend.init()).map_err(|e| e.to_string())?;
    Ok(Box::new(backend))
}
