use super::*;
use crate::color::{Color, Gradient, GradientStop, LinearGradient};
use crate::geometry::Rect;
use crate::resources::handle::FontDescriptor;
use crate::resources::handle::ImageHandle;
use crate::scene::{
    ImageNode, Material, Node, RectNode, TextAlign, TextDirection, TextNode, VerticalAlign,
};

#[test]
fn test_batch_deterministic_for_damage_skip() {
    fn sample_scene() -> Scene {
        let mut scene = Scene::new();
        scene.add(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }));
        scene
    }
    let mut batcher = Batcher::new();
    let first = batcher.batch(&sample_scene());
    let second = batcher.batch(&sample_scene());
    assert_eq!(first, second);
}

#[test]
fn test_batch_empty() {
    let mut batcher = Batcher::new();
    let scene = Scene::new();
    let cmds = batcher.batch(&scene);
    assert!(cmds.is_empty());
}

#[test]
fn test_batch_rect_fill() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        shadow: None,
    }));
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::FillRect { color, .. } => {
            assert_eq!(*color, Color::rgba(1.0, 0.0, 0.0, 1.0));
        }
        _ => panic!("expected FillRect"),
    }
}

#[test]
fn test_glass_batcher_order() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 300.0, 300.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(0.1, 0.2, 0.3, 1.0)),
        shadow: None,
    }));
    scene.add(Node::rect(RectNode {
        rect: Rect::new(50.0, 50.0, 200.0, 120.0),
        border_radius: [16.0; 4],
        border_width: 1.5,
        border_color: Color::rgba(0.545, 0.361, 0.965, 0.6),
        material: Material::Glass {
            blur_radius: 12.0,
            tint: Color::rgba(1.0, 1.0, 1.0, 0.15),
        },
        fill: Fill::Color(Color::rgba(0.545, 0.361, 0.965, 0.18)),
        shadow: Some(crate::scene::Shadow {
            color: Color::rgba(0.0, 0.0, 0.0, 0.4),
            offset: (0.0, 2.0),
            blur_radius: 8.0,
            style: crate::scene::MaskStyle::Normal,
        }),
    }));
    let cmds = batcher.batch(&scene);

    // Backdrop pass order: backdrop fill -> its shadow... -> glass backdrop ->
    // its border on top of the glass. Glass must NOT be collapsed, reordered
    // before the backdrop, or dropped as transparent.
    assert!(cmds.len() >= 4);

    let kinds: Vec<&str> = cmds
        .iter()
        .map(|c| match c {
            RenderCommand::FillRect { .. } => "fill",
            RenderCommand::DrawShadow { .. } => "shadow",
            RenderCommand::DrawGlass { .. } => "glass",
            RenderCommand::StrokeRect { .. } => "stroke",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds[0], "fill");
    assert_eq!(kinds[1], "shadow");
    assert_eq!(kinds[2], "glass");
    assert_eq!(kinds[3], "stroke");

    let RenderCommand::DrawGlass {
        rect,
        blur_radius,
        tint,
        border_radius,
    } = &cmds[2]
    else {
        panic!("expected DrawGlass at index 2");
    };
    assert_eq!(*rect, Rect::new(50.0, 50.0, 200.0, 120.0));
    assert_eq!(*blur_radius, 12.0);
    assert_eq!(*tint, Color::rgba(1.0, 1.0, 1.0, 0.15));
    assert_eq!(*border_radius, [16.0; 4]);
}

#[test]
fn test_draw_glass() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 100.0, 80.0),
        border_radius: [8.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Glass {
            blur_radius: 6.0,
            tint: Color::rgba(1.0, 1.0, 1.0, 0.5),
        },
        fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
        shadow: None,
    }));
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::DrawGlass {
            rect,
            blur_radius,
            tint,
            border_radius,
        } => {
            assert_eq!(*rect, Rect::new(0.0, 0.0, 100.0, 80.0));
            assert_eq!(*blur_radius, 6.0);
            assert_eq!(*tint, Color::rgba(1.0, 1.0, 1.0, 0.5));
            assert_eq!(*border_radius, [8.0; 4]);
        }
        _ => panic!("expected DrawGlass"),
    }
}

#[test]
fn test_batch_rect_gradient() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Gradient(Gradient::Linear(LinearGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                };
                2
            ],
            dither: false,
        })),
        shadow: None,
    }));
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::FillGradient { .. } => {}
        _ => panic!("expected FillGradient"),
    }
}

