//! tests split part 3 (WP-19 pure move).

use super::*;

#[test]
fn test_webgpu_backend_create() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let backend = WebGpuBackend::new(800, 600);
    assert_eq!(backend.surface_size(), (800, 600));
    assert!(!backend.is_initialized());
}

#[test]
fn test_webgpu_backend_resize() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(800, 600);
    backend.resize(1024, 768);
    assert_eq!(backend.surface_size(), (1024, 768));
}

/// F-209 lifecycle: detach is safe and idempotent with or without a GPU
/// pipe / attached window surface, and leaves the copy path intact.
#[test]
fn test_webgpu_detach_without_surface_is_noop() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(64, 48);
    backend.detach_window_surface();
    backend.detach_window_surface();
    assert!(!backend.window_present_capable());
    assert!(!backend.present_to_window(64, 48));

    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP webgpu_detach_without_surface_is_noop: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    backend.detach_window_surface();
    backend.detach_window_surface();
    assert!(!backend.window_present_capable());
    assert!(!backend.present_to_window(64, 48));
    backend.begin_frame();
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 64.0, 48.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    backend.end_frame();
    let mut rgba = vec![0u8; 64 * 48 * 4];
    assert!(
        backend.copy_framebuffer(&mut rgba),
        "copy path stays usable"
    );
}

#[test]
fn test_webgpu_backend_frame_lifecycle() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(100, 100);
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
fn test_webgpu_backend_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let backend = WebGpuBackend::new(10, 10);
    let (w, h, data) = backend.pixels();
    assert_eq!(w, 10);
    assert_eq!(h, 10);
    assert_eq!(data.len(), 10 * 10 * 4);
}

#[test]
fn test_webgpu_shader_source() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let source = WebGpuBackend::shader_source();
    assert!(source.contains("@vertex"));
    assert!(source.contains("@fragment"));
    assert!(source.contains("vs_main"));
    assert!(source.contains("fs_main"));
}

#[test]
fn test_webgpu_backend_execute_fill_rect() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(100, 100);
    backend.begin_frame();
    let cmds = vec![RenderCommand::fill_rect(
        Rect::new(10.0, 10.0, 50.0, 50.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )];
    backend.execute(&cmds);
    assert!(!backend.vertices.is_empty());
    backend.end_frame();
}

#[test]
fn test_webgpu_fill_path_emits_verts() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut path = Path2D::new();
    path.move_to(10.0, 10.0);
    path.line_to(90.0, 10.0);
    path.line_to(50.0, 90.0);
    path.close();

    let mut backend = WebGpuBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[RenderCommand::fill_path(
        path,
        Color::rgba(0.0, 1.0, 0.0, 1.0),
        bitras_core::scene::ClipRule::NonZero,
    )]);
    assert!(
        !backend.vertices.is_empty(),
        "fill_path should emit tessellated vertices"
    );
}

#[test]
fn test_webgpu_nearest_image_op_flag() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let id =
        bitras_core::image_store::register_image(2, 2, vec![255u8; 16]).expect("valid test image");
    let mut backend = WebGpuBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[RenderCommand::draw_image_styled(
        Rect::new(0.0, 0.0, 8.0, 8.0),
        bitras_core::resources::handle::ImageHandle(id),
        1.0,
        0.0,
        bitras_core::scene::ImageFilter::Nearest,
    )]);
    assert_eq!(backend.image_ops.len(), 1);
    assert!(backend.image_ops[0].nearest);
}

#[test]
fn test_webgpu_underline_emits_white_texel_quad() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[RenderCommand::DrawTextRun {
        text: "AB".to_string(),
        rect: Rect::new(0.0, 0.0, 64.0, 32.0),
        font: bitras_core::resources::handle::FontDescriptor::new("sans-serif", 400, 0),
        font_size: 16.0,
        color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        horizontal_align: bitras_core::scene::TextAlign::Left,
        vertical_align: bitras_core::scene::VerticalAlign::Top,
        direction: bitras_core::scene::TextDirection::Auto,
        line_height: None,
        wrapping: bitras_core::scene::TextWrap::None,
        letter_spacing: 0.0,
        ellipsize: bitras_core::scene::EllipsizeMode::Off,
        spans: vec![bitras_core::scene::TextSpan {
            text: "AB".into(),
            font: bitras_core::resources::handle::FontDescriptor::new("sans-serif", 400, 0),
            underline: true,
            ..Default::default()
        }],
        fill_gradient: None,
        sdf: false,
        hinting: Default::default(),
        pattern_fill: Default::default(),
    }]);
    let white_uv = 0.5 / 1024.0;
    assert!(
        backend
            .text
            .text_vertices
            .iter()
            .any(|v| (*v - white_uv).abs() < 1e-9),
        "underline must emit a solid quad sampling the reserved white texel"
    );
}

