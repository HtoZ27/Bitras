//! SVG parsing and conversion to render nodes.
//!
//! Provides a lightweight SVG parser that converts SVG elements into
//! [`SvgDocument`] which can be converted to scene graph nodes.
//!
//! # Supported SVG Elements
//!
//! - `<rect>` with optional `rx`/`ry` for rounded corners
//! - `<circle>` and `<ellipse>`
//! - `<line>`, `<polyline>`, `<polygon>`
//! - `<path>` with M, L, H, V, C, S, Q, T, A, Z commands
//! - `<g>` groups with transform attributes
//! - Basic fill/stroke colors (named colors, hex, rgb())
//! - Stroke styling: width, `stroke-linecap`, `stroke-linejoin`,
//!   `stroke-dasharray` and `stroke-dashoffset` (inherited; percent lengths
//!   are not resolved)
//! - Linear/radial gradients (behind the `svg-gradient` feature), including
//!   `spreadMethod="repeat"|"reflect"`
//! - `<use>` shadow-tree clones of shapes, groups and `<symbol>`s (x/y
//!   placement, symbol viewBox fitting; `<defs>` content renders only
//!   through references)
//! - `<clipPath>` (userSpaceOnUse and objectBoundingBox) via `clip-path`
//!   on shapes and groups
//! - `<image>` with base64 `data:` URIs (decoded by the embedding app via
//!   [`SvgDocument::resolve_images`]; core stays dependency-free)
//! - `<marker>` on `marker`/`marker-start`/`marker-mid`/`marker-end`
//!   (orient auto/auto-start-reverse/fixed, strokeWidth/userSpaceOnUse)
//! - `<pattern>` fills (userSpaceOnUse/objectBoundingBox units, tiled
//!   clones clipped to the shape)
//! - `mix-blend-mode` on shapes/groups (isolated-layer composite blend)
//! - `<mask>` (luminance masks on shapes/groups)
//! - Full `filter` chains (named graphs executed as named
//!   surfaces, F-066/F-106/F-124; bakeable primitives bake at
//!   parse), `<textPath>` (F-131), CSS `<style>` rules with
//!   descendant/child combinators (F-057/F-130; sibling and
//!   pseudo-class selectors unsupported)
//!
//! # Unsupported (yet)
//!
//! - `<text>` beyond single-line runs (`<tspan>` absolute x/y or
//!   dy starts a new run, behind `svg-text`; `<textPath>` puts
//!   glyphs on a path, `side="right"` reverses layout direction)
//! - `<text>` shear/mirror element transforms (degrade to the
//!   unrotated run, F-087)

#[cfg(not(feature = "svg-gradient"))]
use std::collections::HashMap;

use crate::color::{Color, Gradient};
use crate::geometry::{DashPattern, Path2D, Rect};

#[cfg(feature = "svg-gradient")]
mod gradient;

mod aspect;
mod paints;
mod parse;
mod path_data;
mod primitives;
#[cfg(feature = "svg-selectors")]
pub(crate) mod selectors;
mod shapes;
mod transform;

pub use aspect::{PreserveAspectRatio, SvgAlign, SvgAlignX, SvgAlignY, SvgFit};
pub use primitives::SvgPrimitive;
pub use transform::SvgTransform;

#[cfg(test)]
mod tests_paints;
#[cfg(test)]
mod tests_parse;

// Re-exported paint styling: external renderers match on these paths.
pub use paints::{SvgLineCap, SvgLineJoin};

/// A parsed SVG document containing a tree of SVG elements.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgDocument {
    /// Root elements of the SVG document.
    pub elements: Vec<SvgElement>,
    /// ViewBox of the SVG (x, y, width, height).
    pub view_box: Option<(f32, f32, f32, f32)>,
    /// Intrinsic width (from the `width` attribute).
    pub width: Option<f32>,
    /// Intrinsic height (from the `height` attribute).
    pub height: Option<f32>,
    /// Root `preserveAspectRatio` (D18). Defaults to `xMidYMid meet`.
    pub preserve_aspect: PreserveAspectRatio,
}

/// A single SVG element.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)] // Shape carries full styling; boxing would break the public match API
pub enum SvgElement {
    /// A filled/stroked shape.
    Shape(SvgShape),
    /// A group of elements with optional transform and opacity.
    Group(SvgGroup),
    /// A single-line text run (expanded to [`crate::command::RenderCommand::DrawTextRun`] at batch time).
    Text(SvgText),
    /// A raster image (`<image>`, F-023), painted via a `DrawImage`
    /// command at batch time once its source is decoded.
    Image(SvgImage),
}

/// A raster image element (`<image>`), F-023.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgImage {
    /// Destination rectangle in user units (`x`/`y`/`width`/`height`).
    pub rect: Rect,
    /// Optional element transform.
    pub transform: Option<SvgTransform>,
    /// Element opacity (`opacity` attribute, default 1.0).
    pub opacity: f32,
    /// `preserveAspectRatio` of the image viewport (default meet).
    pub preserve_aspect: PreserveAspectRatio,
    /// Encoded or decoded pixel source.
    pub source: SvgImageSource,
}