#[test]
fn test_batch_rotated_gradient_carries_transform() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let (s, c) = (45.0f32).to_radians().sin_cos();
    let (cx, cy) = (50.0f32, 25.0f32);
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
    scene.nodes.push(Node {
        transform: Some(rotate),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Gradient(Gradient::Linear(LinearGradient {
                spread: crate::color::GradientSpread::Pad,
                interp: crate::color::InterpSpace::Srgb,
                start: (0.0, 25.0),
                end: (100.0, 25.0),
                stops: vec![
                    GradientStop {
                        offset: 0.0,
                        color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                    };
                    2
                ],
                dither: false,
            })),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    let RenderCommand::FillGradientTransformed {
        rect, transform, ..
    } = &cmds[0]
    else {
        panic!("a rotated gradient must carry its local paint transform");
    };
    // Local paint coordinates, not the projected AABB.
    assert_eq!(*rect, Rect::new(0.0, 0.0, 100.0, 50.0));
    assert_eq!(*transform, rotate);
}

#[test]
fn test_batch_translated_gradient_shifts_paint() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let translate: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 20.0, 0.0, 1.0,
    ];
    scene.nodes.push(Node {
        transform: Some(translate),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Gradient(Gradient::Linear(LinearGradient {
                spread: crate::color::GradientSpread::Pad,
                interp: crate::color::InterpSpace::Srgb,
                start: (0.0, 25.0),
                end: (100.0, 25.0),
                stops: vec![
                    GradientStop {
                        offset: 0.0,
                        color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                    };
                    2
                ],
                dither: false,
            })),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    let RenderCommand::FillGradient { rect, gradient, .. } = &cmds[0] else {
        panic!("a translated gradient stays rect-based");
    };
    assert_eq!(*rect, Rect::new(10.0, 20.0, 100.0, 50.0));
    let Gradient::Linear(l) = gradient else {
        panic!("expected linear");
    };
    // The paint must move with the rect; leaving it local made the ramp
    // start at the wrong screen x after a scroll/translate.
    assert_eq!(l.start, (10.0, 45.0));
    assert_eq!(l.end, (110.0, 45.0));
}

#[test]
fn test_batch_rect_with_border() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 50.0, 50.0),
        border_radius: [0.0; 4],
        border_width: 2.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(1.0, 1.0, 1.0, 1.0)),
        shadow: None,
    }));
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 2);
    match &cmds[1] {
        RenderCommand::StrokeRect { width, .. } => assert_eq!(*width, 2.0),
        _ => panic!("expected StrokeRect"),
    }
}

#[test]
fn test_batch_text() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 10.0, 200.0, 50.0),
        text: "Hello".into(),
        font: FontDescriptor::new("sans-serif", 400, 0),
        font_size: 16.0,
        color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: TextDirection::default(),
        ..TextNode::default()
    }));
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::DrawTextRun {
            text, direction, ..
        } => {
            assert_eq!(text, "Hello");
            assert_eq!(*direction, TextDirection::default());
        }
        _ => panic!("expected DrawTextRun"),
    }
}

/// F-084: the sdf flag reaches DrawTextRun (all backends).
#[test]
fn test_batch_text_sdf_flag() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 10.0, 200.0, 50.0),
        text: "Hello".into(),
        sdf: true,
        ..TextNode::default()
    }));
    let cmds = batcher.batch(&scene);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, RenderCommand::DrawTextRun { sdf: true, .. })),
        "sdf flag must reach the command: {cmds:?}"
    );
}

/// F-071: embolden emits four subpixel stamps under the main run.
#[test]
fn test_batch_text_embolden_stamps() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 10.0, 200.0, 50.0),
        text: "Hello".into(),
        embolden: true,
        sdf: false,
        gradient_fill: None,
        ..TextNode::default()
    }));
    let cmds = batcher.batch(&scene);
    let runs: Vec<Rect> = cmds
        .iter()
        .filter_map(|c| match c {
            RenderCommand::DrawTextRun { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(runs.len(), 5, "4 stamps + main: {runs:?}");
    assert_eq!(
        runs[4],
        Rect::new(10.0, 10.0, 200.0, 50.0),
        "main run last, unshifted"
    );
    let d = (16.0f32 * 0.03125).clamp(0.25, 2.0);
    assert_eq!(runs[0], Rect::new(10.0 + d, 10.0, 200.0, 50.0));
    assert_eq!(runs[2], Rect::new(10.0, 10.0 + d, 200.0, 50.0));

    // Default (embolden off) stays a single run.
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 10.0, 200.0, 50.0),
        text: "Hello".into(),
        ..TextNode::default()
    }));
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
}

