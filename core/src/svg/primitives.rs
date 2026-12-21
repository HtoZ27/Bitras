//! Flatten an [`SvgDocument`] into destination-space drawing primitives.
//!
//! Backends that rasterize paths themselves (Vulkan, WebGPU) need the same
//! geometry OpenGL and software derive inline: the document fitted into the
//! destination rect, group opacity baked into the paint alpha, and the
//! optional `svg-color-rotation` rotation applied about the rect center.
//! Gradient paints are split into `SetClipPath` + `FillGradient` commands by
//! [`crate::render_graph::svg_split`] before a backend sees the document;
//! this walker therefore emits the solid fallback only, matching the OpenGL
//! and software renderers.

use crate::color::Color;
use crate::geometry::{DashPattern, Path2D, PathCommand, Rect};
use crate::scene::ClipRule;

use super::{SvgDocument, SvgElement, SvgLineCap, SvgLineJoin, SvgTransform};

/// One drawable, destination-space SVG primitive.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgPrimitive {
    /// Path in destination coordinates.
    pub path: Path2D,
    /// Solid fill colour with group opacity and `fill-opacity` applied.
    pub fill: Option<Color>,
    /// Stroke colour with group opacity and `stroke-opacity` applied, plus
    /// the destination-space stroke width.
    pub stroke: Option<(Color, f32)>,
    /// Fill rule for [`Self::fill`].
    pub rule: ClipRule,
    /// Stroke end caps (`stroke-linecap`; D18).
    pub line_cap: SvgLineCap,
    /// Stroke corner joins (`stroke-linejoin`; D18).
    pub line_join: SvgLineJoin,
    /// Stroke miter limit (`stroke-miterlimit`; default 4.0).
    pub miter_limit: f32,
    /// Stroke dash pattern in destination-space units (scaled like the
    /// stroke width); `None` = solid.
    pub dash: Option<DashPattern>,
}

/// User-space -> destination-space mapping (fit, offset, optional rotation).
struct Mapper {
    scale_x: f32,
    scale_y: f32,
    offset_x: f32,
    offset_y: f32,
    vb_x: f32,
    vb_y: f32,
    rotation: f32,
    cx: f32,
    cy: f32,
}

impl Mapper {
    /// Map a user-space point into destination space.
    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let px = (x - self.vb_x) * self.scale_x + self.offset_x;
        let py = (y - self.vb_y) * self.scale_y + self.offset_y;
        if self.rotation == 0.0 {
            return (px, py);
        }
        let (sin, cos) = self.rotation.sin_cos();
        let dx = px - self.cx;
        let dy = py - self.cy;
        (self.cx + dx * cos - dy * sin, self.cy + dx * sin + dy * cos)
    }

    /// Average scale for stroke widths (non-uniform fits stretch strokes;
    /// SVG renderers approximate them as uniform).
    fn stroke_scale(&self) -> f32 {
        (self.scale_x + self.scale_y) * 0.5
    }

    fn path(&self, path: &Path2D) -> Path2D {
        let mut out = Path2D::new();
        for cmd in &path.commands {
            match *cmd {
                PathCommand::MoveTo(x, y) => {
                    let (px, py) = self.point(x, y);
                    out.move_to(px, py);
                }
                PathCommand::LineTo(x, y) => {
                    let (px, py) = self.point(x, y);
                    out.line_to(px, py);
                }
                PathCommand::QuadTo(cx, cy, x, y) => {
                    let (a, b) = self.point(cx, cy);
                    let (px, py) = self.point(x, y);
                    out.quad_to(a, b, px, py);
                }
                PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    let (a, b) = self.point(c1x, c1y);
                    let (c, d) = self.point(c2x, c2y);
                    let (px, py) = self.point(x, y);
                    out.cubic_to(a, b, c, d, px, py);
                }
                PathCommand::ConicTo(cx, cy, x, y, w) => {
                    let (a, b) = self.point(cx, cy);
                    let (px, py) = self.point(x, y);
                    out.conic_to(a, b, px, py, w);
                }
                PathCommand::Close => {
                    out.close();
                }
            }
        }
        out
    }
}

fn scale_alpha(color: &Color, opacity: f32) -> Color {
    Color::rgba(color.r, color.g, color.b, color.a * opacity.clamp(0.0, 1.0))
}

