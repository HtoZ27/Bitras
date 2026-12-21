//! svg_a split part 1 (WP-19 pure move).

use super::*;

#[test]
fn test_stroke_path_line() {
    use bitras_core::geometry::Path2D;

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);

    let mut path = Path2D::new();
    path.move_to(10.0, 50.0);
    path.line_to(90.0, 50.0);

    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::stroke_path(
            path,
            Color::rgba(0.0, 1.0, 0.0, 1.0),
            3.0,
        )],
    );
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    let idx = (50 * 100 + 50) * 4;
    assert!(
        pixels[idx + 1] > 200,
        "Green channel should be high at line"
    );
}

#[test]
fn test_clip_path_masks_rendering() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);

    let mut clip = Path2D::new();
    clip.move_to(40.0, 40.0);
    clip.line_to(60.0, 40.0);
    clip.line_to(60.0, 60.0);
    clip.line_to(40.0, 60.0);
    clip.close();

    let cmds = vec![
        RenderCommand::set_clip_path(clip, ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ];
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    // Inside clip area should be red
    let inside_idx = (50 * 100 + 50) * 4;
    assert!(pixels[inside_idx] > 200, "Inside clip should be red");
    // Outside clip area should be transparent
    let outside_idx = (10 * 100 + 10) * 4;
    assert!(
        pixels[outside_idx + 3] == 0,
        "Outside clip should be transparent"
    );
}

#[test]
fn test_draw_svg_rect() {
    use bitras_core::svg::SvgDocument;

    let svg_xml = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
        <rect x="10" y="10" width="80" height="80" fill="#ff0000" />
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
    assert!(pixels[idx] > 200, "Red channel should be high");
}

#[test]
fn test_svg_group_transform_moves_pixels() {
    use bitras_core::svg::SvgDocument;

    // D12: the group transform must move the rect to (60..80, 60..80).
    let svg_xml = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
        <g transform="translate(60 60)">
            <rect x="0" y="0" width="20" height="20" fill="#ff0000" />
        </g>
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
    let at = |x: usize, y: usize| pixels[(y * 100 + x) * 4];
    assert!(at(70, 70) > 200, "translated rect must paint at (70,70)");
    assert_eq!(at(10, 10), 0, "origin must stay clear after translate");
}

#[test]
fn test_svg_linecap_round_extends_butt_does_not() {
    use bitras_core::svg::SvgDocument;

    let line = |cap: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><line x1="20" y1="50" x2="80" y2="50" stroke="#ff0000" stroke-width="10" stroke-linecap="{cap}" fill="none"/></svg>"##
        )
    };
    let render = |svg_xml: &str| {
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
        pixels
    };
    // 2px inside the round extension (cap reaches x=85) yet 3px past the
    // butt end (x=80): round covers, butt does not. Margins clear the ~2px
    // AA edge on both sides.
    let px_round = render(&line("round"));
    assert!(
        px_round[(50 * 100 + 83) * 4 + 3] > 0,
        "round cap must extend past endpoint"
    );
    let px_butt = render(&line("butt"));
    assert_eq!(
        px_butt[(50 * 100 + 83) * 4 + 3],
        0,
        "butt cap must stop at endpoint"
    );
    // Sanity: the line body itself renders in both.
    assert!(px_round[(50 * 100 + 50) * 4] > 200);
    assert!(px_butt[(50 * 100 + 50) * 4] > 200);
}

/// F-033: plus-lighter (Porter-Duff Plus) adds blue over yellow to white.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_mix_blend_plus_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><rect x="0" y="0" width="60" height="20" fill="#ffff00"/><g mix-blend-mode="plus-lighter"><rect x="30" y="0" width="30" height="20" fill="#0000ff"/></g></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let px = pixel_at(backend.pixmap(), 45, 10);
    assert!(
        px.0 > 200 && px.1 > 200 && px.2 > 200,
        "yellow + blue under plus-lighter must be white, got {px:?}"
    );
}

