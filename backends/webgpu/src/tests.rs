//! Tests extracted from `backends/webgpu/src/lib.rs` (WP-19 pure move,
//! no behavior change).

use super::*;

/// Serialize GPU tests in this binary. Each test builds its own wgpu
/// instance/device; concurrent Lavapipe/Vulkan instance creation and
/// teardown has intermittently segfaulted on CI (Mesa 26.2.4). Holding one
/// lock for the whole test also covers tests that keep a probe backend alive
/// while building a second backend.
fn gpu_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static GPU_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn test_kawase_wgsl_parses() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    // Validate the shared Kawase shader with naga's WGSL front end so a
    // typo cannot ship into the pipeline build-out.
    let module =
        wgpu::naga::front::wgsl::parse_str(KAWASE_WGSL).expect("KAWASE_WGSL must be valid WGSL");
    assert_eq!(module.entry_points.len(), 1);
    assert_eq!(
        module.entry_points[0].stage,
        wgpu::naga::ShaderStage::Fragment
    );
}

#[test]
fn test_fullscreen_wgsl_parses() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let module = wgpu::naga::front::wgsl::parse_str(FULLSCREEN_WGSL)
        .expect("FULLSCREEN_WGSL must be valid WGSL");
    assert_eq!(module.entry_points.len(), 1);
    assert_eq!(
        module.entry_points[0].stage,
        wgpu::naga::ShaderStage::Vertex
    );
}

#[test]
fn test_composite_wgsl_parses() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let module = wgpu::naga::front::wgsl::parse_str(COMPOSITE_WGSL)
        .expect("COMPOSITE_WGSL must be valid WGSL");
    assert_eq!(module.entry_points.len(), 1);
    assert_eq!(
        module.entry_points[0].stage,
        wgpu::naga::ShaderStage::Fragment
    );
}

/// W2 follow-up: `copy_framebuffer` must accept exactly the published
/// frame length and refuse (never panic on) any other size, including
/// zero-size surfaces with and without a GPU pipe.
#[test]
fn test_webgpu_copy_framebuffer_size_guard() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    // No GPU pipe: dst must match the max(1) zero fallback exactly.
    let backend = WebGpuBackend::new(0, 0);
    let mut one_px = [0u8; 4];
    assert!(backend.copy_framebuffer(&mut one_px));
    let mut too_big = [0u8; 8];
    assert!(!backend.copy_framebuffer(&mut too_big));

    let mut backend = WebGpuBackend::new(64, 48);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP webgpu_copy_framebuffer_size_guard: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    // Zero-size resize: still exactly one published texel, no panic.
    backend.resize(0, 0);
    let mut one_px = [0u8; 4];
    assert!(backend.copy_framebuffer(&mut one_px));
    let mut too_big = [0u8; 8];
    assert!(!backend.copy_framebuffer(&mut too_big));

    backend.resize(64, 48);
    backend.begin_frame();
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 64.0, 48.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    backend.end_frame();
    let mut rgba = vec![0u8; 64 * 48 * 4];
    assert!(backend.copy_framebuffer(&mut rgba), "exact-size copy");
    let i = (24 * 64 + 32) * 4;
    assert!(
        rgba[i] > 200 && rgba[i + 1] < 40,
        "red center pixel: {:?}",
        &rgba[i..i + 4]
    );
    let mut short = vec![0u8; 64 * 48 * 4 - 4];
    assert!(!backend.copy_framebuffer(&mut short), "short dst refused");
}

/// B-010: the WebGPU backend must offer the offscreen screenshot
/// surface the compositor's `screenshot` asks for, and read pixels back
/// from it. Hosts without an adapter skip explicitly (same precedent as
/// the headless-GL tests).
#[test]
fn test_webgpu_offscreen_screenshot_surface() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(64, 48);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP webgpu_offscreen_screenshot_surface: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }

    let mut shot = backend
        .new_offscreen(20, 10)
        .expect("webgpu offscreen surface");
    assert_eq!(shot.surface_size(), (20, 10));
    shot.begin_frame();
    shot.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 20.0, 10.0),
        Color::rgba(0.0, 1.0, 0.0, 1.0),
    )]);
    shot.end_frame();

    let mut rgba = vec![0u8; 20 * 10 * 4];
    assert!(shot.copy_framebuffer(&mut rgba), "offscreen readback");
    let i = (5 * 20 + 5) * 4;
    assert!(
        rgba[i + 1] > 200 && rgba[i] < 40 && rgba[i + 3] == 255,
        "green screenshot pixel: {:?}",
        &rgba[i..i + 4]
    );
}

