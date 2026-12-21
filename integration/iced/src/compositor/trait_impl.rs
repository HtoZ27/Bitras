//! `CompositorTrait` implementation for `BitrasCompositor`
//! (split from `compositor.rs`, WP-19 pure move).

use super::*;

impl CompositorTrait for BitrasCompositor {
    type Renderer = BitrasRenderer;
    type Surface = BitrasSurface;

    async fn new(
        settings: backend::Settings,
        display: impl compositor::Display + Clone,
        compatible_window: impl compositor::Window + Clone,
        shell: Shell,
    ) -> Result<Self, Error> {
        Self::with_backend(settings, display, compatible_window, shell, None).await
    }

    fn create_renderer(&self, settings: renderer::Settings) -> Self::Renderer {
        let mut renderer = BitrasRenderer::new();
        renderer.apply_settings(settings);
        renderer
    }

    fn create_surface(&mut self, window: impl compositor::Window + Clone) -> Self::Surface {
        // iced 0.15 creates the surface first and configures its dimensions
        // separately through `configure_surface`.
        let (width, height) = (0u32, 0u32);
        // D-03: no `expect` -- a softbuffer surface is only needed
        // for the copy present path. GPU-present surfaces (and any
        // display softbuffer cannot handle) proceed with `None`;
        // copy-present then fails as `SurfaceError::Lost` instead
        // of panicking the compositor.
        let softbuffer_window = match &self.context {
            Some(ctx) => match softbuffer::Surface::new(ctx, Box::new(window.clone()) as _) {
                Ok(s) => Some(s),
                Err(e) => {
                    bitras_core::bitras_warn!(
                        "[bitras] softbuffer surface unavailable ({e}); \
                         copy present disabled for this surface"
                    );
                    None
                }
            },
            None => None,
        };

        #[cfg(feature = "opengl")]
        let egl_window = self
            .gl_host
            .as_ref()
            .filter(|host| host.window_present_supported())
            .map(|host| {
                crate::opengl_context::EglWindow::new(
                    Rc::clone(host),
                    Box::new(window.clone()),
                    self.raw_display,
                )
            });

        // F-158: capture the native window handles for a Vulkan WSI
        // present. iced 0.15 creates the surface before it is
        // configured, so the attach itself happens in `configure_surface`
        // once the real dimensions are known. No-op for other backends.
        #[cfg(feature = "vulkan")]
        let vk_handles = native_window_handles(self.raw_display.as_ref(), &window);
        #[cfg(feature = "vulkan")]
        let vk_attached = false;

        // F-209: same deferred capture for the WebGPU window-surface
        // path; the attach happens in `configure_surface`.
        #[cfg(feature = "webgpu")]
        let wg_handles = native_window_handles(self.raw_display.as_ref(), &window);
        #[cfg(feature = "webgpu")]
        let wg_attached = false;

        let surface = BitrasSurface {
            window: softbuffer_window,
            #[cfg(feature = "opengl")]
            egl_window,
            #[cfg(feature = "vulkan")]
            vk_attached,
            #[cfg(feature = "vulkan")]
            vk_handles,
            #[cfg(feature = "webgpu")]
            wg_attached,
            #[cfg(feature = "webgpu")]
            wg_handles,
            #[cfg(any(feature = "vulkan", feature = "webgpu"))]
            liveness: Arc::new(SurfaceLiveness::new()),
            width,
            height,
            // Fresh surface: no previous frame, so the first present always
            // rasterizes (a shared damage state could skip it before).
            prev_size: None,
            prev_commands: None,
            damage_epoch_seen: damage_epoch(),
            surface_id: NEXT_SURFACE_ID.fetch_add(1, Ordering::Relaxed),
        };

        debug_assert_eq!((width, height), (0, 0));

        surface
    }

