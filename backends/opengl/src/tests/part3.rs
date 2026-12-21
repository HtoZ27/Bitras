//! tests split part 3 (WP-19 pure move).

use super::*;

/// Stage-2b: the tessellation cache must be transparent -- the
/// second identical frame (cache hit) paints exactly like the
/// first (cache miss), for both stencil rules.
#[test]
fn test_gl_clip_tess_cache_transparent_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    with_headless_gl(160, 120, "gl_clip_tess_cache", |backend| {
        for rule in [ClipRule::NonZero, ClipRule::EvenOdd] {
            let mut p = Path2D::new();
            p.add_ellipse(80.0, 60.0, 50.0, 35.0);
            let cmds = vec![
                RenderCommand::clip_op(p, rule, ClipCombine::Intersect),
                RenderCommand::fill_rect(
                    Rect::new(0.0, 0.0, 160.0, 120.0),
                    Color::rgba(1.0, 0.0, 0.0, 1.0),
                ),
            ];
            let mut frames = Vec::new();
            for _ in 0..2 {
                backend.begin_frame();
                backend.execute(&cmds);
                backend.end_frame();
                frames.push(backend.pixels());
            }
            assert_eq!(frames[0], frames[1], "cache hit frame differs for {rule:?}");
            let at = |px: &[u8], x: usize, y: usize| px[(y * 160 + x) * 4 + 3];
            assert!(
                at(&frames[1], 80, 60) > 200,
                "center inside ellipse ({rule:?})"
            );
            assert_eq!(at(&frames[1], 5, 5), 0, "corner outside ellipse ({rule:?})");
        }
    });
}

/// Stage-1 hybrid clip: 12 nested rect clips exceed the old
/// 8-bit stencil depth; rects now ride the hardware scissor
/// (CPU intersection) so the innermost bounds apply fully.
#[test]
fn test_gl_deep_rect_clips_pixel() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    with_headless_gl(96, 64, "gl_deep_rect_clips", |backend| {
        let mut cmds = Vec::new();
        for i in 0..12 {
            let inset = (i * 2) as f32;
            let mut p = Path2D::new();
            p.add_rect(bitras_core::geometry::Rect::new(
                inset,
                inset,
                96.0 - 2.0 * inset,
                64.0 - 2.0 * inset,
            ));
            cmds.push(RenderCommand::clip_op(
                p,
                ClipRule::NonZero,
                ClipCombine::Intersect,
            ));
        }
        cmds.push(RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ));
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 96 + x) * 4;
            (px[i] as i32, px[i + 3] as i32)
        };
        assert!(
            at(48, 32).0 > 200,
            "innermost rect painted: {:?}",
            at(48, 32)
        );
        assert_eq!(
            at(19, 19).1,
            0,
            "inside clip 9 but outside clip 10 (inset 20): {:?}",
            at(19, 19)
        );
        assert_eq!(at(2, 2).1, 0, "outside clip 1: {:?}", at(2, 2));
    });
}

/// Rect scissor and path stencil compose: rect clip limits to
/// its area, circle clip (stencil) further limits inside it,
/// and ResetClipPath clears both.
#[test]
fn test_gl_rect_and_path_clips_compose_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    with_headless_gl(60, 40, "gl_rect_path_clips", |backend| {
        let mut rect = Path2D::new();
        rect.add_rect(bitras_core::geometry::Rect::new(0.0, 0.0, 40.0, 40.0));
        let mut circle = Path2D::new();
        circle.add_ellipse(20.0, 20.0, 15.0, 15.0);
        let cmds = vec![
            RenderCommand::clip_op(rect, ClipRule::NonZero, ClipCombine::Intersect),
            RenderCommand::clip_op(circle, ClipRule::NonZero, ClipCombine::Intersect),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::reset_clip_path(),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 8.0, 8.0),
                Color::rgba(0.0, 1.0, 0.0, 1.0),
            ),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i] as i32, px[i + 1] as i32, px[i + 3] as i32)
        };
        assert!(
            at(20, 20).0 > 200,
            "inside rect+circle red: {:?}",
            at(20, 20)
        );
        assert_eq!(
            at(38, 38).2,
            0,
            "inside rect but outside circle stays clear: {:?}",
            at(38, 38)
        );
        assert_eq!(
            at(2, 2).1,
            255,
            "reset cleared scissor+stencil, green corner repainted: {:?}",
            at(2, 2)
        );
    });
}

