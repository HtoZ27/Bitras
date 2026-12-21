//! WSI swapchain ownership and present synchronization
//! (split from `frame.rs`, WP-19 pure move).

use super::*;

/// The surface handle itself is owned by the backend (it must survive
/// frame rebuilds on resize); this struct owns the swapchain, its
/// images' layout tracking, and the present synchronization
/// (two `image_available` semaphores alternating per frame -- the
/// frames-in-flight slots -- plus one `render_finished` per image,
/// because a present semaphore may only be re-signaled once its
/// image is re-acquired).
pub(crate) struct Swapchain {
    /// Borrowed surface (owned/destroyed by the backend).
    pub(super) surface: vk::SurfaceKHR,
    pub(super) swapchain: vk::SwapchainKHR,
    pub(super) images: Vec<vk::Image>,
    pub(super) format: vk::Format,
    pub(super) extent: vk::Extent2D,
    /// Per-image tracked layout (UNDEFINED until first present).
    pub(super) layouts: Vec<vk::ImageLayout>,
    pub(super) render_finished: Vec<vk::Semaphore>,
    pub(super) image_available: [vk::Semaphore; 2],
    pub(super) loader: ash::khr::swapchain::Device,
    /// Set when acquire/present reported suboptimal/out-of-date:
    /// recreate before the next present.
    pub(super) needs_recreate: bool,
}

impl Swapchain {
    /// Destroy swapchain + semaphores. Caller ensures the device is
    /// idle with respect to presents (attach/detach/recreate paths
    /// wait first).
    pub(super) fn destroy(mut self, device: &ash::Device) {
        // SAFETY: caller waited for device idle; all handles are ours.
        unsafe {
            for s in self.render_finished.drain(..) {
                device.destroy_semaphore(s, None);
            }
            for s in self.image_available {
                device.destroy_semaphore(s, None);
            }
            self.loader.destroy_swapchain(self.swapchain, None);
        }
    }
}