fn walk(
    elements: &[SvgElement],
    parent_alpha: f32,
    map: &Mapper,
    local: SvgTransform,
    out: &mut Vec<SvgPrimitive>,
) {
    for element in elements {
        match element {
            SvgElement::Shape(shape) => {
                // D12: element transform first, then the inherited group
                // chain, then the viewBox -> destination fit.
                let t = local.then(shape.transform.unwrap_or_default());
                let path = map.path(&t.apply_path(&shape.path));
                let fill = shape
                    .fill
                    .map(|c| scale_alpha(&c, shape.fill_opacity * parent_alpha));
                // F-029 (#72): non-scaling-stroke keeps width/dash in
                // device pixels -- no fit or transform scaling.
                let stroke_scale = if shape.non_scaling_stroke {
                    1.0
                } else {
                    map.stroke_scale() * t.scale_factor()
                };
                let stroke = shape.stroke.map(|c| {
                    (
                        scale_alpha(&c, shape.stroke_opacity * parent_alpha),
                        shape.stroke_width * stroke_scale,
                    )
                });
                let dash = shape.dash.as_ref().map(|d| d.scaled(stroke_scale));
                if fill.is_some() || stroke.is_some() {
                    out.push(SvgPrimitive {
                        path,
                        fill,
                        stroke,
                        rule: shape.fill_rule,
                        line_cap: shape.line_cap,
                        line_join: shape.line_join,
                        miter_limit: shape.miter_limit,
                        dash,
                    });
                }
            }
            SvgElement::Group(group) => {
                let child_alpha = SvgDocument::inherited_group_alpha(parent_alpha, group.opacity);
                let child_local = local.then(group.transform.unwrap_or_default());
                walk(&group.children, child_alpha, map, child_local, out);
            }
            // F-023: images paint via split-emitted DrawImage commands;
            // direct DrawSvg primitive building skips them.
            SvgElement::Image(_) => {}
            SvgElement::Text(_) => {}
        }
    }
}

impl SvgDocument {
    /// Flatten this document into destination-space primitives.
    ///
    /// Applies the parsed root `preserveAspectRatio` fit via
    /// [`Self::fit_to_rect`], bakes group opacity into each paint, and
    /// rotates the result about the destination rect center when
    /// `rotation` is finite and non-zero. Degenerate fits return an empty
    /// list. Text elements are skipped (backends without a text path).
    pub fn primitives(&self, rect: &Rect, rotation: f32) -> Vec<SvgPrimitive> {
        let Some(fit) = self.fit_to_rect(rect) else {
            return Vec::new();
        };
        let (vb_x, vb_y, _, _) = self.viewport();
        let map = Mapper {
            scale_x: fit.scale_x,
            scale_y: fit.scale_y,
            offset_x: fit.offset_x,
            offset_y: fit.offset_y,
            vb_x,
            vb_y,
            rotation: if rotation.is_finite() { rotation } else { 0.0 },
            cx: rect.x + rect.width * 0.5,
            cy: rect.y + rect.height * 0.5,
        };
        let mut out = Vec::new();
        walk(&self.elements, 1.0, &map, SvgTransform::IDENTITY, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red_rect_svg(opacity: &str) -> SvgDocument {
        SvgDocument::parse(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                <rect x="10" y="10" width="80" height="80" fill="#ff0000" fill-opacity="{opacity}"/>
            </svg>"##
        ))
        .unwrap()
    }

    #[test]
    fn test_primitives_fit_and_alpha() {
        let doc = red_rect_svg("0.5");
        let prims = doc.primitives(&Rect::new(0.0, 0.0, 200.0, 100.0), 0.0);
        assert_eq!(prims.len(), 1);
        let p = &prims[0];
        // Uniform fit: scale 1, centred horizontally (offset 50).
        assert_eq!(p.path.commands[0], PathCommand::MoveTo(60.0, 10.0));
        let fill = p.fill.expect("solid fill");
        assert_eq!(fill.r, 1.0);
        assert!((fill.a - 0.5).abs() < 1e-6, "alpha={}", fill.a);
    }

    #[test]
    fn test_primitives_rotate_about_center() {
        let doc = red_rect_svg("1");
        let prims = doc.primitives(&Rect::new(0.0, 0.0, 100.0, 100.0), (90.0f32).to_radians());
        let p = &prims[0];
        // (10,10) rotated 90 deg clockwise about (50,50) -> (90,10).
        let PathCommand::MoveTo(x, y) = p.path.commands[0] else {
            panic!("expected MoveTo");
        };
        assert!(
            (x - 90.0).abs() < 1e-3 && (y - 10.0).abs() < 1e-3,
            "({x},{y})"
        );
    }

    #[test]
    fn test_primitives_multiply_group_opacity() {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">
                <g opacity="0.5">
                    <rect x="0" y="0" width="10" height="10" fill="#00ff00" fill-opacity="0.5"/>
                </g>
            </svg>"##,
        )
        .unwrap();
        let prims = doc.primitives(&Rect::new(0.0, 0.0, 10.0, 10.0), 0.0);
        let fill = prims[0].fill.unwrap();
        let expected = if cfg!(feature = "svg-group-opacity") {
            0.25
        } else {
            0.5
        };
        assert!((fill.a - expected).abs() < 1e-6, "alpha={}", fill.a);
    }

