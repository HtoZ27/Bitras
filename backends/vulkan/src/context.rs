//! Vulkan instance/device context: loader, physical-device pick, memory helpers.
//!
//! Owns the [`ash::Entry`], [`ash::Instance`] and [`ash::Device`] (destroyed
//! in reverse order by [`Drop`]) plus small allocation helpers shared by the
//! frame resources.
//!
//! F-158 (WSI): the instance enables `VK_KHR_surface` plus whichever
//! platform surface extensions the loader actually reports (Xlib /
//! Wayland / XCB), and the device enables `VK_KHR_swapchain` when the
//! picked physical device supports it. Everything stays optional: a
//! host without WSI simply keeps the offscreen + readback path.

use ash::vk;

use super::VulkanError;

/// Picked physical device: handle + a graphics-capable queue family.
struct Pick {
    pdev: vk::PhysicalDevice,
    qfi: u32,
    api_version: u32,
    /// `VK_KHR_swapchain` is offered by this device (WSI present).
    swapchain_supported: bool,
}

/// Instance + device + helpers. Field order matters: `device` drops before
/// `instance`, `entry` last.
pub(crate) struct VkContext {
    /// Loader handle: must outlive `instance` (drops last).
    ///
    /// Teardown note (F-158, X11 gate): the NVIDIA ICD registers an
    /// X extension close proc (`Display->ext_procs`) inside its own
    /// library and unloads itself at `vkDestroyInstance`. An Xlib
    /// embedder that then calls `XCloseDisplay` jumps into unmapped
    /// memory -- a driver-side teardown hazard outside this crate's
    /// control (winit/x11rb embedders never call `XCloseDisplay`).
    #[allow(dead_code)]
    entry: ash::Entry,
    instance: ash::Instance,
    mem_props: vk::PhysicalDeviceMemoryProperties,
    min_ubo_align: u32,
    /// `VkPhysicalDeviceLimits::maxImageDimension2D`; target allocations
    /// larger than this are rejected before reaching the driver.
    max_image_dim: u32,
    /// `maxDynamicUniformBufferRange`: dynamic uniform offsets plus
    /// their range must stay within this (blit slot growth guard).
    pub(crate) max_dynamic_ubo_range: u32,
    api_version: u32,
    qfi: u32,
    queue: vk::Queue,
    device: ash::Device,
    /// Shared pipeline cache (audit: every pipeline used to be
    /// created with `PipelineCache::null()`, recompiling shaders
    /// driver-side on each backend/frame rebuild).
    pipeline_cache: vk::PipelineCache,
    /// Retained for surface-capability / presentation-support queries
    /// at swapchain attach time (F-158).
    pdev: vk::PhysicalDevice,
    /// WSI extension gates (enabled only when the loader/device
    /// reported them; see module docs).
    surface_ext: bool,
    xlib_ext: bool,
    wayland_ext: bool,
    xcb_ext: bool,
    swapchain_ext: bool,
}

/// Read an ash extension-name field (`[i8; 256]`, NUL-terminated).
fn extension_name_str(raw: &[i8; 256]) -> &str {
    // SAFETY: Vulkan extension names are NUL-terminated C strings
    // inside the fixed-size field.
    let cstr = unsafe { std::ffi::CStr::from_ptr(raw.as_ptr()) };
    cstr.to_str().unwrap_or("")
}

