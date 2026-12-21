//! `WebGpuError` definition (split from `lib.rs`, WP-19 pure move).

/// Error type for WebGPU operations.
#[derive(Debug)]
pub enum WebGpuError {
    /// No suitable GPU adapter found.
    NoAdapter,
    /// Failed to create device.
    DeviceCreationFailed,
    /// Surface configuration error.
    SurfaceConfigFailed,
    /// Other WebGPU error.
    Other(String),
}

impl std::fmt::Display for WebGpuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WebGpuError::NoAdapter => write!(f, "no suitable GPU adapter found"),
            WebGpuError::DeviceCreationFailed => write!(f, "failed to create WebGPU device"),
            WebGpuError::SurfaceConfigFailed => write!(f, "failed to configure surface"),
            WebGpuError::Other(msg) => write!(f, "WebGPU error: {}", msg),
        }
    }
}

impl std::error::Error for WebGpuError {}