/// T2.1 acceptance (discriminating): a real GPU frame with a sharp stripe
/// backdrop under a glass panel must come back (a) non-zero, (b) with the
/// stripes blurred under the glass (Kawase ran) and (c) blue-tinted at the
/// panel center (tint composite ran). Hosts without any adapter (not even
/// a software fallback) skip explicitly -- same precedent as headless-GL.
#[test]
fn test_gpu_kawase_glass_roundtrip() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP gpu_kawase_glass_roundtrip: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    assert!(backend.is_initialized());

    backend.begin_frame();
    backend.execute(&glass_scene());
    backend.end_frame();

    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    assert_eq!(px.len(), 96 * 64 * 4);
    assert_glass_readback(
        &px,
        96,
        backend
            .gpu_error()
            .map(|e| format!(": {e}"))
            .unwrap_or_default(),
    );
}

/// Glass over a transparent frame must keep the tint's alpha. Software
/// and OpenGL compute `tint.a + backdrop.a * (1 - tint.a)`; the GPU
/// composite returned bare SDF coverage, so a 50% tint became opaque.
#[test]
fn test_webgpu_glass_transparent_backdrop_alpha() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP glass_transparent_backdrop_alpha: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![RenderCommand::draw_glass(
        Rect::new(20.0, 16.0, 56.0, 32.0),
        0.0,
        Color::rgba(0.50, 0.25, 0.10, 0.5),
        [0.0; 4],
    )];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, _, px) = backend.pixels();
    let a = px[(32 * w as usize + 48) * 4 + 3];
    assert!(
        (100..=155).contains(&a),
        "half-transparent glass over a transparent frame must stay half-transparent, got a={a}"
    );
}

/// `Material::Glass` promises a fresnel border. The GPU composite tinted
/// the flat interior but skipped the edge lift, leaving rounded corners
/// without the bright rim software/OpenGL draw.
#[test]
fn test_webgpu_glass_fresnel_edge() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP glass_fresnel_edge: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::draw_glass(
            Rect::new(20.0, 16.0, 56.0, 32.0),
            0.0,
            Color::rgba(0.90, 0.90, 0.90, 0.5),
            [16.0; 4],
        ),
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, _, px) = backend.pixels();
    let w = w as usize;
    let red = |x: usize, y: usize| px[(y * w + x) * 4] as i32;
    let edge = red(48, 17);
    let interior = red(48, 32);
    assert!(
        edge > interior + 15,
        "fresnel rim must lift the straight edge (edge={edge} interior={interior})"
    );
}

/// Painter's order: a node issued after the glass panel must be drawn on
/// top of it, not blurred underneath. The GPU recorder used to draw every
/// vector before the composites, so an opaque red square after the panel
/// came back tinted at half strength.
#[test]
fn test_webgpu_glass_preserves_draw_order() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP glass_preserves_draw_order: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::draw_glass(
            Rect::new(20.0, 16.0, 56.0, 32.0),
            0.0,
            Color::rgba(0.0, 0.0, 0.0, 0.5),
            [0.0; 4],
        ),
        RenderCommand::fill_rect(
            Rect::new(40.0, 24.0, 16.0, 16.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, _, px) = backend.pixels();
    let r = px[(32 * w as usize + 48) * 4] as i32;
    assert!(
        r > 240,
        "red square after the glass must stay opaque on top, got r={r}"
    );
}