impl Drop for VkContext {
    fn drop(&mut self) {
        unsafe {
            // Debug build: force an idle device so a drop-order/lifecycle
            // regression (mismatched "frames fence-wait before returning")
            // surfaces as a visible stall instead of a driver-side hazard.
            #[cfg(debug_assertions)]
            let _ = self.device.device_wait_idle();
            // SAFETY: frame resources are destroyed by the backend before this
            // struct drops (field order pins `frame` before `ctx`), and every
            // frame fence-waits before returning, so the device is idle.
            // vkDestroyDevice implicitly destroys all child objects. The
            // instance is destroyed last and the entry never dereferences it.
            self.device
                .destroy_pipeline_cache(self.pipeline_cache, None);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

impl VkContext {
    /// Load the loader, create an instance, pick a graphics device, and open
    /// one graphics queue. Prefers a discrete GPU, falls back to anything
    /// graphics-capable (Lavapipe included).
    pub fn build() -> Result<Self, VulkanError> {
        // SAFETY: loads the system Vulkan loader; no retained state.
        let entry =
            unsafe { ash::Entry::load() }.map_err(|_| VulkanError::InstanceCreationFailed)?;
        let app_info = vk::ApplicationInfo::default()
            .application_name(c"bitras")
            .engine_name(c"bitras")
            // 1.3: matches the SPIR-V 1.6 our shaders target on 1.3+ devices
            // (a 1.2 instance would negotiate the device down and invalidate
            // the modules -- observed as a driver segfault without layers).
            .api_version(vk::make_api_version(0, 1, 3, 0));
        // F-158: enable WSI extensions only when the loader reports
        // them -- requesting an absent extension fails instance
        // creation outright, and headless/CI loaders vary.
        let reported =
            // SAFETY: entry is the live Vulkan loader entry; the null-query enumeration writes only into the loader-owned property list.
            unsafe { entry.enumerate_instance_extension_properties(None) }.unwrap_or_default();
        let has = |name: &str| {
            reported
                .iter()
                .any(|p| extension_name_str(&p.extension_name) == name)
        };
        let surface_ext = has("VK_KHR_surface");
        let xlib_ext = surface_ext && has("VK_KHR_xlib_surface");
        let wayland_ext = surface_ext && has("VK_KHR_wayland_surface");
        let xcb_ext = surface_ext && has("VK_KHR_xcb_surface");
        let mut ext_names: Vec<*const std::ffi::c_char> = Vec::new();
        if surface_ext {
            ext_names.push(c"VK_KHR_surface".as_ptr());
        }
        if xlib_ext {
            ext_names.push(c"VK_KHR_xlib_surface".as_ptr());
        }
        if wayland_ext {
            ext_names.push(c"VK_KHR_wayland_surface".as_ptr());
        }
        if xcb_ext {
            ext_names.push(c"VK_KHR_xcb_surface".as_ptr());
        }
        let instance_info = vk::InstanceCreateInfo::default()
            .application_info(&app_info)
            .enabled_extension_names(&ext_names);
        // SAFETY: no layers requested; info + extension list outlive the call.
        let instance = unsafe { entry.create_instance(&instance_info, None) }
            .map_err(|_| VulkanError::InstanceCreationFailed)?;

        let pick = match unsafe {
            // SAFETY: instance is live; enumeration has no side effects.
            Pick::pick_device(&instance)
        } {
            Ok(p) => p,
            Err(e) => {
                // SAFETY: nothing else was created on this instance yet.
                unsafe { instance.destroy_instance(None) };
                return Err(e);
            }
        };
        let mem_props = unsafe {
            // SAFETY: physical device handle came from this instance.
            pick.mem_props(&instance)
        };
        let (min_ubo_align, max_image_dim, max_dynamic_ubo_range) = unsafe {
            // SAFETY: same handle; properties read has no side effects.
            let limits = instance.get_physical_device_properties(pick.pdev).limits;
            (
                limits.min_uniform_buffer_offset_alignment.max(1) as u32,
                limits.max_image_dimension2_d.max(1),
                limits.max_uniform_buffer_range.max(1),
            )
        };
        let device = match unsafe {
            // SAFETY: queue family came from physical-device enumeration; single queue.
            pick.open_device(&instance)
        } {
            Ok(d) => d,
            Err(e) => {
                // SAFETY: device creation failed; only the instance exists.
                unsafe { instance.destroy_instance(None) };
                return Err(e);
            }
        };
        // SAFETY: queue family + index were validated at pick time.
        let queue = unsafe { device.get_device_queue(pick.qfi, 0) };
        // SAFETY: the device was just created above; a default
        // pipeline-cache create info is valid for it.
        let pipeline_cache = match unsafe {
            device.create_pipeline_cache(&vk::PipelineCacheCreateInfo::default(), None)
        } {
            Ok(pc) => pc,
            Err(e) => {
                // SAFETY: device/instance were just created and nothing
                // references them yet; tear down before returning.
                unsafe {
                    device.destroy_device(None);
                    instance.destroy_instance(None);
                }
                return Err(VulkanError::Other(format!("pipeline_cache: {e}")));
            }
        };

        Ok(Self {
            entry,
            instance,
            mem_props,
            min_ubo_align,
            max_image_dim,
            max_dynamic_ubo_range,
            api_version: pick.api_version,
            qfi: pick.qfi,
            queue,
            device,
            pipeline_cache,
            pdev: pick.pdev,
            surface_ext,
            xlib_ext,
            wayland_ext,
            xcb_ext,
            swapchain_ext: pick.swapchain_supported,
        })
    }

    /// Raw Vulkan API version of the physical device (for SPIR-V targeting).
    pub fn api_version(&self) -> u32 {
        self.api_version
    }

    pub fn device(&self) -> &ash::Device {
        &self.device
    }

    /// Shared pipeline cache for all pipeline creation.
    pub fn pipeline_cache(&self) -> vk::PipelineCache {
        self.pipeline_cache
    }

    /// Minimum alignment for dynamic uniform buffer offsets (sub-allocated
    /// pass slots honor it).
    pub fn min_ubo_align(&self) -> u32 {
        self.min_ubo_align
    }

    pub fn queue(&self) -> vk::Queue {
        self.queue
    }

    pub fn queue_family(&self) -> u32 {
        self.qfi
    }

    /// Physical device picked at build (WSI capability queries).
    pub fn physical_device(&self) -> vk::PhysicalDevice {
        self.pdev
    }

    /// Whether any window-present path can work here (surface +
    /// swapchain extensions both enabled). Platform support for a
    /// concrete window is checked per surface at attach time.
    pub fn wsi_supported(&self) -> bool {
        self.surface_ext
            && self.swapchain_ext
            && (self.xlib_ext || self.wayland_ext || self.xcb_ext)
    }

    /// `VK_KHR_surface` loader over the live instance. Cheap (fp table
    /// lookup); callers must gate on the surface extension being enabled.
    pub fn surface_loader(&self) -> ash::khr::surface::Instance {
        ash::khr::surface::Instance::new(&self.entry, &self.instance)
    }

    /// `VK_KHR_xlib_surface` loader (surface creation only).
    pub fn xlib_surface_loader(&self) -> ash::khr::xlib_surface::Instance {
        ash::khr::xlib_surface::Instance::new(&self.entry, &self.instance)
    }

    /// `VK_KHR_wayland_surface` loader (surface creation only).
    pub fn wayland_surface_loader(&self) -> ash::khr::wayland_surface::Instance {
        ash::khr::wayland_surface::Instance::new(&self.entry, &self.instance)
    }

    /// `VK_KHR_xcb_surface` loader (surface creation only).
    pub fn xcb_surface_loader(&self) -> ash::khr::xcb_surface::Instance {
        ash::khr::xcb_surface::Instance::new(&self.entry, &self.instance)
    }

    /// `VK_KHR_swapchain` device loader. Gate on the swapchain
    /// extension being enabled before calling its entry points.
    pub fn swapchain_loader(&self) -> ash::khr::swapchain::Device {
        ash::khr::swapchain::Device::new(&self.instance, &self.device)
    }

    /// Create an Xlib window surface. `display`/`window` are borrowed
    /// from the caller's live window (raw-window-handle semantics);
    /// the returned surface keeps them borrowed for its lifetime.
    ///
    /// # Safety
    /// `display` must be a live Xlib `Display*` and `window` a live
    /// Xlib Window on it; both must outlive the returned surface.
    pub unsafe fn create_xlib_surface(
        &self,
        display: *mut std::ffi::c_void,
        window: u64,
    ) -> Result<vk::SurfaceKHR, VulkanError> {
        if !self.xlib_ext {
            return Err(VulkanError::Other("VK_KHR_xlib_surface unavailable".into()));
        }
        let info = vk::XlibSurfaceCreateInfoKHR::default()
            .dpy(display as *mut vk::Display)
            .window(window as vk::Window);
        self.xlib_surface_loader()
            .create_xlib_surface(&info, None)
            .map_err(|e| VulkanError::Other(format!("xlib surface: {e}")))
    }

    /// Create a Wayland surface from a live `wl_display`/`wl_surface`
    /// pair (borrowed; see [`Self::create_xlib_surface`]).
    ///
    /// # Safety
    /// Both pointers must be live Wayland objects and outlive the
    /// returned surface.
    pub unsafe fn create_wayland_surface(
        &self,
        display: *mut std::ffi::c_void,
        surface: *mut std::ffi::c_void,
    ) -> Result<vk::SurfaceKHR, VulkanError> {
        if !self.wayland_ext {
            return Err(VulkanError::Other(
                "VK_KHR_wayland_surface unavailable".into(),
            ));
        }
        let info = vk::WaylandSurfaceCreateInfoKHR::default()
            .display(display as *mut vk::wl_display)
            .surface(surface as *mut vk::wl_surface);
        self.wayland_surface_loader()
            .create_wayland_surface(&info, None)
            .map_err(|e| VulkanError::Other(format!("wayland surface: {e}")))
    }

    /// Create an XCB window surface (borrowed connection + window).
    ///
    /// # Safety
    /// `connection` must be a live xcb connection and `window` a live
    /// xcb window on it; both must outlive the returned surface.
    pub unsafe fn create_xcb_surface(
        &self,
        connection: *mut std::ffi::c_void,
        window: u32,
    ) -> Result<vk::SurfaceKHR, VulkanError> {
        if !self.xcb_ext {
            return Err(VulkanError::Other("VK_KHR_xcb_surface unavailable".into()));
        }
        let info = vk::XcbSurfaceCreateInfoKHR::default()
            .connection(connection as *mut vk::xcb_connection_t)
            .window(window as vk::xcb_window_t);
        self.xcb_surface_loader()
            .create_xcb_surface(&info, None)
            .map_err(|e| VulkanError::Other(format!("xcb surface: {e}")))
    }

    /// Destroy a surface created by one of the `create_*_surface`
    /// helpers. The instance must still be live (context drop order
    /// guarantees this: surfaces drop before the context).
    pub fn destroy_surface(&self, surface: vk::SurfaceKHR) {
        if self.surface_ext {
            // SAFETY: surface came from this instance (see helpers).
            unsafe { self.surface_loader().destroy_surface(surface, None) };
        }
    }

    /// First memory type satisfying `bits` + `flags`.
    pub fn memory_type(&self, bits: u32, flags: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.mem_props.memory_type_count).find(|&i| {
            let t = self.mem_props.memory_types[i as usize];
            bits & (1 << i) != 0 && t.property_flags.contains(flags)
        })
    }

    /// Like [`Self::memory_type`] but prefers a type carrying `extra` too
    /// (e.g. `HOST_CACHED` for CPU readback), falling back to the plain
    /// first match when no such type exists. V1.
    pub fn memory_type_prefer(
        &self,
        bits: u32,
        flags: vk::MemoryPropertyFlags,
        extra: vk::MemoryPropertyFlags,
    ) -> Option<u32> {
        self.memory_type(bits, flags | extra)
            .or_else(|| self.memory_type(bits, flags))
    }

    /// Optimal-tiling RGBA8 image with its own `DEVICE_LOCAL` allocation.
    pub fn create_image(
        &self,
        w: u32,
        h: u32,
    ) -> Result<(vk::Image, vk::DeviceMemory), VulkanError> {
        self.create_image_with(
            w,
            h,
            1,
            vk::Format::R8G8B8A8_UNORM,
            // (Blits reuse TRANSFER usage bits; no separate BLIT flags exist.)
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        )
    }

    /// Like [`Self::create_image`] with a full mip chain (F-072).
    pub fn create_image_mip(
        &self,
        w: u32,
        h: u32,
        mip_levels: u32,
    ) -> Result<(vk::Image, vk::DeviceMemory), VulkanError> {
        self.create_image_with(
            w,
            h,
            mip_levels.max(1),
            vk::Format::R8G8B8A8_UNORM,
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        )
    }

    /// Optimal-tiling mipmapped image in an arbitrary format (physical
    /// frost pyramid, `R16G16B16A16_SFLOAT`).
    pub fn create_image_fmt(
        &self,
        w: u32,
        h: u32,
        mip_levels: u32,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
    ) -> Result<(vk::Image, vk::DeviceMemory), VulkanError> {
        self.create_image_with(w, h, mip_levels, format, usage)
    }

    /// Optimal-tiling depth+stencil image for clip masks (`D24S8`).
    pub fn create_stencil_image(
        &self,
        w: u32,
        h: u32,
    ) -> Result<(vk::Image, vk::DeviceMemory), VulkanError> {
        self.create_image_with(
            w,
            h,
            1,
            vk::Format::D24_UNORM_S8_UINT,
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_DST,
        )
    }

    fn create_image_with(
        &self,
        w: u32,
        h: u32,
        mip_levels: u32,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
    ) -> Result<(vk::Image, vk::DeviceMemory), VulkanError> {
        if w.max(1) > self.max_image_dim || h.max(1) > self.max_image_dim {
            return Err(VulkanError::Other(format!(
                "image extent {}x{} exceeds maxImageDimension2D {}",
                w, h, self.max_image_dim
            )));
        }
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width: w.max(1),
                height: h.max(1),
                depth: 1,
            })
            .mip_levels(mip_levels.max(1))
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        // SAFETY: device is live; create-then-bind before any use.
        unsafe {
            let img = self
                .device
                .create_image(&info, None)
                .map_err(|e| VulkanError::Other(format!("create_image: {e}")))?;
            let req = self.device.get_image_memory_requirements(img);
            let Some(mt) =
                self.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)
            else {
                self.device.destroy_image(img, None);
                return Err(VulkanError::Other("no DEVICE_LOCAL memory".to_string()));
            };
            let mem = match self.device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(mt),
                None,
            ) {
                Ok(m) => m,
                Err(e) => {
                    self.device.destroy_image(img, None);
                    return Err(VulkanError::Other(format!("alloc image memory: {e}")));
                }
            };
            if let Err(e) = self.device.bind_image_memory(img, mem, 0) {
                self.device.destroy_image(img, None);
                self.device.free_memory(mem, None);
                return Err(VulkanError::Other(format!("bind image memory: {e}")));
            }
            Ok((img, mem))
        }
    }

    /// Buffer with its own allocation from `flags` memory.
    pub fn create_buffer(
        &self,
        size: u64,
        usage: vk::BufferUsageFlags,
        flags: vk::MemoryPropertyFlags,
    ) -> Result<(vk::Buffer, vk::DeviceMemory), VulkanError> {
        self.create_buffer_with_type(size, usage, |req_bits| self.memory_type(req_bits, flags))
    }

    /// V1: readback staging prefers `HOST_CACHED` (CPU reads much faster)
    /// on top of the required `HOST_VISIBLE | HOST_COHERENT`, falling back
    /// to the first coherent visible type. Upload/vertex/atlas staging keep
    /// using [`Self::create_buffer`] unchanged.
    pub fn create_readback_buffer(
        &self,
        size: u64,
        usage: vk::BufferUsageFlags,
    ) -> Result<(vk::Buffer, vk::DeviceMemory), VulkanError> {
        let flags = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        self.create_buffer_with_type(size, usage, |req_bits| {
            self.memory_type_prefer(req_bits, flags, vk::MemoryPropertyFlags::HOST_CACHED)
        })
    }

    fn create_buffer_with_type(
        &self,
        size: u64,
        usage: vk::BufferUsageFlags,
        select: impl FnOnce(u32) -> Option<u32>,
    ) -> Result<(vk::Buffer, vk::DeviceMemory), VulkanError> {
        // SAFETY: device is live; buffer bound before any use.
        unsafe {
            let buf = self
                .device
                .create_buffer(
                    &vk::BufferCreateInfo::default()
                        .size(size.max(1))
                        .usage(usage)
                        .sharing_mode(vk::SharingMode::EXCLUSIVE),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("create_buffer: {e}")))?;
            let req = self.device.get_buffer_memory_requirements(buf);
            let Some(mt) = select(req.memory_type_bits) else {
                self.device.destroy_buffer(buf, None);
                return Err(VulkanError::Other("no matching buffer memory".to_string()));
            };
            let mem = match self.device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(mt),
                None,
            ) {
                Ok(mem) => mem,
                Err(e) => {
                    self.device.destroy_buffer(buf, None);
                    return Err(VulkanError::Other(format!("alloc buffer memory: {e}")));
                }
            };
            if let Err(e) = self.device.bind_buffer_memory(buf, mem, 0) {
                self.device.destroy_buffer(buf, None);
                self.device.free_memory(mem, None);
                return Err(VulkanError::Other(format!("bind buffer memory: {e}")));
            }
            Ok((buf, mem))
        }
    }

    /// Copy CPU bytes into a host-visible allocation (map/write/unmap).
    /// Zero-length writes are a no-op (mapping zero bytes is invalid --
    /// VUID-vkMapMemory-size-00680 -- and there is nothing to copy anyway).
    pub fn write_mapped(&self, mem: vk::DeviceMemory, bytes: &[u8]) -> Result<(), VulkanError> {
        self.write_mapped_at(mem, 0, bytes)
    }

    /// Like [`Self::write_mapped`], but writes at `offset` into the
    /// allocation. Distinct slabs written to different offsets survive in
    /// one staging buffer until submit (see `upload_atlas`).
    pub fn write_mapped_at(
        &self,
        mem: vk::DeviceMemory,
        offset: u64,
        bytes: &[u8],
    ) -> Result<(), VulkanError> {
        if bytes.is_empty() {
            return Ok(());
        }
        // SAFETY: caller guarantees `offset + bytes.len()` fits the
        // allocation; mapping is unmapped before returning, so no aliasing
        // escapes.
        unsafe {
            let ptr = self
                .device
                .map_memory(mem, offset, bytes.len() as u64, vk::MemoryMapFlags::empty())
                .map_err(|e| VulkanError::Other(format!("map_memory: {e}")))?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
            self.device.unmap_memory(mem);
        }
        Ok(())
    }

    /// Copy `size` bytes out of a host-visible allocation.
    pub fn read_mapped(&self, mem: vk::DeviceMemory, size: usize) -> Result<Vec<u8>, VulkanError> {
        // SAFETY: mapping is unmapped before returning; the fence wait that
        // precedes every call makes prior GPU writes visible to the host
        // (allocation is HOST_COHERENT, so no explicit invalidate needed).
        unsafe {
            let ptr = self
                .device
                .map_memory(mem, 0, size as u64, vk::MemoryMapFlags::empty())
                .map_err(|e| VulkanError::Other(format!("map_memory: {e}")))?;
            // V3: skip the zero-fill; every byte is overwritten below.
            let mut out: Vec<u8> = Vec::with_capacity(size);
            std::ptr::copy_nonoverlapping(ptr as *const u8, out.as_mut_ptr(), size);
            out.set_len(size);
            self.device.unmap_memory(mem);
            Ok(out)
        }
    }
}

