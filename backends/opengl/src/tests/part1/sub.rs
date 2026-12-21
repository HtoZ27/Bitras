//! part1 split part 1 (WP-19 pure move).

use super::*;

/// F-044: letter-spacing pushes the second glyph right on GL.
#[test]
fn test_gl_text_letter_spacing_pixels() {
    let render = |backend: &mut OpenGLBackend, spacing: f32| {
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::text(
            bitras_core::scene::TextNode {
                rect: Rect::new(0.0, 0.0, 160.0, 40.0),
                text: "HH".into(),
                font: Default::default(),
                font_size: 24.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                horizontal_align: bitras_core::scene::TextAlign::Left,
                vertical_align: bitras_core::scene::VerticalAlign::Top,
                direction: bitras_core::scene::TextDirection::Auto,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: spacing,
                ellipsize: bitras_core::scene::EllipsizeMode::Off,
                embolden: false,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                shadow: None,
                outline: None,
                spans: Vec::new(),
            },
        ));
        let cmds = bitras_core::render_graph::build(&scene);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let mut best = -1i32;
        for x in 0..160usize {
            let i = (20 * 160 + x) * 4;
            if px[i] > 150 && px[i + 1] < 110 && px[i + 2] < 110 {
                best = x as i32;
            }
        }
        best
    };
    with_headless_gl(160, 40, "gl_text_letter_spacing", |backend| {
        let plain = render(backend, 0.0);
        let spaced = render(backend, 30.0);
        assert!(plain > 10, "plain HH must paint, max red x={plain}");
        assert!(
            spaced > plain + 20,
            "letter-spacing 30px must push the second H right: plain={plain} spaced={spaced}"
        );
    });
}