/// G5 م.ز.3 acceptance (mixed radii): a `[16,16,0,0]` glass panel must cut
/// round top corners and keep square bottom ones through the vec4 path.
/// Samples sit outside the AA edge; 2x2 majority tolerates one stray.
/// Discriminating: the old scalar cut fails the bottom assertions.
#[test]
fn test_webgpu_mixed_radii_corners() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP mixed_radii_corners: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::draw_glass(
            Rect::new(20.0, 4.0, 60.0, 56.0),
            16.0,
            Color::rgba(0.70, 0.85, 0.90, 0.35),
            [16.0, 16.0, 0.0, 0.0],
        ),
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let w = w as usize;
    let tinted = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        px[i + 2] > px[i] + 4
    };
    let count = |pts: [(usize, usize); 4]| pts.iter().filter(|&&(x, y)| tinted(x, y)).count();
    // Round top: arc triangles stay backdrop.
    assert!(
        count([(21, 5), (22, 5), (21, 6), (22, 6)]) <= 1,
        "round TL must cut"
    );
    assert!(
        count([(76, 5), (77, 5), (76, 6), (77, 6)]) <= 1,
        "round TR must cut"
    );
    // Square bottom: same triangles keep the glass tint.
    assert!(
        count([(22, 57), (23, 57), (22, 56), (23, 56)]) >= 3,
        "square BL must keep glass"
    );
    assert!(
        count([(76, 57), (77, 57), (76, 56), (77, 56)]) >= 3,
        "square BR must keep glass"
    );
}

/// Gradients used to be a white placeholder (`emit_gradient_verts` TODO):
/// no stop colours, no radius. A red->green->blue ramp must hit all three
/// stops and a `[12; 4]` radius must cut the corners.
#[test]
fn test_webgpu_fill_gradient_stops_and_radius() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, GradientStop, LinearGradient};

    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP fill_gradient_stops_and_radius: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let stops = vec![
        GradientStop {
            offset: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        },
        GradientStop {
            offset: 0.5,
            color: Color::rgba(0.0, 1.0, 0.0, 1.0),
        },
        GradientStop {
            offset: 1.0,
            color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        },
    ];
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::FillGradient {
            rect: Rect::new(16.0, 8.0, 64.0, 48.0),
            gradient: Gradient::Linear(LinearGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                start: (16.0, 32.0),
                end: (80.0, 32.0),
                stops,
                dither: false,
            }),
            border_radius: [12.0; 4],
        },
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };

    let (r, g, _b) = at(20, 32);
    assert!(r > 170 && g < 120, "left ramp must be red: ({r},{g})");
    let (r, g, b) = at(48, 32);
    assert!(
        g > 170 && r < 100 && b < 100,
        "middle stop must be green: ({r},{g},{b})"
    );
    let (r, g, b) = at(76, 32);
    assert!(b > 170 && g < 120, "right ramp must be blue: ({r},{g},{b})");
    let (r, g, b) = at(16, 8);
    assert!(
        r < 40 && g < 40 && b < 40,
        "rounded corner must stay background: ({r},{g},{b})"
    );
    let (r, _g, _b) = at(17, 32);
    assert!(r > 170, "left edge midpoint must stay filled");
}

/// Solid rounded rects also ignored `border_radius` on this backend.
#[test]
fn test_webgpu_fill_rect_rounded_corners() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP fill_rect_rounded_corners: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::fill_rect_rounded(
            Rect::new(20.0, 10.0, 56.0, 44.0),
            Color::rgba(0.9, 0.2, 0.2, 1.0),
            [14.0; 4],
        ),
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };
    let (r, g, b) = at(20, 10);
    assert!(
        r < 40 && g < 40 && b < 40,
        "rounded corner must stay background: ({r},{g},{b})"
    );
    let (r, g, b) = at(48, 32);
    assert!(
        r > 180 && g < 100,
        "centre must be the fill colour: ({r},{g},{b})"
    );
    let (r, _g, _b) = at(21, 32);
    assert!(r > 180, "left edge midpoint must stay filled");
}

/// F-020: linear `spread=Repeat` tiles through the shared CPU mesh:
/// past the vector end (x=48) the ramp restarts instead of padding blue.
#[test]
fn test_webgpu_fill_gradient_repeat_tiles() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, GradientSpread, GradientStop, LinearGradient};

    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP fill_gradient_repeat_tiles: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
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
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::FillGradient {
            rect: Rect::new(16.0, 8.0, 64.0, 48.0),
            gradient: Gradient::Linear(LinearGradient {
                start: (16.0, 32.0),
                end: (48.0, 32.0),
                spread: GradientSpread::Repeat,
                interp: bitras_core::color::InterpSpace::Srgb,
                stops,
                dither: false,
            }),
            border_radius: [0.0; 4],
        },
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 2] as i32)
    };
    // x=44: t=0.875, first tile near blue.
    let (r, b) = at(44, 32);
    assert!(
        b > 150 && r < 110,
        "first tile must approach blue: ({r},{b})"
    );
    // x=52: t=1.125 -> wraps to 0.125, near red again.
    let (r, b) = at(52, 32);
    assert!(
        r > 150 && b < 110,
        "repeat must restart the ramp: ({r},{b})"
    );
    // x=76: t=1.875 -> wraps to 0.875, near blue again.
    let (r, b) = at(76, 32);
    assert!(
        b > 150 && r < 110,
        "second tile must approach blue: ({r},{b})"
    );
}

