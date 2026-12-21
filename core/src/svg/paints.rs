//! SVG paint + inheritance resolution (facade leaf of `svg`).
//!
//! Pure translators: lengths, colors, caps, and the eager inheritance chain
//! (`Inherited`: root -> group -> self). No tree walking, no geometry.

use std::collections::HashMap;

use crate::color::Color;
use crate::geometry::DashPattern;
use crate::scene::ClipRule;

pub(crate) fn parse_length(s: &str) -> Option<f32> {
    let s = s.trim();
    // Numeric prefix + optional unit suffix (F-146 audit: units
    // were stripped silently, so 210mm became 210px). Absolute
    // CSS units convert at 96dpi; px/%/relative units (em, vw...)
    // keep their numeric value as before (no font/viewport context
    // here); unknown suffixes are rejected.
    let num_str = s.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.' && c != '-');
    let value = parse_finite(num_str)?;
    let unit = s[num_str.len()..].trim().to_ascii_lowercase();
    let factor = match unit.as_str() {
        "" | "px" | "%" | "em" | "rem" | "ex" | "ch" | "vw" | "vh" | "vmin" | "vmax" => 1.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        _ => return None,
    };
    let v = value * factor;
    v.is_finite().then_some(v)
}

/// B6#10: parse an SVG/CSS `font-size` length against the inherited
/// font size. `em`/`%` scale the parent, `rem` scales the root 16px,
/// `ex`/`ch` approximate 0.5em, absolute units convert at 96dpi, and
/// viewport units (`vw`/`vh`/`vmin`/`vmax`) are rejected (no viewport
/// context here). Non-positive or invalid values return `None` so the
/// caller inherits the parent/default size instead of dropping the text.
#[cfg(feature = "svg-text")]
pub(crate) fn parse_font_size(s: &str, parent_font_size: f32) -> Option<f32> {
    let parent = sanitize_font_size(parent_font_size);
    let s = s.trim();
    let num_str = s.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.' && c != '-');
    let value = parse_finite(num_str)?;
    if value.partial_cmp(&0.0).is_none_or(|o| o.is_le()) {
        return None;
    }
    let unit = s[num_str.len()..].trim().to_ascii_lowercase();
    let v = match unit.as_str() {
        "" | "px" => value,
        "%" => value / 100.0 * parent,
        "em" => value * parent,
        "rem" => value * 16.0,
        "ex" | "ch" => value * 0.5 * parent,
        "in" => value * 96.0,
        "cm" => value * 96.0 / 2.54,
        "mm" => value * 96.0 / 25.4,
        "pt" => value * 96.0 / 72.0,
        "pc" => value * 16.0,
        // vw/vh/vmin/vmax need viewport context: reject (inherit).
        _ => return None,
    };
    (v.is_finite() && v > 0.0).then_some(v)
}

/// Fallback font size: 16px when the value is non-finite or non-positive
/// (B6#10: never drop a text run over an invalid size).
#[cfg(feature = "svg-text")]
pub(crate) fn sanitize_font_size(font_size: f32) -> f32 {
    if font_size.is_finite() && font_size > 0.0 {
        font_size
    } else {
        16.0
    }
}