/// F-047: split caps -- square start extends, butt end flush (GL).
#[test]
fn test_gl_stroke_path_split_caps_pixels() {
    use bitras_core::geometry::{Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    with_headless_gl(60, 40, "gl_stroke_path_split_caps", |backend| {
        let mut path = Path2D::new();
        path.move_to(10.0, 20.5);
        path.line_to(50.0, 20.5);
        let cmds = vec![RenderCommand::stroke_path_styled(
            path,
            PathStroke {
                gradient: None,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                width: 4.0,
                cap_start: StrokeCap::Square,
                cap_end: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
                dash: None,
                non_scaling_stroke: false,
            },
        )];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let red_at = |x: usize| px[(20 * 60 + x) * 4] > 200;
        assert!(red_at(9), "square start cap extends to x=8..10");
        assert!(red_at(30), "middle paints");
        assert!(!red_at(52), "butt end cap stops at x=50");
    });
}

/// F-043: stroke width 0 is a 1px hairline on GL (shared
/// stroke_triangles), matching tiny-skia/software.
#[test]
fn test_gl_stroke_path_hairline_width_zero() {
    use bitras_core::geometry::{Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    with_headless_gl(60, 20, "gl_stroke_path_hairline", |backend| {
        let mut path = Path2D::new();
        path.move_to(2.0, 10.5);
        path.line_to(58.0, 10.5);
        let cmds = vec![RenderCommand::stroke_path_styled(
            path,
            PathStroke {
                gradient: None,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                width: 0.0,
                cap_start: StrokeCap::Butt,
                cap_end: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
                dash: None,
                non_scaling_stroke: false,
            },
        )];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let i = (10 * 60 + 20) * 4;
        assert!(
            px[i] > 150 && px[i + 3] == 255,
            "hairline must paint 1px red: ({},{},{},{})",
            px[i],
            px[i + 1],
            px[i + 2],
            px[i + 3]
        );
        let j = (15 * 60 + 20) * 4;
        assert_eq!(px[j + 3], 0, "away from the hairline stays clear");
    });
}

#[test]
fn test_gl_stroke_path_dashes_leave_gaps() {
    use bitras_core::geometry::{DashPattern, Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    with_headless_gl(60, 20, "gl_stroke_path_dash", |backend| {
        let mut path = Path2D::new();
        path.move_to(2.0, 10.0);
        path.line_to(58.0, 10.0);
        let cmds = vec![RenderCommand::stroke_path_styled(
            path,
            PathStroke {
                gradient: None,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                width: 4.0,
                cap_start: StrokeCap::Butt,
                cap_end: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
                dash: DashPattern::new(&[6.0, 6.0], 0.0),
                non_scaling_stroke: false,
            },
        )];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        let (r, ..) = at(5, 10);
        assert!(r > 200, "first dash must paint, got r={r}");
        assert_eq!(at(11, 10).3, 0, "the gap between dashes stays clear");
        let (r2, ..) = at(17, 10);
        assert!(r2 > 200, "the next dash paints after the gap, got r={r2}");
    });
}

/// F-033: Porter-Duff Plus via fixed-function factors (yellow + blue
/// = white) -- the PD table is exact on GL.
#[test]
fn test_gl_svg_mix_blend_plus() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 20, "gl_svg_blend_plus", |backend| {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><rect x="0" y="0" width="60" height="20" fill="#ffff00"/><g mix-blend-mode="plus-lighter"><rect x="30" y="0" width="30" height="20" fill="#0000ff"/></g></svg>"##,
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
        let px = backend.pixels();
        let i = (10 * 60 + 45) * 4;
        assert!(
            px[i] > 200 && px[i + 1] > 200 && px[i + 2] > 200,
            "plus-lighter yellow+blue must be white: ({},{},{})",
            px[i],
            px[i + 1],
            px[i + 2]
        );
    });
}

/// F-036: feFlood region fill + feOffset layer shift on GL.
#[test]
fn test_gl_svg_flood_and_offset_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_flood_offset", |backend| {
        let mut render = |svg: &str| {
            let doc = SvgDocument::parse(svg).unwrap();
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
            backend.pixels()
        };
        let at = |px: &[u8], x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i], px[i + 1], px[i + 3])
        };

        let flooded = render(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="fl"><feFlood flood-color="#00ff00"/></filter></defs><circle cx="30" cy="20" r="8" fill="#ff0000" filter="url(#fl)"/></svg>"##,
        );
        let corner = at(&flooded, 22, 12);
        assert!(
            corner.1 > 200 && corner.2 == 255,
            "flood region corner must paint green: {corner:?}"
        );

        let shifted = render(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="of"><feOffset dx="10" dy="5"/></filter></defs><rect x="10" y="10" width="20" height="10" fill="#ff0000" filter="url(#of)"/></svg>"##,
        );
        let moved = at(&shifted, 35, 20);
        assert!(
            moved.0 > 200 && moved.2 == 255,
            "offset rect must paint at +10/+5: {moved:?}"
        );
        let orig = at(&shifted, 15, 15);
        assert_eq!(orig.2, 0, "original spot vacated: {orig:?}");
    });
}

/// F-035: feGaussianBlur bleeds past the rect edge on GL (Kawase
/// ping-pong over the layer scratch).
#[test]
fn test_gl_svg_gaussian_blur_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 20, "gl_svg_blur", |backend| {
        let mut thickness = |svg: &str| {
            let doc = SvgDocument::parse(svg).unwrap();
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
            let px = backend.pixels();
            let at = |x: usize, y: usize| {
                let i = (y * 60 + x) * 4;
                (px[i], px[i + 3])
            };
            (at(41, 10), at(30, 10))
        };
        let (halo, core) = thickness(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><filter id="b"><feGaussianBlur stdDeviation="3"/></filter></defs><rect x="20" y="0" width="20" height="20" fill="#ff0000" filter="url(#b)"/></svg>"##,
        );
        assert!(
            halo.1 > 25 && halo.0 > 20,
            "blurred halo must bleed past the edge: {halo:?}"
        );
        assert!(core.0 > 200 && core.1 == 255, "core stays red: {core:?}");
    });
}

/// F-052: alpha mask paints under black mask content (GL).
#[test]
fn test_gl_svg_alpha_mask_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 20, "gl_svg_alpha_mask", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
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
    });
}