/// Radial gradients were the same white placeholder. The polar mesh must
/// hit the centre stop, the mid ring and the Pad colour beyond the radius,
/// and the rounded outline must cut the corner.
/// F-042: Decal linear gradient paints only inside the domain
/// strip (core mesh path); outside stays transparent.
#[test]
fn test_webgpu_fill_gradient_linear_decal() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, GradientSpread, GradientStop, LinearGradient};

    let mut backend = WebGpuBackend::new(100, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP fill_gradient_linear_decal: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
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
    let cmds = vec![RenderCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 100.0, 20.0),
        gradient: Gradient::Linear(LinearGradient {
            spread: GradientSpread::Decal,
            interp: bitras_core::color::InterpSpace::Srgb,
            start: (25.0, 0.0),
            end: (75.0, 0.0),
            stops,
            dither: false,
        }),
        border_radius: [0.0; 4],
    }];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (100, 20));
    let at = |x: usize, y: usize| {
        let i = (y * 100 + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    assert_eq!(at(10, 10).3, 0, "outside the decal domain must stay clear");
    let mid = at(50, 10);
    assert!(
        mid.0 > 80 && mid.2 > 80,
        "domain midpoint must blend red/blue: {mid:?}"
    );
    assert_eq!(at(90, 10).3, 0, "outside the decal domain must stay clear");
}

/// F-041: a 12-stop radial gradient retains stops past the old
/// 8-stop cap (mesh path) -- beyond the radius the Pad color must
/// be the red 12th stop.
#[test]
fn test_webgpu_fill_gradient_radial_twelve_stops() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, GradientStop, RadialGradient};

    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP fill_gradient_radial_twelve_stops: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let stops: Vec<GradientStop> = (0..12)
        .map(|i| {
            let v = i as f32 / 11.0;
            GradientStop {
                offset: v,
                color: if i == 11 {
                    Color::rgba(1.0, 0.0, 0.0, 1.0)
                } else {
                    Color::rgba(v, v, v, 1.0)
                },
            }
        })
        .collect();
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 96.0, 64.0),
            gradient: Gradient::Radial(RadialGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                center: (48.0, 32.0),
                radius: 20.0,
                focal_radius: 0.0,
                focal_center: (48.0, 32.0),
                stops,
                dither: false,
            }),
            border_radius: [0.0; 4],
        },
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let i = (32 * 96 + 90) * 4;
    assert!(
        px[i] > 200 && px[i + 1] < 80 && px[i + 2] < 80,
        "12th stop (red) must pad beyond the radius: ({},{},{})",
        px[i],
        px[i + 1],
        px[i + 2]
    );
}

#[test]
fn test_webgpu_fill_gradient_radial_stops_and_radius() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, GradientStop, RadialGradient};

    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP fill_gradient_radial_stops_and_radius: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let stops = vec![
        GradientStop {
            offset: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        },
        GradientStop {
            offset: 0.5,
            color: Color::rgba(0.0, 1.0, 0.0, 1.0),
        },
        GradientStop {
            offset: 1.0,
            color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        },
    ];
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 96.0, 64.0),
            gradient: Gradient::Radial(RadialGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                center: (48.0, 32.0),
                radius: 20.0,
                focal_radius: 0.0,
                focal_center: (48.0, 32.0),
                stops,
                dither: false,
            }),
            border_radius: [16.0; 4],
        },
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };

    let (r, g, b) = at(48, 32);
    assert!(
        r > 200 && g < 60 && b < 60,
        "centre must be red: ({r},{g},{b})"
    );
    let (r, g, b) = at(58, 32);
    assert!(
        g > 180 && r < 80 && b < 60,
        "half-radius must be green: ({r},{g},{b})"
    );
    let (r, g, b) = at(90, 32);
    assert!(
        b > 200 && r < 60,
        "beyond radius must be Pad blue: ({r},{g},{b})"
    );
    let (r, g, b) = at(1, 1);
    assert!(
        r < 40 && g < 40 && b < 40,
        "rounded corner must stay background: ({r},{g},{b})"
    );
}