/// F-036: feFlood fills the filter region (past the circle's bounds),
/// feOffset shifts the shape's paint by (10, 5).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_flood_and_offset_pixels() {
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

    let flooded = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="fl"><feFlood flood-color="#00ff00"/></filter></defs><circle cx="30" cy="20" r="8" fill="#ff0000" filter="url(#fl)"/></svg>"##,
    );
    // Region = circle bbox (22,12,16,16) expanded 10% -> (20.4, 10.4, 19.2, 19.2).
    // Corner (22, 12) is inside the region but outside the circle.
    let corner = pixel_at(&flooded, 22, 12);
    assert!(
        corner.1 > 200 && corner.3 == 255,
        "flood must paint the region corner green, got {corner:?}"
    );
    let center = pixel_at(&flooded, 30, 20);
    assert!(
        center.1 > 200,
        "flood replaces the source paint: {center:?}"
    );

    let shifted = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="of"><feOffset dx="10" dy="5"/></filter></defs><rect x="10" y="10" width="20" height="10" fill="#ff0000" filter="url(#of)"/></svg>"##,
    );
    let orig = pixel_at(&shifted, 15, 15);
    assert_eq!(orig.3, 0, "original spot must be vacated: {orig:?}");
    let moved = pixel_at(&shifted, 35, 20);
    assert!(
        moved.0 > 200 && moved.3 == 255,
        "shifted rect must paint at +10/+5: {moved:?}"
    );
}

/// F-035: feGaussianBlur bleeds red past the rect edge (halo at +4px,
/// clean at +15px); the unfiltered control stays sharp.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_gaussian_blur_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let render = |svg: &str| {
        let doc = SvgDocument::parse(svg).unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 20.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(60, 20).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().clone()
    };
    let blurred = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><filter id="b"><feGaussianBlur stdDeviation="3"/></filter></defs><rect x="20" y="0" width="20" height="20" fill="#ff0000" filter="url(#b)"/></svg>"##,
    );
    let sharp = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><rect x="20" y="0" width="20" height="20" fill="#ff0000"/></svg>"##,
    );
    // Rect spans x in [20, 40]. Just outside the edge:
    assert_eq!(
        pixel_at(&sharp, 41, 10).3,
        0,
        "control: no paint 4px past the edge"
    );
    let halo = pixel_at(&blurred, 41, 10);
    assert!(
        halo.3 > 25 && halo.0 > 20,
        "blurred halo must bleed past the edge, got {halo:?}"
    );
    assert_eq!(
        pixel_at(&blurred, 55, 10).3,
        0,
        "far field stays clean under blur"
    );
    let core = pixel_at(&blurred, 30, 10);
    assert!(
        core.0 > 200 && core.3 == 255,
        "rect core stays opaque red: {core:?}"
    );
}

/// F-034: luminance mask -- left half (white mask) paints red opaque,
/// right half (transparent mask) is masked away.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_mask_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="30" height="20"><rect width="30" height="20" fill="#ffffff"/></mask></defs><rect x="0" y="0" width="60" height="20" fill="#ff0000" mask="url(#m)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let inside = pixel_at(pixmap, 15, 10);
    assert!(
        inside.0 > 200 && inside.3 == 255,
        "inside white mask must paint opaque red, got {inside:?}"
    );
    let outside = pixel_at(pixmap, 45, 10);
    assert_eq!(
        outside.3, 0,
        "outside mask region must stay clear, got {outside:?}"
    );
}

/// Gradient stroke: the stroke outline is painted with the
/// gradient (tiny-skia pattern), so the left edge is red and the
/// right edge blue -- not a solid first-stop fallback.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_gradient_stroke_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><rect x="10" y="10" width="40" height="20" fill="none" stroke="url(#g)" stroke-width="4"/></svg>"##,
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
    let left = pixel_at(pixmap, 10, 20);
    assert!(
        left.0 > 180 && left.2 < 80,
        "left stroke is red end of gradient, got {left:?}"
    );
    let right = pixel_at(pixmap, 49, 20);
    assert!(
        right.2 > 180 && right.0 < 80,
        "right stroke is blue end of gradient, got {right:?}"
    );
    let interior = pixel_at(pixmap, 30, 20);
    assert_eq!(
        interior.3, 0,
        "fill none: interior stays clear, got {interior:?}"
    );
}

