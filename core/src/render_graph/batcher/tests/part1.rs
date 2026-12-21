//! tests split part 1 (WP-19 pure move).

use super::*;

#[cfg(feature = "svg-gradient")]
#[test]
fn test_batch_svg_gradient_split_order() {
    use crate::scene::SvgNode;
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        document: std::sync::Arc::new(crate::svg::SvgDocument::parse(
            r#"<svg width="100" height="100" viewBox="0 0 100 100"><rect x="0" y="0" width="10" height="10" fill="green"/><rect x="20" y="0" width="10" height="10" fill="url(#g)"/><rect x="40" y="0" width="10" height="10" fill="red"/><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs></svg>"#,
        )
        .unwrap()),
        color: None,
        rotation: 0.0,
    }));
    let cmds = batcher.batch(&scene);
    let kinds: Vec<&str> = cmds
        .iter()
        .map(|c| match c {
            RenderCommand::DrawSvg { .. } => "svg",
            RenderCommand::SetClipPath { .. } => "clip",
            RenderCommand::FillGradient { .. } => "grad",
            RenderCommand::ResetClipPath => "reset",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        vec!["svg", "clip", "grad", "reset", "svg"],
        "z-order shells must interleave, got {kinds:?}"
    );
    match &cmds[2] {
        RenderCommand::FillGradient { rect, gradient, .. } => {
            assert_eq!((rect.x, rect.width), (20.0, 10.0));
            match gradient {
                crate::color::Gradient::Linear(l) => {
                    assert_eq!(l.stops.len(), 2);
                    assert_eq!((l.start, l.end), ((20.0, 0.0), (30.0, 0.0)));
                }
                _ => panic!("expected linear"),
            }
        }
        _ => panic!("expected FillGradient"),
    }
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_batch_svg_radial_gradient_scales_once() {
    // D5: the gradient geometry is mapped to screen space inside
    // `svg_split`, so a node scale must not be applied to the radius twice.
    use crate::scene::SvgNode;
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let scale2: [f32; 16] = [
        2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    scene.add(Node {
        transform: Some(scale2),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            document: std::sync::Arc::new(crate::svg::SvgDocument::parse(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100"><defs><radialGradient id="g" cx="0.5" cy="0.5" r="0.5"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#000000"/></radialGradient></defs><rect x="0" y="0" width="100" height="100" fill="url(#g)"/></svg>"##,
            )
            .unwrap()),
            color: None,
            rotation: 0.0,
        }),
    });
    let cmds = batcher.batch(&scene);
    let radial = cmds.iter().find_map(|c| match c {
        RenderCommand::FillGradient {
            gradient: crate::color::Gradient::Radial(r),
            ..
        } => Some(r.clone()),
        _ => None,
    });
    let radial = radial.expect("radial FillGradient");
    assert!(
        (radial.radius - 100.0).abs() < 0.01,
        "2x node scale must double the 50px radius exactly once, got {}",
        radial.radius
    );
}

// The rotation assertion only holds when the color-rotation feature feeds
// `svg_node.rotation` into the gradient splitter; without it the shells
// legitimately carry rotation 0.0.
#[cfg(all(feature = "svg-gradient", feature = "svg-color-rotation"))]
#[test]
fn test_batch_svg_split_shells_keep_rotation() {
    use crate::scene::SvgNode;
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        document: std::sync::Arc::new(crate::svg::SvgDocument::parse(
            r#"<svg width="100" height="100" viewBox="0 0 100 100"><rect x="0" y="0" width="10" height="10" fill="green"/><rect x="20" y="0" width="10" height="10" fill="url(#g)"/><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs></svg>"#,
        )
        .unwrap()),
        color: None,
        rotation: 1.0,
    }));
    let cmds = batcher.batch(&scene);
    let rotations: Vec<f32> = cmds
        .iter()
        .filter_map(|c| match c {
            RenderCommand::DrawSvg { rotation, .. } => Some(*rotation),
            _ => None,
        })
        .collect();
    assert_eq!(rotations.len(), 1);
    assert!(
        rotations.iter().all(|&r| r == 1.0),
        "every shell must carry the node rotation, got {rotations:?}"
    );
}

#[test]
fn test_batch_shadow_with_opacity() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 0.5,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 50.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: Some(crate::scene::Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                offset: (5.0, 5.0),
                blur_radius: 4.0,
                style: crate::scene::MaskStyle::Normal,
            }),
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 4, "layer bracket + shadow + fill: {cmds:?}");
    assert!(matches!(
        &cmds[0],
        RenderCommand::PushLayer { opacity: 0.5, .. }
    ));
    match &cmds[1] {
        RenderCommand::DrawShadow { rect, .. } => {
            assert_eq!(rect.x, 5.0);
            assert_eq!(rect.y, 5.0);
        }
        _ => panic!("expected DrawShadow"),
    }
    match &cmds[2] {
        RenderCommand::FillRect { color, .. } => {
            assert_eq!(color.a, 1.0, "fill alpha untouched; layer carries opacity");
        }
        _ => panic!("expected FillRect"),
    }
    assert!(matches!(&cmds[3], RenderCommand::PopLayer));
}