    #[test]
    fn test_primitives_degenerate_rect_yields_nothing() {
        let doc = red_rect_svg("1");
        assert!(doc
            .primitives(&Rect::new(0.0, 0.0, 0.0, 10.0), 0.0)
            .is_empty());
    }

    /// D12: group transforms used to be parsed into a string and then
    /// ignored, so icons from `<g transform=...>` libraries landed at the
    /// wrong position/scale.
    #[test]
    fn test_primitives_applies_group_transform() {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                <g transform="translate(20 10) scale(2)">
                    <rect x="5" y="5" width="10" height="10" fill="#ff0000"/>
                </g>
            </svg>"##,
        )
        .unwrap();
        let prims = doc.primitives(&Rect::new(0.0, 0.0, 100.0, 100.0), 0.0);
        assert_eq!(prims.len(), 1);
        // (5,5) * 2 + (20,10) = (30,20).
        assert_eq!(prims[0].path.commands[0], PathCommand::MoveTo(30.0, 20.0));
    }

    /// D12: the element-level `transform` attribute was not parsed at all.
    #[test]
    fn test_primitives_applies_element_transform() {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                <rect x="5" y="5" width="10" height="10" fill="#ff0000"
                      transform="translate(7 3)"/>
            </svg>"##,
        )
        .unwrap();
        let prims = doc.primitives(&Rect::new(0.0, 0.0, 100.0, 100.0), 0.0);
        assert_eq!(prims[0].path.commands[0], PathCommand::MoveTo(12.0, 8.0));
    }

    /// D18: fill-rule and stroke cap/join reach the flattened primitive.
    #[test]
    fn test_primitives_carry_fill_rule_and_stroke_style() {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">
                <path d="M0 0 L10 0 L10 10" fill="#ff0000" fill-rule="evenodd"
                      stroke="#0000ff" stroke-width="2"
                      stroke-linecap="round" stroke-linejoin="bevel"/>
            </svg>"##,
        )
        .unwrap();
        let prims = doc.primitives(&Rect::new(0.0, 0.0, 10.0, 10.0), 0.0);
        assert_eq!(prims.len(), 1);
        assert_eq!(prims[0].rule, ClipRule::EvenOdd);
        assert_eq!(prims[0].line_cap, SvgLineCap::Round);
        assert_eq!(prims[0].line_join, SvgLineJoin::Bevel);
    }

    /// D18: `preserveAspectRatio="none"` stretches each axis instead of
    /// letterboxing the viewport.
    #[test]
    fn test_primitives_preserve_aspect_none_stretches_each_axis() {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"
                      preserveAspectRatio="none">
                <rect x="0" y="0" width="100" height="100" fill="#ff0000"/>
            </svg>"##,
        )
        .unwrap();
        let prims = doc.primitives(&Rect::new(0.0, 0.0, 200.0, 50.0), 0.0);
        // The full-width rect stretches to the whole 200x50 destination.
        assert_eq!(prims[0].path.commands[0], PathCommand::MoveTo(0.0, 0.0));
        assert!(prims[0]
            .path
            .commands
            .contains(&PathCommand::LineTo(200.0, 0.0)));
        assert!(prims[0]
            .path
            .commands
            .contains(&PathCommand::LineTo(0.0, 50.0)));
    }

    /// F-019: dash lengths scale with the width (destination space).
    #[test]
    fn test_primitives_scales_dash_with_stroke() {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">
                <line x1="0" y1="5" x2="10" y2="5" stroke="#000000"
                      stroke-width="1" stroke-dasharray="1 1" stroke-dashoffset="0.5"/>
            </svg>"##,
        )
        .unwrap();
        let prims = doc.primitives(&Rect::new(0.0, 0.0, 100.0, 100.0), 0.0);
        let dash = prims[0].dash.as_ref().expect("dash");
        assert!((dash.segments()[0] - 10.0).abs() < 1e-5);
        assert!((dash.segments()[1] - 10.0).abs() < 1e-5);
        assert!((dash.offset() - 5.0).abs() < 1e-5);
    }

    /// A scaled group must scale stroke widths with its geometry.
    #[test]
    fn test_primitives_scales_stroke_with_group_transform() {
        let doc = SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                <g transform="scale(2)">
                    <line x1="5" y1="5" x2="20" y2="5" stroke="#000000" stroke-width="3"/>
                </g>
            </svg>"##,
        )
        .unwrap();
        let prims = doc.primitives(&Rect::new(0.0, 0.0, 100.0, 100.0), 0.0);
        let (_, width) = prims[0].stroke.expect("stroke");
        assert!((width - 6.0).abs() < 1e-5, "width={width}");
    }
}