    fn configure_surface(&mut self, surface: &mut Self::Surface, width: u32, height: u32) {
        // F-158/F-209: the window owning the attached WSI surface may
        // have been dropped since the last call; detach before touching
        // the backend so a live window can take the slot.
        #[cfg(any(feature = "vulkan", feature = "webgpu"))]
        self.release_dead_wsi();
        if width == 0 || height == 0 {
            return; // preserve last valid size -- avoid NonZeroU32 panic
        }
        surface.width = width;
        surface.height = height;
        if self.backend.surface_size() != (width, height) {
            self.backend.resize(width, height);
            // The backend is shared by every surface; resizing discards
            // its framebuffer, so every surface's cached damage state
            // (not just this one) is stale.
            invalidate_damage();
        }
        resize_softbuffer(&mut surface.window, width, height);
        // F-158: the window handles were captured at surface creation
        // because iced 0.15 creates the surface before it is configured;
        // attach the Vulkan WSI surface now that the dimensions are
        // known (the swapchain is created against them).
        #[cfg(feature = "vulkan")]
        if !surface.vk_attached && vk_present_requested() && !self.backend.window_present_capable()
        {
            if let Some(handles) = surface.vk_handles.take() {
                // SAFETY: the handles were captured from this surface's
                // live window and iced keeps that window alive while the
                // surface exists; `release_dead_wsi` detaches if it is
                // dropped before the next call.
                surface.vk_attached = unsafe { self.backend.attach_window_surface(&handles) };
                if surface.vk_attached {
                    self.wsi_owner = Some(Arc::clone(&surface.liveness));
                }
            }
        }
        // F-209: deferred WebGPU window-surface attach, once the
        // dimensions are known (the surface is configured against
        // them), mirroring the Vulkan block above.
        #[cfg(feature = "webgpu")]
        if !surface.wg_attached && wg_present_requested() && !self.backend.window_present_capable()
        {
            if let Some(handles) = surface.wg_handles.take() {
                // SAFETY: as in the Vulkan block above.
                surface.wg_attached = unsafe { self.backend.attach_window_surface(&handles) };
                if surface.wg_attached {
                    self.wsi_owner = Some(Arc::clone(&surface.liveness));
                }
            }
        }
        // Reconfiguration may discard the backing pixels even at the same
        // size: force the next frame to rasterize fully.
        surface.prev_size = None;
        surface.prev_commands = None;
    }

    fn information(&self) -> Information {
        Information {
            adapter: self.backend.name().into(),
            backend: "BITRAS Render / softbuffer".into(),
        }
    }

    fn load_font(
        &mut self,
        font: std::borrow::Cow<'static, [u8]>,
    ) -> Result<(), iced_core::font::Error> {
        self.backend.load_font_data(font.as_ref());
        Ok(())
    }