#[test]
fn test_batch_image() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let handle = ImageHandle::new(42);
    scene.add(Node::image(ImageNode {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        handle,
        ..Default::default()
    }));
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::DrawImage { handle: h, .. } => {
            assert_eq!(*h, ImageHandle::new(42));
        }
        _ => panic!("expected DrawImage"),
    }
}

/// F-069: repeat expansion -- a 4x4 image in a 10x10 rect tiles at
/// natural size (3x3 cells, edge cells clipped with UV subrects).
#[test]
fn test_batch_image_repeat_tiles() {
    let id =
        crate::image_store::register_image(4, 4, vec![200u8; 4 * 4 * 4]).expect("valid test image");
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        handle: ImageHandle(id),
        repeat: crate::scene::ImageRepeat::Repeat,
        ..Default::default()
    }));
    let cmds = batcher.batch(&scene);
    crate::image_store::unregister_image(id);
    let tiles: Vec<([f32; 4], Rect)> = cmds
        .iter()
        .filter_map(|c| match c {
            RenderCommand::DrawImage { rect, uv_rect, .. } => Some((*uv_rect, *rect)),
            _ => None,
        })
        .collect();
    assert_eq!(tiles.len(), 9, "3x3 tiles expected: {tiles:?}");
    assert_eq!(tiles[0].0, [0.0, 0.0, 1.0, 1.0]);
    // Right-edge tile is clipped to half width with u1 = 0.5.
    let (uv, rect) = tiles[2];
    assert_eq!(rect.width, 2.0);
    assert_eq!(uv, [0.0, 0.0, 0.5, 1.0]);
}

/// F-075: Fill::Image on a rect expands to tiling DrawImage cells.
#[test]
fn test_batch_rect_image_fill_tiles() {
    let id = crate::image_store::register_image(2, 1, vec![255u8, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 4.0, 1.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Image {
            handle: ImageHandle(id),
            repeat: crate::scene::ImageRepeat::Repeat,
            filter: crate::scene::ImageFilter::Nearest,
        },
        shadow: None,
    }));
    let cmds = batcher.batch(&scene);
    crate::image_store::unregister_image(id);
    let tiles: Vec<([f32; 4], Rect)> = cmds
        .iter()
        .filter_map(|c| match c {
            RenderCommand::DrawImage { rect, uv_rect, .. } => Some((*uv_rect, *rect)),
            _ => None,
        })
        .collect();
    assert_eq!(tiles.len(), 2, "two 2px tiles: {tiles:?}");
    assert_eq!(tiles[1].1.x, 2.0);
}