#[test]
fn test_batch_transform_on_text() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let tx: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 20.0, 30.0, 0.0, 1.0,
    ];
    scene.nodes.push(Node {
        transform: Some(tx),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Text(TextNode {
            rect: Rect::new(10.0, 10.0, 200.0, 30.0),
            text: "Hello".into(),
            font: FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::default(),
            ..TextNode::default()
        }),
    });
    let cmds = batcher.batch(&scene);
    // D5: the matrix is carried by PushTransform and the layout box stays
    // local, so translation no longer has to be baked into `rect`.
    assert_eq!(cmds.len(), 3);
    match &cmds[0] {
        RenderCommand::PushTransform { matrix } => assert_eq!(*matrix, tx),
        _ => panic!("expected PushTransform"),
    }
    match &cmds[1] {
        RenderCommand::DrawTextRun { rect, .. } => {
            assert_eq!(rect.x, 10.0);
            assert_eq!(rect.y, 10.0);
        }
        _ => panic!("expected DrawTextRun"),
    }
    assert!(matches!(cmds[2], RenderCommand::PopTransform));
}

#[test]
fn test_batch_rotated_text_keeps_matrix() {
    // D5: rotation must survive batching; reducing it to the AABB made
    // rotated labels render axis-aligned.
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let (sin, cos) = 0.5f32.sin_cos();
    let rotate: [f32; 16] = [
        cos, sin, 0.0, 0.0, -sin, cos, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 50.0, 60.0, 0.0, 1.0,
    ];
    scene.nodes.push(Node {
        transform: Some(rotate),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Text(TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "Rotated".into(),
            font: FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::default(),
            ..TextNode::default()
        }),
    });
    let cmds = batcher.batch(&scene);
    match &cmds[0] {
        RenderCommand::PushTransform { matrix } => assert_eq!(*matrix, rotate),
        _ => panic!("expected PushTransform carrying the rotation"),
    }
    let RenderCommand::DrawTextRun { rect, .. } = &cmds[1] else {
        panic!("expected DrawTextRun");
    };
    assert_eq!(
        *rect,
        Rect::new(0.0, 0.0, 100.0, 20.0),
        "layout box stays local"
    );
}

#[test]
fn test_batch_opacity_on_border_color() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 0.5,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 50.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 2.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 1.0, 1.0, 1.0)),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(
        cmds.len(),
        4,
        "layer bracket + FillRect + StrokeRect: {cmds:?}"
    );
    assert!(matches!(
        &cmds[0],
        RenderCommand::PushLayer { opacity: 0.5, .. }
    ));
    match &cmds[2] {
        RenderCommand::StrokeRect { color, .. } => {
            assert_eq!(
                color.a, 1.0,
                "border alpha untouched; layer carries opacity"
            );
        }
        _ => panic!("expected StrokeRect"),
    }
    assert!(matches!(&cmds[3], RenderCommand::PopLayer));
}

#[test]
fn test_batch_opacity_on_text_color() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 0.25,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Text(TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "Faded".into(),
            font: FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::Rtl,
            ..TextNode::default()
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 3, "layer bracket + text run: {cmds:?}");
    assert!(matches!(
        &cmds[0],
        RenderCommand::PushLayer { opacity: 0.25, .. }
    ));
    match &cmds[1] {
        RenderCommand::DrawTextRun {
            color, direction, ..
        } => {
            assert_eq!(color.a, 1.0, "text alpha untouched; layer carries opacity");
            assert_eq!(
                *direction,
                TextDirection::Rtl,
                "direction should be threaded"
            );
        }
        _ => panic!("expected DrawTextRun"),
    }
    assert!(matches!(&cmds[2], RenderCommand::PopLayer));
}

