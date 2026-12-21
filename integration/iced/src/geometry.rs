//! iced `canvas` geometry backend: records iced geometry (paths, images,
//! SVG documents, text) and bakes it into the bitras [`Scene`] at draw time.
//!
//! This is the bitras counterpart of `iced_tiny_skia::geometry` /
//! `iced_wgpu::geometry`. It implements [`geometry::Renderer`] for
//! [`BitrasRenderer`] so iced's `canvas` widget can paint through the
//! bitras scene graph instead of a backend-private recorder.
//!
//! # How it maps onto the scene graph
//!
//! A [`Frame`] accumulates [`DrawItem`]s. Each item carries its transform
//! and clip **in the frame's root coordinate space** (the space the frame
//! was created in). [`geometry::Renderer::draw_geometry`] composes the
//! renderer's current (`start_transformation`) transform on top -- mirroring
//! tiny-skia's `Item::Group(.., transformation)` -- and pushes plain nodes
//! into the scene:
//!
//! - paths (fill/stroke) -> `NodeKind::Path` with the frame transform as the
//!   node transform; the batcher bakes it into the geometry (D5),
//! - images -> `NodeKind::Image` with the bounds left untransformed and the
//!   composed transform as the node transform,
//! - SVG documents -> `NodeKind::Svg`, same convention,
//! - text -> a shaped `NodeKind::Text` when the frame transform is a uniform
//!   axis-aligned scale + translation (mirrors the tiny-skia fast path),
//!   otherwise one `NodeKind::Path` per glyph outline (via
//!   `Text::draw_with`); see "Text" below.
//!
//! # Clip semantics
//!
//! All clip rectangles are stored in the root frame's coordinate space and
//! converted to screen space exactly once, in `draw_geometry`, by mapping the
//! axis-aligned rect through the composed transform (`transformed_bounds`,
//! the same AABB approach tiny-skia uses for `clip_bounds * transformation`).
//!
//! - `draft(region)` creates a child frame with the region used verbatim --
//!   no transform is inherited and no intersection with the parent clip is
//!   performed (matches both reference backends).
//! - `paste(child)` folds the child into the parent: every child item's clip
//!   is intersected with the child's clip root. Items whose clip becomes
//!   empty are dropped. No transform is applied at paste time.
//! - At draw time the root clip bounds are applied as an additional
//!   intersection against every item's clip, so a canvas can never paint
//!   outside its bounds.
//!
//! A node whose world-space clip has zero area is skipped entirely.
//!
//! # Known limitations (vs. the reference backends)
//!
//! - Gradient fills on paths are supported (linear gradients, painted
//!   through the path's own stencil, like rect gradients). Gradients on
//!   strokes are dropped; only `(color, width)` survive, matching the rest
//!   of the canvas bridge. Solid and gradient fills honor the iced fill
//!   rule (`NonZero`/`EvenOdd`).
//! - Stroke `line_cap`, `line_join` and `line_dash` map onto the scene
//!   graph's `PathStroke` (caps and joins at corners, dash pattern via
//!   [`bitras_core::geometry::DashPattern`]). Dash arrays that fail
//!   validation degrade to a solid stroke. Stroke gradients still drop to
//!   the solid color.
//! - Text with a rotated, skewed, perspective or negatively-scaled frame
//!   transform, or with `Justified` horizontal alignment, is rendered as
//!   glyph outlines (tiny-skia makes the same trade-off). Everything else
//!   goes through a shaped `Text` node, like the other renderers.
//! - Rotated clips are conservative AABBs: a clip rect in a rotated frame
//!   clips the rotated axis-aligned bounds of the region, not the rotated
//!   region itself (same convention as the reference backends).

use std::sync::Arc;

use iced_core::{Point, Radians, Rectangle, Size, Vector};
use iced_graphics::cache::Cached;
use iced_graphics::geometry::{self, Fill, Image, Path, Svg};