/// F-034: luminance mask composite on GL (custom mask shader).
#[test]
fn test_gl_svg_mask_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 20, "gl_svg_mask", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i], px[i + 3])
        };
        let (r, a) = at(15, 10);
        assert!(r > 200 && a == 255, "inside mask must paint: ({r},{a})");
        let (r, a) = at(45, 10);
        assert_eq!(a, 0, "outside mask must stay clear: ({r},{a})");
    });
}

/// F-118: displacement by an independent turbulence map on GL
/// (filter mode 9) wobbles the white/black boundary.
#[test]
fn test_gl_svg_displacement_turbulence_map_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_turb_map_disp", |backend| {
        let mut render = |svg: &str| {
            let doc = SvgDocument::parse(svg).unwrap();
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
            backend.pixels()
        };
        let plain = render(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></svg>"##,
        );
        let disp = render(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feTurbulence type="fractalNoise" baseFrequency="0.08" numOctaves="3" seed="11" result="t"/><feDisplacementMap in="SourceGraphic" in2="t" scale="20" xChannelSelector="R" yChannelSelector="G"/></filter></defs><g filter="url(#d)"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></g></svg>"##,
        );
        let mut diffs = 0usize;
        for y in 5..35 {
            for x in 18..42 {
                let i = (y * 60 + x) * 4;
                if plain[i] != disp[i] {
                    diffs += 1;
                }
            }
        }
        assert!(
            diffs > 20,
            "turbulence displacement must wobble the boundary: {diffs} diffs"
        );
        let far_l = (20 * 60 + 5) * 4;
        let far_r = (20 * 60 + 55) * 4;
        assert!(disp[far_l] > 200, "far-left stays white: {}", disp[far_l]);
        assert!(disp[far_r] < 80, "far-right stays black: {}", disp[far_r]);
    });
}

/// F-117: separable mode indices mirror the VK/WG sep pipeline.
#[test]
fn test_gl_sep_mode_index_mapping() {
    use bitras_core::scene::BlendMode as B;
    assert_eq!(sep_mode_index(B::Multiply), Some(0));
    assert_eq!(sep_mode_index(B::Screen), Some(1));
    assert_eq!(sep_mode_index(B::Overlay), Some(2));
    assert_eq!(sep_mode_index(B::Darken), Some(3));
    assert_eq!(sep_mode_index(B::Lighten), Some(4));
    assert_eq!(sep_mode_index(B::ColorDodge), Some(5));
    assert_eq!(sep_mode_index(B::ColorBurn), Some(6));
    assert_eq!(sep_mode_index(B::HardLight), Some(7));
    assert_eq!(sep_mode_index(B::SoftLight), Some(8));
    assert_eq!(sep_mode_index(B::Difference), Some(9));
    assert_eq!(sep_mode_index(B::Exclusion), Some(10));
    assert_eq!(sep_mode_index(B::Hue), Some(11));
    assert_eq!(sep_mode_index(B::Saturation), Some(12));
    assert_eq!(sep_mode_index(B::Color), Some(13));
    assert_eq!(sep_mode_index(B::Luminosity), Some(14));
    assert_eq!(sep_mode_index(B::SourceOver), None);
    assert_eq!(sep_mode_index(B::Plus), None);
    assert_eq!(
        sep_mode_index(B::Arithmetic {
            k1: 0.0,
            k2: 0.0,
            k3: 0.0,
            k4: 0.0
        }),
        None
    );
}

/// F-117: separable multiply composites for real on GL via the
/// dst-copy sep shader pass: yellow x blue = black (this
/// replaces the F-033 source-over fallback pin).
/// F-134 (F-02): masked Multiply layer composites as Multiply
/// (not SourceOver): left half under white luminance mask shows
/// multiply(blue over yellow)=black; right half under black
/// luminance stays yellow.
#[test]
fn test_gl_masked_multiply_layer() {
    with_headless_gl(60, 40, "gl_masked_multiply", |backend| {
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(1.0, 1.0, 0.0, 1.0),
            ),
            RenderCommand::PushLayer {
                rect: None,
                opacity: 1.0,
                blend: bitras_core::scene::BlendMode::Multiply,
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
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(0.0, 0.0, 1.0, 1.0),
            ),
            RenderCommand::PushMask { alpha: false },
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 30.0, 40.0),
                Color::rgba(1.0, 1.0, 1.0, 1.0),
            ),
            RenderCommand::fill_rect(
                Rect::new(30.0, 0.0, 30.0, 40.0),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::PopMask,
            RenderCommand::PopLayer,
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
        };
        let left = at(15, 20);
        assert!(
            left.0 < 70 && left.1 < 70 && left.2 < 70,
            "masked multiply left must be black-ish (not source-over blue): {left:?}"
        );
        let right = at(45, 20);
        assert!(
            right.0 > 180 && right.1 > 180 && right.2 < 80,
            "masked-off right must stay yellow: {right:?}"
        );
    });
}

