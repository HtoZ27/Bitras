//! SVG raster/filter tests, part 2 (split from `tests.rs`, WP-19 pure move).

use super::*;

/// F-022: `clip-path` clips an SVG shape at raster time on the software
/// backend (userSpaceOnUse left-half clip; objectBoundingBox variant;
/// group clip).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_clip_path_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let render = |svg: &str| {
        let doc = SvgDocument::parse(svg).unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().clone()
    };

    // userSpaceOnUse: clip rect covers x in [0, 30] of a 60-wide red rect.
    let px = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><clipPath id="c"><rect x="0" y="0" width="30" height="40"/></clipPath></defs><rect x="0" y="0" width="60" height="40" fill="#ff0000" clip-path="url(#c)"/></svg>"##,
    );
    assert_eq!(pixel_at(&px, 10, 20).3, 255, "inside the clip must paint");
    assert_eq!(
        pixel_at(&px, 50, 20).3,
        0,
        "outside the clip must stay clear"
    );

    // objectBoundingBox: fractions of the referencing shape's bbox.
    let px = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><clipPath id="c" clipPathUnits="objectBoundingBox"><rect x="0" y="0" width="0.5" height="1"/></clipPath></defs><rect x="0" y="0" width="60" height="40" fill="#ff0000" clip-path="url(#c)"/></svg>"##,
    );
    assert_eq!(pixel_at(&px, 10, 20).3, 255, "OBB clip: inside paints");
    assert_eq!(pixel_at(&px, 50, 20).3, 0, "OBB clip: outside stays clear");

    // Group clip applies to every child.
    let px = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><clipPath id="c"><rect x="0" y="0" width="30" height="40"/></clipPath></defs><g clip-path="url(#c)"><rect x="0" y="0" width="60" height="40" fill="#ff0000"/></g></svg>"##,
    );
    assert_eq!(pixel_at(&px, 10, 20).3, 255, "group clip: inside paints");
    assert_eq!(
        pixel_at(&px, 50, 20).3,
        0,
        "group clip: outside stays clear"
    );
}

/// F-021: `<use>` clones a `<defs>` shape at its x/y placement, and the
/// definition itself does not paint.
#[test]
fn test_svg_use_clones_defs_shape() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><rect id="r" width="10" height="10" fill="#ff0000"/></defs><use href="#r" x="40" y="20"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let cloned = pixel_at(pixmap, 45, 25);
    assert!(
        cloned.0 > 200 && cloned.3 == 255,
        "the use clone must paint at its placement, got {cloned:?}"
    );
    let def_site = pixel_at(pixmap, 5, 5);
    assert_eq!(
        def_site.3, 0,
        "the <defs> original must not paint, got {def_site:?}"
    );
}

/// F-019: SVG `stroke-dasharray` paints dashes and leaves gaps even though
/// the software backend rasterizes the document directly (not via
/// `stroke_triangles`).
#[test]
fn test_svg_dasharray_leaves_gaps() {
    use bitras_core::svg::SvgDocument;

    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><line x1="2" y1="10" x2="58" y2="10" stroke="#ff0000" stroke-width="4" stroke-dasharray="6 6" fill="none"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    let mut backend = SoftwareBackend::new(60, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 60.0, 20.0),
            doc,
            0.0,
        )],
    );
    RenderBackend::end_frame(&mut backend);
    let (_, _, pixels) = RenderBackend::pixels(&backend);
    let painted = |x: usize| pixels[(10 * 60 + x) * 4] > 200;
    assert!(painted(5), "first dash must paint");
    assert!(!painted(11), "the gap between dashes stays clear");
    assert!(painted(17), "the next dash paints after the gap");
}