/// Parse an f32 and reject NaN / +/-Infinity (S-nan). Untrusted SVG input like
/// `1e999` parses to `+inf` and would otherwise flow unguarded into geometry
/// (bounding boxes, blur extents).
pub(crate) fn parse_finite(s: &str) -> Option<f32> {
    let v: f32 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

/// Canonical cap/join enums live in `crate::geometry`; these aliases keep
/// the SVG module paths stable for existing callers.
pub use crate::geometry::{StrokeCap as SvgLineCap, StrokeJoin as SvgLineJoin};

/// Decode standard base64 (whitespace-tolerant, padding optional) for
/// `<image>` data URIs (F-023). Hand-rolled: the core crate is
/// zero-dependency by design. Returns `None` on any invalid byte/length.
pub(crate) fn decode_base64(s: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let mut i = 0;
    while i < bytes.len() {
        let chunk = &bytes[i..(i + 4).min(bytes.len())];
        if chunk.len() < 2 {
            return None;
        }
        let mut vals = [0u32; 4];
        let mut pad = 0usize;
        for (j, &b) in chunk.iter().enumerate() {
            if b == b'=' {
                pad += 1;
            } else if pad > 0 {
                return None; // data after padding
            } else {
                vals[j] = val(b)?;
            }
        }
        if chunk.len() < 4 && pad > 0 {
            return None; // padding only valid in a full quad
        }
        let triple = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
        out.push((triple >> 16) as u8);
        let produced = match (chunk.len(), pad) {
            (4, 0) => 3,
            (4, 1) | (3, 0) => 2,
            (4, 2) | (2, 0) => 1,
            _ => return None,
        };
        if produced >= 2 {
            out.push((triple >> 8) as u8);
        }
        if produced >= 3 {
            out.push(triple as u8);
        }
        // B5#16: a padded quad is terminal -- data after padding is
        // malformed base64, not a second stream.
        if pad > 0 && i + 4 < bytes.len() {
            return None;
        }
        i += 4;
    }
    Some(out)
}

/// Apply a 20-value feColorMatrix (row-major 4x5, straight RGBA) to a
/// color, clamping each channel to [0, 1] (F-027). Non-finite inputs
/// were rejected at parse time, so only the source color can be wild --
/// clamped here like every other paint path.
pub(crate) fn apply_color_matrix(c: Color, m: &[f32; 20]) -> Color {
    let v = [c.r, c.g, c.b, c.a];
    let mut out = [0.0f32; 4];
    for (o, chunk) in out.iter_mut().zip(m.chunks(5)) {
        *o = (chunk[0] * v[0] + chunk[1] * v[1] + chunk[2] * v[2] + chunk[3] * v[3] + chunk[4])
            .clamp(0.0, 1.0);
    }
    Color::rgba(out[0], out[1], out[2], out[3])
}

/// One channel transfer function of `feComponentTransfer` (F-040,
/// audit #38): the SVG Filter Effects `feFuncR/G/B/A` types.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TransferFn {
    /// `identity` (also the default for a missing feFunc* element).
    Identity,
    /// `linear`: slope*v + intercept.
    Linear { slope: f32, intercept: f32 },
    /// `gamma`: amplitude * v^exponent + offset.
    Gamma {
        amplitude: f32,
        exponent: f32,
        offset: f32,
    },
    /// `table`: piecewise-linear over equally spaced knots in [0, 1].
    /// A single value is a constant function; empty never reaches here
    /// (empty tables parse as identity, per spec/usvg).
    Table(Vec<f32>),
    /// `discrete`: `floor(v * n)` selects the value (clamped).
    Discrete(Vec<f32>),
}

impl TransferFn {
    /// Evaluate the function at `v` (input clamped to [0, 1] first),
    /// result clamped to [0, 1] per the filter-effects spec.
    pub(crate) fn eval(&self, v: f32) -> f32 {
        // R-040: NaN input is transparent black, never NaN out.
        let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
        let out = match self {
            TransferFn::Identity => v,
            TransferFn::Linear { slope, intercept } => slope * v + intercept,
            TransferFn::Gamma {
                amplitude,
                exponent,
                offset,
            } => amplitude * v.powf(*exponent) + offset,
            TransferFn::Table(values) => {
                if values.len() == 1 {
                    values[0]
                } else if values.len() >= 2 {
                    let scaled = v * (values.len() - 1) as f32;
                    let lo = (scaled.floor() as usize).min(values.len() - 2);
                    let frac = scaled - lo as f32;
                    values[lo] * (1.0 - frac) + values[lo + 1] * frac
                } else {
                    v
                }
            }
            TransferFn::Discrete(values) => {
                if values.is_empty() {
                    v
                } else {
                    let idx = ((v * values.len() as f32).floor() as usize).min(values.len() - 1);
                    values[idx]
                }
            }
        };
        // R-040: gamma at v=0 with a negative exponent (or 0 * Inf)
        // produced NaN through the clamp; spec output is clamped, so
        // NaN degrades to 0.
        if out.is_nan() {
            0.0
        } else {
            out.clamp(0.0, 1.0)
        }
    }
}

/// Apply a resolved `feComponentTransfer` (R, G, B, A functions) to a
/// straight-RGBA color (F-040), mirroring `apply_color_matrix`.
pub(crate) fn apply_component_transfer(c: Color, fns: &[TransferFn; 4]) -> Color {
    Color::rgba(
        fns[0].eval(c.r),
        fns[1].eval(c.g),
        fns[2].eval(c.b),
        fns[3].eval(c.a),
    )
}

/// Parse a CSS `mix-blend-mode` value (F-033). Unknown values degrade
/// to SourceOver (the SVG initial value), matching CSS error handling
/// for the declaration as a whole.
pub(crate) fn parse_blend_mode(s: &str) -> crate::scene::BlendMode {
    use crate::scene::BlendMode;
    match s.trim().to_ascii_lowercase().as_str() {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        "plus-lighter" => BlendMode::Plus,
        _ => BlendMode::SourceOver,
    }
}