use bitras_core::geometry::Path2D;
use bitras_core::geometry::Rect as BitrasRect;
use bitras_core::scene::{ClipRule, Node, NodeKind, PathNode, PathStroke, TextNode, TextWrap};

use crate::canvas::{fill_rule, path_stroke_from, path_to_path2d, solid_color, style_to_fill};
use crate::conversions::{
    to_bitras_color, to_font_descriptor, to_line_height, to_text_params, to_vertical_align,
};
use crate::image_render::draw_image_node;
use crate::renderer::{compose_transform, intersect_clip, transformed_bounds};
use crate::svg::push_svg_node;
use crate::BitrasRenderer;

mod convert;
mod frame_backend;
mod renderer_impl;

use convert::*;

const IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

/// Compose an outer transform with an item-local one.
///
/// `None` means "identity"; the result is `None` only when both are `None`.
fn compose_opt(outer: Option<[f32; 16]>, inner: Option<[f32; 16]>) -> Option<[f32; 16]> {
    match (outer, inner) {
        (None, None) => None,
        (Some(o), None) => Some(o),
        (None, Some(i)) => Some(i),
        (Some(o), Some(i)) => Some(compose_transform(Some(o), i)),
    }
}

/// A single recorded draw call. Clips and transforms are in the frame's
/// root coordinate space (see the module docs).
#[derive(Debug, Clone)]
enum DrawItem {
    Node(Box<Node>),
    Image {
        image: Image,
        bounds: Rectangle,
        transform: Option<[f32; 16]>,
        clip: Option<BitrasRect>,
    },
    Svg {
        svg: Svg,
        bounds: Rectangle,
        transform: Option<[f32; 16]>,
        clip: Option<BitrasRect>,
    },
}

impl DrawItem {
    fn clip(&self) -> Option<BitrasRect> {
        match self {
            Self::Node(node) => node.clip,
            Self::Image { clip, .. } | Self::Svg { clip, .. } => *clip,
        }
    }

    fn clip_mut(&mut self) -> &mut Option<BitrasRect> {
        match self {
            Self::Node(node) => &mut node.clip,
            Self::Image { clip, .. } | Self::Svg { clip, .. } => clip,
        }
    }

    fn transform(&self) -> Option<[f32; 16]> {
        match self {
            Self::Node(node) => node.transform,
            Self::Image { transform, .. } | Self::Svg { transform, .. } => *transform,
        }
    }
}

/// A recorded canvas frame, ready to be drawn with
/// [`geometry::Renderer::draw_geometry`].
///
/// Cheap to clone (items are shared via `Arc`).
#[derive(Debug, Clone)]
pub struct Geometry {
    items: Arc<[DrawItem]>,
    clip_bounds: Rectangle,
}

impl Geometry {
    /// The clip bounds recorded by the root frame.
    pub fn clip_bounds(&self) -> Rectangle {
        self.clip_bounds
    }
}

/// Cached form of [`Geometry`] (see `iced_graphics::cache::Cache`).
///
/// Caching is a pure `Arc` share: the group and previous cache are ignored,
/// matching the reference backends, which treat geometry caches as plain
/// immutable snapshots.
#[derive(Debug, Clone)]
pub struct CachedGeometry {
    items: Arc<[DrawItem]>,
    clip_bounds: Rectangle,
}

impl Cached for Geometry {
    type Cache = CachedGeometry;

    fn load(cache: &CachedGeometry) -> Self {
        Self {
            items: Arc::clone(&cache.items),
            clip_bounds: cache.clip_bounds,
        }
    }

    fn cache(
        self,
        _group: iced_graphics::cache::Group,
        _previous: Option<CachedGeometry>,
    ) -> CachedGeometry {
        CachedGeometry {
            items: self.items,
            clip_bounds: self.clip_bounds,
        }
    }
}