/// Sweep gradients are the missing portable gradient kind. The shared
/// polar mesh must place the start at +X, run clockwise through the
/// quadrants, pad outside the arc and keep the seam hard.
#[test]
fn test_webgpu_fill_gradient_sweep_angles_and_seam() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, GradientStop, SweepGradient};

    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP fill_gradient_sweep_angles_and_seam: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let stops = vec![
        GradientStop {
            offset: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        },
        GradientStop {
            offset: 0.25,
            color: Color::rgba(0.0, 1.0, 0.0, 1.0),
        },
        GradientStop {
            offset: 0.5,
            color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        },
        GradientStop {
            offset: 0.75,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        },
    ];
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 96.0, 64.0),
            gradient: Gradient::Sweep(SweepGradient {
                center: (48.0, 32.0),
                start_angle: 0.0,
                end_angle: std::f32::consts::TAU,
                interp: bitras_core::color::InterpSpace::Srgb,
                stops,
                dither: false,
            }),
            border_radius: [16.0; 4],
        },
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };

    let (r, g, b) = at(80, 28);
    assert!(
        r > 200 && g > 200 && b > 200,
        "above seam pads to white: ({r},{g},{b})"
    );
    let (r, g, b) = at(80, 36);
    assert!(
        r > 200 && g < 60 && b < 40,
        "below seam starts red: ({r},{g},{b})"
    );
    let (r, g, b) = at(48, 56);
    assert!(
        g > 200 && r < 60 && b < 60,
        "quarter turn is green: ({r},{g},{b})"
    );
    let (r, g, b) = at(16, 32);
    assert!(
        b > 200 && r < 60 && g < 60,
        "half turn is blue: ({r},{g},{b})"
    );
    let (r, g, b) = at(48, 8);
    assert!(
        r > 200 && g > 200 && b > 200,
        "three-quarter turn is white: ({r},{g},{b})"
    );
    let (r, g, b) = at(2, 2);
    assert!(
        r < 40 && g < 40 && b < 40,
        "rounded corner stays background: ({r},{g},{b})"
    );
}

/// The seam moves with a rotated node: local +X points down, and the two
/// sides of the seam stay the first and last stops.
#[test]
fn test_webgpu_transformed_sweep_moves_the_seam() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, GradientStop, SweepGradient};

    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP transformed_sweep_moves_the_seam: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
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
    let transform = [
        0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 80.0, -16.0, 0.0, 1.0,
    ];
    let cmds = vec![RenderCommand::FillGradientTransformed {
        rect: Rect::new(0.0, 0.0, 96.0, 64.0),
        gradient: Gradient::Sweep(SweepGradient {
            center: (48.0, 32.0),
            start_angle: 0.0,
            end_angle: std::f32::consts::TAU,
            interp: bitras_core::color::InterpSpace::Srgb,
            stops,
            dither: false,
        }),
        border_radius: [0.0; 4],
        transform,
    }];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };
    let (r, g, b) = at(44, 56);
    assert!(
        r > 200 && b < 60,
        "start side of seam is red: ({r},{g},{b})"
    );
    let (r, g, b) = at(52, 56);
    assert!(b > 200 && r < 60, "end side of seam is blue: ({r},{g},{b})");
    let (r, g, b) = at(76, 32);
    assert!(
        b > 180 && r < 80,
        "rotated quarter is mostly blue: ({r},{g},{b})"
    );
}

/// Shadows used to be a hard rect: `blur_radius` never reached the pixels.
/// Raven's reference model is an SDF feather
/// (`1 - smoothstep(-blur, blur, d)`), so a shadow must be partially
/// blended just outside the edge, opaque at the centre, and absent beyond
/// `blur`. The old solid rect leaves the outside pixel at the background.
#[test]
fn test_webgpu_shadow_blur_feather() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::scene::Shadow;

    let mut backend = WebGpuBackend::new(128, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP shadow_blur_feather: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 128.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::draw_shadow(
            Rect::new(32.0, 16.0, 64.0, 32.0),
            Shadow {
                color: Color::rgba(1.0, 0.0, 0.0, 0.8),
                offset: (0.0, 0.0),
                blur_radius: 8.0,
                style: bitras_core::scene::MaskStyle::Normal,
            },
        ),
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (128, 64));
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };

    let (r, g, _b) = at(64, 32);
    assert!(r > 180 && g < 30, "shadow centre must be red: ({r},{g})");
    let (r, _g, _b) = at(97, 32);
    assert!(
        r > 30 && r < 180,
        "edge must be feathered, not solid or empty: r={r}"
    );
    let (r, _g, _b) = at(64, 15);
    assert!(r > 30 && r < 180, "top edge must feather: r={r}");
    let (r, _g, _b) = at(110, 32);
    assert!(r < 25, "beyond blur must stay background: r={r}");
}

