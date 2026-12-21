use crate::color::GradientSpread;
use crate::geometry::Rect;
use crate::scene::{Fill, Material, Node, NodeKind, RectNode, Scene};

/// Optimizes a [`Scene`] by eliminating redundant nodes before batching.
pub struct Optimizer;

impl Default for Optimizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Optimizer {
    pub fn new() -> Self {
        Self
    }

    /// Run all optimization passes on a scene.
    pub fn optimize(&mut self, scene: &Scene) -> Scene {
        let mut out = Scene::new();
        for node in &scene.nodes {
            if let Some(optimized) = self.optimize_node(node) {
                out.nodes.push(optimized);
            }
        }
        // F-070 (#59): occlusion culling -- drop nodes fully covered
        // by a later opaque axis-aligned rect.
        out.nodes = cull_occluded(out.nodes);
        // Passes only remove (cull) -- never synthesize: output is bounded
        // by input (D5 invariant).
        debug_assert!(
            out.nodes.len() <= scene.nodes.len(),
            "optimizer must not grow the scene"
        );
        out
    }

    fn optimize_node(&self, node: &Node) -> Option<Node> {
        match &node.kind {
            NodeKind::Rect(rect_node) => self.optimize_rect(node, rect_node),
            NodeKind::Text(text_node) => self.optimize_text(node, text_node),
            NodeKind::Image(image_node) => self.optimize_image(node, image_node),
            NodeKind::Svg(_svg_node) => {
                // SVG nodes are always visible (they have their own bounding box)
                if self.needs_mutation(node) {
                    Some(self.clear_identity_transform(node))
                } else {
                    Some(node.clone())
                }
            }
            NodeKind::Path(_path_node) => {
                // Paths are always visible (may be stroked/filled with nonzero
                // coverage). Just clear an identity transform if present.
                if self.needs_mutation(node) {
                    Some(self.clear_identity_transform(node))
                } else {
                    Some(node.clone())
                }
            }
            NodeKind::Group(group) => {
                // F-265: optimize children recursively; the group
                // itself follows the leaf identity-transform policy.
                let mut out = node.clone();
                let mut children = Vec::with_capacity(group.children.len());
                for child in &group.children {
                    if let Some(c) = self.optimize_node(child) {
                        children.push(c);
                    }
                }
                out.kind = NodeKind::Group(crate::scene::GroupNode { children });
                if self.needs_mutation(node) {
                    Some(self.clear_identity_transform(&out))
                } else {
                    Some(out)
                }
            }
        }
    }

    /// Returns true if the node has an identity transform that should be cleared.
    fn has_identity_transform(&self, node: &Node) -> bool {
        node.transform.as_ref().is_some_and(is_identity)
    }

    /// Returns true if the node needs any modification (only identity transform for now).
    fn needs_mutation(&self, node: &Node) -> bool {
        self.has_identity_transform(node)
    }

    /// Clear identity transform, cloning only if needed.
    fn clear_identity_transform(&self, node: &Node) -> Node {
        if self.has_identity_transform(node) {
            let mut n = node.clone();
            n.transform = None;
            n
        } else {
            node.clone()
        }
    }

    fn optimize_rect(&self, node: &Node, rect_node: &RectNode) -> Option<Node> {
        // Glass surfaces sample the live backdrop and always tint on top -- they
        // are never "transparent", even when the fill color itself is alpha 0.
        if matches!(
            rect_node.material,
            Material::Glass { .. } | Material::LitGlass { .. }
        ) {
            return Some(self.clear_identity_transform(node));
        }

        // Skip fully transparent fills with no border and no shadow (nothing to draw)
        if rect_node.shadow.is_none() {
            match &rect_node.fill {
                Fill::Color(c) if c.a == 0.0 && rect_node.border_width == 0.0 => return None,
                // Cull gradients where all stops are transparent
                Fill::Gradient(g) if rect_node.border_width == 0.0 && !g.is_visible() => {
                    return None
                }
                _ => {}
            }
        }

        // Only clone if we need to mutate (clear identity transform)
        if self.needs_mutation(node) {
            Some(self.clear_identity_transform(node))
        } else {
            Some(node.clone())
        }
    }

