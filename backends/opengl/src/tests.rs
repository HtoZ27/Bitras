//! OpenGL backend tests (extracted from `lib.rs` in WP-19;
//! pure move, no behavior change).

use super::*;
use bitras_core::color::{Color, GradientStop};
use bitras_core::geometry::Rect;
use shaders::{emit_rect_verts, ortho_projection, sample_gradient_stops};

/// EGL's default display is process-global, and `eglTerminate` invalidates
/// every context made current on it. Parallel `#[test]` threads that each
/// initialize/draw/terminate the same display race, producing spurious
/// "GPU unavailable" skips (or strict-mode panics) even on a healthy GPU.
/// Serialize the whole init -> draw -> teardown window. Test-only:
/// production owns exactly one display per process.
static EGL_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Initialize the process-default EGL display once and keep it alive for the
/// lifetime of the test binary. Repeatedly terminating and re-initializing
/// the default display under Xvfb/Mesa occasionally fails after many cycles,
/// which surfaced as spurious strict-mode `eglInitialize failed` failures.
fn test_egl_display() -> Result<khronos_egl::Display, &'static str> {
    use khronos_egl as egl;
    struct SavedDisplay {
        _lib: egl::DynamicInstance<egl::EGL1_0>,
        display: egl::Display,
    }
    // SAFETY: EGLDisplay is an opaque pointer-like handle and the library
    // handle is only read for the process lifetime. Initialization is
    // serialized by EGL_TEST_LOCK and calls on the display are serialized too.
    unsafe impl Send for SavedDisplay {}
    unsafe impl Sync for SavedDisplay {}
    static DISPLAY: std::sync::OnceLock<Result<SavedDisplay, &'static str>> =
        std::sync::OnceLock::new();
    match DISPLAY.get_or_init(|| {
        // SAFETY: khronos-egl dynamic loading dlopens the system libEGL; a load failure returns Err.
        let loaded = match unsafe { egl::DynamicInstance::load() } {
            Ok(loaded) => loaded,
            Err(_) => return Err("cannot load libEGL.so.1"),
        };
        let Some(egl) = loaded.upcast::<egl::EGL1_4>() else {
            return Err("EGL 1.4 unavailable");
        };
        if egl.bind_api(egl::OPENGL_API).is_err() {
            return Err("eglBindAPI(OPENGL) failed");
        }
        // SAFETY: DEFAULT_DISPLAY is an opaque native-display token; eglGetDisplay dereferences no Rust pointer.
        let Some(display) = (unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }) else {
            return Err("eglGetDisplay failed");
        };
        if egl.initialize(display).is_err() {
            return Err("eglInitialize failed");
        }
        Ok(SavedDisplay {
            _lib: loaded,
            display,
        })
    }) {
        Ok(saved) => Ok(saved.display),
        Err(msg) => Err(msg),
    }
}

/// Build a headless GL 3.3 core context (EGL pbuffer) and hand a backend
/// to `f`. Hosts without working EGL skip loudly instead of panicking,
/// matching the EGL roundtrip precedent. All EGL objects stay alive for
/// the whole callback and are torn down afterwards.
fn with_headless_gl(w: u32, h: u32, what: &str, f: impl FnOnce(&mut OpenGLBackend)) {
    use khronos_egl as egl;

    let _egl_guard = EGL_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    macro_rules! skip {
        ($msg:expr) => {{
            eprintln!("SKIP {what}: {0}", $msg);
            if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
                panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
            }
            return;
        }};
    }

    // SAFETY: khronos-egl dynamic loading dlopens the system libEGL; a load failure returns Err (handled by the caller's skip path) and no function pointer is called before a successful load.
    let loaded = unsafe { egl::DynamicInstance::load() };
    let Ok(loaded) = loaded else {
        skip!("cannot load libEGL.so.1");
    };
    let Some(egl) = loaded.upcast::<egl::EGL1_4>() else {
        skip!("EGL 1.4 unavailable");
    };
    if egl.bind_api(egl::OPENGL_API).is_err() {
        skip!("eglBindAPI(OPENGL) failed");
    }
    let display = match test_egl_display() {
        Ok(display) => display,
        Err(msg) => skip!(msg),
    };
    let cfg_attribs = [
        egl::SURFACE_TYPE,
        egl::PBUFFER_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::ALPHA_SIZE,
        8,
        egl::NONE,
    ];
    let count = egl
        .matching_config_count(display, &cfg_attribs)
        .unwrap_or(0);
    if count == 0 {
        skip!("no EGL configs match RGBA8888/pbuffer/OpenGL");
    }
    let mut configs = Vec::with_capacity(count);
    if egl
        .choose_config(display, &cfg_attribs, &mut configs)
        .is_err()
        || configs.is_empty()
    {
        skip!("eglChooseConfig failed");
    }
    let config = configs[0];
    let pb_attribs = [
        egl::WIDTH,
        w as egl::Int,
        egl::HEIGHT,
        h as egl::Int,
        egl::NONE,
    ];
    let Ok(surface) = egl.create_pbuffer_surface(display, config, &pb_attribs) else {
        skip!("eglCreatePbufferSurface failed");
    };
    let ctx_attribs = [
        egl::CONTEXT_MAJOR_VERSION,
        3,
        egl::CONTEXT_MINOR_VERSION,
        3,
        egl::CONTEXT_OPENGL_PROFILE_MASK,
        egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
        egl::NONE,
    ];
    let Ok(ctx) = egl.create_context(display, config, None, &ctx_attribs) else {
        let _ = egl.destroy_surface(display, surface);
        skip!("eglCreateContext (GL 3.3 core) failed");
    };
    if egl
        .make_current(display, Some(surface), Some(surface), Some(ctx))
        .is_err()
    {
        let _ = egl.destroy_context(display, ctx);
        let _ = egl.destroy_surface(display, surface);
        skip!("eglMakeCurrent failed");
    }

    // SAFETY: symbols resolve via eglGetProcAddress on the context made current above; glow tolerates null pointers for missing entry points.
    let gl = unsafe {
        glow::Context::from_loader_function(|s| {
            egl.get_proc_address(s)
                .map(|f| f as *const std::ffi::c_void)
                .unwrap_or(std::ptr::null())
        })
    };
    {
        // TS-1: drop the backend while the context is still current
        // (its Drop deletes GL objects; after eglTerminate that is UB).
        let mut backend = OpenGLBackend::new(gl, w, h).expect("opengl backend init");
        f(&mut backend);
    }

    let _ = egl.make_current(display, None, None, None);
    let _ = egl.destroy_context(display, ctx);
    let _ = egl.destroy_surface(display, surface);
}