#[test]
fn test_batch_preserves_text_layout_fields() {
    // D3: wrapping, line height and per-span fonts must survive batching;
    // before the fix DrawTextRun had nowhere to carry them and the text
    // always collapsed to one unwrapped run.
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Text(TextNode {
            rect: Rect::new(0.0, 0.0, 120.0, 80.0),
            text: "Hello world".into(),
            font: FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::Auto,
            line_height: Some(24.0),
            wrapping: crate::scene::TextWrap::Word,
            letter_spacing: 2.5,
            ellipsize: crate::scene::EllipsizeMode::Off,
            embolden: false,
            hinting: Default::default(),
            pattern_fill: Default::default(),
            sdf: false,
            gradient_fill: None,
            shadow: None,
            outline: None,
            spans: vec![
                crate::scene::TextSpan {
                    text: "Hello ".into(),
                    font: FontDescriptor::new("sans", 400, 0),
                    ..Default::default()
                },
                crate::scene::TextSpan {
                    text: "world".into(),
                    font: FontDescriptor::new("mono", 700, 1),
                    ..Default::default()
                },
            ],
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::DrawTextRun {
            line_height,
            wrapping,
            letter_spacing,
            spans,
            ..
        } => {
            assert_eq!(*letter_spacing, 2.5, "letter spacing threads");
            assert_eq!(*line_height, Some(24.0), "line height thread");
            assert_eq!(
                *wrapping,
                crate::scene::TextWrap::Word,
                "wrap policy thread"
            );
            assert_eq!(spans.len(), 2, "spans thread");
            assert_eq!(spans[1].text, "world");
            assert_eq!(spans[1].font.family, "mono");
            assert_eq!(spans[1].font.weight, 700);
            assert_eq!(spans[1].font.style, 1);
        }
        _ => panic!("expected DrawTextRun"),
    }
}

#[test]
fn test_batch_text_shadow_emits_offset_run_first() {
    // F-045: a text shadow emits an offset shadow-colored run before
    // the main run; span colors are overridden by the shadow color.
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Text(TextNode {
            rect: Rect::new(0.0, 0.0, 120.0, 40.0),
            text: "Hi".into(),
            font: FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::Auto,
            line_height: None,
            wrapping: crate::scene::TextWrap::None,
            letter_spacing: 0.0,
            ellipsize: crate::scene::EllipsizeMode::Off,
            embolden: false,
            hinting: Default::default(),
            pattern_fill: Default::default(),
            sdf: false,
            gradient_fill: None,
            shadow: Some(crate::scene::TextShadow {
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                offset: (3.0, 2.0),
            }),
            outline: Some(crate::scene::TextOutline {
                color: Color::rgba(0.0, 1.0, 0.0, 1.0),
                width: 2.0,
            }),
            spans: vec![crate::scene::TextSpan {
                text: "Hi".into(),
                font: FontDescriptor::new("sans", 400, 0),
                color: Some(Color::rgba(0.0, 1.0, 0.0, 1.0)),
                ..Default::default()
            }],
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 10, "shadow + 8 outline stamps + main run");
    match &cmds[0] {
        RenderCommand::DrawTextRun {
            rect, color, spans, ..
        } => {
            assert_eq!(
                *rect,
                Rect::new(3.0, 2.0, 120.0, 40.0),
                "shadow rect offset"
            );
            assert_eq!(*color, Color::rgba(0.0, 0.0, 1.0, 1.0), "shadow color");
            assert_eq!(
                spans[0].color,
                Some(Color::rgba(0.0, 0.0, 1.0, 1.0)),
                "span colors overridden by shadow"
            );
        }
        c => panic!("expected shadow DrawTextRun, got {c:?}"),
    }
    // Outline stamps sit between shadow and main: first stamp is
    // the (+width, 0) offset in the outline color.
    match &cmds[1] {
        RenderCommand::DrawTextRun { rect, color, .. } => {
            assert_eq!(
                *rect,
                Rect::new(2.0, 0.0, 120.0, 40.0),
                "outline stamp offset"
            );
            assert_eq!(*color, Color::rgba(0.0, 1.0, 0.0, 1.0), "outline color");
        }
        c => panic!("expected outline DrawTextRun, got {c:?}"),
    }
    match &cmds[9] {
        RenderCommand::DrawTextRun { rect, color, .. } => {
            assert_eq!(
                *rect,
                Rect::new(0.0, 0.0, 120.0, 40.0),
                "main rect unshifted"
            );
            assert_eq!(*color, Color::rgba(1.0, 0.0, 0.0, 1.0));
        }
        c => panic!("expected main DrawTextRun, got {c:?}"),
    }
}

#[test]
fn test_batch_path_fill_and_stroke() {
    use crate::geometry::Path2D;

    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(50.0, 0.0)
        .line_to(50.0, 50.0)
        .close();

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::path(crate::scene::PathNode::fill(
        path.clone(),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )));
    scene.add(Node::path(crate::scene::PathNode::stroke(
        path,
        Color::rgba(0.0, 1.0, 0.0, 1.0),
        2.0,
    )));

    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 2);
    match &cmds[0] {
        RenderCommand::FillPath { color, .. } => assert_eq!(color.g, 0.0),
        c => panic!("expected FillPath, got {c:?}"),
    }
    match &cmds[1] {
        RenderCommand::StrokePath { stroke, .. } => {
            assert_eq!(stroke.color.g, 1.0);
            assert_eq!(stroke.width, 2.0);
        }
        c => panic!("expected StrokePath, got {c:?}"),
    }
}

#[test]
fn test_batch_path_transform_applied() {
    use crate::geometry::Path2D;

    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).line_to(10.0, 0.0);

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node {
        transform: Some([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 100.0, 200.0, 0.0, 1.0,
        ]),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Path(crate::scene::PathNode::fill(
            path,
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        )),
    });

    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::FillPath { path, .. } => {
            let cmds = &path.commands;
            assert!(matches!(
                cmds[0],
                crate::geometry::PathCommand::MoveTo(100.0, 200.0)
            ));
            assert!(matches!(
                cmds[1],
                crate::geometry::PathCommand::LineTo(110.0, 200.0)
            ));
        }
        c => panic!("expected FillPath, got {c:?}"),
    }
}

#[test]
fn test_batch_stroke_nonscaling_under_transform() {
    // F-125 (#72): a scaling stroke's width/dash follow the node
    // transform's average scale; non-scaling strokes stay in
    // device pixels.
    use crate::geometry::{DashPattern, Path2D};

    let width_for = |non_scaling: bool| -> (f32, Vec<f32>) {
        let mut path = Path2D::new();
        path.move_to(0.0, 0.0).line_to(10.0, 0.0);
        let mut stroke = crate::scene::PathStroke::solid(Color::rgba(0.0, 0.0, 0.0, 1.0), 3.0);
        stroke.dash = DashPattern::new(&[4.0, 2.0], 0.0);
        stroke.non_scaling_stroke = non_scaling;
        let mut batcher = Batcher::new();
        let mut scene = Scene::new();
        scene.add(Node {
            // Uniform scale 2.
            transform: Some([
                2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ]),
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Path(crate::scene::PathNode {
                path,
                fill: None,
                stroke: Some(stroke),
                fill_rule: crate::scene::ClipRule::NonZero,
            }),
        });
        let cmds = batcher.batch(&scene);
        match &cmds[0] {
            RenderCommand::StrokePath { stroke, .. } => (
                stroke.width,
                stroke
                    .dash
                    .as_ref()
                    .map(|d| d.segments().to_vec())
                    .unwrap_or_default(),
            ),
            other => panic!("expected StrokePath, got {other:?}"),
        }
    };
    assert_eq!(
        width_for(false),
        (6.0, vec![8.0, 4.0]),
        "scaling stroke follows transform"
    );
    assert_eq!(
        width_for(true),
        (3.0, vec![4.0, 2.0]),
        "non-scaling stroke stays device px"
    );
}

