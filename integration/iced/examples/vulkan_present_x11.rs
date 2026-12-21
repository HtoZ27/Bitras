//! F-158 end-to-end X11 gate for the Vulkan WSI present path.
//!
//! Twin of `egl_present_x11`: creates a real X11 window, drives
//! [`BitrasCompositor`] with the Vulkan backend exactly like iced
//! does, and reads the window's pixels back from the X server. That
//! proves the whole chain -- offscreen render -> swapchain copy ->
//! `vkQueuePresentKHR` -> visible window content -- not just that a
//! context exists.
//!
//! Run twice to prove both present paths:
//!
//! ```text
//! cargo run -p bitras-iced --features vulkan \
//!     --example vulkan_present_x11   # expects present_path = "vulkan" (default)
//! BITRAS_VULKAN_PRESENT=0 cargo run -p bitras-iced --features vulkan \
//!     --example vulkan_present_x11   # expects present_path = "copy"
//! ```
//!
//! Exit codes: 0 = gate passed, 1 = gate failed, 3 = host cannot create an EGL
//! window surface (unsupported, not a regression -- the QEMU/X11 gate treats
//! this as a finding to record, never as a pass for the GPU path).

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::time::Duration;

use iced_core::backend::Settings;
use iced_core::renderer::{Scale, Settings as RendererSettings};
use iced_core::{Color, Size};
use iced_graphics::compositor::Compositor;
use iced_graphics::{Shell, Viewport};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle, XlibDisplayHandle, XlibWindowHandle,
};

use bitras_iced::BitrasCompositor;

/// Xlib state shared by the display and window handle wrappers.
struct XConnection {
    xlib: x11_dl::xlib::Xlib,
    display: *mut x11_dl::xlib::Display,
    screen: i32,
}

// SAFETY: the whole harness runs on one thread; the Arc exists only because
// `iced_graphics::compositor::Window` is `Clone` and may impose `Send + Sync`.
// No Xlib call is ever made from another thread, and the display is closed
// exactly once, after the compositor (which borrows it through handles) drops.
unsafe impl Send for XConnection {}
unsafe impl Sync for XConnection {}

impl Drop for XConnection {
    fn drop(&mut self) {
        unsafe {
            (self.xlib.XCloseDisplay)(self.display);
        }
    }
}

struct XDisplay {
    conn: Arc<XConnection>,
}

impl Clone for XDisplay {
    fn clone(&self) -> Self {
        Self {
            conn: Arc::clone(&self.conn),
        }
    }
}

impl HasDisplayHandle for XDisplay {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let raw = RawDisplayHandle::Xlib(XlibDisplayHandle::new(
            NonNull::new(self.conn.display as *mut c_void),
            self.conn.screen,
        ));
        // SAFETY: the Xlib Display* stays open for as long as the handle is
        // borrowed (`XConnection::drop` runs after the compositor is gone).
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}

#[derive(Clone)]
struct XWindow {
    conn: Arc<XConnection>,
    window: u64,
    visual_id: u64,
}

impl HasDisplayHandle for XWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let raw = RawDisplayHandle::Xlib(XlibDisplayHandle::new(
            NonNull::new(self.conn.display as *mut c_void),
            self.conn.screen,
        ));
        // SAFETY: the Xlib Display* stays open while the handle is borrowed.
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}

impl HasWindowHandle for XWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let mut handle = XlibWindowHandle::new(self.window as _);
        handle.visual_id = self.visual_id as _;
        let raw = RawWindowHandle::Xlib(handle);
        // SAFETY: the X window is alive for as long as the handle is borrowed.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl std::fmt::Debug for XDisplay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("XDisplay")
    }
}

impl std::fmt::Debug for XWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XWindow")
            .field("window", &self.window)
            .finish()
    }
}