#[test]
fn test_ortho_projection() {
    let proj = ortho_projection(800.0, 600.0);
    // Check that (0,0) maps to (-1, 1) in NDC (top-left -> top-left)
    let x = proj[0] * 0.0 + proj[12]; // -1
    let y = proj[5] * 0.0 + proj[13]; // 1
    assert!((x - (-1.0)).abs() < 1e-6, "x should be -1, got {x}");
    assert!((y - 1.0).abs() < 1e-6, "y should be 1, got {y}");

    // Check that (800,600) maps to (1, -1) in NDC (bottom-right)
    let x2 = proj[0] * 800.0 + proj[12];
    let y2 = proj[5] * 600.0 + proj[13];
    assert!((x2 - 1.0).abs() < 1e-6, "x2 should be 1, got {x2}");
    assert!((y2 - (-1.0)).abs() < 1e-6, "y2 should be -1, got {y2}");
}

#[test]
fn test_emit_rect_verts() {
    let mut buf = Vec::new();
    let rect = Rect::new(10.0, 20.0, 100.0, 50.0);
    emit_rect_verts(&mut buf, &rect, 1.0, 0.0, 0.0, 1.0);
    // 6 vertices x 8 floats = 48 floats
    assert_eq!(buf.len(), 48);
    // First vertex: x=10, y=20, u=0, v=0, r=1, g=0, b=0, a=1
    assert_eq!(buf[0], 10.0);
    assert_eq!(buf[1], 20.0);
    assert_eq!(buf[4], 1.0); // r
}

#[test]
fn test_sample_gradient_stops_two() {
    let stops = vec![
        GradientStop {
            offset: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        },
        GradientStop {
            offset: 1.0,
            color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        },
    ];
    // At t=0 -> red
    let (r, g, _b, _) = sample_gradient_stops(&stops, 0.0);
    assert!((r - 1.0).abs() < 1e-6);
    assert!((g - 0.0).abs() < 1e-6);

    // At t=1 -> blue
    let (r, _g, b, _) = sample_gradient_stops(&stops, 1.0);
    assert!((r - 0.0).abs() < 1e-6);
    assert!((b - 1.0).abs() < 1e-6);

    // At t=0.5 -> purple (0.5, 0, 0.5)
    let (r, _g, b, _) = sample_gradient_stops(&stops, 0.5);
    assert!((r - 0.5).abs() < 1e-6);
    assert!((b - 0.5).abs() < 1e-6);
}

#[test]
fn test_sample_gradient_single_stop() {
    let stops = vec![GradientStop {
        offset: 0.5,
        color: Color::rgba(0.0, 1.0, 0.0, 1.0),
    }];
    let (_r, g, _b, _) = sample_gradient_stops(&stops, 0.5);
    assert!((g - 1.0).abs() < 1e-6);
}

#[test]
fn test_sample_gradient_empty() {
    let stops: Vec<GradientStop> = Vec::new();
    let (r, g, b, a) = sample_gradient_stops(&stops, 0.5);
    assert_eq!((r, g, b, a), (0.0, 0.0, 0.0, 0.0));
}

#[test]
fn test_flatten_path_simple_triangle() {
    use bitras_core::geometry::Path2D;
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(100.0, 0.0)
        .line_to(50.0, 100.0)
        .close();
    let points = OpenGLBackend::flatten_path(&path);
    // move + 2 lines + close (which adds back to start) = 4 points
    assert!(points.len() >= 3);
    assert_eq!(points[0], (0.0, 0.0));
    assert_eq!(points[1], (100.0, 0.0));
    assert_eq!(points[2], (50.0, 100.0));
}

#[test]
fn test_flatten_path_quad_bezier() {
    use bitras_core::geometry::Path2D;
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).quad_to(50.0, 100.0, 100.0, 0.0);
    let points = OpenGLBackend::flatten_path(&path);
    // move + 8 segments from quad flattening = 9 points
    assert!(points.len() >= 8);
    // First point is the move_to
    assert_eq!(points[0], (0.0, 0.0));
    // Last point is the endpoint of the quad
    let last = *points.last().unwrap();
    assert!((last.0 - 100.0).abs() < 1.0);
    assert!((last.1 - 0.0).abs() < 1.0);
}

#[test]
fn test_flatten_path_cubic_bezier() {
    use bitras_core::geometry::Path2D;
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .cubic_to(25.0, 100.0, 75.0, 100.0, 100.0, 0.0);
    let points = OpenGLBackend::flatten_path(&path);
    // move + 12 segments from cubic flattening = 13 points
    assert!(points.len() >= 12);
    let last = *points.last().unwrap();
    assert!((last.0 - 100.0).abs() < 1.0);
    assert!(last.1.abs() < 1.0);
}

#[test]
fn test_flatten_path_empty() {
    use bitras_core::geometry::Path2D;
    let path = Path2D::new();
    let points = OpenGLBackend::flatten_path(&path);
    assert!(points.is_empty());
}