/// Pixel source of an [`SvgImage`].
#[derive(Debug, Clone, PartialEq)]
pub enum SvgImageSource {
    /// Encoded bytes from a base64 `data:` URI, not yet decoded.
    /// `bitras-core` is zero-dependency, so decoding is the embedding
    /// application's job ([`SvgDocument::resolve_images`]); images that
    /// stay encoded paint nothing.
    Encoded {
        /// MIME type from the data URI (`image/png`, ...).
        mime: String,
        /// Decoded-from-base64 container bytes (PNG/JPEG/...).
        bytes: std::sync::Arc<[u8]>,
    },
    /// Decoded pixels registered in the global image store.
    Decoded(crate::resources::handle::ImageHandle),
}

/// SVG `text-anchor` (R-037): where the anchored text run sits
/// relative to its `x` position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SvgTextAnchor {
    #[default]
    Start,
    Middle,
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SvgText {
    pub x: f32,
    pub y: f32,
    pub font_size: f32,
    /// Resolved `font-weight` (100..=900-ish, clamped 1..=1000);
    /// 400 when unspecified (R-037: captured at parse, not dropped).
    pub font_weight: u16,
    /// Resolved `text-anchor`; `Start` when unspecified.
    pub text_anchor: SvgTextAnchor,
    pub fill: Option<Color>,
    pub fill_opacity: f32,
    pub family: Option<String>,
    pub content: String,
    /// Optional element transform. The anchor is fully transformed;
    /// rotation+uniform scale carry into glyphs (F-087), shear/flip
    /// degrade to the unrotated run.
    pub transform: Option<SvgTransform>,
    /// `<textPath>` layout (F-131, audit #52 remainder): glyphs
    /// are placed along this resolved path (element user space)
    /// starting at `start_offset` px. `None` = straight run.
    pub text_path: Option<SvgTextPath>,
}

/// A resolved `<textPath>` reference (F-131): the referenced
/// `<path>` geometry in the text element's user space plus the
/// `startOffset` in px (percentages resolved against path
/// length at parse time).
#[derive(Debug, Clone, PartialEq)]
pub struct SvgTextPath {
    pub path: Path2D,
    pub start_offset: f32,
    /// `side="right"` (F-223, eval D-18): glyphs lay out along the
    /// path in reverse (measured back from the path end, rotated
    /// 180 degrees). `false` = `side="left"` (default).
    pub right_side: bool,
}

/// A resolved `clip-path` (F-022): the union of a `<clipPath>`'s child
/// shapes as one path, filled NonZero. Overlapping children union under
/// NonZero (winding >= 1 inside), and counter-wound children cut holes;
/// only a child's own `clip-rule="evenodd"` self-holes are approximated
/// (treated as NonZero).
#[derive(Debug, Clone, PartialEq)]
pub struct SvgClip {
    /// Combined clip geometry in clipPathUnits space.
    pub path: Path2D,
    /// `true` for `clipPathUnits="objectBoundingBox"` (fractions of the
    /// referencing element's bounding box), `false` for the default
    /// `userSpaceOnUse`.
    pub object_bounding_box: bool,
}

/// A group of SVG elements with optional transform.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgGroup {
    /// Child elements.
    pub children: Vec<SvgElement>,
    /// Optional opacity for the group.
    pub opacity: Option<f32>,
    /// Optional parsed transform.
    pub transform: Option<SvgTransform>,
    /// Optional `clip-path` clipping the whole group (F-022).
    pub clip: Option<SvgClip>,
    /// Optional `mask` multiplying the whole group (F-034).
    pub mask: Option<SvgMask>,
    /// `mix-blend-mode` for the group's isolated composite (F-033).
    pub mix_blend: crate::scene::BlendMode,
    /// `filter` feGaussianBlur sigma for the group layer (F-035).
    pub blur: Option<f32>,
    /// Single-`feFlood` filter replacing the group paint (F-036).
    pub flood: Option<SvgFlood>,
    /// Single-`feOffset` shift for the group's layer (F-036).
    pub filter_offset: Option<(f32, f32)>,
    /// Single-`feMorphology` filter for the group's layer (F-054).
    pub morphology: Option<crate::scene::Morphology>,
    /// Single-`feConvolveMatrix` filter for the group's layer (F-055).
    pub convolve: Option<crate::scene::Convolve>,
    /// Single-`feTurbulence` filter for the group's layer (F-060).
    pub turbulence: Option<crate::scene::Turbulence>,
    /// Single-`feDisplacementMap` filter for the group's layer (F-060).
    pub displacement: Option<crate::scene::Displacement>,
    /// Full ordered filter chain (F-066/F-106): named filter graph
    /// replayed in document order; bakeables still bake at parse.
    /// `None` = single-primitive fields above.
    pub filter_chain: Option<crate::scene::FilterGraph>,
}

