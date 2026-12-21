//! tests split part 1 (WP-19 pure move).

use super::*;

/// F-096: feComposite "in" clips the offset copy to the source (GL).
#[test]
fn test_gl_svg_composite_in_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_composite_in", |backend| {
        let doc = SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feOffset dx="10" dy="0" result="o"/><feComposite operator="in" in="o" in2="SourceGraphic"/></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#c)"/></svg>"##).unwrap();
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
        assert_eq!(at(25, 20), (255, 0, 0, 255), "overlap kept");
        assert_eq!(at(35, 20).3, 0, "shifted-only clipped");
        assert_eq!(at(15, 20).3, 0, "source-only dropped (o clear there)");
    });
}

/// F-111: DrawSvg raster cache -- identical draw hits and is
/// pixel-identical; a different rect misses.
#[test]
fn test_gl_svg_raster_cache_hit_miss() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_raster_cache", |backend| {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><rect x="10" y="10" width="20" height="20" fill="#ff0000"/></svg>"##,
        )
        .unwrap();
        let shared_doc = std::sync::Arc::new(doc);
        let mut snap = |rect: Rect| {
            let mut scene = Scene::new();
            scene.add(Node::svg(SvgNode {
                rect,
                document: std::sync::Arc::clone(&shared_doc),
                color: None,
                rotation: 0.0,
            }));
            let cmds = bitras_core::render_graph::build(&scene);
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            (backend.pixels().to_vec(), backend.svg_raster_hits)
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
    });
}

/// F-162a regression: the raster-cache scratch pass renders into a
/// destination-sized FBO and must restore the surface viewport before
/// compositing. With the viewport left at the destination size, an SVG
/// drawn into a rect shorter than the surface composited into the wrong
/// region and the visible pixels stayed empty.
#[test]
fn test_gl_svg_scratch_restores_viewport() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    with_headless_gl(120, 60, "gl_svg_scratch_viewport", |backend| {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 30" preserveAspectRatio="none"><rect x="0" y="0" width="120" height="30" fill="#ff0000"/></svg>"##,
        )
        .unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 120.0, 30.0),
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
            let i = (y * 120 + x) * 4;
            (px[i], px[i + 3])
        };
        let inside = at(60, 15);
        assert!(
            inside.0 > 200 && inside.1 == 255,
            "destination-sized SVG must paint its visible rect: {inside:?}"
        );
        let below = at(60, 45);
        assert_eq!(below.1, 0, "below the destination stays clear: {below:?}");
    });
}