/// D18: `fill-rule="evenodd"` must cut the inner contour out even when both
/// rings wind the same way; `nonzero` keeps the overlap filled.
#[test]
fn test_svg_fill_rule_evenodd_cuts_a_hole() {
    use bitras_core::svg::SvgDocument;

    let render = |rule: &str| {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">
                <path d="M0 0 H20 V20 H0 Z M5 5 H15 V15 H5 Z" fill="#ff0000" fill-rule="{rule}"/>
            </svg>"##
        );
        let doc = SvgDocument::parse(&svg).unwrap();
        let mut backend = SoftwareBackend::new(20, 20).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(
            &mut backend,
            &[RenderCommand::draw_svg(
                Rect::new(0.0, 0.0, 20.0, 20.0),
                doc,
                0.0,
            )],
        );
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        (pixel_at(pixmap, 10, 10), pixel_at(pixmap, 2, 2))
    };

    let (center, border) = render("evenodd");
    assert_eq!(
        center.3, 0,
        "evenodd must cut the inner contour out: {center:?}"
    );
    assert!(
        border.0 > 200 && border.3 > 0,
        "outer ring must stay: {border:?}"
    );

    let (center, _) = render("nonzero");
    assert!(
        center.0 > 200 && center.3 > 0,
        "nonzero must keep the overlap: {center:?}"
    );
}

/// رد 1 repro (icon case): root paints flow to bare paths -- the
/// accent stroke draws the icon lines (no warning, no silent drop).
#[test]
fn test_svg_root_paints_reach_bare_paths() {
    use bitras_core::svg::SvgDocument;

    let svg_xml = r##"<svg viewBox="0 0 24 24" fill="none" stroke="#3B82F5" stroke-width="1.5"><path d="M6 8h6M6 16h6"/></svg>"##;
    let doc = SvgDocument::parse(svg_xml).unwrap();
    assert_eq!(doc.elements.len(), 1);

    let mut backend = SoftwareBackend::new(24, 24).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 24.0, 24.0),
            doc,
            0.0,
        )],
    );
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    // On-stroke pixel: accent blue present (B dominant).
    let i = (8 * 24 + 9) * 4;
    assert!(
        pixels[i + 2] > 150 && pixels[i + 2] > pixels[i],
        "accent stroke must draw the icon line"
    );
    let j = (16 * 24 + 9) * 4;
    assert!(
        pixels[j + 2] > 150 && pixels[j + 2] > pixels[j],
        "second icon line must draw"
    );
}

/// Degenerate fill-only open path: renders nothing (transparent) instead of
/// spamming the rasterizer -- the ~0 fill guard, behavior-pinned.
#[test]
fn test_svg_degenerate_fill_only_stays_transparent() {
    use bitras_core::svg::SvgDocument;

    let svg_xml = r##"<svg viewBox="0 0 24 24"><path d="M6 8h6" fill="red"/></svg>"##;
    let doc = SvgDocument::parse(svg_xml).unwrap();

    let mut backend = SoftwareBackend::new(24, 24).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 24.0, 24.0),
            doc,
            0.0,
        )],
    );
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    assert!(
        pixels.iter().skip(3).step_by(4).all(|&a| a == 0),
        "degenerate fill must stay transparent"
    );
}

#[test]
fn test_svg_nested_group_opacity_compounds() {
    use bitras_core::svg::SvgDocument;

    let svg_xml = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
        <g opacity="0.5"><g opacity="0.5">
        <rect x="10" y="10" width="80" height="80" fill="#ff0000" />
        </g></g>
    </svg>"##;
    let doc = SvgDocument::parse(svg_xml).unwrap();

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            doc,
            0.0,
        )],
    );
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    let idx = (50 * 100 + 50) * 4;
    let alpha = pixels[idx + 3];
    if cfg!(feature = "svg-group-opacity") {
        assert!(
            alpha > 0 && alpha < 128,
            "0.5x0.5 must compound, got {alpha}"
        );
    } else {
        assert_eq!(alpha, 255, "flag off must ignore group opacity");
    }
}

