//! tests split part 1 (WP-19 pure move).

use super::*;

#[test]
fn test_fill_gradient_rounded() {
    let mut backend = SoftwareBackend::new(40, 40).unwrap();
    let gradient = Gradient::Linear(LinearGradient {
        spread: bitras_core::color::GradientSpread::Pad,
        interp: bitras_core::color::InterpSpace::Srgb,
        start: (5.0, 5.0),
        end: (35.0, 5.0),
        stops: vec![
            GradientStop {
                offset: 0.0,
                color: Color::rgba(0.0, 1.0, 0.0, 1.0),
            },
            GradientStop {
                offset: 1.0,
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
            },
        ],
        dither: false,
    });
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::FillGradient {
        rect: Rect::new(5.0, 5.0, 30.0, 30.0),
        gradient,
        border_radius: [5.0; 4],
    }]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // Center should be filled (green->blue gradient)
    let (r, g, b, a) = pixel_at(pixmap, 20, 20);
    assert_eq!(a, 255, "center should be opaque");
    assert!(
        g > 0 || b > 0,
        "center should have color: r={} g={} b={}",
        r,
        g,
        b
    );
}

#[test]
fn test_stroke_zero_width() {
    let mut backend = SoftwareBackend::new(20, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::stroke_rect(
        Rect::new(5.0, 5.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
        0.0,
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // tiny-skia renders width=0 as hairline (1px) -- not invisible
    let (r, _, _, a) = pixel_at(pixmap, 5, 7);
    assert!(
        a > 0,
        "hairline stroke should have alpha at (5,7), got a={}",
        a
    );
    assert!(
        r > 0,
        "hairline stroke should have red at (5,7), got r={}",
        r
    );
}

/// Cross-backend border contract: Raven (and OpenGL) paint a square border
/// as four inset edges, so the stroke starts at the rect edge and never spills
/// outside it. Software's centered path stroke covered x-1..x+1, overlapping
/// neighbouring widgets and disagreeing by one pixel on every edge.
#[test]
fn test_software_stroke_rect_is_inset_like_opengl() {
    let mut backend = SoftwareBackend::new(40, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::stroke_rect(
        Rect::new(8.0, 8.0, 24.0, 24.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
        2.0,
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    assert_eq!(
        pixel_at(pixmap, 7, 20),
        (0, 0, 0, 0),
        "border must not spill outside the rect"
    );
    let (_, _, b, a) = pixel_at(pixmap, 8, 20);
    assert!(
        b > 0 && a > 0,
        "inset border must start at x=8: b={b} a={a}"
    );
    let (_, _, b, a) = pixel_at(pixmap, 9, 20);
    assert!(b > 0 && a > 0, "2px border must cover x=9: b={b} a={a}");
    assert_eq!(
        pixel_at(pixmap, 10, 20),
        (0, 0, 0, 0),
        "border must stop at x=10"
    );
    assert_eq!(
        pixel_at(pixmap, 20, 20),
        (0, 0, 0, 0),
        "interior stays empty"
    );
}

/// A gradient on a rotated node must follow the rotation instead of being
/// replaced by its screen-space AABB (and keeping an unrotated ramp).
#[test]
fn test_software_transformed_gradient_follows_rotation() {
    let (s, c) = (45.0f32).to_radians().sin_cos();
    let (cx, cy) = (40.0f32, 40.0f32);
    let rotate: [f32; 16] = [
        c,
        s,
        0.0,
        0.0,
        -s,
        c,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        cx - c * cx + s * cy,
        cy - s * cx - c * cy,
        0.0,
        1.0,
    ];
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
    let mut scene = Scene::new();
    scene.add(Node {
        transform: Some(rotate),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(20.0, 20.0, 40.0, 40.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Gradient(Gradient::Linear(LinearGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                start: (20.0, 40.0),
                end: (60.0, 40.0),
                stops,
                dither: false,
            })),
            shadow: None,
        }),
    });
    let cmds = render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(80, 80).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    assert_eq!(
        pixel_at(pixmap, 14, 14).3,
        0,
        "the rotated gradient must not fill its AABB corner"
    );
    assert!(
        pixel_at(pixmap, 40, 14).3 > 200,
        "the diamond's top vertex must paint"
    );
    for (x, y) in [(55, 30), (25, 50)] {
        let (r, g, b, a) = pixel_at(pixmap, x, y);
        assert!(
            a > 200 && r > 70 && b > 70 && g < 40,
            "the ramp must stay perpendicular to the rotated axis at ({x},{y}), got ({r},{g},{b},{a})"
        );
    }
}

#[test]
fn test_software_projective_gradient_uses_inverse_homography() {
    let perspective: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.001, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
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
    let mut scene = Scene::new();
    scene.add(Node {
        transform: Some(perspective),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Gradient(Gradient::Linear(LinearGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                start: (0.0, 50.0),
                end: (100.0, 50.0),
                stops,
                dither: false,
            })),
            shadow: None,
        }),
    });
    let cmds = render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(120, 120).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();

    // w = 1 + 0.001*y: the far edge shrinks to x/y = 90.9, so below the
    // trapezoid must stay clear (the old AABB path painted the full square).
    assert_eq!(
        pixel_at(pixmap, 5, 95).3,
        0,
        "the projected trapezoid must not fill its old AABB"
    );
    assert!(pixel_at(pixmap, 50, 50).3 > 200, "centre must paint");
    let (r, _, b, a) = pixel_at(pixmap, 95, 10);
    assert!(
        a > 200 && b > r,
        "top-right samples the local blue end, got ({r},{b},{a})"
    );
    let (r, _, b, a) = pixel_at(pixmap, 5, 85);
    assert!(
        a > 200 && r > b,
        "bottom-left samples the local red start, got ({r},{b},{a})"
    );
}

#[test]
fn test_fill_rect_out_of_bounds() {
    let mut backend = SoftwareBackend::new(20, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 200.0, 200.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    for y in (0..20).step_by(5) {
        for x in (0..20).step_by(5) {
            let (r, _, _, a) = pixel_at(pixmap, x, y);
            assert_eq!(r, 255, "all pixels should be red at ({},{})", x, y);
            assert_eq!(a, 255, "all pixels should be opaque at ({},{})", x, y);
        }
    }
}

#[test]
fn test_stroke_out_of_bounds() {
    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::stroke_rect(
        Rect::new(-100.0, -100.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
        2.0,
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    for y in 0..10 {
        for x in 0..10 {
            assert_eq!(
                pixel_at(pixmap, x, y),
                (0, 0, 0, 0),
                "off-screen stroke should be invisible at ({},{})",
                x,
                y
            );
        }
    }
}

#[test]
fn test_rounded_rect_all_zero() {
    let rect = sk::Rect::from_xywh(0.0, 0.0, 100.0, 50.0).unwrap();
    let path = crate::gradient::build_rounded_rect_path(rect, [0.0; 4]);
    assert!(path.is_some(), "all-zero radii should produce a path");
    let path = path.unwrap();
    let bounds = path.bounds();
    assert!(
        (bounds.left() - rect.left()).abs() < 0.01,
        "left bound mismatch"
    );
    assert!(
        (bounds.top() - rect.top()).abs() < 0.01,
        "top bound mismatch"
    );
    assert!(
        (bounds.right() - rect.right()).abs() < 0.01,
        "right bound mismatch"
    );
    assert!(
        (bounds.bottom() - rect.bottom()).abs() < 0.01,
        "bottom bound mismatch"
    );
}

#[test]
fn test_rounded_rect_equal_radii() {
    let rect = sk::Rect::from_xywh(10.0, 10.0, 80.0, 60.0).unwrap();
    let path = crate::gradient::build_rounded_rect_path(rect, [10.0; 4]);
    assert!(path.is_some());
    let path = path.unwrap();
    assert!(!path.is_empty());
    let bounds = path.bounds();
    assert!(bounds.left() >= rect.left());
    assert!(bounds.top() >= rect.top());
    assert!(bounds.right() <= rect.right() + 0.01);
    assert!(bounds.bottom() <= rect.bottom() + 0.01);
}

#[test]
fn test_rounded_rect_unequal_radii() {
    let rect = sk::Rect::from_xywh(0.0, 0.0, 100.0, 100.0).unwrap();
    let radii = [5.0, 15.0, 10.0, 20.0];
    let path = crate::gradient::build_rounded_rect_path(rect, radii);
    assert!(path.is_some());
    let path = path.unwrap();
    assert!(!path.is_empty());
    let bounds = path.bounds();
    assert!(bounds.left() >= rect.left());
    assert!(bounds.top() >= rect.top());
    assert!(bounds.right() <= rect.right() + 0.01);
    assert!(bounds.bottom() <= rect.bottom() + 0.01);
}

#[test]
fn test_rounded_rect_clamping() {
    let rect = sk::Rect::from_xywh(0.0, 0.0, 30.0, 20.0).unwrap();
    let path = crate::gradient::build_rounded_rect_path(rect, [100.0; 4]);
    assert!(path.is_some());
    let path = path.unwrap();
    assert!(!path.is_empty());
    let bounds = path.bounds();
    assert!(bounds.left() >= rect.left());
    assert!(bounds.top() >= rect.top());
    assert!(bounds.right() <= rect.right() + 0.01);
    assert!(bounds.bottom() <= rect.bottom() + 0.01);
}

#[test]
fn test_rounded_rect_negative_radii() {
    let rect = sk::Rect::from_xywh(0.0, 0.0, 50.0, 50.0).unwrap();
    let path = crate::gradient::build_rounded_rect_path(rect, [-5.0, -5.0, -5.0, -5.0]);
    assert!(path.is_some());
    let path = path.unwrap();
    let bounds = path.bounds();
    assert!((bounds.width() - rect.width()).abs() < 0.01);
    assert!((bounds.height() - rect.height()).abs() < 0.01);
}

#[test]
fn test_draw_image() {
    let rgba: Vec<u8> = vec![
        255, 0, 0, 255, // (0,0) red
        0, 255, 0, 255, // (1,0) green
        0, 0, 255, 255, // (0,1) blue
        255, 255, 255, 255, // (1,1) white
    ];
    let id = image_store::register_image(2, 2, rgba).expect("valid test image");
    let handle = ImageHandle(id);

    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::draw_image(
        Rect::new(0.0, 0.0, 2.0, 2.0),
        handle,
        1.0,
    )]);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    assert_eq!(
        pixel_at(pixmap, 0, 0),
        (255, 0, 0, 255),
        "top-left should be red"
    );
    assert_eq!(
        pixel_at(pixmap, 1, 0),
        (0, 255, 0, 255),
        "top-right should be green"
    );
    assert_eq!(
        pixel_at(pixmap, 0, 1),
        (0, 0, 255, 255),
        "bottom-left should be blue"
    );
    assert_eq!(
        pixel_at(pixmap, 1, 1),
        (255, 255, 255, 255),
        "bottom-right should be white"
    );
}

/// F-069: repeat tiling through the batcher paints the 2x1
/// [red, green] strip twice across a 4px-wide rect (Nearest).
#[test]
fn test_image_repeat_tiles_pixels() {
    let rgba: Vec<u8> = vec![255, 0, 0, 255, 0, 255, 0, 255];
    let id = image_store::register_image(2, 1, rgba).expect("valid test image");
    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: Rect::new(0.0, 0.0, 4.0, 1.0),
        handle: ImageHandle(id),
        filter: bitras_core::scene::ImageFilter::Nearest,
        repeat: bitras_core::scene::ImageRepeat::Repeat,
        ..Default::default()
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut backend = SoftwareBackend::new(4, 1).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    image_store::unregister_image(id);
    let pixmap = backend.pixmap();
    assert_eq!(pixel_at(pixmap, 0, 0), (255, 0, 0, 255), "tile1 red");
    assert_eq!(pixel_at(pixmap, 1, 0), (0, 255, 0, 255), "tile1 green");
    assert_eq!(pixel_at(pixmap, 2, 0), (255, 0, 0, 255), "tile2 red");
    assert_eq!(pixel_at(pixmap, 3, 0), (0, 255, 0, 255), "tile2 green");
}

/// F-069: mirror tiling flips the second tile ([green, red]).
#[test]
fn test_image_mirror_tiles_pixels() {
    let rgba: Vec<u8> = vec![255, 0, 0, 255, 0, 255, 0, 255];
    let id = image_store::register_image(2, 1, rgba).expect("valid test image");
    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: Rect::new(0.0, 0.0, 4.0, 1.0),
        handle: ImageHandle(id),
        filter: bitras_core::scene::ImageFilter::Nearest,
        repeat: bitras_core::scene::ImageRepeat::Mirror,
        ..Default::default()
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut backend = SoftwareBackend::new(4, 1).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    image_store::unregister_image(id);
    let pixmap = backend.pixmap();
    assert_eq!(pixel_at(pixmap, 1, 0), (0, 255, 0, 255), "tile1 green");
    assert_eq!(
        pixel_at(pixmap, 2, 0),
        (0, 255, 0, 255),
        "mirrored tile starts green"
    );
    assert_eq!(
        pixel_at(pixmap, 3, 0),
        (255, 0, 0, 255),
        "mirrored tile ends red"
    );
}

/// F-075: Fill::Image tiles through rects and clips through paths.
#[test]
fn test_image_fill_rect_and_path_pixels() {
    use bitras_core::geometry::{Path2D, PathCommand};
    use bitras_core::scene::{Fill, ImageFilter, ImageRepeat, PathNode, RectNode};

    let id = image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let img_fill = || Fill::Image {
        handle: ImageHandle(id),
        repeat: ImageRepeat::Repeat,
        filter: ImageFilter::Nearest,
    };

    // Rect fill: 4x1 rect shows the 2px strip twice.
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 4.0, 1.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: img_fill(),
        shadow: None,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(4, 1).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    assert_eq!(pixel_at(pixmap, 0, 0), (255, 0, 0, 255), "rect tile1 red");
    assert_eq!(pixel_at(pixmap, 3, 0), (0, 255, 0, 255), "rect tile2 green");

    // Path fill: right-triangle (0,0)-(8,0)-(0,8); inside paints the
    // image, the far corner stays transparent.
    let mut path = Path2D::new();
    path.commands = vec![
        PathCommand::MoveTo(0.0, 0.0),
        PathCommand::LineTo(8.0, 0.0),
        PathCommand::LineTo(0.0, 8.0),
        PathCommand::Close,
    ];
    let mut scene = Scene::new();
    scene.add(Node::path(PathNode {
        path,
        fill: Some(img_fill()),
        fill_rule: bitras_core::scene::ClipRule::NonZero,
        stroke: None,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(8, 8).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    image_store::unregister_image(id);
    let pixmap = backend.pixmap();
    assert_eq!(pixel_at(pixmap, 6, 0).3, 255, "inside triangle paints");
    assert_eq!(pixel_at(pixmap, 6, 6).3, 0, "outside triangle stays clear");
}

/// F-078: arithmetic blend (k2=k3=1) adds layer over backdrop.
#[test]
fn test_arithmetic_blend_pixels() {
    use bitras_core::scene::BlendMode;

    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
        RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: BlendMode::Arithmetic {
                k1: 0.0,
                k2: 1.0,
                k3: 1.0,
                k4: 0.0,
            },
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: Default::default(),
        },
        RenderCommand::fill_rect(
            Rect::new(5.0, 0.0, 10.0, 10.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ];
    let mut backend = SoftwareBackend::new(20, 10).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    assert_eq!(
        pixel_at(pixmap, 7, 5),
        (255, 0, 255, 255),
        "overlap adds to magenta"
    );
    assert_eq!(
        pixel_at(pixmap, 2, 5),
        (0, 0, 255, 255),
        "backdrop-only preserved"
    );
    assert_eq!(
        pixel_at(pixmap, 12, 5),
        (255, 0, 0, 255),
        "layer-only paints"
    );
}

/// F-084: SDF text renders ink and differs from coverage at edges.
#[test]
fn test_text_sdf_pixels() {
    use bitras_core::scene::{Node, Scene, TextNode};

    let render = |sdf: bool| {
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
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(160, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().data().to_vec()
    };
    let plain = render(false);
    let sdf = render(true);
    let max_a = sdf
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3])
        .max()
        .unwrap_or(0);
    assert!(max_a > 200, "sdf ink must be opaque somewhere: {max_a}");
    let max_diff = plain
        .iter()
        .zip(&sdf)
        .map(|(a, b)| (*a as i32 - *b as i32).abs())
        .max()
        .unwrap_or(0);
    assert!(
        max_diff > 10,
        "sdf edges must differ from coverage: {max_diff}"
    );
}

/// F-085 (#61): large-surface layer passes run row-parallel and
/// stay bit-identical to the sequential math (sampled pixels).
#[test]
fn test_parallel_layer_passes_large_pixels() {
    use bitras_core::scene::{MorphOp, Morphology};

    // 800x400 = 320k px > the 256k parallel threshold.
    let cmds = vec![
        RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: bitras_core::scene::BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: Some(Morphology {
                op: MorphOp::Dilate,
                radius: [2.0, 2.0],
            }),
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: Default::default(),
        },
        RenderCommand::fill_rect(
            Rect::new(100.0, 100.0, 400.0, 200.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ];
    let render = || {
        let mut backend = SoftwareBackend::new(800, 400).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().data().to_vec()
    };
    let first = render();
    let px = |data: &[u8], x: usize, y: usize| {
        let i = (y * 800 + x) * 4;
        (data[i], data[i + 1], data[i + 2], data[i + 3])
    };
    // Dilate by 2: two pixels outside the rect edge are fully red,
    // three pixels outside stay transparent.
    assert_eq!(px(&first, 98, 200), (255, 0, 0, 255), "dilated edge");
    assert_eq!(px(&first, 97, 200), (0, 0, 0, 0), "beyond dilate radius");
    assert_eq!(px(&first, 300, 200), (255, 0, 0, 255), "interior");
    let second = render();
    assert_eq!(first, second, "parallel passes are deterministic");
}

/// F-093 (#61): large blurred shadows run row-parallel and stay
/// deterministic (separable passes over snapshots).
/// F-112: banded execution (large frame) is pixel-identical to
/// the direct path, including content crossing band boundaries.
#[test]
fn test_banded_execution_matches_direct_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, LinearGradient};
    use bitras_core::scene::{Node, Scene, TextNode};

    let stops = vec![
        bitras_core::color::GradientStop {
            offset: 0.0,
            color: Color::rgba(0.9, 0.2, 0.2, 1.0),
        },
        bitras_core::color::GradientStop {
            offset: 1.0,
            color: Color::rgba(0.2, 0.2, 0.9, 1.0),
        },
    ];
    let mut scene = Scene::new();
    // Rects straddling the 256px band boundary + a tall gradient.
    for y in [240.0f32, 300.0, 500.0] {
        scene.add(Node::rect(bitras_core::scene::RectNode {
            rect: Rect::new(40.0, y, 200.0, 40.0),
            border_radius: [4.0; 4],
            border_width: 2.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            material: bitras_core::scene::Material::Solid,
            fill: bitras_core::scene::Fill::Color(Color::rgba(0.2, 0.7, 0.3, 1.0)),
            shadow: None,
        }));
    }
    scene.add(Node::text(TextNode {
        rect: Rect::new(300.0, 250.0, 400.0, 60.0),
        text: "banded text 123".into(),
        font: Default::default(),
        font_size: 28.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: bitras_core::scene::TextAlign::Left,
        vertical_align: bitras_core::scene::VerticalAlign::Top,
        direction: bitras_core::scene::TextDirection::Auto,
        line_height: None,
        wrapping: bitras_core::scene::TextWrap::None,
        letter_spacing: 0.0,
        ellipsize: bitras_core::scene::EllipsizeMode::Off,
        embolden: false,
        hinting: Default::default(),
        gradient_fill: None,
        sdf: false,
        pattern_fill: None,
        shadow: None,
        outline: None,
        spans: Vec::new(),
    }));
    let mut cmds = bitras_core::render_graph::build(&scene);
    cmds.push(RenderCommand::fill_gradient(
        Rect::new(500.0, 100.0, 300.0, 450.0),
        Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Srgb,
            start: (500.0, 100.0),
            end: (800.0, 550.0),
            stops,
            dither: false,
        }),
    ));
    let render = |banded: bool| {
        let mut backend = SoftwareBackend::new(900, 600).unwrap();
        backend.set_banding(banded);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        backend.pixmap().data().to_vec()
    };
    let direct = render(false);
    let split = render(true);
    let mut diff_bbox = (usize::MAX, usize::MAX, 0usize, 0usize, 0usize);
    for (i, (a, b)) in direct.iter().zip(&split).enumerate() {
        if a != b {
            let px = i / 4;
            let (x, y) = (px % 900, px / 900);
            diff_bbox.0 = diff_bbox.0.min(x);
            diff_bbox.1 = diff_bbox.1.min(y);
            diff_bbox.2 = diff_bbox.2.max(x);
            diff_bbox.3 = diff_bbox.3.max(y);
            diff_bbox.4 += 1;
        }
    }
    assert!(
        diff_bbox.4 == 0,
        "banded execution must be pixel-identical; diff bbox (x0,y0,x1,y1,count): {diff_bbox:?}"
    );
}

/// P1b (multithreading repair): pooled band backends reused across
/// frames must stay pixel-identical on every frame (stale clip
/// masks/counters/caches from the previous frame would corrupt
/// frame 2 -- fresh backends used to hide that class).
#[test]
fn test_banded_pool_reuse_matches_direct_pixels() {
    use bitras_core::scene::{Node, Scene};
    let mut scene = Scene::new();
    for y in [240.0f32, 300.0, 500.0] {
        scene.add(Node::rect(bitras_core::scene::RectNode {
            rect: Rect::new(40.0, y, 200.0, 40.0),
            border_radius: [4.0; 4],
            border_width: 2.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            material: bitras_core::scene::Material::Solid,
            fill: bitras_core::scene::Fill::Color(Color::rgba(0.2, 0.7, 0.3, 1.0)),
            shadow: None,
        }));
    }
    let cmds = bitras_core::render_graph::build(&scene);
    let mut direct_backend = SoftwareBackend::new(900, 600).unwrap();
    direct_backend.begin_frame();
    direct_backend.execute(&cmds);
    direct_backend.end_frame();
    let direct = direct_backend.pixmap().data().to_vec();

    let mut banded = SoftwareBackend::new(900, 600).unwrap();
    banded.set_banding(true);
    for frame in 0..3 {
        banded.begin_frame();
        banded.execute(&cmds);
        banded.end_frame();
        assert_eq!(
            banded.pixmap().data(),
            direct.as_slice(),
            "banded frame {frame} (pooled reuse) must match direct"
        );
    }
    // Bands partition the 600px surface (sized by
    // available_parallelism, floor 64px); the pool keeps exactly
    // one member per band after the blit.
    assert!(
        banded.band_pool.len() >= 2,
        "pool keeps one member per band"
    );
    assert_eq!(
        banded
            .band_pool
            .iter()
            .map(|b| b.pixmap().height())
            .sum::<u32>(),
        600,
        "pool members partition the full surface height"
    );
    assert!(
        banded.band_pool.iter().all(|b| b.banding_active),
        "pool members stay marked banding_active (no recursive banding)"
    );
}

/// F-243 hybrid-blit oracle: `execute` without a preceding
/// `begin_frame` (and a second `execute` within one frame) must
/// accumulate exactly like serial -- the memcpy blit is only used
/// while the pixmap is still freshly cleared.
#[test]
fn test_banded_accumulates_without_begin_frame_like_serial() {
    use bitras_core::scene::{Node, Scene};
    let rect_node = |x: f32, y: f32, c: Color| {
        Node::rect(bitras_core::scene::RectNode {
            rect: Rect::new(x, y, 300.0, 200.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: bitras_core::scene::Material::Solid,
            fill: bitras_core::scene::Fill::Color(c),
            shadow: None,
        })
    };
    let mut s1 = Scene::new();
    s1.add(rect_node(100.0, 100.0, Color::rgba(1.0, 0.0, 0.0, 0.5)));
    let mut s2 = Scene::new();
    s2.add(rect_node(200.0, 200.0, Color::rgba(0.0, 0.0, 1.0, 0.5)));
    let cmds1 = bitras_core::render_graph::build(&s1);
    let cmds2 = bitras_core::render_graph::build(&s2);

    // No begin_frame at all: two accumulating executes.
    let run = |banded: bool| {
        let mut backend = SoftwareBackend::new(900, 600).unwrap();
        backend.set_banding(banded);
        backend.execute(&cmds1);
        backend.execute(&cmds2);
        backend.pixmap().data().to_vec()
    };
    assert_eq!(
        run(true),
        run(false),
        "banded accumulation without begin_frame must match serial"
    );

    // begin_frame, then two executes: first may memcpy, second
    // must accumulate via the fallback blit.
    let run2 = |banded: bool| {
        let mut backend = SoftwareBackend::new(900, 600).unwrap();
        backend.set_banding(banded);
        backend.begin_frame();
        backend.execute(&cmds1);
        backend.execute(&cmds2);
        backend.end_frame();
        backend.pixmap().data().to_vec()
    };
    assert_eq!(
        run2(true),
        run2(false),
        "banded accumulation within one frame must match serial"
    );
}

/// P3 oracle (multithreading plan): a clip path crossing band
/// boundaries stays pixel-identical under bucketed banding, and
/// the banding path actually engages (pool populated).
#[test]
fn test_banded_clip_matches_direct_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipPath, ClipRule};

    let mut clip = Path2D::new();
    clip.move_to(100.0, 140.0);
    clip.line_to(700.0, 140.0);
    clip.line_to(700.0, 460.0);
    clip.line_to(100.0, 460.0);
    clip.close();

    let mut scene = Scene::new();
    scene.add(Node {
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(40.0, 100.0, 800.0, 400.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: bitras_core::scene::Material::Solid,
            fill: bitras_core::scene::Fill::Color(Color::rgba(0.2, 0.5, 0.8, 1.0)),
            shadow: None,
        }),
        clip: None,
        clip_path: Some(ClipPath {
            path: clip,
            rule: ClipRule::NonZero,
        }),
        mask_filter: None,
        opacity: 1.0,
        transform: None,
    });
    let cmds = bitras_core::render_graph::build(&scene);

    let mut direct_backend = SoftwareBackend::new(900, 600).unwrap();
    direct_backend.begin_frame();
    direct_backend.execute(&cmds);
    direct_backend.end_frame();
    let direct = direct_backend.pixmap().data().to_vec();

    let mut banded = SoftwareBackend::new(900, 600).unwrap();
    banded.set_banding(true);
    banded.begin_frame();
    banded.execute(&cmds);
    banded.end_frame();
    assert!(
        !banded.band_pool.is_empty(),
        "banding must engage for the clip scene"
    );
    assert_eq!(
        banded.pixmap().data(),
        direct.as_slice(),
        "bucketed banding must be pixel-identical (clip)"
    );
}