/// A resolved `<pattern>` paint (F-025): tile content elements plus the
/// tile geometry, painted by repeating the tile across the shape and
/// clipping to the shape path at batch time.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgPattern {
    /// Tile content elements (clone per tile cell at paint time).
    pub elements: Vec<SvgElement>,
    /// Tile offset (`x`/`y` attributes, in patternUnits space).
    pub x: f32,
    pub y: f32,
    /// Tile size (`width`/`height` attributes, in patternUnits space).
    pub width: f32,
    pub height: f32,
    /// `patternUnits`: `false` = userSpaceOnUse (default), `true` =
    /// objectBoundingBox (fractions of the referencing shape's bbox).
    pub object_bounding_box: bool,
    /// `patternContentUnits`: `false` = userSpaceOnUse (default),
    /// `true` = objectBoundingBox (contents scale by the bbox size).
    pub content_object_bounding_box: bool,
    /// `patternTransform`, applied inside each tile placement.
    pub transform: Option<SvgTransform>,
}

/// A resolved `<mask>` paint (F-034, #34): mask content elements plus
/// the mask region geometry, applied by multiplying the element's
/// isolated rendering by the mask's luminancexalpha at composite time.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgMask {
    /// Mask content elements (rendered per masked element).
    pub elements: Vec<SvgElement>,
    /// Region x/y/width/height in maskUnits space. Defaults follow SVG:
    /// -10%, -10%, 120%, 120% for objectBoundingBox units.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// `maskUnits`: `true` = objectBoundingBox (default),
    /// `false` = userSpaceOnUse.
    pub object_bounding_box: bool,
    /// `maskContentUnits`: `false` = userSpaceOnUse (default),
    /// `true` = objectBoundingBox (contents scale by the bbox size).
    pub content_object_bounding_box: bool,
    /// `mask-type`: `true` = alpha mask (multiply by mask alpha),
    /// `false` = luminance mask (default; multiply by
    /// luminance x alpha) (F-052).
    pub alpha: bool,
}

/// A resolved single-`feFlood` filter (F-036): fills the filter region
/// with a solid color, replacing the source graphic.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgFlood {
    /// Flood color (flood-color x flood-opacity alpha).
    pub color: Color,
    /// Region x/y/width/height in filterUnits space (SVG defaults:
    /// -10%/-10%/120%/120% for objectBoundingBox).
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// `filterUnits`: `true` = objectBoundingBox (default),
    /// `false` = userSpaceOnUse.
    pub object_bounding_box: bool,
}

/// A shape with path geometry and styling.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgShape {
    /// The path geometry.
    pub path: Path2D,
    /// Fill color (None = no fill).
    pub fill: Option<Color>,
    /// Fractional gradient replacing the fill (`None` = solid fill).
    pub fill_gradient: Option<Gradient>,
    /// Resolved `<pattern>` replacing the fill (`None` = not a pattern).
    pub fill_pattern: Option<SvgPattern>,
    /// Resolved `<pattern>` for `stroke="url(#..)"` (B6#13); the split
    /// paints it through the stroke outline. `None` = not a pattern.
    pub stroke_pattern: Option<SvgPattern>,
    /// Stroke color (None = no stroke).
    pub stroke: Option<Color>,
    /// Fractional gradient referenced by `stroke="url(#..)"`
    /// (D-17). Core strokes are solid-only today, so painters use
    /// `stroke` (the explicit fallback paint, else the gradient's
    /// first-stop colour) while this preserves the referenced
    /// paint server at parse level instead of dropping it to
    /// `stroke: None`.
    pub stroke_gradient: Option<Gradient>,
    /// Stroke width.
    pub stroke_width: f32,
    /// Stroke end caps (`stroke-linecap`; default butt).
    pub line_cap: SvgLineCap,
    /// Stroke corner joins (`stroke-linejoin`; default miter).
    pub line_join: SvgLineJoin,
    /// Stroke miter limit (`stroke-miterlimit`; default 4.0).
    pub miter_limit: f32,
    /// Stroke dash pattern (`stroke-dasharray` + `stroke-dashoffset`;
    /// `None` = solid). Lengths are user-space units and scale with the
    /// rendered stroke width.
    pub dash: Option<DashPattern>,
    /// Fill rule (`fill-rule`; default nonzero). D18.
    pub fill_rule: crate::scene::ClipRule,
    /// Fill opacity.
    pub fill_opacity: f32,
    /// Stroke opacity.
    pub stroke_opacity: f32,
    /// Optional element transform (applied before the group chain).
    pub transform: Option<SvgTransform>,
    /// Optional `clip-path` clipping this shape (F-022).
    pub clip: Option<SvgClip>,
    /// Optional `mask` multiplying this shape (F-034).
    pub mask: Option<SvgMask>,
    /// `vector-effect="non-scaling-stroke"` (F-029, #72): the stroke
    /// width (and dash lengths) are used as device pixels, unscaled by
    /// the viewBox fit and element transforms.
    pub non_scaling_stroke: bool,
    /// `mix-blend-mode` for this shape's isolated composite (F-033).
    pub mix_blend: crate::scene::BlendMode,
    /// `filter` feGaussianBlur sigma for this shape's layer (F-035).
    pub blur: Option<f32>,
    /// Single-`feFlood` filter replacing this shape's paint (F-036).
    pub flood: Option<SvgFlood>,
    /// Single-`feOffset` shift for this shape's layer (F-036).
    pub filter_offset: Option<(f32, f32)>,
    /// Single-`feMorphology` filter for this shape's layer (F-054).
    pub morphology: Option<crate::scene::Morphology>,
    /// Single-`feConvolveMatrix` filter for this shape's layer (F-055).
    pub convolve: Option<crate::scene::Convolve>,
    /// Single-`feTurbulence` filter for this shape's layer (F-060).
    pub turbulence: Option<crate::scene::Turbulence>,
    /// Single-`feDisplacementMap` filter for this shape's layer (F-060).
    pub displacement: Option<crate::scene::Displacement>,
    /// Full ordered filter chain (F-066); see group field.
    pub filter_chain: Option<crate::scene::FilterGraph>,
}