/// F-052: alpha mask -- the black half (alpha 255, luminance 0)
/// still paints, unlike a luminance mask.
#[test]
fn test_svg_alpha_mask_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><mask id="m" mask-type="alpha" maskUnits="userSpaceOnUse" x="0" y="0" width="60" height="20"><rect x="0" y="0" width="30" height="20" fill="#ffffff"/><rect x="30" y="0" width="30" height="20" fill="#000000"/></mask></defs><rect x="0" y="0" width="60" height="20" fill="#ff0000" mask="url(#m)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    for x in [15u32, 45u32] {
        let px = pixel_at(pixmap, x, 10);
        assert!(
            px.0 > 200 && px.3 == 255,
            "alpha mask must paint at x={x}: {px:?}"
        );
    }
}

/// F-033: multiply blend -- blue over yellow multiplies to black on the
/// right half; the left half keeps the yellow backdrop.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_mix_blend_multiply_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><rect x="0" y="0" width="60" height="20" fill="#ffff00"/><g mix-blend-mode="multiply"><rect x="30" y="0" width="30" height="20" fill="#0000ff"/></g></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let left = pixel_at(pixmap, 15, 10);
    assert!(
        left.0 > 200 && left.1 > 200,
        "backdrop stays yellow: {left:?}"
    );
    let right = pixel_at(pixmap, 45, 10);
    assert!(
        right.0 < 80 && right.1 < 80 && right.2 < 80,
        "blue multiply over yellow must be black, got {right:?}"
    );
}

/// F-032: an isolated opacity group composites once: the overlap of two
/// opaque rects under group opacity 0.5 lands at alpha ~128, NOT the
/// distributed 1-(1-0.5)^2 ~191.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_opacity_group_isolated_layer() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><g opacity="0.5"><rect x="0" y="0" width="30" height="20" fill="#ff0000"/><rect x="15" y="0" width="30" height="20" fill="#ff0000"/></g></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let single = pixel_at(pixmap, 7, 10);
    let overlap = pixel_at(pixmap, 22, 10);
    assert!(
        (126..=130).contains(&single.3),
        "single coverage alpha ~128, got {single:?}"
    );
    assert!(
        (126..=130).contains(&overlap.3),
        "isolated overlap alpha must also be ~128 (not distributed ~191), got {overlap:?}"
    );
    assert!(
        (120..=140).contains(&overlap.0),
        "overlap premultiplied red ~128: {overlap:?}"
    );
}

/// F-030: SVG text `y` is a baseline: the H glyph sits ON it (cap above,
/// nothing below except a pixel of AA), instead of hanging a full ascent
/// below it as before.
#[cfg(feature = "svg-text")]
#[test]
fn test_svg_text_baseline_placement() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40"><text x="10" y="20" font-size="16" fill="#ff0000">H</text></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 80.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(80, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let ink_rows: Vec<u32> = (0..40u32)
        .filter(|&y| (0..80u32).any(|x| pixel_at(pixmap, x, y).0 > 150))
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