#[test]
fn test_webgpu_draw_svg_emits_path_vertices() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <rect x="10" y="10" width="80" height="80" fill="#ff0000"/>
        </svg>"##,
    )
    .unwrap();
    let mut backend = WebGpuBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[RenderCommand::draw_svg(
        Rect::new(0.0, 0.0, 100.0, 100.0),
        doc,
        0.0,
    )]);
    assert!(
        !backend.vertices.is_empty(),
        "DrawSvg must tessellate solid SVG shapes instead of dropping them"
    );
}

/// F-030: SVG text baseline anchoring (glyph ink ends at the baseline).
#[cfg(feature = "svg-text")]
#[test]
fn test_webgpu_svg_text_baseline_placement() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(80, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_text_baseline_placement: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40"><text x="10" y="20" font-size="16" fill="#ff0000">H</text></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 80.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (80, 40));
    let ink_rows: Vec<usize> = (0..40usize)
        .filter(|&y| (0..80usize).any(|x| px[(y * 80 + x) * 4] > 150))
        .collect();
    assert!(!ink_rows.is_empty(), "glyph must paint");
    let (top, bottom) = (*ink_rows.first().unwrap(), *ink_rows.last().unwrap());
    assert!(
        bottom <= 21,
        "ink must end at the baseline (20), got bottom row {bottom}"
    );
    assert!(
        (4..=13).contains(&top),
        "cap top should sit ~11px above the baseline, got {top}"
    );
}

/// F-029: non-scaling-stroke keeps ~3px device thickness under a
/// 2x viewBox fit (scaling twin ~6px).
#[test]
fn test_webgpu_svg_non_scaling_stroke() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(80, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP svg_non_scaling_stroke: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let thickness = |svg: &str| {
        let doc = bitras_core::svg::SvgDocument::parse(svg).unwrap();
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
            rect: Rect::new(0.0, 0.0, 80.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = WebGpuBackend::new(80, 40);
        if pollster::block_on(backend.init()).is_err() {
            return None;
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_w, _h, px) = backend.pixels();
        Some(
            (0..40usize)
                .filter(|&y| {
                    let i = (y * 80 + 40) * 4;
                    px[i] < 80 && px[i + 3] > 128
                })
                .count(),
        )
    };
    let scaling = thickness(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><path d="M5 10 H35" stroke="#000000" stroke-width="3" fill="none"/></svg>"##,
    );
    let non_scaling = thickness(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><path d="M5 10 H35" stroke="#000000" stroke-width="3" fill="none" vector-effect="non-scaling-stroke"/></svg>"##,
    );
    // TS-4: init failure inside the closure is an explicit skip
    // (strict) or a hard failure (probe already succeeded), never a
    // fake zero thickness.
    let (scaling, non_scaling) = match (scaling, non_scaling) {
        (Some(s), Some(n)) => (s, n),
        _ => {
            if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
                panic!("BITRAS_STRICT_GPU_TESTS: second GPU init failed");
            }
            eprintln!("SKIP svg_non_scaling_stroke: second GPU init failed");
            return;
        }
    };
    assert!(scaling >= 5, "scaled stroke should be ~6px, got {scaling}");
    assert!(
        (2..=4).contains(&non_scaling),
        "non-scaling stroke should stay ~3px, got {non_scaling}"
    );
    assert!(non_scaling < scaling);
}