impl Default for SvgDocument {
    fn default() -> Self {
        Self::new()
    }
}

impl SvgDocument {
    /// Create an empty SVG document.
    pub fn new() -> Self {
        Self {
            elements: Vec::new(),
            view_box: None,
            width: None,
            height: None,
            preserve_aspect: PreserveAspectRatio::default(),
        }
    }

    #[cfg(feature = "svg-group-opacity")]
    pub fn inherited_group_alpha(parent_alpha: f32, group_opacity: Option<f32>) -> f32 {
        (parent_alpha * group_opacity.unwrap_or(1.0)).clamp(0.0, 1.0)
    }

    #[cfg(not(feature = "svg-group-opacity"))]
    pub fn inherited_group_alpha(parent_alpha: f32, _group_opacity: Option<f32>) -> f32 {
        parent_alpha
    }

    #[cfg(feature = "svg-color-rotation")]
    pub fn apply_tint(&mut self, tint: Color) {
        Self::apply_tint_to_elements(&mut self.elements, tint);
    }

    #[cfg(feature = "svg-color-rotation")]
    fn apply_tint_to_elements(elements: &mut [SvgElement], tint: Color) {
        // B5#13: tint every paint server, not just solid fill/stroke:
        // gradient stops, flood color, and pattern/mask contents.
        fn tinted(c: Color, tint: Color) -> Color {
            Color::rgba(tint.r, tint.g, tint.b, c.a * tint.a)
        }
        for element in elements.iter_mut() {
            match element {
                SvgElement::Shape(shape) => {
                    if let Some(fill) = shape.fill.as_mut() {
                        *fill = tinted(*fill, tint);
                    }
                    if let Some(stroke) = shape.stroke.as_mut() {
                        *stroke = tinted(*stroke, tint);
                    }
                    if let Some(g) = shape.fill_gradient.as_mut() {
                        g.for_each_stop_mut(|st| st.color = tinted(st.color, tint));
                    }
                    if let Some(g) = shape.stroke_gradient.as_mut() {
                        g.for_each_stop_mut(|st| st.color = tinted(st.color, tint));
                    }
                    if let Some(flood) = shape.flood.as_mut() {
                        flood.color = tinted(flood.color, tint);
                    }
                    if let Some(pat) = shape.fill_pattern.as_mut() {
                        Self::apply_tint_to_elements(&mut pat.elements, tint);
                    }
                    if let Some(mask) = shape.mask.as_mut() {
                        Self::apply_tint_to_elements(&mut mask.elements, tint);
                    }
                }
                SvgElement::Group(group) => {
                    if let Some(mask) = group.mask.as_mut() {
                        Self::apply_tint_to_elements(&mut mask.elements, tint);
                    }
                    Self::apply_tint_to_elements(&mut group.children, tint);
                }
                SvgElement::Text(text) => {
                    if let Some(fill) = text.fill.as_mut() {
                        let a = fill.a * tint.a;
                        *fill = Color::rgba(tint.r, tint.g, tint.b, a);
                    }
                }
                // Raster pixels cannot be tinted without re-decoding;
                // images keep their own opacity under a tinted document.
                SvgElement::Image(_) => {}
            }
        }
    }

    pub fn apply_opacity(&mut self, factor: f32) {
        Self::apply_opacity_to_elements(&mut self.elements, factor);
    }

    fn apply_opacity_to_elements(elements: &mut [SvgElement], factor: f32) {
        for element in elements.iter_mut() {
            match element {
                SvgElement::Shape(shape) => {
                    shape.fill_opacity *= factor;
                    shape.stroke_opacity *= factor;
                }
                SvgElement::Group(group) => {
                    Self::apply_opacity_to_elements(&mut group.children, factor);
                }
                SvgElement::Text(text) => {
                    text.fill_opacity *= factor;
                }
                SvgElement::Image(img) => {
                    img.opacity *= factor;
                }
            }
        }
    }

