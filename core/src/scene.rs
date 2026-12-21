use std::sync::Arc;

use crate::color::{Color, Gradient};
use crate::geometry::{DashPattern, Path2D, Rect, StrokeCap, StrokeJoin};
use crate::resources::handle::{FontDescriptor, ImageHandle};

/// A scene graph holding a list of render nodes for one frame.
#[derive(Debug, Clone)]
pub struct Scene {
    /// The nodes to render, in back-to-front order.
    pub nodes: Vec<Node>,
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    /// Create an empty scene.
    pub fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    /// Add a node to the scene (back-to-front order).
    pub fn add(&mut self, node: Node) {
        self.nodes.push(node);
    }

    /// Remove all nodes.
    pub fn clear(&mut self) {
        self.nodes.clear();
    }

    /// Number of nodes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// True if no nodes.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// A single render node with optional transform, opacity, clip, and kind.
#[derive(Debug, Clone)]
pub struct Node {
    /// Optional 4x4 transformation matrix (`[col0, col1, col2, col3]`).
    ///
    /// Nodes live on the z=0 plane. Matrices with a projective row
    /// (`m[3]`/`m[7]` non-zero) are divided by `w`: rects and paths get
    /// projected geometry clipped at the horizon; text, images and
    /// SVGs warp through `PushTransform` on the GPU backends (F-226,
    /// eval D-12) and through the affine part on the software backend
    /// (tiny-skia transforms are affine-only).
    pub transform: Option<[f32; 16]>,
    /// Opacity multiplier in [0.0, 1.0].
    pub opacity: f32,
    /// Optional clip rectangle (axis-aligned bounding box).
    pub clip: Option<Rect>,
    /// Optional advanced clip path (supersedes `clip` when set).
    pub clip_path: Option<ClipPath>,
    /// Generic mask filter (F-105, audit #42 remainder): blur the
    /// node's isolated rendering and style its alpha coverage
    /// (skia `MaskFilter` analog for arbitrary nodes, not just
    /// rect shadows). `None` = no filter.
    pub mask_filter: Option<MaskFilter>,
    /// The node content.
    pub kind: NodeKind,
}

impl Node {
    /// Create a rect node.
    pub fn rect(node: RectNode) -> Self {
        Self {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Rect(node),
        }
    }

    /// Create a text node.
    pub fn text(node: TextNode) -> Self {
        Self {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Text(node),
        }
    }

    /// Create an image node.
    pub fn image(node: ImageNode) -> Self {
        Self {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Image(node),
        }
    }

    /// Create an SVG node.
    pub fn svg(node: SvgNode) -> Self {
        Self {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Svg(node),
        }
    }

    /// Create a path node (filled, stroked, or both).
    pub fn path(node: PathNode) -> Self {
        Self {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Path(node),
        }
    }

    /// Create a group node wrapping `children` (F-265).
    pub fn group(children: Vec<Node>) -> Self {
        Self {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Group(GroupNode { children }),
        }
    }
}

/// The content type of a render node.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum NodeKind {
    /// Solid or gradient rectangle.
    Rect(RectNode),
    /// Text run.
    Text(TextNode),
    /// Raster image.
    Image(ImageNode),
    /// SVG vector graphic.
    Svg(SvgNode),
    /// Vector path (filled and/or stroked).
    Path(PathNode),
    /// Grouping node (F-265): children render under this node's
    /// transform/opacity/clip/mask-filter, child transforms compose
    /// parent-first in the batcher. Leaves stay flat/world-space.
    Group(GroupNode),
}

/// Children carried by a [`NodeKind::Group`] node.
#[derive(Debug, Clone)]
pub struct GroupNode {
    pub children: Vec<Node>,
}

