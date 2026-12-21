//! `VulkanError` definition (split from `lib.rs`, WP-19 pure move).

/// Error type for Vulkan operations.
#[derive(Debug)]
pub enum VulkanError {
    /// Failed to create Vulkan instance.
    InstanceCreationFailed,
    /// No suitable GPU device found.
    NoSuitableDevice,
    /// Failed to create logical device.
    DeviceCreationFailed,
    /// Failed to create swapchain.
    SwapchainCreationFailed,
    /// Other Vulkan error.
    Other(String),
}

impl std::fmt::Display for VulkanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VulkanError::InstanceCreationFailed => write!(f, "failed to create Vulkan instance"),
            VulkanError::NoSuitableDevice => write!(f, "no suitable GPU device found"),
            VulkanError::DeviceCreationFailed => write!(f, "failed to create logical device"),
            VulkanError::SwapchainCreationFailed => write!(f, "failed to create swapchain"),
            VulkanError::Other(msg) => write!(f, "Vulkan error: {}", msg),
        }
    }
}

impl std::error::Error for VulkanError {}
