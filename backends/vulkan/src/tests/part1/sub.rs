//! part1 split part 1 (WP-19 pure move).

use super::*;

/// F-084: SDF text renders ink and differs from coverage (VK).
#[test]
fn test_vulkan_text_sdf_pixels() {
    use bitras_core::scene::{Node, Scene, TextNode};

    let mut probe = VulkanBackend::new(160, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP text_sdf: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let scene_for = |sdf: bool| {
        let mut scene = Scene::new();
        scene.add(Node::text(TextNode {
            rect: Rect::new(10.0, 0.0, 150.0, 40.0),
            text: "H".into(),
            font: Default::default(),
            font_size: 24.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            horizontal_align: bitras_core::scene::TextAlign::Left,
            vertical_align: bitras_core::scene::VerticalAlign::Top,
            direction: bitras_core::scene::TextDirection::Auto,
            line_height: None,
            wrapping: bitras_core::scene::TextWrap::None,
            letter_spacing: 0.0,
            ellipsize: bitras_core::scene::EllipsizeMode::Off,
            embolden: false,
            gradient_fill: None,
            sdf,
            hinting: Default::default(),
            pattern_fill: Default::default(),
            shadow: None,
            outline: None,
            spans: Vec::new(),
        }));
        bitras_core::render_graph::build(&scene)
    };
    let render = |sdf: bool| {
        let cmds = scene_for(sdf);
        let mut backend = VulkanBackend::new(160, 40);
        if backend.init().is_err() {
            return Vec::new();
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        px
    };
    let plain = render(false);
    let sdf_px = render(true);
    let max_a = sdf_px.iter().skip(3).step_by(4).copied().max().unwrap_or(0);
    assert!(max_a > 200, "sdf ink must be opaque somewhere: {max_a}");
    let max_diff = plain
        .iter()
        .zip(&sdf_px)
        .map(|(a, b)| (*a as i32 - *b as i32).abs())
        .max()
        .unwrap_or(0);
    assert!(
        max_diff > 10,
        "sdf edges must differ from coverage: {max_diff}"
    );
}

/// F-073: gradient fill tints glyphs along the ramp (VK).
#[test]
fn test_vulkan_text_gradient_fill_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, LinearGradient};
    use bitras_core::scene::{Node, Scene, TextNode};

    let mut probe = VulkanBackend::new(160, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP text_gradient_fill: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let stops = vec![
        bitras_core::color::GradientStop {
            offset: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        },
        bitras_core::color::GradientStop {
            offset: 1.0,
            color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        },
    ];
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 0.0, 150.0, 40.0),
        text: "HHHH".into(),
        font: Default::default(),
        font_size: 24.0,
        color: Color::rgba(0.0, 1.0, 0.0, 1.0),
        horizontal_align: bitras_core::scene::TextAlign::Left,
        vertical_align: bitras_core::scene::VerticalAlign::Top,
        direction: bitras_core::scene::TextDirection::Auto,
        line_height: None,
        wrapping: bitras_core::scene::TextWrap::None,
        letter_spacing: 0.0,
        ellipsize: bitras_core::scene::EllipsizeMode::Off,
        embolden: false,
        sdf: false,
        hinting: Default::default(),
        pattern_fill: Default::default(),
        gradient_fill: Some(Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (70.0, 0.0),
            stops,
            dither: false,
        })),
        shadow: None,
        outline: None,
        spans: Vec::new(),
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VulkanBackend::new(160, 40);
    if backend.init().is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_, _, px) = backend.pixels();
    let strongest = |x0: usize, x1: usize| {
        let mut best = (0u32, (0u8, 0u8, 0u8));
        for y in 0..40usize {
            for x in x0..x1 {
                let i = (y * 160 + x) * 4;
                let (r, g, b) = (px[i], px[i + 1], px[i + 2]);
                let s = r as u32 + g as u32 + b as u32;
                if s > best.0 {
                    best = (s, (r, g, b));
                }
            }
        }
        best.1
    };
    let (lr, _lg, lb) = strongest(10, 30);
    let (rr, _rg, rb) = strongest(55, 80);
    assert!(lr > 150 && lb < 110, "left ink must be red: {lr},{lb}");
    assert!(rb > 150 && rr < 110, "right ink must be blue: {rr},{rb}");
}