/// Surface material used to render a rect's interior.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Material {
    /// Plain color/gradient fill -- no backdrop sampling.
    #[default]
    Solid,
    /// Frosted-glass surface: blurs the backdrop behind the rect, tints it,
    /// and applies a fresnel border over rounded corners.
    Glass {
        /// Gaussian blur radius in pixels applied to the backdrop.
        blur_radius: f32,
        /// Color multiplied (with its alpha) over the blurred backdrop.
        tint: Color,
    },
    /// Lit glass: the frosted-glass composite plus a GI-style
    /// incident-light fluence grid and glass optics (refraction
    /// thickness/bevel, IOR/dispersion, frost, Beer-Lambert absorption,
    /// and a normal-based Fresnel rim). `fluence == None` samples a
    /// uniform legacy rim of 1.0; the batcher builds a grid from
    /// `lights` when `fluence` is `None` and lights are present.
    ///
    /// This is a separate variant (not folded into `Glass`) so existing
    /// backends' exact legacy pixels are untouched until they opt in.
    LitGlass {
        /// Gaussian blur radius in pixels applied to the backdrop.
        blur_radius: f32,
        /// Color multiplied (with its alpha) over the blurred backdrop.
        tint: Color,
        /// Glass optics (see [`crate::lighting::GlassOptics`]).
        optics: crate::lighting::GlassOptics,
        /// Optional precomputed fluence grid over the panel. `None`
        /// means "derive at batch time" (or uniform 1.0 without lights).
        fluence: Option<crate::lighting::FluenceGrid>,
        /// Lights used to derive the fluence grid at batch time when
        /// `fluence` is `None`. Empty = uniform legacy rim.
        lights: Vec<LightSource>,
        /// Sphere lights for the physical slab's GGX highlights
        /// (only consumed when `optics.physical`). Empty = no highlights.
        glass_lights: Vec<crate::lighting::GlassLight>,
    },
}

/// A rectangle node with fill, border, and shadow.
#[derive(Debug, Clone)]
pub struct RectNode {
    /// Bounding rectangle.
    pub rect: Rect,
    /// Per-corner radii `[tl, tr, br, bl]`.
    pub border_radius: [f32; 4],
    /// Border stroke width.
    pub border_width: f32,
    /// Border stroke color.
    pub border_color: Color,
    /// Interior surface material (defaults to [`Material::Solid`]).
    pub material: Material,
    /// Interior fill (color or gradient).
    pub fill: Fill,
    /// Optional drop shadow.
    pub shadow: Option<Shadow>,
}

/// Fill style for a rectangle or a path.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)] // Gradient carries up to 16 stops; boxing would break the public match API
pub enum Fill {
    /// Solid color fill.
    Color(Color),
    /// Gradient fill.
    Gradient(Gradient),
    /// Raster image fill (F-075, audit #27 remainder;
    /// anyrender `Paint::Image`): the batcher tiles the image
    /// into the fill region with UV cells (see
    /// [`ImageRepeat`]), clipped by the rect/path geometry.
    /// `ClampToEdge` stretches to the region bounds.
    Image {
        /// Image handle (index into the global store).
        handle: crate::resources::handle::ImageHandle,
        /// Tiling beyond natural size.
        repeat: ImageRepeat,
        /// Sampling quality.
        filter: ImageFilter,
    },
    /// Pattern fill (F-094, audit #27 remainder): like
    /// [`Fill::Image`], but repeat tiles are scaled by
    /// `tile_scale` (destination units per source pixel;
    /// clamped 0.01..=64, non-finite -> 1).
    Pattern {
        /// Image handle (index into the global store).
        handle: crate::resources::handle::ImageHandle,
        /// Tiling beyond natural size.
        repeat: ImageRepeat,
        /// Sampling quality.
        filter: ImageFilter,
        /// Tile scale (1.0 = natural size, like `Fill::Image`).
        tile_scale: f32,
        /// Pattern affine (F-104, audit #27 remainder):
        /// `[a, b, c, d, e, f]` (SVG `matrix(a,b,c,d,e,f)`
        /// convention) mapping pattern space into the shape's
        /// local space with the pattern origin at the shape
        /// rect's top-left corner. `None` = identity. Singular or
        /// non-finite matrices are ignored (identity fallback).
        /// `patternUnits=objectBoundingBox` percent sizing remains
        /// SVG-document-only (F-025 clone path).
        transform: Option<[f32; 6]>,
    },
}

/// Generic mask filter for a whole node (F-105, audit #42
/// remainder): the node's content renders into an isolated layer,
/// blurred by `blur_radius`, with alpha styled per `style`
/// (Normal = plain blur both sides; Outer/Solid = interior alpha
/// plateaued to full; Inner = exterior zeroed). Honored on all
/// four backends (F-105..F-108); the declared limit is mask
/// styles on *nested* styled shadows compositing against the
/// main framebuffer on OpenGL (F-096).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskFilter {
    /// Gaussian blur radius in pixels.
    pub blur_radius: f32,
    /// Coverage style applied to the blurred alpha.
    pub style: MaskStyle,
}