#[test]
fn test_svg_tint_recolors_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect x="0" y="0" width="10" height="10" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        document: std::sync::Arc::new(doc),
        color: Some(Color::rgba(0.0, 0.0, 1.0, 1.0)),
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let (r, g, b, a) = pixel_at(pixmap, 5, 5);
    assert_eq!(a, 255);
    if cfg!(feature = "svg-color-rotation") {
        assert_eq!((r, g, b), (0, 0, 255), "tint must recolor to blue");
    } else {
        assert_eq!((r, g, b), (255, 0, 0), "flag off must keep red");
    }
}

#[test]
fn test_svg_half_turn_moves_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect x="0" y="0" width="5" height="10" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: std::f32::consts::PI,
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let left = pixel_at(pixmap, 2, 5);
    let right = pixel_at(pixmap, 7, 5);
    if cfg!(feature = "svg-color-rotation") {
        assert_eq!(left.3, 0, "left half must empty after half turn");
        assert_eq!((right.0, right.1, right.2, right.3), (255, 0, 0, 255));
    } else {
        assert_eq!((left.0, left.1, left.2, left.3), (255, 0, 0, 255));
    }
}

#[cfg(feature = "svg-text")]
#[test]
fn test_svg_text_renders_or_skips_without_fonts() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100"><text x="10" y="40" font-size="24" fill="#ff0000">Hi</text></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, bitras_core::command::RenderCommand::DrawTextRun { .. })),
        "text must expand to a text run"
    );

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let mut best = (0u8, 0u8, 0u8, 0u8);
    for y in 5..60 {
        for x in 5..80 {
            let p = pixel_at(pixmap, x, y);
            if p.3 > best.3 {
                best = p;
            }
        }
    }
    if best.3 == 0 {
        eprintln!("SKIP test_svg_text_renders: no fonts on this host");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    assert_eq!((best.0, best.1, best.2), (best.3, 0, 0), "text must be red");
}

/// F-020: Repeat tiles the ramp past the gradient vector (tiny-skia
/// per-pixel wrap); Reflect mirrors it. A 50px vector on a 100px rect
/// reaches t=2 at the right edge.
#[test]
fn test_fill_gradient_spread_repeat_and_reflect() {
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
    let render = |spread: GradientSpread| {
        let gradient = Gradient::Linear(LinearGradient {
            start: (0.0, 0.0),
            end: (50.0, 0.0),
            spread,
            interp: bitras_core::color::InterpSpace::Srgb,
            stops: stops.clone(),
            dither: false,
        });
        let mut backend = SoftwareBackend::new(100, 20).unwrap();
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&[RenderCommand::fill_gradient(
            Rect::new(0.0, 0.0, 100.0, 20.0),
            gradient,
        )]);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap().clone();
        (
            pixel_at(&pixmap, 60, 10),
            pixel_at(&pixmap, 85, 10),
            pixel_at(&pixmap, 99, 10),
        )
    };

    let (p60, _p85, p99) = render(GradientSpread::Repeat);
    assert!(
        p60.0 > p60.2,
        "repeat: t=1.2 wraps to 0.2 (red-dominant), got {p60:?}"
    );
    assert!(
        p99.2 > p99.0,
        "repeat: t=1.98 wraps to 0.98 (blue-dominant), got {p99:?}"
    );

    let (p60, p85, p99) = render(GradientSpread::Reflect);
    assert!(
        p60.2 > p60.0,
        "reflect: t=1.2 mirrors to 0.8 (blue-dominant), got {p60:?}"
    );
    assert!(
        p85.0 > p85.2,
        "reflect: t=1.7 mirrors to 0.3 (red-dominant), got {p85:?}"
    );
    assert!(
        p99.0 > 150,
        "reflect: t=1.98 mirrors to 0.02 (near-red), got {p99:?}"
    );
}

