//! F-158 end-to-end Wayland gate for the Vulkan WSI present path.
//!
//! Twin of `egl_present_wayland`: creates a real
//! `wl_surface`/xdg_toplevel through winit, hands it to
//! [`BitrasCompositor`] with the Vulkan backend, and presents several
//! frames through a VK_KHR_wayland_surface swapchain. The compositor's
//! own stats prove the GPU path ran with zero readback.
//!
//! ```text
//! WAYLAND_DISPLAY=wayland-egl-gate \
//!   cargo run -p bitras-iced --features vulkan --example vulkan_present_wayland
//!
//! WSI is the default; `BITRAS_VULKAN_PRESENT=0` exercises the copy path.
//! ```
//!
//! Exit codes: 0 = gate passed, 1 = gate failed, 2 = compositor init failed,
//! 3 = host cannot create a Vulkan WSI surface (record, do not pass).

use std::sync::Arc;
use std::time::Duration;

use iced_core::backend::Settings;
use iced_core::renderer::{Scale, Settings as RendererSettings};
use iced_core::{Color, Size};
use iced_graphics::compositor::Compositor;
use iced_graphics::{Shell, Viewport};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window as WinitWindow, WindowId};

use bitras_iced::{BitrasCompositor, BitrasRenderer, BitrasSurface, CompositorFrameStats};

#[derive(Clone)]
struct HandleWindow(Arc<WinitWindow>);

impl std::fmt::Debug for HandleWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HandleWindow")
    }
}

impl HasWindowHandle for HandleWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the raw handle is copied out of winit's live window; the Arc
        // keeps that window (and its wl_surface) alive for the handle's whole
        // borrow, which the compositor holds through the wrapper.
        Ok(unsafe { WindowHandle::borrow_raw(self.0.window_handle()?.as_raw()) })
    }
}

impl HasDisplayHandle for HandleWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: the wl_display outlives the winit window and the compositor.
        Ok(unsafe { DisplayHandle::borrow_raw(self.0.display_handle()?.as_raw()) })
    }
}

struct Gate {
    expect_vk: bool,
    window: Option<Arc<WinitWindow>>,
    compositor: Option<BitrasCompositor>,
    renderer: Option<BitrasRenderer>,
    surface: Option<BitrasSurface>,
    size: (u32, u32),
    step: u8,
    exit_code: i32,
    finished: bool,
}

impl Gate {
    fn new(expect_vk: bool) -> Self {
        Self {
            expect_vk,
            window: None,
            compositor: None,
            renderer: None,
            surface: None,
            size: (0, 0),
            step: 0,
            exit_code: 0,
            finished: false,
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, message: impl Into<String>) {
        eprintln!("FAIL: {}", message.into());
        self.finished = true;
        self.exit_code = 1;
        event_loop.exit();
    }

    fn present(&mut self, color: Color) -> Result<CompositorFrameStats, String> {
        let window = self.window.clone().ok_or("no window")?;
        let compositor = self.compositor.as_mut().ok_or("no compositor")?;
        let renderer = self.renderer.as_mut().ok_or("no renderer")?;
        let surface = self.surface.as_mut().ok_or("no surface")?;

        let physical = window.inner_size();
        let (w, h) = (physical.width.max(1), physical.height.max(1));
        if self.size != (w, h) {
            compositor.configure_surface(surface, w, h);
            self.size = (w, h);
        }

        let viewport = Viewport::with_physical_size(Size::new(w, h), Scale::default());
        compositor
            .present(renderer, surface, &viewport, color, || {
                window.pre_present_notify();
            })
            .map_err(|e| format!("present failed: {e:?}"))?;
        compositor
            .last_frame_stats()
            .cloned()
            .ok_or_else(|| "present did not record stats".to_string())
    }
}

fn check_stats(
    what: &str,
    stats: &CompositorFrameStats,
    expect_vk: bool,
    allow_skipped: bool,
) -> Result<(), String> {
    let expected = if expect_vk { "vulkan" } else { "copy" };
    let ok = stats.present_path == expected || (allow_skipped && stats.present_path == "skipped");
    if !ok {
        return Err(format!(
            "{what}: expected present_path \"{expected}\" (or skipped), got \"{}\"",
            stats.present_path
        ));
    }
    if stats.present_path == "vulkan" && (stats.readback_us != 0 || stats.pixels_copied != 0) {
        return Err(format!(
            "{what}: Vulkan present did readback={}µs pixels={} (both must be 0)",
            stats.readback_us, stats.pixels_copied
        ));
    }
    println!(
        "PASS {what}: path={} readback={}µs present={}µs size={}x{}",
        stats.present_path, stats.readback_us, stats.present_us, stats.width, stats.height
    );
    Ok(())
}

impl ApplicationHandler for Gate {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let window = Arc::new(
            event_loop
                .create_window(
                    WinitWindow::default_attributes()
                        .with_title("bitras wayland Vulkan gate")
                        .with_inner_size(winit::dpi::LogicalSize::new(480u32, 320u32))
                        .with_visible(true),
                )
                .expect("create winit window"),
        );
        self.window = Some(Arc::clone(&window));