/// A drop shadow.
#[derive(Debug, Clone, PartialEq)]
pub struct Shadow {
    /// Shadow color.
    pub color: Color,
    /// Offset `(dx, dy)`.
    pub offset: (f32, f32),
    /// Gaussian blur radius.
    pub blur_radius: f32,
    /// Mask blur style (F-067, audit #42; skia `MaskFilter` styles).
    pub style: MaskStyle,
}

/// Mask blur style for shadows (F-067; skia `kNormal/Solid/Outer/Inner`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaskStyle {
    /// Blurred shadow bleeding both sides of the edge (default).
    #[default]
    Normal,
    /// Blurred OUTSIDE only: interior stays fully opaque, no halo
    /// inside the rect (outer glow).
    Outer,
    /// Blurred INSIDE only: exterior fully transparent, interior
    /// edge softens (inner glow).
    Inner,
    /// Solid blur: like Normal but the interior plateau stays at
    /// full alpha even when blur exceeds the rect (no center fade).
    Solid,
}

mod filters;
mod text;

pub use text::{
    BlendMode, EllipsizeMode, ImageFilter, ImageRepeat, TextAlign, TextDirection, TextHinting,
    TextNode, TextOutline, TextShadow, TextSpan, TextWrap, VerticalAlign,
};

pub use filters::{
    layer_filter_kind, Convolve, Displacement, DisplacementMap, FilterGraph, FilterInput,
    FilterNode, FilterPrim, FilterRegion, LightSource, Lighting, MorphOp, Morphology, TurbType,
    Turbulence,
};

/// An image node referencing the global image store.
#[derive(Debug, Clone)]
pub struct ImageNode {
    /// Destination rectangle.
    pub rect: Rect,
    /// Image handle (index into global store).
    pub handle: ImageHandle,
    /// Rotation in radians about the destination rect center
    /// (iced `Image::rotation`; previously dropped).
    pub rotation: f32,
    /// Sampling filter (iced `Image::filter_method`; previously forced
    /// bilinear everywhere).
    pub filter: ImageFilter,
    /// Per-corner radii `[TL, TR, BR, BL]` (iced `Image::border_radius`).
    /// Implemented in the batcher as a rounded-rect clip path, so every
    /// backend clips through its existing stencil/mask pipeline.
    pub border_radius: [f32; 4],
    /// Snap the destination rect to whole pixels (iced `Image::snap`).
    pub snap: bool,
    /// Tiling mode when the rect exceeds the natural image size
    /// (F-069, audit #49). Ignored when `nine_slice` is set or
    /// `rotation` is non-zero (single stretched draw then).
    pub repeat: ImageRepeat,
    /// Nine-slice borders in source pixels `[left, top, right,
    /// bottom]` (F-069, audit #50; skia `draw_image_nine`).
    /// Corners draw 1:1, edges stretch along one axis, center
    /// stretches both. Takes precedence over `repeat`.
    pub nine_slice: Option<[f32; 4]>,
}

impl Default for ImageNode {
    fn default() -> Self {
        Self {
            rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            handle: ImageHandle(0),
            rotation: 0.0,
            filter: ImageFilter::default(),
            border_radius: [0.0; 4],
            snap: false,
            repeat: ImageRepeat::default(),
            nine_slice: None,
        }
    }
}

/// An SVG vector graphic node.
#[derive(Debug, Clone)]
pub struct SvgNode {
    /// Destination rectangle (the SVG is scaled to fit).
    pub rect: Rect,
    /// Parsed SVG document. Shared so a cached document reaches the command
    /// list without a deep clone (D15).
    pub document: Arc<crate::svg::SvgDocument>,
    /// Tint replacing intrinsic colors (`None` keeps them).
    pub color: Option<crate::color::Color>,
    /// Rotation in radians about the destination center.
    pub rotation: f32,
}

/// Advanced clip path definition.
#[derive(Debug, Clone)]
pub struct ClipPath {
    /// The path geometry.
    pub path: Path2D,
    /// Clip rule: how to determine the "inside" of the path.
    pub rule: ClipRule,
}