/// F-036: feFlood paints via FillRect on every backend (native);
/// feOffset composites through isolated layers (F-039) -- the
/// original spot is vacated and the rect paints shifted.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_flood_and_offset() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_flood_and_offset: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |svg: &str| {
        let doc = bitras_core::svg::SvgDocument::parse(svg).unwrap();
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = WebGpuBackend::new(60, 40);
        if pollster::block_on(backend.init()).is_err() {
            return Vec::new();
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        backend.pixels().2
    };
    let _ = &mut backend;
    let flooded = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="fl"><feFlood flood-color="#00ff00"/></filter></defs><circle cx="30" cy="20" r="8" fill="#ff0000" filter="url(#fl)"/></svg>"##,
    );
    let ci = (12 * 60 + 22) * 4;
    assert!(
        flooded[ci + 1] > 200 && flooded[ci + 3] == 255,
        "feFlood region corner paints green natively"
    );
    let shifted = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="of"><feOffset dx="10" dy="5"/></filter></defs><rect x="10" y="10" width="20" height="10" fill="#ff0000" filter="url(#of)"/></svg>"##,
    );
    let oi = (15 * 60 + 15) * 4;
    assert_eq!(
        shifted[oi + 3],
        0,
        "offset vacates the original spot on WebGPU layers"
    );
    let mi = (20 * 60 + 35) * 4;
    assert!(
        shifted[mi] > 200 && shifted[mi + 3] == 255,
        "offset rect paints at +10/+5 on WebGPU"
    );
}

/// F-039: feGaussianBlur now blurs through the isolated layer on
/// WebGPU (Kawase ping-pong + composite).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_gaussian_blur_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_gaussian_blur_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><filter id="b"><feGaussianBlur stdDeviation="3"/></filter></defs><rect x="20" y="0" width="20" height="20" fill="#ff0000" filter="url(#b)"/></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 20));
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i], px[i + 3])
    };
    let halo = at(41, 10);
    assert!(
        halo.1 > 25 && halo.0 > 20,
        "feGaussianBlur halo must bleed past the edge: {halo:?}"
    );
    let core = at(30, 10);
    assert!(
        core.0 > 200 && core.1 == 255,
        "rect core stays red: {core:?}"
    );
    // Even pass count (sigma 6 -> blur 12 -> 2 Kawase passes): the
    // ping-pong lands back in the layer target, so the halo must
    // still bleed past the edge.
    let mut backend2 = WebGpuBackend::new(60, 20);
    if pollster::block_on(backend2.init()).is_ok() {
        let doc = bitras_core::svg::SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><filter id="b"><feGaussianBlur stdDeviation="6"/></filter></defs><rect x="20" y="0" width="20" height="20" fill="#ff0000" filter="url(#b)"/></svg>"##,
        )
        .unwrap();
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 20.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        backend2.begin_frame();
        backend2.execute(&cmds);
        backend2.end_frame();
        let (_, _, px2) = backend2.pixels();
        let i = (10 * 60 + 41) * 4;
        let halo2 = (px2[i], px2[i + 3]);
        assert!(
            halo2.1 > 15 && halo2.0 > 10,
            "even-pass blur halo must bleed past the edge: {halo2:?}"
        );
    } else if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
        // TS-3: a failed second init must not silently drop coverage.
        panic!("BITRAS_STRICT_GPU_TESTS: second backend init failed (blur coverage skipped)");
    } else {
        eprintln!("SKIP even-pass blur: second GPU init failed");
    }
}

/// F-039: luminance mask now composites on WebGPU (mask target +
/// F-052: alpha mask paints under black mask content (WebGPU).
#[test]
fn test_webgpu_svg_alpha_mask_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_alpha_mask_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><mask id="m" mask-type="alpha" maskUnits="userSpaceOnUse" x="0" y="0" width="60" height="20"><rect x="0" y="0" width="30" height="20" fill="#ffffff"/><rect x="30" y="0" width="30" height="20" fill="#000000"/></mask></defs><rect x="0" y="0" width="60" height="20" fill="#ff0000" mask="url(#m)"/></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 20));
    for x in [15usize, 45usize] {
        let i = (10 * 60 + x) * 4;
        assert!(
            px[i] > 200 && px[i + 3] == 255,
            "alpha mask must paint at x={x}: ({},{},{},{})",
            px[i],
            px[i + 1],
            px[i + 2],
            px[i + 3]
        );
    }
}