    /// Decode every still-encoded `<image>` source through `decode`
    /// (mime type + container bytes -> registered image handle), replacing
    /// successes with [`SvgImageSource::Decoded`]. Failures stay encoded
    /// and paint nothing. The iced integration supplies a decoder backed
    /// by its PNG/JPEG/GIF/BMP crates; core itself stays dependency-free.
    pub fn resolve_images(
        &mut self,
        mut decode: impl FnMut(&str, &[u8]) -> Option<crate::resources::handle::ImageHandle>,
    ) {
        fn walk(
            els: &mut [SvgElement],
            decode: &mut impl FnMut(&str, &[u8]) -> Option<crate::resources::handle::ImageHandle>,
        ) {
            for el in els.iter_mut() {
                match el {
                    SvgElement::Group(g) => {
                        walk(&mut g.children, decode);
                        if let Some(mask) = g.mask.as_mut() {
                            walk(&mut mask.elements, decode);
                        }
                    }
                    SvgElement::Shape(s) => {
                        if let Some(pattern) = s.fill_pattern.as_mut() {
                            walk(&mut pattern.elements, decode);
                        }
                        if let Some(mask) = s.mask.as_mut() {
                            walk(&mut mask.elements, decode);
                        }
                    }
                    SvgElement::Image(img) => {
                        if let SvgImageSource::Encoded { mime, bytes } = &img.source {
                            if let Some(handle) = decode(mime, bytes) {
                                img.source = SvgImageSource::Decoded(handle);
                            }
                        }
                    }
                    SvgElement::Text(_) => {}
                }
            }
        }
        walk(&mut self.elements, &mut decode);
    }

    /// User-space viewport: the explicit `viewBox`, or the intrinsic
    /// `width`/`height` when the document has no `viewBox` (one user unit is
    /// one pixel). Falls back to 100x100 only when neither is present.
    pub fn viewport(&self) -> (f32, f32, f32, f32) {
        self.view_box.unwrap_or_else(|| {
            (
                0.0,
                0.0,
                self.width.unwrap_or(100.0),
                self.height.unwrap_or(100.0),
            )
        })
    }

    /// Map the document viewport into `rect` according to the parsed root
    /// `preserveAspectRatio` (D18).
    ///
    /// The default `xMidYMid meet` uses a uniform scale that fits the whole
    /// viewport, centered on both axes. `none` stretches each axis
    /// independently; `slice` covers the destination and crops the
    /// overflow. Returns `None` when the document or destination is
    /// degenerate (non-finite or zero area). Backends map a user-space
    /// point as `(point - viewport_origin) * scale + offset` per axis.
    pub fn fit_to_rect(&self, rect: &Rect) -> Option<SvgFit> {
        if !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.width.is_finite()
            || !rect.height.is_finite()
            || rect.width <= 0.0
            || rect.height <= 0.0
        {
            return None;
        }
        let (_, _, vb_w, vb_h) = self.viewport();
        self.preserve_aspect.fit(rect, vb_w, vb_h)
    }

    /// Parse an SVG string into a document.
    ///
    /// This is a lightweight parser that handles the documented subset of
    /// SVG elements (see `README.md` and the `svg-*` features).
    ///
    /// Failure semantics are uniform at every limit (F-100): exceeding
    /// any cap -- input bytes, element count, group depth, gradient or
    /// definition count, path commands, or text-run length -- fails the
    /// whole parse with [`SvgError::InvalidFormat`]. A document is
    /// never silently truncated into a partial render. Input that
    /// is not an XML document, has no `<svg>` root, or leaves the
    /// root unclosed likewise fails instead of parsing as an
    /// empty document (eval 2026-12-14 #4).
    pub fn parse(svg_source: &str) -> Result<Self, SvgError> {
        // `parse_elements` recurses once per group nesting level
        // (bounded by MAX_GROUP_DEPTH) with a very large stack
        // frame, which overflowed an 8 MiB thread stack before the
        // depth cap could trigger (regression exposed when SvgShape
        // grew). Run the parse on a generously stacked worker so
        // the documented depth error always wins over SIGSEGV.
        //
        // B-007: the worker is persistent (64 MiB stack allocated once)
        // instead of spawning and joining a thread per parse -- a cache miss
        // on every frame no longer pays thread creation.
        if svg_source.len() > MAX_SVG_BYTES {
            return Err(SvgError::InvalidFormat("input exceeds size limit".into()));
        }
        match Self::parse_on_worker(svg_source.to_owned()) {
            Some(result) => result,
            None => Self::parse_on_fresh_thread(svg_source),
        }
    }

    /// Send one job to the process-wide parse worker. `None` means the
    /// worker is unavailable (spawn failed or it died); the caller falls
    /// back to a fresh thread. A panic inside the parser is resumed on the
    /// calling thread, matching the old spawn/join semantics.
    fn parse_on_worker(owned: String) -> Option<Result<Self, SvgError>> {
        let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
        let job = ParseJob {
            source: owned,
            reply: reply_tx,
        };
        let sender = parse_worker()?;
        if sender.send(job).is_err() {
            // The worker thread is gone; forget the dead sender so the next
            // call spawns a fresh one.
            if let Ok(mut slot) = PARSE_WORKER.lock() {
                *slot = None;
            }
            return None;
        }
        match reply_rx.recv() {
            Ok(ParseReply::Done(result)) => Some(result),
            Ok(ParseReply::Panic(payload)) => std::panic::resume_unwind(payload),
            Err(_) => {
                if let Ok(mut slot) = PARSE_WORKER.lock() {
                    *slot = None;
                }
                None
            }
        }
    }