/// F-087 (#11): SVG text rotation carries into glyphs -- a 90 deg
/// turn about the anchor paints ink below the baseline.
/// F-087 (#11): element scale multiplies the glyph size.
#[cfg(feature = "svg-text")]
#[test]
fn test_svg_text_rotation_and_scale() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let render = |svg: &str| {
        let doc = SvgDocument::parse(svg).unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 80.0, 60.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(80, 60).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().data().to_vec()
    };
    let ink_below = |data: &[u8]| {
        (24..60u32).any(|y| {
            (0..80u32).any(|x| {
                let i = ((y * 80 + x) * 4) as usize;
                data[i] > 150
            })
        })
    };
    let rotated = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 60"><text x="10" y="20" font-size="16" fill="#ff0000" transform="rotate(90 10 20)">H</text></svg>"##,
    );
    assert!(
        ink_below(&rotated),
        "rotated text must paint below the baseline"
    );
    let plain = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 60"><text x="10" y="20" font-size="16" fill="#ff0000">H</text></svg>"##,
    );
    assert!(
        !ink_below(&plain),
        "unrotated text stays above the baseline"
    );

    // scale(2) doubles glyph height: ink top sits ~22px above baseline 30.
    let scaled = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 60"><text x="5" y="15" font-size="16" fill="#ff0000" transform="scale(2)">H</text></svg>"##,
    );
    let top_row = (0..60u32)
        .find(|&y| {
            (0..80u32).any(|x| {
                let i = ((y * 80 + x) * 4) as usize;
                scaled[i] > 150
            })
        })
        .expect("scaled glyph paints");
    assert!(
        top_row < 10,
        "2x glyph reaches near the top, got row {top_row}"
    );
}

/// F-029: `vector-effect="non-scaling-stroke"` keeps the device-pixel
/// thickness at 3 under a 2x viewBox fit (scaling version doubles to 6).
#[test]
fn test_svg_non_scaling_stroke_thickness() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let thickness = |svg: &str| {
        let doc = SvgDocument::parse(svg).unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 80.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(80, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        (0..40u32)
            .filter(|&y| pixel_at(pixmap, 40, y).3 > 128 && pixel_at(pixmap, 40, y).0 < 80)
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
}

/// Translucent-background damage: the damaged region is zeroed
/// first so translucent content composites over transparent (like
/// a cleared full frame), not over stale pixels. Outside damage
/// keeps the previous frame.
#[test]
fn test_damage_translucent_background_zeroes_damage() {
    let translucent_blue = Color::rgba(0.0, 0.0, 1.0, 0.5);
    // Serial reference: cleared frame + same translucent fill.
    let mut serial = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut serial);
    serial.execute(&[RenderCommand::fill_rect(
        Rect::new(10.0, 10.0, 20.0, 20.0),
        translucent_blue,
    )]);
    RenderBackend::end_frame(&mut serial);
    let expected = pixel_at(serial.pixmap(), 15, 15);

    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    assert!(backend.begin_frame_damage_with_background(&[Rect::new(10.0, 10.0, 20.0, 20.0)], true,));
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(10.0, 10.0, 20.0, 20.0),
        translucent_blue,
    )]);
    RenderBackend::end_frame(&mut backend);
    assert_eq!(
        pixel_at(backend.pixmap(), 15, 15),
        expected,
        "translucent damage must composite over transparent, not stale red"
    );
    assert_eq!(
        pixel_at(backend.pixmap(), 50, 5),
        (255, 0, 0, 255),
        "outside damage keeps previous frame"
    );
}

/// Opaque-background damage keeps preserved pixels: translucent
/// content still blends over the previous frame inside damage
/// (the opaque backdrop fill covers it in real frames).
#[test]
fn test_damage_opaque_background_keeps_previous_pixels() {
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    assert!(
        backend.begin_frame_damage_with_background(&[Rect::new(10.0, 10.0, 20.0, 20.0)], false,)
    );
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(10.0, 10.0, 20.0, 20.0),
        Color::rgba(0.0, 0.0, 1.0, 0.5),
    )]);
    RenderBackend::end_frame(&mut backend);
    let (r, _g, b, a) = pixel_at(backend.pixmap(), 15, 15);
    assert_eq!(a, 255, "blend over opaque red stays opaque");
    assert!(
        r > 100 && b > 40,
        "expected blue-over-red blend, got r={r} b={b}"
    );
    assert_eq!(pixel_at(backend.pixmap(), 50, 5), (255, 0, 0, 255));
}