/// P3 oracle finding: tiny-skia image filtering differs at band
/// edges, so frames with images fall back to serial execution
/// (pool stays empty) and remain pixel-identical by construction.
#[test]
fn test_banded_rotated_image_falls_back_to_serial() {
    let pixels: Vec<u8> = (0..64u32).map(|i| ((i * 37) % 251) as u8).collect();
    let id = bitras_core::image_store::register_image(4, 4, pixels).expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);

    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: Rect::new(300.0, 250.0, 240.0, 180.0),
        handle,
        rotation: 0.6,
        ..Default::default()
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut direct_backend = SoftwareBackend::new(900, 600).unwrap();
    direct_backend.begin_frame();
    direct_backend.execute(&cmds);
    direct_backend.end_frame();
    let direct = direct_backend.pixmap().data().to_vec();

    let mut banded = SoftwareBackend::new(900, 600).unwrap();
    banded.set_banding(true);
    banded.begin_frame();
    banded.execute(&cmds);
    banded.end_frame();
    bitras_core::image_store::unregister_image(id);
    assert!(
        banded.band_pool.is_empty(),
        "image frames must not engage banding (dest-height-sensitive filtering)"
    );
    assert_eq!(
        banded.pixmap().data(),
        direct.as_slice(),
        "serial fallback must match direct"
    );
}