/// F-020: SVG `spreadMethod="reflect"` is accepted (previously the whole
/// gradient was rejected) and mirrors past the vector end.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_gradient_spread_method_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="10" viewBox="0 0 100 10"><defs><linearGradient id="g" x1="0" y1="0" x2="0.5" y2="0" spreadMethod="reflect"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><rect x="0" y="0" width="100" height="10" fill="url(#g)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 100.0, 10.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut backend = SoftwareBackend::new(100, 10).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    // Vector ends at x=50. x=75 is t=1.5 -> mirrored 0.5 (purple);
    // x=94 is t=1.88 -> mirrored 0.12 (red-dominant; Pad would be blue).
    let mid = pixel_at(pixmap, 74, 5);
    assert!(
        mid.0 > 100 && mid.2 > 100,
        "reflect midpoint must be purple, got {mid:?}"
    );
    let right = pixel_at(pixmap, 94, 5);
    assert!(
        right.0 > 150 && right.2 < 110,
        "reflect near the second restart must be red-dominant, got {right:?}"
    );
}

/// F-053: node opacity is group-isolated -- the border-over-fill
/// overlap composites inside the layer (opaque black) and only then
/// meets the backdrop at 50% (gray ~128), instead of the two
/// distributed 50% paints stacking darker (g ~64).
#[test]
fn test_node_opacity_group_isolation_pixels() {
    use bitras_core::scene::{Fill, Material, Node, RectNode, Scene};

    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(1.0, 1.0, 1.0, 1.0)),
        shadow: None,
    }));
    let mut node = Node::rect(RectNode {
        rect: Rect::new(10.0, 10.0, 40.0, 20.0),
        border_radius: [0.0; 4],
        border_width: 6.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        shadow: None,
    });
    node.opacity = 0.5;
    scene.add(node);
    let cmds = bitras_core::render_graph::build(&scene);

    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let px = pixel_at(backend.pixmap(), 13, 13);
    assert!(
        px.1 > 100,
        "isolated overlap must be mid-gray (g>100), got {px:?}"
    );
    let center = pixel_at(backend.pixmap(), 30, 20);
    assert!(
        center.0 > 200 && center.1 > 100 && center.1 < 170,
        "fill-only area is 50% red over white: {center:?}"
    );
}

/// F-065: clip Difference subtracts; Intersect narrows (software
/// mask algebra via the inverse-rule route).
#[test]
fn test_clip_op_difference_intersect_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    let mut clip_a = Path2D::new();
    clip_a.add_rect(bitras_core::geometry::Rect::new(0.0, 0.0, 40.0, 40.0));
    let mut clip_b = Path2D::new();
    clip_b.add_rect(bitras_core::geometry::Rect::new(20.0, 0.0, 40.0, 40.0));
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[
            RenderCommand::clip_op(clip_a.clone(), ClipRule::NonZero, ClipCombine::Intersect),
            RenderCommand::clip_op(clip_b.clone(), ClipRule::NonZero, ClipCombine::Difference),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::reset_clip_path(),
        ],
    );
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let left = pixel_at(pixmap, 10, 20);
    assert!(
        left.0 > 200 && left.3 == 255,
        "A minus B keeps left strip: {left:?}"
    );
    let middle = pixel_at(pixmap, 30, 20);
    assert_eq!(middle.3, 0, "A minus B clears the overlap: {middle:?}");
    let right = pixel_at(pixmap, 50, 20);
    assert_eq!(right.3, 0, "outside A stays clear: {right:?}");

    // Difference with no active clip = inverse clip.
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[
            RenderCommand::clip_op(clip_a.clone(), ClipRule::NonZero, ClipCombine::Difference),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(0.0, 1.0, 0.0, 1.0),
            ),
            RenderCommand::reset_clip_path(),
        ],
    );
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    assert_eq!(
        pixel_at(pixmap, 10, 20).3,
        0,
        "inside subtracted rect stays clear"
    );
    assert!(
        pixel_at(pixmap, 50, 20).1 > 200,
        "outside subtracted rect paints"
    );
}