/// D-31: a content-sized layer (PushLayer.rect) renders into a
/// scratch of the layer's bounds at its surface origin, clips at
/// the scratch edge, composites back at the origin, and restores
/// the enclosing target dims/offset for what follows.
#[test]
fn test_gl_sized_layer_pixels() {
    use bitras_core::scene::{BlendMode, MaskStyle};

    let cmds = vec![
        RenderCommand::PushLayer {
            rect: Some(Rect::new(10.0, 8.0, 20.0, 12.0)),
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
            Rect::new(12.0, 10.0, 8.0, 6.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        // Extends past the layer's right edge (x=30): the sized
        // target must clip it there.
        RenderCommand::fill_rect(
            Rect::new(24.0, 14.0, 8.0, 6.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
        // After the pop, draws target the restored surface again.
        RenderCommand::fill_rect(
            Rect::new(2.0, 2.0, 4.0, 4.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
    ];
    with_headless_gl(40, 30, "gl_sized_layer", |backend| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 40 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        assert_eq!(at(14, 12), (255, 0, 0, 255), "inside the sized layer");
        assert_eq!(at(6, 14), (0, 0, 0, 0), "left of the layer stays clear");
        assert_eq!(at(28, 16), (0, 255, 0, 255), "green inside the layer edge");
        assert_eq!(at(31, 16), (0, 0, 0, 0), "green clipped at the sized edge");
        assert_eq!(at(3, 3), (0, 0, 255, 255), "post-pop draw restored");
        assert!(
            backend.layer_pool.iter().any(|s| s.w == 20 && s.h == 12),
            "the sized scratch must return to the pool at layer size"
        );
    });
}

/// F-274 (eval D-31): a blur layer sized to its rect inside a
/// sized outer layer composites with layer-local texel math.
#[test]
fn test_gl_filtered_inside_sized_layer_pixels() {
    use bitras_core::scene::{BlendMode, MaskStyle};

    let cmds = vec![
        RenderCommand::PushLayer {
            rect: Some(Rect::new(8.0, 6.0, 28.0, 20.0)),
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
            Rect::new(8.0, 6.0, 28.0, 20.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
        RenderCommand::PushLayer {
            rect: Some(Rect::new(12.0, 9.0, 14.0, 14.0)),
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 6.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: MaskStyle::Normal,
        },
        RenderCommand::fill_rect(
            Rect::new(14.0, 11.0, 10.0, 10.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
        RenderCommand::PopLayer,
    ];
    with_headless_gl(44, 32, "gl_filtered_sized", |backend| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 44 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        assert_eq!(at(19, 16), (255, 0, 0, 255), "red core center");
        let edge = at(13, 16);
        assert!(edge.0 > 20, "blur bleed left of red edge: {edge:?}");
        assert_eq!(at(9, 7), (0, 0, 255, 255), "outer field far corner");
        assert_eq!(at(37, 25), (0, 0, 0, 0), "outside outer layer");
    });
}

/// F-066: chained blur+offset order (GL nested layers).
#[test]
fn test_gl_svg_filter_chain_order_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_filter_chain_order", |backend| {
        let doc = SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feGaussianBlur stdDeviation="2"/><feOffset dx="6" dy="4"/></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#c)"/></svg>"##).unwrap();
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
    });
}

/// F-060: turbulence varies; displacement shifts the boundary (GL).
#[test]
fn test_gl_svg_turbulence_displacement_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_turb_disp", |backend| {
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
        let white_side = px[(20 * 60 + 34) * 4] as i32;
        let dark_side = px[(20 * 60 + 26) * 4] as i32;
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
    });
}

/// F-062: Oklab midpoint differs from sRGB midpoint (GL radial).
#[test]
fn test_gl_fill_gradient_oklab_radial_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, GradientStop, InterpSpace, RadialGradient};

    with_headless_gl(100, 20, "gl_rg_oklab", |backend| {
        let mut render = |interp: InterpSpace| {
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
                gradient: Gradient::Radial(RadialGradient {
                    spread: GradientSpread::Pad,
                    interp,
                    center: (50.0, 10.0),
                    radius: 50.0,
                    focal_radius: 0.0,
                    focal_center: (50.0, 10.0),
                    stops,
                    dither: false,
                }),
                border_radius: [0.0; 4],
            }];
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            let px = backend.pixels();
            let i = (10 * 100 + 75) * 4;
            (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
        };
        let srgb = render(InterpSpace::Srgb);
        let oklab = render(InterpSpace::Oklab);
        assert!(
            oklab.1 > srgb.1 + 20,
            "oklab midpoint must be grayer: srgb={srgb:?} oklab={oklab:?}"
        );
    });
}

/// F-061: focal radial skew (GL shader algebraic t).
#[test]
fn test_gl_fill_gradient_focal_radial_pixels() {
    use bitras_core::color::{Gradient, RadialGradient};

    with_headless_gl(100, 20, "gl_rg_focal", |backend| {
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
            gradient: Gradient::Radial(RadialGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                center: (50.0, 10.0),
                radius: 40.0,
                focal_radius: 16.0,
                focal_center: (72.0, 10.0),
                stops,
                dither: false,
            }),
            border_radius: [0.0; 4],
        }];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let right_b = px[(10 * 100 + 68) * 4 + 2] as i32;
        let left_b = px[(10 * 100 + 32) * 4 + 2] as i32;
        assert!(
            right_b + 30 < left_b,
            "focal shifted right: right side keeps start color (b={right_b} < l={left_b})"
        );
    });
}