/// P3 adversarial oracle: SVG content overflowing its destination
/// rect is drawn outside the rect bounds in serial rendering, so
/// rect-bounded band assignment would lose the overflow strip at
/// band edges (measured in the isolated tree). SVG frames fall
/// back to serial banding eligibility (pool stays empty).
#[test]
fn test_banded_svg_overflow_falls_back_to_serial() {
    use bitras_core::svg::SvgDocument;
    let doc = SvgDocument::parse(
        "<svg viewBox=\"0 0 100 100\" xmlns=\"http://www.w3.org/2000/svg\">\
         <rect x=\"-50\" y=\"-50\" width=\"200\" height=\"200\" fill=\"#cc3322\"/></svg>",
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(200.0, 200.0, 100.0, 100.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut direct_backend = SoftwareBackend::new(900, 600).unwrap();
    direct_backend.begin_frame();
    direct_backend.execute(&cmds);
    direct_backend.end_frame();
    let direct = direct_backend.pixmap().data().to_vec();

    let mut banded = SoftwareBackend::new(900, 600).unwrap();
    banded.set_banding(true);
    banded.begin_frame();
    banded.execute(&cmds);
    banded.end_frame();
    assert!(
        banded.band_pool.is_empty(),
        "SVG frames must not engage banding (unbounded overflow)"
    );
    assert_eq!(
        banded.pixmap().data(),
        direct.as_slice(),
        "serial fallback must match direct (SVG overflow)"
    );
}

/// P3 adversarial oracle: on-path glyph ascenders rise ~1em above
/// the path -- past the bounds pad -- so text-on-path frames fall
/// back to serial execution (pool stays empty, pixels identical).
#[test]
fn test_banded_text_on_path_falls_back_to_serial() {
    use bitras_core::geometry::Path2D;
    let mut path = Path2D::new();
    path.move_to(40.0, 95.0);
    path.line_to(500.0, 95.0);
    let cmds = vec![RenderCommand::DrawTextRunOnPath {
        text: "HHHHHHHHHH".to_string(),
        rect: Rect::new(40.0, 95.0, 460.0, 28.0),
        font: bitras_core::resources::handle::FontDescriptor::new("sans", 400, 0),
        font_size: 28.0,
        color: Color::rgba(0.95, 0.95, 0.95, 1.0),
        path,
        start_offset: 0.0,
        right_side: false,
    }];

    let mut direct_backend = SoftwareBackend::new(900, 600).unwrap();
    direct_backend.begin_frame();
    direct_backend.execute(&cmds);
    direct_backend.end_frame();
    let direct = direct_backend.pixmap().data().to_vec();

    let mut banded = SoftwareBackend::new(900, 600).unwrap();
    banded.set_banding(true);
    banded.begin_frame();
    banded.execute(&cmds);
    banded.end_frame();
    assert!(
        banded.band_pool.is_empty(),
        "text-on-path frames must not engage banding (ascender overflow)"
    );
    assert_eq!(
        banded.pixmap().data(),
        direct.as_slice(),
        "serial fallback must match direct (text on path)"
    );
}

/// F-244 residual probe: SDF text (glyph masks padded by
/// SDF_PADDING beyond the ink box) crossing band boundaries must
/// stay pixel-identical under bucketed banding. Rows every 37px
/// guarantee boundary crossings at any parallelism-derived band
/// height; small font keeps the bounds pad comparable to the
/// SDF spread.
#[test]
fn test_banded_sdf_text_matches_direct_pixels() {
    use bitras_core::scene::{Node, Scene, TextAlign, TextNode, VerticalAlign};
    let mut scene = Scene::new();
    for i in 0..14u32 {
        let y = 20.0 + i as f32 * 37.0;
        scene.add(Node::text(TextNode {
            rect: Rect::new(40.0, y, 500.0, 24.0),
            text: "SDF banded 123".into(),
            font: Default::default(),
            font_size: 14.0,
            color: Color::rgba(0.9, 0.9, 0.9, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: Default::default(),
            sdf: true,
            ..TextNode::default()
        }));
    }
    let cmds = bitras_core::render_graph::build(&scene);
    let render = |banded: bool| {
        let mut backend = SoftwareBackend::new(900, 600).unwrap();
        backend.set_banding(banded);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        backend.pixmap().data().to_vec()
    };
    assert_eq!(
        render(true),
        render(false),
        "bucketed banding must be pixel-identical (SDF text)"
    );
}

/// F-244: banded frames aggregate layout/shape/blit counters from
/// band members (previously layout_calls read 0 under banding).
#[test]
fn test_banded_frame_timing_aggregates_layout_counters() {
    use bitras_core::scene::{Node, Scene, TextAlign, TextNode, VerticalAlign};
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(40.0, 100.0, 500.0, 60.0),
        text: "timing counters".into(),
        font: Default::default(),
        font_size: 28.0,
        color: Color::rgba(0.9, 0.9, 0.9, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: Default::default(),
        ..TextNode::default()
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(900, 600).unwrap();
    backend.set_banding(true);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let timing = backend.take_frame_timing();
    assert!(
        timing.layout_calls > 0,
        "banded frame must aggregate layout counters, got {timing:?}"
    );
    assert!(
        timing.glyph_count > 0,
        "glyphs must be counted under banding"
    );
}

/// F-238 (eval D-29): gradient-free AND gradient streams replay the
/// SHARED command slice under origin+translate banding (no clone)
/// and stay pixel-identical to the direct path.
#[test]
fn test_banded_shared_stream_matches_direct_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, LinearGradient};
    use bitras_core::scene::{Node, Scene, TextNode};

    let mut scene = Scene::new();
    for y in [240.0f32, 300.0, 500.0] {
        scene.add(Node::rect(bitras_core::scene::RectNode {
            rect: Rect::new(40.0, y, 200.0, 40.0),
            border_radius: [4.0; 4],
            border_width: 2.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            material: bitras_core::scene::Material::Solid,
            fill: bitras_core::scene::Fill::Color(Color::rgba(0.2, 0.7, 0.3, 1.0)),
            shadow: None,
        }));
    }
    scene.add(Node::text(TextNode {
        rect: Rect::new(300.0, 250.0, 400.0, 60.0),
        text: "banded text 123".into(),
        font: Default::default(),
        font_size: 28.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: bitras_core::scene::TextAlign::Left,
        vertical_align: bitras_core::scene::VerticalAlign::Top,
        direction: bitras_core::scene::TextDirection::Auto,
        line_height: None,
        wrapping: bitras_core::scene::TextWrap::None,
        letter_spacing: 0.0,
        ellipsize: bitras_core::scene::EllipsizeMode::Off,
        embolden: false,
        hinting: Default::default(),
        gradient_fill: None,
        sdf: false,
        pattern_fill: None,
        shadow: None,
        outline: None,
        spans: Vec::new(),
    }));
    let mut cmds = bitras_core::render_graph::build(&scene);
    cmds.push(RenderCommand::fill_gradient(
        Rect::new(500.0, 100.0, 300.0, 450.0),
        Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Srgb,
            start: (500.0, 100.0),
            end: (800.0, 550.0),
            stops: vec![
                bitras_core::color::GradientStop {
                    offset: 0.0,
                    color: Color::rgba(0.9, 0.2, 0.2, 1.0),
                },
                bitras_core::color::GradientStop {
                    offset: 1.0,
                    color: Color::rgba(0.2, 0.2, 0.9, 1.0),
                },
            ],
            dither: false,
        }),
    ));
    let render = |banded: bool| {
        let mut backend = SoftwareBackend::new(900, 600).unwrap();
        backend.set_banding(banded);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        backend.pixmap().data().to_vec()
    };
    assert_eq!(
        render(false),
        render(true),
        "shared-stream banding (incl. gradient endpoint translation) must be pixel-identical"
    );
}