/// F-063: inverse fill rules paint the complement; inverse clip
/// passes outside the path (software scratch-mask inversion).
#[test]
fn test_inverse_fill_rules_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let mut rect = Path2D::new();
    rect.move_to(15.0, 10.0)
        .line_to(45.0, 10.0)
        .line_to(45.0, 30.0)
        .line_to(15.0, 30.0)
        .close();

    // InverseEvenOdd fill: inside stays clear, outside paints.
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::fill_path(
                rect.clone(),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
                ClipRule::InverseEvenOdd,
            ),
        ],
    );
    RenderBackend::end_frame(&mut backend);
    let inside = pixel_at(backend.pixmap(), 30, 20);
    assert_eq!(inside.3, 255);
    assert!(
        inside.0 < 80,
        "inside inverse fill must stay backdrop black: {inside:?}"
    );
    let outside = pixel_at(backend.pixmap(), 5, 5);
    assert!(
        outside.0 > 200,
        "outside inverse fill must paint red: {outside:?}"
    );

    // Inverse clip: content paints outside the rect only.
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[
            RenderCommand::set_clip_path(rect.clone(), ClipRule::InverseNonZero),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 60.0, 40.0),
                Color::rgba(0.0, 1.0, 0.0, 1.0),
            ),
            RenderCommand::reset_clip_path(),
        ],
    );
    RenderBackend::end_frame(&mut backend);
    let inside = pixel_at(backend.pixmap(), 30, 20);
    assert_eq!(
        inside.3, 0,
        "inside inverse clip must stay clear: {inside:?}"
    );
    let outside = pixel_at(backend.pixmap(), 5, 5);
    assert!(
        outside.1 > 200,
        "outside inverse clip must paint green: {outside:?}"
    );
}

/// F-067: Inner shadow paints only inside the rect; Outer keeps
/// the interior opaque (software post-process).
#[test]
fn test_shadow_mask_styles_pixels() {
    use bitras_core::scene::{MaskStyle, Shadow};

    let render = |style: MaskStyle| {
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(
            &mut backend,
            &[RenderCommand::draw_shadow(
                Rect::new(20.0, 10.0, 20.0, 20.0),
                Shadow {
                    color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                    offset: (0.0, 0.0),
                    blur_radius: 6.0,
                    style,
                },
            )],
        );
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        (pixel_at(pixmap, 22, 20).3, pixel_at(pixmap, 16, 20).3)
    };
    let (inner_in, inner_out) = render(MaskStyle::Inner);
    assert!(
        inner_in > 150,
        "Inner paints inside (soft edge): {inner_in}"
    );
    assert_eq!(inner_out, 0, "Inner stays clear outside");
    let (outer_in, outer_out) = render(MaskStyle::Outer);
    assert!(
        outer_in > inner_in,
        "Outer interior more opaque than Inner edge: {outer_in} vs {inner_in}"
    );
    assert!(outer_out > 0, "Outer bleeds outside: {outer_out}");
    let (normal_in, _) = render(MaskStyle::Normal);
    assert!(
        normal_in < 255,
        "Normal interior fades with large blur: {normal_in}"
    );
}

/// F-105: generic node mask filter -- Inner keeps only the blurred
/// interior, Outer plateaus the interior to full alpha.
#[test]
fn test_node_mask_filter_pixels() {
    use bitras_core::scene::{Fill, MaskFilter, MaskStyle, Material, RectNode};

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
            blur_radius: 10.0,
            style,
        });
        scene.add(node);
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        (pixel_at(pixmap, 22, 20).3, pixel_at(pixmap, 16, 20).3)
    };
    let (inner_in, inner_out) = render(MaskStyle::Inner);
    assert!(inner_in > 100, "Inner keeps blurred interior: {inner_in}");
    assert_eq!(inner_out, 0, "Inner zeroes exterior halo");
    let (outer_in, outer_out) = render(MaskStyle::Outer);
    assert_eq!(outer_in, 255, "Outer plateaus interior to full alpha");
    assert!(outer_out > 0, "Outer bleeds outside: {outer_out}");
    let (normal_in, normal_out) = render(MaskStyle::Normal);
    assert!(
        normal_in < 255 && normal_out > 0,
        "Normal fades in and bleeds out: {normal_in}/{normal_out}"
    );
}

