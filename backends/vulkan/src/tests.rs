//! Tests extracted from `backends/vulkan/src/lib.rs` (WP-19 pure move,
//! no behavior change).

use super::*;
use bitras_core::geometry::Rect;
use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

#[test]
fn test_vulkan_backend_create() {
    let backend = VulkanBackend::new(800, 600);
    assert_eq!(backend.surface_size(), (800, 600));
    assert!(!backend.is_initialized());
}

#[test]
fn test_vulkan_backend_init() {
    let mut backend = VulkanBackend::new(800, 600);
    if let Err(e) = backend.init() {
        eprintln!("SKIP test_vulkan_backend_init: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    assert!(backend.is_initialized());
}

/// F-158: with no window surface attached (the default), present
/// must decline cleanly so the compositor keeps the copy path --
/// never a black frame, never a panic.
#[test]
fn test_vulkan_present_without_surface_declines() {
    let mut backend = VulkanBackend::new(320, 240);
    if let Err(e) = backend.init() {
        eprintln!("SKIP test_vulkan_present_without_surface_declines: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    assert!(!backend.window_present_capable());
    assert!(!backend.present_to_window(320, 240));
    assert!(!backend.present_to_window(1, 1));
}

/// F-158 lifecycle: detach is idempotent on a backend with no attached
/// window surface and leaves the copy path intact.
#[test]
fn test_vulkan_detach_without_surface_is_noop() {
    let mut backend = VulkanBackend::new(320, 240);
    if let Err(e) = backend.init() {
        eprintln!("SKIP test_vulkan_detach_without_surface_is_noop: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    assert!(!backend.window_present_capable());
    backend.detach_window_surface();
    backend.detach_window_surface();
    assert!(!backend.window_present_capable());
    assert!(!backend.present_to_window(320, 240));
}

#[test]
fn test_vulkan_shaders_compile() {
    // Pure-CPU naga WGSL -> SPIR-V: all six stages must compile without
    // touching any GPU, so a shader typo fails fast and deterministically.
    for (entry, src) in [
        ("fullscreen", shaders::FULLSCREEN_VERT_WGSL),
        ("kawase_pass", shaders::KAWASE_FRAG_WGSL),
        ("composite", shaders::COMP_FRAG_WGSL),
        ("composite", shaders::LIT_COMP_FRAG_WGSL),
        ("phys_fs", shaders::PHYS_FRAG_WGSL),
        ("phys_down", shaders::PHYS_DOWN_FRAG_WGSL),
        ("vs_main", shaders::COLOR_VERT_WGSL),
        ("fs_main", shaders::COLOR_FRAG_WGSL),
        ("fs_main", shaders::TEXT_FRAG_WGSL),
    ] {
        let words = shaders::compile_wgsl(entry, src, (1, 6))
            .unwrap_or_else(|e| panic!("{entry} failed: {e}"));
        assert!(!words.is_empty(), "{entry} produced no SPIR-V");
        assert_eq!(words[0], 0x07230203, "{entry} missing SPIR-V magic");
    }
}

/// Stripe backdrop under a glass panel: 2px white stripes on dark,
/// continuing underneath the glass. Outside-glass contrast stays sharp;
/// under the glass the Kawase passes must smooth it away.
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

/// Discriminating readback checks shared by the GPU roundtrips:
/// non-zero frame, stripes blurred under the glass (contrast drops >=3x),
/// and a blue-shifted glass center proving the tint composite ran.
fn assert_glass_readback(px: &[u8], w: usize) {
    assert!(px.iter().any(|&b| b != 0), "frame must be non-zero");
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

/// T2.1 acceptance (discriminating): a real GPU frame with a sharp stripe
/// backdrop under a glass panel must come back (a) non-zero, (b) with the
/// stripes blurred under the glass (Kawase ran) and (c) blue-tinted at the
/// panel center (tint composite ran). Hoses without a Vulkan loader/device
/// skip loudly instead of panicking (headless-GL precedent).
#[test]
fn test_vulkan_kawase_glass_roundtrip() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP vulkan_kawase_glass_roundtrip: Vulkan init failed ({e})");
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
    assert_glass_readback(&px, 96);
}

/// Glass over a transparent frame must keep the tint's alpha. Software
/// and OpenGL compute `tint.a + backdrop.a * (1 - tint.a)`; the GPU
/// composite returned bare SDF coverage, so a 50% tint became opaque.
#[test]
fn test_vulkan_glass_transparent_backdrop_alpha() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP glass_transparent_backdrop_alpha: Vulkan init failed ({e})");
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
fn test_vulkan_glass_fresnel_edge() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP glass_fresnel_edge: Vulkan init failed ({e})");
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
fn test_vulkan_glass_preserves_draw_order() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP glass_preserves_draw_order: Vulkan init failed ({e})");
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
fn test_vulkan_mixed_radii_corners() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP mixed_radii_corners: Vulkan init failed ({e})");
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

/// Gradients used to be a white placeholder (`emit_rect_verts_gradient`
/// TODO): no stop colours, no radius. A red->green->blue ramp must hit all
/// three stops and a `[12; 4]` radius must cut the corners.
#[test]
fn test_vulkan_fill_gradient_stops_and_radius() {
    use bitras_core::color::{Gradient, GradientStop, LinearGradient};

    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP fill_gradient_stops_and_radius: Vulkan init failed ({e})");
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
fn test_vulkan_fill_rect_rounded_corners() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP fill_rect_rounded_corners: Vulkan init failed ({e})");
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
fn test_vulkan_fill_gradient_repeat_tiles() {
    use bitras_core::color::{Gradient, GradientSpread, GradientStop, LinearGradient};

    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP fill_gradient_repeat_tiles: Vulkan init failed ({e})");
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
fn test_vulkan_fill_gradient_linear_decal() {
    use bitras_core::color::{Gradient, GradientSpread, GradientStop, LinearGradient};

    let mut backend = VulkanBackend::new(100, 20);
    if let Err(e) = backend.init() {
        eprintln!("SKIP fill_gradient_linear_decal: Vulkan init failed ({e})");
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
fn test_vulkan_fill_gradient_radial_twelve_stops() {
    use bitras_core::color::{Gradient, GradientStop, RadialGradient};

    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP fill_gradient_radial_twelve_stops: Vulkan init failed ({e})");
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
fn test_vulkan_fill_gradient_radial_stops_and_radius() {
    use bitras_core::color::{Gradient, GradientStop, RadialGradient};

    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP fill_gradient_radial_stops_and_radius: Vulkan init failed ({e})");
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
fn test_vulkan_fill_gradient_sweep_angles_and_seam() {
    use bitras_core::color::{Gradient, GradientStop, SweepGradient};

    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP fill_gradient_sweep_angles_and_seam: Vulkan init failed ({e})");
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
fn test_vulkan_transformed_sweep_moves_the_seam() {
    use bitras_core::color::{Gradient, GradientStop, SweepGradient};

    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP transformed_sweep_moves_the_seam: Vulkan init failed ({e})");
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
fn test_vulkan_shadow_blur_feather() {
    use bitras_core::scene::Shadow;

    let mut backend = VulkanBackend::new(128, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP shadow_blur_feather: Vulkan init failed ({e})");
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
    // 1.5 px outside the right edge: the feather is mid-fade.
    let (r, _g, _b) = at(97, 32);
    assert!(
        r > 30 && r < 180,
        "edge must be feathered, not solid or empty: r={r}"
    );
    // 0.5 px above the top edge feathers too.
    let (r, _g, _b) = at(64, 15);
    assert!(r > 30 && r < 180, "top edge must feather: r={r}");
    // 14 px outside is past the 8 px blur.
    let (r, _g, _b) = at(110, 32);
    assert!(r < 25, "beyond blur must stay background: r={r}");
}

/// Readback orientation contract (G5): a white strip drawn at the screen
/// top must come back bright in row 0 and dark in the last row. The
/// corner tests sample y-down screen rows -- this pins that contract.
#[test]
fn test_vulkan_readback_orientation() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP readback_orientation: Vulkan init failed ({e})");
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

/// Multi-frame: tracked layouts persist across frames (frame 2 must
/// transition from frame 1's real end layouts, not from UNDEFINED).
/// Runs the same glass scene twice; both frames must be non-zero and
/// identical. Catches layout-tracking resets and per-frame leaks.
#[test]
fn test_vulkan_two_frames_stable() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP two_frames_stable: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let scene = glass_scene();
    backend.begin_frame();
    backend.execute(&scene);
    backend.end_frame();
    let (_, _, first) = backend.pixels();
    assert!(first.iter().any(|&b| b != 0), "frame 1 must be non-zero");

    backend.begin_frame();
    backend.execute(&scene);
    backend.end_frame();
    let (_, _, second) = backend.pixels();
    assert!(second.iter().any(|&b| b != 0), "frame 2 must be non-zero");
    assert_eq!(first, second, "same scene must render identically twice");
}

/// Re-init must be a safe no-op (never drop a live frame after killing
/// its device). Would previously be use-after-device-destroy UB.
#[test]
fn test_vulkan_double_init_safe() {
    let mut backend = VulkanBackend::new(64, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP double_init_safe: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    assert!(backend.init().is_ok(), "second init must succeed");
    assert!(backend.is_initialized());
    backend.begin_frame();
    backend.end_frame();
    let (_, _, px) = backend.pixels();
    assert_eq!(px.len(), 64 * 64 * 4);
}

#[test]
fn test_vulkan_backend_resize() {
    let mut backend = VulkanBackend::new(800, 600);
    backend.resize(1024, 768);
    assert_eq!(backend.surface_size(), (1024, 768));
}

#[test]
fn test_vulkan_backend_frame_lifecycle() {
    let mut backend = VulkanBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[]);
    backend.end_frame();
    // TS-5: lifecycle smoke must assert observable state.
    assert_eq!(backend.surface_size(), (100, 100));
    let (w, h, data) = backend.pixels();
    assert_eq!((w, h), (100, 100));
    assert_eq!(data.len(), 100 * 100 * 4);
}

#[test]
fn test_vulkan_backend_pixels() {
    let backend = VulkanBackend::new(10, 10);
    let (w, h, data) = backend.pixels();
    assert_eq!(w, 10);
    assert_eq!(h, 10);
    assert_eq!(data.len(), 10 * 10 * 4);
}

/// Pins the drop-order contract: Rust drops struct fields in declaration
/// order, so `frame` must live (byte-wise) BEFORE `ctx`. Reordering the
/// two fields silently reintroduces a use-after-device-destroy that
/// segfaults drivers at teardown (observed on Lavapipe + NVIDIA).
#[test]
fn test_vulkan_field_drop_order_contract() {
    assert!(
        std::mem::offset_of!(VulkanBackend, frame) < std::mem::offset_of!(VulkanBackend, ctx),
        "VulkanBackend::frame must be declared before ctx (drop order)"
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

/// Opt-in GI lit glass on the real Vulkan device: default optics match
/// the legacy composite, fluence scales the rim, per-op fluence grids
/// stay isolated within one submit, Beer-Lambert absorption darkens
/// channel-wise, and later geometry still draws on top.
#[test]
fn test_vulkan_lit_glass_optics_fluence_and_order() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP vulkan_lit_glass_optics_fluence_and_order: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    fn frame(backend: &mut VulkanBackend, cmds: &[RenderCommand]) -> Vec<u8> {
        backend.begin_frame();
        backend.execute(cmds);
        backend.end_frame();
        let (w, h, px) = backend.pixels();
        assert_eq!((w, h), (96, 64));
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
        &mut backend,
        &[
            backdrop(Color::rgba(0.10, 0.12, 0.14, 1.0)),
            RenderCommand::draw_glass(panel, 0.0, tint, [0.0; 4]),
        ],
    );
    let lit = frame(
        &mut backend,
        &[
            backdrop(Color::rgba(0.10, 0.12, 0.14, 1.0)),
            RenderCommand::draw_lit_glass(panel, 0.0, tint, [0.0; 4], GlassOptics::default(), None),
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
    let bright = frame(&mut backend, &rim_scene(None));
    let dark_rim = frame(
        &mut backend,
        &rim_scene(Some(FluenceGrid::uniform(4, 4, 0.0))),
    );
    let (eb, ed) = (at(&bright, 48, 17), at(&dark_rim, 48, 17));
    assert!(
        eb[0] > ed[0] + 20,
        "zero fluence must dim the rim (bright={eb:?} dark={ed:?})"
    );

    let left = Rect::new(8.0, 16.0, 36.0, 32.0);
    let right = Rect::new(52.0, 16.0, 36.0, 32.0);
    let two = frame(
        &mut backend,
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
        "per-op fluence textures must stay isolated (left={lp:?} right={rp:?})"
    );

    let absorbed = frame(
        &mut backend,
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
        &mut backend,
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
}
/// Full physical slab on the real Vulkan device.
#[test]
fn test_vulkan_physical_glass_absorption_shadow_ggx() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP vulkan_physical_glass: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    fn frame(backend: &mut VulkanBackend, cmds: &[RenderCommand]) -> Vec<u8> {
        backend.begin_frame();
        backend.execute(cmds);
        backend.end_frame();
        let (w, h, px) = backend.pixels();
        assert_eq!((w, h), (96, 64));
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
    use bitras_core::lighting::GlassOptics;
    let backdrop = |c: Color| RenderCommand::fill_rect(Rect::new(0.0, 0.0, 96.0, 64.0), c);
    let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
    let panel = Rect::new(24.0, 16.0, 48.0, 32.0);

    // Strong red absorption darkens R at the flat centre.
    let mut absorb_optics = GlassOptics::physical_default();
    absorb_optics.absorption_rgb_per_px = [0.02, 0.0, 0.0];
    let px = frame(
        &mut backend,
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
        &mut backend,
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
        &mut backend,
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
        &mut backend,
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
        frame(&mut backend, &cmds)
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
        &mut backend,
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
}
/// Physical glass inside a full-surface layer and after resize
/// on the real Vulkan device.
#[test]
fn test_vulkan_physical_glass_layer_resize() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP vulkan_physical_layer_resize: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    fn frame(backend: &mut VulkanBackend, cmds: &[RenderCommand]) -> Vec<u8> {
        backend.begin_frame();
        backend.execute(cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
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
        &mut backend,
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
        &mut backend,
        &[
            RenderCommand::fill_rect(Rect::new(0.0, 0.0, 128.0, 96.0), grey),
            RenderCommand::draw_lit_glass(panel, 0.0, clear, [0.0; 4], absorb, None),
        ],
    );
    let c = at(&px, 48, 32);
    assert!(
        c[0] + 30 < c[2],
        "post-resize physical absorption must darken R at centre, got {c:?}"
    );
    let corner = at_w(&px, 128, 120, 88);
    assert!(
        (corner[0] - 204).abs() <= 8 && (corner[2] - 204).abs() <= 8,
        "post-resize far corner must stay backdrop grey, got {corner:?}"
    );
}