/// F-063: inverse fill/clip paint the complement (GL stencil).
#[test]
fn test_gl_inverse_fill_rules_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    with_headless_gl(60, 40, "gl_inverse_rules", |backend| {
        let mut rect = Path2D::new();
        rect.move_to(15.0, 10.0)
            .line_to(45.0, 10.0)
            .line_to(45.0, 30.0)
            .line_to(15.0, 30.0)
            .close();
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::fill_path(
                rect.clone(),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
                ClipRule::InverseEvenOdd,
            ),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (
                px[i] as i32,
                px[i + 1] as i32,
                px[i + 2] as i32,
                px[i + 3] as i32,
            )
        };
        assert!(
            at(30, 20).0 < 80,
            "inside inverse fill stays backdrop: {:?}",
            at(30, 20)
        );
        assert!(
            at(5, 5).0 > 200,
            "outside inverse fill paints red: {:?}",
            at(5, 5)
        );

        let cmds = vec![
            RenderCommand::set_clip_path(rect.clone(), ClipRule::InverseNonZero),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(0.0, 1.0, 0.0, 1.0),
            ),
            RenderCommand::reset_clip_path(),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (
                px[i] as i32,
                px[i + 1] as i32,
                px[i + 2] as i32,
                px[i + 3] as i32,
            )
        };
        assert_eq!(
            at(30, 20).3,
            0,
            "inside inverse clip stays clear: {:?}",
            at(30, 20)
        );
        assert!(
            at(5, 5).1 > 200,
            "outside inverse clip paints green: {:?}",
            at(5, 5)
        );
    });
}

/// F-075: Fill::Image tiles through a rect fill (GL).
#[test]
fn test_gl_rect_image_fill_pixels() {
    use bitras_core::scene::{Fill, ImageFilter, ImageRepeat, Node, RectNode, Scene};

    let id = bitras_core::image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 4.0, 1.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: bitras_core::scene::Material::Solid,
        fill: Fill::Image {
            handle: bitras_core::resources::handle::ImageHandle(id),
            repeat: ImageRepeat::Repeat,
            filter: ImageFilter::Nearest,
        },
        shadow: None,
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    with_headless_gl(4, 1, "gl_rect_image_fill", |backend| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize| (px[x * 4], px[x * 4 + 1], px[x * 4 + 2], px[x * 4 + 3]);
        assert_eq!(at(0), (255, 0, 0, 255), "tile1 red");
        assert_eq!(at(3), (0, 255, 0, 255), "tile2 green");
    });
    bitras_core::image_store::unregister_image(id);
}

/// F-078: arithmetic blend adds layer over backdrop (GL).
#[test]
fn test_gl_arithmetic_blend_pixels() {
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
    with_headless_gl(20, 10, "gl_arithmetic", |backend| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 20 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        assert_eq!(at(7, 5), (255, 0, 255, 255), "overlap adds to magenta");
        assert_eq!(at(2, 5), (0, 0, 255, 255), "backdrop-only preserved");
        assert_eq!(at(12, 5), (255, 0, 0, 255), "layer-only paints");
    });
}

/// F-077: bicubic upscale diverges from bilinear at the edge (GL).
#[test]
fn test_gl_image_bicubic_pixels() {
    let id = bitras_core::image_store::register_image(
        4,
        1,
        vec![
            0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255,
        ],
    )
    .expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);

    with_headless_gl(16, 1, "gl_image_bicubic", |backend| {
        let mut render = |filter| {
            let cmds = vec![RenderCommand::draw_image_styled(
                Rect::new(0.0, 0.0, 16.0, 1.0),
                handle,
                1.0,
                0.0,
                filter,
            )];
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            let px = backend.pixels();
            (0..16).map(|i| px[i * 4] as i32).collect::<Vec<_>>()
        };
        let bilin = render(bitras_core::scene::ImageFilter::Bilinear);
        let bicubic = render(bitras_core::scene::ImageFilter::Bicubic);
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
    });
    bitras_core::image_store::unregister_image(id);
}

/// F-084: SDF text renders ink and differs from coverage (GL).
#[test]
fn test_gl_text_sdf_pixels() {
    use bitras_core::scene::{Node, Scene, TextNode};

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

    with_headless_gl(160, 40, "gl_text_sdf", |backend| {
        let mut render = |sdf: bool| {
            let cmds = scene_for(sdf);
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            backend.pixels()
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
    });
}

/// F-073: gradient fill tints glyphs along the ramp (GL).
#[test]
fn test_gl_text_gradient_fill_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, LinearGradient};
    use bitras_core::scene::{Node, Scene, TextNode};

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

    with_headless_gl(160, 40, "gl_text_gradient", |backend| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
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
    });
}