/// Damage culling fast path: a mask tile fully inside the damage
/// interior must still blit (the pure-damage clip is opaque there),
/// proven by the tile cache filling during the damage execute after
/// being cleared, with exact interior pixels.
#[test]
fn test_damage_tile_fast_path_inside_damage() {
    let bg = Color::rgba(0.08, 0.08, 0.10, 1.0);
    let a = Color::rgba(0.2, 0.7, 0.3, 1.0);
    let b = Color::rgba(0.9, 0.3, 0.1, 1.0);
    let tile_rect = Rect::new(100.0, 100.0, 48.0, 48.0);
    let frame = |color: Color| {
        vec![
            RenderCommand::fill_rect(Rect::new(0.0, 0.0, 256.0, 256.0), bg),
            RenderCommand::fill_rect_rounded(tile_rect, color, [8.0, 8.0, 8.0, 8.0]),
            RenderCommand::fill_rect_rounded(
                Rect::new(20.0, 20.0, 48.0, 48.0),
                a,
                [8.0, 8.0, 8.0, 8.0],
            ),
        ]
    };
    let mut backend = SoftwareBackend::new(256, 256).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&frame(a));
    RenderBackend::end_frame(&mut backend);

    backend.mask_tiles.clear();
    backend.mask_tile_order.clear();
    backend.mask_tile_bytes = 0;
    assert!(
        backend.begin_frame_damage_with_background(&[Rect::new(88.0, 88.0, 72.0, 72.0)], false,)
    );
    backend.execute(&frame(b));
    assert!(
        !backend.mask_tiles.is_empty(),
        "tile fully inside damage must use the mask-tile fast path"
    );
    RenderBackend::end_frame(&mut backend);
    let want_b = {
        let (r, g, bl, al) = b.to_rgba8();
        (r, g, bl, al)
    };
    let want_a = {
        let (r, g, bl, al) = a.to_rgba8();
        (r, g, bl, al)
    };
    assert_eq!(
        pixel_at(backend.pixmap(), 124, 124),
        want_b,
        "changed tile interior must repaint exactly"
    );
    assert_eq!(
        pixel_at(backend.pixmap(), 44, 44),
        want_a,
        "far tile outside damage must keep previous pixels"
    );
}

/// A user clip inside a damage frame must still clip tile candidates
/// (the pure-damage fast path turns off once SetClipPath runs).
#[test]
fn test_damage_user_clip_still_clips_tiles() {
    let bg = Color::rgba(0.08, 0.08, 0.10, 1.0);
    let a = Color::rgba(0.2, 0.7, 0.3, 1.0);
    let b = Color::rgba(0.9, 0.3, 0.1, 1.0);
    let tile_rect = Rect::new(100.0, 100.0, 48.0, 48.0);
    let mut backend = SoftwareBackend::new(256, 256).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 256.0, 256.0), bg),
        RenderCommand::fill_rect_rounded(tile_rect, a, [8.0, 8.0, 8.0, 8.0]),
    ]);
    RenderBackend::end_frame(&mut backend);

    let mut clip_path = bitras_core::geometry::Path2D::new();
    clip_path.add_rect(Rect::new(88.0, 88.0, 36.0, 72.0));
    assert!(
        backend.begin_frame_damage_with_background(&[Rect::new(88.0, 88.0, 72.0, 72.0)], false,)
    );
    backend.execute(&[
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 256.0, 256.0), bg),
        RenderCommand::SetClipPath {
            path: clip_path,
            rule: bitras_core::scene::ClipRule::NonZero,
            op: bitras_core::scene::ClipCombine::Intersect,
        },
        RenderCommand::fill_rect_rounded(tile_rect, b, [8.0, 8.0, 8.0, 8.0]),
    ]);
    RenderBackend::end_frame(&mut backend);
    let want_bg = {
        let (r, g, bl, al) = bg.to_rgba8();
        (r, g, bl, al)
    };
    let want_b = {
        let (r, g, bl, al) = b.to_rgba8();
        (r, g, bl, al)
    };
    assert_eq!(
        pixel_at(backend.pixmap(), 110, 124),
        want_b,
        "inside user clip must repaint"
    );
    // The opaque background fill runs before the user clip (as in a
    // serial full redraw), so outside the user clip but inside the
    // damage the result is the background, not the previous tile --
    // exactly what a full redraw of the same stream produces.
    assert_eq!(
        pixel_at(backend.pixmap(), 140, 124),
        want_bg,
        "outside user clip must match serial full-redraw (background)"
    );
}