/// Combine operator for [`ClipOp`] clip events (F-065, audit #36;
/// skia `ClipOp`): how a new clip path combines with the result so
/// far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClipCombine {
    /// Intersect with the current clip (the historical behavior of
    /// nested `SetClipPath`).
    #[default]
    Intersect,
    /// Subtract the path from the current clip (difference).
    Difference,
}

/// Rule for determining the interior of a clip path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipRule {
    /// Non-zero winding rule (default).
    NonZero,
    /// Even-odd winding rule.
    EvenOdd,
    /// Inverse non-zero winding (F-063, audit #20): inside iff the
    /// winding number is zero (skia `InverseWinding`).
    InverseNonZero,
    /// Inverse even-odd (F-063): inside iff covered an even
    /// number of times including zero (skia `InverseEvenOdd`).
    InverseEvenOdd,
}

impl ClipRule {
    /// The non-inverse counterpart.
    pub fn inverse(self) -> Self {
        match self {
            ClipRule::NonZero => ClipRule::InverseNonZero,
            ClipRule::EvenOdd => ClipRule::InverseEvenOdd,
            ClipRule::InverseNonZero => ClipRule::NonZero,
            ClipRule::InverseEvenOdd => ClipRule::EvenOdd,
        }
    }

    /// True for the inverse variants.
    pub fn is_inverse(self) -> bool {
        matches!(self, ClipRule::InverseNonZero | ClipRule::InverseEvenOdd)
    }

    /// The forward rule whose interior this rule complements
    /// (identity for forward rules).
    pub fn base(self) -> Self {
        match self {
            ClipRule::InverseNonZero => ClipRule::NonZero,
            ClipRule::InverseEvenOdd => ClipRule::EvenOdd,
            other => other,
        }
    }
}

/// SVG's initial `stroke-miterlimit` and the default for
/// [`PathStroke::miter_limit`].
pub const DEFAULT_MITER_LIMIT: f32 = 4.0;

/// Stroke style for path strokes: color, width, caps, joins and an
/// optional dash pattern.
///
/// `cap_start`/`cap_end` apply to the start/end of open subpaths and
/// of every dash run (F-047; a zero-length marker uses `cap_start`);
/// `join` applies at interior corners; `miter_limit` caps how far a
/// miter join may extend; `dash`, when set, replaces the solid stroke
/// with the given on/off pattern. The closed-subpath start vertex is a
/// join, never a cap.
#[derive(Debug, Clone, PartialEq)]
pub struct PathStroke {
    /// Stroke color.
    pub color: Color,
    /// Stroke width in pixels. Exactly `0` is a hairline (1 device
    /// pixel, skia semantics, F-043); negative/non-finite paints
    /// nothing.
    pub width: f32,
    /// Cap style at subpath/dash-run starts.
    pub cap_start: StrokeCap,
    /// Cap style at subpath/dash-run ends.
    pub cap_end: StrokeCap,
    /// Join style at corners.
    pub join: StrokeJoin,
    /// Maximum miter length as a multiple of half the stroke width
    /// (`stroke-miterlimit`, SVG initial 4.0). Miter joins beyond the
    /// limit fall back to a bevel. Values below 1 or non-finite are
    /// invalid and fall back to [`DEFAULT_MITER_LIMIT`].
    pub miter_limit: f32,
    /// Optional dash pattern (`None` = solid stroke).
    pub dash: Option<DashPattern>,
    /// `vector-effect="non-scaling-stroke"` analog (F-125, #72
    /// scene level): when true, width/dash stay in device pixels
    /// under node transforms and DPI scaling; when false (the
    /// default) they scale with the transform like SVG/skia
    /// user-space strokes.
    pub non_scaling_stroke: bool,
    /// Gradient paint for the stroke (F-221, eval D-17). When set,
    /// the batcher clips to the stroke outline and fills it with
    /// the gradient (mirroring gradient fills); `color` remains the
    /// solid fallback (also used when the outline is empty).
    pub gradient: Option<Gradient>,
}