/// Parse `stroke-dasharray`: comma/whitespace separated lengths, or `none`.
///
/// Returns `Ok(None)` for `none` (and for an all-zero array, which SVG
/// treats as solid), `Ok(Some)` for the raw segment list, and `Err(())` for
/// invalid input -- per CSS the whole declaration is then ignored, so the
/// caller keeps the inherited value. Percentage lengths are rejected rather
/// than misread as user units.
fn parse_dash_array(s: &str, percent_base: f32) -> Result<Option<Vec<f32>>, ()> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    if s.is_empty() {
        return Err(());
    }
    let mut segments = Vec::new();
    for token in s.split(|c: char| c == ',' || c.is_whitespace()) {
        if token.is_empty() {
            continue;
        }
        // F-132: percentages resolve against the normalized
        // viewBox diagonal (spec); unresolved base rejects.
        let v = if let Some(pct) = token.strip_suffix('%') {
            if percent_base <= 0.0 {
                return Err(());
            }
            let v = parse_finite(pct).ok_or(())? / 100.0 * percent_base;
            if !v.is_finite() {
                return Err(());
            }
            v
        } else {
            parse_length(token).ok_or(())?
        };
        if v < 0.0 || !v.is_finite() {
            return Err(());
        }
        segments.push(v);
    }
    if segments.is_empty() {
        return Err(());
    }
    Ok(Some(segments))
}

/// Parse `stroke-dashoffset` (a length; negative values are allowed and the
/// phase wraps). Percentages resolve against the normalized viewBox
/// diagonal (`percent_base`, F-132), like `stroke-dasharray`.
fn parse_dash_offset(s: &str, percent_base: f32) -> Option<f32> {
    let s = s.trim();
    if let Some(pct) = s.strip_suffix('%') {
        if percent_base <= 0.0 {
            return None;
        }
        parse_finite(pct)
            .map(|v| v / 100.0 * percent_base)
            .filter(|v| v.is_finite())
    } else {
        parse_length(s)
    }
}

/// Parse `stroke-width` (F-219, eval D-19): a non-negative length, or a
/// percentage of the normalized viewBox diagonal (spec). Invalid or
/// negative values reject (the declaration inherits, CSS-style).
fn parse_stroke_width(s: &str, percent_base: f32) -> Option<f32> {
    let s = s.trim();
    let v = if let Some(pct) = s.strip_suffix('%') {
        if percent_base <= 0.0 {
            return None;
        }
        parse_finite(pct)? / 100.0 * percent_base
    } else {
        parse_length(s)?
    };
    (v.is_finite() && v >= 0.0).then_some(v)
}

/// Parse `stroke-linecap` (ASCII case-insensitive); unknown -> butt default.
/// B5#8: `None` for an invalid value so inheritance can keep the
/// parent's cap instead of resetting to the initial value.
fn parse_line_cap_opt(s: &str) -> Option<SvgLineCap> {
    match s.trim().to_ascii_lowercase().as_str() {
        "round" => Some(SvgLineCap::Round),
        "square" => Some(SvgLineCap::Square),
        "butt" => Some(SvgLineCap::Butt),
        _ => None,
    }
}

/// Parse `stroke-linejoin` (ASCII case-insensitive); unknown -> miter default.
/// B5#8: `None` for an invalid value (inherit instead of initial).
fn parse_line_join_opt(s: &str) -> Option<SvgLineJoin> {
    match s.trim().to_ascii_lowercase().as_str() {
        "round" => Some(SvgLineJoin::Round),
        "bevel" => Some(SvgLineJoin::Bevel),
        "miter" => Some(SvgLineJoin::Miter),
        _ => None,
    }
}

/// Parse `fill-rule` (ASCII case-insensitive); unknown -> nonzero default.
/// B5#8: `None` for an invalid value (inherit instead of initial).
fn parse_fill_rule_opt(s: &str) -> Option<ClipRule> {
    match s.trim().to_ascii_lowercase().as_str() {
        "evenodd" => Some(ClipRule::EvenOdd),
        "nonzero" => Some(ClipRule::NonZero),
        _ => None,
    }
}

/// Initial value of the SVG `color` property: `currentColor` with no `color`
/// set anywhere resolves to opaque black (CSS/SVG initial value).
fn default_current_color() -> Color {
    Color::rgba(0.0, 0.0, 0.0, 1.0)
}