/// F-102: hinting policies reach GL shaping/rasterization --
/// Metrics (integral advance snapping) changes the framebuffer.
#[test]
fn test_gl_text_hinting_metrics_pixels() {
    use bitras_core::scene::{Node, Scene, TextHinting, TextNode};

    let render = |hinting: TextHinting| {
        let mut scene = Scene::new();
        scene.add(Node::text(TextNode {
            rect: Rect::new(10.0, 0.0, 150.0, 40.0),
            text: "Hinting".into(),
            font: Default::default(),
            font_size: 14.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: bitras_core::scene::TextAlign::Left,
            vertical_align: bitras_core::scene::VerticalAlign::Top,
            direction: bitras_core::scene::TextDirection::Auto,
            line_height: None,
            wrapping: bitras_core::scene::TextWrap::None,
            letter_spacing: 0.0,
            ellipsize: bitras_core::scene::EllipsizeMode::Off,
            embolden: false,
            hinting,
            pattern_fill: Default::default(),
            gradient_fill: None,
            sdf: false,
            shadow: None,
            outline: None,
            spans: Vec::new(),
        }));
        bitras_core::render_graph::build(&scene)
    };

    with_headless_gl(160, 40, "gl_text_hinting", |backend| {
        let mut snap = |hinting: TextHinting| {
            let cmds = render(hinting);
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            backend.pixels().to_vec()
        };
        let default = snap(TextHinting::Default);
        let metrics = snap(TextHinting::Metrics);
        let diff = default.iter().zip(&metrics).filter(|(a, b)| a != b).count();
        assert!(
            diff > 0,
            "metrics hinting must change GL layout/rasterization"
        );
    });
}

/// F-105: generic node mask filter on GL -- Inner keeps only
/// the blurred interior, Outer plateaus it to full alpha.
#[test]
fn test_gl_node_mask_filter_pixels() {
    use bitras_core::scene::{Fill, MaskFilter, MaskStyle, Material, Node, RectNode, Scene};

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
        bitras_core::render_graph::build(&scene)
    };

    with_headless_gl(60, 40, "gl_node_mask_filter", |backend| {
        let mut snap = |style: MaskStyle| {
            let cmds = render(style);
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            let px = backend.pixels().to_vec();
            let at = |x: usize, y: usize| px[(y * 60 + x) * 4 + 3];
            (at(22, 20), at(17, 20))
        };
        let (inner_in, inner_out) = snap(MaskStyle::Inner);
        assert!(inner_in > 100, "Inner keeps blurred interior: {inner_in}");
        assert_eq!(inner_out, 0, "Inner zeroes exterior halo");
        let (outer_in, outer_out) = snap(MaskStyle::Outer);
        assert_eq!(outer_in, 255, "Outer plateaus interior to full alpha");
        assert!(outer_out > 0, "Outer bleeds outside: {outer_out}");
    });
}

/// F-109: radial gradient `dither: true` changes GL output
/// (Bayer split vs plain quantization).
#[test]
fn test_gl_gradient_dither_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, RadialGradient};

    let stops = vec![
        bitras_core::color::GradientStop {
            offset: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        },
        bitras_core::color::GradientStop {
            offset: 1.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        },
    ];
    let render = |dither: bool| {
        vec![RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            gradient: Gradient::Radial(RadialGradient {
                center: (30.0, 20.0),
                radius: 30.0,
                focal_center: (30.0, 20.0),
                focal_radius: 0.0,
                spread: GradientSpread::Pad,
                interp: InterpSpace::Srgb,
                stops: stops.clone(),
                dither,
            }),
            border_radius: [0.0; 4],
        }]
    };

    with_headless_gl(60, 40, "gl_gradient_dither", |backend| {
        let mut snap = |dither: bool| {
            let cmds = render(dither);
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            backend.pixels().to_vec()
        };
        let plain = snap(false);
        let dithered = snap(true);
        let diff = plain.iter().zip(&dithered).filter(|(a, b)| a != b).count();
        assert!(diff > 0, "dither flag must change GL gradient output");
    });
}