#[test]
fn test_flatten_path_rect() {
    use bitras_core::geometry::Path2D;
    let mut path = Path2D::new();
    path.add_rect(Rect::new(10.0, 20.0, 50.0, 30.0));
    let points = OpenGLBackend::flatten_path(&path);
    // add_rect: move_to + 3 line_to + close = 5 points
    assert!(points.len() >= 4);
}

/// T2.1 acceptance: LIVE headless-GL smoke test. Builds a real EGL
/// pbuffer context (khronos-egl, dev-only -- production code never touches
/// EGL), runs the glass scene through the actual Kawase GL pipeline
/// (shader compile + ping-pong passes + tint composite), and asserts a
/// non-zero `glReadPixels` readback.
///
/// Hosts without working EGL (no libEGL, no configs, context failure)
/// SKIP loudly instead of panicking -- same precedent as Vulkan/WebGPU.
/// It shares `EGL_TEST_LOCK` with `with_headless_gl`: EGL state is
/// process-global, so parallel tests must not init/terminate concurrently.
#[test]
fn test_gl_kawase_glass_roundtrip() {
    use khronos_egl as egl;

    let _egl_guard = EGL_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    const W: u32 = 96;
    const H: u32 = 64;

    macro_rules! skip {
        ($msg:expr) => {{
            eprintln!("SKIP gl_kawase_glass_roundtrip: {0}", $msg);
            if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
                panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
            }
            return;
        }};
    }

    // 1. Load libEGL dynamically (no build-time linkage).
    // SAFETY: khronos-egl dynamic loading dlopens the system libEGL; a load failure returns Err (handled by the caller's skip path) and no function pointer is called before a successful load.
    let loaded = unsafe { egl::DynamicInstance::load() };
    let Ok(loaded) = loaded else {
        skip!("cannot load libEGL.so.1");
    };
    let Some(egl) = loaded.upcast::<egl::EGL1_4>() else {
        skip!("EGL 1.4 unavailable");
    };

    // 2. System-default display + init (lets the loader pick the working
    // driver -- NVIDIA or Mesa -- instead of hard-coding a vendor path).
    if egl.bind_api(egl::OPENGL_API).is_err() {
        skip!("eglBindAPI(OPENGL) failed");
    }
    let display = match test_egl_display() {
        Ok(display) => display,
        Err(msg) => skip!(msg),
    };

    // 3. RGBA8888 pbuffer config, OpenGL-renderable.
    let cfg_attribs = [
        egl::SURFACE_TYPE,
        egl::PBUFFER_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::ALPHA_SIZE,
        8,
        egl::NONE,
    ];
    let count = egl
        .matching_config_count(display, &cfg_attribs)
        .unwrap_or(0);
    if count == 0 {
        skip!("no EGL configs match RGBA8888/pbuffer/OpenGL");
    }
    let mut configs = Vec::with_capacity(count);
    if egl
        .choose_config(display, &cfg_attribs, &mut configs)
        .is_err()
        || configs.is_empty()
    {
        skip!("eglChooseConfig failed");
    }
    let config = configs[0];

    // 4. Pbuffer + OpenGL 3.3 core context.
    let pb_attribs = [
        egl::WIDTH,
        W as egl::Int,
        egl::HEIGHT,
        H as egl::Int,
        egl::NONE,
    ];
    let Ok(surface) = egl.create_pbuffer_surface(display, config, &pb_attribs) else {
        skip!("eglCreatePbufferSurface failed");
    };
    let ctx_attribs = [
        egl::CONTEXT_MAJOR_VERSION,
        3,
        egl::CONTEXT_MINOR_VERSION,
        3,
        egl::CONTEXT_OPENGL_PROFILE_MASK,
        egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
        egl::NONE,
    ];
    let Ok(ctx) = egl.create_context(display, config, None, &ctx_attribs) else {
        let _ = egl.destroy_surface(display, surface);
        skip!("eglCreateContext (GL 3.3 core) failed");
    };
    if egl
        .make_current(display, Some(surface), Some(surface), Some(ctx))
        .is_err()
    {
        let _ = egl.destroy_context(display, ctx);
        let _ = egl.destroy_surface(display, surface);
        skip!("eglMakeCurrent failed");
    }

    // 5. Glow context + glass scene through the real Kawase pipeline.
    // (Compiling the shaders here is itself coverage: GLSL typos in
    // KAWASE_FRAG_SRC fail loudly instead of hiding behind the skip.)
    // SAFETY: symbols resolve via eglGetProcAddress on the context made current above; glow tolerates null pointers for missing entry points.
    let gl = unsafe {
        glow::Context::from_loader_function(|s| {
            egl.get_proc_address(s)
                .map(|f| f as *const std::ffi::c_void)
                .unwrap_or(std::ptr::null())
        })
    };
    let mut backend = OpenGLBackend::new(gl, W, H).expect("opengl backend init");
    backend.begin_frame();
    // Sharp 2px white-stripe backdrop that also passes under the glass,
    // so the Kawase passes must demonstrably blur them, and a neutral
    // (white-on-dark) center so the blue tint is provable.
    let mut cmds = vec![RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, W as f32, H as f32),
        Color::rgba(0.04, 0.04, 0.04, 1.0),
    )];
    for sx in [18, 30, 42, 54, 66] {
        cmds.push(RenderCommand::fill_rect(
            Rect::new(sx as f32, 0.0, 2.0, H as f32),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ));
    }
    cmds.push(RenderCommand::draw_glass(
        Rect::new(20.0, 4.0, 60.0, 56.0),
        16.0,
        Color::rgba(0.70, 0.85, 0.90, 0.35),
        [8.0; 4],
    ));
    backend.execute(&cmds);
    backend.end_frame();
    let px = backend.pixels();

    // 6. Cleanup first (best-effort), assert after.
    let _ = egl.make_current(display, None, None, None);
    let _ = egl.destroy_context(display, ctx);
    let _ = egl.destroy_surface(display, surface);

    assert_eq!(px.len(), (W * H * 4) as usize);
    assert!(
        px.iter().any(|&b| b != 0),
        "GL frame must be non-zero (context ok but readback empty)"
    );

    // Discriminating checks on the real GL output:
    let ch = |x: usize, y: usize, c: usize| px[(y * (W as usize) + x) * 4 + c];
    // Min-max range of green inside a horizontal window. Adjacent-difference
    // contrast is a poor probe here: the Kawase schedule leaves an expected
    // residual wave over the dense 2px stripe grid, and the mask antialias
    // edge inflates it. Range captures what actually matters -- has the
    // stripe's full 255-amplitude been crushed by the blur?
    let row_range = |x0: usize, x1: usize| -> f32 {
        let (mut lo, mut hi) = (u8::MAX, 0u8);
        for x in x0..x1 {
            let g = ch(x, 32, 1);
            lo = lo.min(g);
            hi = hi.max(g);
        }
        (hi.saturating_sub(lo)) as f32
    };
    // Outside the glass: the bare 2px stripe (sx=18) sits on dark.
    let outside = row_range(17, 20);
    // Inside the glass centre, clear of the mask antialias edge (~28..71).
    let inside = row_range(30, 36);
    assert!(
        outside > 100.0,
        "backdrop must be high-contrast: outside={outside}"
    );
    assert!(
        inside * 3.0 < outside,
        "Kawase must crush the stripes under the glass (inside={inside:.2} vs outside={outside:.2})"
    );
    let ci = (32 * (W as usize) + 48) * 4;
    assert!(
        px[ci + 2] > px[ci] + 4,
        "glass center must be blue-tinted (b={} r={})",
        px[ci + 2],
        px[ci]
    );
}