/// Resolve a paint value (`fill`/`stroke`) against the inherited `color`:
/// `currentColor` (ASCII case-insensitive per spec) yields `current`,
/// anything else goes through [`parse_color`] unchanged.
fn resolve_paint(value: &str, current: Color) -> Option<Color> {
    if value.trim().eq_ignore_ascii_case("currentcolor") {
        return Some(current);
    }
    parse_color(value)
}

/// Inherited presentation attributes (SVG inheritance chain: root -> group
/// -> self), resolved eagerly at parse time -- no schema or renderer change.
///
/// `fill: None` = absent (black default applies); `Some(v)` = inherited
/// value, where `None` means an inherited `none` (stays unfilled).
/// One ancestor element for CSS combinator matching (F-130,
/// audit #52 remainder): tag (lowercased), id, class list.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AncestorInfo {
    pub(crate) tag: String,
    pub(crate) id: String,
    pub(crate) classes: Vec<String>,
    /// Authored attribute snapshot (pre-CSS) for attribute selectors.
    pub(crate) attrs: std::collections::HashMap<String, String>,
    /// 0-based index among element siblings (structural pseudos).
    pub(crate) sibling_index: usize,
    /// Previous element siblings, oldest first (sibling
    /// combinators / structural pseudo-classes). Snapshots inside
    /// carry an empty prefix to keep clones/drops shallow.
    pub(crate) prev_siblings: std::rc::Rc<Vec<AncestorInfo>>,
}

#[derive(Debug, Clone)]
pub(crate) struct Inherited {
    /// `color` property, for `currentColor` (initial: opaque black).
    pub(crate) color: Color,
    /// Resolved `fill`: `None` = absent (black default applies);
    /// `Some(v)` = value (`None` = explicit/inherited `none`, or an
    /// unresolvable value -- invalid paints inherit per spec, never initial).
    pub(crate) fill: Option<Option<Color>>,
    /// Resolved `stroke`: `None` = absent (no stroke); `Some(v)` =
    /// value, where `None` means an explicit/inherited `none` (no stroke)
    /// and invalid paints inherit rather than resetting to initial.
    pub(crate) stroke: Option<Option<Color>>,
    /// Resolved `fill-opacity` (default 1.0).
    pub(crate) fill_opacity: f32,
    /// Resolved `stroke-opacity` (default 1.0).
    pub(crate) stroke_opacity: f32,
    /// Resolved `stroke-width` (default 1.0).
    pub(crate) stroke_width: f32,
    /// Resolved `stroke-linecap` (default butt).
    pub(crate) line_cap: SvgLineCap,
    /// Resolved `stroke-linejoin` (default miter).
    pub(crate) line_join: SvgLineJoin,
    /// Resolved `stroke-miterlimit` (default 4.0). Values below 1 or
    /// non-finite are invalid and inherit.
    pub(crate) miter_limit: f32,
    /// Resolved `stroke-dasharray` segments (`None` = solid). Kept as raw
    /// lengths so a separately inherited `stroke-dashoffset` can be applied
    /// at leaf time; normalization happens in [`DashPattern::new`].
    pub(crate) dash: Option<Vec<f32>>,
    /// Resolved `stroke-dashoffset` (default 0.0, may be negative).
    pub(crate) dash_offset: f32,
    /// Resolved `fill-rule` (default nonzero; D18).
    pub(crate) fill_rule: ClipRule,
    /// Ancestor chain for CSS combinator matching (F-130),
    /// outermost first; excludes the current element.
    pub(crate) ancestors: Vec<AncestorInfo>,
    /// Whether `ancestors` is being built. Documents without any
    /// `<style>` rules skip the per-element chain cloning entirely
    /// (audit: `<use>` expansion paid O(depth) HashMap clones per
    /// instantiated element for a chain nothing would read).
    pub(crate) track_ancestors: bool,
    /// Sibling position of the element whose context this is
    /// being built for (set by the parse loop before `child()`).
    pub(crate) cur_sibling_index: usize,
    pub(crate) cur_prev_siblings: std::rc::Rc<Vec<AncestorInfo>>,
    /// Percentage-length base for dasharray resolution (F-132,
    /// audit #52): normalized viewBox diagonal
    /// `sqrt((w^2 + h^2) / 2)` set once at the document root;
    /// 0 = percentages unresolved (declaration rejected).
    pub(crate) dash_percent_base: f32,
}

