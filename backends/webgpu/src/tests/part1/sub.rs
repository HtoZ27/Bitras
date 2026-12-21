//! part1 split part 1 (WP-19 pure move).

use super::*;

/// F-271 (eval D-31): separable (Multiply) and arithmetic (add)
/// blends as sized candidates inside a sized ancestor.
#[test]
fn test_webgpu_sep_arith_inside_sized_layer_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::scene::{BlendMode, MaskStyle};

    let mut probe = WebGpuBackend::new(44, 32);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP sep_arith_inside_sized: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let layer = |rect: Option<Rect>, blend: BlendMode| RenderCommand::PushLayer {
        rect,
        opacity: 1.0,
        blend,
        blur: 0.0,
        offset: [0.0, 0.0],
        morphology: None,
        convolve: None,
        turbulence: None,
        displacement: None,
        lighting: None,
        mask_style: MaskStyle::Normal,
    };
    let mut backend = WebGpuBackend::new(44, 32);
    if pollster::block_on(backend.init()).is_err() {
        return;
    }
    let blue_field = RenderCommand::fill_rect(
        Rect::new(8.0, 6.0, 28.0, 20.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
    );
    let red_core = RenderCommand::fill_rect(
        Rect::new(14.0, 11.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    );
    let run = |backend: &mut WebGpuBackend, cmds: Vec<RenderCommand>| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_w, _h, px) = backend.pixels();
        assert_eq!(px_at(&px, 9, 7), (0, 0, 255, 255), "outer field far corner");
        assert_eq!(px_at(&px, 37, 25), (0, 0, 0, 0), "outside outer layer");
        px
    };
    fn px_at(px: &[u8], x: usize, y: usize) -> (u8, u8, u8, u8) {
        let i = (y * 44 + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    }

    // Frame 1: Multiply inside sized outer -> black core.
    let px = run(
        &mut backend,
        vec![
            layer(Some(Rect::new(8.0, 6.0, 28.0, 20.0)), BlendMode::SourceOver),
            blue_field.clone(),
            layer(Some(Rect::new(12.0, 9.0, 14.0, 14.0)), BlendMode::Multiply),
            red_core.clone(),
            RenderCommand::PopLayer,
            RenderCommand::PopLayer,
        ],
    );
    assert_eq!(
        px_at(&px, 19, 16),
        (0, 0, 0, 255),
        "multiply blue x red = black"
    );

    // Frame 2: Arithmetic add inside sized outer -> magenta.
    let px = run(
        &mut backend,
        vec![
            layer(Some(Rect::new(8.0, 6.0, 28.0, 20.0)), BlendMode::SourceOver),
            blue_field,
            layer(
                Some(Rect::new(12.0, 9.0, 14.0, 14.0)),
                BlendMode::Arithmetic {
                    k1: 0.0,
                    k2: 1.0,
                    k3: 1.0,
                    k4: 0.0,
                },
            ),
            red_core,
            RenderCommand::PopLayer,
            RenderCommand::PopLayer,
        ],
    );
    let c = px_at(&px, 19, 16);
    assert!(
        c.0 > 200 && c.2 > 200,
        "arithmetic add blue+red = magenta: {c:?}"
    );
}