/// multiply in the blit pass).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_mask_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_mask_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="30" height="20"><rect width="30" height="20" fill="#ffffff"/></mask></defs><rect x="0" y="0" width="60" height="20" fill="#ff0000" mask="url(#m)"/></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 20));
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i], px[i + 3])
    };
    let (r, a) = at(15, 10);
    assert!(r > 200 && a == 255, "inside mask must paint: ({r},{a})");
    let (r, a) = at(45, 10);
    assert_eq!(a, 0, "outside mask must stay clear: ({r},{a})");
}

/// F-039: separable blend (multiply) now composites in the shader
/// against a destination copy on WebGPU.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_mix_blend_multiply() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_mix_blend_multiply: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><rect x="0" y="0" width="60" height="20" fill="#ffff00"/><g mix-blend-mode="multiply"><rect x="30" y="0" width="30" height="20" fill="#0000ff"/></g></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 20));
    let i = (10 * 60 + 45) * 4;
    assert!(
        px[i] < 80 && px[i + 1] < 80 && px[i + 2] < 80,
        "blue multiply over yellow must be black: ({},{},{})",
        px[i],
        px[i + 1],
        px[i + 2]
    );
    let l = (10 * 60 + 15) * 4;
    assert!(px[l] > 200 && px[l + 1] > 200, "backdrop stays yellow");
}

/// F-039: isolated opacity layer now renders into a layer target on
/// WebGPU -- overlap alpha ~128 (was distributed ~191).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_opacity_group_isolated() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_opacity_group_isolated: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><g opacity="0.5"><rect x="0" y="0" width="30" height="20" fill="#ff0000"/><rect x="15" y="0" width="30" height="20" fill="#ff0000"/></g></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 20));
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        px[i + 3]
    };
    let single = at(7, 10);
    let overlap = at(22, 10);
    assert!(
        (126..=132).contains(&single),
        "single coverage alpha ~128, got {single}"
    );
    assert!(
        (126..=132).contains(&overlap),
        "isolated overlap alpha ~128 (not distributed ~191), got {overlap}"
    );
}

/// F-031: WebGPU honors partial damage -- first pass loads instead of
/// clearing and every pass scissors to the damage rect, so frame-1
/// pixels outside the damage survive.
#[test]
fn test_webgpu_damage_frame_preserves_outside() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP damage_frame_preserves_outside: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    backend.begin_frame();
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    backend.end_frame();

    assert!(
        backend.begin_frame_damage(&[Rect::new(10.0, 10.0, 20.0, 20.0)]),
        "WebGPU honors partial damage"
    );
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
    )]);
    backend.end_frame();

    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 40));
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i], px[i + 2])
    };
    let (r, b) = at(15, 15);
    assert!(
        b > 200 && r < 80,
        "damage rect must repaint blue: ({r},{b})"
    );
    let (r, b) = at(50, 5);
    assert!(r > 200 && b < 80, "outside damage must keep red: ({r},{b})");
}

/// Translucent-background damage: the damage rect is zeroed
/// before the repaint, so translucent content composites over
/// transparent (alpha ~0.5 inside); outside stays opaque red.
#[test]
fn test_webgpu_damage_translucent_background_zeroes_damage() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP damage_translucent_background: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    backend.begin_frame();
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    backend.end_frame();

    assert!(
        backend.begin_frame_damage_with_background(&[Rect::new(10.0, 10.0, 20.0, 20.0)], true,),
        "WebGPU honors partial damage"
    );
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(10.0, 10.0, 20.0, 20.0),
        Color::rgba(0.0, 0.0, 1.0, 0.5),
    )]);
    backend.end_frame();

    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 40));
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i], px[i + 2], px[i + 3])
    };
    let (r, b, a) = at(15, 15);
    assert!(
        (115..=140).contains(&a) && b > 90 && r < 40,
        "translucent damage must composite over transparent: (r={r},b={b},a={a})"
    );
    let (r, _b, a) = at(50, 5);
    assert!(
        r > 200 && a == 255,
        "outside damage must keep opaque red: (r={r},a={a})"
    );
}

/// F-027: feColorMatrix invert filter (baked at parse) paints cyan.
#[test]
fn test_webgpu_svg_filter_color_matrix_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(40, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_filter_color_matrix_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><defs><filter id="inv"><feColorMatrix type="matrix" values="-1 0 0 0 1, 0 -1 0 0 1, 0 0 -1 0 1, 0 0 0 1 0"/></filter></defs><rect x="5" y="5" width="30" height="10" fill="#ff0000" filter="url(#inv)"/></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 40.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (40, 20));
    let i = (10 * 40 + 20) * 4;
    assert!(
        px[i] < 80 && px[i + 1] > 180 && px[i + 2] > 180,
        "inverted red must be cyan: ({},{},{})",
        px[i],
        px[i + 1],
        px[i + 2]
    );
}