    fn present(
        &mut self,
        renderer: &mut Self::Renderer,
        surface: &mut Self::Surface,
        viewport: &Viewport,
        background_color: Color,
        on_pre_present: impl FnOnce(),
    ) -> Result<(), SurfaceError> {
        // F-158/F-209: if the surface that owned the attached WSI
        // surface has been dropped, detach it now -- before any backend
        // call can present into the freed native window -- and fall back
        // to the copy path for this frame.
        #[cfg(any(feature = "vulkan", feature = "webgpu"))]
        self.release_dead_wsi();
        // Only the surface whose window owns the backend's single WSI
        // slot may drive direct present; another live surface whose
        // attach was skipped (or a former owner after a replacement)
        // must stay on the copy path.
        #[cfg(any(feature = "vulkan", feature = "webgpu"))]
        let owns_wsi = self
            .wsi_owner
            .as_ref()
            .is_some_and(|owner| Arc::ptr_eq(owner, &surface.liveness));
        let w = surface.width.max(1);
        let h = surface.height.max(1);
        let frame_bytes = checked_frame_bytes(w, h).ok_or(SurfaceError::Lost)?;

        let t0 = Instant::now();

        if self.backend.surface_size() != (w, h) {
            self.backend.resize(w, h);
            // Shared backend: resizing invalidates every surface's
            // previous framebuffer/damage assumptions.
            invalidate_damage();
        }
        // The shared framebuffer holds only one surface's pixels; when a
        // different surface takes it over, partial-damage rasterization
        // and identical-frame skipping are both unsafe for this surface.
        if self.backend_frame_owner != Some(surface.surface_id) {
            surface.prev_size = None;
            surface.prev_commands = None;
        }

        // G1: make sure the EGL context is current before drawing (the racing
        // window system could have unbound it between frames). Keep the host
        // reachable through a read so its lifetime anchors the context too.
        #[cfg(feature = "opengl")]
        if !self
            .gl_host
            .as_ref()
            .map(|host| host.reassert_current())
            .unwrap_or(true)
        {
            return Err(SurfaceError::Lost);
        }

        let t_build_start = Instant::now();
        let mut commands = render_graph::build(&renderer.scene);

        // HiDPI: the scene is built in logical coordinates while the surface
        // is physical (`configure_surface` receives physical_size from
        // iced_winit). Scale the command stream once here so every backend
        // rasterizes at device pixels instead of drawing the logical scene
        // into the top-left corner of a larger physical surface.
        scale_commands(&mut commands, viewport.scale_factor());

        if background_color.a > 0.0 {
            commands.insert(
                0,
                RenderCommand::fill_rect(
                    Rect::new(0.0, 0.0, w as f32, h as f32),
                    BitrasColor::rgba(
                        background_color.r,
                        background_color.g,
                        background_color.b,
                        background_color.a,
                    ),
                ),
            );
        }

        // D16: build is a real, measurable slice; it used to disappear into
        // the `total` wall number while `raster_us` only covered execute.
        let build_us = t_build_start.elapsed().as_micros() as u64;

        // R3/G11: damage tracking -- when the command list and surface size are
        // unchanged since the previous frame, the framebuffer already holds the
        // exact pixels. iced is event-driven, so identical frames are ones
        // repainted purely by cursor-blink/clock churn.
        //
        // BLACK-FRAME FIX: an identical frame must not touch the window buffer
        // at all -- no buffer_mut, no copy, no present. The old code fetched a
        // (potentially fresh, zeroed) softbuffer every frame and presented it
        // even when nothing was drawn into it, relying on "softbuffer retains
        // the buffer contents across presents". That retention is not
        // guaranteed: on KWin layer-shell + Software the surface visibly
        // alternated between content and pure black. Keeping the last
        // presented frame on screen is the only correct zero-cost present, and
        // any resize forces a full redraw anyway (size is part of `identical`).
        // Allow external callers to force a full redraw after the window's
        // backing pixels were discarded (X11 unmap/map, explicit re-present).
        let cur_epoch = damage_epoch();
        if surface.damage_epoch_seen != cur_epoch {
            surface.damage_epoch_seen = cur_epoch;
            surface.prev_size = None;
            surface.prev_commands = None;
        }
        let size = (w, h);
        let identical = frames_identical(
            surface.prev_size,
            surface.prev_commands.as_deref(),
            size,
            &commands,
        );
        // F-028 partial damage: computed against the previous stream
        // before prev_size/prev_commands advance below.
        let damage: Option<Vec<Rect>> = if identical || surface.prev_size != Some(size) {
            None
        } else {
            surface
                .prev_commands
                .as_deref()
                .and_then(|prev| damage_rects(prev, &commands, size))
        };
        surface.prev_size = Some(size);
        let n_commands = commands.len();

        let t1 = Instant::now();

        let mut use_damage = false;
        let timing = if identical {
            self.skipped_frames += 1;
            FrameTiming::default()
        } else {
            // F-028: backends that honor partial damage keep the previous
            // framebuffer and clip rasterization to the damage rects.
            // Others begin a normal full frame (begin_frame_damage's
            // default), so pixels stay correct either way.
            use_damage = match &damage {
                Some(rects) => self
                    .backend
                    .begin_frame_damage_with_background(rects, background_color.a < 1.0),
                None => {
                    // An opaque background fill is inserted as the first
                    // command and covers the whole surface, so the
                    // backend's clear is redundant. Skipping it saves a
                    // full-surface pass on large windows.
                    if background_color.a >= 1.0 {
                        self.backend.begin_frame_opaque();
                    } else {
                        self.backend.begin_frame();
                    }
                    false
                }
            };
            self.backend.execute(&commands);
            self.backend.end_frame();
            let timing = self.backend.take_frame_timing();
            self.backend_frame_owner = Some(surface.surface_id);
            timing
        };

        let t2 = Instant::now();

        // D16: teardown is not present cost; snapshot the scene before it is
        // cleared so screenshot replay still sees this frame.
        let scene_nodes = renderer.scene.len();
        renderer.scene.clear();

        // F-151: present. The GPU path (EGL window surface) blits the frame
        // FBO and swaps without a GPU->CPU readback. The softbuffer path is
        // both the pre-F-151 behaviour and the automatic fallback whenever
        // EGL is absent, unsupported, disabled after repeated failures, or
        // fails mid-frame. A skipped frame touches neither path.
        let mut pre_present = Some(on_pre_present);
        let mut present_path = if identical { "skipped" } else { "copy" };
        let mut readback_us = 0u64;
        let mut present_us = 0u64;
        let mut pixels_copied = 0usize;

        if !identical {
            #[cfg(feature = "opengl")]
            let mut gpu_presented = false;
            #[cfg(not(feature = "opengl"))]
            let gpu_presented = false;

            #[cfg(feature = "opengl")]
            if gpu_present_requested() {
                if let Some(egl_window) = surface.egl_window.as_mut() {
                    if !egl_window.disabled() {
                        let t_gpu = Instant::now();
                        if egl_window.make_current(w, h) {
                            if self.backend.blit_to_default_framebuffer(w, h) {
                                // iced_winit passes `window.raw.pre_present_notify()`
                                // here; it must run right before the swap (Wayland
                                // frame callbacks). Reference: iced_tiny_skia
                                // window/compositor.rs.
                                if let Some(notify) = pre_present.take() {
                                    notify();
                                }
                                if egl_window.swap() {
                                    gpu_presented = true;
                                    present_us = t_gpu.elapsed().as_micros() as u64;
                                } else {
                                    egl_window.note_failure();
                                }
                            } else {
                                egl_window.note_failure();
                            }
                        } else {
                            egl_window.note_failure();
                        }
                    }
                }
            }

            // F-158: Vulkan WSI present (backend-owned swapchain).
            // Runs the pre-present notify immediately before
            // queue_present, mirroring the EGL ordering above.
            #[cfg(feature = "vulkan")]
            let mut vk_presented = false;
            #[cfg(not(feature = "vulkan"))]
            let vk_presented = false;
            #[cfg(feature = "vulkan")]
            if !gpu_presented
                && owns_wsi
                && surface.vk_attached
                && vk_present_requested()
                && self.backend.window_present_capable()
            {
                let t_gpu = Instant::now();
                if let Some(notify) = pre_present.take() {
                    notify();
                }
                if self.backend.present_to_window(w, h) {
                    vk_presented = true;
                    present_us = t_gpu.elapsed().as_micros() as u64;
                }
            }

            // F-209: WebGPU window-surface present (backend-owned
            // surface + blitter; no synchronous readback).
            #[cfg(feature = "webgpu")]
            let mut wg_presented = false;
            #[cfg(not(feature = "webgpu"))]
            let wg_presented = false;
            #[cfg(feature = "webgpu")]
            if !gpu_presented
                && !vk_presented
                && owns_wsi
                && surface.wg_attached
                && wg_present_requested()
                && self.backend.window_present_capable()
            {
                let t_gpu = Instant::now();
                if let Some(notify) = pre_present.take() {
                    notify();
                }
                if self.backend.present_to_window(w, h) {
                    wg_presented = true;
                    present_us = t_gpu.elapsed().as_micros() as u64;
                }
            }

            if gpu_presented {
                present_path = "egl";
            } else if vk_presented {
                present_path = "vulkan";
            } else if wg_presented {
                present_path = "webgpu";
            } else {
                // An aborted/failed EGL attempt may have unbound the context
                // (note_failure destroys the window surface with make_current
                // None). The copy path reads GL pixels, so restore the
                // pbuffer context before it runs; otherwise the frame would
                // read with no current context.
                #[cfg(feature = "opengl")]
                if surface.egl_window.is_some() {
                    if let Some(host) = &self.gl_host {
                        let _ = host.reassert_current();
                    }
                }
                // No softbuffer backing (GPU-present backend, or
                // allocation failed at surface creation): report
                // Lost rather than panicking (D-03).
                let window = surface.window.as_mut().ok_or(SurfaceError::Lost)?;
                let mut buffer = window.buffer_mut().map_err(|_| SurfaceError::Lost)?;
                let t_copy = Instant::now();
                {
                    let dst: &mut [u8] = bytemuck::cast_slice_mut(buffer.as_mut());
                    // F-028: a damage frame only needs the damaged regions read
                    // back; everything else already matches the window buffer.
                    let copied = if use_damage {
                        match &damage {
                            Some(rects) => rects
                                .iter()
                                .all(|r| self.backend.copy_framebuffer_bgra_region(dst, w, h, *r)),
                            None => false,
                        }
                    } else {
                        self.backend.copy_framebuffer_bgra(dst)
                    };
                    if !copied {
                        return Err(SurfaceError::Lost);
                    }
                }
                readback_us = t_copy.elapsed().as_micros() as u64;
                pixels_copied = frame_bytes;

                // Present only freshly-drawn content. Presenting an untouched
                // buffer is what produced the intermittent all-black frames.
                if let Some(notify) = pre_present.take() {
                    notify();
                }
                let t_present = Instant::now();
                buffer.present().map_err(|_| SurfaceError::Lost)?;
                present_us = t_present.elapsed().as_micros() as u64;
            }
        }

        self.frame_count += 1;
        let frame = self.frame_count;

        if !identical {
            // Keep the last presented stream for the async screenshot path
            // (the scene is cleared above, before any screenshot can run).
            let shared = Arc::new(commands);
            self.last_commands = Some(Arc::clone(&shared));
            surface.prev_commands = Some(shared);
        }

        // F-037: feed the adaptive controller the measured raster cost
        // of non-skipped frames (identical frames carry no new cost).
        let quality = if identical {
            self.adaptive.level()
        } else {
            self.adaptive.push(
                timing.rect_us
                    + timing.border_us
                    + timing.text_shape_us
                    + timing.swash_us
                    + timing.blit_us,
            );
            self.adaptive.level()
        };

        let stats = CompositorFrameStats {
            scene_nodes,
            commands: n_commands,
            build_us,
            raster_us: t2.duration_since(t1).as_micros() as u64,
            readback_us,
            present_us,
            width: w,
            height: h,
            pixels_copied,
            rect_us: timing.rect_us,
            border_us: timing.border_us,
            text_shape_us: timing.text_shape_us,
            swash_us: timing.swash_us,
            blit_us: timing.blit_us,
            glyph_count: timing.glyph_count,
            swash_calls: timing.swash_calls,
            unique_cache_keys: timing.unique_cache_keys,
            clip_commands: timing.clip_commands,
            cache_hits: timing.cache_hits,
            cache_misses: timing.cache_misses,
            glyph_cache_entries: timing.glyph_cache_entries,
            dropped_images: timing.dropped_images,
            glyph_misses: timing.glyph_misses,
            registrations: timing.registrations,
            store_evictions: timing.store_evictions,
            skipped: identical,
            present_path,
            quality,
        };
        self.last_stats = Some(stats.clone());

        // Save screenshot if requested (from API or CLI env var)
        let screenshot_path = self
            .pending_screenshot
            .take()
            .or_else(|| std::env::var("BITRAS_SCREENSHOT").ok().map(PathBuf::from));
        if let Some(path) = screenshot_path {
            std::env::remove_var("BITRAS_SCREENSHOT");
            // Latest attempt wins: reset so a failed write cannot
            // inherit an earlier success.
            self.screenshot_written = false;

            if let Some(png) = self.backend.encode_frame_png() {
                // D3: screenshot was explicitly requested -- a silent drop
                // here would masquerade as success. Cold path: logs at most
                // once per screenshot request, never per frame.
                match std::fs::write(&path, &png) {
                    Ok(()) => self.screenshot_written = true,
                    Err(e) => bitras_core::bitras_error!(
                        "[bitras] screenshot write failed {}: {e}",
                        path.display()
                    ),
                }
                let meta = format!(
                    r#"{{"width":{},"height":{},"layout":"{}","layout_source":"{}","frame":{},"nodes":{},"commands":{},"raster_us":{},"cache_entries":{},"cache_hits":{},"cache_misses":{}}}"#,
                    stats.width,
                    stats.height,
                    self.layout_meta.name,
                    self.layout_meta.source,
                    frame,
                    stats.scene_nodes,
                    stats.commands,
                    stats.raster_us,
                    stats.glyph_cache_entries,
                    stats.cache_hits,
                    stats.cache_misses,
                );
                if let Err(e) = std::fs::write(path.with_extension("json"), &meta) {
                    bitras_core::bitras_error!("[bitras] screenshot meta write failed: {e}");
                }
            }
        }

        if frame == 1 || frame.is_multiple_of(60) || frame <= 5 || prof_all_frames() {
            // D16: wall time from the top of `present`. Every slice we do not
            // attribute (resize, EGL re-assert, damage check, buffer
            // acquisition, teardown, stats, screenshot encode/write) still
            // lands in `other` instead of silently disappearing from the
            // breakdown.
            let total = t0.elapsed().as_micros() as u64;
            let other = total.saturating_sub(
                stats.build_us + stats.raster_us + stats.readback_us + stats.present_us,
            );
            // Epoch-ms so latency marks in the host app ([t] lines from its
            // timing module) correlate with this frame log.
            let wall_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            eprintln!(
                "[prof] frame={frame} wall={wall_ms}ms nodes={nodes} cmds={cmds}                  rect={r}µs border={b}µs t_shape={ts}µs                  swash={swa}µs blit={bl}µs glyphs={gly} unique={uniq} swash_calls={sc}                  hits={h} misses={m} entries={ent} dropped_img={di} glyph_miss={gm}                  clips={clips} build={build}µs raster={raster}µs readback={rb}µs present={present}µs path={path} other={other}µs total={total}µs skip={skip} skip_total={st} size={sw}x{sh}",
                nodes = stats.scene_nodes,
                cmds = stats.commands,
                r = stats.rect_us,
                b = stats.border_us,
                ts = stats.text_shape_us,
                swa = stats.swash_us,
                bl = stats.blit_us,
                gly = stats.glyph_count,
                uniq = stats.unique_cache_keys,
                sc = stats.swash_calls,
                h = stats.cache_hits,
                m = stats.cache_misses,
                ent = stats.glyph_cache_entries,
                di = stats.dropped_images,
                gm = stats.glyph_misses,
                clips = stats.clip_commands,
                build = stats.build_us,
                raster = stats.raster_us,
                rb = stats.readback_us,
                present = stats.present_us,
                path = stats.present_path,
                other = other,
                sw = stats.width,
                sh = stats.height,
                skip = stats.skipped,
                st = self.skipped_frames,
            );
        }

        // Auto-exit in screenshot mode after requested frame count.
        // F-150 audit: `pending_exit` is set only from the
        // BITRAS_SCREENSHOT env var at compositor creation (opt-in
        // CLI screenshot mode), never by library API alone. Flush
        // stdio first, and report failure honestly: a screenshot
        // that failed to write exits 1 instead of masquerading as
        // success.
        if let Some(limit) = self.pending_exit {
            if frame >= limit {
                use std::io::Write as _;
                let _ = std::io::stdout().flush();
                let _ = std::io::stderr().flush();
                std::process::exit(if self.screenshot_written { 0 } else { 1 });
            }
        }

        Ok(())
    }