/// Colour glyphs (COLRv1 fixture) paint their own colours on
/// Vulkan instead of a monochrome tint of the run colour.
#[test]
fn test_vulkan_color_glyph_pixels() {
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{Node, Scene, TextNode};

    let mut probe = VulkanBackend::new(640, 64);
    if let Err(e) = probe.init() {
        eprintln!("SKIP color_glyph: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let bytes =
        include_bytes!("../../../../../fonts/test-data/colr/test_glyphs-glyf_colr_1.ttf").to_vec();
    let _ = bitras_fonts::load_font_data(bytes);
    let family = {
        let fs = bitras_fonts::font_system()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let found = fs
            .db()
            .faces()
            .filter_map(|f| f.families.first().map(|(n, _)| n.clone()))
            .find(|n| n.to_ascii_lowercase().contains("test"));
        found
    };
    let Some(family) = family else {
        eprintln!("SKIP color_glyph: test font family not found");
        return;
    };
    // Fixture glyphs map in Supplementary Private Use (U+F0200..).
    let text: String = (0xF0200u32..0xF0228).filter_map(char::from_u32).collect();
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(0.0, 0.0, 640.0, 64.0),
        text,
        font: FontDescriptor::new(&family, 400, 0),
        font_size: 40.0,
        color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        horizontal_align: bitras_core::scene::TextAlign::Left,
        vertical_align: bitras_core::scene::VerticalAlign::Top,
        direction: bitras_core::scene::TextDirection::Ltr,
        line_height: None,
        wrapping: bitras_core::scene::TextWrap::None,
        letter_spacing: 0.0,
        ellipsize: bitras_core::scene::EllipsizeMode::Off,
        embolden: false,
        sdf: false,
        hinting: Default::default(),
        pattern_fill: Default::default(),
        gradient_fill: None,
        shadow: None,
        outline: None,
        spans: Vec::new(),
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VulkanBackend::new(640, 64);
    if backend.init().is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_, _, px) = backend.pixels();
    assert!(
        px.as_chunks::<4>().0.iter().any(|p| p[3] > 200),
        "glyph ink present"
    );
    let warm = px
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[0] > 120 && p[0] > p[2].saturating_add(40));
    assert!(warm, "COLRv1 glyphs must paint own colours, not blue tint");
}