/// F-064: general backdrop filter blurs the half/half boundary
/// inside the rect only (outside stays sharp).
#[test]
fn test_backdrop_filter_pixels() {
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 30.0, 40.0),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::fill_rect(
                Rect::new(30.0, 0.0, 30.0, 40.0),
                Color::rgba(1.0, 1.0, 1.0, 1.0),
            ),
            RenderCommand::backdrop_filter(Rect::new(20.0, 0.0, 20.0, 40.0), 6.0, [0.0; 4]),
        ],
    );
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // Inside the filtered rect at the boundary: mid gray.
    let mid = pixel_at(pixmap, 30, 20);
    assert!(
        mid.0 > 80 && mid.0 < 180,
        "blurred boundary must be mid-gray: {mid:?}"
    );
    // Outside the rect (left): stays black; right stays white.
    let left = pixel_at(pixmap, 5, 20);
    assert_eq!(left.0, 0, "outside filter rect untouched: {left:?}");
    let right = pixel_at(pixmap, 55, 20);
    assert_eq!(right.0, 255, "outside filter rect untouched: {right:?}");
}

/// F-081 (#63): chart builders are library-only by design (pure
/// Path2D generators); this proves the output renders end-to-end
/// as a stroked Path node through a backend.
#[test]
fn test_chart_sparkline_renders() {
    use bitras_core::scene::{PathNode, PathStroke};

    let path = bitras_core::chart::sparkline(&[0.0, 10.0, 0.0], Rect::new(0.0, 0.0, 20.0, 20.0));
    assert!(!path.is_empty(), "sparkline produces geometry");
    let mut scene = Scene::new();
    scene.add(Node::path(PathNode {
        path,
        fill: None,
        fill_rule: bitras_core::scene::ClipRule::NonZero,
        stroke: Some(PathStroke {
            gradient: None,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            width: 2.0,
            cap_start: bitras_core::geometry::StrokeCap::Round,
            cap_end: bitras_core::geometry::StrokeCap::Round,
            join: bitras_core::geometry::StrokeJoin::Round,
            miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
            dash: None,
            non_scaling_stroke: false,
        }),
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(20, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // Peak of the sparkline (middle value 10 -> top of bounds).
    let peak = pixel_at(pixmap, 10, 1);
    assert!(
        peak.0 > 150 && peak.3 > 0,
        "sparkline peak paints: {peak:?}"
    );
    let corner = pixel_at(pixmap, 19, 1);
    assert_eq!(corner.3, 0, "top-right stays clear: {corner:?}");
}

/// F-080: identical backdrop content reuses the cached blur;
/// changed content misses.
#[test]
fn test_backdrop_blur_cache_hits() {
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    let frame = |backend: &mut SoftwareBackend, right_red: f32| {
        RenderBackend::begin_frame(backend);
        RenderBackend::execute(
            backend,
            &[
                RenderCommand::fill_rect(
                    Rect::new(0.0, 0.0, 30.0, 40.0),
                    Color::rgba(0.0, 0.0, 0.0, 1.0),
                ),
                RenderCommand::fill_rect(
                    Rect::new(30.0, 0.0, 30.0, 40.0),
                    Color::rgba(right_red, 1.0, 1.0, 1.0),
                ),
                RenderCommand::backdrop_filter(Rect::new(20.0, 0.0, 20.0, 40.0), 6.0, [0.0; 4]),
            ],
        );
        RenderBackend::end_frame(backend);
    };
    frame(&mut backend, 1.0);
    assert_eq!(backend.backdrop_cache_hits, 0, "first frame misses");
    let first = backend.pixmap().data().to_vec();
    frame(&mut backend, 1.0);
    assert_eq!(backend.backdrop_cache_hits, 1, "identical backdrop hits");
    assert_eq!(
        backend.pixmap().data(),
        first.as_slice(),
        "cached result identical"
    );
    frame(&mut backend, 0.5);
    assert_eq!(backend.backdrop_cache_hits, 1, "changed backdrop misses");
}

/// F-096: feComposite "in" clips the offset copy to the source
/// rect; arithmetic multiply keeps only the overlap too.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_composite_in_and_arithmetic_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let render = |svg: &str| {
        let doc = SvgDocument::parse(svg).unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().data().to_vec()
    };
    let at = |data: &[u8], x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (data[i], data[i + 1], data[i + 2], data[i + 3])
    };
    // in: offset copy clipped to source silhouette -- shifted-only
    // area (35,20) transparent, source area (15,20) red.
    let clipped = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feOffset dx="10" dy="0" result="o"/><feComposite operator="in" in="o" in2="SourceGraphic"/></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#c)"/></svg>"##,
    );
    assert_eq!(
        at(&clipped, 25, 20),
        (255, 0, 0, 255),
        "in keeps overlap (20..30)"
    );
    assert_eq!(
        at(&clipped, 15, 20).3,
        0,
        "in drops source-only area (o is clear there)"
    );
    assert_eq!(at(&clipped, 35, 20).3, 0, "in clips the shifted-only copy");
    // arithmetic multiply (k1=1): same visible result via blend path.
    let multi = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feOffset dx="10" dy="0" result="o"/><feComposite operator="arithmetic" k1="1" in="o" in2="SourceGraphic"/></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#c)"/></svg>"##,
    );
    assert_eq!(
        at(&multi, 25, 20),
        (255, 0, 0, 255),
        "multiply keeps overlap"
    );
    assert_eq!(at(&multi, 35, 20).3, 0, "multiply zeroes shifted-only area");
}