    fn screenshot(
        &mut self,
        renderer: &mut Self::Renderer,
        viewport: &Viewport,
        background_color: Color,
    ) -> Vec<u8> {
        match self.try_screenshot(renderer, viewport, background_color) {
            Ok(rgba) => rgba,
            Err(error) => {
                bitras_core::bitras_error!("[bitras] screenshot failed: {error}");
                Vec::new()
            }
        }
    }
}

/// Pure frame-equality gate for the damage tracker (R3/G11) and the
/// black-frame guard: a frame may only skip its buffer present when both the
/// surface size and the full command list match the previous frame. The test
/// module pins this contract -- weakening it reintroduces stale presents.
#[cfg(test)]
mod damage_tests {
    use super::*;

    fn rect_cmd(x: f32, y: f32, w: f32, h: f32, r: f32) -> RenderCommand {
        RenderCommand::fill_rect(Rect::new(x, y, w, h), BitrasColor::rgba(r, 0.0, 0.0, 1.0))
    }

    /// Review fix (R-003): the DrawShadow damage bound must sanitize
    /// `blur_radius` like its batcher twin -- a negative radius shrank
    /// the bound below the painted rect, and NaN/Inf poisoned it.
    #[test]
    fn damage_shadow_nonfinite_blur_stays_bounded() {
        use bitras_core::scene::{MaskStyle, Shadow};
        let shadow_cmd = |blur: f32| {
            RenderCommand::draw_shadow(
                Rect::new(10.0, 10.0, 20.0, 20.0),
                Shadow {
                    color: BitrasColor::rgba(0.0, 0.0, 0.0, 1.0),
                    offset: (0.0, 0.0),
                    blur_radius: blur,
                    style: MaskStyle::Normal,
                },
            )
        };
        for blur in [-5.0f32, f32::NAN, f32::INFINITY] {
            let prev = vec![shadow_cmd(0.0)];
            let cur = vec![shadow_cmd(blur)];
            let dmg = damage_rects(&prev, &cur, (100, 100))
                .unwrap_or_else(|| panic!("blur={blur}: damage must stay rect-bounded"));
            let r = dmg[0];
            assert!(
                r.x <= 10.0
                    && r.y <= 10.0
                    && r.x + r.width >= 30.0
                    && r.y + r.height >= 30.0
                    && r.x.is_finite()
                    && r.width.is_finite(),
                "blur={blur}: rect must cover the shadow and stay finite: {r:?}"
            );
        }
    }

