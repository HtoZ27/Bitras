//! Window-surface attach/present and readback for
//! `GpuPipe` (split from `pipeline.rs`, WP-19 pure move).

use super::*;

impl GpuPipe {
    /// F-209: whether the window-present path is live (surface
    /// attached and not disabled by repeated present failures).
    /// Frames skip their synchronous readback while this holds --
    /// the Vulkan F-158 frames-in-flight stance.
    pub fn surface_present_active(&self) -> bool {
        self.surface.is_some() && self.wsi_failures < 3
    }

    /// F-209: whether a window surface is attached and usable.
    pub fn window_present_capable(&self) -> bool {
        self.surface_present_active()
    }

    /// F-209: whether the last submitted frame still owes a
    /// synchronous readback (skipped for the present path).
    pub fn readback_pending(&self) -> bool {
        self.readback_pending.get()
    }

    /// F-209: attach a native window surface for direct present
    /// (WebGPU twin of the Vulkan WSI attach, F-158). Any previous
    /// surface is replaced. Failures leave the backend on the copy
    /// present path -- the caller keeps presenting via softbuffer.
    ///
    /// # Safety
    /// `handles` must have been built from a window that outlives the
    /// attached surface; see
    /// [`bitras_core::backend::BackendSurface::attach_window_surface`].
    pub unsafe fn attach_window_surface(
        &mut self,
        handles: &bitras_core::backend::NativeWindowHandles,
    ) -> bool {
        use bitras_core::backend::NativeWindowPlatform;
        use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
        use std::ptr::NonNull;

        // Defensive FFI boundary: reject null/zero/truncating handles
        // even though the constructors already do.
        if !handles.validate() {
            return false;
        }

        fn nonnull(p: *mut std::ffi::c_void) -> Option<NonNull<std::ffi::c_void>> {
            NonNull::new(p)
        }

        let (raw_display, raw_window) = match handles.platform() {
            NativeWindowPlatform::Xlib => {
                (
                    Some(RawDisplayHandle::Xlib(
                        raw_window_handle::XlibDisplayHandle::new(nonnull(handles.display()), 0),
                    )),
                    // validate() bounds the id to c_ulong.
                    RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(
                        handles.window() as _,
                    )),
                )
            }
            NativeWindowPlatform::Xcb => {
                // validate() bounds the id to u32 and rejects zero.
                let Some(id) = std::num::NonZeroU32::new(handles.window() as u32) else {
                    return false;
                };
                (
                    Some(RawDisplayHandle::Xcb(
                        raw_window_handle::XcbDisplayHandle::new(nonnull(handles.display()), 0),
                    )),
                    RawWindowHandle::Xcb(raw_window_handle::XcbWindowHandle::new(id)),
                )
            }
            NativeWindowPlatform::Wayland => {
                let (Some(display), Some(surface)) =
                    (nonnull(handles.display()), nonnull(handles.wl_surface()))
                else {
                    return false;
                };
                (
                    Some(RawDisplayHandle::Wayland(
                        raw_window_handle::WaylandDisplayHandle::new(display),
                    )),
                    RawWindowHandle::Wayland(raw_window_handle::WaylandWindowHandle::new(surface)),
                )
            }
        };
        // SAFETY: the handles were extracted from the caller's live
        // window (raw-window-handle contract); the created surface
        // borrows them for exactly as long as that window exists,
        // which is the surface's lifetime by compositor ownership.
        // The instance was built with
        // `new_without_display_handle`, which wgpu-core accepts
        // together with a raw-handle surface target.
        let surface = match unsafe {
            self.instance
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: raw_display,
                    raw_window_handle: raw_window,
                })
        } {
            Ok(s) => s,
            Err(e) => {
                bitras_core::bitras_warn!(
                    "[bitras/webgpu] window surface create failed ({e}); staying on copy present"
                );
                return false;
            }
        };
        let (w, h) = (self.width.max(1), self.height.max(1));
        let Some(mut config) = surface.get_default_config(&self.adapter, w, h) else {
            bitras_core::bitras_warn!(
                "[bitras/webgpu] window surface has no usable format; staying on copy present"
            );
            return false;
        };
        let caps = surface.get_capabilities(&self.adapter);
        let Some(format) = pick_surface_format(&caps.formats) else {
            bitras_core::bitras_warn!(
                "[bitras/webgpu] window surface has no formats; staying on copy present"
            );
            return false;
        };
        config.format = format;
        config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            config.present_mode = wgpu::PresentMode::Mailbox;
        } else if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            config.present_mode = wgpu::PresentMode::Fifo;
        }
        if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Auto) {
            config.alpha_mode = wgpu::CompositeAlphaMode::Auto;
        }
        surface.configure(&self.device, &config);
        self.blitter = Some(wgpu::util::TextureBlitter::new(&self.device, format));
        self.surface = Some(surface);
        self.surface_config = Some(config);
        self.wsi_failures = 0;
        true
    }

    /// F-209: detach the window surface and return to the copy present
    /// path. Drops the wgpu surface (wgpu-core releases the native
    /// handle), its configuration, and the surface-format blitter;
    /// clears the present-failure streak. Idempotent.
    ///
    /// `readback_pending` is left untouched: a frame submitted while
    /// the surface was attached may still owe its deferred readback,
    /// and `live_pixels()`/`readback_now()` read from `tex_t`, not
    /// from the surface, so the copy fallback stays correct.
    pub fn detach_window_surface(&mut self) {
        self.surface = None;
        self.surface_config = None;
        self.blitter = None;
        self.wsi_failures = 0;
    }

    /// F-209: present the most recently rendered frame to the
    /// attached window surface: blit `tex_t` into the acquired
    /// swapchain texture and `queue.present` it. Returns `false`
    /// on any failure (caller falls back to the copy path for this
    /// frame); three consecutive failures disable the path, as in
    /// Vulkan/GL.
    pub fn present_to_window(&mut self, width: u32, height: u32) -> bool {
        if !self.window_present_capable() {
            return false;
        }
        let (w, h) = (width.max(1), height.max(1));
        if (w, h) != (self.width.max(1), self.height.max(1)) {
            // The compositor resizes the backend before present; a
            // mismatch means size tracking diverged. Resize (which
            // also reconfigures the surface) rather than blitting
            // across different extents.
            if let Err(e) = self.resize(w, h) {
                bitras_core::bitras_warn!("[bitras/webgpu] present resize failed: {e}");
                return false;
            }
        }
        enum Outcome {
            Presented,
            Retry,
            Failed,
        }
        let outcome = {
            let (Some(surface), Some(blitter)) = (self.surface.as_ref(), self.blitter.as_ref())
            else {
                return false;
            };
            // One acquire per present. `Suboptimal` still presents
            // (the frame shows; `resize` reconfigures at exact size
            // on the next configure_surface).
            match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(st)
                | wgpu::CurrentSurfaceTexture::Suboptimal(st) => {
                    let view = st
                        .texture
                        .create_view(&wgpu::TextureViewDescriptor::default());
                    let mut encoder =
                        self.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("bitras-webgpu-present"),
                            });
                    blitter.copy(&self.device, &mut encoder, &self.view_t, &view);
                    self.queue.submit(Some(encoder.finish()));
                    self.queue.present(st);
                    Outcome::Presented
                }
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                    Outcome::Retry
                }
                wgpu::CurrentSurfaceTexture::Timeout
                | wgpu::CurrentSurfaceTexture::Occluded
                | wgpu::CurrentSurfaceTexture::Validation => Outcome::Failed,
            }
        };
        match outcome {
            Outcome::Presented => {
                self.wsi_failures = 0;
                true
            }
            Outcome::Retry => {
                if let (Some(surface), Some(config)) =
                    (self.surface.as_ref(), self.surface_config.as_ref())
                {
                    surface.configure(&self.device, config);
                }
                self.wsi_failures = self.wsi_failures.saturating_add(1);
                false
            }
            Outcome::Failed => {
                self.wsi_failures = self.wsi_failures.saturating_add(1);
                false
            }
        }
    }

    /// F-209: publish the frame whose synchronous readback was
    /// skipped for the present path (`&self` twin of Vulkan's
    /// `finish_pending`): copy `tex_t` into the readback buffer,
    /// wait it out, strip the padding. Returns the fresh pixels,
    /// or `None` when nothing is pending / the readback failed
    /// (callers then serve the last published frame).
    pub fn readback_now(&self) -> bool {
        if !self.readback_pending.get() {
            return false;
        }
        let (w, h) = (self.width.max(1), self.height.max(1));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("bitras-webgpu-readback"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.tex_t,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.row_pitch),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        self.readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        match rx.recv() {
            Ok(Ok(())) => {}
            _ => return false,
        }
        let Some(view) = self.readback.slice(..).get_mapped_range().ok() else {
            return false;
        };
        let px = strip_readback(&view, w as usize, h as usize, self.row_pitch as usize);
        drop(view);
        self.readback.unmap();
        *self.last_pixels.borrow_mut() = px;
        self.readback_pending.set(false);
        true
    }

    /// Clone of the last published frame (one copy for the `Vec<u8>` API).
    pub fn pixels_cloned(&self) -> Vec<u8> {
        self.last_pixels.borrow().clone()
    }
    /// Submit the finished frame; when a window surface is attached
    /// the frame presents directly and the synchronous readback is
    /// deferred (`readback_now`), otherwise copy + map now.
    pub(super) fn finish_present_or_readback(
        &mut self,
        mut encoder: wgpu::CommandEncoder,
        w: u32,
        h: u32,
    ) {
        if self.surface_present_active() {
            // F-209: a window surface is attached and this frame
            // presents directly; skip the synchronous readback (the
            // Vulkan F-158 frames-in-flight stance -- no CPU stall
            // waiting on the GPU). The frame is published on demand
            // by `readback_now` if a copy-path caller (failed-present
            // fallback, screenshot) needs the pixels.
            self.queue.submit(Some(encoder.finish()));
            self.readback_pending.set(true);
            return;
        }

        // Read the target back (padded rows) and strip the padding on CPU.
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.tex_t,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.row_pitch),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let _submit = self.queue.submit(Some(encoder.finish()));

        let (tx, rx) = std::sync::mpsc::channel();
        self.readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        if let Ok(Ok(())) = rx.recv() {
            let Ok(view) = self.readback.slice(..).get_mapped_range() else {
                return;
            };
            let px = super::strip_readback(&view, w as usize, h as usize, self.row_pitch as usize);
            drop(view);
            self.readback.unmap();
            *self.last_pixels.borrow_mut() = px;
            self.readback_pending.set(false);
        }
        // Mapping failure (e.g. device lost): previous pixels stand, no panic.
    }
}