/// A transparent tint is pure glass: the panel must still blur the
/// backdrop. OpenGL used to early-return on `tint.a <= 0`, so the
/// panel vanished while software kept blurring -- a cross-backend
/// transparency split.
#[test]
fn test_gl_glass_transparent_tint_still_blurs() {
    with_headless_gl(96, 64, "gl_glass_transparent_tint", |backend| {
        let (w, h) = (96u32, 64u32);
        let mut cmds = vec![RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, w as f32, h as f32),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        )];
        for sx in [18, 30, 42, 54, 66] {
            cmds.push(RenderCommand::fill_rect(
                Rect::new(sx as f32, 0.0, 2.0, h as f32),
                Color::rgba(1.0, 1.0, 1.0, 1.0),
            ));
        }
        cmds.push(RenderCommand::draw_glass(
            Rect::new(20.0, 4.0, 60.0, 56.0),
            16.0,
            Color::rgba(0.70, 0.85, 0.90, 0.0),
            [8.0; 4],
        ));

        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let ch = |x: usize, y: usize, c: usize| px[(y * w as usize + x) * 4 + c];
        let row_range = |x0: usize, x1: usize| {
            let (mut lo, mut hi) = (u8::MAX, 0u8);
            for x in x0..x1 {
                let g = ch(x, 32, 1);
                lo = lo.min(g);
                hi = hi.max(g);
            }
            (hi.saturating_sub(lo)) as f32
        };
        let outside = row_range(17, 20);
        let inside = row_range(30, 36);
        assert!(
            outside > 100.0,
            "backdrop must be high-contrast: outside={outside}"
        );
        assert!(
            inside * 3.0 < outside,
            "transparent tint must still blur: inside={inside:.2} outside={outside:.2}"
        );
    });
}

/// Reference contract for the GPU ring: a square `StrokeRect` is four
/// inset edges (Raven's `d + border_width` coverage), so the interior
/// stays untouched.
#[test]
fn test_gl_stroke_rect_is_an_inset_border() {
    with_headless_gl(40, 40, "gl_stroke_rect_inset", |backend| {
        let cmds = vec![RenderCommand::stroke_rect(
            Rect::new(8.0, 8.0, 24.0, 24.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
            2.0,
        )];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 40 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        let (_, _, b, a) = at(8, 20);
        assert!(
            b > 200 && a > 200,
            "left border must be blue, got ({b},{a})"
        );
        assert_eq!(at(20, 20).3, 0, "border must leave the interior empty");
    });
}

/// Rounded borders follow the normal path stroke: the straight edge is
/// painted, the interior and the outside of the arc stay clear.
#[test]
fn test_gl_stroke_rect_rounded_is_a_ring() {
    with_headless_gl(40, 40, "gl_stroke_rect_rounded", |backend| {
        let cmds = vec![RenderCommand::stroke_rect_rounded(
            Rect::new(8.0, 8.0, 24.0, 24.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
            2.0,
            [8.0; 4],
        )];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 40 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        let (_, _, b, a) = at(20, 8);
        assert!(b > 200 && a > 200, "top border must be blue, got ({b},{a})");
        assert_eq!(
            at(20, 20).3,
            0,
            "rounded border must leave the interior empty"
        );
        assert_eq!(at(8, 8).3, 0, "outside the arc stays clear");
    });
}

/// `StrokePath` with a dash pattern must paint dashes and leave gaps,
/// proving the shared tessellator drives the GPU path too (F-018).
/// F-053: node opacity group isolation (GL) -- see software twin.
#[test]
fn test_gl_node_opacity_group_isolation_pixels() {
    use bitras_core::scene::{Fill, Material, Node, RectNode, Scene};

    with_headless_gl(60, 40, "gl_node_opacity_isolation", |backend| {
        let mut scene = Scene::new();
        scene.add(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 1.0, 1.0, 1.0)),
            shadow: None,
        }));
        let mut node = Node::rect(RectNode {
            rect: Rect::new(10.0, 10.0, 40.0, 20.0),
            border_radius: [0.0; 4],
            border_width: 6.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        });
        node.opacity = 0.5;
        scene.add(node);
        let cmds = bitras_core::render_graph::build(&scene);

        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
        };
        let ov = at(13, 13);
        assert!(ov.1 > 100, "isolated overlap must be mid-gray: {ov:?}");
        let center = at(30, 20);
        assert!(
            center.0 > 200 && center.1 > 100 && center.1 < 170,
            "fill-only area is 50% red over white: {center:?}"
        );
    });
}