/// Readback orientation contract (G5): a white strip drawn at the screen
/// top must come back bright in row 0 and dark in the last row. The
/// corner tests sample y-down screen rows -- this pins that contract.
#[test]
fn test_webgpu_readback_orientation() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP readback_orientation: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 8.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ),
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let (w, h) = (w as usize, h as usize);
    let row_sum = |y: usize| (0..w).map(|x| px[(y * w + x) * 4] as u32).sum::<u32>();
    assert!(
        row_sum(0) > row_sum(h - 1) + 96 * 128,
        "row 0 must be the bright screen top"
    );
}

/// Stripe backdrop under a glass panel shared with the Vulkan roundtrip:
/// 2px white stripes on dark under the glass -- outside stays sharp, inside
/// must be blurred by Kawase and blue-shifted by the tint composite.
fn glass_scene() -> Vec<RenderCommand> {
    let mut cmds = vec![RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 96.0, 64.0),
        Color::rgba(0.04, 0.04, 0.04, 1.0),
    )];
    for sx in [18, 30, 42, 54, 66] {
        cmds.push(RenderCommand::fill_rect(
            Rect::new(sx as f32, 0.0, 2.0, 64.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ));
    }
    cmds.push(RenderCommand::draw_glass(
        Rect::new(20.0, 4.0, 60.0, 56.0),
        16.0,
        Color::rgba(0.70, 0.85, 0.90, 0.35),
        [8.0; 4],
    ));
    cmds
}

fn ch(px: &[u8], w: usize, x: usize, y: usize, c: usize) -> u8 {
    px[(y * w + x) * 4 + c]
}

/// Mean |green-channel delta| between horizontally adjacent pixels on row
/// `y` over `[x0, x1)` -- high on sharp edges, low under blur.
/// Min-max range of green channel on row `y` over `[x0, x1)`.
/// Captures the full stripe-amplitude crush under Kawase (the old
/// adjacent-difference metric was inflated by the expected residual
/// wave and the mask antialias edge).
fn row_range(px: &[u8], w: usize, y: usize, x0: usize, x1: usize) -> f32 {
    let (mut lo, mut hi) = (u8::MAX, 0u8);
    for x in x0..x1 {
        let g = ch(px, w, x, y, 1);
        lo = lo.min(g);
        hi = hi.max(g);
    }
    (hi.saturating_sub(lo)) as f32
}

fn assert_glass_readback(px: &[u8], w: usize, gpu_note: String) {
    assert!(
        px.iter().any(|&b| b != 0),
        "GPU frame must be non-zero (init ok but readback empty){gpu_note}"
    );
    // Outside: bare 2px stripe (sx=18), full contrast preserved.
    let outside = row_range(px, w, 32, 17, 20);
    // Inside: centre of glass, clear of mask antialias edge (~28..71).
    let inside = row_range(px, w, 32, 30, 36);
    assert!(
        outside > 100.0,
        "backdrop must be high-contrast: outside={outside}"
    );
    assert!(
        inside * 3.0 < outside,
        "Kawase must crush the stripes (inside={inside:.2} vs outside={outside:.2})"
    );
    let ci = (32 * w + 48) * 4;
    assert!(
        px[ci + 2] > px[ci] + 4,
        "glass center must be blue-tinted (b={} r={})",
        px[ci + 2],
        px[ci]
    );
}

// WP-19: tests split continues in `part3`.
mod part1;
mod part2;
fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Path2D {
    let mut path = Path2D::new();
    path.move_to(x, y)
        .line_to(x + w, y)
        .line_to(x + w, y + h)
        .line_to(x, y + h)
        .close();
    path
}

// WP-19: remaining tests split into submodules (pure move).

mod part3;