impl PathStroke {
    /// Create a solid butt-capped Miter-join stroke (the historical default).
    pub fn solid(color: Color, width: f32) -> Self {
        Self {
            color,
            width,
            cap_start: StrokeCap::default(),
            cap_end: StrokeCap::default(),
            join: StrokeJoin::default(),
            miter_limit: DEFAULT_MITER_LIMIT,
            dash: None,
            non_scaling_stroke: false,
            gradient: None,
        }
    }
}

/// A vector path node: geometry with an optional fill and/or stroke.
///
/// At least one of `fill` / `stroke` must be set; the batcher emits the
/// corresponding [`crate::command::RenderCommand`] variant for each.
#[derive(Debug, Clone)]
pub struct PathNode {
    /// The path geometry.
    pub path: Path2D,
    /// Fill style (solid color or gradient). `None` disables the fill pass.
    ///
    /// A gradient fill paints through the path's own stencil/mask: the
    /// batcher emits `SetClipPath(path)` -> gradient command -> optional
    /// restore of any clip that was already active, so node-level clips keep
    /// applying to the fill itself.
    pub fill: Option<Fill>,
    /// Stroke style. `None` disables the stroke pass.
    pub stroke: Option<PathStroke>,
    /// Fill rule for `fill` (non-zero winding or even-odd). Ignored when
    /// `fill` is `None`. Defaults to [`ClipRule::NonZero`].
    pub fill_rule: ClipRule,
}

impl PathNode {
    /// Create a fill-only path node with a solid color.
    pub fn fill(path: Path2D, color: Color) -> Self {
        Self::filled(path, Fill::Color(color))
    }

    /// Create a fill-only path node with the given fill style.
    pub fn filled(path: Path2D, fill: Fill) -> Self {
        Self {
            path,
            fill: Some(fill),
            stroke: None,
            fill_rule: ClipRule::NonZero,
        }
    }

    /// Create a solid butt-capped Miter-join stroke-only path node.
    pub fn stroke(path: Path2D, color: Color, width: f32) -> Self {
        Self {
            path,
            fill: None,
            stroke: Some(PathStroke::solid(color, width)),
            fill_rule: ClipRule::NonZero,
        }
    }

