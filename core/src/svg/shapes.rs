//! SVG shape-element builders (facade leaf of `svg`).
//!
//! One builder per shape tag (`rect/circle/ellipse/line/polygon/path`).
//! All styling resolves through the caller-supplied [`Inherited`] context;
//! geometry helpers live in [`super::path_data`].

use std::collections::HashMap;

use crate::color::Gradient;
use crate::geometry::{Path2D, Rect};

use super::paints::Inherited;
use super::path_data::parse_path_data;
use super::SvgShape;

pub(crate) fn common_shape_attrs(
    _attrs: &HashMap<String, String>,
    path: Path2D,
    _defs: &HashMap<String, Gradient>,
    inh: Inherited,
) -> SvgShape {
    // `inh` is already child-resolved (own attributes won upstream): read it
    // directly. Black applies only when fill is absent everywhere.
    let base_fill = inh
        .fill
        .unwrap_or(Some(crate::color::Color::rgba(0.0, 0.0, 0.0, 1.0)));
    #[cfg(feature = "svg-gradient")]
    let (fill, fill_gradient) = match _attrs
        .get("fill")
        .and_then(|s| super::gradient::extract_url_id(s))
    {
        Some(url) => (None, _defs.get(&url).cloned()),
        None => (base_fill, None),
    };
    #[cfg(not(feature = "svg-gradient"))]
    let (fill, fill_gradient) = (base_fill, None);
    // D-17: gradient strokes no longer resolve to `stroke: None`.
    // Mirror the fill rule: a `url(#..)` stroke keeps the referenced
    // gradient, and `stroke` carries the paintable fallback -- the
    // explicit fallback after `url(...)` when present, else the
    // gradient's first stop (smallest offset), matching the canvas
    // gradient-stroke fallback in bitras-iced.
    #[cfg(feature = "svg-gradient")]
    let (stroke, stroke_gradient) = match _attrs
        .get("stroke")
        .and_then(|s| super::gradient::extract_url_id(s))
    {
        Some(url) => {
            let gradient = _defs.get(&url).cloned();
            let fallback = gradient
                .as_ref()
                .and_then(|g| {
                    g.stops()
                        .iter()
                        .min_by(|a, b| a.offset.total_cmp(&b.offset))
                })
                .map(|s| s.color)
                .or_else(|| {
                    _attrs
                        .get("stroke")
                        .and_then(|raw| raw.split(')').nth(1))
                        .and_then(|rest| super::paints::parse_color(rest.trim()))
                });
            (fallback, gradient)
        }
        None => (inh.stroke.flatten(), None),
    };
    #[cfg(not(feature = "svg-gradient"))]
    let (stroke, stroke_gradient) = (inh.stroke.flatten(), None);
    SvgShape {
        path,
        fill,
        fill_gradient,
        // Resolved by the walker from the element's `fill` reference,
        // like `clip` (pattern contents inherit from the document root).
        fill_pattern: None,
        stroke_pattern: None,
        stroke,
        stroke_gradient,
        stroke_width: inh.stroke_width,
        line_cap: inh.line_cap,
        line_join: inh.line_join,
        miter_limit: inh.miter_limit,
        dash: inh.dash(),
        fill_rule: inh.fill_rule,
        fill_opacity: inh.fill_opacity,
        stroke_opacity: inh.stroke_opacity,
        transform: _attrs
            .get("transform")
            .and_then(|s| super::SvgTransform::parse(s)),
        // Resolved by the walker from the element's own `clip-path`
        // attribute (clip-path is not an inherited property).
        clip: None,
        mask: None,
        // `vector-effect` is not inherited (SVG2 initial: none).
        non_scaling_stroke: _attrs
            .get("vector-effect")
            .is_some_and(|v| v.trim() == "non-scaling-stroke"),
        mix_blend: _attrs
            .get("mix-blend-mode")
            .map(|v| super::paints::parse_blend_mode(v))
            .unwrap_or_default(),
        blur: None,
        flood: None,
        filter_offset: None,
        morphology: None,
        convolve: None,
        turbulence: None,
        displacement: None,
        filter_chain: None,
    }
}

/// Coordinate attribute with the SVG default of 0: absent means 0, but a
/// present-yet-invalid value (non-finite) still rejects the element, so
/// untrusted geometry never silently collapses to the origin.
fn coord_or_zero(attrs: &HashMap<String, String>, name: &str) -> Option<f32> {
    match attrs.get(name) {
        None => Some(0.0),
        Some(s) => super::paints::parse_finite(s),
    }
}