/// F-094: Fill::Pattern tile_scale widens tiles (2px image at
/// scale 2 -> 4px tiles over an 8px rect = 2 tiles).
#[test]
fn test_batch_rect_pattern_fill_scales_tiles() {
    let id = crate::image_store::register_image(2, 1, vec![255u8, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 8.0, 1.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Pattern {
            handle: ImageHandle(id),
            repeat: crate::scene::ImageRepeat::Repeat,
            filter: crate::scene::ImageFilter::Nearest,
            tile_scale: 2.0,
            transform: None,
        },
        shadow: None,
    }));
    let cmds = batcher.batch(&scene);
    crate::image_store::unregister_image(id);
    let tiles: Vec<Rect> = cmds
        .iter()
        .filter_map(|c| match c {
            RenderCommand::DrawImage { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(tiles.len(), 2, "4px tiles over 8px: {tiles:?}");
    assert_eq!(tiles[0].width, 4.0);
}

/// F-104: Fill::Pattern affine wraps cells in PushTransform and
/// generates them in pattern space (inverse-mapped region).
#[test]
fn test_batch_rect_pattern_affine_pushes_transform() {
    let id =
        crate::image_store::register_image(4, 4, vec![200u8; 4 * 4 * 4]).expect("valid test image");
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    // 30 deg rotation about the rect origin (SVG matrix convention).
    let (s, c) = (0.5f32, 0.8660254f32);
    scene.add(Node::rect(RectNode {
        rect: Rect::new(10.0, 20.0, 40.0, 30.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Pattern {
            handle: ImageHandle(id),
            repeat: crate::scene::ImageRepeat::Repeat,
            filter: crate::scene::ImageFilter::Nearest,
            tile_scale: 1.0,
            transform: Some([c, s, -s, c, 0.0, 0.0]),
        },
        shadow: None,
    }));
    let cmds = batcher.batch(&scene);
    crate::image_store::unregister_image(id);
    let push_at = cmds
        .iter()
        .position(|c| matches!(c, RenderCommand::PushTransform { .. }));
    let img_at = cmds
        .iter()
        .position(|c| matches!(c, RenderCommand::DrawImage { .. }));
    let pop_at = cmds
        .iter()
        .position(|c| matches!(c, RenderCommand::PopTransform));
    assert!(
        push_at.is_some() && img_at.is_some() && pop_at.is_some(),
        "transform bracket expected: {cmds:?}"
    );
    assert!(push_at.unwrap() < img_at.unwrap() && img_at.unwrap() < pop_at.unwrap());
    match &cmds[push_at.unwrap()] {
        RenderCommand::PushTransform { matrix } => {
            assert!((matrix[0] - c).abs() < 1e-6 && (matrix[1] - s).abs() < 1e-6);
            assert_eq!(matrix[12], 10.0);
            assert_eq!(matrix[13], 20.0);
        }
        _ => unreachable!(),
    }
    // Cells live in pattern space (negative coords from the inverse
    // mapping are expected), not snapped to the device rect origin.
    let has_pattern_space_cell = cmds.iter().any(|c| match c {
        RenderCommand::DrawImage { rect, .. } => rect.x < 10.0,
        _ => false,
    });
    assert!(
        has_pattern_space_cell,
        "cells must be pattern-space: {cmds:?}"
    );
}

/// F-069: mirror tiles flip UVs on odd columns/rows.
#[test]
fn test_batch_image_mirror_flips_uv() {
    let id =
        crate::image_store::register_image(4, 4, vec![200u8; 4 * 4 * 4]).expect("valid test image");
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: Rect::new(0.0, 0.0, 8.0, 4.0),
        handle: ImageHandle(id),
        repeat: crate::scene::ImageRepeat::Mirror,
        ..Default::default()
    }));
    let cmds = batcher.batch(&scene);
    crate::image_store::unregister_image(id);
    let uvs: Vec<[f32; 4]> = cmds
        .iter()
        .filter_map(|c| match c {
            RenderCommand::DrawImage { uv_rect, .. } => Some(*uv_rect),
            _ => None,
        })
        .collect();
    assert_eq!(uvs.len(), 2);
    assert_eq!(uvs[0], [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(uvs[1], [1.0, 0.0, 0.0, 1.0], "odd column mirrors");
}

/// F-069: nine-slice expansion -- 9 cells, corners 1:1, center
/// stretched with the middle UV range.
#[test]
fn test_batch_image_nine_slice_cells() {
    let id =
        crate::image_store::register_image(4, 4, vec![200u8; 4 * 4 * 4]).expect("valid test image");
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        handle: ImageHandle(id),
        nine_slice: Some([1.0, 1.0, 1.0, 1.0]),
        ..Default::default()
    }));
    let cmds = batcher.batch(&scene);
    crate::image_store::unregister_image(id);
    let cells: Vec<([f32; 4], Rect)> = cmds
        .iter()
        .filter_map(|c| match c {
            RenderCommand::DrawImage { rect, uv_rect, .. } => Some((*uv_rect, *rect)),
            _ => None,
        })
        .collect();
    assert_eq!(cells.len(), 9, "nine cells: {cells:?}");
    // Center cell (index 4): 8x8 dest, middle UV quarters.
    assert_eq!(cells[4].1, Rect::new(1.0, 1.0, 8.0, 8.0));
    assert_eq!(cells[4].0, [0.25, 0.25, 0.75, 0.75]);
    // TL corner 1:1 with corner UV.
    assert_eq!(cells[0].1, Rect::new(0.0, 0.0, 1.0, 1.0));
    assert_eq!(cells[0].0, [0.0, 0.0, 0.25, 0.25]);
}

#[test]
fn test_batch_opacity_uses_layer() {
    // F-053: node opacity is a group opacity (PushLayer bracket);
    // paints keep their own alpha.
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 0.5,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 3, "layer bracket + fill: {cmds:?}");
    assert!(matches!(
        &cmds[0],
        RenderCommand::PushLayer { opacity: 0.5, .. }
    ));
    match &cmds[1] {
        RenderCommand::FillRect { color, .. } => {
            assert_eq!(color.a, 1.0, "paint alpha untouched inside the layer");
        }
        _ => panic!("expected FillRect"),
    }
    assert!(matches!(&cmds[2], RenderCommand::PopLayer));
}

#[test]
fn test_batch_clip_intersects_rect() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 1.0,
        clip: Some(Rect::new(5.0, 5.0, 10.0, 10.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::FillRect { rect, .. } => {
            assert_eq!(*rect, Rect::new(5.0, 5.0, 10.0, 10.0));
        }
        _ => panic!("expected FillRect"),
    }
}