fn open_connection() -> Result<(Arc<XConnection>, u64), Box<dyn std::error::Error>> {
    let xlib = x11_dl::xlib::Xlib::open()?;
    // SAFETY: standard Xlib entry points on a dlopen'd, live library.
    unsafe {
        let display = (xlib.XOpenDisplay)(ptr::null());
        if display.is_null() {
            return Err("XOpenDisplay failed (DISPLAY unset or server unreachable)".into());
        }
        let screen = (xlib.XDefaultScreen)(display);
        let root = (xlib.XDefaultRootWindow)(display);
        let conn = Arc::new(XConnection {
            xlib,
            display,
            screen,
        });
        Ok((conn, root))
    }
}

/// Create and map an X11 window that uses the screen's default visual -- the
/// same visual `iced_winit` hands the compositor on a non-GL build.
fn create_window(
    conn: &Arc<XConnection>,
    root: u64,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> XWindow {
    // SAFETY: live display/root; the window is destroyed in `destroy_window`.
    unsafe {
        let xlib = &conn.xlib;
        let visual = (xlib.XDefaultVisual)(conn.display, conn.screen);
        let visual_id = (xlib.XVisualIDFromVisual)(visual);
        let window = (xlib.XCreateSimpleWindow)(
            conn.display,
            root,
            x,
            y,
            width,
            height,
            0,
            0xff000000,
            0xffffffff,
        );
        (xlib.XStoreName)(conn.display, window, c"bitras-vulkan-harness".as_ptr());
        (xlib.XMapWindow)(conn.display, window);
        (xlib.XSync)(conn.display, 0);
        XWindow {
            conn: Arc::clone(conn),
            window,
            visual_id,
        }
    }
}

fn destroy_window(window: &XWindow) {
    // SAFETY: live display and window created by `create_window`.
    unsafe {
        let xlib = &window.conn.xlib;
        (xlib.XDestroyWindow)(window.conn.display, window.window);
        (xlib.XSync)(window.conn.display, 0);
    }
}

/// Read one pixel from the X server's copy of the window.
fn read_pixel(window: &XWindow, x: i32, y: i32) -> (u8, u8, u8) {
    // SAFETY: live display/window; XGetImage returns an owned image that is
    // destroyed before returning.
    unsafe {
        let xlib = &window.conn.xlib;
        let image = (xlib.XGetImage)(
            window.conn.display,
            window.window,
            x,
            y,
            1,
            1,
            !0,
            x11_dl::xlib::ZPixmap,
        );
        assert!(!image.is_null(), "XGetImage({x},{y}) returned null");
        let pixel = (xlib.XGetPixel)(image, 0, 0) as u32;
        (xlib.XDestroyImage)(image);
        (
            ((pixel >> 16) & 0xff) as u8,
            ((pixel >> 8) & 0xff) as u8,
            (pixel & 0xff) as u8,
        )
    }
}

fn check_pixel(
    what: &str,
    window: &XWindow,
    x: i32,
    y: i32,
    expect: (u8, u8, u8),
) -> Result<(), String> {
    let got = read_pixel(window, x, y);
    let close = |a: u8, b: u8| a.abs_diff(b) <= 4;
    if close(got.0, expect.0) && close(got.1, expect.1) && close(got.2, expect.2) {
        println!("PASS {what}: pixel({x},{y}) = {got:?}");
        Ok(())
    } else {
        Err(format!(
            "{what}: pixel({x},{y}) = {got:?}, expected {expect:?}"
        ))
    }
}

fn present(
    compositor: &mut BitrasCompositor,
    renderer: &mut bitras_iced::BitrasRenderer,
    surface: &mut bitras_iced::BitrasSurface,
    viewport: &Viewport,
    color: Color,
) -> Result<bitras_iced::CompositorFrameStats, Box<dyn std::error::Error>> {
    compositor.present(renderer, surface, viewport, color, || {})?;
    compositor
        .last_frame_stats()
        .cloned()
        .ok_or_else(|| "present did not record stats".into())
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
    println!(
        "harness: expecting present_path = \"{}\"",
        if expect_vk { "vulkan" } else { "copy" }
    );

    let (conn, root) = open_connection()?;
    let display = XDisplay {
        conn: Arc::clone(&conn),
    };
    let (w1, h1) = (480u32, 320u32);
    let win1 = create_window(&conn, root, 60, 60, w1, h1);
    let (w2, h2) = (240u32, 160u32);
    let win2 = create_window(&conn, root, 620, 60, w2, h2);
    std::thread::sleep(Duration::from_millis(300));

    let settings = Settings {
        vsync: true,
        ..Settings::default()
    };
    let mut compositor = pollster::block_on(BitrasCompositor::with_backend(
        settings,
        display.clone(),
        win1.clone(),
        Shell::headless(),
        Some("vulkan"),
    ))?;
    println!("harness: adapter = {}", compositor.information().adapter);

    // WSI capability is only known once the first surface attaches
    // (attached by configure_surface below); the per-frame present_path asserts
    // distinguish "unsupported host" (copy) from a broken WSI path.

    let mut renderer = compositor.create_renderer(RendererSettings::default());
    let mut surface = compositor.create_surface(win1.clone());
    compositor.configure_surface(&mut surface, w1, h1);
    let viewport = Viewport::with_physical_size(Size::new(w1, h1), Scale::default());

    // 1. First frame: full-surface background through the selected path.
    let orange = Color::from_rgba(1.0, 0.25, 0.0, 1.0);
    let stats = present(
        &mut compositor,
        &mut renderer,
        &mut surface,
        &viewport,
        orange,
    )?;
    assert_present(&stats, if expect_vk { "vulkan" } else { "copy" }, "frame 1")?;
    std::thread::sleep(Duration::from_millis(120));
    check_pixel("frame 1", &win1, w1 as i32 / 2, h1 as i32 / 2, (255, 64, 0))?;

    // 2. Identical frame: present must be skipped entirely (no readback, no
    // swap) and the window must keep showing the last frame.
    let stats = present(
        &mut compositor,
        &mut renderer,
        &mut surface,
        &viewport,
        orange,
    )?;
    if stats.present_path != "skipped" {
        return Err(format!(
            "frame 2: expected present_path \"skipped\", got \"{}\"",
            stats.present_path
        )
        .into());
    }
    println!("PASS frame 2: identical frame skipped");
    std::thread::sleep(Duration::from_millis(80));
    check_pixel("frame 2 (retained)", &win1, 10, 10, (255, 64, 0))?;

    // 3. Changed frame after a skip: must present again through the same path.
    let green = Color::from_rgba(0.0, 0.6, 0.2, 1.0);
    let stats = present(
        &mut compositor,
        &mut renderer,
        &mut surface,
        &viewport,
        green,
    )?;
    assert_present(&stats, if expect_vk { "vulkan" } else { "copy" }, "frame 3")?;
    std::thread::sleep(Duration::from_millis(120));
    check_pixel("frame 3", &win1, w1 as i32 / 2, h1 as i32 / 2, (0, 153, 51))?;

    // 4. Resize: X window and compositor surface together, then present.
    // SAFETY: live display/window.
    unsafe {
        let xlib = &conn.xlib;
        (xlib.XResizeWindow)(conn.display, win1.window, 320, 240);
        (xlib.XSync)(conn.display, 0);
    }
    compositor.configure_surface(&mut surface, 320, 240);
    let viewport = Viewport::with_physical_size(Size::new(320, 240), Scale::default());
    let blue = Color::from_rgba(0.0, 0.2, 0.8, 1.0);
    let stats = present(
        &mut compositor,
        &mut renderer,
        &mut surface,
        &viewport,
        blue,
    )?;
    assert_present(
        &stats,
        if expect_vk { "vulkan" } else { "copy" },
        "frame 4 (resize)",
    )?;
    if (stats.width, stats.height) != (320, 240) {
        return Err(format!(
            "frame 4: stats size {:?}, expected (320, 240)",
            (stats.width, stats.height)
        )
        .into());
    }
    std::thread::sleep(Duration::from_millis(200));
    unsafe {
        let xlib = &conn.xlib;
        let (mut root_ret, mut x_ret, mut y_ret) = (0u64, 0i32, 0i32);
        let (mut w_ret, mut h_ret, mut border, mut depth) = (0u32, 0u32, 0u32, 0u32);
        let ok = (xlib.XGetGeometry)(
            conn.display,
            win1.window,
            &mut root_ret,
            &mut x_ret,
            &mut y_ret,
            &mut w_ret,
            &mut h_ret,
            &mut border,
            &mut depth,
        );
        println!("debug: XGetGeometry ok={ok} size={w_ret}x{h_ret} depth={depth}");
    }
    check_pixel("frame 4 (resize)", &win1, 160, 120, (0, 51, 204))?;

    // 5. Second window with its own EGL window surface, then go back to the
    // first: surfaces must not leak state into each other.
    let mut surface2 = compositor.create_surface(win2.clone());
    compositor.configure_surface(&mut surface2, w2, h2);
    let viewport2 = Viewport::with_physical_size(Size::new(w2, h2), Scale::default());
    let purple = Color::from_rgba(0.5, 0.0, 0.5, 1.0);
    let stats = present(
        &mut compositor,
        &mut renderer,
        &mut surface2,
        &viewport2,
        purple,
    )?;
    // Window 2 is never the WSI-attached surface (single-surface
    // backend): it always presents through the copy path.
    assert_present(&stats, "copy", "frame 5 (window 2)")?;
    std::thread::sleep(Duration::from_millis(120));
    check_pixel(
        "frame 5 (window 2)",
        &win2,
        w2 as i32 / 2,
        h2 as i32 / 2,
        (128, 0, 128),
    )?;

    let viewport = Viewport::with_physical_size(Size::new(320, 240), Scale::default());
    let yellow = Color::from_rgba(0.9, 0.9, 0.0, 1.0);
    let stats = present(
        &mut compositor,
        &mut renderer,
        &mut surface,
        &viewport,
        yellow,
    )?;
    assert_present(
        &stats,
        if expect_vk { "vulkan" } else { "copy" },
        "frame 6 (back to window 1)",
    )?;
    std::thread::sleep(Duration::from_millis(120));
    check_pixel("frame 6 (window 1)", &win1, 160, 120, (230, 230, 0))?;
    check_pixel("frame 6 (window 2 retained)", &win2, 10, 10, (128, 0, 128))?;

    println!(
        "PASS: {} present path verified end-to-end across 2 windows + resize",
        if expect_vk {
            "Vulkan WSI"
        } else {
            "copy fallback"
        }
    );

    drop(surface2);
    drop(surface);
    destroy_window(&win2);
    destroy_window(&win1);

    // The pixel checks above are the gate verdict. Exit explicitly
    // instead of returning through `XConnection::drop`: on NVIDIA
    // X11 the ICD registers an X extension close proc inside its
    // own library and unloads at instance destruction (which the
    // compositor drop performs), so the harness's final
    // `XCloseDisplay` would call into unmapped memory. This is a
    // driver teardown hazard for Xlib-owning embedders, not a
    // present-path failure; winit/x11rb apps never close an Xlib
    // display. See `VkContext` docs in bitras-vulkan.
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
    std::process::exit(0)
}

fn assert_present(
    stats: &bitras_iced::CompositorFrameStats,
    expected: &str,
    what: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    if stats.present_path != expected {
        return Err(format!(
            "{what}: expected present_path \"{expected}\", got \"{}\"",
            stats.present_path
        )
        .into());
    }
    if expected == "vulkan" {
        if stats.readback_us != 0 {
            return Err(format!(
                "{what}: Vulkan present did {}µs of readback (must be 0)",
                stats.readback_us
            )
            .into());
        }
        if stats.pixels_copied != 0 {
            return Err(format!(
                "{what}: Vulkan present copied {} pixels (must be 0)",
                stats.pixels_copied
            )
            .into());
        }
    }
    println!(
        "PASS {what}: path={} readback={}µs present={}µs",
        stats.present_path, stats.readback_us, stats.present_us
    );
    Ok(())
}