/// F-066: chained blur+offset -- rect paints shifted (+3,+4) with
/// a blurred halo; original corner vacated.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_filter_chain_order_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feGaussianBlur stdDeviation="2"/><feOffset dx="6" dy="4"/></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#c)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let center = pixel_at(pixmap, 22, 18);
    assert!(
        center.0 > 200,
        "shifted+blurred rect paints at +6/+4: {center:?}"
    );
    let corner = pixel_at(pixmap, 11, 11);
    assert_eq!(
        corner.3, 0,
        "original corner vacated by chain offset: {corner:?}"
    );
}

/// F-074: feMerge composites the offset copy under the source --
/// both the original and the shifted rects paint.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_merge_offset_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="m"><feOffset dx="10" dy="0" result="o"/><feMerge><feMergeNode in="o"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#m)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let src = pixel_at(pixmap, 15, 20);
    assert!(src.0 > 200 && src.3 == 255, "source rect paints: {src:?}");
    let shifted = pixel_at(pixmap, 35, 20);
    assert!(
        shifted.0 > 200 && shifted.3 == 255,
        "offset copy paints: {shifted:?}"
    );
    let outside = pixel_at(pixmap, 45, 20);
    assert_eq!(outside.3, 0, "beyond both copies stays clear: {outside:?}");
}

/// F-106: classic drop-shadow named graph (blur SourceAlpha +
/// flood + composite-in + merge) -- black blurred halo around the
/// red rect, opaque red center.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_named_graph_drop_shadow_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="ds"><feGaussianBlur in="SourceAlpha" stdDeviation="3" result="b"/><feFlood flood-color="black" result="f"/><feComposite in="b" in2="f" operator="in" result="c"/><feMerge><feMergeNode in="c"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><rect x="20" y="10" width="20" height="20" fill="#ff0000" filter="url(#ds)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let center = pixel_at(pixmap, 30, 20);
    assert!(
        center.0 > 200 && center.3 == 255,
        "source paints over its shadow: {center:?}"
    );
    let halo = pixel_at(pixmap, 41, 20);
    assert!(
        halo.3 > 30 && halo.0 < 80 && halo.1 < 80 && halo.2 < 80,
        "flood clipped by blurred alpha must halo black: {halo:?}"
    );
}