#[test]
fn test_batch_path_both_fill_stroke_single_node() {
    use crate::geometry::Path2D;

    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(30.0, 0.0)
        .line_to(30.0, 30.0)
        .close();

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::path(crate::scene::PathNode {
        path,
        fill: Some(crate::scene::Fill::Color(Color::rgba(1.0, 0.0, 0.0, 0.5))),
        stroke: Some(crate::scene::PathStroke::solid(
            Color::rgba(0.0, 0.0, 1.0, 1.0),
            1.5,
        )),
        fill_rule: crate::scene::ClipRule::NonZero,
    }));

    let cmds = batcher.batch(&scene);
    assert_eq!(
        cmds.len(),
        2,
        "one node with fill+stroke emits two commands"
    );
    assert!(matches!(&cmds[0], RenderCommand::FillPath { .. }));
    assert!(matches!(&cmds[1], RenderCommand::StrokePath { .. }));
    match &cmds[0] {
        RenderCommand::FillPath { color, .. } => assert_eq!(color.a, 0.5),
        _ => unreachable!(),
    }
}

#[test]
fn test_batch_partial_clip_keeps_image_destination_rect() {
    use crate::geometry::Rect;
    use crate::resources::handle::ImageHandle;
    use crate::scene::{ImageNode, Node, NodeKind};

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node {
        transform: None,
        opacity: 1.0,
        clip: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Image(ImageNode {
            rect: Rect::new(0.0, 0.0, 200.0, 100.0),
            handle: ImageHandle::new(7),
            ..Default::default()
        }),
    });

    let cmds = batcher.batch(&scene);
    let rect = cmds
        .iter()
        .find_map(|c| match c {
            RenderCommand::DrawImage { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("image command");
    // Cropping must not shrink the destination (that would squash the
    // pixels); the full destination is masked instead.
    assert_eq!((rect.width, rect.height), (200.0, 100.0));
    assert_eq!(
        cmds.iter()
            .filter(|c| matches!(c, RenderCommand::SetClipPath { .. }))
            .count(),
        1
    );
    assert_eq!(
        cmds.iter()
            .filter(|c| matches!(c, RenderCommand::ResetClipPath))
            .count(),
        1
    );
}

#[test]
fn test_batch_partial_clip_keeps_svg_destination_rect() {
    use crate::geometry::Rect;
    use crate::scene::{Node, NodeKind, SvgNode};
    use crate::svg::SvgDocument;

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node {
        transform: None,
        opacity: 1.0,
        clip: Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 200.0, 100.0),
            document: std::sync::Arc::new(SvgDocument::new()),
            color: None,
            rotation: 0.0,
        }),
    });

    let cmds = batcher.batch(&scene);
    let rect = cmds
        .iter()
        .find_map(|c| match c {
            RenderCommand::DrawSvg { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("svg command");
    // Shrinking the destination would rescale the document; a crop keeps it.
    assert_eq!((rect.width, rect.height), (200.0, 100.0));
    assert_eq!(
        cmds.iter()
            .filter(|c| matches!(c, RenderCommand::SetClipPath { .. }))
            .count(),
        1
    );
    assert_eq!(
        cmds.iter()
            .filter(|c| matches!(c, RenderCommand::ResetClipPath))
            .count(),
        1
    );
}

#[test]
fn test_batch_path_honours_partial_clip_as_mask() {
    use crate::geometry::{Path2D, Rect};
    use crate::scene::{Node, NodeKind, PathNode};

    let mut path = Path2D::new();
    path.add_rect(Rect::new(0.0, 0.0, 100.0, 100.0));
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node {
        transform: None,
        opacity: 1.0,
        clip: Some(Rect::new(0.0, 0.0, 50.0, 100.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Path(PathNode::fill(path, Color::rgba(1.0, 0.0, 0.0, 1.0))),
    });

    let cmds = batcher.batch(&scene);
    let fill = cmds
        .iter()
        .find_map(|c| match c {
            RenderCommand::FillPath { path, .. } => Some(path.clone()),
            _ => None,
        })
        .expect("fill command");
    // The geometry must stay whole; the clip crops it.
    let bb = fill.bounding_box().expect("path bounds");
    assert_eq!((bb.width, bb.height), (100.0, 100.0));
    assert_eq!(
        cmds.iter()
            .filter(|c| matches!(c, RenderCommand::SetClipPath { .. }))
            .count(),
        1
    );
    assert_eq!(
        cmds.iter()
            .filter(|c| matches!(c, RenderCommand::ResetClipPath))
            .count(),
        1
    );
}

#[test]
fn test_batch_path_fully_outside_clip_is_culled() {
    use crate::geometry::{Path2D, Rect};
    use crate::scene::{Node, NodeKind, PathNode};

    let mut path = Path2D::new();
    path.add_rect(Rect::new(0.0, 0.0, 10.0, 10.0));
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node {
        transform: None,
        opacity: 1.0,
        clip: Some(Rect::new(100.0, 100.0, 10.0, 10.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Path(PathNode::fill(path, Color::rgba(1.0, 0.0, 0.0, 1.0))),
    });

    assert!(batcher.batch(&scene).is_empty());
}

#[test]
fn test_batch_shadow_respects_opacity_and_partial_clip() {
    use crate::geometry::Rect;
    use crate::scene::{Material, Node, NodeKind, RectNode, Shadow};

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node {
        transform: None,
        opacity: 0.5,
        clip: Some(Rect::new(0.0, 0.0, 50.0, 100.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 1.0, 1.0, 1.0)),
            shadow: Some(Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.8),
                offset: (10.0, 10.0),
                blur_radius: 0.0,
                style: crate::scene::MaskStyle::Normal,
            }),
        }),
    });

    let cmds = batcher.batch(&scene);
    let (rect, shadow) = cmds
        .iter()
        .find_map(|c| match c {
            RenderCommand::DrawShadow { rect, shadow } => Some((*rect, shadow.clone())),
            _ => None,
        })
        .expect("shadow command");
    // B3#9: shadow is drawn from the unclipped rect under a clip
    // mask (not hard-intersected, which sliced the blur field).
    assert_eq!(rect, Rect::new(10.0, 10.0, 100.0, 100.0));
    let shadow_at = cmds
        .iter()
        .position(|c| matches!(c, RenderCommand::DrawShadow { .. }))
        .expect("shadow index");
    assert!(
        cmds[..shadow_at]
            .iter()
            .any(|c| matches!(c, RenderCommand::SetClipPath { .. })),
        "clip mask must precede the shadow"
    );
    assert!(
        (shadow.color.a - 0.8).abs() < 1e-6,
        "shadow alpha untouched; the layer bracket carries node opacity, got {}",
        shadow.color.a
    );
}