/// S5 M2: direct-write bands must stay pixel-identical for paths
/// crossing band boundaries (self-intersecting star under both fill
/// rules, strokes, rounded rects, gradients) -- and must not touch
/// the workers' owned pixmaps (that would mean the legacy blit ran).
#[test]
fn test_banded_boundary_paths_fall_back_to_serial() {
    use bitras_core::geometry::Path2D;
    let mut star = Path2D::new();
    for i in 0..10 {
        let ang = (i as f32) * std::f32::consts::TAU / 10.0 - std::f32::consts::FRAC_PI_2;
        let r = if i % 2 == 0 { 190.0 } else { 75.0 };
        let (x, y) = (256.0 + ang.cos() * r, 256.0 + ang.sin() * r);
        if i == 0 {
            star.move_to(x, y);
        } else {
            star.line_to(x, y);
        }
    }
    star.close();
    let mut diag = Path2D::new();
    diag.move_to(20.5, 470.25);
    diag.line_to(250.75, 130.5);
    diag.line_to(490.25, 330.75);
    let cmds = vec![
        RenderCommand::fill_path(
            star.clone(),
            Color::rgba(0.9, 0.3, 0.1, 0.85),
            bitras_core::scene::ClipRule::EvenOdd,
        ),
        RenderCommand::fill_path(
            star,
            Color::rgba(0.1, 0.5, 0.9, 0.6),
            bitras_core::scene::ClipRule::NonZero,
        ),
        RenderCommand::stroke_path(diag, Color::rgba(0.0, 0.0, 0.0, 1.0), 7.0),
    ];
    let render = |banded: bool| {
        let mut b = SoftwareBackend::new(512, 512).unwrap();
        b.set_banding(banded);
        b.begin_frame();
        b.execute(&cmds);
        b.end_frame();
        let px = b.pixmap().data().to_vec();
        (px, b.band_pool.len())
    };
    let (expected, _) = render(false);
    let (got, pool_len) = render(true);
    assert_eq!(
        got, expected,
        "boundary-crossing paths must match serial pixels exactly"
    );
    assert_eq!(
        pool_len, 0,
        "boundary-crossing path streams must fall back to serial (no band pool use)"
    );
}