/// Gradient fully inside pure damage must match the serial
/// unmasked result exactly at interior pixels (mask skipped).
#[test]
fn test_damage_gradient_interior_matches_serial() {
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, LinearGradient};
    let grad = Gradient::Linear(LinearGradient {
        spread: GradientSpread::Pad,
        interp: InterpSpace::Srgb,
        start: (100.0, 100.0),
        end: (148.0, 148.0),
        stops: vec![
            bitras_core::color::GradientStop {
                offset: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            },
            bitras_core::color::GradientStop {
                offset: 1.0,
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
            },
        ],
        dither: false,
    });
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 256.0, 256.0),
            Color::rgba(0.08, 0.08, 0.10, 1.0),
        ),
        RenderCommand::fill_gradient(Rect::new(100.0, 100.0, 48.0, 48.0), grad),
    ];
    let mut serial = SoftwareBackend::new(256, 256).unwrap();
    RenderBackend::begin_frame(&mut serial);
    serial.execute(&cmds);
    RenderBackend::end_frame(&mut serial);
    let expected = pixel_at(serial.pixmap(), 124, 124);

    let mut backend = SoftwareBackend::new(256, 256).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    assert!(
        backend.begin_frame_damage_with_background(&[Rect::new(88.0, 88.0, 72.0, 72.0)], false,)
    );
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    assert_eq!(
        pixel_at(backend.pixmap(), 124, 124),
        expected,
        "gradient interior under pure damage must match serial exactly"
    );
}

/// On-path text may paint above its declared bounds (ascenders
/// past the 0.5em pad): damage culling must never skip it, or the
/// glyph tops inside the damage would keep stale pixels.
#[test]
fn test_damage_on_path_text_never_culled() {
    use bitras_core::geometry::Path2D;
    let mut path = Path2D::new();
    path.move_to(20.0, 150.0);
    path.line_to(240.0, 150.0);
    let text_cmd = RenderCommand::DrawTextRunOnPath {
        text: "HHHH".to_string(),
        rect: Rect::new(20.0, 150.0, 220.0, 48.0),
        font: bitras_core::resources::handle::FontDescriptor::new("sans", 400, 0),
        font_size: 48.0,
        color: Color::rgba(0.95, 0.95, 0.95, 1.0),
        path,
        start_offset: 0.0,
        right_side: false,
    };
    let bg_fill = RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 256.0, 256.0),
        Color::rgba(0.08, 0.08, 0.10, 1.0),
    );
    let cmds = vec![bg_fill.clone(), text_cmd];
    // Serial reference: locate a bright glyph pixel in the ascender
    // band above the path (y < 128, inside the damage rect below).
    let mut serial = SoftwareBackend::new(256, 256).unwrap();
    RenderBackend::begin_frame(&mut serial);
    serial.execute(&cmds);
    RenderBackend::end_frame(&mut serial);
    let spx = serial.pixmap().data();
    let mut probe: Option<ProbePixel> = None;
    'outer: for y in 104..128u32 {
        for x in 20..240u32 {
            let i = ((y * 256 + x) * 4) as usize;
            if spx[i + 3] == 255 && spx[i] > 200 {
                probe = Some((x, y, (spx[i], spx[i + 1], spx[i + 2], spx[i + 3])));
                break 'outer;
            }
        }
    }
    let (x, y, want) = probe.expect("ascender pixel above path bounds");

    let mut backend = SoftwareBackend::new(256, 256).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[bg_fill]);
    RenderBackend::end_frame(&mut backend);
    assert!(
        backend.begin_frame_damage_with_background(&[Rect::new(16.0, 100.0, 224.0, 20.0)], false,)
    );
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    assert_eq!(
        pixel_at(backend.pixmap(), x, y),
        want,
        "on-path ascender inside damage must repaint (never culled)"
    );
}