    fn optimize_text(&self, node: &Node, text_node: &crate::scene::TextNode) -> Option<Node> {
        // Skip empty text only when it carries no direction. An RTL node whose
        // shaped run is empty still represents logical whitespace that affects
        // bidi order, so it must NOT be pruned here.
        if text_node.direction != crate::scene::TextDirection::Rtl && !text_has_content(text_node) {
            return None;
        }
        // Skip fully transparent text -- considering every paint
        // source, not just the base colour: opaque span overrides,
        // a visible gradient fill, or a pattern fill keep the node
        // alive even when `color` itself is transparent (audit:
        // commands=0 for spans/gradient text over a transparent
        // base colour).
        if !text_paint_visible(text_node) {
            return None;
        }
        // Skip text that has no horizontal room in a *bounded* (wrapping)
        // layout -- iced collapses hidden widgets to zero-width bounds, and
        // cosmic has no meaningful layout at width 0. Zero *height* never
        // culls: canvas text anchored at a point (Top/Center/Bottom) is
        // zero-height by design and still paints its ink. Unbounded
        // (wrapping == None) anchored text is also zero-area by design.
        if text_node.wrapping != crate::scene::TextWrap::None
            && !(text_node.rect.width > 0.0 && text_node.rect.width.is_finite())
        {
            return None;
        }
        if self.needs_mutation(node) {
            Some(self.clear_identity_transform(node))
        } else {
            Some(node.clone())
        }
    }

    fn optimize_image(&self, node: &Node, image_node: &crate::scene::ImageNode) -> Option<Node> {
        if image_node.rect.width <= 0.0 || image_node.rect.height <= 0.0 {
            return None;
        }
        if self.needs_mutation(node) {
            Some(self.clear_identity_transform(node))
        } else {
            Some(node.clone())
        }
    }
}

mod cull;

