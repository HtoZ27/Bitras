//! SVG element tree walker (facade leaf of `svg`).
//!
//! Tag-by-tag parsing with `<g>` recursion, per-element inheritance
//! derivation, and the element/attribute table. Shape builders live in
//! [`super::shapes`]; path data in [`super::path_data`].

use std::collections::HashMap;

#[cfg(feature = "svg-text")]
use crate::color::Color;
use crate::color::Gradient;
use crate::geometry::Rect;
use crate::scene::BlendMode;

use super::paints::{parse_finite, parse_length, Inherited};
use super::shapes::{
    parse_svg_circle, parse_svg_ellipse, parse_svg_line, parse_svg_path, parse_svg_polygon,
    parse_svg_rect,
};
use super::{SvgElement, SvgGroup, MAX_GROUP_DEPTH, MAX_SVG_ELEMENTS, MAX_USE_INSTANTIATIONS};
#[cfg(feature = "svg-text")]
use super::{SvgText, MAX_SVG_TEXT_LEN};

/// Byte index of the `>` closing a tag, skipping `>` inside quoted
/// attribute values (D-15: a naive `find('>')` truncated tags like
/// `<rect data-x="a>b" ...>`, dropping the element when the quoted
/// `>` preceded required attributes). All callers pass a slice that
/// starts at a tag name or in its attribute region, where quotes
/// only delimit values. An unterminated quote yields `None`.
pub(crate) fn find_tag_gt(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => match b {
                b'"' | b'\'' => quote = Some(b),
                b'>' => return Some(i),
                _ => {}
            },
        }
    }
    None
}

