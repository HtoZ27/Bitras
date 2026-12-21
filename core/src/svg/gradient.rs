use std::collections::HashMap;

use crate::color::{Color, Gradient, GradientSpread, GradientStop, LinearGradient, RadialGradient};

use super::paints::{parse_color, parse_finite};
use super::parse::parse_attrs;

pub const MAX_SVG_GRADIENTS: usize = 64;

fn skip_comment(xml: &str, at: usize) -> usize {
    match xml[at..].find("-->") {
        Some(e) => at + e + "-->".len(),
        None => xml.len(),
    }
}

fn skip_cdata(xml: &str, at: usize) -> usize {
    match xml[at..].find("]]>") {
        Some(e) => at + e + "]]>".len(),
        None => xml.len(),
    }
}

fn comment_before(xml: &str, pos: usize, tag_at: Option<usize>) -> Option<usize> {
    let c = pos + xml[pos..].find("<!--")?;
    if tag_at.is_none_or(|t| c < t) {
        Some(c)
    } else {
        None
    }
}

pub fn collect_gradients(xml: &str) -> Result<HashMap<String, Gradient>, super::SvgError> {
    let mut defs = HashMap::new();
    if !xml.contains("linearGradient") && !xml.contains("radialGradient") {
        return Ok(defs);
    }
    let mut pos = 0;
    loop {
        let lin = xml[pos..].find("<linearGradient");
        let rad = xml[pos..].find("<radialGradient");
        let next_def = lin.into_iter().chain(rad).min().map(|t| pos + t);
        if let Some(comment_at) = comment_before(xml, pos, next_def) {
            pos = skip_comment(xml, comment_at);
            if pos >= xml.len() {
                break;
            }
            continue;
        }
        // B5#21: gradient-looking text inside CDATA is not a definition.
        if let Some(cdata_at) = xml[pos..]
            .find("<![CDATA[")
            .map(|r| pos + r)
            .filter(|c| next_def.is_none_or(|t| *c < t))
        {
            pos = skip_cdata(xml, cdata_at);
            if pos >= xml.len() {
                break;
            }
            continue;
        }
        let (start, linear) = match (lin, rad) {
            (Some(l), Some(r)) => {
                if l <= r {
                    (pos + l, true)
                } else {
                    (pos + r, false)
                }
            }
            (Some(l), None) => (pos + l, true),
            (None, Some(r)) => (pos + r, false),
            (None, None) => break,
        };
        let after_lt = start + 1;
        let Some(tag_len) = super::parse::find_tag_gt(&xml[after_lt..]) else {
            break;
        };
        let tag_end = after_lt + tag_len;
        let tag_content = &xml[after_lt..tag_end];
        let name_end = tag_content
            .find(|c: char| c.is_whitespace())
            .unwrap_or(tag_content.len());
        let attrs = parse_attrs(&tag_content[name_end..]);
        let close_tag = if linear {
            "</linearGradient>"
        } else {
            "</radialGradient>"
        };
        let self_closing = tag_content.trim_end().ends_with('/');
        let inner = if self_closing {
            ""
        } else {
            match xml[tag_end + 1..].find(close_tag) {
                Some(i) => &xml[tag_end + 1..tag_end + 1 + i],
                None => {
                    pos = tag_end + 1;
                    continue;
                }
            }
        };
        pos = if self_closing {
            tag_end + 1
        } else {
            tag_end + 1 + inner.len() + close_tag.len()
        };
        let Some(id) = attrs
            .get("id")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.len() <= 128)
        else {
            continue;
        };
        // `spreadMethod` selects the tile mode (F-020); an unknown value
        // invalidates the whole gradient (SVG error handling), like the
        // other unsupported attributes below.
        let spread = match attrs.get("spreadMethod").map(|s| s.trim()) {
            None | Some("pad") => GradientSpread::Pad,
            Some("repeat") => GradientSpread::Repeat,
            Some("reflect") => GradientSpread::Reflect,
            Some(_) => continue,
        };
        if attrs
            .get("gradientUnits")
            .is_some_and(|u| u != "objectBoundingBox")
            || attrs.contains_key("gradientTransform")
            || attrs.contains_key("href")
            || attrs.contains_key("xlink:href")
        {
            continue;
        }
        if let Some(gradient) = build_gradient(&attrs, inner, linear, spread) {
            if !defs.contains_key(&id) && defs.len() >= MAX_SVG_GRADIENTS {
                crate::bitras_warn!("[bitras/svg] gradient count exceeds {MAX_SVG_GRADIENTS}; remaining gradients skipped");
                break;
            }
            defs.entry(id).or_insert(gradient);
        }
    }
    #[allow(unreachable_code)]
    Ok(defs)
}