/// F-072: MipMap minification averages the checkerboard to gray (GL).
#[test]
fn test_gl_image_mipmap_pixels() {
    let mut rgba = Vec::new();
    for y in 0..8u8 {
        for x in 0..8u8 {
            let v = if (x + y) % 2 == 0 { 255u8 } else { 0 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let id = bitras_core::image_store::register_image(8, 8, rgba).expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);

    with_headless_gl(3, 3, "gl_image_mipmap", |backend| {
        let mut render = |filter| {
            let cmds = vec![RenderCommand::draw_image_styled(
                Rect::new(0.0, 0.0, 3.0, 3.0),
                handle,
                1.0,
                0.0,
                filter,
            )];
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            let px = backend.pixels();
            (0..9).map(|i| px[i * 4] as i32).collect::<Vec<_>>()
        };
        let mip = render(bitras_core::scene::ImageFilter::MipMap);
        assert!(
            mip.iter().all(|&v| (100..=156).contains(&v)),
            "mipmapped checker must average to gray: {mip:?}"
        );
        let bilin = render(bitras_core::scene::ImageFilter::Bilinear);
        let max_dev = bilin.iter().map(|v| (v - 128).abs()).max().unwrap_or(0);
        assert!(max_dev > 40, "bilinear must alias somewhere: {bilin:?}");
    });
    bitras_core::image_store::unregister_image(id);
}

/// F-129 (#70): images too large to share one 2048^2 atlas
/// occupy distinct atlases that coexist (no generation flush).
#[test]
fn test_gl_image_multi_atlas() {
    let solid = |r: u8, g: u8, b: u8| {
        let mut v = Vec::with_capacity(1200 * 1200 * 4);
        for _ in 0..1200 * 1200 {
            v.extend_from_slice(&[r, g, b, 255]);
        }
        bitras_core::image_store::register_image(1200, 1200, v).expect("valid test image")
    };
    let ids = [solid(255, 0, 0), solid(0, 255, 0), solid(0, 0, 255)];
    with_headless_gl(60, 40, "gl_image_multi_atlas", |backend| {
        let render = |backend: &mut OpenGLBackend, id: u64| {
            let cmds = vec![RenderCommand::draw_image_styled(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                bitras_core::resources::handle::ImageHandle(id),
                1.0,
                0.0,
                bitras_core::scene::ImageFilter::Bilinear,
            )];
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            backend.pixels().to_vec()
        };
        let red = render(backend, ids[0]);
        let green = render(backend, ids[1]);
        let blue = render(backend, ids[2]);
        let center = |px: &[u8]| {
            let i = (20 * 60 + 30) * 4;
            (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
        };
        assert!(center(&red).0 > 200, "red image: {:?}", center(&red));
        assert!(center(&green).1 > 200, "green image: {:?}", center(&green));
        assert!(center(&blue).2 > 200, "blue image: {:?}", center(&blue));
        assert_eq!(
            backend.image_atlases.iter().filter(|a| a.is_some()).count(),
            3,
            "three 1200px images must occupy three coexisting atlases"
        );
        // First image still resident (no generation flush).
        let red2 = render(backend, ids[0]);
        assert!(center(&red2).0 > 200, "red still correct after others");
    });
    for id in ids {
        bitras_core::image_store::unregister_image(id);
    }
}

/// F-069: repeat tiling paints the 2x1 strip twice (GL uv cells).
#[test]
fn test_gl_image_repeat_pixels() {
    use bitras_core::scene::{ImageNode, ImageRepeat, Node, Scene};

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

    with_headless_gl(4, 1, "gl_image_repeat", |backend| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let px_at = |x: usize| (px[x * 4], px[x * 4 + 1], px[x * 4 + 2], px[x * 4 + 3]);
        assert_eq!(px_at(0), (255, 0, 0, 255), "tile1 red");
        assert_eq!(px_at(1), (0, 255, 0, 255), "tile1 green");
        assert_eq!(px_at(2), (255, 0, 0, 255), "tile2 red");
        assert_eq!(px_at(3), (0, 255, 0, 255), "tile2 green");
    });
    bitras_core::image_store::unregister_image(id);
}

/// F-067: shadow mask styles (GL comp shader).
#[test]
fn test_gl_shadow_mask_styles_pixels() {
    use bitras_core::scene::MaskStyle;

    with_headless_gl(60, 40, "gl_shadow_styles", |backend| {
        let mut render = |style: MaskStyle| {
            let cmds = vec![RenderCommand::draw_shadow(
                Rect::new(20.0, 10.0, 20.0, 20.0),
                bitras_core::scene::Shadow {
                    color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                    offset: (0.0, 0.0),
                    blur_radius: 6.0,
                    style,
                },
            )];
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            let px = backend.pixels();
            (px[(20 * 60 + 22) * 4 + 3], px[(20 * 60 + 16) * 4 + 3])
        };
        let (inner_in, inner_out) = render(MaskStyle::Inner);
        let (_outer_in, outer_out) = render(MaskStyle::Outer);
        assert!(
            inner_in > 150,
            "Inner paints inside (soft edge): {inner_in}"
        );
        assert_eq!(inner_out, 0, "Inner stays clear outside");
        assert!(outer_out > 0, "Outer bleeds outside: {outer_out}");
    });
}

/// F-064: backdrop filter blurs the boundary inside the rect only (GL).
#[test]
fn test_gl_backdrop_filter_pixels() {
    with_headless_gl(60, 40, "gl_backdrop_filter", |backend| {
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
        let px = backend.pixels();
        let red_at = |x: usize, y: usize| px[(y * 60 + x) * 4] as i32;
        let mid = red_at(30, 20);
        assert!(mid > 80 && mid < 180, "blurred boundary mid-gray: {mid}");
        assert_eq!(red_at(5, 20), 0, "outside untouched");
        assert_eq!(red_at(55, 20), 255, "outside untouched");
    });
}

/// F-074: feMerge composites offset copy under source (GL).
#[test]
fn test_gl_svg_merge_offset_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_merge_offset", |backend| {
        let doc = SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="m"><feOffset dx="10" dy="0" result="o"/><feMerge><feMergeNode in="o"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#m)"/></svg>"##).unwrap();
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
        let px = backend.pixels();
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
    });
}

