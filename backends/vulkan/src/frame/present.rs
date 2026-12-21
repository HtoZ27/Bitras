//! WSI swapchain attach/present for `VkFrame` (split from
//! `frame.rs`, WP-19 pure move).

use super::*;

impl VkFrame {
    /// Whether a swapchain is attached and WSI has not been disabled
    /// by repeated present failures.
    pub fn swapchain_present_capable(&self) -> bool {
        self.swapchain.is_some() && self.wsi_failures < 3
    }

    /// Create (or replace) the swapchain over `surface` at the
    /// requested size. RGBA8 targets take a raw copy; BGRA targets
    /// (the common X11 case) take a converting blit at present
    /// time, so R/B never swap on screen either way.
    pub fn attach_swapchain(
        &mut self,
        ctx: &VkContext,
        surface: vk::SurfaceKHR,
        req_w: u32,
        req_h: u32,
    ) -> Result<(), VulkanError> {
        if !ctx.wsi_supported() {
            return Err(VulkanError::Other("WSI extensions unavailable".into()));
        }
        let device = ctx.device();
        let surf = ctx.surface_loader();
        let loader = ctx.swapchain_loader();
        // SAFETY: surface came from this instance/context.
        unsafe {
            let supported = surf
                .get_physical_device_surface_support(
                    ctx.physical_device(),
                    ctx.queue_family(),
                    surface,
                )
                .map_err(|e| VulkanError::Other(format!("surface_support: {e}")))?;
            if !supported {
                return Err(VulkanError::Other(
                    "queue family cannot present to this surface".into(),
                ));
            }
            let caps = surf
                .get_physical_device_surface_capabilities(ctx.physical_device(), surface)
                .map_err(|e| VulkanError::Other(format!("surface_caps: {e}")))?;
            let formats = surf
                .get_physical_device_surface_formats(ctx.physical_device(), surface)
                .map_err(|e| VulkanError::Other(format!("surface_formats: {e}")))?;
            let modes = surf
                .get_physical_device_surface_present_modes(ctx.physical_device(), surface)
                .map_err(|e| VulkanError::Other(format!("present_modes: {e}")))?;
            // Format choice (F-158): exact RGBA8 UNORM takes the raw
            // copy fast path; anything else (BGRA surfaces are the
            // common X11 case) goes through a converting blit.
            let pick_format = |want: vk::Format| {
                formats
                    .iter()
                    .find(|f| {
                        f.format == want && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                    })
                    .or_else(|| formats.iter().find(|f| f.format == want))
            };
            let sf = pick_format(vk::Format::R8G8B8A8_UNORM)
                .or_else(|| pick_format(vk::Format::R8G8B8A8_SRGB))
                .or_else(|| pick_format(vk::Format::B8G8R8A8_UNORM))
                .or_else(|| pick_format(vk::Format::B8G8R8A8_SRGB))
                .ok_or_else(|| {
                    VulkanError::Other("no 8-bit RGBA/BGRA swapchain format offered".into())
                })?;
            // Blits reuse TRANSFER usage (there are no BLIT_* usage
            // bits in Vulkan); the copy/blit choice is made per frame
            // by format, the required usage is TRANSFER_DST either way.
            let usage = vk::ImageUsageFlags::TRANSFER_DST;
            if !caps.supported_usage_flags.contains(usage) {
                return Err(VulkanError::Other(format!(
                    "surface lacks {usage:?} usage for {:?}",
                    sf.format
                )));
            }
            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                vk::Extent2D {
                    width: req_w
                        .clamp(caps.min_image_extent.width, caps.max_image_extent.width)
                        .max(1),
                    height: req_h
                        .clamp(caps.min_image_extent.height, caps.max_image_extent.height)
                        .max(1),
                }
            };
            let mut image_count = (caps.min_image_count + 1).max(2);
            if caps.max_image_count > 0 {
                image_count = image_count.min(caps.max_image_count);
            }
            let present_mode = if modes.contains(&vk::PresentModeKHR::MAILBOX) {
                vk::PresentModeKHR::MAILBOX
            } else {
                vk::PresentModeKHR::FIFO
            };
            let composite_alpha = [
                vk::CompositeAlphaFlagsKHR::OPAQUE,
                vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
                vk::CompositeAlphaFlagsKHR::INHERIT,
            ]
            .into_iter()
            .find(|a| caps.supported_composite_alpha.contains(*a))
            .unwrap_or(vk::CompositeAlphaFlagsKHR::OPAQUE);
            let swapchain = loader
                .create_swapchain(
                    &vk::SwapchainCreateInfoKHR::default()
                        .surface(surface)
                        .min_image_count(image_count)
                        .image_format(sf.format)
                        .image_color_space(sf.color_space)
                        .image_extent(extent)
                        .image_array_layers(1)
                        .image_usage(usage)
                        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                        .pre_transform(caps.current_transform)
                        .composite_alpha(composite_alpha)
                        .present_mode(present_mode)
                        .clipped(true),
                    None,
                )
                .map_err(|e| VulkanError::Other(format!("create_swapchain: {e}")))?;
            let images = match loader.get_swapchain_images(swapchain) {
                Ok(i) => i,
                Err(e) => {
                    loader.destroy_swapchain(swapchain, None);
                    return Err(VulkanError::Other(format!("swapchain_images: {e}")));
                }
            };
            let mk_sema = |device: &ash::Device| {
                device
                    .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                    .map_err(|e| VulkanError::Other(format!("semaphore: {e}")))
            };
            let first_sema = match mk_sema(device) {
                Ok(s) => s,
                Err(e) => {
                    loader.destroy_swapchain(swapchain, None);
                    return Err(e);
                }
            };
            let second_sema = match mk_sema(device) {
                Ok(s) => s,
                Err(e) => {
                    device.destroy_semaphore(first_sema, None);
                    loader.destroy_swapchain(swapchain, None);
                    return Err(e);
                }
            };
            let image_available = [first_sema, second_sema];
            let mut render_finished = Vec::with_capacity(images.len());
            for _ in 0..images.len() {
                match mk_sema(device) {
                    Ok(s) => render_finished.push(s),
                    Err(e) => {
                        for s in render_finished.drain(..) {
                            device.destroy_semaphore(s, None);
                        }
                        for s in image_available {
                            device.destroy_semaphore(s, None);
                        }
                        loader.destroy_swapchain(swapchain, None);
                        return Err(e);
                    }
                }
            }
            let layouts = vec![vk::ImageLayout::UNDEFINED; images.len()];
            // Replace any previous swapchain: device is idle here
            // because detach waited (cold paths only).
            if let Some(old) = self.swapchain.take() {
                old.destroy(device);
            }
            self.swapchain = Some(Swapchain {
                surface,
                swapchain,
                images,
                format: sf.format,
                extent,
                layouts,
                render_finished,
                image_available,
                loader,
                needs_recreate: false,
            });
            self.wsi_failures = 0;
            Ok(())
        }
    }

    /// Mark the attached swapchain for recreation on the next present.
    /// Used after a failure post-acquire: the acquired image and its
    /// signaled `image_available[slot]` semaphore cannot be reused, and
    /// rebuilding after `device_wait_idle` retires both cleanly.
    fn mark_swapchain_stale(&mut self) {
        if let Some(sc) = self.swapchain.as_mut() {
            sc.needs_recreate = true;
        }
    }

    /// Destroy the attached swapchain (if any). Waits for device
    /// idle first: present submissions may still be queued.
    pub fn detach_swapchain(&mut self) {
        let Some(sc) = self.swapchain.take() else {
            return;
        };
        // SAFETY: device is live (owned by the context).
        let _ = unsafe { self.device.device_wait_idle() };
        self.present_in_flight = false;
        sc.destroy(&self.device);
    }

    /// Recreate the swapchain over the same surface at the current
    /// frame size (after OUT_OF_DATE / suboptimal reports).
    fn recreate_swapchain(&mut self, ctx: &VkContext) -> Result<(), VulkanError> {
        let surface = self
            .swapchain
            .as_ref()
            .map(|s| s.surface)
            .ok_or_else(|| VulkanError::Other("recreate without surface".into()))?;
        self.detach_swapchain();
        self.attach_swapchain(ctx, surface, self.width, self.height)
    }

    /// F-158: present the just-submitted scene frame to the attached
    /// swapchain. Records an offscreen->swapchain copy into
    /// `present_cmd`, chained behind the scene submission by queue
    /// order (same queue), waits the acquired image, and queues the
    /// present. Returns `false` on any failure (caller falls back
    /// to the copy path for this frame); three consecutive failures
    /// disable WSI for the surface.
    pub fn present_frame(&mut self, ctx: &VkContext) -> bool {
        self.present_frame_inner(ctx, false)
    }

    fn present_frame_inner(&mut self, ctx: &VkContext, retried: bool) -> bool {
        if self.swapchain.is_none() || self.wsi_failures >= 3 {
            return false;
        }
        if self.swapchain.as_ref().is_some_and(|s| s.needs_recreate)
            && self.recreate_swapchain(ctx).is_err()
        {
            self.wsi_failures += 1;
            return false;
        }
        let device = ctx.device();
        // A previous present-copy may still be executing from
        // `present_cmd`: wait it before resetting/re-recording.
        if self.present_in_flight {
            // SAFETY: present_fence was signaled by that submission.
            let waited = unsafe {
                device.wait_for_fences(std::slice::from_ref(&self.present_fence), true, u64::MAX)
            };
            if waited.is_err() {
                self.wsi_failures += 1;
                return false;
            }
            self.present_in_flight = false;
        }
        // Surface extent drifted from the render size: a raw
        // copy/blit would show a partial frame. Recreate once; if
        // it still mismatches, count a failure (the `retried` bound
        // keeps a stubborn surface from looping recreate forever).
        let extent_mismatch = {
            let sc = self.swapchain.as_ref().expect("checked above");
            sc.extent.width != self.width.max(1) || sc.extent.height != self.height.max(1)
        };
        if extent_mismatch {
            if !retried && self.recreate_swapchain(ctx).is_ok() {
                return self.present_frame_inner(ctx, true);
            }
            self.wsi_failures += 1;
            return false;
        }
        // Snapshot the few fields the recording needs so the
        // swapchain borrow does not fight `self.lt` updates.
        let (sc_handle, extent, sc_format) = {
            let sc = self.swapchain.as_ref().expect("checked above");
            (sc.swapchain, sc.extent, sc.format)
        };
        let slot = self.present_slot;
        let avail_sema = self
            .swapchain
            .as_ref()
            .expect("checked above")
            .image_available[slot];
        let loader = ctx.swapchain_loader();
        // SAFETY: swapchain + semaphore are live; infinite timeout
        // paces present to the display (standard WSI flow).
        let acquired = unsafe {
            loader.acquire_next_image(sc_handle, u64::MAX, avail_sema, vk::Fence::null())
        };
        let (image_idx, suboptimal) = match acquired {
            Ok(v) => v,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                // Surface went away/resized under us: rebuild the
                // swapchain and retry exactly once this frame.
                if retried || self.recreate_swapchain(ctx).is_err() {
                    self.wsi_failures += 1;
                    return false;
                }
                return self.present_frame_inner(ctx, true);
            }
            Err(e) => {
                bitras_core::bitras_warn!(
                    "[bitras/vulkan] acquire_next_image failed ({e}); copy fallback"
                );
                self.wsi_failures += 1;
                return false;
            }
        };
        let (swap_img, render_sema, _old_layout) = {
            let sc = self.swapchain.as_ref().expect("checked above");
            (
                sc.images[image_idx as usize],
                sc.render_finished[image_idx as usize],
                sc.layouts[image_idx as usize],
            )
        };
        // Record the copy with explicit layout transitions.
        // SAFETY: device/queue/cmd are live; layouts are tracked in
        // `self.lt` / `sc.layouts`.
        unsafe {
            if device
                .reset_fences(std::slice::from_ref(&self.present_fence))
                .is_err()
            {
                self.wsi_failures += 1;
                self.mark_swapchain_stale();
                return false;
            }
            if device
                .reset_command_buffer(self.present_cmd, vk::CommandBufferResetFlags::empty())
                .is_err()
            {
                self.wsi_failures += 1;
                self.mark_swapchain_stale();
                return false;
            }
            if device
                .begin_command_buffer(
                    self.present_cmd,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .is_err()
            {
                self.wsi_failures += 1;
                self.mark_swapchain_stale();
                return false;
            }
            sync::transition(
                device,
                self.present_cmd,
                self.img_t,
                &mut self.lt,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            );
            sync::transition(
                device,
                self.present_cmd,
                swap_img,
                &mut self.swapchain.as_mut().expect("checked").layouts[image_idx as usize],
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            );
            if sc_format == FMT {
                sync::copy_image(
                    device,
                    self.present_cmd,
                    self.img_t,
                    swap_img,
                    extent.width,
                    extent.height,
                );
            } else {
                sync::blit_image(
                    device,
                    self.present_cmd,
                    self.img_t,
                    swap_img,
                    extent.width,
                    extent.height,
                );
            }
            sync::transition(
                device,
                self.present_cmd,
                swap_img,
                &mut self.swapchain.as_mut().expect("checked").layouts[image_idx as usize],
                vk::ImageLayout::PRESENT_SRC_KHR,
            );
            sync::transition(
                device,
                self.present_cmd,
                self.img_t,
                &mut self.lt,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            );
            if device.end_command_buffer(self.present_cmd).is_err() {
                self.wsi_failures += 1;
                self.mark_swapchain_stale();
                return false;
            }
            let wait_stage = [vk::PipelineStageFlags::TRANSFER];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(std::slice::from_ref(&avail_sema))
                .wait_dst_stage_mask(&wait_stage)
                .command_buffers(std::slice::from_ref(&self.present_cmd))
                .signal_semaphores(std::slice::from_ref(&render_sema));
            if device
                .queue_submit(self.queue, &[submit], self.present_fence)
                .is_err()
            {
                self.wsi_failures += 1;
                self.mark_swapchain_stale();
                return false;
            }
        }
        self.present_in_flight = true;
        self.present_slot = 1 - slot;
        let present_info = vk::PresentInfoKHR::default()
            .wait_semaphores(std::slice::from_ref(&render_sema))
            .swapchains(std::slice::from_ref(&sc_handle))
            .image_indices(std::slice::from_ref(&image_idx));
        // SAFETY: semaphore/swapchain/index from the acquire above.
        let presented = unsafe { loader.queue_present(self.queue, &present_info) };
        match presented {
            Ok(present_suboptimal) => {
                self.wsi_failures = 0;
                if present_suboptimal || suboptimal {
                    if let Some(sc) = self.swapchain.as_mut() {
                        sc.needs_recreate = true;
                    }
                }
                true
            }
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.wsi_failures += 1;
                if let Some(sc) = self.swapchain.as_mut() {
                    sc.needs_recreate = true;
                }
                false
            }
            Err(e) => {
                bitras_core::bitras_warn!(
                    "[bitras/vulkan] queue_present failed ({e}); copy fallback"
                );
                self.wsi_failures += 1;
                // Any present failure leaves semaphore/image state
                // unusable -- recreate like OUT_OF_DATE instead of
                // wedging on wsi_failures without recovery.
                self.mark_swapchain_stale();
                false
            }
        }
    }
}