    #[test]
    fn damage_single_rect_change_covers_old_and_new() {
        let prev = vec![rect_cmd(10.0, 10.0, 20.0, 20.0, 1.0)];
        let cur = vec![rect_cmd(10.0, 10.0, 20.0, 20.0, 0.5)];
        let dmg = damage_rects(&prev, &cur, (100, 100)).expect("damage");
        assert_eq!(dmg.len(), 1);
        let r = dmg[0];
        assert!(
            r.x <= 10.0 && r.y <= 10.0 && r.x + r.width >= 30.0 && r.y + r.height >= 30.0,
            "covers the rect: {r:?}"
        );
    }

    #[test]
    fn damage_moved_rect_unions_both_positions() {
        let prev = vec![rect_cmd(0.0, 0.0, 10.0, 10.0, 1.0)];
        let cur = vec![rect_cmd(80.0, 80.0, 10.0, 10.0, 1.0)];
        let dmg = damage_rects(&prev, &cur, (100, 100)).expect("damage");
        assert_eq!(
            dmg.len(),
            2,
            "old and new positions are separate rects: {dmg:?}"
        );
    }

    #[test]
    fn damage_two_changes_far_apart_stay_small() {
        // Fill changes at both ends with unchanged commands between:
        // only the changed bounds may enter the damage set (the old
        // span-union covered everything between them).
        let prev = vec![
            rect_cmd(0.0, 0.0, 20.0, 20.0, 1.0),
            rect_cmd(40.0, 0.0, 20.0, 20.0, 1.0),
            rect_cmd(80.0, 0.0, 20.0, 20.0, 1.0),
            rect_cmd(120.0, 0.0, 20.0, 20.0, 0.0),
        ];
        let mut cur = prev.clone();
        cur[0] = rect_cmd(0.0, 0.0, 20.0, 20.0, 0.0);
        cur[3] = rect_cmd(120.0, 0.0, 20.0, 20.0, 1.0);
        let dmg = damage_rects(&prev, &cur, (200, 100)).expect("damage");
        assert_eq!(
            dmg.len(),
            2,
            "two changed rects = two damage rects: {dmg:?}"
        );
        let covers = |x: f32, y: f32| {
            dmg.iter()
                .any(|r| x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height)
        };
        assert!(
            covers(10.0, 10.0) && covers(130.0, 10.0),
            "covers both changes"
        );
        assert!(
            !covers(50.0, 10.0) && !covers(90.0, 10.0),
            "unchanged middle stays out: {dmg:?}"
        );
    }