/// Frame backend implementing [`frame::Backend`] for bitras.
///
/// Mirrors `iced_tiny_skia::geometry::Frame`: transforms compose
/// parent-before-child, and `draft` creates a fresh frame with an identity
/// transform whose clip region is taken verbatim (no transform and no
/// intersection with the parent clip).
pub struct Frame {
    /// Root clip region of this frame, in the parent's coordinate space
    /// (identical to this frame's root space).
    clip_root: Rectangle,
    /// Current transform, mapping this frame's local coordinates into the
    /// root coordinate space.
    transform: [f32; 16],
    /// Saved transforms for `push_transform`/`pop_transform`.
    stack: Vec<[f32; 16]>,
    items: Vec<DrawItem>,
}

impl Frame {
    fn new_root(bounds: Rectangle) -> Self {
        Self {
            clip_root: bounds,
            transform: IDENTITY,
            stack: Vec::new(),
            items: Vec::new(),
        }
    }

    fn node_transform(&self) -> Option<[f32; 16]> {
        if is_identity(&self.transform) {
            None
        } else {
            Some(self.transform)
        }
    }

    fn current_clip(&self) -> BitrasRect {
        to_bitras_rect(self.clip_root)
    }

    fn push_path_node(
        &mut self,
        path: Path2D,
        fill: Option<bitras_core::scene::Fill>,
        stroke: Option<PathStroke>,
        fill_rule: ClipRule,
    ) {
        let transform = self.node_transform();
        let clip = Some(self.current_clip());
        self.items.push(DrawItem::Node(Box::new(Node {
            transform,
            opacity: 1.0,
            clip,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Path(PathNode {
                path,
                fill,
                stroke,
                fill_rule,
            }),
        })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use bitras_core::color::Color as BitrasColor;

    use iced_core::image;
    use iced_core::{Color, Transformation};
    use iced_graphics::cache::Group;
    use iced_graphics::geometry::Renderer as _;

    #[cfg(feature = "software")]
    use bitras_core::backend::RenderBackend;
    #[cfg(feature = "software")]
    use bitras_software::SoftwareBackend;

    fn red() -> Color {
        Color::from_rgb(1.0, 0.0, 0.0)
    }

    #[test]
    fn fill_rectangle_becomes_path_node() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.fill_rectangle(Point::new(2.0, 3.0), Size::new(8.0, 8.0), red());
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].transform, None);
        // The frame clip is applied verbatim (no transform).
        assert_eq!(nodes[0].clip, Some(BitrasRect::new(0.0, 0.0, 20.0, 20.0)));
        match &nodes[0].kind {
            NodeKind::Path(path) => {
                assert_eq!(
                    path.fill,
                    Some(bitras_core::scene::Fill::Color(BitrasColor::rgba(
                        1.0, 0.0, 0.0, 1.0
                    )))
                );
                assert_eq!(path.stroke, None);
                assert_eq!(path.fill_rule, ClipRule::NonZero);
            }
            other => panic!("expected Path node, got {other:?}"),
        }
    }

    #[test]
    fn fill_rule_evenodd_is_preserved() {
        use iced_graphics::geometry::fill::Rule;
        use iced_graphics::geometry::{Fill, Style};

        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.fill(
            &Path::rectangle(Point::new(0.0, 0.0), Size::new(4.0, 4.0)),
            Fill {
                style: Style::Solid(red()),
                rule: Rule::EvenOdd,
            },
        );
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        match &r.scene().nodes[0].kind {
            NodeKind::Path(path) => assert_eq!(path.fill_rule, ClipRule::EvenOdd),
            other => panic!("expected Path node, got {other:?}"),
        }
    }

