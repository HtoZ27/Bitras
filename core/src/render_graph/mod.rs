//! Render-graph pipeline contracts (D5).
//!
//! Fixed stage order per frame: [`Optimizer::optimize`] (cull only -- output
//! nodes <= input nodes) -> [`Batcher::batch`] (scene -> [`RenderCommand`]
//! list, [`CommandEncoder::encode`] (backend-neutral command finalization).
//! Stages are pure over their inputs (no globals); the compositor's
//! frame-equality skip relies on deterministic output for identical input.

mod batcher;
mod command_encoder;
mod optimizer;
#[cfg(feature = "svg-gradient")]
mod svg_split;

pub use batcher::{command_bounds, Batcher};
pub use command_encoder::CommandEncoder;
pub use optimizer::Optimizer;

use crate::command::RenderCommand;
use crate::scene::Scene;

/// Full render pipeline: Scene -> Optimizer -> Batcher -> CommandEncoder -> Vec<RenderCommand>.
///
/// CONTRACT (D5): `build` is the sole supported entry point. The stages are
/// `pub` for testing, but calling them out of order (unoptimized scene into
/// the batcher, unbatched nodes into the encoder) produces overdraw and
/// malformed passes. Owner constructs here; backends only execute the output.
pub fn build(scene: &Scene) -> Vec<RenderCommand> {
    let mut optimizer = Optimizer::new();
    let mut batcher = Batcher::new();
    let encoder = CommandEncoder;

    let optimized = optimizer.optimize(scene);
    // NOTE: no count invariant is asserted here -- batching legitimately fans
    // out (e.g. clip-path and shadow nodes emit setup/teardown commands), so
    // encoded.len() can exceed scene.nodes.len(). The contract is ordering
    // (optimize -> batch -> encode), not cardinality.
    let batched = batcher.batch(&optimized);
    encoder.encode(batched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::geometry::Rect;
    use crate::resources::handle::FontDescriptor;
    use crate::scene::*;

    #[test]
    fn test_pipeline_empty_scene() {
        let scene = Scene::new();
        let cmds = build(&scene);
        assert!(cmds.is_empty());
    }

    #[test]
    fn test_pipeline_rect_to_command() {
        let mut scene = Scene::new();
        scene.add(Node::rect(RectNode {
            rect: Rect::new(10.0, 10.0, 80.0, 60.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }));
        let cmds = build(&scene);
        assert_eq!(cmds.len(), 1);
        match &cmds[0] {
            RenderCommand::FillRect { rect, color, .. } => {
                assert_eq!(rect, &Rect::new(10.0, 10.0, 80.0, 60.0));
                assert_eq!(color, &Color::rgba(1.0, 0.0, 0.0, 1.0));
            }
            _ => panic!("expected FillRect"),
        }
    }

    #[test]
    fn test_pipeline_culls_transparent() {
        let mut scene = Scene::new();
        scene.add(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 0.0)),
            shadow: None,
        }));
        let cmds = build(&scene);
        assert!(
            cmds.is_empty(),
            "transparent rect should be culled by optimizer"
        );
    }

    #[test]
    fn test_pipeline_culls_empty_text() {
        let mut scene = Scene::new();
        scene.add(Node::text(TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "".into(),
            font: FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::default(),
            ..TextNode::default()
        }));
        let cmds = build(&scene);
        assert!(cmds.is_empty(), "empty text should be culled");
    }

    #[test]
    fn test_pipeline_multiple_nodes() {
        let mut scene = Scene::new();
        for i in 0..5 {
            scene.add(Node::rect(RectNode {
                rect: Rect::new(i as f32 * 10.0, 0.0, 10.0, 10.0),
                border_radius: [0.0; 4],
                border_width: 0.0,
                border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                material: Material::Solid,
                fill: Fill::Color(Color::rgba(1.0, 1.0, 1.0, 1.0)),
                shadow: None,
            }));
        }
        let cmds = build(&scene);
        assert_eq!(cmds.len(), 5);
    }

    #[test]
    fn test_pipeline_text_to_command() {
        let mut scene = Scene::new();
        scene.add(Node::text(TextNode {
            rect: Rect::new(5.0, 5.0, 200.0, 30.0),
            text: "Hello".into(),
            font: FontDescriptor::new("mono", 700, 0),
            font_size: 24.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: TextAlign::Center,
            vertical_align: VerticalAlign::Center,
            direction: TextDirection::Rtl,
            ..TextNode::default()
        }));
        let cmds = build(&scene);
        assert_eq!(cmds.len(), 1);
        match &cmds[0] {
            RenderCommand::DrawTextRun {
                text,
                font_size,
                horizontal_align,
                ..
            } => {
                assert_eq!(text, "Hello");
                assert_eq!(*font_size, 24.0);
                assert_eq!(*horizontal_align, TextAlign::Center);
            }
            _ => panic!("expected DrawTextRun"),
        }
    }

    #[test]
    fn test_pipeline_identity_transform_cleared() {
        let mut scene = Scene::new();
        scene.add(Node {
            transform: Some([
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ]),
            opacity: 1.0,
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
        let cmds = build(&scene);
        // Should still produce a command (identity transform is cleared, not the node)
        assert_eq!(cmds.len(), 1);
    }

    #[test]
    fn test_pipeline_solid_shadow_not_culled() {
        // Shadow with blur_radius=0 should NOT be culled by the encoder
        let mut scene = Scene::new();
        scene.add(Node::rect(RectNode {
            rect: Rect::new(10.0, 10.0, 50.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: Some(crate::scene::Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.5),
                offset: (2.0, 2.0),
                blur_radius: 0.0,
                style: crate::scene::MaskStyle::Normal,
            }),
        }));
        let cmds = build(&scene);
        // Should produce 2 commands: shadow + fill
        assert_eq!(
            cmds.len(),
            2,
            "solid shadow + fill should produce 2 commands"
        );
        match &cmds[0] {
            RenderCommand::DrawShadow { shadow, .. } => {
                assert_eq!(shadow.blur_radius, 0.0);
            }
            _ => panic!("expected DrawShadow as first command"),
        }
    }

    #[test]
    fn test_pipeline_culls_transparent_gradient() {
        let mut scene = Scene::new();
        scene.add(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Gradient(crate::color::Gradient::Linear(
                crate::color::LinearGradient {
                    spread: crate::color::GradientSpread::Pad,
                    interp: crate::color::InterpSpace::Srgb,
                    start: (0.0, 0.0),
                    end: (100.0, 0.0),
                    stops: vec![
                        crate::color::GradientStop {
                            offset: 0.0,
                            color: Color::rgba(1.0, 0.0, 0.0, 0.0),
                        };
                        2
                    ],
                    dither: false,
                },
            )),
            shadow: None,
        }));
        let cmds = build(&scene);
        assert!(
            cmds.is_empty(),
            "transparent gradient should be culled by optimizer"
        );
    }

    #[test]
    fn test_pipeline_shadow_offset_applied() {
        let mut scene = Scene::new();
        scene.add(Node::rect(RectNode {
            rect: Rect::new(10.0, 10.0, 50.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: Some(crate::scene::Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.5),
                offset: (5.0, 10.0),
                blur_radius: 4.0,
                style: crate::scene::MaskStyle::Normal,
            }),
        }));
        let cmds = build(&scene);
        assert!(cmds.len() >= 2);
        match &cmds[0] {
            RenderCommand::DrawShadow { rect, .. } => {
                // Shadow rect should be offset by (5, 10) from (10, 10)
                assert!(
                    (rect.x - 15.0).abs() < 0.01,
                    "shadow x should be 15.0, got {}",
                    rect.x
                );
                assert!(
                    (rect.y - 20.0).abs() < 0.01,
                    "shadow y should be 20.0, got {}",
                    rect.y
                );
            }
            _ => panic!("expected DrawShadow"),
        }
    }

    #[test]
    fn test_pipeline_svg_to_command() {
        use crate::svg::SvgDocument;
        let mut scene = Scene::new();
        scene.add(Node::svg(crate::scene::SvgNode {
            rect: Rect::new(5.0, 5.0, 200.0, 200.0),
            document: std::sync::Arc::new(SvgDocument {
                elements: vec![],
                view_box: None,
                width: Some(200.0),
                height: Some(200.0),
                preserve_aspect: Default::default(),
            }),
            color: None,
            rotation: 0.0,
        }));
        let cmds = build(&scene);
        assert_eq!(cmds.len(), 1);
        match &cmds[0] {
            RenderCommand::DrawSvg { rect, .. } => {
                assert_eq!(rect.x, 5.0);
                assert_eq!(rect.y, 5.0);
                assert_eq!(rect.width, 200.0);
            }
            _ => panic!("expected DrawSvg"),
        }
    }

    #[test]
    fn test_pipeline_culls_zero_size_image() {
        let mut scene = Scene::new();
        scene.add(Node::image(crate::scene::ImageNode {
            rect: Rect::new(0.0, 0.0, 0.0, 50.0),
            handle: crate::resources::handle::ImageHandle::new(1),
            ..Default::default()
        }));
        let cmds = build(&scene);
        assert!(cmds.is_empty(), "zero-size image should be culled");
    }

    #[test]
    fn test_pipeline_rect_with_clip_path() {
        use crate::geometry::Path2D;
        use crate::scene::{ClipPath, ClipRule};
        let mut path = Path2D::new();
        path.move_to(0.0, 0.0);
        path.line_to(50.0, 0.0);
        path.line_to(50.0, 50.0);
        path.close();
        let mut scene = Scene::new();
        scene.add(Node {
            kind: NodeKind::Rect(RectNode {
                rect: Rect::new(0.0, 0.0, 100.0, 100.0),
                border_radius: [0.0; 4],
                border_width: 0.0,
                border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                material: Material::Solid,
                fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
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
        let cmds = build(&scene);
        // SetClipPath + FillRect + ResetClipPath
        assert_eq!(cmds.len(), 3);
        assert!(matches!(&cmds[0], RenderCommand::SetClipPath { .. }));
        assert!(matches!(&cmds[1], RenderCommand::FillRect { .. }));
        assert!(matches!(&cmds[2], RenderCommand::ResetClipPath));
    }
}