    #[test]
    fn damage_insertion_only_covers_inserted() {
        let prev = vec![
            rect_cmd(0.0, 0.0, 20.0, 20.0, 1.0),
            rect_cmd(100.0, 0.0, 20.0, 20.0, 1.0),
        ];
        let cur = vec![
            rect_cmd(0.0, 0.0, 20.0, 20.0, 1.0),
            rect_cmd(50.0, 0.0, 20.0, 20.0, 0.5),
            rect_cmd(100.0, 0.0, 20.0, 20.0, 1.0),
        ];
        let dmg = damage_rects(&prev, &cur, (200, 100)).expect("damage");
        assert_eq!(dmg.len(), 1, "only the inserted rect: {dmg:?}");
        assert!(dmg[0].x <= 50.0 && dmg[0].x + dmg[0].width >= 70.0);
    }

    #[test]
    fn damage_transform_change_falls_back_to_span() {
        let ident = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let mut shifted = ident;
        shifted[12] = 50.0; // column-major tx
        let prev = vec![
            RenderCommand::PushTransform { matrix: ident },
            rect_cmd(10.0, 10.0, 20.0, 20.0, 1.0),
            RenderCommand::PopTransform,
        ];
        let cur = vec![
            RenderCommand::PushTransform { matrix: shifted },
            rect_cmd(10.0, 10.0, 20.0, 20.0, 1.0),
            RenderCommand::PopTransform,
        ];
        // The rect itself is identical, only its effective transform
        // changed: the fallback span scan collects no paint bounds
        // (the push is Skip), so damage degrades to a full redraw.
        assert!(
            damage_rects(&prev, &cur, (200, 100)).is_none(),
            "transform-only change with identical following paint degrades to full redraw"
        );

        // When the paint also changes, the fallback span union covers
        // both the old and new transformed positions.
        let mut cur2 = cur.clone();
        cur2[1] = rect_cmd(10.0, 10.0, 20.0, 20.0, 0.0);
        let dmg = damage_rects(&prev, &cur2, (200, 100)).expect("damage");
        let covers = |x: f32, y: f32| {
            dmg.iter()
                .any(|r| x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height)
        };
        assert!(
            covers(15.0, 15.0) && covers(65.0, 15.0),
            "fallback span union covers old and new transformed rects: {dmg:?}"
        );
    }