#[test]
fn test_batch_shadow_outside_clip_is_dropped() {
    use crate::geometry::Rect;
    use crate::scene::{Material, Node, NodeKind, RectNode, Shadow};

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node {
        transform: None,
        opacity: 1.0,
        clip: Some(Rect::new(0.0, 0.0, 50.0, 100.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 1.0, 1.0, 1.0)),
            shadow: Some(Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.8),
                offset: (100.0, 0.0),
                blur_radius: 0.0,
                style: crate::scene::MaskStyle::Normal,
            }),
        }),
    });

    let cmds = batcher.batch(&scene);
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, RenderCommand::DrawShadow { .. })),
        "a shadow fully outside the clip must not be emitted"
    );
}

fn path_test_gradient() -> Gradient {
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
    Gradient::Linear(LinearGradient {
        spread: crate::color::GradientSpread::Pad,
        interp: crate::color::InterpSpace::Srgb,
        start: (10.0, 40.0),
        end: (90.0, 40.0),
        stops,
        dither: false,
    })
}

fn gradient_path_node() -> crate::scene::PathNode {
    use crate::geometry::Path2D;
    let mut path = Path2D::new();
    path.add_rect(Rect::new(10.0, 20.0, 80.0, 40.0));
    crate::scene::PathNode {
        path,
        fill: Some(Fill::Gradient(path_test_gradient())),
        stroke: None,
        fill_rule: crate::scene::ClipRule::NonZero,
    }
}

#[test]
fn test_batch_path_gradient_no_transform() {
    use crate::scene::Node;

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::path(gradient_path_node()));

    let cmds = batcher.batch(&scene);
    assert_eq!(
        cmds.len(),
        3,
        "gradient fill emits SetClipPath + FillGradient + ResetClipPath: {cmds:?}"
    );
    assert!(matches!(
        &cmds[0],
        RenderCommand::SetClipPath {
            rule: crate::scene::ClipRule::NonZero,
            ..
        }
    ));
    let RenderCommand::FillGradient {
        rect,
        border_radius,
        ..
    } = &cmds[1]
    else {
        panic!("expected FillGradient, got {:?}", cmds[1]);
    };
    assert_eq!(*rect, Rect::new(10.0, 20.0, 80.0, 40.0));
    assert_eq!(*border_radius, [0.0; 4]);
    assert!(matches!(&cmds[2], RenderCommand::ResetClipPath));
}