/// F-028: a damage frame repaints only the damage rects over the
/// preserved pixmap, and a nested clip+reset inside the frame does not
/// leak painting outside the damage region.
#[test]
fn test_damage_frame_preserves_outside_and_restores_after_reset() {
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
    let green = Color::rgba(0.0, 1.0, 0.0, 1.0);
    let yellow = Color::rgba(1.0, 1.0, 0.0, 1.0);

    // Frame 1: full red.
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
        red,
    )]);
    RenderBackend::end_frame(&mut backend);

    // Frame 2: damage (10,10,20,20) only.
    assert!(
        backend.begin_frame_damage(&[Rect::new(10.0, 10.0, 20.0, 20.0)]),
        "software honors partial damage"
    );
    let mut clip_path = bitras_core::geometry::Path2D::new();
    clip_path.add_rect(Rect::new(40.0, 30.0, 10.0, 5.0));
    backend.execute(&[
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 60.0, 40.0), blue),
        RenderCommand::SetClipPath {
            path: clip_path,
            rule: bitras_core::scene::ClipRule::NonZero,
            op: bitras_core::scene::ClipCombine::Intersect,
        },
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 60.0, 40.0), green),
        RenderCommand::ResetClipPath,
        RenderCommand::fill_rect(Rect::new(50.0, 35.0, 5.0, 5.0), yellow),
    ]);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let inside = pixel_at(pixmap, 15, 15);
    assert!(
        inside.2 > 200 && inside.0 < 80,
        "damage rect must repaint blue, got {inside:?}"
    );
    let preserved = pixel_at(pixmap, 50, 5);
    assert!(
        preserved.0 > 200 && preserved.2 < 80,
        "outside damage must keep frame-1 red, got {preserved:?}"
    );
    let after_reset = pixel_at(pixmap, 52, 37);
    assert!(
        after_reset.0 > 200 && after_reset.1 < 80,
        "post-reset paint outside damage must stay clipped (red kept), got {after_reset:?}"
    );
    let green_zone = pixel_at(pixmap, 45, 32);
    assert!(
        green_zone.1 < 80,
        "nested clip outside damage must not paint green, got {green_zone:?}"
    );

    // Frame 3: a normal full frame clears the damage template again.
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
        green,
    )]);
    RenderBackend::end_frame(&mut backend);
    let px = pixel_at(backend.pixmap(), 50, 5);
    assert!(
        px.1 > 200,
        "full frame after damage must paint everywhere, got {px:?}"
    );
}

/// F-027: feColorMatrix invert filter turns the red rect cyan.
#[test]
fn test_svg_filter_color_matrix_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><defs><filter id="inv"><feColorMatrix type="matrix" values="-1 0 0 0 1, 0 -1 0 0 1, 0 0 -1 0 1, 0 0 0 1 0"/></filter></defs><rect x="5" y="5" width="30" height="10" fill="#ff0000" filter="url(#inv)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 40.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(40, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let px = pixel_at(backend.pixmap(), 20, 10);
    assert!(
        px.0 < 80 && px.1 > 180 && px.2 > 180,
        "inverted red must be cyan, got {px:?}"
    );
}