#[test]
fn test_gl_svg_mix_blend_multiply() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 20, "gl_svg_blend_multiply", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
        let i = (10 * 60 + 45) * 4;
        assert!(
            px[i] < 80 && px[i + 1] < 80 && px[i + 2] < 80,
            "multiply yellow x blue = black on GL: ({},{},{})",
            px[i],
            px[i + 1],
            px[i + 2]
        );
        let j = (10 * 60 + 10) * 4;
        assert!(
            px[j] > 200 && px[j + 1] > 200 && px[j + 2] < 80,
            "background stays yellow: ({},{},{})",
            px[j],
            px[j + 1],
            px[j + 2]
        );
    });
}

/// F-032: isolated opacity layer on GL: overlap alpha ~128.
#[test]
fn test_gl_svg_opacity_group_isolated() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 20, "gl_svg_opacity_layer", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i], px[i + 3])
        };
        let (r, a) = at(22, 10);
        assert!(
            (100..=170).contains(&r) && (126..=132).contains(&a),
            "isolated overlap must be ~128 alpha (premult r~128): ({r},{a})"
        );
        let (r2, a2) = at(7, 10);
        assert!(
            (100..=170).contains(&r2) && (126..=132).contains(&a2),
            "single coverage ~128 alpha: ({r2},{a2})"
        );
    });
}

/// F-030: SVG text baseline anchoring on GL (was shifted down by the
/// first line's ascent vs the other backends).
#[test]
fn test_gl_svg_text_baseline_placement() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(80, 40, "gl_svg_baseline", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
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
    });
}

/// F-029: non-scaling-stroke keeps ~3px device thickness under a
/// 2x viewBox fit on GL (scaling twin ~6px).
#[test]
fn test_gl_svg_non_scaling_stroke() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(80, 40, "gl_non_scaling_stroke", |backend| {
        let mut thickness = |svg: &str| {
            let doc = SvgDocument::parse(svg).unwrap();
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
            let px = backend.pixels();
            (0..40usize)
                .filter(|&y| {
                    let i = (y * 80 + 40) * 4;
                    px[i] < 80 && px[i + 3] > 128
                })
                .count()
        };
        let scaling = thickness(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><path d="M5 10 H35" stroke="#000000" stroke-width="3" fill="none"/></svg>"##,
        );
        let non_scaling = thickness(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><path d="M5 10 H35" stroke="#000000" stroke-width="3" fill="none" vector-effect="non-scaling-stroke"/></svg>"##,
        );
        assert!(scaling >= 5, "scaled stroke should be ~6px, got {scaling}");
        assert!(
            (2..=4).contains(&non_scaling),
            "non-scaling stroke should stay ~3px, got {non_scaling}"
        );
        assert!(non_scaling < scaling);
    });
}

/// F-028: a GL damage frame repaints only the damage bbox over the
/// preserved FBO contents.
#[test]
fn test_gl_damage_frame_preserves_outside() {
    with_headless_gl(60, 40, "gl_damage", |backend| {
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
        backend.begin_frame();
        backend.execute(&[RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 60.0, 40.0),
            red,
        )]);
        backend.end_frame();

        assert!(
            backend.begin_frame_damage(&[Rect::new(10.0, 10.0, 20.0, 20.0)]),
            "GL honors partial damage"
        );
        backend.execute(&[RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 60.0, 40.0),
            blue,
        )]);
        backend.end_frame();

        let px = backend.pixels();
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
    });
}