#[test]
fn test_batch_clip_fully_outside_skips() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 1.0,
        clip: Some(Rect::new(100.0, 100.0, 10.0, 10.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    assert!(cmds.is_empty());
}

#[test]
fn test_batch_transform_translates_rect() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let tx: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 20.0, 0.0, 1.0,
    ];
    scene.nodes.push(Node {
        transform: Some(tx),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(5.0, 5.0, 20.0, 20.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::FillRect { rect, .. } => {
            assert_eq!(rect.x, 15.0);
            assert_eq!(rect.y, 25.0);
        }
        _ => panic!("expected FillRect"),
    }
}

#[test]
fn test_batch_rotation_preserves_rect_area() {
    use crate::geometry::PathCommand;

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    // 45 deg rotation about the rect centre (50, 25).
    let (s, c) = (45.0f32).to_radians().sin_cos();
    let (cx, cy) = (50.0f32, 25.0f32);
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
    scene.nodes.push(Node {
        transform: Some(rotate),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    let RenderCommand::FillPath { path, .. } = &cmds[0] else {
        panic!("a rotated rect must be baked into a path, not an AABB FillRect");
    };

    // Shoelace area: the rotated shape still covers 100x50 = 5000, even
    // though its axis-aligned bounds are ~106x106.
    let mut pts: Vec<(f32, f32)> = Vec::new();
    for cmd in &path.commands {
        if let PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) = *cmd {
            pts.push((x, y));
        }
    }
    let mut doubled = 0.0f32;
    for i in 0..pts.len() {
        let (x1, y1) = pts[i];
        let (x2, y2) = pts[(i + 1) % pts.len()];
        doubled += x1 * y2 - x2 * y1;
    }
    let area = (doubled / 2.0).abs();
    assert!(
        (area - 5_000.0).abs() <= 1.0,
        "rotated rect area must stay 5000, got {area}"
    );
}

/// `w = 1 + 0.002*y`: the bottom edge recedes into the distance. The
/// projected width at source `y` is `100 / w(y)`, so the bottom edge is
/// 100 / 1.2 ~ 83.33 wide instead of 100.
const PERSPECTIVE: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.002, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

#[test]
fn test_batch_perspective_rect_shrinks_far_edge() {
    use crate::geometry::PathCommand;

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: Some(PERSPECTIVE),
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
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    let RenderCommand::FillPath { path, .. } = &cmds[0] else {
        panic!("a perspective rect must be baked into a projected path");
    };

    let pts: Vec<(f32, f32)> = path
        .commands
        .iter()
        .filter_map(|cmd| match *cmd {
            PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => Some((x, y)),
            _ => None,
        })
        .collect();
    assert!(pts.len() >= 4, "a projected rect needs its four edges");
    assert!(
        pts.iter().all(|(x, y)| x.is_finite() && y.is_finite()),
        "projection must stay finite"
    );

    let top_y = pts.iter().map(|p| p.1).fold(f32::MAX, f32::min);
    let bottom_y = pts.iter().map(|p| p.1).fold(f32::MIN, f32::max);
    let span_at = |target_y: f32| {
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        for &(x, y) in &pts {
            if (y - target_y).abs() < 0.01 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
        }
        max_x - min_x
    };
    let top = span_at(top_y);
    let bottom = span_at(bottom_y);
    assert!(
        (top - 100.0).abs() < 0.01,
        "near edge stays 100 wide, got {top}"
    );
    assert!(
        (bottom - 100.0 / 1.2).abs() < 0.01,
        "far edge must be perspective-divided to 83.33, got {bottom}"
    );
    assert!(bottom < top, "far edge must be narrower than the near edge");
}

#[test]
fn test_batch_perspective_path_projects_vertices() {
    use crate::geometry::Path2D;
    use crate::geometry::PathCommand;

    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(100.0, 0.0)
        .line_to(100.0, 100.0)
        .close();

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node {
        transform: Some(PERSPECTIVE),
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
    let RenderCommand::FillPath { path, .. } = &cmds[0] else {
        panic!("expected FillPath");
    };
    let far_corner = 100.0 / 1.2;
    assert!(
        path.commands.iter().any(|cmd| matches!(
            *cmd,
            PathCommand::LineTo(x, y)
                if (x - far_corner).abs() < 0.01 && (y - far_corner).abs() < 0.01
        )),
        "the far corner must be divided by w, got {:?}",
        path.commands
    );
}

#[test]
fn test_batch_perspective_clips_geometry_at_the_horizon() {
    use crate::geometry::PathCommand;

    // `w = 1 - 0.02*y`: everything below source y = 50 is behind the
    // viewer. Dividing those vertices anyway would mirror them above the
    // horizon, so the batcher must clip the subpath instead.
    let horizon: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -0.02, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: Some(horizon),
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
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    let RenderCommand::FillPath { path, .. } = &cmds[0] else {
        panic!("a horizon-crossing rect must be clipped in path space");
    };
    let pts: Vec<(f32, f32)> = path
        .commands
        .iter()
        .filter_map(|cmd| match *cmd {
            PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => Some((x, y)),
            _ => None,
        })
        .collect();
    assert!(pts.len() >= 3);
    assert!(
        pts.iter().all(|(x, y)| x.is_finite() && y.is_finite()),
        "clipping must happen before the divide"
    );
    assert!(
        pts.iter().all(|(_, y)| *y >= -0.01),
        "vertices behind the viewer must not wrap to negative y: {pts:?}"
    );
    assert!(
        pts.iter().any(|(_, y)| *y > 1_000.0),
        "the clipped edge must climb toward the horizon: {pts:?}"
    );
}

#[test]
fn test_batch_partial_clip_keeps_rounded_rect_geometry() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let mut node = Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        border_radius: [50.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        shadow: None,
    });
    // Clip to the left half: the circle must stay 100x100 and be masked,
    // not shrink to 50x100 (which turns it into an oval).
    node.clip = Some(Rect::new(0.0, 0.0, 50.0, 100.0));
    scene.add(node);

    let cmds = batcher.batch(&scene);
    let fill = cmds
        .iter()
        .find(|c| {
            matches!(
                c,
                RenderCommand::FillRect { .. } | RenderCommand::FillPath { .. }
            )
        })
        .expect("fill command");
    match fill {
        RenderCommand::FillRect { rect, .. } => {
            assert_eq!((rect.width, rect.height), (100.0, 100.0));
        }
        RenderCommand::FillPath { path, .. } => {
            let bb = path.bounding_box().expect("path bounds");
            assert_eq!((bb.width, bb.height), (100.0, 100.0));
        }
        _ => unreachable!(),
    }
    let sets = cmds
        .iter()
        .filter(|c| matches!(c, RenderCommand::SetClipPath { .. }))
        .count();
    let resets = cmds
        .iter()
        .filter(|c| matches!(c, RenderCommand::ResetClipPath))
        .count();
    assert_eq!(
        (sets, resets),
        (1, 1),
        "partial rect clip must be a balanced path mask"
    );
}

#[test]
fn test_batch_partial_clip_keeps_text_layout_rect() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let node = Node {
        transform: None,
        opacity: 1.0,
        // Clip to the left half of a wider text box.
        clip: Some(Rect::new(0.0, 0.0, 100.0, 40.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Text(TextNode {
            rect: Rect::new(0.0, 0.0, 200.0, 40.0),
            text: "Hello clip".to_string(),
            font: FontDescriptor::new("sans-serif", 400, 0),
            font_size: 16.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: TextAlign::Center,
            vertical_align: VerticalAlign::Center,
            direction: TextDirection::Ltr,
            ..TextNode::default()
        }),
    };
    scene.add(node);

    let cmds = batcher.batch(&scene);
    let RenderCommand::DrawTextRun { rect, .. } = cmds
        .iter()
        .find(|c| matches!(c, RenderCommand::DrawTextRun { .. }))
        .expect("text command")
    else {
        unreachable!()
    };
    // The layout box must stay 200x40: shrinking it would reflow the
    // centered run. The clip is applied as a balanced mask instead.
    assert_eq!((rect.width, rect.height), (200.0, 40.0));
    let sets = cmds
        .iter()
        .filter(|c| matches!(c, RenderCommand::SetClipPath { .. }))
        .count();
    let resets = cmds
        .iter()
        .filter(|c| matches!(c, RenderCommand::ResetClipPath))
        .count();
    assert_eq!((sets, resets), (1, 1), "text clip must be a balanced mask");
}

#[test]
fn test_batcher_emits_clip_path_commands() {
    use crate::geometry::{Path2D, Rect};
    use crate::scene::{ClipPath, ClipRule, Fill, Material, Node, NodeKind, RectNode, Scene};

    let mut path = Path2D::new();
    path.move_to(0.0, 0.0);
    path.line_to(100.0, 0.0);
    path.line_to(100.0, 100.0);
    path.close();

    let mut scene = Scene::new();
    scene.add(Node {
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(10.0, 10.0, 50.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: crate::color::Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(crate::color::Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }),
        clip: None,
        clip_path: Some(ClipPath {
            path,
            rule: ClipRule::NonZero,
        }),
        mask_filter: None,
        opacity: 1.0,
        transform: None,
    });

    let mut batcher = Batcher;
    let cmds = batcher.batch(&scene);
    // Should have: SetClipPath, FillRect, ResetClipPath
    assert_eq!(cmds.len(), 3);
    assert!(matches!(&cmds[0], RenderCommand::SetClipPath { .. }));
    assert!(matches!(&cmds[1], RenderCommand::FillRect { .. }));
    assert!(matches!(&cmds[2], RenderCommand::ResetClipPath));
}

#[test]
fn test_batcher_resets_clip_path_when_clipped_node_is_skipped() {
    use crate::geometry::{Path2D, Rect};
    use crate::scene::{ClipPath, ClipRule, Fill, Material, Node, RectNode, Scene};

    let mut path = Path2D::new();
    path.add_rect(Rect::new(0.0, 0.0, 100.0, 100.0));

    let mut scene = Scene::new();

    // A is fully outside its clip rect, so its draw is skipped -- but the
    // SetClipPath emitted for it must still be balanced by a ResetClipPath.
    let mut a = Node::rect(RectNode {
        rect: Rect::new(200.0, 200.0, 50.0, 50.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: crate::color::Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Color(crate::color::Color::rgba(1.0, 0.0, 0.0, 1.0)),
        shadow: None,
    });
    a.clip = Some(Rect::new(0.0, 0.0, 100.0, 100.0));
    a.clip_path = Some(ClipPath {
        path,
        rule: ClipRule::NonZero,
    });
    scene.add(a);

    // B has no clip of its own and must be drawn unclipped.
    scene.add(Node::rect(RectNode {
        rect: Rect::new(10.0, 10.0, 20.0, 20.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: crate::color::Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Color(crate::color::Color::rgba(0.0, 0.0, 1.0, 1.0)),
        shadow: None,
    }));

    let cmds = Batcher.batch(&scene);
    let sets = cmds
        .iter()
        .filter(|c| matches!(c, RenderCommand::SetClipPath { .. }))
        .count();
    let resets = cmds
        .iter()
        .filter(|c| matches!(c, RenderCommand::ResetClipPath))
        .count();
    assert_eq!(sets, 1);
    assert_eq!(resets, 1, "the skipped node's clip path must be reset");

    let reset_idx = cmds
        .iter()
        .position(|c| matches!(c, RenderCommand::ResetClipPath))
        .expect("reset emitted");
    let draw_idx = cmds
        .iter()
        .position(|c| matches!(c, RenderCommand::FillRect { .. }))
        .expect("B drawn");
    assert!(
        reset_idx < draw_idx,
        "B must not be drawn under A's leaked clip"
    );
}

#[test]
fn test_batch_opacity_on_gradient_uses_layer() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 0.5,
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
                spread: crate::color::GradientSpread::Pad,
                interp: crate::color::InterpSpace::Srgb,
                start: (0.0, 0.0),
                end: (100.0, 0.0),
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
            })),
            shadow: None,
        }),
    });
    let cmds = batcher.batch(&scene);
    assert!(matches!(
        &cmds[0],
        RenderCommand::PushLayer { opacity: 0.5, .. }
    ));
    let gradient = cmds
        .iter()
        .find_map(|c| match c {
            RenderCommand::FillGradient { gradient, .. } => Some(gradient.clone()),
            _ => None,
        })
        .expect("expected FillGradient");
    match gradient {
        Gradient::Linear(l) => {
            // Stop alphas untouched; the layer carries the opacity.
            assert_eq!(l.stops[0].color.a, 1.0);
            assert_eq!(l.stops[1].color.a, 1.0);
        }
        _ => panic!("expected linear gradient"),
    }
    assert!(matches!(cmds.last(), Some(RenderCommand::PopLayer)));
}