impl Pick {
    /// # Safety
    /// `instance` must be the instance `self.pdev` was enumerated from.
    unsafe fn mem_props(&self, instance: &ash::Instance) -> vk::PhysicalDeviceMemoryProperties {
        // SAFETY: handle came from this instance (see `pick_device`).
        instance.get_physical_device_memory_properties(self.pdev)
    }

    /// # Safety
    /// `instance` must own `self.pdev`, and `self.qfi` must be a
    /// valid queue family of it (both hold by construction in
    /// `pick_device`).
    unsafe fn open_device(&self, instance: &ash::Instance) -> Result<ash::Device, VulkanError> {
        // SAFETY: queue family index was validated at pick time.
        let prio = [1.0f32];
        let q = vk::DeviceQueueCreateInfo::default()
            .queue_family_index(self.qfi)
            .queue_priorities(&prio);
        // Explicit zeroed features: NULL pEnabledFeatures is legal but has
        // crashed driver allocators (observed); explicit is always safe.
        let feats = vk::PhysicalDeviceFeatures::default();
        let mut info = vk::DeviceCreateInfo::default()
            .queue_create_infos(std::slice::from_ref(&q))
            .enabled_features(&feats);
        // F-158: enable the swapchain only when this device offers it
        // (enumerated in `pick_device`); requesting an absent device
        // extension fails device creation.
        let swap_ext: [*const std::ffi::c_char; 1] = [c"VK_KHR_swapchain".as_ptr()];
        if self.swapchain_supported {
            info = info.enabled_extension_names(&swap_ext);
        }
        instance
            .create_device(self.pdev, &info, None)
            .map_err(|_| VulkanError::DeviceCreationFailed)
    }