    /// Create a stroke-only path node with a full [`PathStroke`] style.
    pub fn stroke_styled(path: Path2D, stroke: PathStroke) -> Self {
        Self {
            path,
            fill: None,
            stroke: Some(stroke),
            fill_rule: ClipRule::NonZero,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{Color, GradientStop, LinearGradient};

    #[test]
    fn test_scene_new_empty() {
        let s = Scene::new();
        assert!(s.is_empty());
        assert_eq!(s.len(), 0);
    }

    #[test]
    fn test_scene_add_rect() {
        let mut s = Scene::new();
        s.add(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }));
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn test_scene_add_text() {
        let mut s = Scene::new();
        s.add(Node::text(TextNode {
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
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn test_scene_clear() {
        let mut s = Scene::new();
        s.add(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }));
        assert_eq!(s.len(), 1);
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn test_fill_gradient_variant() {
        let g = Fill::Gradient(Gradient::Linear(LinearGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                };
                1
            ],
            dither: false,
        }));
        match g {
            Fill::Gradient(Gradient::Linear(_)) => {} // ok
            _ => panic!("expected gradient"),
        }
    }

    #[test]
    fn test_rect_contains() {
        let r = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert!(r.contains(50.0, 50.0));
        assert!(!r.contains(150.0, 50.0));
    }

    #[test]
    fn test_node_with_opacity() {
        let mut node = Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 50.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        });
        node.opacity = 0.5;
        assert_eq!(node.opacity, 0.5);
    }

    #[test]
    fn test_node_with_transform() {
        let mut node = Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        });
        node.transform = Some([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        assert!(node.transform.is_some());
    }

    #[test]
    fn test_node_with_clip_rect() {
        let mut node = Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        });
        node.clip = Some(Rect::new(10.0, 10.0, 50.0, 50.0));
        assert!(node.clip.is_some());
    }

    #[test]
    fn test_node_with_clip_path() {
        let mut path = Path2D::new();
        path.move_to(0.0, 0.0)
            .line_to(100.0, 0.0)
            .line_to(50.0, 100.0)
            .close();
        let mut node = Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        });
        node.clip_path = Some(ClipPath {
            path,
            rule: ClipRule::EvenOdd,
        });
        assert!(node.clip_path.is_some());
    }

    #[test]
    fn test_scene_multiple_nodes() {
        let mut s = Scene::new();
        for i in 0..10 {
            s.add(Node::rect(RectNode {
                rect: Rect::new(i as f32 * 10.0, 0.0, 10.0, 10.0),
                border_radius: [0.0; 4],
                border_width: 0.0,
                border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                material: Material::Solid,
                fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
                shadow: None,
            }));
        }
        assert_eq!(s.len(), 10);
    }

    #[test]
    fn test_node_image() {
        let node = Node::image(ImageNode {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            handle: ImageHandle(1),
            ..Default::default()
        });
        assert!(matches!(node.kind, NodeKind::Image(_)));
    }

    #[test]
    fn test_node_svg() {
        let doc = crate::svg::SvgDocument::new();
        let node = Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 50.0, 50.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        });
        assert!(matches!(node.kind, NodeKind::Svg(_)));
    }

    #[test]
    fn test_shadow_struct() {
        let shadow = Shadow {
            color: Color::rgba(0.0, 0.0, 0.0, 0.5),
            offset: (5.0, 5.0),
            blur_radius: 10.0,
            style: crate::scene::MaskStyle::Normal,
        };
        assert_eq!(shadow.blur_radius, 10.0);
        assert_eq!(shadow.offset, (5.0, 5.0));
    }

    #[test]
    fn test_text_align_variants() {
        assert_ne!(TextAlign::Left, TextAlign::Center);
        assert_ne!(TextAlign::Center, TextAlign::Right);
        assert_ne!(VerticalAlign::Top, VerticalAlign::Bottom);
    }

    #[test]
    fn test_text_direction_default_and_variants() {
        assert_eq!(TextDirection::default(), TextDirection::Auto);
        assert_ne!(TextDirection::Rtl, TextDirection::Ltr);
        assert_ne!(TextDirection::Auto, TextDirection::Ltr);
        assert_eq!(TextDirection::Rtl, TextDirection::Rtl);
        assert_eq!(
            TextNode {
                rect: Rect::new(0.0, 0.0, 10.0, 10.0),
                text: "مرحبا".into(),
                font: FontDescriptor::new("sans", 400, 0),
                font_size: 12.0,
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                horizontal_align: TextAlign::Left,
                vertical_align: VerticalAlign::Top,
                direction: TextDirection::default(),
                ..TextNode::default()
            }
            .direction,
            TextDirection::Auto,
            "the field default should be TextDirection::default()"
        );
    }

    #[test]
    fn test_scene_default() {
        let s = Scene::default();
        assert!(s.is_empty());
        assert_eq!(s.len(), 0);
    }

    #[test]
    fn test_node_rect_defaults() {
        let node = Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        });
        assert!(node.transform.is_none());
        assert_eq!(node.opacity, 1.0);
        assert!(node.clip.is_none());
        assert!(node.clip_path.is_none());
    }

    #[test]
    fn test_fill_color_variant() {
        let f = Fill::Color(Color::rgba(0.5, 0.5, 0.5, 1.0));
        match f {
            Fill::Color(c) => assert_eq!(c.r, 0.5),
            _ => panic!("expected Color"),
        }
    }

    #[test]
    fn test_clip_rule_variants() {
        assert_ne!(ClipRule::NonZero, ClipRule::EvenOdd);
        assert_eq!(ClipRule::NonZero, ClipRule::NonZero);
        assert_eq!(ClipRule::EvenOdd, ClipRule::EvenOdd);
    }

    #[test]
    fn test_scene_add_and_clear() {
        let mut s = Scene::new();
        s.add(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }));
        s.add(Node::rect(RectNode {
            rect: Rect::new(20.0, 20.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(0.0, 1.0, 0.0, 1.0)),
            shadow: None,
        }));
        assert_eq!(s.len(), 2);
        s.clear();
        assert_eq!(s.len(), 0);
    }

    #[test]
    fn test_node_kind_variants() {
        let rect_node = Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        });
        assert!(matches!(rect_node.kind, NodeKind::Rect(_)));

        let text_node = Node::text(TextNode {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            text: "Hi".into(),
            font: FontDescriptor::new("sans", 400, 0),
            font_size: 14.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::default(),
            ..TextNode::default()
        });
        assert!(matches!(text_node.kind, NodeKind::Text(_)));
    }
}