/// F-272 (eval D-31): a surface-displacement layer sized to its
/// rect samples the full-surface map texel-aligned (region copy
/// into the B scratch), shifting the content boundary by the
/// map-driven offset.
#[test]
fn test_webgpu_displacement_surface_inside_sized_layer_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::scene::{BlendMode, Displacement, DisplacementMap, MaskStyle};

    let mut probe = WebGpuBackend::new(44, 32);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP displacement_surface_inside_sized: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::PushSurface { slot: 0 },
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 22.0, 32.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ),
        RenderCommand::PopSurface,
        RenderCommand::PushLayer {
            rect: Some(Rect::new(10.0, 10.0, 20.0, 12.0)),
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: Some(Displacement {
                scale: 10.0,
                x_channel: 0,
                y_channel: 1,
                map: Some(DisplacementMap::Surface(0)),
            }),
            lighting: None,
            mask_style: MaskStyle::Normal,
        },
        RenderCommand::fill_rect(
            Rect::new(10.0, 10.0, 10.0, 12.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::fill_rect(
            Rect::new(20.0, 10.0, 10.0, 12.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ];
    let mut backend = WebGpuBackend::new(44, 32);
    if pollster::block_on(backend.init()).is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 44 + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    // Map is white (R=255) for surface x<22: displacement +5px.
    assert_eq!(
        at(17, 16),
        (0, 0, 255, 255),
        "displaced sample lands in blue half"
    );
    assert_eq!(at(12, 16), (255, 0, 0, 255), "left edge stays red");
    assert_eq!(at(9, 16), (0, 0, 0, 0), "outside layer clear");
    assert_eq!(at(35, 16), (0, 0, 0, 0), "right of layer clear");
}

/// F-268 (eval D-31): filtered layers inside sized ancestors --
/// a blur candidate sized to its rect, and a fallback blur
/// layer inheriting the outer sized extent -- both blur with
/// sized scratches and layer-local texel math.
#[test]
fn test_webgpu_filtered_inside_sized_layer_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::scene::{BlendMode, MaskStyle};

    let mut probe = WebGpuBackend::new(44, 32);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP filtered_inside_sized: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let layer = |rect: Option<Rect>, blur: f32| RenderCommand::PushLayer {
        rect,
        opacity: 1.0,
        blend: BlendMode::SourceOver,
        blur,
        offset: [0.0, 0.0],
        morphology: None,
        convolve: None,
        turbulence: None,
        displacement: None,
        lighting: None,
        mask_style: MaskStyle::Normal,
    };
    let mut backend = WebGpuBackend::new(44, 32);
    if pollster::block_on(backend.init()).is_err() {
        return;
    }
    let blue_field = RenderCommand::fill_rect(
        Rect::new(8.0, 6.0, 28.0, 20.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
    );
    let red_core = RenderCommand::fill_rect(
        Rect::new(14.0, 11.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    );
    let run = |backend: &mut WebGpuBackend, cmds: Vec<RenderCommand>| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_w, _h, px) = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 44 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        assert_eq!(at(19, 16), (255, 0, 0, 255), "red core center");
        let edge = at(13, 16);
        assert!(edge.0 > 20, "blur bleed left of red edge: {edge:?}");
        assert_eq!(at(9, 7), (0, 0, 255, 255), "outer field far corner");
        assert_eq!(at(37, 25), (0, 0, 0, 0), "outside outer layer");
    };

    // Frame 1: the blur layer itself is sized to its rect.
    run(
        &mut backend,
        vec![
            layer(Some(Rect::new(8.0, 6.0, 28.0, 20.0)), 0.0),
            blue_field.clone(),
            layer(Some(Rect::new(12.0, 9.0, 14.0, 14.0)), 2.0),
            red_core.clone(),
            RenderCommand::PopLayer,
            RenderCommand::PopLayer,
        ],
    );
    // Frame 2: fallback blur layer inheriting the sized extent.
    run(
        &mut backend,
        vec![
            layer(Some(Rect::new(8.0, 6.0, 28.0, 20.0)), 0.0),
            blue_field,
            layer(None, 2.0),
            red_core,
            RenderCommand::PopLayer,
            RenderCommand::PopLayer,
        ],
    );
}

/// F-077: bicubic upscale diverges from bilinear at the edge (WG).
#[test]
fn test_webgpu_image_bicubic_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(16, 1);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP image_bicubic: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id = bitras_core::image_store::register_image(
        4,
        1,
        vec![
            0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255,
        ],
    )
    .expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);
    let render = |filter| {
        let cmds = vec![RenderCommand::draw_image_styled(
            Rect::new(0.0, 0.0, 16.0, 1.0),
            handle,
            1.0,
            0.0,
            filter,
        )];
        let mut backend = WebGpuBackend::new(16, 1);
        if pollster::block_on(backend.init()).is_err() {
            return Vec::new();
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        (0..16).map(|i| px[i * 4] as i32).collect::<Vec<_>>()
    };
    let bilin = render(bitras_core::scene::ImageFilter::Bilinear);
    let bicubic = render(bitras_core::scene::ImageFilter::Bicubic);
    bitras_core::image_store::unregister_image(id);
    assert!(
        bilin[0] < 40 && bilin[15] > 215,
        "bilinear endpoints: {bilin:?}"
    );
    assert!(
        bicubic[0] < 40 && bicubic[15] > 215,
        "bicubic endpoints: {bicubic:?}"
    );
    let max_diff = bilin
        .iter()
        .zip(&bicubic)
        .map(|(a, b)| (a - b).abs())
        .max()
        .unwrap_or(0);
    assert!(
        max_diff > 6,
        "bicubic must diverge: bilin={bilin:?} bicubic={bicubic:?}"
    );
}