impl Inherited {
    /// Chain root: spec initial values.
    pub(crate) fn root() -> Self {
        Self {
            color: default_current_color(),
            fill: None,
            stroke: None,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            line_cap: SvgLineCap::default(),
            line_join: SvgLineJoin::default(),
            miter_limit: crate::scene::DEFAULT_MITER_LIMIT,
            dash: None,
            dash_offset: 0.0,
            fill_rule: ClipRule::NonZero,
            ancestors: Vec::new(),
            track_ancestors: true,
            cur_sibling_index: 0,
            cur_prev_siblings: std::rc::Rc::new(Vec::new()),
            dash_percent_base: 0.0,
        }
    }

    /// Build the validated leaf pattern from the inherited array + offset.
    /// `None` = solid stroke (absent, `none`, or an unusable all-zero array).
    pub(crate) fn dash(&self) -> Option<DashPattern> {
        self.dash
            .as_ref()
            .and_then(|segments| DashPattern::new(segments, self.dash_offset))
    }

    /// Derive the child context: every own presentation attribute overrides
    /// for the subtree. Single resolution point -- leaf painters only read.
    pub(crate) fn child(&self, tag: &str, attrs: &HashMap<String, String>) -> Self {
        let color = attrs
            .get("color")
            .and_then(|s| parse_color(s))
            .unwrap_or(self.color);
        Self {
            color,
            fill: match attrs.get("fill") {
                // Gradient refs resolve downstream (or fall back below
                // without the flag) -- never as a solid paint here.
                Some(s) if s.trim_start().starts_with("url(") => self.fill,
                Some(s) if s.trim().eq_ignore_ascii_case("none") => Some(None),
                Some(s) => match resolve_paint(s, color) {
                    Some(c) => Some(Some(c)),
                    // Invalid paint declaration inherits (CSS parse-time
                    // rejection) instead of erasing the inherited fill.
                    None => self.fill,
                },
                None => self.fill,
            },
            stroke: match attrs.get("stroke") {
                Some(s) if s.trim_start().starts_with("url(") => self.stroke,
                Some(s) if s.trim().eq_ignore_ascii_case("none") => Some(None),
                Some(s) => match resolve_paint(s, color) {
                    Some(c) => Some(Some(c)),
                    None => self.stroke,
                },
                None => self.stroke,
            },
            fill_opacity: attrs
                .get("fill-opacity")
                .and_then(|s| parse_finite(s))
                .unwrap_or(self.fill_opacity),
            stroke_opacity: attrs
                .get("stroke-opacity")
                .and_then(|s| parse_finite(s))
                .unwrap_or(self.stroke_opacity),
            stroke_width: attrs
                .get("stroke-width")
                .and_then(|s| parse_stroke_width(s, self.dash_percent_base))
                .unwrap_or(self.stroke_width),
            line_cap: attrs
                .get("stroke-linecap")
                .and_then(|s| parse_line_cap_opt(s))
                .unwrap_or(self.line_cap),
            line_join: attrs
                .get("stroke-linejoin")
                .and_then(|s| parse_line_join_opt(s))
                .unwrap_or(self.line_join),
            miter_limit: attrs
                .get("stroke-miterlimit")
                .and_then(|s| parse_finite(s))
                .filter(|v| *v >= 1.0)
                .unwrap_or(self.miter_limit),
            // Invalid declarations inherit (CSS parse-time rejection);
            // explicit `none`/all-zero resets to solid.
            dash: match attrs.get("stroke-dasharray") {
                Some(s) => parse_dash_array(s, self.dash_percent_base)
                    .unwrap_or_else(|()| self.dash.clone()),
                None => self.dash.clone(),
            },
            dash_offset: attrs
                .get("stroke-dashoffset")
                .and_then(|s| parse_dash_offset(s, self.dash_percent_base))
                .unwrap_or(self.dash_offset),
            fill_rule: attrs
                .get("fill-rule")
                .and_then(|s| parse_fill_rule_opt(s))
                .unwrap_or(self.fill_rule),
            dash_percent_base: self.dash_percent_base,
            cur_sibling_index: 0,
            cur_prev_siblings: std::rc::Rc::new(Vec::new()),
            track_ancestors: self.track_ancestors,
            ancestors: if self.track_ancestors {
                let mut v = self.ancestors.clone();
                v.push(AncestorInfo {
                    tag: tag.to_ascii_lowercase(),
                    id: attrs.get("id").cloned().unwrap_or_default(),
                    classes: attrs
                        .get("class")
                        .map(|c| c.split_whitespace().map(|s| s.to_string()).collect())
                        .unwrap_or_default(),
                    attrs: attrs.clone(),
                    sibling_index: self.cur_sibling_index,
                    prev_siblings: self.cur_prev_siblings.clone(),
                });
                v
            } else {
                Vec::new()
            },
        }
    }
}