/// F-055: feConvolveMatrix sharpen pixels (GL filter pass mode 3).
#[test]
fn test_gl_svg_convolve_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_convolve", |backend| {
        let doc = SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feConvolveMatrix order="3" kernelMatrix="0 -1 0 -1 4 -1 0 -1 0" divisor="1"/></filter></defs><g filter="url(#c)"><rect x="0" y="0" width="30" height="40" fill="#404040"/><rect x="30" y="0" width="30" height="40" fill="#c0c0c0"/></g></svg>"##).unwrap();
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
        let red_at = |x: usize, y: usize| px[(y * 60 + x) * 4] as i32;
        let left_edge = red_at(29, 20);
        let right_edge = red_at(30, 20);
        let far_dark = red_at(10, 20);
        let far_light = red_at(50, 20);
        assert!(
            left_edge < 30,
            "sharpened dark edge must undershoot to ~0, got {left_edge}"
        );
        assert!(
            (100..=165).contains(&right_edge),
            "sharpened light edge must land mid-gray ~128, got {right_edge}"
        );
        assert_eq!(far_dark, 0, "uniform dark: zero-DC kernel nulls it");
        assert_eq!(far_light, 0, "uniform light: zero-DC kernel nulls it");
    });
}

/// F-059: premultiplied interpolation in the radial shader --
/// midpoint is half-alpha red, not straight purple.
#[test]
fn test_gl_fill_gradient_radial_premultiplied() {
    use bitras_core::color::{Gradient, GradientSpread, GradientStop, RadialGradient};

    with_headless_gl(100, 20, "gl_rg_premul", |backend| {
        let stops = vec![
            GradientStop {
                offset: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            },
            GradientStop {
                offset: 1.0,
                color: Color::rgba(0.0, 0.0, 1.0, 0.0),
            },
        ];
        let cmds = vec![RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            gradient: Gradient::Radial(RadialGradient {
                spread: GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                center: (50.0, 10.0),
                radius: 50.0,
                focal_radius: 0.0,
                focal_center: (50.0, 10.0),
                stops,
                dither: false,
            }),
            border_radius: [0.0; 4],
        }];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let i = (10 * 100 + 75) * 4;
        assert!(
            px[i] > 100 && px[i + 2] < 40 && px[i + 3] > 100,
            "premul midpoint must be half-alpha red: ({},{},{},{})",
            px[i],
            px[i + 1],
            px[i + 2],
            px[i + 3]
        );
    });
}

/// F-054: feMorphology dilate/erode pixels (GL filter pass).
#[test]
fn test_gl_svg_morphology_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_morphology", |backend| {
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
            let px = backend.pixels();
            let alpha_at = |x: usize, y: usize| px[(y * 60 + x) * 4 + 3];
            (alpha_at(18, 20), alpha_at(22, 20), alpha_at(30, 20))
        };
        let (outside, inside, center) = render(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feMorphology operator="dilate" radius="3"/></filter></defs><rect x="20" y="15" width="20" height="10" fill="#ff0000" filter="url(#d)"/></svg>"##,
        );
        assert_eq!(outside, 255, "dilate grows 3px past the rect edge");
        assert_eq!(inside, 255);
        assert_eq!(center, 255);
        let (outside, inside, center) = render(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="e"><feMorphology operator="erode" radius="3"/></filter></defs><rect x="20" y="15" width="20" height="10" fill="#ff0000" filter="url(#e)"/></svg>"##,
        );
        assert_eq!(outside, 0, "erode leaves outside clear");
        assert_eq!(inside, 0, "erode eats 3px inside the edge");
        assert_eq!(center, 255, "erode keeps the core");
    });
}

/// F-051: text outline stamps paint past the main glyph on GL.
/// F-121 (#8): variation axes reach the GL rasterizer
/// (Ubuntu variable face; wght=900 differs from default).
#[test]
fn test_gl_variation_axes_pixels() {
    use bitras_core::resources::handle::{FontDescriptor, FontVariation};
    let Ok(bytes) = std::fs::read("/usr/share/fonts/truetype/ubuntu/Ubuntu[wdth,wght].ttf") else {
        eprintln!("SKIP variation_axes_pixels: no Ubuntu variable font");
        return;
    };
    let _ = bitras_fonts::load_font_data(bytes);
    with_headless_gl(160, 48, "gl_variation_axes", |backend| {
        let mut render = |variations: Vec<FontVariation>| {
            let font = FontDescriptor::new("Ubuntu", 400, 0).with_variations(variations);
            let cmds = vec![RenderCommand::DrawTextRun {
                text: "Hamburgve".to_string(),
                rect: Rect::new(0.0, 0.0, 160.0, 48.0),
                font,
                font_size: 32.0,
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                horizontal_align: bitras_core::scene::TextAlign::Left,
                vertical_align: bitras_core::scene::VerticalAlign::Top,
                direction: bitras_core::scene::TextDirection::Ltr,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: 0.0,
                ellipsize: bitras_core::scene::EllipsizeMode::Off,
                spans: Vec::new(),
                fill_gradient: None,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
            }];
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            backend.pixels().to_vec()
        };
        let plain = render(Vec::new());
        let bold = render(vec![
            FontVariation::try_new("wght", 900.0).expect("valid axis")
        ]);
        let diffs = plain
            .iter()
            .zip(bold.iter())
            .filter(|(a, b)| a != b)
            .count();
        assert!(diffs > 100, "wght=900 must bolden on GL: {diffs} diffs");
    });
}