use cull::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{Color, Gradient, GradientStop, LinearGradient};
    use crate::geometry::Rect;
    use crate::scene::{TextDirection, TextNode};

    #[test]
    fn test_is_identity_true() {
        let m: [f32; 16] = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        assert!(is_identity(&m));
    }

    #[test]
    fn test_is_identity_false() {
        let m: [f32; 16] = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0, 0.0, 0.0, 1.0,
        ];
        assert!(!is_identity(&m));
    }

    #[test]
    fn test_optimizer_removes_identity_transform() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(Node {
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
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1);
        assert!(
            out.nodes[0].transform.is_none(),
            "identity transform should be removed"
        );
    }

    #[test]
    fn test_optimizer_skips_fully_transparent() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: None,
        }));
        let out = opt.optimize(&scene);
        assert_eq!(
            out.nodes.len(),
            0,
            "fully transparent rect should be removed"
        );
    }

    #[test]
    fn test_optimizer_preserves_gradient() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Gradient(Gradient::Linear(LinearGradient {
                spread: crate::color::GradientSpread::Pad,
                interp: crate::color::InterpSpace::Srgb,
                start: (0.0, 0.0),
                end: (10.0, 0.0),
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
        }));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1, "gradient should be preserved");
    }

    #[test]
    fn test_optimizer_removes_empty_text() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.add(Node::text(crate::scene::TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "".into(),
            font: crate::resources::handle::FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: crate::scene::TextAlign::Left,
            vertical_align: crate::scene::VerticalAlign::Top,
            direction: TextDirection::default(),
            ..TextNode::default()
        }));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 0, "empty text should be removed");
    }

    #[test]
    fn test_optimizer_removes_transparent_text() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.add(Node::text(crate::scene::TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "Hello".into(),
            font: crate::resources::handle::FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            horizontal_align: crate::scene::TextAlign::Left,
            vertical_align: crate::scene::VerticalAlign::Top,
            direction: TextDirection::default(),
            ..TextNode::default()
        }));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 0, "transparent text should be removed");
    }

    #[test]
    fn test_optimizer_keeps_span_and_gradient_text_over_transparent_base() {
        use crate::scene::TextSpan;
        let text_node = |color: Color| crate::scene::TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "Hello".into(),
            font: crate::resources::handle::FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color,
            horizontal_align: crate::scene::TextAlign::Left,
            vertical_align: crate::scene::VerticalAlign::Top,
            direction: TextDirection::default(),
            ..TextNode::default()
        };
        let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        let mut opt = Optimizer::new();
        // Opaque span override over transparent base: kept.
        let mut with_span = text_node(clear);
        with_span.spans = vec![TextSpan {
            text: "Hello".into(),
            color: Some(red),
            ..Default::default()
        }];
        let mut scene = Scene::new();
        scene.add(Node::text(with_span));
        assert_eq!(opt.optimize(&scene).nodes.len(), 1, "span paint keeps node");
        // Visible gradient fill over transparent base: kept.
        let mut with_grad = text_node(clear);
        with_grad.gradient_fill = Some(crate::color::Gradient::Linear(
            crate::color::LinearGradient {
                spread: crate::color::GradientSpread::Pad,
                interp: crate::color::InterpSpace::Srgb,
                start: (0.0, 0.0),
                end: (100.0, 0.0),
                stops: vec![
                    crate::color::GradientStop {
                        offset: 0.0,
                        color: red,
                    };
                    2
                ],
                dither: false,
            },
        ));
        let mut scene = Scene::new();
        scene.add(Node::text(with_grad));
        assert_eq!(
            opt.optimize(&scene).nodes.len(),
            1,
            "gradient paint keeps node"
        );
    }

    #[test]
    fn test_optimizer_keeps_text_with_shadow_outline_or_spans_only() {
        use crate::scene::{TextOutline, TextShadow, TextSpan};
        let base = || crate::scene::TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "Hi".into(),
            font: crate::resources::handle::FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            horizontal_align: crate::scene::TextAlign::Left,
            vertical_align: crate::scene::VerticalAlign::Top,
            direction: TextDirection::default(),
            ..TextNode::default()
        };
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        let mut with_shadow = base();
        with_shadow.shadow = Some(TextShadow {
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            offset: (1.0, 1.0),
        });
        scene.add(Node::text(with_shadow));
        let mut with_outline = base();
        with_outline.outline = Some(TextOutline {
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            width: 2.0,
        });
        scene.add(Node::text(with_outline));
        let mut spans_only = base();
        spans_only.text.clear();
        spans_only.spans = vec![TextSpan {
            text: "Rich".into(),
            color: Some(Color::rgba(0.0, 0.0, 1.0, 1.0)),
            ..Default::default()
        }];
        scene.add(Node::text(spans_only));
        let out = opt.optimize(&scene);
        assert_eq!(
            out.nodes.len(),
            3,
            "shadow, outline and spans-only text must all survive"
        );
        // Zero-width outline is not a visible paint source.
        let mut scene = Scene::new();
        let mut zero_outline = base();
        zero_outline.outline = Some(TextOutline {
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            width: 0.0,
        });
        scene.add(Node::text(zero_outline));
        assert!(opt.optimize(&scene).nodes.is_empty());
    }

    #[test]
    fn test_optimizer_removes_zero_size_image() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.add(Node::image(crate::scene::ImageNode {
            rect: Rect::new(0.0, 0.0, 0.0, 50.0),
            handle: crate::resources::handle::ImageHandle::new(1),
            ..Default::default()
        }));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 0, "zero-width image should be removed");
    }

    #[test]
    fn test_optimizer_preserves_valid_text() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.add(Node::text(crate::scene::TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "Hello".into(),
            font: crate::resources::handle::FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: crate::scene::TextAlign::Left,
            vertical_align: crate::scene::VerticalAlign::Top,
            direction: TextDirection::default(),
            ..TextNode::default()
        }));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1, "valid text should be preserved");
    }

    #[test]
    fn test_optimizer_retains_rtl_whitespace() {
        // An RTL node whose shaped run is empty still carries logical
        // whitespace that affects bidi order -- it must survive pruning.
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.add(Node::text(crate::scene::TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: " ".into(),
            font: crate::resources::handle::FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: crate::scene::TextAlign::Left,
            vertical_align: crate::scene::VerticalAlign::Top,
            direction: TextDirection::Rtl,
            ..TextNode::default()
        }));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1, "RTL whitespace node must be retained");
        match &out.nodes[0].kind {
            NodeKind::Text(t) => assert_eq!(t.direction, TextDirection::Rtl),
            _ => panic!("expected text node"),
        }
    }

    #[test]
    fn test_optimizer_prunes_empty_text_without_direction() {
        // Auto/Ltr empty text is genuinely nothing visible -> pruned as before.
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.add(Node::text(crate::scene::TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "".into(),
            font: crate::resources::handle::FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: crate::scene::TextAlign::Left,
            vertical_align: crate::scene::VerticalAlign::Top,
            direction: TextDirection::Auto,
            ..TextNode::default()
        }));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 0, "Auto empty text should still be pruned");
    }

    #[test]
    fn test_optimizer_preserves_transparent_fill_with_border() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 2.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: None,
        }));
        let out = opt.optimize(&scene);
        assert_eq!(
            out.nodes.len(),
            1,
            "transparent fill with border should be preserved"
        );
    }

    #[test]
    fn test_optimizer_preserves_glass() {
        // Glass samples the live backdrop: a glass node with a transparent
        // fill, no border, and no shadow must still be preserved (T2).
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 80.0),
            border_radius: [12.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Glass {
                blur_radius: 10.0,
                tint: Color::rgba(1.0, 1.0, 1.0, 0.2),
            },
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: None,
        }));
        let out = opt.optimize(&scene);
        assert_eq!(
            out.nodes.len(),
            1,
            "glass with transparent fill must NOT be culled"
        );
    }

    #[test]
    fn test_optimizer_preserves_non_identity_transform() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(Node {
            transform: Some([
                2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 20.0, 0.0, 1.0,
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
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1);
        assert!(
            out.nodes[0].transform.is_some(),
            "non-identity transform should be preserved"
        );
    }

    #[test]
    fn test_optimizer_removes_zero_width_bounded_text() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.add(Node::text(crate::scene::TextNode {
            rect: Rect::new(0.0, 0.0, 0.0, 20.0),
            text: "Hello".into(),
            font: crate::resources::handle::FontDescriptor::new("sans", 400, 0),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: crate::scene::TextAlign::Left,
            vertical_align: crate::scene::VerticalAlign::Top,
            direction: TextDirection::default(),
            // Bounded (wrapping) zero-width layout boxes can paint nothing.
            wrapping: crate::scene::TextWrap::Word,
            ..TextNode::default()
        }));
        let out = opt.optimize(&scene);
        assert_eq!(
            out.nodes.len(),
            0,
            "zero-width bounded text should be removed"
        );
    }

    #[test]
    fn test_optimizer_keeps_zero_area_anchored_text() {
        // Canvas-anchored (unbounded) text is a zero-area rect by design and
        // paints ink around its anchor -- it must survive the optimizer.
        // Likewise a zero-height bounded anchor (Top-anchored canvas text
        // with a finite max_width) paints below its y and is kept.
        for (wrapping, rect) in [
            (crate::scene::TextWrap::None, Rect::new(7.0, 9.0, 0.0, 0.0)),
            (crate::scene::TextWrap::None, Rect::new(7.0, 9.0, 80.0, 0.0)),
            (crate::scene::TextWrap::Word, Rect::new(7.0, 9.0, 80.0, 0.0)),
        ] {
            let mut opt = Optimizer::new();
            let mut scene = Scene::new();
            scene.add(Node::text(crate::scene::TextNode {
                rect,
                text: "Hello".into(),
                font: crate::resources::handle::FontDescriptor::new("sans", 400, 0),
                font_size: 16.0,
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                horizontal_align: crate::scene::TextAlign::Left,
                vertical_align: crate::scene::VerticalAlign::Top,
                direction: TextDirection::default(),
                wrapping,
                ..TextNode::default()
            }));
            let out = opt.optimize(&scene);
            assert_eq!(
                out.nodes.len(),
                1,
                "anchored text ({wrapping:?}, {rect:?}) must be kept"
            );
        }
    }

    #[test]
    fn test_optimizer_preserves_svg() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.add(Node::svg(crate::scene::SvgNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            document: std::sync::Arc::new(crate::svg::SvgDocument {
                elements: vec![],
                view_box: None,
                width: Some(100.0),
                height: Some(100.0),
                preserve_aspect: Default::default(),
            }),
            color: None,
            rotation: 0.0,
        }));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1, "SVG node should be preserved");
    }

    #[test]
    fn test_optimizer_clears_identity_transform_on_svg() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(Node {
            transform: Some([
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ]),
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Svg(crate::scene::SvgNode {
                rect: Rect::new(0.0, 0.0, 50.0, 50.0),
                document: std::sync::Arc::new(crate::svg::SvgDocument {
                    elements: vec![],
                    view_box: None,
                    width: Some(50.0),
                    height: Some(50.0),
                    preserve_aspect: Default::default(),
                }),
                color: None,
                rotation: 0.0,
            }),
        });
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1);
        assert!(
            out.nodes[0].transform.is_none(),
            "identity transform should be cleared from SVG"
        );
    }

    #[test]
    fn test_optimizer_removes_all_transparent_gradient() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Gradient(Gradient::Linear(LinearGradient {
                spread: crate::color::GradientSpread::Pad,
                interp: crate::color::InterpSpace::Srgb,
                start: (0.0, 0.0),
                end: (10.0, 0.0),
                stops: vec![
                    GradientStop {
                        offset: 0.0,
                        color: Color::rgba(1.0, 0.0, 0.0, 0.0),
                    };
                    2
                ],
                dither: false,
            })),
            shadow: None,
        }));
        let out = opt.optimize(&scene);
        assert_eq!(
            out.nodes.len(),
            0,
            "all-transparent gradient should be removed"
        );
    }

    #[test]
    fn test_optimizer_preserves_zero_size_image() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.add(Node::image(crate::scene::ImageNode {
            rect: Rect::new(0.0, 0.0, 50.0, 50.0),
            handle: crate::resources::handle::ImageHandle::new(1),
            ..Default::default()
        }));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1, "valid image should be preserved");
    }

    #[test]
    fn test_optimizer_preserves_rect_with_shadow() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: Some(crate::scene::Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.5),
                offset: (2.0, 2.0),
                blur_radius: 4.0,
                style: crate::scene::MaskStyle::Normal,
            }),
        }));
        let out = opt.optimize(&scene);
        assert_eq!(
            out.nodes.len(),
            1,
            "transparent fill with shadow should be preserved"
        );
    }

    // F-070 (#59): occlusion culling helpers.
    fn rect_node(rect: Rect, fill: Fill) -> Node {
        Node::rect(RectNode {
            rect,
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill,
            shadow: None,
        })
    }

    fn opaque(r: Rect) -> Node {
        rect_node(r, Fill::Color(Color::rgba(0.0, 0.0, 0.0, 1.0)))
    }

    #[test]
    fn test_occlusion_culls_fully_covered_rect() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(opaque(Rect::new(10.0, 10.0, 20.0, 20.0)));
        scene.nodes.push(opaque(Rect::new(0.0, 0.0, 100.0, 100.0)));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1, "inner rect hidden by later cover");
        match &out.nodes[0].kind {
            NodeKind::Rect(rn) => assert_eq!(rn.rect, Rect::new(0.0, 0.0, 100.0, 100.0)),
            _ => panic!("coverer expected"),
        }
    }

    #[test]
    fn test_occlusion_keeps_partial_and_translucent() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        // Partially covered: kept.
        scene.nodes.push(opaque(Rect::new(90.0, 10.0, 20.0, 20.0)));
        // Translucent coverer: never occludes.
        scene.nodes.push(rect_node(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.5)),
        ));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 2);
    }

    #[test]
    fn test_occlusion_rounded_coverer_does_not_cull() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(opaque(Rect::new(10.0, 10.0, 20.0, 20.0)));
        let mut cover = opaque(Rect::new(0.0, 0.0, 100.0, 100.0));
        if let NodeKind::Rect(rn) = &mut cover.kind {
            rn.border_radius = [8.0; 4];
        }
        scene.nodes.push(cover);
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 2, "rounded corners leak pixels");
    }

    #[test]
    fn test_occlusion_shadow_overflow_prevents_cull() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        let mut shadowed = opaque(Rect::new(10.0, 10.0, 20.0, 20.0));
        if let NodeKind::Rect(rn) = &mut shadowed.kind {
            rn.shadow = Some(crate::scene::Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.5),
                offset: (60.0, 0.0),
                blur_radius: 4.0,
                style: crate::scene::MaskStyle::Normal,
            });
        }
        scene.nodes.push(shadowed);
        scene.nodes.push(opaque(Rect::new(0.0, 0.0, 100.0, 100.0)));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 2, "shadow paints past the coverer");
    }

    #[test]
    fn test_occlusion_opaque_gradient_covers() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(opaque(Rect::new(10.0, 10.0, 20.0, 20.0)));
        let grad = crate::color::Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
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
        });
        scene.nodes.push(rect_node(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Fill::Gradient(grad),
        ));
        let out = opt.optimize(&scene);
        assert_eq!(out.nodes.len(), 1, "opaque gradient occludes");
    }

    #[test]
    fn test_occlusion_degenerate_gradient_does_not_cull() {
        let mut opt = Optimizer::new();
        let mut scene = Scene::new();
        scene.nodes.push(opaque(Rect::new(10.0, 10.0, 20.0, 20.0)));
        let grad = Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (50.0, 50.0),
            end: (50.0, 50.0),
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                };
                2
            ],
            dither: false,
        });
        scene.nodes.push(rect_node(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Fill::Gradient(grad),
        ));
        let out = opt.optimize(&scene);
        assert_eq!(
            out.nodes.len(),
            2,
            "degenerate gradient paints nothing and must not occlude"
        );
    }

    #[test]
    fn blurred_occluder_does_not_cull_victim() {
        use crate::scene::{MaskFilter, MaskStyle};
        let rect_node =
            |x: f32, y: f32, w: f32, h: f32, color: Color, mask: Option<MaskFilter>| Node {
                transform: None,
                opacity: 1.0,
                clip: None,
                clip_path: None,
                mask_filter: mask,
                kind: NodeKind::Rect(RectNode {
                    rect: Rect::new(x, y, w, h),
                    border_radius: [0.0; 4],
                    border_width: 0.0,
                    border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                    material: Material::Solid,
                    fill: Fill::Color(color),
                    shadow: None,
                }),
            };
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
        // Blurred occluder: victim must survive.
        let mut scene = Scene::new();
        scene.nodes.push(rect_node(0.0, 0.0, 20.0, 20.0, red, None));
        scene.nodes.push(rect_node(
            0.0,
            0.0,
            100.0,
            100.0,
            blue,
            Some(MaskFilter {
                blur_radius: 10.0,
                style: MaskStyle::Normal,
            }),
        ));
        let mut opt = Optimizer::new();
        assert_eq!(
            opt.optimize(&scene).nodes.len(),
            2,
            "blurred occluder must not cull"
        );
        // Control: sharp opaque occluder still culls.
        let mut scene2 = Scene::new();
        scene2
            .nodes
            .push(rect_node(0.0, 0.0, 20.0, 20.0, red, None));
        scene2
            .nodes
            .push(rect_node(0.0, 0.0, 100.0, 100.0, blue, None));
        let mut opt2 = Optimizer::new();
        assert_eq!(
            opt2.optimize(&scene2).nodes.len(),
            1,
            "sharp occluder still culls"
        );
    }

    #[test]
    fn blur_aware_culling_deep_inside_only() {
        // D-10: blur no longer refuses culling outright -- a victim
        // deep inside the blurred occluder's opaque interior (or a
        // blurred victim whose expanded halo is still contained)
        // is culled; edge cases are kept (halo would leak).
        use crate::scene::{MaskFilter, MaskStyle};
        let rect_node =
            |x: f32, y: f32, w: f32, h: f32, color: Color, mask: Option<MaskFilter>| Node {
                transform: None,
                opacity: 1.0,
                clip: None,
                clip_path: None,
                mask_filter: mask,
                kind: NodeKind::Rect(RectNode {
                    rect: Rect::new(x, y, w, h),
                    border_radius: [0.0; 4],
                    border_width: 0.0,
                    border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                    material: Material::Solid,
                    fill: Fill::Color(color),
                    shadow: None,
                }),
            };
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
        let blur10 = Some(MaskFilter {
            blur_radius: 10.0,
            style: MaskStyle::Normal,
        });
        // Extent = 3*10+2 = 32; opaque interior = 32..68.
        // Deep victim under blurred occluder: culled.
        let mut scene = Scene::new();
        scene
            .nodes
            .push(rect_node(40.0, 40.0, 20.0, 20.0, red, None));
        scene
            .nodes
            .push(rect_node(0.0, 0.0, 100.0, 100.0, blue, blur10));
        assert_eq!(
            Optimizer::new().optimize(&scene).nodes.len(),
            1,
            "deep victim under blurred occluder must cull"
        );
        // Victim crossing the translucent edge band: kept.
        let mut scene = Scene::new();
        scene
            .nodes
            .push(rect_node(20.0, 40.0, 20.0, 20.0, red, None));
        scene
            .nodes
            .push(rect_node(0.0, 0.0, 100.0, 100.0, blue, blur10));
        assert_eq!(
            Optimizer::new().optimize(&scene).nodes.len(),
            2,
            "edge victim under blurred occluder must survive"
        );
        // Blurred victim whose halo (8..92) fits inside a sharp
        // occluder: culled.
        let mut scene = Scene::new();
        scene
            .nodes
            .push(rect_node(40.0, 40.0, 20.0, 20.0, red, blur10));
        scene
            .nodes
            .push(rect_node(0.0, 0.0, 100.0, 100.0, blue, None));
        assert_eq!(
            Optimizer::new().optimize(&scene).nodes.len(),
            1,
            "contained blurred victim must cull"
        );
        // Blurred victim at the corner: halo escapes the occluder.
        let mut scene = Scene::new();
        scene
            .nodes
            .push(rect_node(0.0, 0.0, 20.0, 20.0, red, blur10));
        scene
            .nodes
            .push(rect_node(0.0, 0.0, 100.0, 100.0, blue, None));
        assert_eq!(
            Optimizer::new().optimize(&scene).nodes.len(),
            2,
            "escaping blurred victim must survive"
        );
    }
}