/// Full CSS named-color table (Color Module Level 4 keywords,
/// F-146 audit: only 8 names were recognized before, so common
/// colors like `orange` parsed as `none`). Returns sRGB bytes.
fn named_color(name: &str) -> Option<Color> {
    let (r, g, b): (u8, u8, u8) = match name {
        "aliceblue" => (0xF0, 0xF8, 0xFF),
        "antiquewhite" => (0xFA, 0xEB, 0xD7),
        "aqua" => (0x00, 0xFF, 0xFF),
        "aquamarine" => (0x7F, 0xFF, 0xD4),
        "azure" => (0xF0, 0xFF, 0xFF),
        "beige" => (0xF5, 0xF5, 0xDC),
        "bisque" => (0xFF, 0xE4, 0xC4),
        "blanchedalmond" => (0xFF, 0xEB, 0xCD),
        "blueviolet" => (0x8A, 0x2B, 0xE2),
        "brown" => (0xA5, 0x2A, 0x2A),
        "burlywood" => (0xDE, 0xB8, 0x87),
        "cadetblue" => (0x5F, 0x9E, 0xA0),
        "chartreuse" => (0x7F, 0xFF, 0x00),
        "chocolate" => (0xD2, 0x69, 0x1E),
        "coral" => (0xFF, 0x7F, 0x50),
        "cornflowerblue" => (0x64, 0x95, 0xED),
        "cornsilk" => (0xFF, 0xF8, 0xDC),
        "crimson" => (0xDC, 0x14, 0x3C),
        "cyan" => (0x00, 0xFF, 0xFF),
        "darkblue" => (0x00, 0x00, 0x8B),
        "darkcyan" => (0x00, 0x8B, 0x8B),
        "darkgoldenrod" => (0xB8, 0x86, 0x0B),
        "darkgray" | "darkgrey" => (0xA9, 0xA9, 0xA9),
        "darkgreen" => (0x00, 0x64, 0x00),
        "darkkhaki" => (0xBD, 0xB7, 0x6B),
        "darkmagenta" => (0x8B, 0x00, 0x8B),
        "darkolivegreen" => (0x55, 0x6B, 0x2F),
        "darkorange" => (0xFF, 0x8C, 0x00),
        "darkorchid" => (0x99, 0x32, 0xCC),
        "darkred" => (0x8B, 0x00, 0x00),
        "darksalmon" => (0xE9, 0x96, 0x7A),
        "darkseagreen" => (0x8F, 0xBC, 0x8F),
        "darkslateblue" => (0x48, 0x3D, 0x8B),
        "darkslategray" | "darkslategrey" => (0x2F, 0x4F, 0x4F),
        "darkturquoise" => (0x00, 0xCE, 0xD1),
        "darkviolet" => (0x94, 0x00, 0xD3),
        "deeppink" => (0xFF, 0x14, 0x93),
        "deepskyblue" => (0x00, 0xBF, 0xFF),
        "dimgray" | "dimgrey" => (0x69, 0x69, 0x69),
        "dodgerblue" => (0x1E, 0x90, 0xFF),
        "firebrick" => (0xB2, 0x22, 0x22),
        "floralwhite" => (0xFF, 0xFA, 0xF0),
        "forestgreen" => (0x22, 0x8B, 0x22),
        "gainsboro" => (0xDC, 0xDC, 0xDC),
        "ghostwhite" => (0xF8, 0xF8, 0xFF),
        "gold" => (0xFF, 0xD7, 0x00),
        "goldenrod" => (0xDA, 0xA5, 0x20),
        "greenyellow" => (0xAD, 0xFF, 0x2F),
        "honeydew" => (0xF0, 0xFF, 0xF0),
        "hotpink" => (0xFF, 0x69, 0xB4),
        "indianred" => (0xCD, 0x5C, 0x5C),
        "indigo" => (0x4B, 0x00, 0x82),
        "ivory" => (0xFF, 0xFF, 0xF0),
        "khaki" => (0xF0, 0xE6, 0x8C),
        "lavender" => (0xE6, 0xE6, 0xFA),
        "lavenderblush" => (0xFF, 0xF0, 0xF5),
        "lawngreen" => (0x7C, 0xFC, 0x00),
        "lemonchiffon" => (0xFF, 0xFA, 0xCD),
        "lightblue" => (0xAD, 0xD8, 0xE6),
        "lightcoral" => (0xF0, 0x80, 0x80),
        "lightcyan" => (0xE0, 0xFF, 0xFF),
        "lightgoldenrodyellow" => (0xFA, 0xFA, 0xD2),
        "lightgray" | "lightgrey" => (0xD3, 0xD3, 0xD3),
        "lightgreen" => (0x90, 0xEE, 0x90),
        "lightpink" => (0xFF, 0xB6, 0xC1),
        "lightsalmon" => (0xFF, 0xA0, 0x7A),
        "lightseagreen" => (0x20, 0xB2, 0xAA),
        "lightskyblue" => (0x87, 0xCE, 0xFA),
        "lightslategray" | "lightslategrey" => (0x77, 0x88, 0x99),
        "lightsteelblue" => (0xB0, 0xC4, 0xDE),
        "lightyellow" => (0xFF, 0xFF, 0xE0),
        "lime" => (0x00, 0xFF, 0x00),
        "limegreen" => (0x32, 0xCD, 0x32),
        "linen" => (0xFA, 0xF0, 0xE6),
        "magenta" => (0xFF, 0x00, 0xFF),
        "mediumaquamarine" => (0x66, 0xCD, 0xAA),
        "mediumblue" => (0x00, 0x00, 0xCD),
        "mediumorchid" => (0xBA, 0x55, 0xD3),
        "mediumpurple" => (0x93, 0x70, 0xDB),
        "mediumseagreen" => (0x3C, 0xB3, 0x71),
        "mediumslateblue" => (0x7B, 0x68, 0xEE),
        "mediumspringgreen" => (0x00, 0xFA, 0x9A),
        "mediumturquoise" => (0x48, 0xD1, 0xCC),
        "mediumvioletred" => (0xC7, 0x15, 0x85),
        "midnightblue" => (0x19, 0x19, 0x70),
        "mintcream" => (0xF5, 0xFF, 0xFA),
        "mistyrose" => (0xFF, 0xE4, 0xE1),
        "moccasin" => (0xFF, 0xE4, 0xB5),
        "navajowhite" => (0xFF, 0xDE, 0xAD),
        "navy" => (0x00, 0x00, 0x80),
        "oldlace" => (0xFD, 0xF5, 0xE6),
        "olive" => (0x80, 0x80, 0x00),
        "olivedrab" => (0x6B, 0x8E, 0x23),
        "orange" => (0xFF, 0xA5, 0x00),
        "orangered" => (0xFF, 0x45, 0x00),
        "orchid" => (0xDA, 0x70, 0xD6),
        "palegoldenrod" => (0xEE, 0xE8, 0xAA),
        "palegreen" => (0x98, 0xFB, 0x98),
        "paleturquoise" => (0xAF, 0xEE, 0xEE),
        "palevioletred" => (0xDB, 0x70, 0x93),
        "papayawhip" => (0xFF, 0xEF, 0xD5),
        "peachpuff" => (0xFF, 0xDA, 0xB9),
        "peru" => (0xCD, 0x85, 0x3F),
        "pink" => (0xFF, 0xC0, 0xCB),
        "plum" => (0xDD, 0xA0, 0xDD),
        "powderblue" => (0xB0, 0xE0, 0xE6),
        "purple" => (0x80, 0x00, 0x80),
        "rebeccapurple" => (0x66, 0x33, 0x99),
        "rosybrown" => (0xBC, 0x8F, 0x8F),
        "royalblue" => (0x41, 0x69, 0xE1),
        "saddlebrown" => (0x8B, 0x45, 0x13),
        "salmon" => (0xFA, 0x80, 0x72),
        "sandybrown" => (0xF4, 0xA4, 0x60),
        "seagreen" => (0x2E, 0x8B, 0x57),
        "seashell" => (0xFF, 0xF5, 0xEE),
        "sienna" => (0xA0, 0x52, 0x2D),
        "silver" => (0xC0, 0xC0, 0xC0),
        "skyblue" => (0x87, 0xCE, 0xEB),
        "slateblue" => (0x6A, 0x5A, 0xCD),
        "slategray" | "slategrey" => (0x70, 0x80, 0x90),
        "snow" => (0xFF, 0xFA, 0xFA),
        "springgreen" => (0x00, 0xFF, 0x7F),
        "steelblue" => (0x46, 0x82, 0xB4),
        "tan" => (0xD2, 0xB4, 0x8C),
        "teal" => (0x00, 0x80, 0x80),
        "thistle" => (0xD8, 0xBF, 0xD8),
        "tomato" => (0xFF, 0x63, 0x47),
        "turquoise" => (0x40, 0xE0, 0xD0),
        "violet" => (0xEE, 0x82, 0xEE),
        "wheat" => (0xF5, 0xDE, 0xB3),
        "whitesmoke" => (0xF5, 0xF5, 0xF5),
        "yellowgreen" => (0x9A, 0xCD, 0x32),
        _ => return None,
    };
    Some(Color::rgba(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        1.0,
    ))
}