    fn parse_on_fresh_thread(svg_source: &str) -> Result<Self, SvgError> {
        let owned = svg_source.to_owned();
        match std::thread::Builder::new()
            .name("bitras-svg-parse".into())
            .stack_size(64 << 20)
            .spawn(move || Self::parse_inner(&owned))
        {
            Ok(handle) => match handle.join() {
                Ok(result) => result,
                Err(payload) => std::panic::resume_unwind(payload),
            },
            Err(_) => Self::parse_inner(svg_source),
        }
    }

    fn parse_inner(svg_source: &str) -> Result<Self, SvgError> {
        if svg_source.len() > MAX_SVG_BYTES {
            return Err(SvgError::InvalidFormat("input exceeds size limit".into()));
        }
        let mut doc = SvgDocument::new();

        // Document-level contract (eval 2026-12-14 #4): corrupt or
        // truncated input must fail loudly instead of parsing as an
        // empty document indistinguishable from a valid empty SVG.
        // A valid document starts with '<' (after an optional BOM),
        // contains an `<svg` root, and that root is closed or
        // self-closing.
        let trimmed = svg_source.trim_start_matches('\u{feff}').trim_start();
        if !trimmed.starts_with('<') {
            return Err(SvgError::InvalidFormat("not an XML document".into()));
        }
        // B5#20: quote/comment/CDATA-aware root scan (a "<svg" inside
        // a comment or quoted attribute is not the root element).
        let Some(root_at) = parse::find_tag_start(trimmed, "svg") else {
            return Err(SvgError::InvalidFormat("no <svg> root element".into()));
        };
        let root = &trimmed[root_at + 1..];
        let Some(gt_rel) = parse::find_tag_gt(root) else {
            return Err(SvgError::InvalidFormat(
                "truncated <svg> root element".into(),
            ));
        };
        let gt = root_at + 1 + gt_rel;
        let self_closing = trimmed[root_at..gt].trim_end().ends_with('/');
        // B5#20: strict scanner first; fall back to a textual close
        // search so unterminated CDATA/quotes (which swallow the
        // scanner's nesting) still parse leniently like before.
        let has_close = parse::find_close_past(trimmed, gt + 1, "svg").is_some() || {
            let bytes = trimmed.as_bytes();
            let mut found = false;
            let mut from = gt + 1;
            while let Some(rel) = trimmed[from..].find("</svg") {
                let at = from + rel;
                let after = at + 5;
                if after >= bytes.len()
                    || matches!(bytes[after], b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r')
                {
                    found = true;
                    break;
                }
                from = at + 1;
            }
            found
        };
        if !self_closing && !has_close {
            return Err(SvgError::InvalidFormat(
                "unclosed <svg> root element".into(),
            ));
        }

        // Extract viewBox from root <svg> element
        if let Some(svg_attrs) = parse::extract_attributes(trimmed, "svg") {
            if let Some(vb) = svg_attrs.get("viewBox") {
                // Reject the whole declaration if any token is malformed;
                // filtering bad tokens would let 5-token values through.
                let parts: Option<Vec<f32>> =
                    vb.split_whitespace().map(paints::parse_finite).collect();
                if let Some(parts) = parts {
                    // B5#20: non-positive viewBox extents are invalid.
                    if parts.len() == 4 && parts[2] > 0.0 && parts[3] > 0.0 {
                        doc.view_box = Some((parts[0], parts[1], parts[2], parts[3]));
                    }
                }
            }
            if let Some(w) = svg_attrs.get("width") {
                doc.width = paints::parse_length(w);
            }
            if let Some(h) = svg_attrs.get("height") {
                doc.height = paints::parse_length(h);
            }
            if let Some(par) = svg_attrs.get("preserveAspectRatio") {
                doc.preserve_aspect = PreserveAspectRatio::parse(par);
            }
        }

        // B6#16: userSpaceOnUse percentages in filter/mask/pattern
        // regions resolve against the document viewport.
        let (_, _, vw, vh) = doc.viewport();
        let viewport = (vw, vh);

        #[cfg(feature = "svg-gradient")]
        let gradient_defs = gradient::collect_gradients(trimmed)?;
        #[cfg(not(feature = "svg-gradient"))]
        let gradient_defs: HashMap<String, Gradient> = HashMap::new();
        let mut element_count = 0usize;
        // Root paints seed the inheritance chain (a bare `<svg fill=...>`
        // flows to descendants exactly like a `<g>` wrapper would).
        let style_rules = parse::collect_style_rules(trimmed);
        let mut root_inh = parse::extract_attributes(trimmed, "svg")
            .map(|mut a| {
                let root_info = paints::AncestorInfo {
                    tag: "svg".to_string(),
                    id: a.get("id").cloned().unwrap_or_default(),
                    classes: a
                        .get("class")
                        .map(|c| c.split_whitespace().map(String::from).collect())
                        .unwrap_or_default(),
                    attrs: a.clone(),
                    sibling_index: 0,
                    prev_siblings: std::rc::Rc::new(Vec::new()),
                };
                parse::apply_css(&mut a, "svg", &style_rules, &[], &root_info);
                paints::Inherited::root().child("svg", &a)
            })
            .unwrap_or_else(paints::Inherited::root);
        // No <style> rules in this document: ancestor tracking for
        // CSS matching would be pure overhead (see Inherited).
        root_inh.track_ancestors = !style_rules.is_empty();
        // F-132: percentage dash lengths resolve against the
        // normalized viewBox diagonal.
        {
            let (vw, vh) = (vw as f64, vh as f64);
            if vw > 0.0 && vh > 0.0 && vw.is_finite() && vh.is_finite() {
                let base = ((vw * vw + vh * vh) / 2.0).sqrt();
                if base.is_finite() && base <= f32::MAX as f64 {
                    root_inh.dash_percent_base = base as f32;
                }
            }
        }
        // `<use>` targets are pre-indexed from the same source (F-021) so
        // forward references resolve; `use_chain` cuts reference cycles.
        // `<clipPath>` definitions resolve from the same index (F-022).
        let use_defs = parse::collect_use_defs(trimmed)?;
        let empty_chains: std::collections::HashMap<
            String,
            parse::filter_prims::ParsedFilterGraph,
        > = std::collections::HashMap::new();
        let clip_defs = parse::collect_clip_defs(
            &gradient_defs,
            &use_defs,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &style_rules,
            &empty_chains,
        )?;
        let marker_defs = parse::collect_marker_defs(&use_defs);
        let pattern_defs = parse::collect_pattern_defs(
            &gradient_defs,
            &use_defs,
            &clip_defs,
            &marker_defs,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &style_rules,
            &empty_chains,
            viewport,
        )?;
        let filter_defs = parse::collect_color_matrices(&use_defs);
        let mask_defs = parse::collect_mask_defs(
            &gradient_defs,
            &use_defs,
            &clip_defs,
            &marker_defs,
            &pattern_defs,
            &filter_defs,
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
            &style_rules,
            &empty_chains,
            viewport,
        )?;
        let blur_defs = parse::collect_gaussian_blurs(&use_defs);
        let filter_extras = parse::collect_filter_extras(&use_defs, viewport);
        let filter_chains = parse::collect_filter_chains(&use_defs, viewport);
        // B6#6: second pass -- mask/pattern/clip contents now resolve
        // against the full reference maps (nested clips, patterns,
        // filters and gradients inside defs content).
        let clip_defs = parse::collect_clip_defs(
            &gradient_defs,
            &use_defs,
            &clip_defs,
            &marker_defs,
            &pattern_defs,
            &filter_defs,
            &mask_defs,
            &blur_defs,
            &filter_extras,
            &style_rules,
            &filter_chains,
        )?;
        let pattern_defs = parse::collect_pattern_defs(
            &gradient_defs,
            &use_defs,
            &clip_defs,
            &marker_defs,
            &pattern_defs,
            &filter_defs,
            &mask_defs,
            &blur_defs,
            &filter_extras,
            &style_rules,
            &filter_chains,
            viewport,
        )?;
        let mask_defs = parse::collect_mask_defs(
            &gradient_defs,
            &use_defs,
            &clip_defs,
            &marker_defs,
            &pattern_defs,
            &filter_defs,
            &mask_defs,
            &blur_defs,
            &filter_extras,
            &style_rules,
            &filter_chains,
            viewport,
        )?;
        let mut use_chain: Vec<String> = Vec::new();
        let mut use_budget = MAX_USE_INSTANTIATIONS;
        parse::parse_elements(
            trimmed,
            &mut doc.elements,
            &gradient_defs,
            0,
            &mut element_count,
            root_inh,
            &use_defs,
            &mut use_chain,
            &clip_defs,
            &marker_defs,
            &pattern_defs,
            &filter_defs,
            &mask_defs,
            &blur_defs,
            &filter_extras,
            &style_rules,
            &filter_chains,
            &mut use_budget,
        )?;

        Ok(doc)
    }

    /// Compute the bounding box of all elements, honoring element
    /// and group transforms (R-040). Text bounds are approximated
    /// from the run anchor and font size (0.6em average advance per
    /// character) since shaping is a backend concern.
    pub fn bounding_box(&self) -> Option<Rect> {
        fn include(acc: &mut Option<(f32, f32, f32, f32)>, tf: &SvgTransform, x: f32, y: f32) {
            let (px, py) = tf.apply(x, y);
            if px.is_finite() && py.is_finite() {
                *acc = Some(match *acc {
                    None => (px, py, px, py),
                    Some((x0, y0, x1, y1)) => (x0.min(px), y0.min(py), x1.max(px), y1.max(py)),
                });
            }
        }
        fn include_rect(acc: &mut Option<(f32, f32, f32, f32)>, tf: &SvgTransform, r: Rect) {
            for (x, y) in [
                (r.x, r.y),
                (r.x + r.width, r.y),
                (r.x, r.y + r.height),
                (r.x + r.width, r.y + r.height),
            ] {
                include(acc, tf, x, y);
            }
        }
        fn walk(elem: &SvgElement, parent: &SvgTransform, acc: &mut Option<(f32, f32, f32, f32)>) {
            match elem {
                SvgElement::Shape(shape) => {
                    let tf = parent.then(shape.transform.unwrap_or_default());
                    if let Some(bb) = shape.path.bounding_box() {
                        include_rect(acc, &tf, bb);
                    }
                }
                SvgElement::Group(group) => {
                    let tf = parent.then(group.transform.unwrap_or_default());
                    for child in &group.children {
                        walk(child, &tf, acc);
                    }
                }
                SvgElement::Text(t) => {
                    let tf = parent.then(t.transform.unwrap_or_default());
                    let w = t.content.chars().count() as f32 * t.font_size.max(0.0) * 0.6;
                    let h = t.font_size.max(0.0);
                    include_rect(acc, &tf, Rect::new(t.x, t.y - h, w, h));
                }
                SvgElement::Image(img) => {
                    if img.rect.width > 0.0 && img.rect.height > 0.0 {
                        let tf = parent.then(img.transform.unwrap_or_default());
                        include_rect(acc, &tf, img.rect);
                    }
                }
            }
        }
        let mut acc: Option<(f32, f32, f32, f32)> = None;
        for elem in &self.elements {
            walk(elem, &SvgTransform::IDENTITY, &mut acc);
        }
        acc.map(|(x0, y0, x1, y1)| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }
}

/// Error type for SVG parsing.
#[derive(Debug, Clone)]
pub enum SvgError {
    /// Invalid SVG format.
    InvalidFormat(String),
    /// Unsupported SVG feature.
    Unsupported(String),
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SvgError::InvalidFormat(msg) => write!(f, "invalid SVG format: {}", msg),
            SvgError::Unsupported(msg) => write!(f, "unsupported SVG feature: {}", msg),
        }
    }
}