/// F-040: feComponentTransfer linear invert turns the red rect cyan.
#[test]
fn test_svg_filter_component_transfer_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><defs><filter id="inv"><feComponentTransfer><feFuncR type="linear" slope="-1" intercept="1"/><feFuncG type="linear" slope="-1" intercept="1"/><feFuncB type="linear" slope="-1" intercept="1"/></feComponentTransfer></filter></defs><rect x="5" y="5" width="30" height="10" fill="#ff0000" filter="url(#inv)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 40.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(40, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let px = pixel_at(backend.pixmap(), 20, 10);
    assert!(
        px.0 < 80 && px.1 > 180 && px.2 > 180,
        "inverted red must be cyan, got {px:?}"
    );
}

/// F-026: two absolute `<tspan>` lines paint on separate baselines.
#[cfg(feature = "svg-text")]
#[test]
fn test_svg_text_tspan_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 56"><text x="10" y="14" font-size="14" fill="#ff0000"><tspan x="10" y="14">HH</tspan><tspan x="10" y="42">HH</tspan></text></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 80.0, 56.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(80, 56).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let red_in_rows =
        |y0: u32, y1: u32| (y0..y1).any(|y| (0..80u32).any(|x| pixel_at(pixmap, x, y).0 > 150));
    assert!(
        red_in_rows(0, 30),
        "first tspan line must paint in the upper band"
    );
    assert!(
        red_in_rows(30, 56),
        "second tspan line must paint in the lower band"
    );
}

/// F-025: pattern fill tiles the red 10x10 sub-rect: tile origins paint,
/// the gaps between sub-rects stay clear.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_pattern_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><pattern id="p" width="20" height="20" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="#ff0000"/></pattern></defs><rect x="0" y="0" width="60" height="40" fill="url(#p)"/></svg>"##,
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
    for (x, y) in [(5, 5), (25, 5), (45, 25)] {
        let px = pixel_at(pixmap, x, y);
        assert!(
            px.0 > 200 && px.3 == 255,
            "tile sub-rect at ({x},{y}) must paint red, got {px:?}"
        );
    }
    let gap = pixel_at(pixmap, 15, 15);
    assert_eq!(gap.3, 0, "between sub-rects must stay clear, got {gap:?}");
}

/// F-024: marker-end paints the (parse-expanded) marker triangle at the
/// path end, oriented along the path, scaled by the stroke width.
#[test]
fn test_svg_marker_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 40"><defs><marker id="m" markerWidth="10" markerHeight="10" refX="0" refY="0" orient="auto"><path d="M0 -6 L12 0 L0 6 Z" fill="#ff0000"/></marker></defs><path d="M10 20 H60" stroke="#000000" stroke-width="2" fill="none" marker-end="url(#m)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 80.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(80, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let tip = pixel_at(pixmap, 70, 20);
    assert!(
        tip.0 > 200 && tip.2 < 80,
        "marker triangle must paint red past the line end, got {tip:?}"
    );
    let line = pixel_at(pixmap, 30, 20);
    assert!(
        line.0 < 80 && line.3 == 255,
        "the line itself stays black, got {line:?}"
    );
}

/// F-023: a decoded SVG `<image>` paints through DrawImage, fitted
/// (meet) inside its element rect; the letterbox corners stay clear.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_image_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let id = bitras_core::image_store::register_image(2, 2, [255u8, 0, 0, 255].repeat(4))
        .expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle::new(id);
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><image href="data:image/png;base64,AAAA" width="40" height="20"/></svg>"##,
    )
    .unwrap();
    doc.resolve_images(|_, _| Some(handle));

    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 40.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(40, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    bitras_core::image_store::unregister_image(id);

    let pixmap = backend.pixmap();
    // Fitted square occupies x in [10, 30], full height.
    let inside = pixel_at(pixmap, 20, 10);
    assert!(
        inside.0 > 200 && inside.3 == 255,
        "fitted image must paint red, got {inside:?}"
    );
    assert_eq!(
        pixel_at(pixmap, 2, 10).3,
        0,
        "left letterbox must stay clear"
    );
    assert_eq!(
        pixel_at(pixmap, 38, 10).3,
        0,
        "right letterbox must stay clear"
    );
}