pub(crate) fn parse_svg_rect(
    attrs: &HashMap<String, String>,
    _defs: &HashMap<String, Gradient>,
    inh: Inherited,
) -> Option<SvgShape> {
    // SVG defaults x/y to 0 (only width/height are required).
    let x: f32 = coord_or_zero(attrs, "x")?;
    let y: f32 = coord_or_zero(attrs, "y")?;
    let w: f32 = attrs
        .get("width")
        .and_then(|s| super::paints::parse_finite(s))?;
    let h: f32 = attrs
        .get("height")
        .and_then(|s| super::paints::parse_finite(s))?;
    // SVG: a rect with non-positive width/height is not rendered.
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    // A present-but-invalid radius rejects the element (never silently 0).
    let rx_attr = match attrs.get("rx") {
        None => None,
        Some(s) => Some(super::paints::parse_finite(s)?),
    };
    let ry_attr = match attrs.get("ry") {
        None => None,
        Some(s) => Some(super::paints::parse_finite(s)?),
    };
    if rx_attr.is_some_and(|v| v < 0.0) || ry_attr.is_some_and(|v| v < 0.0) {
        return None;
    }
    let rx = rx_attr.or(ry_attr).unwrap_or(0.0).min(w * 0.5);
    let ry = ry_attr.or(rx_attr).unwrap_or(0.0).min(h * 0.5);

    let mut path = Path2D::new();
    if rx > 0.0 && ry > 0.0 {
        path.add_rounded_rect_elliptic(Rect::new(x, y, w, h), rx, ry);
    } else {
        path.add_rect(Rect::new(x, y, w, h));
    }
    Some(common_shape_attrs(attrs, path, _defs, inh))
}

pub(crate) fn parse_svg_circle(
    attrs: &HashMap<String, String>,
    _defs: &HashMap<String, Gradient>,
    inh: Inherited,
) -> Option<SvgShape> {
    // SVG defaults cx/cy to 0 (radius attributes stay required).
    let cx: f32 = coord_or_zero(attrs, "cx")?;
    let cy: f32 = coord_or_zero(attrs, "cy")?;
    let r: f32 = attrs
        .get("r")
        .and_then(|s| super::paints::parse_finite(s))?;
    if r <= 0.0 {
        return None;
    }

    let mut path = Path2D::new();
    path.add_ellipse(cx, cy, r, r);
    Some(common_shape_attrs(attrs, path, _defs, inh))
}

pub(crate) fn parse_svg_ellipse(
    attrs: &HashMap<String, String>,
    _defs: &HashMap<String, Gradient>,
    inh: Inherited,
) -> Option<SvgShape> {
    // SVG defaults cx/cy to 0 (radius attributes stay required).
    let cx: f32 = coord_or_zero(attrs, "cx")?;
    let cy: f32 = coord_or_zero(attrs, "cy")?;
    let rx: f32 = attrs
        .get("rx")
        .and_then(|s| super::paints::parse_finite(s))?;
    let ry: f32 = attrs
        .get("ry")
        .and_then(|s| super::paints::parse_finite(s))?;
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }

    let mut path = Path2D::new();
    path.add_ellipse(cx, cy, rx, ry);
    Some(common_shape_attrs(attrs, path, _defs, inh))
}

pub(crate) fn parse_svg_line(
    attrs: &HashMap<String, String>,
    _defs: &HashMap<String, Gradient>,
    inh: Inherited,
) -> Option<SvgShape> {
    // SVG defaults every line coordinate to 0.
    let x1: f32 = coord_or_zero(attrs, "x1")?;
    let y1: f32 = coord_or_zero(attrs, "y1")?;
    let x2: f32 = coord_or_zero(attrs, "x2")?;
    let y2: f32 = coord_or_zero(attrs, "y2")?;

    let mut path = Path2D::new();
    path.move_to(x1, y1).line_to(x2, y2);
    let mut shape = common_shape_attrs(attrs, path, _defs, inh);
    shape.fill = None; // Lines have no fill by default
    Some(shape)
}

pub(crate) fn parse_svg_polygon(
    attrs: &HashMap<String, String>,
    _defs: &HashMap<String, Gradient>,
    inh: Inherited,
    close: bool,
) -> Option<SvgShape> {
    let points_str = attrs.get("points")?;
    // Reject the element on any malformed token (filtering would shift
    // coordinate pairing and render a different shape).
    let nums: Vec<f32> = points_str
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(super::paints::parse_finite)
        .collect::<Option<Vec<_>>>()?;

    if nums.len() < 4 || !nums.len().is_multiple_of(2) {
        return None;
    }

    let mut path = Path2D::new();
    path.move_to(nums[0], nums[1]);
    for chunk in nums[2..].chunks(2) {
        if chunk.len() == 2 {
            path.line_to(chunk[0], chunk[1]);
        }
    }
    if close {
        path.close();
    }
    Some(common_shape_attrs(attrs, path, _defs, inh))
}

pub(crate) fn parse_svg_path(
    attrs: &HashMap<String, String>,
    _defs: &HashMap<String, Gradient>,
    inh: Inherited,
) -> Result<Option<SvgShape>, super::SvgError> {
    let Some(d) = attrs.get("d") else {
        return Ok(None);
    };
    let Some(path) = parse_path_data(d)? else {
        return Ok(None);
    };
    Ok(Some(common_shape_attrs(attrs, path, _defs, inh)))
}