impl std::error::Error for SvgError {}

// ---------------------------------------------------------------------------
// SVG parse worker (B-007)
// ---------------------------------------------------------------------------

struct ParseJob {
    source: String,
    reply: std::sync::mpsc::SyncSender<ParseReply>,
}

enum ParseReply {
    Done(Result<SvgDocument, SvgError>),
    Panic(Box<dyn std::any::Any + Send>),
}

/// Sender to the one persistent 64 MiB-stack parser (B-007). Recreated on
/// demand if the previous worker died.
static PARSE_WORKER: std::sync::Mutex<Option<std::sync::mpsc::Sender<ParseJob>>> =
    std::sync::Mutex::new(None);

fn parse_worker() -> Option<std::sync::mpsc::Sender<ParseJob>> {
    let mut slot = PARSE_WORKER.lock().ok()?;
    if let Some(sender) = slot.as_ref() {
        return Some(sender.clone());
    }
    let (tx, rx) = std::sync::mpsc::channel::<ParseJob>();
    std::thread::Builder::new()
        .name("bitras-svg-parse".into())
        .stack_size(64 << 20)
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    SvgDocument::parse_inner(&job.source)
                }));
                let reply = match parsed {
                    Ok(result) => ParseReply::Done(result),
                    Err(payload) => ParseReply::Panic(payload),
                };
                let _ = job.reply.send(reply);
            }
        })
        .ok()?;
    *slot = Some(tx.clone());
    Some(tx)
}