/// F-106: feOffset in=SourceAlpha shifts the black silhouette only.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_source_alpha_offset_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="sa"><feOffset in="SourceAlpha" dx="8" dy="0"/></filter></defs><rect x="20" y="10" width="20" height="20" fill="#ff0000" filter="url(#sa)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let shifted = pixel_at(pixmap, 40, 20);
    assert!(
        shifted.3 > 200 && shifted.0 < 60 && shifted.1 < 60,
        "shifted alpha silhouette is black: {shifted:?}"
    );
    let vacated = pixel_at(pixmap, 24, 20);
    assert_eq!(
        vacated.3, 0,
        "unshifted source area is vacated: {vacated:?}"
    );
}

/// F-076: feDiffuseLighting embosses the rect -- flat center lit
/// white (zenith distant light), alpha-gradient edges darker.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_diffuse_lighting_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feDiffuseLighting surfaceScale="2" diffuseColor="#ffffff"><feDistantLight azimuth="0" elevation="90"/></feDiffuseLighting></filter></defs><rect x="20" y="10" width="20" height="20" fill="#ff0000" filter="url(#d)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let center = pixel_at(pixmap, 30, 20);
    assert!(
        center.0 > 200 && center.3 == 255,
        "flat center lit white: {center:?}"
    );
    let edge = pixel_at(pixmap, 20, 20);
    assert!(
        edge.3 > 0 && edge.0 < center.0,
        "edge gradient darker than center: {edge:?} vs {center:?}"
    );
    let outside = pixel_at(pixmap, 5, 5);
    assert_eq!(outside.3, 0, "outside stays clear: {outside:?}");
}

/// F-060: turbulence replaces the surface with varying noise;
/// displacement shifts the black/white boundary by channel value.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_turbulence_displacement_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let render = |svg: &str| {
        let doc = SvgDocument::parse(svg).unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        let red_at = |x: u32, y: u32| pixel_at(pixmap, x, y).0 as i32;
        (red_at(34, 20), red_at(26, 20), {
            let mut min_s = 255i32;
            let mut max_s = 0i32;
            for y in (12..28).step_by(4) {
                for x in (12..48).step_by(4) {
                    let v = red_at(x, y);
                    min_s = min_s.min(v);
                    max_s = max_s.max(v);
                }
            }
            (min_s, max_s)
        })
    };
    let _ = render;
    // Turbulence: sample the noise field directly.
    let doc = SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="t"><feTurbulence type="fractalNoise" baseFrequency="0.08" numOctaves="3" seed="11"/></filter></defs><rect x="10" y="10" width="40" height="20" fill="#ff0000" filter="url(#t)"/></svg>"##).unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let mut min_s = 255i32;
    let mut max_s = 0i32;
    for y in (12..28).step_by(4) {
        for x in (12..48).step_by(4) {
            let v = pixel_at(pixmap, x, y).0 as i32;
            min_s = min_s.min(v);
            max_s = max_s.max(v);
        }
    }
    assert!(
        max_s - min_s > 50,
        "turbulence must vary across the surface: min={min_s} max={max_s}"
    );
    // Displacement boundary shift.
    let doc = SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feDisplacementMap scale="10" xChannelSelector="R" yChannelSelector="A"/></filter></defs><g filter="url(#d)"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></g></svg>"##).unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let white_side = pixel_at(pixmap, 34, 20).0 as i32;
    let dark_side = pixel_at(pixmap, 26, 20).0 as i32;
    assert!(
        white_side > 150,
        "black side samples white (shift -5px): {white_side}"
    );
    assert!(
        dark_side < 100,
        "white side samples black (shift +5px): {dark_side}"
    );
}

// WP-19: remaining tests split into submodules (pure move).
mod part1;