/// Colour glyphs (COLRv1) paint their own colours on GL instead
/// of a monochrome tint of the run colour.
#[test]
fn test_gl_color_glyph_pixels() {
    use bitras_core::resources::handle::FontDescriptor;
    let bytes =
        include_bytes!("../../../../fonts/test-data/colr/test_glyphs-glyf_colr_1.ttf").to_vec();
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
        eprintln!("SKIP color_glyph_pixels: test font family not found");
        return;
    };
    with_headless_gl(640, 64, "gl_color_glyph", |backend| {
        // The fixture maps its glyphs in the Supplementary
        // Private Use Area (U+F0200..), not ASCII.
        let text: String = (0xF0200u32..0xF0228).filter_map(char::from_u32).collect();
        let cmds = vec![RenderCommand::DrawTextRun {
            text,
            rect: Rect::new(0.0, 0.0, 640.0, 64.0),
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
            spans: Vec::new(),
            fill_gradient: None,
            sdf: false,
            hinting: Default::default(),
            pattern_fill: Default::default(),
        }];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        assert!(
            px.as_chunks::<4>().0.iter().any(|p| p[3] > 200),
            "glyph ink present"
        );
        // A blue-monochrome silhouette has r==0 everywhere; a
        // colour glyph has warm (red-dominant) pixels.
        let warm = px
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 120 && p[0] > p[2].saturating_add(40));
        assert!(warm, "COLRv1 glyphs must paint own colours, not blue tint");
    });
}

#[test]
fn test_gl_text_outline_pixels() {
    let render = |backend: &mut OpenGLBackend, outline| {
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::text(
            bitras_core::scene::TextNode {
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
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                shadow: None,
                outline,
                spans: Vec::new(),
            },
        ));
        let cmds = bitras_core::render_graph::build(&scene);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let mut min_red_x = i32::MAX;
        for y in 0..40usize {
            for x in 0..160usize {
                let i = (y * 160 + x) * 4;
                if px[i] > 150 && px[i + 1] < 110 && px[i + 2] < 110 {
                    min_red_x = min_red_x.min(x as i32);
                }
            }
        }
        let mut blue_left = false;
        for y in 0..40usize {
            for x in 0..160usize {
                let i = (y * 160 + x) * 4;
                if px[i + 2] > 150 && px[i] < 110 && px[i + 1] < 110 && (x as i32) < min_red_x {
                    blue_left = true;
                }
            }
        }
        (min_red_x, blue_left)
    };
    with_headless_gl(160, 40, "gl_text_outline", |backend| {
        let (min_plain, blue_plain) = render(backend, None);
        assert!(min_plain < 150, "plain H must paint");
        assert!(!blue_plain, "no outline: no blue past the glyph");
        let (min_outlined, blue_left) = render(
            backend,
            Some(bitras_core::scene::TextOutline {
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                width: 3.0,
            }),
        );
        assert_eq!(min_outlined, min_plain, "main run unchanged by outline");
        assert!(
            blue_left,
            "outline stamps must paint blue past the main glyph"
        );
    });
}