/// F-238 (eval D-31): a sized layer (batcher bounds) composites at
/// its origin with group opacity, and the pool copes with a
/// different size next frame.
#[test]
fn test_sized_layer_composites_at_origin() {
    let mut backend = SoftwareBackend::new(600, 500).unwrap();
    let layer = |rect: Rect| -> Vec<RenderCommand> {
        vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 600.0, 500.0),
                Color::rgba(1.0, 1.0, 1.0, 1.0),
            ),
            RenderCommand::PushLayer {
                opacity: 0.5,
                blend: bitras_core::scene::BlendMode::SourceOver,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: bitras_core::scene::MaskStyle::Normal,
                rect: Some(rect),
            },
            RenderCommand::fill_rect(rect, Color::rgba(1.0, 0.0, 0.0, 1.0)),
            RenderCommand::PopLayer,
        ]
    };
    let run = |backend: &mut SoftwareBackend, rect: Rect, x: u32, y: u32| {
        RenderBackend::begin_frame(backend);
        RenderBackend::execute(backend, &layer(rect));
        RenderBackend::end_frame(backend);
        pixel_at(backend.pixmap(), x, y)
    };
    // Frame 1: 40x30 layer at (500,400).
    let inside = run(&mut backend, Rect::new(500.0, 400.0, 40.0, 30.0), 520, 415);
    assert!(
        inside.0 > 250 && inside.1 > 100 && inside.1 < 160,
        "half-opacity red over white ≈ (255,128,128), got {inside:?}"
    );
    let outside = run(&mut backend, Rect::new(500.0, 400.0, 40.0, 30.0), 20, 15);
    assert_eq!(
        outside,
        (255, 255, 255, 255),
        "outside the layer stays white"
    );
    // Frame 2: different size/origin (pool must not serve wrong dims).
    let inside2 = run(&mut backend, Rect::new(100.0, 100.0, 20.0, 20.0), 110, 110);
    assert!(
        inside2.0 > 250 && inside2.1 > 100 && inside2.1 < 160,
        "second sized layer also composites at its origin, got {inside2:?}"
    );
}