/// F-040: feComponentTransfer linear invert (baked at parse) paints cyan.
#[test]
fn test_webgpu_svg_filter_component_transfer_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(40, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_filter_component_transfer_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><defs><filter id="inv"><feComponentTransfer><feFuncR type="linear" slope="-1" intercept="1"/><feFuncG type="linear" slope="-1" intercept="1"/><feFuncB type="linear" slope="-1" intercept="1"/></feComponentTransfer></filter></defs><rect x="5" y="5" width="30" height="10" fill="#ff0000" filter="url(#inv)"/></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 40.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (40, 20));
    let i = (10 * 40 + 20) * 4;
    assert!(
        px[i] < 80 && px[i + 1] > 180 && px[i + 2] > 180,
        "inverted red must be cyan: ({},{},{})",
        px[i],
        px[i + 1],
        px[i + 2]
    );
}

/// F-026: two absolute `<tspan>` lines paint on separate baselines.
#[cfg(feature = "svg-text")]
#[test]
fn test_webgpu_svg_text_tspan_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(80, 56);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_text_tspan_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 56"><text x="10" y="14" font-size="14" fill="#ff0000"><tspan x="10" y="14">HH</tspan><tspan x="10" y="42">HH</tspan></text></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 80.0, 56.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (80, 56));
    let red_in_rows =
        |y0: usize, y1: usize| (y0..y1).any(|y| (0..80usize).any(|x| px[(y * 80 + x) * 4] > 150));
    assert!(red_in_rows(0, 30), "first tspan line must paint");
    assert!(red_in_rows(30, 56), "second tspan line must paint");
}

/// F-025: pattern fill tiles via split cells inside the shape clip.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_pattern_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_pattern_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><pattern id="p" width="20" height="20" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="#ff0000"/></pattern></defs><rect x="0" y="0" width="60" height="40" fill="url(#p)"/></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 40));
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i], px[i + 3])
    };
    let (r, a) = at(5, 5);
    assert!(
        r > 200 && a == 255,
        "first tile sub-rect must paint: ({r},{a})"
    );
    let (r, a) = at(25, 5);
    assert!(
        r > 200 && a == 255,
        "second tile sub-rect must paint: ({r},{a})"
    );
    let (r, _a) = at(15, 15);
    assert!(r < 80, "tile gap must stay clear: r={r}");
}

/// F-024: marker-end triangle paints at the path end (parse-expanded
/// marker groups reach the GPU primitives unchanged).
#[test]
fn test_webgpu_svg_marker_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(80, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_marker_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40"><defs><marker id="m" markerWidth="10" markerHeight="10" refX="0" refY="0" orient="auto"><path d="M0 -6 L12 0 L0 6 Z" fill="#ff0000"/></marker></defs><path d="M10 20 H60" stroke="#000000" stroke-width="2" fill="none" marker-end="url(#m)"/></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 80.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (80, 40));
    let at = |x: usize, y: usize| {
        let i = (y * 80 + x) * 4;
        (px[i], px[i + 2], px[i + 3])
    };
    let (r, b, a) = at(70, 20);
    assert!(
        r > 200 && b < 80 && a == 255,
        "marker must paint: ({r},{b},{a})"
    );
    let (r, _b, a) = at(30, 20);
    assert!(r < 80 && a == 255, "line stays black: ({r},{a})");
}

/// F-023: a decoded SVG `<image>` paints via DrawImage, meet-fitted
/// inside its element rect; letterbox corners stay clear.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_image_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(40, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_image_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id = bitras_core::image_store::register_image(2, 2, [255u8, 0, 0, 255].repeat(4))
        .expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle::new(id);
    let mut doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><image href="data:image/png;base64,AAAA" width="40" height="20"/></svg>"##,
    )
    .unwrap();
    doc.resolve_images(|_, _| Some(handle));
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 40.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    bitras_core::image_store::unregister_image(id);
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (40, 20));
    let at = |x: usize, y: usize| {
        let i = (y * 40 + x) * 4;
        (px[i], px[i + 3])
    };
    let (r, a) = at(20, 10);
    assert!(r > 200 && a == 255, "fitted image must paint: ({r},{a})");
    assert_eq!(at(2, 10).1, 0, "letterbox must stay clear");
}