/// F-076: feDiffuseLighting lights the flat rect center (GL).
#[test]
fn test_gl_svg_diffuse_lighting_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_diffuse_lighting", |backend| {
        let doc = SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feDiffuseLighting surfaceScale="2" diffuseColor="#ffffff"><feDistantLight azimuth="0" elevation="90"/></feDiffuseLighting></filter></defs><rect x="20" y="10" width="20" height="20" fill="#ff0000" filter="url(#d)"/></svg>"##).unwrap();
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
        let px = backend.pixels();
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
    });
}

// WP-19: remaining tests split into submodules (pure move).

/// #12: unregistering an image must invalidate cached GL textures so a
/// later draw with the stale handle renders nothing (not old pixels).
#[test]
fn test_gl_stale_image_cache_is_not_reused() {
    let id = bitras_core::image_store::register_image(4, 4, [255u8, 0, 0, 255].repeat(16))
        .expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);
    with_headless_gl(8, 8, "gl_stale_image_cache", |backend| {
        let cmds = vec![RenderCommand::draw_image_styled(
            Rect::new(0.0, 0.0, 8.0, 8.0),
            handle,
            1.0,
            0.0,
            bitras_core::scene::ImageFilter::Bilinear,
        )];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let i = (4 * 8 + 4) * 4;
        assert!(px[i] > 200 && px[i + 3] == 255, "live image paints red");
        bitras_core::image_store::unregister_image(id);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        assert_eq!(
            (px[i], px[i + 1], px[i + 2], px[i + 3]),
            (0, 0, 0, 0),
            "stale image id must not resolve cached texture"
        );
    });
}

/// GL-10/#45: an unbalanced PushLayer must not leak its layer-local
/// surface dimensions into the next frame after reset_frame_state.
#[test]
fn test_gl_unbalanced_layer_reset_restores_surface() {
    use bitras_core::scene::{BlendMode, MaskStyle};
    with_headless_gl(60, 40, "gl_unbalanced_reset", |backend| {
        backend.begin_frame();
        backend.execute(&[
            RenderCommand::PushLayer {
                rect: Some(Rect::new(10.0, 10.0, 20.0, 12.0)),
                opacity: 1.0,
                blend: BlendMode::SourceOver,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: MaskStyle::Normal,
            },
            RenderCommand::fill_rect(
                Rect::new(10.0, 10.0, 20.0, 12.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
        ]);
        backend.end_frame();
        backend.begin_frame();
        assert!(
            backend.surface_depths.is_empty() && backend.surface_rects.is_empty(),
            "unbalanced layer state cleared"
        );
        assert_eq!((backend.width, backend.height), (60, 40));
        backend.execute(&[RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 60.0, 40.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        )]);
        backend.end_frame();
        let px = backend.pixels();
        let i = (30 * 60 + 50) * 4;
        assert!(
            px[i + 1] > 200 && px[i + 3] == 255,
            "full surface renders after reset: {:?}",
            &px[i..i + 4]
        );
    });
}