    #[test]
    fn gradient_fill_reaches_the_node() {
        use iced_graphics::geometry::Fill;
        use iced_graphics::gradient::Linear;
        let gradient = Linear::new(Point::new(0.0, 0.0), Point::new(20.0, 0.0))
            .add_stop(0.0, red())
            .add_stop(1.0, Color::from_rgb(0.0, 0.0, 1.0));

        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.fill(
            &Path::rectangle(Point::new(0.0, 0.0), Size::new(20.0, 20.0)),
            Fill::from(gradient),
        );
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        match &r.scene().nodes[0].kind {
            NodeKind::Path(path) => match &path.fill {
                Some(bitras_core::scene::Fill::Gradient(bitras_core::color::Gradient::Linear(
                    l,
                ))) => {
                    assert_eq!(l.start, (0.0, 0.0));
                    assert_eq!(l.end, (20.0, 0.0));
                    assert_eq!(l.stops.len(), 2);
                }
                ref other => panic!("expected gradient fill, got {other:?}"),
            },
            other => panic!("expected Path node, got {other:?}"),
        }
    }

    #[test]
    fn frame_transforms_compose_into_node_transform() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.translate(Vector::new(4.0, 5.0));
        frame.scale(2.0);
        frame.fill_rectangle(Point::new(0.0, 0.0), Size::new(2.0, 2.0), red());
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        // translate(4, 5) * scale(2), column-major.
        let expected = [
            2.0, 0.0, 0.0, 0.0, //
            0.0, 2.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            4.0, 5.0, 0.0, 1.0,
        ];
        assert_eq!(nodes[0].transform, Some(expected));
    }

    #[test]
    fn draw_geometry_applies_renderer_transform_as_outer() {
        let mut r = BitrasRenderer::new();
        iced_core::Renderer::start_transformation(&mut r, Transformation::translate(10.0, 5.0));
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.fill_rectangle(Point::new(0.0, 0.0), Size::new(4.0, 4.0), red());
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        assert_eq!(
            nodes[0].transform,
            Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                10.0, 5.0, 0.0, 1.0,
            ])
        );
        // Both the root clip and the item clip land on the translated rect.
        assert_eq!(nodes[0].clip, Some(BitrasRect::new(10.0, 5.0, 20.0, 20.0)));
    }

    #[test]
    fn with_clip_clips_items_to_region() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.with_clip(
            Rectangle::new(Point::new(6.0, 6.0), Size::new(4.0, 4.0)),
            |f| {
                f.fill_rectangle(Point::new(0.0, 0.0), Size::new(100.0, 100.0), red());
            },
        );
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].clip, Some(BitrasRect::new(6.0, 6.0, 4.0, 4.0)));
    }

    #[test]
    fn with_clip_ignores_parent_transform() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.translate(Vector::new(10.0, 10.0));
        frame.with_clip(
            Rectangle::new(Point::new(2.0, 3.0), Size::new(4.0, 4.0)),
            |f| {
                f.fill_rectangle(Point::new(0.0, 0.0), Size::new(2.0, 2.0), red());
            },
        );
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        // tiny-skia semantics: the draft frame starts with an identity
        // transform; the parent's transform does not leak into it.
        assert_eq!(nodes[0].transform, None);
        assert_eq!(nodes[0].clip, Some(BitrasRect::new(2.0, 3.0, 4.0, 4.0)));
    }

    #[test]
    fn with_clip_drops_items_clipped_to_nothing() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.with_clip(
            Rectangle::new(Point::new(0.0, 0.0), Size::new(0.0, 10.0)),
            |f| {
                f.fill_rectangle(Point::new(0.0, 0.0), Size::new(2.0, 2.0), red());
            },
        );
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        assert!(r.scene().nodes.is_empty());
    }

    #[test]
    fn zero_area_root_frame_draws_nothing() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::with_bounds(
            &r,
            Rectangle::new(Point::ORIGIN, Size::new(0.0, 10.0)),
        );
        frame.fill_rectangle(Point::new(0.0, 0.0), Size::new(0.0, 10.0), red());
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        assert!(r.scene().nodes.is_empty());
    }

    #[test]
    fn stroke_rectangle_produces_stroked_path_node() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.stroke_rectangle(
            Point::new(1.0, 1.0),
            Size::new(6.0, 6.0),
            iced_graphics::geometry::Stroke::default()
                .with_color(red())
                .with_width(2.0),
        );
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        match &nodes[0].kind {
            NodeKind::Path(path) => {
                assert_eq!(path.fill, None);
                assert_eq!(
                    path.stroke,
                    Some(PathStroke::solid(
                        BitrasColor::rgba(1.0, 0.0, 0.0, 1.0),
                        2.0
                    ))
                );
            }
            other => panic!("expected Path node, got {other:?}"),
        }
    }

    #[test]
    fn geometry_cache_roundtrip() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.fill_rectangle(Point::new(1.0, 1.0), Size::new(4.0, 4.0), red());
        let geometry = frame.into_geometry();
        let clip_bounds = geometry.clip_bounds();

        let cached = geometry.cache(Group::unique(), None);
        let loaded = Geometry::load(&cached);
        assert_eq!(loaded.clip_bounds(), clip_bounds);

        r.draw_geometry(loaded);
        assert_eq!(r.scene().nodes.len(), 1);
    }

    #[test]
    fn draw_image_item_reaches_scene() {
        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_rgba(1, 1, vec![255, 0, 0, 255]);
        let img = image::Image::new(handle);
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(10.0, 10.0));
        frame.draw_image(
            Rectangle::new(Point::new(1.0, 2.0), Size::new(4.0, 4.0)),
            img,
        );
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        match &nodes[0].kind {
            NodeKind::Image(node) => {
                assert_eq!(node.rect, BitrasRect::new(1.0, 2.0, 4.0, 4.0));
            }
            other => panic!("expected Image node, got {other:?}"),
        }
    }

    fn canvas_text(content: &str, size: f32) -> geometry::Text {
        geometry::Text {
            content: content.to_string(),
            position: Point::new(4.0, 5.0),
            max_width: f32::INFINITY,
            color: red(),
            size: iced_core::Pixels(size),
            line_height: iced_core::text::LineHeight::default(),
            font: iced_core::Font::DEFAULT,
            align_x: iced_core::alignment::Horizontal::Left.into(),
            align_y: iced_core::alignment::Vertical::Top,
            shaping: iced_core::text::Shaping::Basic,
            wrapping: iced_core::text::Wrapping::default(),
            ellipsis: iced_core::text::Ellipsis::default(),
        }
    }

    fn text_node_at(r: &BitrasRenderer, index: usize) -> &bitras_core::scene::TextNode {
        match &r.scene().nodes[index].kind {
            NodeKind::Text(node) => node,
            other => panic!("expected Text node, got {other:?}"),
        }
    }

    #[test]
    fn fill_text_emits_text_node() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(100.0, 30.0));
        frame.fill_text(canvas_text("Hi", 16.0));
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].transform, None);
        assert_eq!(nodes[0].clip, Some(BitrasRect::new(0.0, 0.0, 100.0, 30.0)));
        let text = text_node_at(&r, 0);
        // Unbounded width: the rect is a zero-size anchor at `position`.
        assert_eq!(text.rect, BitrasRect::new(4.0, 5.0, 0.0, 0.0));
        assert_eq!(text.font_size, 16.0);
        assert_eq!(text.wrapping, bitras_core::scene::TextWrap::None);
        assert_eq!(text.horizontal_align, bitras_core::scene::TextAlign::Left);
        assert_eq!(text.vertical_align, bitras_core::scene::VerticalAlign::Top);
    }

    #[test]
    fn pop_transform_on_empty_stack_is_noop_not_panic() {
        use iced_graphics::geometry::frame::Backend as _;

        let mut frame = Frame::new_root(Rectangle {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        });
        let before = frame.transform;
        frame.pop_transform();
        assert_eq!(frame.transform, before);

        // Balanced push/pop still restores the saved transform.
        frame.push_transform();
        frame.translate(Vector::new(5.0, 5.0));
        frame.pop_transform();
        assert_eq!(frame.transform, before);
        // A second pop (underflow again) stays a no-op.
        frame.pop_transform();
        assert_eq!(frame.transform, before);
    }

    #[test]
    fn fill_text_bakes_uniform_scale_into_font_size() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(100.0, 100.0));
        frame.push_transform();
        frame.translate(Vector::new(7.0, 9.0));
        frame.scale(2.0);
        frame.fill_text(canvas_text("Hi", 16.0));
        frame.pop_transform();
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        // Scale is baked into the font size; the node itself is untransformed.
        assert_eq!(nodes[0].transform, None);
        let text = text_node_at(&r, 0);
        assert_eq!(text.font_size, 32.0);
        // mapped = translate o scale applied to the anchor point (4, 5).
        assert_eq!(text.rect, BitrasRect::new(15.0, 19.0, 0.0, 0.0));
    }

    #[test]
    fn fill_text_finite_max_width_sets_bounded_rect() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(200.0, 100.0));
        let mut text = canvas_text("Hi", 16.0);
        text.max_width = 80.0;
        text.align_x = iced_core::alignment::Horizontal::Right.into();
        frame.fill_text(text);
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 1);
        let text = text_node_at(&r, 0);
        // Bounded: the rect keeps the max width, right edge at the anchor.
        assert_eq!(text.rect, BitrasRect::new(4.0 - 80.0, 5.0, 80.0, 0.0));
        assert_eq!(text.wrapping, bitras_core::scene::TextWrap::Word);
        assert_eq!(text.horizontal_align, bitras_core::scene::TextAlign::Right);
    }

    #[test]
    fn fill_text_center_anchors_box() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(200.0, 100.0));
        let mut text = canvas_text("Hi", 16.0);
        text.max_width = 80.0;
        text.align_x = iced_core::alignment::Horizontal::Center.into();
        frame.fill_text(text);
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let text = text_node_at(&r, 0);
        assert_eq!(text.rect, BitrasRect::new(4.0 - 40.0, 5.0, 80.0, 0.0));
        assert_eq!(text.horizontal_align, bitras_core::scene::TextAlign::Center);
    }

    #[test]
    fn fill_text_with_rotation_falls_back_to_outlines() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(100.0, 100.0));
        frame.rotate(iced_core::Radians(std::f32::consts::FRAC_PI_4));
        frame.fill_text(canvas_text("Hi", 16.0));
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        // Rotated text keeps the glyph-outline path.
        assert!(!r.scene().nodes.is_empty());
        for node in &r.scene().nodes {
            assert!(
                matches!(node.kind, NodeKind::Path(_)),
                "expected outline node"
            );
        }
    }

    #[test]
    fn fill_text_justified_falls_back_to_outlines() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(100.0, 100.0));
        let mut text = canvas_text("Hi", 16.0);
        text.align_x = iced_core::text::Alignment::Justified;
        frame.fill_text(text);
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        assert!(!r.scene().nodes.is_empty());
        for node in &r.scene().nodes {
            assert!(
                matches!(node.kind, NodeKind::Path(_)),
                "expected outline node"
            );
        }
    }

    #[test]
    fn fill_text_bottom_anchor_maps_to_zero_height() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(100.0, 100.0));
        let mut text = canvas_text("Hi", 16.0);
        text.align_y = iced_core::alignment::Vertical::Bottom;
        frame.fill_text(text);
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let text = text_node_at(&r, 0);
        assert_eq!(text.rect.y, 5.0);
        assert_eq!(text.rect.height, 0.0);
        assert_eq!(
            text.vertical_align,
            bitras_core::scene::VerticalAlign::Bottom
        );
    }

    #[test]
    fn fill_text_absolute_line_height_is_scaled() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(100.0, 100.0));
        frame.scale(2.0);
        let mut text = canvas_text("Hi", 16.0);
        text.line_height = iced_core::text::LineHeight::Absolute(iced_core::Pixels(10.0));
        frame.fill_text(text);
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let text = text_node_at(&r, 0);
        assert_eq!(text.line_height, Some(20.0));
    }

    #[test]
    fn canvas_widget_flow_restores_outer_transform() {
        // Mirrors `iced_widget::canvas::Canvas::draw`: the widget wraps the
        // draws in `with_translation(Vector(bounds.x, bounds.y))` and the
        // transform must be restored when the closure returns.
        use iced_core::renderer::Renderer as _;

        let mut r = BitrasRenderer::new();
        r.with_translation(Vector::new(7.0, 9.0), |r| {
            let mut frame = iced_graphics::geometry::Frame::new(r, Size::new(20.0, 20.0));
            frame.fill_rectangle(Point::new(0.0, 0.0), Size::new(4.0, 4.0), red());
            let geometry = frame.into_geometry();
            r.draw_geometry(geometry);
        });

        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(20.0, 20.0));
        frame.fill_rectangle(Point::new(0.0, 0.0), Size::new(2.0, 2.0), red());
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let nodes = &r.scene().nodes;
        assert_eq!(nodes.len(), 2);
        assert_eq!(
            nodes[0].transform,
            Some([
                1.0, 0.0, 0.0, 0.0, //
                0.0, 1.0, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                7.0, 9.0, 0.0, 1.0,
            ])
        );
        assert_eq!(nodes[0].clip, Some(BitrasRect::new(7.0, 9.0, 20.0, 20.0)));
        // The second draw happens after `with_translation` restored the
        // identity transform.
        assert_eq!(nodes[1].transform, None);
        assert_eq!(nodes[1].clip, Some(BitrasRect::new(0.0, 0.0, 20.0, 20.0)));
    }

    #[cfg(feature = "software")]
    #[test]
    fn fill_text_end_to_end_pixels() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(64.0, 32.0));
        frame.fill_text(canvas_text("Hi", 24.0));
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let cmds = bitras_core::render_graph::build(r.scene());
        let mut backend = SoftwareBackend::new(64, 32).expect("backend");
        backend.begin_frame();
        backend.execute(&cmds);
        let (_, _, px) = backend.pixels();
        let ink = px.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
        assert!(ink > 0, "canvas text should rasterize some pixels");
    }

    #[cfg(feature = "software")]
    #[test]
    fn fill_text_clip_masks_ink_outside_region() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(64.0, 32.0));
        // The text anchors at (4, 5); clipping to the bottom-right quadrant
        // leaves no room for its ink, which must then be fully masked out.
        frame.with_clip(
            Rectangle::new(Point::new(40.0, 16.0), Size::new(24.0, 16.0)),
            |f| f.fill_text(canvas_text("Hi", 20.0)),
        );
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let cmds = bitras_core::render_graph::build(r.scene());
        let mut backend = SoftwareBackend::new(64, 32).expect("backend");
        backend.begin_frame();
        backend.execute(&cmds);
        let (_, _, px) = backend.pixels();
        let ink = px.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
        assert_eq!(ink, 0, "glyph ink outside the clip mask must not paint");
    }

    #[cfg(feature = "software")]
    #[test]
    fn fill_rectangle_end_to_end_pixels() {
        let mut r = BitrasRenderer::new();
        let mut frame = iced_graphics::geometry::Frame::new(&r, Size::new(10.0, 10.0));
        frame.fill_rectangle(Point::new(0.0, 0.0), Size::new(10.0, 10.0), red());
        let geometry = frame.into_geometry();
        r.draw_geometry(geometry);

        let cmds = bitras_core::render_graph::build(r.scene());
        let mut backend = SoftwareBackend::new(10, 10).expect("backend");
        backend.begin_frame();
        backend.execute(&cmds);
        let (w, h, px) = backend.pixels();
        assert_eq!((w, h), (10, 10));
        let i = ((5 * w + 5) * 4) as usize;
        assert_eq!(&px[i..i + 4], &[255, 0, 0, 255]);
    }
}