/// Find the first `<tag` opening whose name ends at a tag boundary,
/// skipping comments, CDATA sections, and other tags (quote-aware,
/// so a quoted `"<tag"` inside an attribute value never matches).
pub(crate) fn find_tag_start(xml: &str, tag: &str) -> Option<usize> {
    let pattern = format!("<{tag}");
    let bytes = xml.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find('<') {
        let lt = pos + rel;
        let rest = &xml[lt..];
        if rest.starts_with("<!--") {
            pos = match xml[lt + 4..].find("-->") {
                Some(e) => lt + 4 + e + 3,
                None => return None,
            };
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            pos = match xml[lt + 9..].find("]]>") {
                Some(e) => lt + 9 + e + 3,
                None => return None,
            };
            continue;
        }
        if rest.starts_with(&pattern) {
            let after = lt + pattern.len();
            if after >= xml.len()
                || matches!(bytes[after], b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')
            {
                return Some(lt);
            }
        }
        if rest.len() > 1 && rest.as_bytes()[1].is_ascii_alphabetic() {
            match find_tag_gt(&xml[lt + 1..]) {
                Some(g) => {
                    pos = lt + 1 + g + 1;
                    continue;
                }
                None => return None,
            }
        }
        pos = lt + 1;
    }
    None
}

pub(crate) fn extract_attributes(
    xml: &str,
    tag: &str,
) -> Option<std::collections::HashMap<String, String>> {
    let start = find_tag_start(xml, tag)?;
    let after_tag = &xml[start + 1 + tag.len()..];
    let end = find_tag_gt(after_tag)?;
    let attrs_str = &after_tag[..end];

    let mut attrs = std::collections::HashMap::new();
    let mut remaining = attrs_str.trim();

    while !remaining.is_empty() {
        remaining = remaining.trim_start();
        if remaining.is_empty() {
            break;
        }

        let eq_pos = match remaining.find('=') {
            Some(i) => i,
            None => break,
        };
        let key = remaining[..eq_pos].trim().to_string();
        remaining = remaining[eq_pos + 1..].trim_start();

        if remaining.starts_with('"') {
            remaining = &remaining[1..];
            let end_quote = remaining.find('"').unwrap_or(remaining.len());
            let value = decode_xml_entities(&remaining[..end_quote]);
            attrs.insert(key, value);
            remaining = if end_quote < remaining.len() {
                &remaining[end_quote + 1..]
            } else {
                ""
            };
        } else if remaining.starts_with('\'') {
            remaining = &remaining[1..];
            let end_quote = remaining.find('\'').unwrap_or(remaining.len());
            let value = decode_xml_entities(&remaining[..end_quote]);
            attrs.insert(key, value);
            remaining = if end_quote < remaining.len() {
                &remaining[end_quote + 1..]
            } else {
                ""
            };
        } else {
            break;
        }
    }

    Some(attrs)
}

/// One `<use>`-referencable definition (F-021): the element carrying an
/// `id`, kept as raw markup slices so the walker can re-parse the shadow
/// tree per `<use>` with the use element's inheritance context.
#[derive(Debug, Clone)]
pub(crate) struct UseDef {
    /// Tag name (`rect`, `g`, `symbol`, ...).
    pub(crate) tag: String,
    /// Attributes of the defining element (viewBox/preserveAspectRatio...).
    pub(crate) attrs: HashMap<String, String>,
    /// Whole element markup: `<rect .../>` or `<g>...</g>`.
    pub(crate) markup: String,
    /// Content between the open and close tags (`""` when self-closing).
    pub(crate) inner: String,
}

/// Upper bound on indexed `<use>` definitions, mirroring the gradient
/// collector's 64-definition cap (icons need a handful; the cap keeps a
/// hostile document from bloating the index).
pub(crate) const MAX_USE_DEFS: usize = 256;

/// Find the close tag matching an open tag whose content starts at `from`.
/// Returns `(index of '<' of the close tag, index just past its '>')`.
/// Nesting counts same-name opens (self-closing ones excluded); comments
/// are skipped. Returns `None` for unbalanced markup.
pub(crate) fn find_close_past(xml: &str, from: usize, tag: &str) -> Option<(usize, usize)> {
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}");
    let is_boundary = |b: u8| matches!(b, b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r');
    let mut nesting = 1usize;
    let mut pos = from;
    while let Some(rel) = xml[pos..].find('<') {
        let lt = pos + rel;
        let rest = &xml[lt..];
        if rest.starts_with("<!--") {
            pos = match xml[lt + 4..].find("-->") {
                Some(e) => lt + 4 + e + 3,
                None => return None,
            };
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            pos = match xml[lt + 9..].find("]]>") {
                Some(e) => lt + 9 + e + 3,
                None => return None,
            };
            continue;
        }
        if let Some(after) = rest.strip_prefix(&close_pat).map(|_| lt + close_pat.len()) {
            if after >= xml.len() || is_boundary(xml.as_bytes()[after]) {
                nesting -= 1;
                if nesting == 0 {
                    let gt = find_tag_gt(&xml[after..])? + after;
                    return Some((lt, gt + 1));
                }
                pos = after;
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix(&open_pat).map(|_| lt + open_pat.len()) {
            if after < xml.len() && is_boundary(xml.as_bytes()[after]) {
                let gt = after + find_tag_gt(&xml[after..])?;
                if !xml[lt..gt].trim_end().ends_with('/') {
                    nesting += 1;
                }
                pos = gt + 1;
                continue;
            }
        }
        // A different opening tag: skip quote-aware to its '>' so a
        // '<' (`</g>`, `<!--`, ...) inside a quoted attribute value
        // is never mistaken for markup.
        if rest.len() > 1 && rest.as_bytes()[1].is_ascii_alphabetic() {
            let gt = lt + 1 + find_tag_gt(&xml[lt + 1..])?;
            pos = gt + 1;
            continue;
        }
        pos = lt + 1;
    }
    None
}

/// Index every element carrying an `id` as a potential `<use>` target.
/// Raw pre-scan (like `gradient::collect_gradients`) so forward references
/// resolve; first definition wins, comments skipped at tag boundaries.
/// After the defs cap stops collection, report whether any further
/// element carries a not-yet-collected `id`. Over-limit documents
/// keep the first MAX_USE_DEFS defs and warn (F-222 truncation
/// policy; the older fail-the-parse contract was dropped).
fn has_more_unique_ids(xml: &str, mut pos: usize, defs: &HashMap<String, UseDef>) -> bool {
    while pos < xml.len() {
        let Some(rel) = xml[pos..].find('<') else {
            break;
        };
        let tag_start = pos + rel;
        if xml[tag_start..].starts_with("<!--") {
            pos = match xml[tag_start + 4..].find("-->") {
                Some(e) => tag_start + 4 + e + 3,
                None => return false,
            };
            continue;
        }
        if xml[tag_start..].starts_with("<![CDATA[") {
            // B6#25: ids inside CDATA are text, not definitions.
            pos = match xml[tag_start + 9..].find("]]>") {
                Some(e) => tag_start + 9 + e + 3,
                None => return false,
            };
            continue;
        }
        let after_lt = tag_start + 1;
        if after_lt >= xml.len() {
            break;
        }
        if xml[after_lt..].starts_with('/') || xml[after_lt..].starts_with('?') {
            pos = after_lt + 1;
            continue;
        }
        let Some(gt_rel) = find_tag_gt(&xml[after_lt..]) else {
            break;
        };
        let tag_end = after_lt + gt_rel;
        let tag_content = &xml[after_lt..tag_end];
        let name_end = tag_content
            .find(|c: char| c.is_whitespace())
            .unwrap_or(tag_content.len());
        let attrs = parse_attrs(&tag_content[name_end..]);
        if let Some(id) = attrs
            .get("id")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.len() <= 128)
        {
            if !defs.contains_key(&id) {
                return true;
            }
        }
        pos = tag_end + 1;
    }
    false
}

pub(crate) fn collect_use_defs(xml: &str) -> Result<HashMap<String, UseDef>, super::SvgError> {
    let mut defs: HashMap<String, UseDef> = HashMap::new();
    let mut pos = 0usize;
    while defs.len() < MAX_USE_DEFS {
        let Some(rel) = xml[pos..].find('<') else {
            break;
        };
        let tag_start = pos + rel;
        if xml[tag_start..].starts_with("<!--") {
            pos = match xml[tag_start + 4..].find("-->") {
                Some(e) => tag_start + 4 + e + 3,
                None => break,
            };
            continue;
        }
        if xml[tag_start..].starts_with("<![CDATA[") {
            pos = match xml[tag_start + 9..].find("]]>") {
                Some(e) => tag_start + 9 + e + 3,
                None => break,
            };
            continue;
        }
        let after_lt = tag_start + 1;
        if after_lt >= xml.len() {
            break;
        }
        if xml[after_lt..].starts_with('/') || xml[after_lt..].starts_with('?') {
            pos = after_lt + 1;
            continue;
        }
        let Some(gt_rel) = find_tag_gt(&xml[after_lt..]) else {
            break;
        };
        let tag_end = after_lt + gt_rel;
        let tag_content = &xml[after_lt..tag_end];
        let name_end = tag_content
            .find(|c: char| c.is_whitespace())
            .unwrap_or(tag_content.len());
        let tag_name = &tag_content[..name_end];
        let attrs = parse_attrs(&tag_content[name_end..]);
        if let Some(id) = attrs
            .get("id")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.len() <= 128)
        {
            // First definition wins (per document-order id resolution).
            if let std::collections::hash_map::Entry::Vacant(slot) = defs.entry(id) {
                let self_closing = tag_content.trim_end().ends_with('/');
                let captured = if self_closing {
                    Some((xml[tag_start..=tag_end].to_string(), String::new()))
                } else {
                    find_close_past(xml, tag_end + 1, tag_name).map(|(close_start, past)| {
                        (
                            xml[tag_start..past].to_string(),
                            xml[tag_end + 1..close_start].to_string(),
                        )
                    })
                };
                if let Some((markup, inner)) = captured {
                    slot.insert(UseDef {
                        tag: tag_name.to_string(),
                        attrs,
                        markup,
                        inner,
                    });
                }
            }
        }
        pos = tag_end + 1;
    }
    if defs.len() >= MAX_USE_DEFS && has_more_unique_ids(xml, pos, &defs) {
        crate::bitras_warn!(
            "[bitras/svg] definition count exceeds {MAX_USE_DEFS}; remaining definitions skipped"
        );
    }
    Ok(defs)
}

/// One `<marker>` definition (F-024): inner content plus the marker
/// element's own attributes (markerWidth/Height, refX/refY, orient,
/// markerUnits, viewBox, preserveAspectRatio).
#[derive(Debug, Clone)]
pub(crate) struct MarkerDef {
    pub(crate) inner: String,
    pub(crate) attrs: HashMap<String, String>,
}

mod defs;
pub(crate) mod filter_prims;

use filter_prims::{
    resolve_blur_ref, resolve_convolve_ref, resolve_displacement_ref, resolve_flood_ref,
    resolve_morphology_ref, resolve_offset_ref, resolve_turbulence_ref, FilterPrim,
    ParsedFilterGraph, ParsedFilterNode,
};

pub(crate) use filter_prims::{
    collect_color_matrices, collect_filter_chains, collect_filter_extras, collect_gaussian_blurs,
};
mod filters;

use defs::{append_marker_instances, fragment_id, resolve_mask_ref};
pub(crate) use defs::{
    collect_marker_defs, collect_mask_defs, collect_pattern_defs, SvgFilterExtra,
};

pub(crate) use filters::{
    apply_css, collect_clip_defs, collect_style_rules, decode_xml_entities, parse_attrs,
    parse_elements,
};
#[cfg(all(test, feature = "svg-text"))]
use filters::{cdata_literal, decode_text_content};

#[cfg(all(test, feature = "svg-text"))]
mod tests {
    use super::*;

    #[test]
    fn cdata_entities_stay_literal() {
        // D-3: the text scanner pushes CDATA through `cdata_literal`, then
        // `push_text_run` entity-decodes the accumulated buffer. Literal
        // `&amp;` / `&lt;` in CDATA must survive unchanged.
        let literal = cdata_literal("&amp; &lt;");
        assert_eq!(decode_text_content(&literal), "&amp; &lt;");
    }
}
