//! tests split part 2 (WP-19 pure move).

use super::*;

/// F-025: pattern fill tiles on GL (split cells inside the shape clip).
#[test]
fn test_gl_svg_pattern_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_pattern", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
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
    });
}

/// F-024: marker-end triangle paints on GL at the path end.
#[test]
fn test_gl_svg_marker_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(80, 40, "gl_svg_marker", |backend| {
        let doc = SvgDocument::parse(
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
        let px = backend.pixels();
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
    });
}

/// F-023: a decoded SVG `<image>` paints via DrawImage on GL,
/// meet-fitted inside its element rect.
#[test]
fn test_gl_svg_image_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(40, 20, "gl_svg_image", |backend| {
        let id = bitras_core::image_store::register_image(2, 2, [255u8, 0, 0, 255].repeat(4))
            .expect("valid test image");
        let handle = bitras_core::resources::handle::ImageHandle::new(id);
        let mut doc = SvgDocument::parse(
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
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 40 + x) * 4;
            (px[i], px[i + 3])
        };
        let (r, a) = at(20, 10);
        assert!(r > 200 && a == 255, "fitted image must paint: ({r},{a})");
        assert_eq!(at(2, 10).1, 0, "letterbox must stay clear");
    });
}

/// F-022: SVG `clip-path` clips through the GL stencil clip around
/// the split DrawSvg chunk: left half paints, right half stays clear.
#[test]
fn test_gl_svg_clip_path_pixels() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_clip_path", |backend| {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><clipPath id="c"><rect x="0" y="0" width="30" height="40"/></clipPath></defs><rect x="0" y="0" width="60" height="40" fill="#ff0000" clip-path="url(#c)"/></svg>"##;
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
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i], px[i + 3])
        };
        let (r, a) = at(10, 20);
        assert!(r > 200 && a == 255, "inside the clip must paint: ({r},{a})");
        let (r, a) = at(50, 20);
        assert_eq!(a, 0, "outside the clip must stay clear: ({r},{a})");
    });
}

/// F-021: `<use>` of a `<defs>` rect paints at the use placement on
/// GL (parser clone -> DrawSvg), and the definition site stays clear.
#[test]
fn test_gl_svg_use_clones_defs_shape() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 40, "gl_svg_use", |backend| {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><rect id="r" width="10" height="10" fill="#ff0000"/></defs><use href="#r" x="40" y="20"/></svg>"##;
        let doc = SvgDocument::parse(svg).unwrap();
        let cmds = vec![RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 60.0, 40.0),
            doc,
            0.0,
        )];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 60 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        let (r, ..) = at(45, 25);
        assert!(r > 200, "the use clone must paint, got r={r}");
        assert_eq!(at(5, 5).3, 0, "the <defs> original must not paint");
    });
}

