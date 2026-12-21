//! Bridge from iced `canvas`-style geometry to BITRAS scene `Path` nodes.
//!
//! Leaf module: imports only `bitras_core` and `iced_graphics` types.
//! Converts an [`iced_graphics::geometry::Path`] into a core [`Path2D`] and
//! records draw calls (fill/stroke) into core `Node`s with `NodeKind::Path`,
//! respecting the node-level `transform` and `clip` fields.

use iced_graphics::geometry;
use iced_graphics::geometry::path::lyon_path;
use iced_graphics::geometry::{Fill, Path, Stroke, Style};

use bitras_core::color::Color;
use bitras_core::color::{Gradient as BitrasGradient, GradientStop, LinearGradient};
use bitras_core::geometry::{DashPattern, Path2D, Rect, StrokeCap, StrokeJoin};
use bitras_core::scene::{Fill as BitrasFill, Node, NodeKind, PathNode, PathStroke};

use lyon_path::Event;

/// Convert an iced [`Path`] into a core [`Path2D`] by replaying its lyon
/// commands.
pub fn path_to_path2d(path: &Path) -> Path2D {
    let mut out = Path2D::new();

    for event in path.raw().iter() {
        match event {
            Event::Begin { at } => {
                out.move_to(at.x, at.y);
            }
            Event::Line { to, .. } => {
                out.line_to(to.x, to.y);
            }
            Event::Quadratic { ctrl, to, .. } => {
                out.quad_to(ctrl.x, ctrl.y, to.x, to.y);
            }
            Event::Cubic {
                ctrl1, ctrl2, to, ..
            } => {
                out.cubic_to(ctrl1.x, ctrl1.y, ctrl2.x, ctrl2.y, to.x, to.y);
            }
            Event::End { close, .. } => {
                if close {
                    out.close();
                }
            }
        }
    }

    out
}