    #[test]
    fn damage_identical_is_none() {
        let cmds = vec![rect_cmd(0.0, 0.0, 10.0, 10.0, 1.0)];
        assert!(damage_rects(&cmds, &cmds, (100, 100)).is_none());
    }

    /// End-to-end: the real `damage_rects` over a full scene toggle
    /// (one label text changes) yields a single small rect, and a
    /// software damage frame confined to it reproduces the full
    /// redraw within AA tolerance (+/-1..2 on edge pixels).
    #[cfg(feature = "software")]
    #[test]
    fn damage_real_rects_end_to_end() {
        use bitras_core::backend::RenderBackend;
        use bitras_core::scene::{
            Fill, Material, Node, NodeKind, RectNode, TextAlign, TextNode, VerticalAlign,
        };
        let (w, h) = (1024u32, 768u32);
        let build = |variant: bool| -> Vec<RenderCommand> {
            let mut scene = bitras_core::scene::Scene::new();
            let cols = 9usize;
            for i in 0..55usize {
                let (cx, cy) = (i % cols, i / cols);
                let rect = Rect::new(
                    16.0 + cx as f32 * 110.0,
                    16.0 + cy as f32 * 100.0,
                    100.0,
                    88.0,
                );
                let fill_c = if variant && i == 27 {
                    BitrasColor::rgba(0.85, 0.25, 0.2, 1.0)
                } else {
                    BitrasColor::rgba(0.16, 0.17, 0.20, 1.0)
                };
                scene.nodes.push(Node {
                    transform: None,
                    opacity: 1.0,
                    clip: None,
                    clip_path: None,
                    mask_filter: None,
                    kind: NodeKind::Rect(RectNode {
                        rect,
                        border_radius: [8.0; 4],
                        border_width: 1.0,
                        border_color: BitrasColor::rgba(0.4, 0.42, 0.48, 1.0),
                        material: Material::Solid,
                        fill: Fill::Color(fill_c),
                        shadow: None,
                    }),
                });
            }
            for i in 0..55usize {
                let (cx, cy) = (i % cols, i / cols);
                let rect = Rect::new(
                    16.0 + cx as f32 * 110.0,
                    16.0 + cy as f32 * 100.0,
                    100.0,
                    88.0,
                );
                scene.nodes.push(Node {
                    transform: None,
                    opacity: 1.0,
                    clip: None,
                    clip_path: None,
                    mask_filter: None,
                    kind: NodeKind::Text(TextNode {
                        rect,
                        text: if variant && i == 27 {
                            "X".to_string()
                        } else {
                            format!("{i}")
                        },
                        font: Default::default(),
                        font_size: 20.0,
                        color: BitrasColor::rgba(0.92, 0.92, 0.94, 1.0),
                        horizontal_align: TextAlign::Center,
                        vertical_align: VerticalAlign::Center,
                        direction: Default::default(),
                        ..TextNode::default()
                    }),
                });
            }
            let mut cmds = render_graph::build(&scene);
            cmds.insert(
                0,
                RenderCommand::fill_rect(
                    Rect::new(0.0, 0.0, w as f32, h as f32),
                    BitrasColor::rgba(0.08, 0.08, 0.10, 1.0),
                ),
            );
            cmds
        };
        let cmds = [build(false), build(true)];
        let rects = damage_rects(&cmds[0], &cmds[1], (w, h)).expect("damage rects");
        assert!(
            rects.len() <= 2,
            "fill+label change on one key stays one/two small rects: {rects:?}"
        );
        let r = rects[0];
        let area_frac = (r.width * r.height) / (w as f32 * h as f32);
        assert!(
            area_frac < 0.05,
            "damage rect stays small ({area_frac:.3} of surface): {r:?}"
        );
        // Key 27 center (16,316,100,88) must be inside the rect.
        assert!(
            r.x <= 66.0 && r.y <= 360.0 && r.x + r.width >= 66.0 && r.y + r.height >= 360.0,
            "rect covers changed key: {r:?}"
        );

        let mut backend = SoftwareBackend::new(w, h).expect("backend");
        let buflen = (w * h * 4) as usize;
        let mut dst = vec![0u8; buflen];
        let mut dst_ref = vec![0u8; buflen];
        backend.begin_frame_opaque();
        backend.execute(&cmds[0]);
        backend.end_frame();
        backend.copy_framebuffer_bgra(&mut dst);

        backend.begin_frame_damage_with_background(&rects, false);
        backend.execute(&cmds[1]);
        backend.end_frame();
        for r in &rects {
            backend.copy_framebuffer_bgra_region(&mut dst, w, h, *r);
        }

        backend.begin_frame_opaque();
        backend.execute(&cmds[1]);
        backend.end_frame();
        backend.copy_framebuffer_bgra(&mut dst_ref);

        let mut diffs = 0usize;
        let mut max_abs = 0i32;
        for (a, b) in dst.iter().zip(dst_ref.iter()) {
            if a != b {
                diffs += 1;
                max_abs = max_abs.max((*a as i32 - *b as i32).abs());
            }
        }
        assert!(
            diffs <= 500 && max_abs <= 2,
            "damage frame must reproduce full redraw within AA tolerance: diffs={diffs} max_abs={max_abs}"
        );
    }

