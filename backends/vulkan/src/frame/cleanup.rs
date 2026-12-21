//! Fallible-build cleanup: as each GPU object is created during a
//! multi-step build, a destruction closure is queued here. If a later
//! step fails and the guard is dropped, the closures run in LIFO order
//! (reverse creation); on success the builder calls [`Cleanup::disarm`]
//! and the returned owner takes over teardown.

use ash::vk;

type CleanupTask<'a> = Box<dyn FnOnce(&ash::Device) + 'a>;

pub(crate) struct Cleanup<'a> {
    device: &'a ash::Device,
    tasks: Vec<CleanupTask<'a>>,
}

impl<'a> Cleanup<'a> {
    pub(crate) fn new(device: &'a ash::Device) -> Self {
        Self {
            device,
            tasks: Vec::new(),
        }
    }

    /// Queue `f` to run if the build does not complete.
    pub(crate) fn defer(&mut self, f: impl FnOnce(&ash::Device) + 'a) {
        self.tasks.push(Box::new(f));
    }

    /// Queue `destroy_buffer` + `free_memory` for a buffer allocation.
    /// Object destroyed before its memory is freed (freeing bound
    /// memory first is a validation error, matching every Drop path).
    pub(crate) fn defer_buffer(&mut self, buf: vk::Buffer, mem: vk::DeviceMemory) {
        self.defer(move |d| unsafe {
            // SAFETY: buffer/memory were created on `d` and are owned here.
            d.destroy_buffer(buf, None);
            d.free_memory(mem, None);
        });
    }

    /// Queue `destroy_image` + `free_memory` for an image allocation.
    pub(crate) fn defer_image(&mut self, img: vk::Image, mem: vk::DeviceMemory) {
        self.defer(move |d| unsafe {
            // SAFETY: image/memory were created on `d` and are owned here.
            d.destroy_image(img, None);
            d.free_memory(mem, None);
        });
    }

    /// Build completed: the returned owner now destroys these objects.
    pub(crate) fn disarm(mut self) {
        self.tasks.clear();
    }
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        let d = self.device;
        while let Some(task) = self.tasks.pop() {
            task(d);
        }
    }
}