#[test]
fn test_batch_svg_node() {
    use crate::scene::SvgNode;
    use crate::svg::SvgDocument;

    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(10.0, 10.0, 100.0, 100.0),
        document: std::sync::Arc::new(SvgDocument {
            elements: vec![],
            view_box: None,
            width: Some(100.0),
            height: Some(100.0),
            preserve_aspect: Default::default(),
        }),
        color: None,
        rotation: 0.0,
    }));
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::DrawSvg { rect, .. } => {
            assert_eq!(rect.x, 10.0);
            assert_eq!(rect.y, 10.0);
        }
        _ => panic!("expected DrawSvg"),
    }
}

#[test]
fn test_batch_svg_opacity_uses_layer() {
    use crate::scene::SvgNode;
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let mut node = Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        document: std::sync::Arc::new(crate::svg::SvgDocument::parse(
            r#"<svg width="10" height="10"><rect x="0" y="0" width="10" height="10" fill="red"/></svg>"#,
        )
        .unwrap()),
        color: None,
        rotation: 0.0,
    });
    node.opacity = 0.5;
    scene.add(node);
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 3, "layer bracket + DrawSvg: {cmds:?}");
    assert!(matches!(
        &cmds[0],
        RenderCommand::PushLayer { opacity: 0.5, .. }
    ));
    match &cmds[1] {
        RenderCommand::DrawSvg { document, .. } => match &document.elements[0] {
            crate::svg::SvgElement::Shape(shape) => {
                assert_eq!(shape.fill_opacity, 1.0, "document no longer alpha-scaled");
            }
            _ => panic!("expected shape"),
        },
        _ => panic!("expected DrawSvg"),
    }
    assert!(matches!(&cmds[2], RenderCommand::PopLayer));
}