/// F-045: sharp text shadow paints a dark offset copy on GL.
#[test]
fn test_gl_text_shadow_pixels() {
    let render = |backend: &mut OpenGLBackend, shadow| {
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::text(
            bitras_core::scene::TextNode {
                rect: Rect::new(0.0, 0.0, 160.0, 40.0),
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
                shadow,
                outline: None,
                ellipsize: bitras_core::scene::EllipsizeMode::Off,
                embolden: false,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                spans: Vec::new(),
            },
        ));
        let cmds = bitras_core::render_graph::build(&scene);

        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let mut plain_right = -1i32;
        for y in 0..40usize {
            for x in 0..160usize {
                let i = (y * 160 + x) * 4;
                if px[i] > 150 && px[i + 1] < 110 && px[i + 2] < 110 {
                    plain_right = plain_right.max(x as i32);
                }
            }
        }
        let mut shadow_beyond = false;
        for y in 0..40usize {
            for x in 0..160usize {
                let i = (y * 160 + x) * 4;
                if px[i + 3] > 200
                    && px[i] < 60
                    && px[i + 1] < 60
                    && px[i + 2] < 60
                    && (x as i32) > plain_right + 2
                {
                    shadow_beyond = true;
                }
            }
        }
        (plain_right, shadow_beyond)
    };
    with_headless_gl(160, 40, "gl_text_shadow", |backend| {
        let (plain_right, plain_shadow) = render(backend, None);
        assert!(plain_right > 5, "plain H must paint");
        assert!(
            !plain_shadow,
            "no shadow configured: nothing dark past the glyph"
        );
        let (shadow_right, shadow_beyond) = render(
            backend,
            Some(bitras_core::scene::TextShadow {
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                offset: (14.0, 0.0),
            }),
        );
        assert_eq!(shadow_right, plain_right, "main run unchanged by shadow");
        assert!(
            shadow_beyond,
            "shadow copy must paint dark past the main glyph"
        );
    });
}

/// F-056: ellipsize truncates into the rect width (GL).
#[test]
fn test_gl_text_ellipsize_pixels() {
    let render = |backend: &mut OpenGLBackend, mode| {
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::text(
            bitras_core::scene::TextNode {
                rect: Rect::new(0.0, 0.0, 60.0, 40.0),
                text: "HHHHHHHHHH".into(),
                font: Default::default(),
                font_size: 24.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                horizontal_align: bitras_core::scene::TextAlign::Left,
                vertical_align: bitras_core::scene::VerticalAlign::Top,
                direction: bitras_core::scene::TextDirection::Auto,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: 0.0,
                shadow: None,
                outline: None,
                ellipsize: mode,
                embolden: false,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                spans: Vec::new(),
            },
        ));
        let cmds = bitras_core::render_graph::build(&scene);

        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let (mut count, mut min_x, mut max_x) = (0u32, 60i32, -1i32);
        let (mut left_third, mut right_third) = (false, false);
        for y in 0..40usize {
            for x in 0..60usize {
                let i = (y * 60 + x) * 4;
                if px[i] > 150 && px[i + 1] < 110 && px[i + 2] < 110 {
                    count += 1;
                    min_x = min_x.min(x as i32);
                    max_x = max_x.max(x as i32);
                    left_third |= x < 20;
                    right_third |= x >= 40;
                }
            }
        }
        (count, min_x, max_x, left_third, right_third)
    };
    with_headless_gl(60, 40, "gl_text_ellipsize", |backend| {
        use bitras_core::scene::EllipsizeMode as M;
        let (plain_count, _, _, _, _) = render(backend, M::Off);
        let (end_count, _, end_max, _, _) = render(backend, M::End);
        let (mid_count, _, mid_max, left3, right3) = render(backend, M::Middle);
        let (start_count, start_min, start_max, _, _) = render(backend, M::Start);
        assert!(
            end_max <= 59,
            "End ellipsize must fit the rect: max_x={end_max}"
        );
        assert!(
            end_count < plain_count,
            "End ellipsize must truncate ink: plain={plain_count} end={end_count}"
        );
        assert!(mid_max <= 59, "Middle ellipsize must fit: max_x={mid_max}");
        assert!(left3 && right3, "Middle keeps both ends' ink");
        assert!(
            mid_count < plain_count,
            "Middle truncates: {mid_count} < {plain_count}"
        );
        assert!(
            start_max <= 59,
            "Start ellipsize must fit: max_x={start_max}"
        );
        assert!(
            start_min >= 0 && start_count < plain_count,
            "Start truncates"
        );
    });
}

// WP-19: remaining tests split into submodules (pure move).
mod sub;