// ---------------------------------------------------------------------------
// SVG Parser helpers
// ---------------------------------------------------------------------------

/// Maximum nesting depth for `<g>` groups. Bounds stack usage when parsing
/// untrusted SVG input (prevents stack overflow on deeply nested groups).
/// Raised 32 -> 128 once parsing moved to a large-stack worker:
/// depth 128 x ~108KB parse frame fits comfortably, and real-world
/// documents nest deeper than 32.
pub const MAX_GROUP_DEPTH: usize = 128;

/// Maximum accepted SVG input size in bytes (4 MiB). Rejects oversized
/// documents before parsing to bound CPU/RAM on untrusted input.
pub const MAX_SVG_BYTES: usize = 4_194_304;

/// Maximum number of path commands accepted per element (matches resvg's
/// node limit spirit). Rejects huge `d` payloads that would otherwise cause
/// unbounded allocation.
pub const MAX_PATH_COMMANDS: usize = 100_000;

/// Maximum number of SVG elements materialised per document. Bounds total
/// element allocation on untrusted input.
pub const MAX_SVG_ELEMENTS: usize = 100_000;
/// Maximum total elements instantiated through `<use>` expansion
/// across one document parse (audit: nested `<use>` amplified a
/// 580B source into ~8.7k elements; the budget bounds that work
/// independently of the overall element cap).
pub const MAX_USE_INSTANTIATIONS: usize = 50_000;

/// Maximum text characters kept per `<text>` element. Longer content is
/// truncated; shaping cost stays bounded on untrusted input.
pub const MAX_SVG_TEXT_LEN: usize = 4096;