#[test]
fn test_batch_image_opacity_uses_layer() {
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    let mut node = Node::image(ImageNode {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        handle: ImageHandle::new(7),
        ..Default::default()
    });
    node.opacity = 0.25;
    scene.add(node);
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 3, "layer bracket + DrawImage: {cmds:?}");
    assert!(matches!(
        &cmds[0],
        RenderCommand::PushLayer { opacity: 0.25, .. }
    ));
    match &cmds[1] {
        RenderCommand::DrawImage { opacity, .. } => {
            assert_eq!(*opacity, 1.0, "image opacity untouched inside the layer");
        }
        _ => panic!("expected DrawImage"),
    }
    assert!(matches!(&cmds[2], RenderCommand::PopLayer));
}

#[test]
fn test_batch_svg_tint_and_rotation() {
    use crate::scene::SvgNode;
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
        document: std::sync::Arc::new(crate::svg::SvgDocument::parse(
            r#"<svg width="10" height="10"><rect x="0" y="0" width="10" height="10" fill="red"/></svg>"#,
        )
        .unwrap()),
        color: Some(Color::rgba(0.0, 0.0, 1.0, 1.0)),
        rotation: 1.0,
    }));
    let cmds = batcher.batch(&scene);
    assert_eq!(cmds.len(), 1);
    match &cmds[0] {
        RenderCommand::DrawSvg {
            document, rotation, ..
        } => {
            assert_eq!(*rotation, 1.0);
            match &document.elements[0] {
                crate::svg::SvgElement::Shape(shape) => {
                    let fill = shape.fill.expect("tinted shape keeps a fill");
                    if cfg!(feature = "svg-color-rotation") {
                        assert_eq!((fill.r, fill.g, fill.b), (0.0, 0.0, 1.0));
                    } else {
                        assert_eq!((fill.r, fill.g, fill.b), (1.0, 0.0, 0.0));
                    }
                }
                _ => panic!("expected shape"),
            }
        }
        _ => panic!("expected DrawSvg"),
    }
}