/// F-198: banding is experimental and must not run on the default path,
/// even for a frame that comfortably meets the size threshold.
#[test]
fn test_banding_is_opt_in() {
    let cmds = [RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 64.0, 64.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )];
    let mut backend = SoftwareBackend::new(512, 512).unwrap();
    assert!(!backend.banding(), "off by default");
    assert!(
        !backend.try_execute_banded(&cmds),
        "a large default frame stays on the single-threaded path"
    );
    backend.set_banding(true);
    assert!(backend.banding());
    assert!(
        backend.try_execute_banded(&cmds),
        "explicit opt-in runs the band path"
    );
}

#[test]
fn test_parallel_shadow_blur_large_pixels() {
    let cmds = vec![RenderCommand::draw_shadow(
        Rect::new(50.0, 10.0, 700.0, 380.0),
        bitras_core::scene::Shadow {
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            offset: (0.0, 0.0),
            blur_radius: 10.0,
            style: bitras_core::scene::MaskStyle::Normal,
        },
    )];
    let render = || {
        let mut backend = SoftwareBackend::new(800, 400).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().data().to_vec()
    };
    let first = render();
    let px = |data: &[u8], x: usize, y: usize| data[(y * 800 + x) * 4 + 3];
    assert!(px(&first, 400, 200) > 200, "shadow center opaque");
    assert_eq!(px(&first, 5, 5), 0, "far corner clear");
    assert!(px(&first, 45, 200) > 0, "blur halo bleeds past the edge");
    assert_eq!(first, render(), "parallel shadow blur is deterministic");
}

// WP-19: SVG test chunks split into submodules (pure move).