#[test]
fn test_batch_path_gradient_restores_outer_clip_path() {
    use crate::geometry::Path2D as P2;
    use crate::scene::{ClipPath, ClipRule, Node, PathNode};

    let mut outer = P2::new();
    outer.add_rect(Rect::new(0.0, 0.0, 200.0, 200.0));

    let path_node = gradient_path_node();
    let mut node = Node::path(PathNode {
        stroke: Some(crate::scene::PathStroke::solid(
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            2.0,
        )),
        ..path_node
    });
    node.clip_path = Some(ClipPath {
        path: outer.clone(),
        rule: ClipRule::NonZero,
    });

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(node);

    let cmds = batcher.batch(&scene);
    let kinds: Vec<&str> = cmds
        .iter()
        .map(|c| match c {
            RenderCommand::SetClipPath { .. } => "set",
            RenderCommand::FillGradient { .. } => "fill",
            RenderCommand::ResetClipPath => "reset",
            RenderCommand::StrokePath { .. } => "stroke",
            other => panic!("unexpected command {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        ["set", "set", "fill", "reset", "set", "stroke", "reset"],
        "outer clip is re-established before the stroke, then torn down at node end"
    );
    // The restored clip carries the outer path again.
    let RenderCommand::SetClipPath { path, .. } = &cmds[4] else {
        unreachable!()
    };
    assert_eq!(path.bounding_box(), outer.bounding_box());
}

#[test]
fn test_batch_path_gradient_partial_rect_clip_restored() {
    use crate::scene::{Node, PathNode};

    let path_node = gradient_path_node();
    let mut node = Node::path(PathNode {
        stroke: Some(crate::scene::PathStroke::solid(
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            2.0,
        )),
        ..path_node
    });
    // Partial overlap forces the clip-as-mask path.
    node.clip = Some(Rect::new(0.0, 0.0, 50.0, 100.0));

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(node);

    let cmds = batcher.batch(&scene);
    let kinds: Vec<&str> = cmds
        .iter()
        .map(|c| match c {
            RenderCommand::SetClipPath { .. } => "set",
            RenderCommand::FillGradient { .. } => "fill",
            RenderCommand::ResetClipPath => "reset",
            RenderCommand::StrokePath { .. } => "stroke",
            other => panic!("unexpected command {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        ["set", "set", "fill", "reset", "set", "stroke", "reset"],
        "the rect clip must come back after the path clip is dropped"
    );
    let RenderCommand::SetClipPath { path, .. } = &cmds[4] else {
        unreachable!()
    };
    assert_eq!(path.bounding_box(), Some(Rect::new(0.0, 0.0, 50.0, 100.0)));
}

#[test]
fn test_batch_nested_clip_paths_restore_full_stack() {
    use crate::geometry::Path2D;
    use crate::scene::{ClipPath, ClipRule, Node, PathNode};

    let make_clip = |r: Rect| -> ClipPath {
        let mut p = Path2D::new();
        p.add_rect(r);
        ClipPath {
            path: p,
            rule: ClipRule::NonZero,
        }
    };
    let clip_a = make_clip(Rect::new(0.0, 0.0, 100.0, 100.0));
    let clip_b = make_clip(Rect::new(10.0, 10.0, 80.0, 80.0));
    let clip_c = make_clip(Rect::new(20.0, 20.0, 60.0, 60.0));

    let mut leaf = Node::path(PathNode {
        stroke: Some(crate::scene::PathStroke::solid(
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            2.0,
        )),
        ..gradient_path_node()
    });
    leaf.clip_path = Some(clip_c);
    let mut mid = Node::group(vec![leaf]);
    mid.clip_path = Some(clip_b);
    let mut outer = Node::group(vec![mid]);
    outer.clip_path = Some(clip_a);

    let mut scene = Scene::new();
    scene.add(outer);
    let cmds = Batcher.batch(&scene);
    let kinds: Vec<&str> = cmds
        .iter()
        .map(|c| match c {
            RenderCommand::SetClipPath { .. } => "set",
            RenderCommand::FillGradient { .. } => "fill",
            RenderCommand::StrokePath { .. } => "stroke",
            RenderCommand::ResetClipPath => "reset",
            other => panic!("unexpected command {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "set", "set", "set", "set", "fill", "reset", "set", "set", "set", "stroke", "reset",
            "set", "set", "reset", "set", "reset",
        ],
        "every reset must replay all ancestor clip levels"
    );
    let clip_sizes: Vec<(f32, f32)> = cmds
        .iter()
        .filter_map(|c| match c {
            RenderCommand::SetClipPath { path, .. } => {
                path.bounding_box().map(|bb| (bb.width, bb.height))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        clip_sizes,
        vec![
            (100.0, 100.0),
            (80.0, 80.0),
            (60.0, 60.0),
            (80.0, 40.0),
            // After the fill's reset: A, B and C all come back.
            (100.0, 100.0),
            (80.0, 80.0),
            (60.0, 60.0),
            // After the leaf ends, its clip is gone but A+B remain.
            (100.0, 100.0),
            (80.0, 80.0),
            // After the middle group ends, A remains.
            (100.0, 100.0),
        ],
        "full clip stack restored in order after each reset"
    );
}

#[test]
fn test_batch_nested_clip_skip_restores_ancestor_stack() {
    use crate::geometry::Path2D;
    use crate::scene::{ClipPath, ClipRule, Node, RectNode};

    let make_clip = |r: Rect| -> ClipPath {
        let mut p = Path2D::new();
        p.add_rect(r);
        ClipPath {
            path: p,
            rule: ClipRule::NonZero,
        }
    };
    let rect_node = |x: f32, color: Color| {
        Node::rect(RectNode {
            rect: Rect::new(x, x, 20.0, 20.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(color),
            shadow: None,
        })
    };
    // Leaf is fully outside its own rect clip, so its draw is skipped
    // after its clip was emitted; the skip must restore A+B, not just B.
    let mut skipped = rect_node(200.0, Color::rgba(1.0, 0.0, 0.0, 1.0));
    skipped.clip = Some(Rect::new(0.0, 0.0, 100.0, 100.0));
    skipped.clip_path = Some(make_clip(Rect::new(20.0, 20.0, 60.0, 60.0)));
    let sibling = rect_node(10.0, Color::rgba(0.0, 0.0, 1.0, 1.0));
    let mut mid = Node::group(vec![skipped, sibling]);
    mid.clip_path = Some(make_clip(Rect::new(10.0, 10.0, 80.0, 80.0)));
    let mut outer = Node::group(vec![mid]);
    outer.clip_path = Some(make_clip(Rect::new(0.0, 0.0, 100.0, 100.0)));

    let mut scene = Scene::new();
    scene.add(outer);
    let cmds = Batcher.batch(&scene);
    let kinds: Vec<&str> = cmds
        .iter()
        .map(|c| match c {
            RenderCommand::SetClipPath { .. } => "set",
            RenderCommand::ResetClipPath => "reset",
            RenderCommand::FillRect { .. } => "fill",
            other => panic!("unexpected command {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        ["set", "set", "set", "reset", "set", "set", "fill", "reset", "set", "reset"],
        "the skip must restore both ancestor clips before the sibling"
    );
    let widths: Vec<f32> = cmds
        .iter()
        .filter_map(|c| match c {
            RenderCommand::SetClipPath { path, .. } => path.bounding_box().map(|bb| bb.width),
            _ => None,
        })
        .collect();
    assert_eq!(widths, vec![100.0, 80.0, 60.0, 100.0, 80.0, 100.0]);
}

#[test]
fn test_batch_path_gradient_translate_stays_axis_aligned() {
    use crate::scene::Node;

    let translate: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        10.0, 20.0, 0.0, 1.0,
    ];
    let mut node = Node::path(gradient_path_node());
    node.transform = Some(translate);

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(node);

    let cmds = batcher.batch(&scene);
    let fill = cmds.iter().find_map(|c| match c {
        RenderCommand::FillGradient { rect, gradient, .. } => Some((*rect, gradient.clone())),
        _ => None,
    });
    let (rect, gradient) = fill.expect("translated gradient stays rect-based");
    assert_eq!(rect, Rect::new(20.0, 40.0, 80.0, 40.0));
    let Gradient::Linear(l) = gradient else {
        panic!("expected linear gradient");
    };
    assert_eq!(l.start, (20.0, 60.0));
    assert_eq!(l.end, (100.0, 60.0));
}

#[test]
fn test_batch_path_gradient_rotation_carries_transform() {
    use crate::scene::Node;

    let (s, c) = (45.0f32).to_radians().sin_cos();
    let (cx, cy) = (50.0f32, 40.0f32);
    let rotate: [f32; 16] = [
        c,
        s,
        0.0,
        0.0, //
        -s,
        c,
        0.0,
        0.0, //
        0.0,
        0.0,
        1.0,
        0.0, //
        cx - c * cx + s * cy,
        cy - s * cx - c * cy,
        0.0,
        1.0,
    ];
    let mut node = Node::path(gradient_path_node());
    node.transform = Some(rotate);

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(node);

    let cmds = batcher.batch(&scene);
    let hit = cmds.iter().find_map(|c| match c {
        RenderCommand::FillGradientTransformed {
            rect, transform, ..
        } => Some((*rect, *transform)),
        _ => None,
    });
    let (rect, transform) = hit.expect("rotated gradient must carry the node transform");
    // Local (pre-transform) bounding box, not the rotated AABB.
    assert_eq!(rect, Rect::new(10.0, 20.0, 80.0, 40.0));
    assert_eq!(transform, rotate);
}

#[test]
fn test_batch_path_gradient_opacity_uses_layer() {
    use crate::scene::Node;

    let mut node = Node::path(gradient_path_node());
    node.opacity = 0.5;

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(node);

    let cmds = batcher.batch(&scene);
    let gradient = cmds
        .iter()
        .find_map(|c| match c {
            RenderCommand::FillGradient { gradient, .. } => Some(gradient.clone()),
            _ => None,
        })
        .expect("expected FillGradient");
    let Gradient::Linear(l) = gradient else {
        panic!("expected linear gradient");
    };
    for stop in l.stops.iter() {
        assert_eq!(
            stop.color.a, 1.0,
            "stop alpha untouched; layer carries opacity"
        );
    }
    assert!(cmds
        .iter()
        .any(|c| matches!(c, RenderCommand::PushLayer { opacity: 0.5, .. })));
}

#[test]
fn test_batch_path_gradient_evenodd_rule_forwarded() {
    use crate::scene::{ClipRule, Node};

    let mut path_node = gradient_path_node();
    path_node.fill_rule = ClipRule::EvenOdd;

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::path(path_node));

    let cmds = batcher.batch(&scene);
    let RenderCommand::SetClipPath { rule, .. } = &cmds[0] else {
        panic!("expected SetClipPath, got {:?}", cmds[0]);
    };
    assert_eq!(*rule, ClipRule::EvenOdd);
}

#[test]
fn test_batch_path_stroke_style_flows_through() {
    use crate::geometry::{DashPattern, Path2D, StrokeCap, StrokeJoin};
    use crate::scene::{Node, PathNode, PathStroke};

    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).line_to(10.0, 0.0);
    let node = PathNode::stroke_styled(
        path,
        PathStroke {
            gradient: None,
            color: Color::rgba(0.0, 1.0, 0.0, 1.0),
            width: 2.0,
            cap_start: StrokeCap::Round,
            cap_end: StrokeCap::Round,
            join: StrokeJoin::Bevel,
            miter_limit: crate::scene::DEFAULT_MITER_LIMIT,
            dash: DashPattern::new(&[3.0, 1.0], 0.5),
            non_scaling_stroke: false,
        },
    );

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::path(node));

    let cmds = batcher.batch(&scene);
    match &cmds[0] {
        RenderCommand::StrokePath { stroke, .. } => {
            assert_eq!(stroke.cap_start, StrokeCap::Round);
            assert_eq!(stroke.cap_end, StrokeCap::Round);
            assert_eq!(stroke.join, StrokeJoin::Bevel);
            let dash = stroke.dash.as_ref().expect("dash survives batching");
            assert_eq!(dash.segments(), &[3.0, 1.0]);
            assert_eq!(dash.offset(), 0.5);
        }
        other => panic!("expected StrokePath, got {other:?}"),
    }
}

/// F-226 (eval D-12): a projective node transform must reach the
/// backends as PushTransform (GPU warp), not collapse to the AABB.
#[test]
fn test_batch_perspective_text_pushes_transform() {
    use crate::scene::{Node, TextNode};

    let mut m = [0.0f32; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[7] = 0.02;
    m[15] = 0.4;
    let node = Node {
        transform: Some(m),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: crate::scene::NodeKind::Text(TextNode {
            rect: crate::geometry::Rect::new(10.0, 20.0, 80.0, 12.0),
            text: "iiii".into(),
            ..Default::default()
        }),
    };
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(node);
    let cmds = batcher.batch(&scene);
    let push = cmds.iter().find_map(|c| match c {
        RenderCommand::PushTransform { matrix } => Some(*matrix),
        _ => None,
    });
    let push = push.expect("perspective transform must push, not collapse to AABB");
    assert!(
        (push[7] - 0.02).abs() < 1e-6,
        "projective row preserved: {push:?}"
    );
}

/// F-238 (eval D-31): the recording pass fills PushLayer bounds
/// from the layer's emitted paint (padded by blur support + AA).
#[test]
fn test_batch_push_layer_rect_bounds_content() {
    use crate::scene::{Node, RectNode};

    let mut node = Node::rect(RectNode {
        rect: crate::geometry::Rect::new(100.0, 50.0, 40.0, 30.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        material: crate::scene::Material::Solid,
        fill: crate::scene::Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        shadow: None,
    });
    node.opacity = 0.5;
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(node);
    let cmds = batcher.batch(&scene);
    let rect = cmds.iter().find_map(|c| match c {
        RenderCommand::PushLayer { rect, .. } => *rect,
        _ => None,
    });
    let rect = rect.expect("layer bounds recorded");
    assert!(
        rect.x <= 100.0
            && rect.y <= 50.0
            && rect.x + rect.width >= 140.0
            && rect.y + rect.height >= 80.0,
        "bounds must contain the rect content (padded): {rect:?}"
    );
    assert!(
        rect.width < 200.0 && rect.height < 200.0,
        "bounds must stay local (not full-surface): {rect:?}"
    );
}

/// F-221 (eval D-17): a gradient stroke batches to an outline clip +
/// FillGradient (no solid StrokePath); the solid color stays unused.
#[test]
fn test_batch_gradient_stroke_clips_to_outline_and_fills() {
    use crate::color::{Gradient, GradientStop, LinearGradient};
    use crate::geometry::{Path2D, StrokeCap, StrokeJoin};
    use crate::scene::{Node, PathNode, PathStroke};

    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).line_to(10.0, 0.0);
    let gradient = Gradient::Linear(LinearGradient {
        spread: crate::color::GradientSpread::Pad,
        interp: crate::color::InterpSpace::Srgb,
        start: (0.0, 0.0),
        end: (10.0, 0.0),
        stops: vec![
            GradientStop {
                offset: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            },
            GradientStop {
                offset: 1.0,
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
            },
        ],
        dither: false,
    });
    let node = PathNode::stroke_styled(
        path,
        PathStroke {
            color: Color::rgba(0.0, 1.0, 0.0, 1.0),
            width: 2.0,
            cap_start: StrokeCap::Round,
            cap_end: StrokeCap::Round,
            join: StrokeJoin::Bevel,
            miter_limit: crate::scene::DEFAULT_MITER_LIMIT,
            dash: None,
            non_scaling_stroke: false,
            gradient: Some(gradient),
        },
    );

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::path(node));
    let cmds = batcher.batch(&scene);

    assert!(
        cmds.iter()
            .any(|c| matches!(c, RenderCommand::FillGradient { .. })),
        "gradient stroke must fill through the outline clip: {cmds:?}"
    );
    assert!(
        cmds.iter()
            .any(|c| matches!(c, RenderCommand::SetClipPath { .. })),
        "outline clip must be emitted: {cmds:?}"
    );
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, RenderCommand::StrokePath { .. })),
        "no solid stroke may be emitted for a gradient stroke: {cmds:?}"
    );
}

/// F-265: a Group node's children render under its composed
/// transform inside one isolated layer (mask-filter blur), with
/// the child's local translate composed parent-first.
#[test]
fn test_batch_group_blur_wraps_children_and_composes_transform() {
    let mut scene = Scene::new();
    let mut group = Node::group(vec![Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        shadow: None,
    })]);
    // Column-major translation (+100, +50).
    group.transform = Some([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 100.0, 50.0, 0.0, 1.0,
    ]);
    group.mask_filter = Some(crate::scene::MaskFilter {
        blur_radius: 4.0,
        style: crate::scene::MaskStyle::Normal,
    });
    scene.add(group);

    let mut batcher = Batcher::new();
    let cmds = batcher.batch(&scene);
    let push_idx = cmds
        .iter()
        .position(|c| matches!(c, RenderCommand::PushLayer { blur, .. } if *blur == 4.0))
        .expect("group blur PushLayer");
    let fill_idx = cmds
        .iter()
        .position(|c| matches!(c, RenderCommand::FillRect { .. }))
        .expect("child fill");
    let pop_idx = cmds
        .iter()
        .position(|c| matches!(c, RenderCommand::PopLayer))
        .expect("group PopLayer");
    assert!(
        push_idx < fill_idx && fill_idx < pop_idx,
        "fill inside layer bracket"
    );

    let rect = cmds
        .iter()
        .find_map(|c| match c {
            RenderCommand::FillRect { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("fill rect");
    assert_eq!(
        (rect.x, rect.y),
        (100.0, 50.0),
        "child composed with group translate"
    );
}