pub(crate) fn parse_color(s: &str) -> Option<Color> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    if lower == "none" || s.is_empty() {
        return None;
    }

    // Named colors (common ones; full CSS table via named_color)
    match lower.as_str() {
        "black" => return Some(Color::rgba(0.0, 0.0, 0.0, 1.0)),
        "white" => return Some(Color::rgba(1.0, 1.0, 1.0, 1.0)),
        "red" => return Some(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        "green" => return Some(Color::rgba(0.0, 0.5, 0.0, 1.0)),
        "blue" => return Some(Color::rgba(0.0, 0.0, 1.0, 1.0)),
        "yellow" => return Some(Color::rgba(1.0, 1.0, 0.0, 1.0)),
        "gray" | "grey" => return Some(Color::rgba(0.5, 0.5, 0.5, 1.0)),
        "transparent" => return Some(Color::rgba(0.0, 0.0, 0.0, 0.0)),
        _ => {
            if let Some(c) = named_color(&lower) {
                return Some(c);
            }
        }
    }

    // Hex colors: #RGB, #RRGGBB, #RRGGBBAA
    if let Some(hex) = s.strip_prefix('#') {
        // The arms below slice by byte index; non-ASCII input can make
        // the byte length match an arm while a slice lands inside a
        // UTF-8 codepoint (panic on untrusted SVG). Reject it first.
        if !hex.is_ascii() {
            return None;
        }
        return match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                Some(Color::rgba(
                    (r * 17) as f32 / 255.0,
                    (g * 17) as f32 / 255.0,
                    (b * 17) as f32 / 255.0,
                    1.0,
                ))
            }
            4 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                let a = u8::from_str_radix(&hex[3..4], 16).ok()?;
                Some(Color::rgba(
                    (r * 17) as f32 / 255.0,
                    (g * 17) as f32 / 255.0,
                    (b * 17) as f32 / 255.0,
                    (a * 17) as f32 / 255.0,
                ))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Color::rgba(
                    r as f32 / 255.0,
                    g as f32 / 255.0,
                    b as f32 / 255.0,
                    1.0,
                ))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Color::rgba(
                    r as f32 / 255.0,
                    g as f32 / 255.0,
                    b as f32 / 255.0,
                    a as f32 / 255.0,
                ))
            }
            _ => None,
        };
    }

    // rgb()/rgba(): numeric (0..255) or percentage components.
    // B5#17/R-040: CSS clamps components into range (300 -> 255,
    // -5 -> 0, alpha > 1 -> 1) instead of leaking out-of-domain
    // channels into Color's public fields.
    let chan = |tok: &str| -> Option<f32> {
        let tok = tok.trim();
        let v = if let Some(pct) = tok.strip_suffix('%') {
            parse_finite(pct)? / 100.0 * 255.0
        } else {
            parse_finite(tok)?
        };
        Some(v.clamp(0.0, 255.0))
    };
    let alpha = |tok: &str| -> Option<f32> {
        let tok = tok.trim();
        let v = if let Some(pct) = tok.strip_suffix('%') {
            parse_finite(pct)? / 100.0
        } else {
            parse_finite(tok)?
        };
        Some(v.clamp(0.0, 1.0))
    };
    if let Some(inner) = lower.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() == 3 {
            return Some(Color::rgba(
                chan(parts[0])? / 255.0,
                chan(parts[1])? / 255.0,
                chan(parts[2])? / 255.0,
                1.0,
            ));
        }
    }
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() == 4 {
            return Some(Color::rgba(
                chan(parts[0])? / 255.0,
                chan(parts[1])? / 255.0,
                chan(parts[2])? / 255.0,
                alpha(parts[3])?,
            ));
        }
    }

    None
}