/// F-019: `DrawSvg` honours `stroke-dasharray` end to end (parser ->
/// viewBox mapping -> scaled dash -> shared tessellator -> GPU).
#[test]
fn test_gl_svg_dasharray_leaves_gaps() {
    use bitras_core::svg::SvgDocument;

    with_headless_gl(60, 20, "gl_svg_dasharray", |backend| {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><line x1="2" y1="10" x2="58" y2="10" stroke="#ff0000" stroke-width="4" stroke-dasharray="6 6" fill="none"/></svg>"##;
        let doc = SvgDocument::parse(svg).unwrap();
        let cmds = vec![RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 60.0, 20.0),
            doc,
            0.0,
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

/// A gradient on a rotated node must follow the rotation: the old batcher
/// emitted an axis-aligned `FillGradient` with untransformed gradient
/// coordinates, so the diamond was replaced by its AABB and the ramp
/// stayed horizontal.
#[test]
fn test_gl_transformed_gradient_follows_rotation() {
    use bitras_core::color::{Gradient, GradientStop, LinearGradient};
    use bitras_core::scene::{Fill, Material, Node, NodeKind, RectNode, Scene};

    with_headless_gl(80, 80, "gl_transformed_gradient", |backend| {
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
        let cmds = bitras_core::render_graph::build(&scene);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 80 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        assert_eq!(
            at(14, 14).3,
            0,
            "the rotated gradient must not fill its AABB corner"
        );
        assert!(at(40, 14).3 > 200, "the diamond's top vertex must paint");
        for (x, y) in [(55, 30), (25, 50)] {
            let (r, g, b, a) = at(x, y);
            assert!(
                a > 200 && r > 70 && b > 70 && g < 40,
                "the ramp must stay perpendicular to the rotated axis at ({x},{y}), got ({r},{g},{b},{a})"
            );
        }
    });
}

/// Glass over a transparent frame keeps the tint's alpha: `tint.a +
/// F-110: identical glass frames hit the backdrop blur cache;
/// a changed backdrop misses (and pixels stay identical on hit).
/// F-123: user WGSL shader via naga->GLSL draws rect-local UV
/// gradient on GL; invalid WGSL skips.
/// F-124: displacement by a distinct rendered surface map
/// (blurred source) wobbles the boundary on GL (mode 10).
#[test]
fn test_gl_displacement_surface_map_pixels() {
    use bitras_core::svg::SvgDocument;
    with_headless_gl(60, 40, "gl_disp_surface_map", |backend| {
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
            backend.pixels().to_vec()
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
                if plain[i] != disp[i] {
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
    });
}

/// F-131 (#52): `<textPath>` glyphs follow the arc on GL.
#[test]
fn test_gl_textpath_pixels() {
    use bitras_core::svg::SvgDocument;
    with_headless_gl(120, 60, "gl_textpath", |backend| {
        let doc = SvgDocument::parse(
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
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let dark = |x: usize, y: usize| px[(y * 120 + x) * 4 + 3] > 100;
        let high_middle = (0..60).any(|y| (50..70).any(|x| dark(x, y)));
        assert!(high_middle, "textPath glyphs must rise along the arc crest");
    });
}

#[test]
fn test_gl_custom_shader_pixels() {
    with_headless_gl(60, 40, "gl_custom_shader", |backend| {
        let mut render = |wgsl: &str| {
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
            backend.pixels().to_vec()
        };
        let px = render(
            "@group(0) @binding(0) var<uniform> u: array<vec4<f32>, 4>;\n                 @fragment fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {\n                     return vec4<f32>(uv.x, uv.y, 0.5, 1.0) * (1.0 + u[0].x * 0.0);\n                 }",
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
    });
}

#[test]
fn test_gl_glass_cache_hit_and_miss() {
    with_headless_gl(96, 64, "gl_glass_cache", |backend| {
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
            (backend.pixels().to_vec(), backend.glass_cache_hits)
        };
        let (first, hits0) = snap(Color::rgba(0.8, 0.2, 0.2, 1.0));
        assert_eq!(hits0, 0, "first frame misses");
        let (second, hits1) = snap(Color::rgba(0.8, 0.2, 0.2, 1.0));
        assert_eq!(hits1, 1, "identical frame hits");
        assert_eq!(first, second, "cache hit must be pixel-identical");
        let (third, hits2) = snap(Color::rgba(0.2, 0.2, 0.8, 1.0));
        assert_eq!(hits2, 1, "changed backdrop misses");
        assert_ne!(first, third, "changed backdrop changes pixels");
    });
}

/// F-119: alternating backdrops both hit the multi-entry glass
/// cache (single-entry cache evicted on every switch).
#[test]
fn test_gl_glass_cache_multi_entry() {
    with_headless_gl(96, 64, "gl_glass_cache_multi", |backend| {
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
            backend.glass_cache_hits
        };
        let a = Color::rgba(0.8, 0.2, 0.2, 1.0);
        let b = Color::rgba(0.2, 0.2, 0.8, 1.0);
        assert_eq!(snap(a), 0, "A first miss");
        assert_eq!(snap(b), 0, "B first miss");
        assert_eq!(snap(a), 1, "A retained -> hit");
        assert_eq!(snap(b), 2, "B retained -> hit");
    });
}

/// backdrop.a * (1 - tint.a)`.
#[test]
fn test_gl_glass_transparent_backdrop_alpha() {
    with_headless_gl(96, 64, "gl_glass_transparent_backdrop_alpha", |backend| {
        let w = 96u32;
        let cmds = vec![RenderCommand::draw_glass(
            Rect::new(20.0, 16.0, 56.0, 32.0),
            0.0,
            Color::rgba(0.50, 0.25, 0.10, 0.5),
            [0.0; 4],
        )];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let a = px[(32 * w as usize + 48) * 4 + 3];
        assert!(
            (100..=155).contains(&a),
            "half-transparent glass over a transparent frame must stay half-transparent, got a={a}"
        );
    });
}

/// `Material::Glass` promises a fresnel border. The rim is a soft 3px
/// bevel inside the edge; the old 1.5px hard band fell exactly between
/// pixel centres on straight edges and never lit them.
#[test]
fn test_gl_glass_fresnel_edge() {
    with_headless_gl(96, 64, "gl_glass_fresnel_edge", |backend| {
        let (w, h) = (96u32, 64u32);
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, w as f32, h as f32),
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
        let px = backend.pixels();
        let red = |x: usize, y: usize| px[(y * w as usize + x) * 4] as i32;
        let edge = red(48, 17);
        let interior = red(48, 32);
        assert!(
            edge > interior + 15,
            "fresnel rim must lift the straight edge (edge={edge} interior={interior})"
        );
    });
}

/// Cross-backend glass parity (G5 م.ز.3): a `[16,16,0,0]` panel must cut
/// round top corners and keep square bottom ones. Vulkan/WebGPU pin this
/// through their vec4 SDF; OpenGL used a scalar max radius and rounded all
/// four corners. Samples sit outside the AA edge; 2x2 majority tolerates
/// one stray, exactly like the GPU tests.
#[test]
fn test_gl_mixed_radii_corners() {
    use khronos_egl as egl;

    let _egl_guard = EGL_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    const W: u32 = 96;
    const H: u32 = 64;

    macro_rules! skip {
        ($msg:expr) => {{
            eprintln!("SKIP gl_mixed_radii_corners: {0}", $msg);
            if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
                panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
            }
            return;
        }};
    }

    // SAFETY: khronos-egl dynamic loading dlopens the system libEGL; a load failure returns Err (handled by the caller's skip path) and no function pointer is called before a successful load.
    let loaded = unsafe { egl::DynamicInstance::load() };
    let Ok(loaded) = loaded else {
        skip!("cannot load libEGL.so.1");
    };
    let Some(egl) = loaded.upcast::<egl::EGL1_4>() else {
        skip!("EGL 1.4 unavailable");
    };
    if egl.bind_api(egl::OPENGL_API).is_err() {
        skip!("eglBindAPI(OPENGL) failed");
    }
    // SAFETY: DEFAULT_DISPLAY is an opaque native-display token; eglGetDisplay dereferences no Rust pointer.
    let Some(display) = (unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }) else {
        skip!("eglGetDisplay failed");
    };
    if egl.initialize(display).is_err() {
        skip!("eglInitialize failed");
    }
    let cfg_attribs = [
        egl::SURFACE_TYPE,
        egl::PBUFFER_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::ALPHA_SIZE,
        8,
        egl::NONE,
    ];
    let count = egl
        .matching_config_count(display, &cfg_attribs)
        .unwrap_or(0);
    if count == 0 {
        let _ = egl.terminate(display);
        skip!("no EGL configs match RGBA8888/pbuffer/OpenGL");
    }
    let mut configs = Vec::with_capacity(count);
    if egl
        .choose_config(display, &cfg_attribs, &mut configs)
        .is_err()
        || configs.is_empty()
    {
        let _ = egl.terminate(display);
        skip!("eglChooseConfig failed");
    }
    let config = configs[0];
    let pb_attribs = [
        egl::WIDTH,
        W as egl::Int,
        egl::HEIGHT,
        H as egl::Int,
        egl::NONE,
    ];
    let Ok(surface) = egl.create_pbuffer_surface(display, config, &pb_attribs) else {
        let _ = egl.terminate(display);
        skip!("eglCreatePbufferSurface failed");
    };
    let ctx_attribs = [
        egl::CONTEXT_MAJOR_VERSION,
        3,
        egl::CONTEXT_MINOR_VERSION,
        3,
        egl::CONTEXT_OPENGL_PROFILE_MASK,
        egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
        egl::NONE,
    ];
    let Ok(ctx) = egl.create_context(display, config, None, &ctx_attribs) else {
        let _ = egl.destroy_surface(display, surface);
        let _ = egl.terminate(display);
        skip!("eglCreateContext (GL 3.3 core) failed");
    };
    if egl
        .make_current(display, Some(surface), Some(surface), Some(ctx))
        .is_err()
    {
        let _ = egl.destroy_context(display, ctx);
        let _ = egl.destroy_surface(display, surface);
        let _ = egl.terminate(display);
        skip!("eglMakeCurrent failed");
    }

    // SAFETY: symbols resolve via eglGetProcAddress on the context made current above; glow tolerates null pointers for missing entry points.
    let gl = unsafe {
        glow::Context::from_loader_function(|s| {
            egl.get_proc_address(s)
                .map(|f| f as *const std::ffi::c_void)
                .unwrap_or(std::ptr::null())
        })
    };
    let mut backend = OpenGLBackend::new(gl, W, H).expect("opengl backend init");
    backend.begin_frame();
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, W as f32, H as f32),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::draw_glass(
            Rect::new(20.0, 4.0, 60.0, 56.0),
            16.0,
            Color::rgba(0.70, 0.85, 0.90, 0.35),
            [16.0, 16.0, 0.0, 0.0],
        ),
    ];
    backend.execute(&cmds);
    backend.end_frame();
    let px = backend.pixels();

    let _ = egl.make_current(display, None, None, None);
    let _ = egl.destroy_context(display, ctx);
    let _ = egl.destroy_surface(display, surface);
    let _ = egl.terminate(display);

    let w = W as usize;
    let tinted = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        px[i + 2] > px[i] + 4
    };
    let count = |pts: [(usize, usize); 4]| pts.iter().filter(|&&(x, y)| tinted(x, y)).count();
    assert!(
        count([(21, 5), (22, 5), (21, 6), (22, 6)]) <= 1,
        "round TL must cut"
    );
    assert!(
        count([(76, 5), (77, 5), (76, 6), (77, 6)]) <= 1,
        "round TR must cut"
    );
    assert!(
        count([(22, 57), (23, 57), (22, 56), (23, 56)]) >= 3,
        "square BL must keep glass"
    );
    assert!(
        count([(76, 57), (77, 57), (76, 56), (77, 56)]) >= 3,
        "square BR must keep glass"
    );
}

/// Linear gradients used to be per-corner colours on a square quad: a
/// three-stop ramp went red->blue through purple (the middle stop was
/// invisible) and `border_radius` was ignored. The shared stop-band mesh
/// must hit the green middle stop and cut the rounded corners.
#[test]
fn test_gl_fill_gradient_stops_and_radius() {
    use bitras_core::color::{Gradient, GradientStop, LinearGradient};

    with_headless_gl(96, 64, "gl_fill_gradient_stops_and_radius", |backend| {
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
        let px = backend.pixels();
        let w = 96usize;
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
    });
}

// WP-19: remaining tests split into submodules (pure move).
mod sub;