        let handle = HandleWindow(Arc::clone(&window));
        let settings = Settings {
            vsync: true,
            ..Settings::default()
        };
        let mut compositor = match pollster::block_on(BitrasCompositor::with_backend(
            settings,
            handle.clone(),
            handle,
            Shell::headless(),
            Some("vulkan"),
        )) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("FAIL: compositor init: {e}");
                self.exit_code = 2;
                event_loop.exit();
                return;
            }
        };

        // WSI capability is established by configure_surface's attach
        // below; checked there (exit 3 = unsupported host).
        println!(
            "harness: adapter = {}, expecting path = \"{}\"",
            compositor.information().adapter,
            if self.expect_vk { "vulkan" } else { "copy" }
        );

        let physical = window.inner_size();
        let (w, h) = (physical.width.max(1), physical.height.max(1));
        self.renderer = Some(compositor.create_renderer(RendererSettings::default()));
        let mut surface = compositor.create_surface(HandleWindow(Arc::clone(&window)));
        compositor.configure_surface(&mut surface, w, h);
        self.surface = Some(surface);
        self.size = (w, h);
        self.compositor = Some(compositor);
        if self.expect_vk
            && !self
                .compositor
                .as_ref()
                .is_some_and(|c| c.gpu_present_capable())
        {
            eprintln!(
                "SKIP: Vulkan WSI surface cannot be created for this Wayland \
                 surface; only the copy fallback would run"
            );
            self.exit_code = 3;
            event_loop.exit();
            return;
        }
        window.request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                println!("window closed");
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let (Some(compositor), Some(surface)) =
                    (self.compositor.as_mut(), self.surface.as_mut())
                {
                    if size.width > 0 && size.height > 0 {
                        compositor.configure_surface(surface, size.width, size.height);
                        self.size = (size.width, size.height);
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                if self.compositor.is_none() {
                    return;
                }
                let orange = Color::from_rgba(1.0, 0.25, 0.0, 1.0);
                let green = Color::from_rgba(0.0, 0.6, 0.2, 1.0);
                let blue = Color::from_rgba(0.0, 0.2, 0.8, 1.0);
                let yellow = Color::from_rgba(0.9, 0.9, 0.0, 1.0);

                // Optional per-frame delay so a test driver (QEMU guest
                // scripts, swaymsg) can manipulate the window between frames.
                let step_delay = std::env::var("BITRAS_GATE_STEP_DELAY_MS")
                    .ok()
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0)
                    .min(10_000);
                if step_delay > 0 {
                    std::thread::sleep(Duration::from_millis(step_delay));
                }

                let step = self.step;
                self.step += 1;
                let stats = match self.present(match step {
                    0 | 1 => orange,
                    2 => green,
                    3 | 4 => blue,
                    _ => yellow,
                }) {
                    Ok(s) => s,
                    Err(e) => return self.fail(event_loop, e),
                };

                match step {
                    0 => {
                        if let Err(e) = check_stats("frame 1", &stats, self.expect_vk, false) {
                            return self.fail(event_loop, e);
                        }
                    }
                    1 => {
                        if let Err(e) =
                            check_stats("frame 2 (repeat)", &stats, self.expect_vk, true)
                        {
                            return self.fail(event_loop, e);
                        }
                    }
                    2 => {
                        if let Err(e) = check_stats("frame 3", &stats, self.expect_vk, false) {
                            return self.fail(event_loop, e);
                        }
                        if let Some(window) = &self.window {
                            println!("REQUEST: resize window to 320x240");
                            let _ = window
                                .request_inner_size(winit::dpi::LogicalSize::new(320u32, 240u32));
                        }
                    }
                    3 => {
                        if let Err(e) =
                            check_stats("frame 4 (resize)", &stats, self.expect_vk, false)
                        {
                            return self.fail(event_loop, e);
                        }
                        if (stats.width, stats.height) == (320, 240) {
                            println!("PASS: Wayland resize kept the Vulkan swapchain");
                        } else if std::env::var("BITRAS_GATE_ALLOW_NO_RESIZE").is_err() {
                            return self.fail(
                                event_loop,
                                format!(
                                    "resize was not applied: got {}x{}, expected 320x240 \
                                     (set BITRAS_GATE_ALLOW_NO_RESIZE=1 to downgrade this check)",
                                    stats.width, stats.height
                                ),
                            );
                        } else {
                            println!(
                                "SKIP: compositor kept {}x{} (resize check downgraded)",
                                stats.width, stats.height
                            );
                        }
                    }
                    4 => {
                        if let Err(e) =
                            check_stats("frame 5 (repeat)", &stats, self.expect_vk, true)
                        {
                            return self.fail(event_loop, e);
                        }
                        // Hold the final blue frame long enough for an
                        // external `grim`/QEMU capture of the compositor
                        // output (QEMU runs set BITRAS_GATE_HOLD_SECS=8).
                        let hold = std::env::var("BITRAS_GATE_HOLD_SECS")
                            .ok()
                            .and_then(|v| v.parse::<u64>().ok())
                            .unwrap_or(2)
                            .min(120);
                        println!("HOLD: final frame on screen for {hold}s");
                        std::thread::sleep(Duration::from_secs(hold));
                        println!(
                            "PASS: Wayland Vulkan WSI present gate ({} path)",
                            if self.expect_vk { "GPU" } else { "copy" }
                        );
                        self.finished = true;
                        event_loop.exit();
                        return;
                    }
                    _ => {
                        self.finished = true;
                        event_loop.exit();
                        return;
                    }
                }

                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        // Drive the next step from here instead of depending only on the
        // post-frame `request_redraw`. Some compositors (observed with Sway)
        // occasionally drop the frame callback for a repeat frame that the
        // compositor itself skipped, which would otherwise wedge the gate on
        // `ControlFlow::Wait`. A real app is woken by its next event; the
        // headless gate has no such event source.
        if !self.finished && self.compositor.is_some() {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.compositor = None;
        self.surface = None;
        self.renderer = None;
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Mirrors `vk_present_requested`: WSI is on unless explicitly disabled.
    let expect_vk = std::env::var("BITRAS_VULKAN_PRESENT")
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "on" | "yes"
            )
        })
        .unwrap_or(true);

    let event_loop = EventLoop::new()?;
    let mut gate = Gate::new(expect_vk);
    event_loop.run_app(&mut gate)?;
    if gate.exit_code != 0 {
        std::process::exit(gate.exit_code);
    }
    Ok(())
}