/// F-065: clip Difference/Intersect (GL stencil levels).
#[test]
fn test_gl_clip_op_difference_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    with_headless_gl(60, 40, "gl_clip_op", |backend| {
        let mut clip_a = Path2D::new();
        clip_a.add_rect(bitras_core::geometry::Rect::new(0.0, 0.0, 40.0, 40.0));
        let mut clip_b = Path2D::new();
        clip_b.add_rect(bitras_core::geometry::Rect::new(20.0, 0.0, 40.0, 40.0));
        let cmds = vec![
            RenderCommand::clip_op(clip_a.clone(), ClipRule::NonZero, ClipCombine::Intersect),
            RenderCommand::clip_op(clip_b.clone(), ClipRule::NonZero, ClipCombine::Difference),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::reset_clip_path(),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i] as i32, px[i + 3] as i32)
        };
        assert!(at(10, 20).0 > 200, "A minus B keeps left: {:?}", at(10, 20));
        assert_eq!(at(30, 20).1, 0, "overlap cleared: {:?}", at(30, 20));
        assert_eq!(at(50, 20).1, 0, "outside A clear: {:?}", at(50, 20));
    });
}

/// Stage-2 measurement (ignored by default): per-frame execute
/// cost of deep rect (scissor) vs deep path (stencil) clip
/// nesting on this host. Run with
/// `cargo test -p bitras-opengl --lib clip_bench -- --ignored --nocapture`.
#[test]
#[ignore = "benchmark: run explicitly with --ignored --nocapture"]
fn clip_bench_deep_nesting() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    with_headless_gl(320, 240, "clip_bench", |backend| {
        let rect_clip = |inset: f32| {
            let mut p = Path2D::new();
            p.add_rect(bitras_core::geometry::Rect::new(
                inset,
                inset,
                320.0 - 2.0 * inset,
                240.0 - 2.0 * inset,
            ));
            p
        };
        let ellipse_clip = |inset: f32| {
            let mut p = Path2D::new();
            p.add_ellipse(160.0, 120.0, 150.0 - inset, 110.0 - inset);
            p
        };
        let mut bench = |name: &str, cmds: &[RenderCommand]| {
            // warmup
            for _ in 0..10 {
                backend.begin_frame();
                backend.execute(cmds);
                backend.end_frame();
            }
            let mut times = Vec::new();
            for _ in 0..100 {
                let t = std::time::Instant::now();
                backend.begin_frame();
                backend.execute(cmds);
                backend.end_frame();
                times.push(t.elapsed().as_micros() as u64);
            }
            times.sort_unstable();
            eprintln!(
                "[clip-bench] {name}: median {}us p95 {}us",
                times[times.len() / 2],
                times[(times.len() as f64 * 0.95) as usize]
            );
        };
        let fill = RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 320.0, 240.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        );
        // 16 nested rect clips (scissor path)
        let mut cmds: Vec<RenderCommand> = (0..16)
            .map(|i| {
                RenderCommand::clip_op(
                    rect_clip(i as f32 * 4.0),
                    ClipRule::NonZero,
                    ClipCombine::Intersect,
                )
            })
            .collect();
        cmds.push(fill.clone());
        bench("rect16", &cmds);
        // 8 nested ellipse clips (stencil path, full depth)
        let mut cmds: Vec<RenderCommand> = (0..8)
            .map(|i| {
                RenderCommand::clip_op(
                    ellipse_clip(i as f32 * 8.0),
                    ClipRule::NonZero,
                    ClipCombine::Intersect,
                )
            })
            .collect();
        cmds.push(fill.clone());
        bench("ellipse8", &cmds);
        // 16 nested ellipse clips (exact -- no depth cap)
        let mut cmds: Vec<RenderCommand> = (0..16)
            .map(|i| {
                RenderCommand::clip_op(
                    ellipse_clip(i as f32 * 4.0),
                    ClipRule::NonZero,
                    ClipCombine::Intersect,
                )
            })
            .collect();
        cmds.push(fill.clone());
        bench("ellipse16", &cmds);
        // No clips baseline
        bench("noclip", &[fill]);
    });
}

/// Stage-2c: path clips are exact at any depth via the femtovg
/// clip-bit + winding stencil scheme. Twelve nested ellipses:
/// (110,74) lies inside the bbox of every ellipse from 9 on (so
/// the old bbox fallback painted it) but outside ellipse 12, so
/// an exact clip must leave it clear.
#[test]
fn test_gl_deep_path_clips_exact_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    with_headless_gl(160, 120, "gl_deep_path_exact", |backend| {
        let mut cmds = Vec::new();
        for i in 0..12 {
            let mut p = Path2D::new();
            p.add_ellipse(80.0, 60.0, 72.0 - 3.0 * i as f32, 52.0 - 3.0 * i as f32);
            cmds.push(RenderCommand::clip_op(
                p,
                ClipRule::NonZero,
                ClipCombine::Intersect,
            ));
        }
        cmds.push(RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 160.0, 120.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ));
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 160 + x) * 4;
            px[i + 3]
        };
        assert!(at(80, 60) > 200, "center painted: {}", at(80, 60));
        assert_eq!(
            at(110, 74),
            0,
            "inside old clip-12 bbox, outside ellipse 12: exact clip clears"
        );
    });
}