    /// # Safety
    /// `instance` must be a live `ash::Instance`.
    unsafe fn pick_device(instance: &ash::Instance) -> Result<Pick, VulkanError> {
        let pdevs = instance
            .enumerate_physical_devices()
            .map_err(|_| VulkanError::NoSuitableDevice)?;
        // Ranking (F-158): a discrete GPU that can also present via
        // WSI wins outright; otherwise discrete still beats integrated
        // for rendering, and swapchain support breaks ties. The
        // offscreen path works on every candidate, so this ordering
        // never makes a previously-working host fail.
        let mut best: Option<(u32, Pick)> = None;
        for pdev in pdevs {
            let props = instance.get_physical_device_properties(pdev);
            let families = instance.get_physical_device_queue_family_properties(pdev);
            let gfx = families.iter().position(|f| {
                f.queue_flags.contains(vk::QueueFlags::GRAPHICS) && f.queue_count > 0
            });
            if let Some(qfi) = gfx {
                let swapchain_supported = instance
                    .enumerate_device_extension_properties(pdev)
                    .map(|exts| {
                        exts.iter()
                            .any(|p| extension_name_str(&p.extension_name) == "VK_KHR_swapchain")
                    })
                    .unwrap_or(false);
                let discrete = props.device_type == vk::PhysicalDeviceType::DISCRETE_GPU;
                let rank = (discrete as u32) * 2 + (swapchain_supported as u32);
                let pick = Pick {
                    pdev,
                    qfi: qfi as u32,
                    api_version: props.api_version,
                    swapchain_supported,
                };
                if rank == 3 {
                    return Ok(pick);
                }
                match &best {
                    Some((r, _)) if *r >= rank => {}
                    _ => best = Some((rank, pick)),
                }
            }
        }
        best.map(|(_, p)| p).ok_or(VulkanError::NoSuitableDevice)
    }
}