    #[test]
    fn damage_glass_expands_by_blur_footprint() {
        let prev = vec![RenderCommand::DrawGlass {
            rect: Rect::new(40.0, 40.0, 20.0, 20.0),
            blur_radius: 4.0,
            tint: BitrasColor::rgba(1.0, 1.0, 1.0, 0.5),
            border_radius: [0.0; 4],
        }];
        let cur = vec![RenderCommand::DrawGlass {
            rect: Rect::new(40.0, 40.0, 20.0, 20.0),
            blur_radius: 4.0,
            tint: BitrasColor::rgba(0.0, 1.0, 1.0, 0.5),
            border_radius: [0.0; 4],
        }];
        let dmg = damage_rects(&prev, &cur, (200, 200)).expect("damage");
        let r = dmg[0];
        assert!(
            r.x < 40.0 - 20.0 && r.width > 20.0 + 40.0,
            "blur footprint expands the rect well past its bounds: {r:?}"
        );
    }

    #[test]
    fn damage_full_surface_change_degrades_to_none() {
        let prev = vec![rect_cmd(0.0, 0.0, 100.0, 100.0, 1.0)];
        let cur = vec![rect_cmd(0.0, 0.0, 100.0, 100.0, 0.0)];
        assert!(
            damage_rects(&prev, &cur, (100, 100)).is_none(),
            "whole-surface damage is a full redraw"
        );
    }
}