/// Stage-2c: NonZero holes need signed winding, not just parity.
/// Outer rect clockwise + inner rect counter-clockwise at level 1:
/// the hole must stay clear and the ring must paint.
#[test]
fn test_gl_clip_nonzero_hole_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    with_headless_gl(160, 120, "gl_clip_nonzero_hole", |backend| {
        let mut p = Path2D::new();
        p.move_to(20.0, 20.0)
            .line_to(140.0, 20.0)
            .line_to(140.0, 100.0)
            .line_to(20.0, 100.0)
            .close()
            .move_to(60.0, 40.0)
            .line_to(60.0, 80.0)
            .line_to(100.0, 80.0)
            .line_to(100.0, 40.0)
            .close();
        let cmds = vec![
            RenderCommand::clip_op(p, ClipRule::NonZero, ClipCombine::Intersect),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 160.0, 120.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| px[(y * 160 + x) * 4 + 3];
        assert!(at(30, 30) > 200, "ring painted: {}", at(30, 30));
        assert_eq!(at(80, 60), 0, "counter-wound hole stays clear");
        assert_eq!(at(5, 60), 0, "outside outer rect stays clear");
    });
}

/// Stage-2c: depth 16 stays exact -- no bbox approximation past
/// level 8. Fifteen wide ellipses plus a small sixteenth: points
/// inside the small clip's bbox but outside its ellipse must be
/// clear (the old fallback would paint them).
#[test]
fn test_gl_clip_depth_16_exact_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    with_headless_gl(160, 120, "gl_clip_depth16", |backend| {
        let mut cmds = Vec::new();
        for _ in 0..15 {
            let mut p = Path2D::new();
            p.add_ellipse(80.0, 60.0, 60.0, 45.0);
            cmds.push(RenderCommand::clip_op(
                p,
                ClipRule::NonZero,
                ClipCombine::Intersect,
            ));
        }
        let mut small = Path2D::new();
        small.add_ellipse(40.0, 40.0, 20.0, 15.0);
        cmds.push(RenderCommand::clip_op(
            small,
            ClipRule::NonZero,
            ClipCombine::Intersect,
        ));
        cmds.push(RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 160.0, 120.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ));
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| px[(y * 160 + x) * 4 + 3];
        assert!(at(40, 40) > 200, "inside all 16 clips: {}", at(40, 40));
        assert_eq!(
            at(55, 52),
            0,
            "inside clip-16 bbox, outside its ellipse: exact at depth 16"
        );
        assert_eq!(at(100, 60), 0, "outside clip 16 but inside 1..15: clear");
    });
}