/// D-1: the mono and colour atlas uploads share ONE staging buffer, so
/// both must survive the frame's single transfer. Before the shared
/// rolling offset the colour upload restarted at 0 and overwrote the
/// mono atlas bytes before the copy ran: mono glyphs then sampled
/// colour-atlas bytes. Draw both runs in the same frame and demand each
/// keeps its own pixels.
#[test]
fn test_vulkan_mono_and_color_atlas_same_frame() {
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{Node, Scene, TextNode};

    let make_text = |rect: Rect, text: String, font: FontDescriptor, color: Color| {
        Node::text(TextNode {
            rect,
            text,
            font,
            font_size: 40.0,
            color,
            horizontal_align: bitras_core::scene::TextAlign::Left,
            vertical_align: bitras_core::scene::VerticalAlign::Top,
            direction: bitras_core::scene::TextDirection::Ltr,
            line_height: None,
            wrapping: bitras_core::scene::TextWrap::None,
            letter_spacing: 0.0,
            ellipsize: bitras_core::scene::EllipsizeMode::Off,
            embolden: false,
            sdf: false,
            hinting: Default::default(),
            pattern_fill: Default::default(),
            gradient_fill: None,
            shadow: None,
            outline: None,
            spans: Vec::new(),
        })
    };

    let mut probe = VulkanBackend::new(640, 128);
    if let Err(e) = probe.init() {
        eprintln!("SKIP mono_color_atlas: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let bytes =
        include_bytes!("../../../../../fonts/test-data/colr/test_glyphs-glyf_colr_1.ttf").to_vec();
    let _ = bitras_fonts::load_font_data(bytes);
    let family = {
        let fs = bitras_fonts::font_system()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let found = fs
            .db()
            .faces()
            .filter_map(|f| f.families.first().map(|(n, _)| n.clone()))
            .find(|n| n.to_ascii_lowercase().contains("test"));
        found
    };
    let Some(family) = family else {
        eprintln!("SKIP mono_color_atlas: test font family not found");
        return;
    };
    // Fixture glyphs live in Supplementary Private Use (U+F0200..).
    let color_text: String = (0xF0200u32..0xF0228).filter_map(char::from_u32).collect();
    let mono = make_text(
        Rect::new(0.0, 0.0, 640.0, 64.0),
        "HHHHHHHH".into(),
        FontDescriptor::default(),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    );
    let color = make_text(
        Rect::new(0.0, 64.0, 640.0, 64.0),
        color_text,
        FontDescriptor::new(&family, 400, 0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
    );
    let render = |with_color: bool| -> Option<Vec<u8>> {
        let mut scene = Scene::new();
        scene.add(mono.clone());
        if with_color {
            scene.add(color.clone());
        }
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = VulkanBackend::new(640, 128);
        backend.init().ok()?;
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        Some(px.to_vec())
    };
    let Some(mono_only) = render(false) else {
        return;
    };
    let Some(both) = render(true) else {
        return;
    };
    let top = 64 * 640 * 4;
    assert_eq!(
        &mono_only[..top.min(mono_only.len())],
        &both[..top.min(both.len())],
        "adding a colour run in the same frame must not alter mono pixels (D-1)"
    );
    let mono_red = (0..64).any(|y| {
        (0..640).any(|x| {
            let i = (y * 640 + x) * 4;
            both[i] > 150 && both[i + 1] < 110 && both[i + 2] < 110
        })
    });
    assert!(mono_red, "mono red ink must exist in the top half");
    let color_warm = (64..128).any(|y| {
        (0..640).any(|x| {
            let i = (y * 640 + x) * 4;
            both[i] > 120 && both[i] > both[i + 2].saturating_add(40)
        })
    });
    assert!(
        color_warm,
        "colour glyph ink must survive the mono atlas upload (D-1)"
    );
}

/// F-072: MipMap minification averages the checkerboard to gray (VK).
#[test]
fn test_vulkan_image_mipmap_pixels() {
    let mut probe = VulkanBackend::new(3, 3);
    if let Err(e) = probe.init() {
        eprintln!("SKIP image_mipmap: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut rgba = Vec::new();
    for y in 0..8u8 {
        for x in 0..8u8 {
            let v = if (x + y) % 2 == 0 { 255u8 } else { 0 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let id = bitras_core::image_store::register_image(8, 8, rgba).expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);
    let render = |filter| {
        let cmds = vec![RenderCommand::draw_image_styled(
            Rect::new(0.0, 0.0, 3.0, 3.0),
            handle,
            1.0,
            0.0,
            filter,
        )];
        let mut backend = VulkanBackend::new(3, 3);
        if backend.init().is_err() {
            return Vec::new();
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        (0..9).map(|i| px[i * 4] as i32).collect::<Vec<_>>()
    };
    let mip = render(bitras_core::scene::ImageFilter::MipMap);
    let bilin = render(bitras_core::scene::ImageFilter::Bilinear);
    bitras_core::image_store::unregister_image(id);
    assert!(
        mip.iter().all(|&v| (100..=156).contains(&v)),
        "mipmapped checker must average to gray: {mip:?}"
    );
    let max_dev = bilin.iter().map(|v| (v - 128).abs()).max().unwrap_or(0);
    assert!(max_dev > 40, "bilinear must alias somewhere: {bilin:?}");
}

/// F-069: repeat tiling paints the 2x1 strip twice (VK uv cells).
#[test]
fn test_vulkan_image_repeat_pixels() {
    use bitras_core::scene::{ImageNode, ImageRepeat, Node, Scene};

    let mut probe = VulkanBackend::new(4, 1);
    if let Err(e) = probe.init() {
        eprintln!("SKIP image_repeat_tiles: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id = bitras_core::image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: Rect::new(0.0, 0.0, 4.0, 1.0),
        handle: bitras_core::resources::handle::ImageHandle(id),
        filter: bitras_core::scene::ImageFilter::Nearest,
        repeat: ImageRepeat::Repeat,
        ..Default::default()
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VulkanBackend::new(4, 1);
    if backend.init().is_err() {
        bitras_core::image_store::unregister_image(id);
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    bitras_core::image_store::unregister_image(id);
    let (_, _, px) = backend.pixels();
    let px_at = |x: usize| (px[x * 4], px[x * 4 + 1], px[x * 4 + 2], px[x * 4 + 3]);
    assert_eq!(px_at(0), (255, 0, 0, 255), "tile1 red");
    assert_eq!(px_at(1), (0, 255, 0, 255), "tile1 green");
    assert_eq!(px_at(2), (255, 0, 0, 255), "tile2 red");
    assert_eq!(px_at(3), (0, 255, 0, 255), "tile2 green");
}

/// F-067: shadow mask styles (VK mesh).
#[test]
fn test_vulkan_shadow_mask_styles_pixels() {
    let mut probe = VulkanBackend::new(60, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP shadow_mask_styles_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |style: bitras_core::scene::MaskStyle| {
        let cmds = vec![RenderCommand::draw_shadow(
            Rect::new(20.0, 10.0, 20.0, 20.0),
            bitras_core::scene::Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                offset: (0.0, 0.0),
                blur_radius: 6.0,
                style,
            },
        )];
        let mut backend = VulkanBackend::new(60, 40);
        if backend.init().is_err() {
            return (0, 0);
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        (px[(20 * 60 + 22) * 4 + 3], px[(20 * 60 + 16) * 4 + 3])
    };
    let (inner_in, inner_out) = render(bitras_core::scene::MaskStyle::Inner);
    let (_outer_in, outer_out) = render(bitras_core::scene::MaskStyle::Outer);
    assert!(
        inner_in > 150,
        "Inner paints inside (soft edge): {inner_in}"
    );
    assert_eq!(inner_out, 0, "Inner stays clear outside");
    assert!(outer_out > 0, "Outer bleeds outside: {outer_out}");
}

/// F-107: generic node mask filter on Vulkan (style pass).
#[test]
fn test_vulkan_node_mask_filter_pixels() {
    use bitras_core::scene::{Fill, MaskFilter, MaskStyle, Material, Node, RectNode, Scene};

    let mut probe = VulkanBackend::new(60, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP node_mask_filter_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |style: MaskStyle| {
        let mut scene = Scene::new();
        let mut node = Node::rect(RectNode {
            rect: Rect::new(20.0, 10.0, 20.0, 20.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 1.0, 1.0, 1.0)),
            shadow: None,
        });
        node.mask_filter = Some(MaskFilter {
            blur_radius: 16.0,
            style,
        });
        scene.add(node);
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = VulkanBackend::new(60, 40);
        if backend.init().is_err() {
            return (0, 0);
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        (px[(20 * 60 + 22) * 4 + 3], px[(20 * 60 + 17) * 4 + 3])
    };
    let (inner_in, inner_out) = render(MaskStyle::Inner);
    assert!(inner_in > 100, "Inner keeps blurred interior: {inner_in}");
    assert_eq!(inner_out, 0, "Inner zeroes exterior halo");
    let (outer_in, outer_out) = render(MaskStyle::Outer);
    assert_eq!(outer_in, 255, "Outer plateaus interior to full alpha");
    assert!(outer_out > 0, "Outer bleeds outside: {outer_out}");
}

/// F-124: displacement by a distinct rendered surface map
/// (blurred source) wobbles the boundary on Vulkan.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_vulkan_displacement_surface_map_pixels() {
    let mut probe = VulkanBackend::new(60, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP displacement_surface_map_pixels: Vulkan init failed ({e})");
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
    let plain = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></svg>"##,
    );
    let disp = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feGaussianBlur in="SourceGraphic" stdDeviation="3" result="b"/><feDisplacementMap in="SourceGraphic" in2="b" scale="20" xChannelSelector="R" yChannelSelector="G"/></filter></defs><g filter="url(#d)"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></g></svg>"##,
    );
    let mut diffs = 0usize;
    for y in 5..35 {
        for x in 18..42 {
            let i = (y * 60 + x) * 4;
            if plain.get(i) != disp.get(i) {
                diffs += 1;
            }
        }
    }
    assert!(
        diffs > 20,
        "surface-map displacement must wobble the boundary: {diffs} diffs"
    );
    let far_l = (20 * 60 + 5) * 4;
    let far_r = (20 * 60 + 55) * 4;
    assert!(disp[far_l] > 200, "far-left stays white: {}", disp[far_l]);
    assert!(disp[far_r] < 80, "far-right stays black: {}", disp[far_r]);
}

/// F-131 (#52): `<textPath>` glyphs follow the arc on Vulkan.
#[cfg(feature = "svg-text")]
#[test]
fn test_vulkan_textpath_pixels() {
    let mut probe = VulkanBackend::new(120, 60);
    if let Err(e) = probe.init() {
        eprintln!("SKIP textpath_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 60"><defs><path id="p" d="M5 45 Q60 5 115 45"/></defs><text font-family="sans-serif" font-size="16" fill="#000000"><textPath href="#p">Hamburg</textPath></text></svg>"##,
    )
    .unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 120.0, 60.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VulkanBackend::new(120, 60);
    if backend.init().is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_, _, px) = backend.pixels();
    let dark = |x: usize, y: usize| px[(y * 120 + x) * 4 + 3] > 100;
    let high_middle = (0..60).any(|y| (50..70).any(|x| dark(x, y)));
    assert!(high_middle, "textPath glyphs must rise along the arc crest");
}

/// F-123: user WGSL shader (naga->SPIR-V) draws rect-local
/// UV gradient on Vulkan; invalid WGSL skips.
#[test]
fn test_vulkan_custom_shader_pixels() {
    let mut probe = VulkanBackend::new(60, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP custom_shader_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |wgsl: &str| {
        let mut backend = VulkanBackend::new(60, 40);
        if backend.init().is_err() {
            return Vec::new();
        }
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(1.0, 1.0, 1.0, 1.0),
            ),
            RenderCommand::DrawCustomShader {
                rect: Rect::new(10.0, 10.0, 40.0, 20.0),
                wgsl: std::sync::Arc::from(wgsl),
                uniforms: [0.0; 16],
            },
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        backend.pixels().2
    };
    let px = render(
        "@group(0) @binding(0) var<uniform> u: array<vec4<f32>, 4>;\n             @fragment fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {\n                 return vec4<f32>(uv.x, uv.y, 0.5, 1.0) * (1.0 + u[0].x * 0.0);\n             }",
    );
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };
    let (r, g, b) = at(15, 15);
    assert!((r - 32).abs() <= 14, "r={r} want ~32 (uv.x)");
    assert!((g - 64).abs() <= 14, "g={g} want ~64 (uv.y)");
    assert!((b - 128).abs() <= 14, "b={b} want ~128");
    let (or_, og, ob) = at(5, 5);
    assert!(
        or_ > 240 && og > 240 && ob > 240,
        "outside stays white: ({or_},{og},{ob})"
    );
    let bad = render("this is not wgsl");
    let i = (15 * 60 + 15) * 4;
    assert!(
        bad[i] > 240 && bad[i + 1] > 240 && bad[i + 2] > 240,
        "invalid shader must skip"
    );
}

/// F-110: identical glass frames hit the VK backdrop cache.
#[test]
fn test_vulkan_glass_cache_hit_and_miss() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP glass_cache: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let frame = |bg: Color| {
        vec![
            RenderCommand::fill_rect(Rect::new(0.0, 0.0, 96.0, 64.0), bg),
            RenderCommand::draw_glass(
                Rect::new(20.0, 16.0, 56.0, 32.0),
                8.0,
                Color::rgba(1.0, 1.0, 1.0, 0.25),
                [6.0; 4],
            ),
        ]
    };
    let mut snap = |bg: Color| {
        let cmds = frame(bg);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        (
            px,
            backend
                .frame
                .as_ref()
                .map(|f| f.glass_cache_hits)
                .unwrap_or(0),
        )
    };
    let (first, hits0) = snap(Color::rgba(0.8, 0.2, 0.2, 1.0));
    assert_eq!(hits0, 0, "first frame misses");
    let (second, hits1) = snap(Color::rgba(0.8, 0.2, 0.2, 1.0));
    assert_eq!(hits1, 1, "identical frame hits");
    assert_eq!(first, second, "cache hit must be pixel-identical");
    let (_third, hits2) = snap(Color::rgba(0.2, 0.2, 0.8, 1.0));
    assert_eq!(hits2, 1, "changed backdrop misses");
}

/// F-115: DrawSvg tessellation cache -- identical draws hit
/// and stay pixel-identical; a different rect misses.
#[test]
fn test_vulkan_svg_vert_cache_hit_miss() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_vert_cache: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><rect x="10" y="10" width="20" height="20" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    let shared = std::sync::Arc::new(doc);
    let mut snap = |rect: Rect| {
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect,
            document: std::sync::Arc::clone(&shared),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        (px, backend.svg_vert_hits)
    };
    let rect = Rect::new(0.0, 0.0, 60.0, 40.0);
    let (first, hits0) = snap(rect);
    assert_eq!(hits0, 0, "first draw misses");
    let center = {
        let i = (20 * 60 + 20) * 4;
        (first[i], first[i + 3])
    };
    assert!(
        center.0 > 200 && center.1 == 255,
        "svg rect paints: {center:?}"
    );
    let (second, hits1) = snap(rect);
    assert_eq!(hits1, 1, "identical draw hits");
    assert_eq!(first, second, "cache hit must be pixel-identical");
    let (_third, hits2) = snap(Rect::new(0.0, 0.0, 30.0, 40.0));
    assert_eq!(hits2, 1, "different rect misses");
}

/// F-064: backdrop filter blurs the boundary inside the rect only (VK).
#[test]
fn test_vulkan_backdrop_filter_pixels() {
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP backdrop_filter_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 30.0, 40.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::fill_rect(
            Rect::new(30.0, 0.0, 30.0, 40.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ),
        RenderCommand::backdrop_filter(Rect::new(20.0, 0.0, 20.0, 40.0), 6.0, [0.0; 4]),
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_, _, px) = backend.pixels();
    let red_at = |x: usize, y: usize| px[(y * 60 + x) * 4] as i32;
    let mid = red_at(29, 20);
    assert!(mid > 40 && mid < 200, "blurred boundary mid-gray: {mid}");
    let mid2 = red_at(31, 20);
    assert!(
        mid2 > mid,
        "gradient must rise across the boundary: {mid} -> {mid2}"
    );
    assert_eq!(red_at(5, 20), 0, "outside untouched");
    assert_eq!(red_at(55, 20), 255, "outside untouched");
}

/// F-074: feMerge composites offset copy under source (VK).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_vulkan_svg_merge_offset_pixels() {
    let mut probe = VulkanBackend::new(60, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP svg_merge_offset_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="m"><feOffset dx="10" dy="0" result="o"/><feMerge><feMergeNode in="o"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#m)"/></svg>"##).unwrap();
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
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (
            px[i] as i32,
            px[i + 1] as i32,
            px[i + 2] as i32,
            px[i + 3] as i32,
        )
    };
    let src = at(15, 20);
    assert!(src.0 > 200 && src.3 == 255, "source rect paints: {src:?}");
    let shifted = at(35, 20);
    assert!(
        shifted.0 > 200 && shifted.3 == 255,
        "offset copy paints: {shifted:?}"
    );
    assert_eq!(at(45, 20).3, 0, "beyond both copies stays clear");
}

/// F-076: feDiffuseLighting lights the flat rect center (VK).
#[test]
fn test_vulkan_svg_diffuse_lighting_pixels() {
    let mut probe = VulkanBackend::new(60, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP svg_diffuse_lighting_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feDiffuseLighting surfaceScale="2" diffuseColor="#ffffff"><feDistantLight azimuth="0" elevation="90"/></feDiffuseLighting></filter></defs><rect x="20" y="10" width="20" height="20" fill="#ff0000" filter="url(#d)"/></svg>"##).unwrap();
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
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (
            px[i] as i32,
            px[i + 1] as i32,
            px[i + 2] as i32,
            px[i + 3] as i32,
        )
    };
    let center = at(30, 20);
    assert!(
        center.0 > 200 && center.3 == 255,
        "flat center lit white: {center:?}"
    );
    assert_eq!(at(5, 5).3, 0, "outside stays clear");
}

/// F-066: chained blur+offset order (VK nested layers).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_vulkan_svg_filter_chain_order_pixels() {
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_filter_chain_order_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_filter_chain_order_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feGaussianBlur stdDeviation="2"/><feOffset dx="6" dy="4"/></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#c)"/></svg>"##).unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP svg_filter_chain_order_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }

    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (
            px[i] as i32,
            px[i + 1] as i32,
            px[i + 2] as i32,
            px[i + 3] as i32,
        )
    };
    let center = at(22, 18);
    let corner = at(11, 11);
    assert!(
        center.0 > 200,
        "shifted+blurred rect paints at +6/+4: {center:?}"
    );
    assert_eq!(
        corner.3, 0,
        "original corner vacated by chain offset: {corner:?}"
    );
}

/// F-060: turbulence varies; displacement shifts the boundary (Vulkan).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_vulkan_svg_turbulence_displacement_pixels() {
    let mut probe = VulkanBackend::new(60, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP svg_turbulence_displacement_pixels: Vulkan init failed ({e})");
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
    let px = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="t"><feTurbulence type="fractalNoise" baseFrequency="0.08" numOctaves="3" seed="11"/></filter></defs><rect x="10" y="10" width="40" height="20" fill="#ff0000" filter="url(#t)"/></svg>"##,
    );
    let (mut min_s, mut max_s) = (255i32, 0i32);
    for y in (12..28).step_by(4) {
        for x in (12..48).step_by(4) {
            let v = px[(y * 60 + x) * 4] as i32;
            min_s = min_s.min(v);
            max_s = max_s.max(v);
        }
    }
    let px = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feDisplacementMap scale="10" xChannelSelector="R" yChannelSelector="A"/></filter></defs><g filter="url(#d)"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></g></svg>"##,
    );
    let white_side = px.get((20 * 60 + 34) * 4).copied().unwrap_or(0) as i32;
    let dark_side = px.get((20 * 60 + 26) * 4).copied().unwrap_or(0) as i32;
    assert!(
        max_s - min_s > 50,
        "turbulence must vary across the surface: min={min_s} max={max_s}"
    );
    assert!(
        white_side > 150,
        "black side samples white (shift -5px): {white_side}"
    );
    assert!(
        dark_side < 100,
        "white side samples black (shift +5px): {dark_side}"
    );
}