/// Translucent-background damage: the damage bbox is zeroed
/// first, so translucent content composites over transparent
/// (alpha ~0.5 inside), while outside damage keeps red opaque.
#[test]
fn test_gl_damage_translucent_background_zeroes_damage() {
    with_headless_gl(60, 40, "gl_damage_translucent", |backend| {
        backend.begin_frame();
        backend.execute(&[RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 60.0, 40.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        )]);
        backend.end_frame();

        assert!(
            backend.begin_frame_damage_with_background(&[Rect::new(10.0, 10.0, 20.0, 20.0)], true,),
            "GL honors partial damage"
        );
        backend.execute(&[RenderCommand::fill_rect(
            Rect::new(10.0, 10.0, 20.0, 20.0),
            Color::rgba(0.0, 0.0, 1.0, 0.5),
        )]);
        backend.end_frame();

        let px = backend.pixels();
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
    });
}

/// B-010: OpenGL can render a screenshot-sized offscreen surface over
/// the live context and read it back (the compositor path that returned
/// an empty Vec before).
#[test]
fn test_gl_offscreen_screenshot_surface() {
    with_headless_gl(40, 30, "gl_offscreen_screenshot", |backend| {
        let mut shot = backend.new_offscreen(20, 10).expect("GL offscreen surface");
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
    });
}

/// D-2: a damage bbox starting left of the surface must be clipped by
/// its EXTENT, not just its origin. The old code clamped the origin to
/// 0 but kept the full width, so damage x=-50,w=60 painted 0..60
/// instead of 0..10 on a 100px surface.
#[test]
fn test_gl_damage_negative_origin_clips_extent() {
    with_headless_gl(100, 40, "gl_damage_negative", |backend| {
        backend.begin_frame();
        backend.execute(&[RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 100.0, 40.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
        )]);
        backend.end_frame();

        assert!(
            backend.begin_frame_damage(&[Rect::new(-50.0, 0.0, 60.0, 40.0)]),
            "GL honors partial damage"
        );
        backend.execute(&[RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 100.0, 40.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        )]);
        backend.end_frame();

        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 100 + x) * 4;
            (px[i], px[i + 2])
        };
        let (r, b) = at(5, 20);
        assert!(
            r > 200 && b < 80,
            "visible part of damage must repaint red: ({r},{b})"
        );
        let (r, b) = at(30, 20);
        assert!(
            r < 80 && b < 80,
            "beyond damage extent must keep black: ({r},{b})"
        );
    });
}

/// F-027: feColorMatrix invert filter (baked at parse) paints cyan on GL.
#[test]
fn test_gl_svg_filter_color_matrix_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(40, 20, "gl_svg_filter_cm", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
        let i = (10 * 40 + 20) * 4;
        assert!(
            px[i] < 80 && px[i + 1] > 180 && px[i + 2] > 180,
            "inverted red must be cyan: ({},{},{})",
            px[i],
            px[i + 1],
            px[i + 2]
        );
    });
}

/// F-027: feColorMatrix invert filter (baked at parse) paints cyan on GL.
#[test]
fn test_gl_svg_filter_component_transfer_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(40, 20, "gl_svg_filter_cm", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
        let i = (10 * 40 + 20) * 4;
        assert!(
            px[i] < 80 && px[i + 1] > 180 && px[i + 2] > 180,
            "inverted red must be cyan: ({},{},{})",
            px[i],
            px[i + 1],
            px[i + 2]
        );
    });
}

/// F-026: two absolute `<tspan>` lines paint on separate baselines (GL).
#[test]
fn test_gl_svg_text_tspan_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(80, 56, "gl_svg_text_tspan", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
        let red_in_rows = |y0: usize, y1: usize| {
            (y0..y1).any(|y| (0..80usize).any(|x| px[(y * 80 + x) * 4] > 150))
        };
        assert!(
            red_in_rows(0, 30),
            "first tspan line must paint above the midline"
        );
        assert!(
            red_in_rows(30, 56),
            "second tspan line must paint below the midline"
        );
    });
}