/// F-084: SDF text renders ink and differs from coverage (WG).
#[test]
fn test_webgpu_text_sdf_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::scene::{Node, Scene, TextNode};

    let mut probe = WebGpuBackend::new(160, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP text_sdf: GPU init failed ({e})");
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
        let mut backend = WebGpuBackend::new(160, 40);
        if pollster::block_on(backend.init()).is_err() {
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

/// F-073: gradient fill tints glyphs along the ramp (WG).
#[test]
fn test_webgpu_text_gradient_fill_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, LinearGradient};
    use bitras_core::scene::{Node, Scene, TextNode};

    let mut probe = WebGpuBackend::new(160, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP text_gradient_fill: GPU init failed ({e})");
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
    let mut backend = WebGpuBackend::new(160, 40);
    if pollster::block_on(backend.init()).is_err() {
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
/// WebGPU instead of a monochrome tint of the run colour.
#[test]
fn test_webgpu_color_glyph_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{Node, Scene, TextNode};

    let mut probe = WebGpuBackend::new(640, 64);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP color_glyph: GPU init failed ({e})");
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
    let mut backend = WebGpuBackend::new(640, 64);
    if pollster::block_on(backend.init()).is_err() {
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

/// F-072: MipMap minification averages the checkerboard to gray (WG).
#[test]
fn test_webgpu_image_mipmap_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(3, 3);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP image_mipmap: GPU init failed ({e})");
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
        let mut backend = WebGpuBackend::new(3, 3);
        if pollster::block_on(backend.init()).is_err() {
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

/// F-069: repeat tiling paints the 2x1 strip twice (WG uv cells).
#[test]
fn test_webgpu_image_repeat_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::scene::{ImageNode, ImageRepeat, Node, Scene};

    let mut probe = WebGpuBackend::new(4, 1);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP image_repeat_tiles: GPU init failed ({e})");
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
    let mut backend = WebGpuBackend::new(4, 1);
    if pollster::block_on(backend.init()).is_err() {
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

/// F-067: shadow mask styles (WG mesh).
#[test]
fn test_webgpu_shadow_mask_styles_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP shadow_mask_styles_pixels: GPU init failed ({e})");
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
        let mut backend = WebGpuBackend::new(60, 40);
        if pollster::block_on(backend.init()).is_err() {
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

/// F-107: generic node mask filter on WebGPU (style pass).
#[test]
fn test_webgpu_node_mask_filter_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::scene::{Fill, MaskFilter, MaskStyle, Material, Node, RectNode, Scene};

    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP node_mask_filter_pixels: GPU init failed ({e})");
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
        let mut backend = WebGpuBackend::new(60, 40);
        if pollster::block_on(backend.init()).is_err() {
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
/// (blurred source) wobbles the boundary on WebGPU.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_displacement_surface_map_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP displacement_surface_map_pixels: GPU init failed ({e})");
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

/// F-131 (#52): `<textPath>` glyphs follow the arc on WebGPU.
#[cfg(feature = "svg-text")]
#[test]
fn test_webgpu_textpath_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(120, 60);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP textpath_pixels: GPU init failed ({e})");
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
    let mut backend = WebGpuBackend::new(120, 60);
    if pollster::block_on(backend.init()).is_err() {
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

/// F-123: user WGSL fragment shader draws rect-local UV
/// gradient (premultiplied replace); invalid WGSL skips.
#[test]
fn test_webgpu_custom_shader_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP custom_shader_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |wgsl: &str| {
        let mut backend = WebGpuBackend::new(60, 40);
        if pollster::block_on(backend.init()).is_err() {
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
    // (15,15): uv = (5/40, 5/20) = (0.125, 0.25) -> (32, 64, 128).
    let (r, g, b) = at(15, 15);
    assert!((r - 32).abs() <= 12, "r={r} want ~32 (uv.x)");
    assert!((g - 64).abs() <= 12, "g={g} want ~64 (uv.y)");
    assert!((b - 128).abs() <= 12, "b={b} want ~128");
    // Outside the rect the white backdrop stands.
    let (or_, og, ob) = at(5, 5);
    assert!(
        or_ > 240 && og > 240 && ob > 240,
        "outside stays white: ({or_},{og},{ob})"
    );
    // Invalid WGSL skips the draw entirely.
    let bad = render("this is not wgsl");
    let (br, bgc, bb) = {
        let i = (15 * 60 + 15) * 4;
        (bad[i] as i32, bad[i + 1] as i32, bad[i + 2] as i32)
    };
    assert!(
        br > 240 && bgc > 240 && bb > 240,
        "invalid shader must skip: ({br},{bgc},{bb})"
    );
}

/// F-110: identical glass frames hit the WG backdrop cache.
#[test]
fn test_webgpu_glass_cache_hit_and_miss() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(96, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP glass_cache: GPU init failed ({e})");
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
        let hits = backend
            .gpu
            .as_ref()
            .map(|p| p.glass_cache_hits.get())
            .unwrap_or(0);
        (px, hits)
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
fn test_webgpu_svg_vert_cache_hit_miss() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_vert_cache: GPU init failed ({e})");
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

/// F-064: backdrop filter blurs the boundary inside the rect only (WG).
#[test]
fn test_webgpu_backdrop_filter_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP backdrop_filter_pixels: GPU init failed ({e})");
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
        RenderCommand::backdrop_filter(Rect::new(16.0, 0.0, 28.0, 40.0), 16.0, [0.0; 4]),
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

/// WG-1: an oversized resize must be rejected without changing the
/// previous surface size or clearing the CPU mirror / GPU pipe.
#[test]
fn test_webgpu_resize_rejects_oversized_extents() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(32, 24);
    backend.resize(u32::MAX, 16);
    assert_eq!(backend.surface_size(), (32, 24), "CPU resize guard");
    backend.resize(1 << 20, 1 << 20);
    assert_eq!(backend.surface_size(), (32, 24), "byte budget guard");

    if pollster::block_on(backend.init()).is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 32.0, 24.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    backend.end_frame();
    // Far beyond the device max texture dimension: rejected by GpuPipe.
    backend.resize(1_000_000, 24);
    assert_eq!(
        backend.surface_size(),
        (32, 24),
        "rejected GPU resize keeps prior size"
    );
    let mut px = vec![0u8; 32 * 24 * 4];
    assert!(backend.copy_framebuffer(&mut px));
    let i = (12 * 32 + 16) * 4;
    assert!(
        px[i] > 200 && px[i + 3] == 255,
        "frame intact: {:?}",
        &px[i..i + 4]
    );
}

/// WG-3: a separable (Screen) layer with a differently-sized surface map
/// must use a layer-sized copy, and a missing surface slot must not lazily
/// allocate a blank map (it mirrors Vulkan by falling back to the layer).
#[test]
fn test_webgpu_displacement_surface_separable_and_missing_slot() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::scene::{BlendMode, Displacement, DisplacementMap, MaskStyle};

    let build = |map: DisplacementMap, surface: Color| {
        vec![
            RenderCommand::PushSurface { slot: 0 },
            RenderCommand::fill_rect(Rect::new(0.0, 0.0, 22.0, 32.0), surface),
            RenderCommand::PopSurface,
            RenderCommand::PushLayer {
                rect: Some(Rect::new(10.0, 10.0, 20.0, 12.0)),
                opacity: 1.0,
                blend: BlendMode::Screen,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: Some(Displacement {
                    scale: 10.0,
                    x_channel: 0,
                    y_channel: 1,
                    map: Some(map),
                }),
                lighting: None,
                mask_style: MaskStyle::Normal,
            },
            RenderCommand::fill_rect(
                Rect::new(10.0, 10.0, 10.0, 12.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::fill_rect(
                Rect::new(20.0, 10.0, 10.0, 12.0),
                Color::rgba(0.0, 0.0, 1.0, 1.0),
            ),
            RenderCommand::PopLayer,
        ]
    };
    let mut probe = WebGpuBackend::new(44, 32);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP displacement_surface_separable: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut backend = WebGpuBackend::new(44, 32);
    assert!(pollster::block_on(backend.init()).is_ok());
    let at = |px: &[u8], x: usize, y: usize| {
        let i = (y * 44 + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    // Screen over transparent = source; the white 22x32 map shifts +5 px
    // so x=17 samples the blue half of the layer.
    backend.begin_frame();
    backend.execute(&build(
        DisplacementMap::Surface(0),
        Color::rgba(1.0, 1.0, 1.0, 1.0),
    ));
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let shifted = at(&px, 17, 16);
    assert_eq!(shifted, (0, 0, 255, 255), "sep surface displacement +5px");
    assert_eq!(at(&px, 12, 16), (255, 0, 0, 255), "left edge unshifted");
    // Black surface map => zero displacement => x=17 stays red.
    backend.begin_frame();
    backend.execute(&build(
        DisplacementMap::Surface(0),
        Color::rgba(0.0, 0.0, 0.0, 1.0),
    ));
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    assert_eq!(at(&px, 17, 16), (255, 0, 0, 255), "black map = no shift");
    // Missing slot: must not synthesize a blank target; fallback to the
    // layer's own channels (red=1 on the left half) shifts +5 px => blue.
    backend.begin_frame();
    backend.execute(&build(
        DisplacementMap::Surface(99),
        Color::rgba(0.0, 0.0, 0.0, 1.0),
    ));
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    assert_eq!(
        at(&px, 17, 16),
        (0, 0, 255, 255),
        "missing slot falls back to layer channels"
    );
}