#[cfg(feature = "svg-text")]
#[test]
fn test_batch_svg_text_expands_to_text_run() {
    use crate::scene::SvgNode;
    let mut batcher = Batcher::new();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        document: std::sync::Arc::new(crate::svg::SvgDocument::parse(
            r#"<svg width="100" height="100" viewBox="0 0 100 100"><text x="10" y="20" font-size="14" fill="red">Hi</text></svg>"#,
        )
        .unwrap()),
        color: None,
        rotation: 0.0,
    }));
    let cmds = batcher.batch(&scene);
    let text_cmd = cmds
        .iter()
        .find(|c| matches!(c, RenderCommand::DrawTextRun { .. }))
        .expect("text must expand to a text run");
    match text_cmd {
        RenderCommand::DrawTextRun {
            text,
            rect,
            font_size,
            color,
            ..
        } => {
            assert_eq!(text, "Hi");
            assert_eq!((rect.x, rect.y), (10.0, 20.0));
            assert_eq!(*font_size, 14.0);
            assert_eq!((color.r, color.g, color.b), (1.0, 0.0, 0.0));
        }
        _ => unreachable!(),
    }
    let svg_cmd = cmds
        .iter()
        .find(|c| matches!(c, RenderCommand::DrawSvg { .. }))
        .expect("svg shell command remains");
    match svg_cmd {
        RenderCommand::DrawSvg { document, .. } => {
            // D15: the shell document is shared with the cache, so text is
            // not drained from it; every backend skips `SvgElement::Text`
            // and the text was already expanded to a `DrawTextRun` above.
            assert!(
                matches!(
                    document.elements.first(),
                    Some(crate::svg::SvgElement::Text(_))
                ),
                "text element stays in the shared document"
            );
        }
        _ => unreachable!(),
    }
}

// WP-19: remaining tests split into submodules (pure move).
mod part1;