/// F-022: SVG `clip-path` clips the split DrawSvg chunk through the
/// stencil clip ranges: left of the clip paints, right stays clear.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_clip_path_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_clip_path_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><clipPath id="c"><rect x="0" y="0" width="30" height="40"/></clipPath></defs><rect x="0" y="0" width="60" height="40" fill="#ff0000" clip-path="url(#c)"/></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 40));
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i], px[i + 3])
    };
    let (r, a) = at(10, 20);
    assert!(r > 200 && a == 255, "inside the clip must paint: ({r},{a})");
    let (r, a) = at(50, 20);
    assert_eq!(a, 0, "outside the clip must stay clear: ({r},{a})");
}

/// F-021: a `<use>` clone of a `<defs>` rect tessellates exactly like
/// the same rect written inline (parser clone is backend-neutral).
#[test]
fn test_webgpu_draw_svg_use_matches_inline_rect() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let count = |svg: &str| {
        let doc = bitras_core::svg::SvgDocument::parse(svg).unwrap();
        let mut backend = WebGpuBackend::new(60, 40);
        backend.begin_frame();
        backend.execute(&[RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 60.0, 40.0),
            doc,
            0.0,
        )]);
        backend.vertices.len()
    };
    let inline = count(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><rect x="40" y="20" width="10" height="10" fill="#ff0000"/></svg>"##,
    );
    let via_use = count(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><rect id="r" width="10" height="10" fill="#ff0000"/></defs><use href="#r" x="40" y="20"/></svg>"##,
    );
    assert!(inline > 0, "inline rect must emit vertices");
    assert_eq!(
        via_use, inline,
        "use clone must tessellate identically to the inline rect"
    );
}

/// Opt-in GI lit glass on the real WebGPU device: default optics match
/// the legacy composite, fluence scales the rim, per-op fluence textures
/// stay isolated within one submit, Beer-Lambert absorption darkens
/// channel-wise, and later geometry still draws on top.
#[test]
fn test_webgpu_lit_glass_optics_fluence_and_order() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP webgpu_lit_glass_optics_fluence_and_order: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    assert!(backend.is_initialized());
    fn frame(backend: &mut WebGpuBackend, cmds: &[RenderCommand]) -> Vec<u8> {
        backend.begin_frame();
        backend.execute(cmds);
        backend.end_frame();
        let (w, h, px) = backend.pixels();
        assert_eq!((w, h), (96, 64));
        assert!(
            backend.gpu_error().is_none(),
            "WebGPU validation error: {:?}",
            backend.gpu_error()
        );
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
        "per-op fluence grids must stay isolated (left={lp:?} right={rp:?})"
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
/// Full physical slab on the real WebGPU device.
#[test]
fn test_webgpu_physical_glass_absorption_shadow_ggx() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP webgpu_physical_glass: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    fn frame(backend: &mut WebGpuBackend, cmds: &[RenderCommand]) -> Vec<u8> {
        backend.begin_frame();
        backend.execute(cmds);
        backend.end_frame();
        let (w, h, px) = backend.pixels();
        assert_eq!((w, h), (96, 64));
        assert!(
            backend.gpu_error().is_none(),
            "WebGPU validation error: {:?}",
            backend.gpu_error()
        );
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
/// on the real WebGPU device.
#[test]
fn test_webgpu_physical_glass_layer_resize() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP webgpu_physical_layer_resize: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    fn frame(backend: &mut WebGpuBackend, cmds: &[RenderCommand]) -> Vec<u8> {
        backend.begin_frame();
        backend.execute(cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        assert!(
            backend.gpu_error().is_none(),
            "WebGPU validation error: {:?}",
            backend.gpu_error()
        );
        px
    }
    fn at(px: &[u8], x: usize, y: usize) -> [i32; 4] {
        // Width is 96 before resize and 128 after; derive from len/height not possible,
        // so callers use at_w. This helper assumes the pre-resize width.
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