fn build_gradient(
    attrs: &std::collections::HashMap<String, String>,
    inner: &str,
    linear: bool,
    spread: GradientSpread,
) -> Option<Gradient> {
    // Collect authored stops (bounded by a parser safety cap) into the
    // open stop list without resampling or truncating to a small cap.
    let mut collected: Vec<GradientStop> = Vec::new();
    let mut rest = inner;
    while collected.len() < 8192 {
        let stop_at = rest.find("<stop");
        if let Some(comment_at) = comment_before(rest, 0, stop_at) {
            match rest[comment_at..].find("-->") {
                Some(e) => {
                    rest = &rest[comment_at + e + 3..];
                    continue;
                }
                None => break,
            }
        }
        let Some(s) = stop_at else {
            break;
        };
        let base = s + "<stop".len();
        let Some(len) = super::parse::find_tag_gt(&rest[base..]) else {
            break;
        };
        let tag_content = &rest[base..base + len];
        rest = &rest[base + len + 1..];
        let stop_attrs = parse_attrs(tag_content);
        let Some(offset) = stop_attrs.get("offset").and_then(|s| parse_stop_offset(s)) else {
            continue;
        };
        let Some(color) = stop_attrs.get("stop-color").and_then(|s| parse_color(s)) else {
            continue;
        };
        let sop = stop_attrs
            .get("stop-opacity")
            .and_then(|s| parse_finite(s))
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        collected.push(GradientStop {
            offset,
            color: Color::rgba(color.r, color.g, color.b, color.a * sop),
        });
    }
    if collected.len() < 2 {
        return None;
    }
    let stops = collected;
    if linear {
        let x1 = attrs
            .get("x1")
            .and_then(|s| parse_fraction(s))
            .unwrap_or(0.0);
        let y1 = attrs
            .get("y1")
            .and_then(|s| parse_fraction(s))
            .unwrap_or(0.0);
        let x2 = attrs
            .get("x2")
            .and_then(|s| parse_fraction(s))
            .unwrap_or(1.0);
        let y2 = attrs
            .get("y2")
            .and_then(|s| parse_fraction(s))
            .unwrap_or(0.0);
        Some(Gradient::Linear(LinearGradient {
            start: (x1, y1),
            end: (x2, y2),
            spread,
            interp: crate::color::InterpSpace::Srgb,
            stops,
            dither: false,
        }))
    } else {
        let cx = attrs
            .get("cx")
            .and_then(|s| parse_fraction(s))
            .unwrap_or(0.5);
        let cy = attrs
            .get("cy")
            .and_then(|s| parse_fraction(s))
            .unwrap_or(0.5);
        let r = attrs
            .get("r")
            .and_then(|s| parse_fraction(s))
            .unwrap_or(0.5);
        if r <= 0.0 {
            return None;
        }
        Some(Gradient::Radial(RadialGradient {
            center: (cx, cy),
            radius: r,
            focal_radius: 0.0,
            focal_center: (cx, cy),
            spread,
            interp: crate::color::InterpSpace::Srgb,
            stops,
            dither: false,
        }))
    }
}

fn parse_fraction(s: &str) -> Option<f32> {
    let t = s.trim();
    if let Some(num) = t.strip_suffix('%') {
        Some(parse_finite(num)? / 100.0)
    } else {
        parse_finite(t)
    }
}

fn parse_stop_offset(s: &str) -> Option<f32> {
    Some(parse_fraction(s)?.clamp(0.0, 1.0))
}

pub fn extract_url_id(value: &str) -> Option<String> {
    let s = value.trim();
    if !s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("url(")) {
        return None;
    }
    let after = &s[4..];
    // Stop at the closing parenthesis so a fallback paint
    // (`url(#g) #00f`) does not leak into the fragment id.
    let close = after.find(')').unwrap_or(after.len());
    let mut inner = after[..close].trim();
    if inner.len() >= 2 {
        let b = inner.as_bytes();
        if (b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\'') {
            inner = inner[1..inner.len() - 1].trim();
        }
    }
    let id = inner.strip_prefix('#').unwrap_or(inner).trim();
    if id.is_empty() || id.len() > 128 {
        return None;
    }
    Some(id.to_string())
}