// WP-19: tests split continues in `part3`.
/// Opt-in GI lit glass on the real OpenGL context: default optics match
/// the legacy composite, fluence scales the rim (including a missing
/// grid meaning fluence 1.0), Beer-Lambert absorption darkens
/// channel-wise, and later geometry still draws on top.
#[test]
fn test_gl_lit_glass_optics_fluence_and_order() {
    with_headless_gl(96, 64, "gl_lit_glass_optics_fluence_and_order", |backend| {
        fn frame(backend: &mut OpenGLBackend, cmds: &[RenderCommand]) -> Vec<u8> {
            backend.begin_frame();
            backend.execute(cmds);
            backend.end_frame();
            let px = backend.pixels();
            assert_eq!(px.len(), 96 * 64 * 4);
            px
        }
        fn at(px: &[u8], x: usize, y: usize) -> [i32; 4] {
            let i = (y * 96 + x) * 4;
            [
                px[i] as i32,
                px[i + 1] as i32,
                px[i + 2] as i32,
                px[i + 3] as i32,
            ]
        }
        use bitras_core::lighting::{FluenceGrid, GlassOptics};
        let backdrop = |c: Color| RenderCommand::fill_rect(Rect::new(0.0, 0.0, 96.0, 64.0), c);
        let dark = Color::rgba(0.04, 0.04, 0.04, 1.0);
        let tint = Color::rgba(0.50, 0.65, 0.80, 0.35);
        let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let panel = Rect::new(20.0, 16.0, 56.0, 32.0);

        let legacy = frame(
            backend,
            &[
                backdrop(Color::rgba(0.10, 0.12, 0.14, 1.0)),
                RenderCommand::draw_glass(panel, 0.0, tint, [0.0; 4]),
            ],
        );
        let lit = frame(
            backend,
            &[
                backdrop(Color::rgba(0.10, 0.12, 0.14, 1.0)),
                RenderCommand::draw_lit_glass(
                    panel,
                    0.0,
                    tint,
                    [0.0; 4],
                    GlassOptics::default(),
                    None,
                ),
            ],
        );
        let (lc, ld) = (at(&legacy, 48, 32), at(&lit, 48, 32));
        for c in 0..3 {
            assert!(
                (lc[c] - ld[c]).abs() <= 8,
                "default lit glass must match legacy closely (lit={ld:?} legacy={lc:?})"
            );
        }

        let rim_scene = |grid: Option<FluenceGrid>| {
            vec![
                backdrop(dark),
                RenderCommand::draw_lit_glass(
                    panel,
                    0.0,
                    clear,
                    [0.0; 4],
                    GlassOptics::default(),
                    grid,
                ),
            ]
        };
        let bright = frame(backend, &rim_scene(None));
        let dark_rim = frame(backend, &rim_scene(Some(FluenceGrid::uniform(4, 4, 0.0))));
        let (eb, ed) = (at(&bright, 48, 17), at(&dark_rim, 48, 17));
        assert!(
            eb[0] > ed[0] + 20,
            "zero fluence must dim the rim (bright={eb:?} dark={ed:?})"
        );

        // Two lit panels in one frame with different fluence: the
        // shared scratch fluence texture must be re-uploaded per op
        // (including the 1x1 default when the second has no grid).
        let left = Rect::new(8.0, 16.0, 36.0, 32.0);
        let right = Rect::new(52.0, 16.0, 36.0, 32.0);
        let two = frame(
            backend,
            &[
                backdrop(dark),
                RenderCommand::draw_lit_glass(
                    left,
                    0.0,
                    clear,
                    [0.0; 4],
                    GlassOptics::default(),
                    Some(FluenceGrid::uniform(4, 4, 0.0)),
                ),
                RenderCommand::draw_lit_glass(
                    right,
                    0.0,
                    clear,
                    [0.0; 4],
                    GlassOptics::default(),
                    None,
                ),
            ],
        );
        let (lp, rp) = (at(&two, 26, 17), at(&two, 70, 17));
        assert!(
            rp[0] > lp[0] + 20,
            "per-op fluence grids must stay isolated (left={lp:?} right={rp:?})"
        );

        let absorbed = frame(
            backend,
            &[
                backdrop(Color::rgba(0.80, 0.80, 0.80, 1.0)),
                RenderCommand::draw_lit_glass(
                    panel,
                    0.0,
                    clear,
                    [0.0; 4],
                    GlassOptics {
                        thickness_px: 20.0,
                        absorption_rgb_per_px: [0.10, 0.0, 0.0],
                        ..GlassOptics::default()
                    },
                    None,
                ),
            ],
        );
        let ac = at(&absorbed, 48, 32);
        assert!(
            ac[0] + 20 < ac[2],
            "red absorption must darken R below B at the centre (got {ac:?})"
        );

        let ordered = frame(
            backend,
            &[
                backdrop(dark),
                RenderCommand::draw_lit_glass(
                    panel,
                    0.0,
                    clear,
                    [0.0; 4],
                    GlassOptics::default(),
                    None,
                ),
                RenderCommand::fill_rect(
                    Rect::new(40.0, 24.0, 16.0, 16.0),
                    Color::rgba(1.0, 0.0, 0.0, 1.0),
                ),
            ],
        );
        let op = at(&ordered, 48, 32);
        assert!(
            op[0] > 240 && op[1] < 15 && op[2] < 15,
            "geometry drawn after lit glass must stay on top (got {op:?})"
        );
    });
}
/// Full physical slab on the real OpenGL context: absorption,
/// shadow spill, GGX sphere light, dispersion fringing, order.
#[test]
fn test_gl_physical_glass_absorption_shadow_ggx() {
    with_headless_gl(96, 64, "gl_physical_glass", |backend| {
        fn frame(backend: &mut OpenGLBackend, cmds: &[RenderCommand]) -> Vec<u8> {
            backend.begin_frame();
            backend.execute(cmds);
            backend.end_frame();
            backend.pixels()
        }
        fn at(px: &[u8], x: usize, y: usize) -> [i32; 4] {
            let i = (y * 96 + x) * 4;
            [
                px[i] as i32,
                px[i + 1] as i32,
                px[i + 2] as i32,
                px[i + 3] as i32,
            ]
        }
        use bitras_core::lighting::GlassOptics;
        let backdrop = |c: Color| RenderCommand::fill_rect(Rect::new(0.0, 0.0, 96.0, 64.0), c);
        let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let panel = Rect::new(24.0, 16.0, 48.0, 32.0);

        // Strong red absorption darkens R at the flat centre.
        let mut absorb_optics = GlassOptics::physical_default();
        absorb_optics.absorption_rgb_per_px = [0.02, 0.0, 0.0];
        let px = frame(
            backend,
            &[
                backdrop(Color::rgba(0.80, 0.80, 0.80, 1.0)),
                RenderCommand::draw_lit_glass(panel, 0.0, clear, [0.0; 4], absorb_optics, None),
            ],
        );
        let c = at(&px, 48, 32);
        assert!(
            c[0] + 30 < c[2],
            "physical red absorption must darken R at centre, got {c:?}"
        );

        // Shadow spills in the offset direction (+y) outside the panel.
        let px = frame(
            backend,
            &[
                backdrop(Color::rgba(0.50, 0.50, 0.50, 1.0)),
                RenderCommand::draw_lit_glass(
                    panel,
                    0.0,
                    clear,
                    [0.0; 4],
                    GlassOptics::physical_default(),
                    None,
                ),
            ],
        );
        let below = at(&px, 48, 56);
        let above = at(&px, 48, 8);
        assert!(
            below[0] + 10 < above[0],
            "shadow must spill below (+offset) more than above (below={below:?} above={above:?})"
        );

        // A sphere light above the panel adds a GGX highlight.
        let mut ggx_optics = GlassOptics::physical_default();
        ggx_optics.thickness_px = 10.0;
        ggx_optics.settings.env = 0.0;
        ggx_optics.settings.shadow = 0.0;
        ggx_optics.settings.caustic = 0.0;
        let light = vec![bitras_core::lighting::GlassLight {
            pos: [48.0, 32.0, 80.0, 12.0],
            color: [200.0, 200.0, 200.0, 0.0],
        }];
        let without = frame(
            backend,
            &[
                backdrop(Color::rgba(0.05, 0.05, 0.05, 1.0)),
                RenderCommand::draw_lit_glass_with_lights(
                    panel,
                    0.0,
                    clear,
                    [0.0; 4],
                    ggx_optics,
                    None,
                    vec![],
                ),
            ],
        );
        let with = frame(
            backend,
            &[
                backdrop(Color::rgba(0.05, 0.05, 0.05, 1.0)),
                RenderCommand::draw_lit_glass_with_lights(
                    panel, 0.0, clear, [0.0; 4], ggx_optics, None, light,
                ),
            ],
        );
        let (wc, nc) = (at(&with, 48, 32), at(&without, 48, 32));
        assert!(
            wc[0] > nc[0] + 25,
            "GGX sphere light must brighten the centre (with={wc:?} without={nc:?})"
        );

        // Visible dispersion fringes a striped backdrop at the bevel.
        let mut stripes = |disp: f32| {
            let mut cmds = vec![backdrop(Color::rgba(0.05, 0.05, 0.05, 1.0))];
            for sx in [16, 28, 40, 52, 64, 76] {
                cmds.push(RenderCommand::fill_rect(
                    Rect::new(sx as f32, 0.0, 4.0, 64.0),
                    Color::rgba(1.0, 1.0, 1.0, 1.0),
                ));
            }
            let mut o = GlassOptics::physical_default();
            o.dispersion = disp;
            o.settings.env = 0.0;
            o.settings.shadow = 0.0;
            o.settings.caustic = 0.0;
            cmds.push(RenderCommand::draw_lit_glass(
                panel, 0.0, clear, [0.0; 4], o, None,
            ));
            frame(backend, &cmds)
        };
        let (on, off) = (stripes(0.05), stripes(0.0));
        let mut max_diff = 0i32;
        for i in (0..on.len()).step_by(4) {
            max_diff = max_diff.max((on[i] as i32 - off[i] as i32).abs());
        }
        assert!(
            max_diff > 6,
            "visible dispersion must change bevel pixels (max diff {max_diff})"
        );

        // Geometry after physical glass stays on top.
        let px = frame(
            backend,
            &[
                backdrop(Color::rgba(0.05, 0.05, 0.05, 1.0)),
                RenderCommand::draw_lit_glass(
                    panel,
                    0.0,
                    clear,
                    [0.0; 4],
                    GlassOptics::physical_default(),
                    None,
                ),
                RenderCommand::fill_rect(
                    Rect::new(40.0, 24.0, 16.0, 16.0),
                    Color::rgba(1.0, 0.0, 0.0, 1.0),
                ),
            ],
        );
        let c = at(&px, 48, 32);
        assert!(
            c[0] > 240 && c[1] < 15 && c[2] < 15,
            "geometry after physical glass must stay on top (got {c:?})"
        );
    });
}
/// Physical glass inside a full-surface layer and after resize
/// (pyramid/descriptor rebuild) on the real OpenGL context.
#[test]
fn test_gl_physical_glass_layer_resize() {
    with_headless_gl(96, 64, "gl_physical_layer_resize", |backend| {
        fn frame(backend: &mut OpenGLBackend, cmds: &[RenderCommand]) -> Vec<u8> {
            backend.begin_frame();
            backend.execute(cmds);
            backend.end_frame();
            backend.pixels()
        }
        fn at(px: &[u8], x: usize, y: usize) -> [i32; 4] {
            let i = (y * 96 + x) * 4;
            [
                px[i] as i32,
                px[i + 1] as i32,
                px[i + 2] as i32,
                px[i + 3] as i32,
            ]
        }
        fn at_w(px: &[u8], w: usize, x: usize, y: usize) -> [i32; 4] {
            let i = (y * w + x) * 4;
            [
                px[i] as i32,
                px[i + 1] as i32,
                px[i + 2] as i32,
                px[i + 3] as i32,
            ]
        }
        use bitras_core::lighting::GlassOptics;
        let backdrop = |c: Color| RenderCommand::fill_rect(Rect::new(0.0, 0.0, 96.0, 64.0), c);
        let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let panel = Rect::new(24.0, 16.0, 48.0, 32.0);
        let mut absorb = GlassOptics::physical_default();
        absorb.absorption_rgb_per_px = [0.02, 0.0, 0.0];

        let grey = Color::rgba(0.80, 0.80, 0.80, 1.0);
        // Physical glass inside a full-surface layer.
        let px = frame(
            backend,
            &[
                RenderCommand::PushLayer {
                    rect: None,
                    opacity: 1.0,
                    blend: bitras_core::scene::BlendMode::SourceOver,
                    blur: 0.0,
                    offset: [0.0, 0.0],
                    morphology: None,
                    convolve: None,
                    turbulence: None,
                    displacement: None,
                    lighting: None,
                    mask_style: Default::default(),
                },
                backdrop(grey),
                RenderCommand::draw_lit_glass(panel, 0.0, clear, [0.0; 4], absorb, None),
                RenderCommand::PopLayer,
            ],
        );
        let c = at(&px, 48, 32);
        assert!(
            c[0] + 30 < c[2],
            "layered physical absorption must darken R at centre, got {c:?}"
        );
        let corner = at(&px, 4, 4);
        assert!(
            (corner[0] - 204).abs() <= 8 && (corner[2] - 204).abs() <= 8,
            "layer corner must stay backdrop grey, got {corner:?}"
        );

        // Resize: pyramids/descriptors rebuild at the new size.
        backend.resize(128, 96);
        let px = frame(
            backend,
            &[
                RenderCommand::fill_rect(Rect::new(0.0, 0.0, 128.0, 96.0), grey),
                RenderCommand::draw_lit_glass(panel, 0.0, clear, [0.0; 4], absorb, None),
            ],
        );
        let c = at_w(&px, 128, 48, 32);
        assert!(
            c[0] + 30 < c[2],
            "post-resize physical absorption must darken R at centre, got {c:?}"
        );
        let corner = at_w(&px, 128, 120, 88);
        assert!(
            (corner[0] - 204).abs() <= 8 && (corner[2] - 204).abs() <= 8,
            "post-resize far corner must stay backdrop grey, got {corner:?}"
        );
    });
}

mod part1;
mod part2;
mod part3;