/// Extract a solid [`Color`] from an iced [`Style`]: the first
/// stop's color (smallest offset) for gradients -- used as the
/// stroke fallback color alongside `PathStroke::gradient`
/// (F-221) and standalone where no gradient channel exists.
pub(crate) fn solid_color(style: &Style) -> Option<Color> {
    match style {
        Style::Solid(c) => Some(Color::rgba(c.r, c.g, c.b, c.a)),
        Style::Gradient(gradient) => {
            let iced_graphics::geometry::Gradient::Linear(linear) = gradient;
            linear
                .stops
                .iter()
                .flatten()
                .min_by(|a, b| {
                    a.offset
                        .partial_cmp(&b.offset)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|s| Color::rgba(s.color.r, s.color.g, s.color.b, s.color.a))
        }
    }
}

/// Convert an iced gradient [`Style`] into a core gradient
/// (stops sorted by offset, kept as an open list). `None` for
/// solid styles, empty stop lists, or all-transparent gradients.
pub(crate) fn style_to_gradient(style: &Style) -> Option<BitrasGradient> {
    let Style::Gradient(gradient) = style else {
        return None;
    };
    let iced_graphics::geometry::Gradient::Linear(linear) = gradient;
    let mut collected: Vec<GradientStop> = linear
        .stops
        .iter()
        .flatten()
        .map(|s| GradientStop {
            offset: s.offset.clamp(0.0, 1.0),
            color: Color::rgba(s.color.r, s.color.g, s.color.b, s.color.a),
        })
        .collect();
    collected.sort_by(|a, b| {
        a.offset
            .partial_cmp(&b.offset)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if collected.is_empty() || !collected.iter().any(|s| s.color.a > 0.0) {
        return None;
    }
    Some(BitrasGradient::Linear(LinearGradient {
        spread: bitras_core::color::GradientSpread::Pad,
        interp: bitras_core::color::InterpSpace::Srgb,
        start: (linear.start.x, linear.start.y),
        end: (linear.end.x, linear.end.y),
        stops: collected,
        dither: false,
    }))
}

/// Convert an iced [`Style`] into a bitras fill.
///
/// iced exposes only linear gradients; they map onto
/// [`BitrasFill::Gradient`] with the stops sorted by offset (iced keeps
/// insertion order) and kept as an open list. Returns `None`
/// when nothing would be visible (a fully transparent color, or a gradient
/// with no stop with alpha above zero), so callers can skip the node.
pub(crate) fn style_to_fill(style: &Style) -> Option<BitrasFill> {
    match style {
        Style::Solid(c) => {
            let color = Color::rgba(c.r, c.g, c.b, c.a);
            (color.a > 0.0).then_some(BitrasFill::Color(color))
        }
        Style::Gradient(_) => style_to_gradient(style).map(BitrasFill::Gradient),
    }
}

/// iced's fill rule as a bitras clip rule (identical semantics).
pub(crate) fn fill_rule(rule: geometry::fill::Rule) -> bitras_core::scene::ClipRule {
    match rule {
        geometry::fill::Rule::NonZero => bitras_core::scene::ClipRule::NonZero,
        geometry::fill::Rule::EvenOdd => bitras_core::scene::ClipRule::EvenOdd,
    }
}

/// Minimum strongly-typed scene node a path draw call becomes.
fn path_node(
    path: Path2D,
    fill: Option<BitrasFill>,
    stroke: Option<PathStroke>,
    fill_rule: bitras_core::scene::ClipRule,
) -> Node {
    Node {
        transform: None,
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Path(PathNode {
            path,
            fill,
            stroke,
            fill_rule,
        }),
    }
}

/// Round an iced fill (`Fill`) into a scene node.
///
/// Returns `None` for fully transparent fills so callers can skip them.
/// Gradients map onto [`BitrasFill::Gradient`]; the batcher paints them
/// through the path's own stencil, like the rect fill path.
pub fn fill_to_node(path: &Path, fill: &Fill) -> Option<Node> {
    let paint = style_to_fill(&fill.style)?;
    Some(path_node(
        path_to_path2d(path),
        Some(paint),
        None,
        fill_rule(fill.rule),
    ))
}

/// Map an iced line-cap onto the scene-graph stroke cap.
pub(crate) fn map_line_cap(cap: geometry::LineCap) -> StrokeCap {
    match cap {
        geometry::LineCap::Butt => StrokeCap::Butt,
        geometry::LineCap::Square => StrokeCap::Square,
        geometry::LineCap::Round => StrokeCap::Round,
    }
}

/// Map an iced line-join onto the scene-graph stroke join.
pub(crate) fn map_line_join(join: geometry::LineJoin) -> StrokeJoin {
    match join {
        geometry::LineJoin::Miter => StrokeJoin::Miter,
        geometry::LineJoin::Round => StrokeJoin::Round,
        geometry::LineJoin::Bevel => StrokeJoin::Bevel,
    }
}

/// Build a scene [`PathStroke`] from an iced stroke. The dash pattern is
/// validated on construction; an invalid one (negative, non-finite, or all
/// zero segments) degrades to a solid stroke. Gradient paint is
/// attached by `stroke_to_node` (F-221), not here.
pub(crate) fn path_stroke_from(color: Color, stroke: &Stroke<'_>) -> PathStroke {
    let dash = if stroke.line_dash.segments.is_empty() {
        None
    } else {
        DashPattern::new(stroke.line_dash.segments, stroke.line_dash.offset as f32)
    };
    PathStroke {
        gradient: None,
        color,
        width: stroke.width.max(0.0),
        cap_start: map_line_cap(stroke.line_cap),
        cap_end: map_line_cap(stroke.line_cap),
        join: map_line_join(stroke.line_join),
        miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
        dash,
        non_scaling_stroke: false,
    }
}

/// Round an iced stroke into a scene node.
///
/// Gradient styles ride `PathStroke::gradient` (F-221, eval D-17;
/// the batcher clips to the stroke outline and fills it); the
/// first-stop color stays as the solid fallback. Cap, join and
/// dash are preserved.
pub fn stroke_to_node(path: &Path, stroke: &Stroke<'_>) -> Option<Node> {
    let color = solid_color(&stroke.style)?;
    if color.a == 0.0 {
        return None;
    }
    let gradient = style_to_gradient(&stroke.style);
    let mut ps = path_stroke_from(color, stroke);
    ps.gradient = gradient;
    if ps.width == 0.0 {
        return None;
    }
    Some(path_node(
        path_to_path2d(path),
        None,
        Some(ps),
        bitras_core::scene::ClipRule::NonZero,
    ))
}

/// A minimal scene-frame recorder that maps iced-style `fill`/`stroke` calls to
/// core `Node`s, pushing them into a [`Node`] sink. Respects the node-level
/// `transform` and `clip` (`clip_path`) fields on push.
///
/// This is the leaf equivalent of iced's `canvas::Frame` for BITRAS: callers
/// build a [`Path`], then `fill`/`stroke` record into a `Scene`.
pub struct CanvasRecorder<'a> {
    output: &'a mut Vec<Node>,
    transform: Option<[f32; 16]>,
    clip: Option<Rect>,
    clip_path: Option<bitras_core::scene::ClipPath>,
}

impl<'a> CanvasRecorder<'a> {
    /// Bind the recorder to a node sink.
    pub fn new(output: &'a mut Vec<Node>) -> Self {
        Self {
            output,
            transform: None,
            clip: None,
            clip_path: None,
        }
    }

    /// Set the transform applied to subsequently recorded nodes.
    pub fn with_transform(&mut self, transform: Option<[f32; 16]>) {
        self.transform = transform;
    }

    /// Set the clip rectangle applied to subsequently recorded nodes.
    pub fn with_clip(&mut self, clip: Option<Rect>) {
        self.clip = clip;
    }

    /// Set an advanced clip path applied to subsequently recorded nodes.
    pub fn with_clip_path(&mut self, clip_path: Option<bitras_core::scene::ClipPath>) {
        self.clip_path = clip_path;
    }

    fn push(&mut self, mut node: Node) {
        node.transform = self.transform;
        node.clip = self.clip;
        node.clip_path = self.clip_path.clone();
        self.output.push(node);
    }

    /// Fill a [`Path`] with the given fill style.
    pub fn fill(&mut self, path: &Path, fill: &Fill) {
        if let Some(node) = fill_to_node(path, fill) {
            self.push(node);
        }
    }

    /// Stroke a [`Path`] with the given stroke style.
    pub fn stroke(&mut self, path: &Path, stroke: &Stroke<'_>) {
        if let Some(node) = stroke_to_node(path, stroke) {
            self.push(node);
        }
    }

    /// Fill an axis-aligned rectangle.
    pub fn fill_rectangle(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        if color.a == 0.0 {
            return;
        }
        let mut path = Path2D::new();
        path.move_to(x, y)
            .line_to(x + w, y)
            .line_to(x + w, y + h)
            .line_to(x, y + h)
            .close();
        self.push(path_node(
            path,
            Some(BitrasFill::Color(color)),
            None,
            bitras_core::scene::ClipRule::NonZero,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitras_core::geometry::PathCommand;
    use iced_graphics::core::{Color as IcedColor, Point, Size};
    use iced_graphics::geometry::Path as IcedPath;
    use iced_graphics::geometry::{LineCap, LineDash, LineJoin};

    fn red_fill() -> Fill {
        Fill::from(IcedColor::from_rgb(1.0, 0.0, 0.0))
    }

    #[test]
    fn converts_moveline_path() {
        let p = IcedPath::new(|b| {
            b.move_to(Point::new(0.0, 0.0));
            b.line_to(Point::new(10.0, 5.0));
            b.line_to(Point::new(20.0, 0.0));
        });
        let p2 = path_to_path2d(&p);
        assert!(matches!(p2.commands[0], PathCommand::MoveTo(0.0, 0.0)));
        assert!(matches!(p2.commands[1], PathCommand::LineTo(10.0, 5.0)));
        assert!(matches!(p2.commands[2], PathCommand::LineTo(20.0, 0.0)));
    }

    #[test]
    fn converts_closed_rect() {
        let p = IcedPath::rectangle(Point::new(1.0, 2.0), Size::new(8.0, 4.0));
        let p2 = path_to_path2d(&p);
        let bb = p2.bounding_box().unwrap();
        assert_eq!(bb.x, 1.0);
        assert_eq!(bb.y, 2.0);
        assert_eq!(bb.width, 8.0);
        assert_eq!(bb.height, 4.0);
        assert!(matches!(p2.commands.last(), Some(PathCommand::Close)));
    }

    #[test]
    fn fill_to_node_transparent_is_none() {
        let p = IcedPath::line(Point::new(0.0, 0.0), Point::new(5.0, 5.0));
        let t = Fill::from(IcedColor::TRANSPARENT);
        assert!(fill_to_node(&p, &t).is_none());
    }

    #[test]
    fn stroke_records_width_and_color() {
        let p = IcedPath::line(Point::new(0.0, 0.0), Point::new(5.0, 5.0));
        let s = Stroke::default()
            .with_color(IcedColor::from_rgb(1.0, 0.0, 0.0))
            .with_width(3.0)
            .with_line_cap(LineCap::Round);
        let n = stroke_to_node(&p, &s).expect("stroke node");
        match &n.kind {
            NodeKind::Path(pn) => {
                assert!(pn.fill.is_none());
                let stroke = pn.stroke.clone().unwrap();
                assert_eq!(stroke.color.r, 1.0);
                assert_eq!(stroke.width, 3.0);
                assert_eq!(stroke.cap_start, bitras_core::geometry::StrokeCap::Round);
                assert_eq!(stroke.cap_end, bitras_core::geometry::StrokeCap::Round);
            }
            _ => panic!("expected Path node"),
        }
    }

    #[test]
    fn stroke_records_join_and_dash() {
        let p = IcedPath::line(Point::new(0.0, 0.0), Point::new(5.0, 5.0));
        let s = Stroke {
            line_join: LineJoin::Bevel,
            line_dash: LineDash {
                segments: &[4.0, 2.0],
                offset: 1,
            },
            ..Stroke::default()
        };
        let n = stroke_to_node(&p, &s).expect("stroke node");
        match &n.kind {
            NodeKind::Path(pn) => {
                let stroke = pn.stroke.as_ref().expect("stroke");
                assert_eq!(stroke.join, bitras_core::geometry::StrokeJoin::Bevel);
                let dash = stroke.dash.as_ref().expect("dash");
                assert_eq!(dash.segments(), &[4.0, 2.0]);
                assert_eq!(dash.offset(), 1.0);
            }
            _ => panic!("expected Path node"),
        }
    }

    #[test]
    fn invalid_dash_degrades_to_solid() {
        let p = IcedPath::line(Point::new(0.0, 0.0), Point::new(5.0, 5.0));
        let s = Stroke {
            line_dash: LineDash {
                segments: &[4.0, -2.0],
                offset: 0,
            },
            ..Stroke::default()
        };
        let n = stroke_to_node(&p, &s).expect("stroke node");
        match &n.kind {
            NodeKind::Path(pn) => {
                assert!(pn.stroke.as_ref().expect("stroke").dash.is_none());
            }
            _ => panic!("expected Path node"),
        }
    }

    #[test]
    fn recorder_respects_transform_and_clip() {
        let mut nodes = Vec::new();
        {
            let mut rec = CanvasRecorder::new(&mut nodes);
            rec.with_transform(Some([
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 20.0, 0.0, 1.0,
            ]));
            rec.with_clip(Some(Rect::new(0.0, 0.0, 100.0, 50.0)));

            let p = IcedPath::line(Point::new(0.0, 0.0), Point::new(4.0, 4.0));
            rec.fill(&p, &red_fill());
        }
        assert_eq!(nodes.len(), 1);
        let n = &nodes[0];
        assert!(n.transform.is_some());
        assert_eq!(n.clip, Some(Rect::new(0.0, 0.0, 100.0, 50.0)));
        assert!(n.clip_path.is_none());
    }

    #[test]
    fn recorder_fill_rectangle() {
        let mut nodes = Vec::new();
        {
            let mut rec = CanvasRecorder::new(&mut nodes);
            rec.with_clip(Some(Rect::new(0.0, 0.0, 200.0, 100.0)));
            rec.fill_rectangle(5.0, 6.0, 30.0, 20.0, Color::rgba(0.0, 0.5, 0.0, 1.0));
        }
        assert_eq!(nodes.len(), 1);
        match &nodes[0].kind {
            NodeKind::Path(pn) => {
                let bb = pn.path.bounding_box().unwrap();
                assert_eq!((bb.x, bb.y), (5.0, 6.0));
                assert_eq!((bb.width, bb.height), (30.0, 20.0));
                assert!(matches!(pn.path.commands.last(), Some(PathCommand::Close)));
            }
            _ => panic!("expected Path node"),
        }
    }

    #[test]
    fn recorder_skips_transparent_fills() {
        let mut nodes = Vec::new();
        {
            let mut rec = CanvasRecorder::new(&mut nodes);
            let p = IcedPath::line(Point::new(0.0, 0.0), Point::new(4.0, 4.0));
            rec.fill(&p, &Fill::from(IcedColor::TRANSPARENT)); // transparent -> skip
            rec.fill_rectangle(0.0, 0.0, 2.0, 2.0, Color::rgba(0.0, 0.0, 0.0, 0.0));
            // zero alpha -> skip
        }
        assert!(nodes.is_empty());
    }

    #[test]
    fn recorder_records_gradient_fill() {
        use iced_graphics::gradient::Linear;
        let gradient = Linear::new(Point::new(0.0, 0.0), Point::new(10.0, 0.0))
            .add_stop(0.0, IcedColor::from_rgb(1.0, 0.0, 0.0))
            .add_stop(1.0, IcedColor::from_rgb(0.0, 0.0, 1.0));
        let p = IcedPath::rectangle(Point::new(0.0, 0.0), Size::new(10.0, 4.0));
        let node =
            fill_to_node(&p, &Fill::from(gradient)).expect("gradient fill should record a node");
        match &node.kind {
            NodeKind::Path(pn) => match &pn.fill {
                Some(bitras_core::scene::Fill::Gradient(bitras_core::color::Gradient::Linear(
                    l,
                ))) => {
                    assert_eq!(l.start, (0.0, 0.0));
                    assert_eq!(l.end, (10.0, 0.0));
                    assert_eq!(l.stops.len(), 2);
                }
                other => panic!("expected gradient fill, got {other:?}"),
            },
            _ => panic!("expected Path node"),
        }
    }

    #[test]
    fn stroke_gradient_falls_back_to_first_stop() {
        // F-150 audit: gradient strokes used to drop the node.
        let p = IcedPath::line(Point::new(0.0, 0.0), Point::new(5.0, 5.0));
        let grad = iced_graphics::geometry::Gradient::Linear(
            iced_graphics::gradient::Linear::new(Point::new(0.0, 0.0), Point::new(5.0, 0.0))
                .add_stop(0.0, IcedColor::from_rgb(1.0, 0.0, 0.0))
                .add_stop(1.0, IcedColor::from_rgb(0.0, 0.0, 1.0)),
        );
        let s = Stroke {
            style: Style::Gradient(grad),
            width: 2.0,
            ..Stroke::default()
        };
        let n = stroke_to_node(&p, &s).expect("gradient stroke falls back to first stop");
        match &n.kind {
            NodeKind::Path(pn) => {
                let stroke = pn.stroke.as_ref().expect("stroke");
                assert_eq!(stroke.color.r, 1.0, "first stop (offset 0) red");
                assert_eq!(stroke.color.b, 0.0);
                assert_eq!(stroke.width, 2.0);
                // F-221 (eval D-17): the gradient rides the stroke.
                let g = stroke.gradient.as_ref().expect("gradient stroke");
                match g {
                    BitrasGradient::Linear(l) => {
                        assert_eq!(l.stops.len(), 2);
                        assert_eq!(l.stops[0].offset, 0.0);
                        assert_eq!(l.stops[1].offset, 1.0);
                    }
                    other => panic!("expected linear gradient, got {other:?}"),
                }
            }
            _ => panic!("expected Path node"),
        }
    }
}
