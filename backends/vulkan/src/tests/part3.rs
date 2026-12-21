//! tests split part 3 (WP-19 pure move).

use super::*;

#[test]
fn test_vulkan_fill_rect_emits_verts() {
    let mut backend = VulkanBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(10.0, 10.0, 50.0, 50.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    assert!(
        !backend.vertices.is_empty(),
        "fill_rect should emit vertices"
    );
    assert_eq!(
        backend.vertices.len() % 9,
        0,
        "verts should be 9-float stride"
    );
    // F-161 (D-12): uv.x is the colour shader's dither flag, so a solid
    // fill must carry 0.0 on every vertex; an interpolated 0..1 ramp
    // dithered the rect's right half and shifted exact colours by 1.
    for v in backend.vertices.as_chunks::<9>().0.iter() {
        assert_eq!((v[6], v[7]), (0.0, 0.0), "solid fill must not dither");
    }
}

#[test]
fn test_vulkan_fill_path_emits_verts() {
    let mut path = Path2D::new();
    path.move_to(10.0, 10.0);
    path.line_to(90.0, 10.0);
    path.line_to(50.0, 90.0);
    path.close();

    let mut backend = VulkanBackend::new(100, 100);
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
fn test_vulkan_nearest_image_op_flag() {
    let id =
        bitras_core::image_store::register_image(2, 2, vec![255u8; 16]).expect("valid test image");
    let mut backend = VulkanBackend::new(100, 100);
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
fn test_vulkan_underline_emits_white_texel_quad() {
    let mut backend = VulkanBackend::new(100, 100);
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
fn test_vulkan_draw_svg_emits_path_vertices() {
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <rect x="10" y="10" width="80" height="80" fill="#ff0000"/>
        </svg>"##,
    )
    .unwrap();
    let mut backend = VulkanBackend::new(100, 100);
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
fn test_vulkan_svg_text_baseline_placement() {
    let mut backend = VulkanBackend::new(80, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_text_baseline_placement: Vulkan init failed ({e})");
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
fn test_vulkan_svg_non_scaling_stroke() {
    let mut probe = VulkanBackend::new(80, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP svg_non_scaling_stroke: Vulkan init failed ({e})");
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
        let mut backend = VulkanBackend::new(80, 40);
        if backend.init().is_err() {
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

/// F-038: feFlood paints natively (FillRect); feOffset now shifts
/// through the real layer composite on Vulkan.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_vulkan_svg_flood_and_offset() {
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_flood_and_offset: Vulkan init failed ({e})");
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
        let mut backend = VulkanBackend::new(60, 40);
        if backend.init().is_err() {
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
        "offset vacates the original spot on Vulkan layers"
    );
    let mi = (20 * 60 + 35) * 4;
    assert!(
        shifted[mi] > 200 && shifted[mi + 3] == 255,
        "offset rect paints at +10/+5 on Vulkan"
    );
}

/// F-038: feGaussianBlur now blurs through the isolated layer on
/// Vulkan (Kawase ping-pong + composite).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_vulkan_svg_gaussian_blur_pixels() {
    let mut backend = VulkanBackend::new(60, 20);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_gaussian_blur_pixels: Vulkan init failed ({e})");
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
    // still bleed past the edge (a landed-view mix-up would read
    // the unblurred layer and leave x=41 clear).
    let mut backend2 = VulkanBackend::new(60, 20);
    if backend2.init().is_ok() {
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
        panic!("BITRAS_STRICT_GPU_TESTS: second backend init failed (blur coverage skipped)");
    } else {
        eprintln!("SKIP even-pass blur: second GPU init failed");
    }
}

/// F-038: luminance mask now composites on Vulkan (mask target +
/// F-052: alpha mask paints under black mask content (Vulkan).
#[test]
fn test_vulkan_svg_alpha_mask_pixels() {
    let mut backend = VulkanBackend::new(60, 20);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_alpha_mask_pixels: Vulkan init failed ({e})");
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
fn test_vulkan_svg_mask_pixels() {
    let mut backend = VulkanBackend::new(60, 20);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_mask_pixels: Vulkan init failed ({e})");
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

/// F-038: separable blend (multiply) now composites in the shader
/// against a destination copy on Vulkan.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_vulkan_svg_mix_blend_multiply() {
    let mut backend = VulkanBackend::new(60, 20);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_mix_blend_multiply: Vulkan init failed ({e})");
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

/// F-038: isolated opacity layer now renders into a layer target on
/// Vulkan -- overlap alpha ~128 (was distributed ~191).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_vulkan_svg_opacity_group_isolated() {
    let mut backend = VulkanBackend::new(60, 20);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_opacity_group_isolated: Vulkan init failed ({e})");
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

/// F-031: Vulkan honors partial damage -- the target clear is skipped
/// and every target pass scissors to the damage rect, so frame-1
/// pixels outside the damage survive.
#[test]
fn test_vulkan_damage_frame_preserves_outside() {
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP damage_frame_preserves_outside: Vulkan init failed ({e})");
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
        "Vulkan honors partial damage"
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
fn test_vulkan_damage_translucent_background_zeroes_damage() {
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP damage_translucent_background: Vulkan init failed ({e})");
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
        "Vulkan honors partial damage"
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
fn test_vulkan_svg_filter_color_matrix_pixels() {
    let mut backend = VulkanBackend::new(40, 20);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_filter_color_matrix_pixels: Vulkan init failed ({e})");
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
fn test_vulkan_svg_filter_component_transfer_pixels() {
    let mut backend = VulkanBackend::new(40, 20);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_filter_component_transfer_pixels: Vulkan init failed ({e})");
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
fn test_vulkan_svg_text_tspan_pixels() {
    let mut backend = VulkanBackend::new(80, 56);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_text_tspan_pixels: Vulkan init failed ({e})");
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
fn test_vulkan_svg_pattern_pixels() {
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_pattern_pixels: Vulkan init failed ({e})");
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
fn test_vulkan_svg_marker_pixels() {
    let mut backend = VulkanBackend::new(80, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_marker_pixels: Vulkan init failed ({e})");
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
fn test_vulkan_svg_image_pixels() {
    let mut backend = VulkanBackend::new(40, 20);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_image_pixels: Vulkan init failed ({e})");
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
fn test_vulkan_svg_clip_path_pixels() {
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_clip_path_pixels: Vulkan init failed ({e})");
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
fn test_vulkan_draw_svg_use_matches_inline_rect() {
    let count = |svg: &str| {
        let doc = bitras_core::svg::SvgDocument::parse(svg).unwrap();
        let mut backend = VulkanBackend::new(60, 40);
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

/// F-019: SVG `stroke-dasharray` reaches the tessellator: 60 px line,
/// 10 on / 10 off paints three runs, each a 6-vertex quad, so the
/// dashed count exceeds the single solid quad.
#[test]
fn test_vulkan_draw_svg_dasharray_emits_runs() {
    let render = |dash: &str| {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                <line x1="20" y1="50" x2="80" y2="50" stroke="#ff0000"
                      stroke-width="10" {dash} fill="none"/>
            </svg>"##
        );
        let doc = bitras_core::svg::SvgDocument::parse(&svg).unwrap();
        let mut backend = VulkanBackend::new(100, 100);
        backend.begin_frame();
        backend.execute(&[RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            doc,
            0.0,
        )]);
        backend.vertices.len()
    };
    let solid = render("");
    let dashed = render(r#"stroke-dasharray="10 10""#);
    assert!(dashed > 0, "dashes must emit geometry");
    assert!(
        dashed > solid,
        "three dash runs must tessellate more than one solid quad (solid={solid}, dashed={dashed})"
    );
}

/// D18: SVG stroke caps reach the tessellator; round caps add geometry
/// beyond the butt-ended quads.
#[test]
fn test_vulkan_draw_svg_honours_stroke_linecap() {
    let render = |cap: &str| {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                <line x1="20" y1="50" x2="80" y2="50" stroke="#ff0000"
                      stroke-width="10" stroke-linecap="{cap}" fill="none"/>
            </svg>"##
        );
        let doc = bitras_core::svg::SvgDocument::parse(&svg).unwrap();
        let mut backend = VulkanBackend::new(100, 100);
        backend.begin_frame();
        backend.execute(&[RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            doc,
            0.0,
        )]);
        backend.vertices.len()
    };
    let butt = render("butt");
    let round = render("round");
    assert!(butt > 0, "the line body must emit vertices");
    assert!(
        round > butt,
        "round caps must add cap triangles (butt={butt}, round={round})"
    );
}

#[test]
fn test_vulkan_draw_svg_paints_center() {
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <rect x="0" y="0" width="100" height="100" fill="#ff0000"/>
        </svg>"##,
    )
    .unwrap();
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP draw_svg_paints_center: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::draw_svg(Rect::new(0.0, 0.0, 96.0, 64.0), doc, 0.0),
    ]);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };
    let (r, g, b) = at(48, 32);
    assert!(
        r > 180 && g < 80 && b < 80,
        "SVG fill must paint red: ({r},{g},{b})"
    );
}

#[test]
fn test_vulkan_clip_path_records_mask_and_reset() {
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(50.0, 0.0)
        .line_to(50.0, 64.0)
        .line_to(0.0, 64.0)
        .close();

    let mut backend = VulkanBackend::new(96, 64);
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::set_clip_path(path, ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ]);
    assert_eq!(backend.clip_ops.len(), 2, "push + reset events");
    assert!(
        !backend.clip_vertices.is_empty(),
        "clip mask must be tessellated, not ignored"
    );
    assert!(
        !backend.vertices.is_empty(),
        "clipped fill still emits color verts"
    );
    assert!(backend.clip_ops[0].push && !backend.clip_ops[1].push);
    assert_eq!(backend.clip_ops[0].first, backend.clip_ops[1].first);
}
