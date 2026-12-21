//! Scene text types (split from `scene.rs`, WP-19 pure
//! move).

use super::*;

/// Sharp text shadow (F-045, audit #4): the glyphs painted again in
/// `color` at `offset` beneath the main run. There is no blur radius
/// -- text shadows in this engine are hard-edged (CSS/pixi blur would
/// need a blurred glyph pass; follow-up). Span colors are overridden
/// by the shadow color; highlights/decorations are not shadowed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextShadow {
    /// Shadow color.
    pub color: Color,
    /// Offset `(dx, dy)` in pixels.
    pub offset: (f32, f32),
}

/// Text outline (F-051, audit #4 remainder): stamped glyph copies
/// at eight offsets of length `width` around the main run
/// (cardinal + diagonal at `width / sqrt(2)`), painted under the
/// main glyphs in `color`. The stamp approximation softens at the
/// corners for large widths; spans take the outline color and lose
/// highlights/decorations, like the shadow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextOutline {
    /// Outline color.
    pub color: Color,
    /// Outline reach in pixels (offset distance of the stamps).
    pub width: f32,
}

/// Base text direction for shaping and bidirectional layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextDirection {
    /// Left-to-right base direction.
    Ltr,
    /// Right-to-left base direction (e.g. Arabic).
    Rtl,
    /// Let cosmic-text detect the direction from the text content.
    #[default]
    Auto,
}

impl TextDirection {
    /// Unicode bidi isolate opener that forces this base direction.
    ///
    /// cosmic-text 0.19 auto-detects the paragraph direction from the first
    /// strong character; it has no setter. Wrapping the run in a directional
    /// isolate is the standards-compliant way to force the base direction
    /// without changing the visible text (the controls are default-ignorable).
    /// `Auto` returns an empty string, preserving automatic detection.
    pub const fn isolate_prefix(self) -> &'static str {
        match self {
            TextDirection::Ltr => "\u{2066}", // LRI
            TextDirection::Rtl => "\u{2067}", // RLI
            TextDirection::Auto => "",
        }
    }

    /// Matching isolate terminator (PDI), empty for [`TextDirection::Auto`].
    pub const fn isolate_suffix(self) -> &'static str {
        match self {
            TextDirection::Ltr | TextDirection::Rtl => "\u{2069}", // PDI
            TextDirection::Auto => "",
        }
    }

    /// True when the backend should leave cosmic-text's detection untouched.
    pub const fn is_auto(self) -> bool {
        matches!(self, TextDirection::Auto)
    }

    /// True when a shaped cluster starts inside an injected isolate control.
    ///
    /// cosmic-text emits layout glyphs for the default-ignorable LRI/RLI/PDI
    /// controls; some fonts give them a non-empty bitmap (a tofu box), so
    /// backends must skip these clusters or the direction marker becomes
    /// visible ink and pollutes the glyph cache (D9).
    pub const fn is_isolate_cluster(self, start: usize, text_len: usize) -> bool {
        let prefix = self.isolate_prefix().len();
        prefix != 0 && (start < prefix || start >= prefix + text_len)
    }

    /// Wrap `text` for shaping, borrowing it unchanged under `Auto`.
    pub fn isolate<'a>(self, text: &'a str) -> std::borrow::Cow<'a, str> {
        if self.is_auto() {
            std::borrow::Cow::Borrowed(text)
        } else {
            std::borrow::Cow::Owned(format!(
                "{}{}{}",
                self.isolate_prefix(),
                text,
                self.isolate_suffix()
            ))
        }
    }
}

/// Line-wrapping policy for a text node.
///
/// `None` preserves the legacy single-line rendering; `Word`/`Glyph` wrap
/// at the node's rect width, and `WordOrGlyph` falls back to glyph wrapping
/// when a single word cannot fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextWrap {
    /// No wrapping (legacy single line).
    #[default]
    None,
    /// Wrap at word boundaries.
    Word,
    /// Wrap between glyphs.
    Glyph,
    /// Word wrapping with a glyph fallback for oversized words.
    WordOrGlyph,
}

/// Single-line truncation mode. Canonical definition lives in the
/// leaf `bitras-types` crate (shared with `bitras-fonts`); re-exported
/// here at the historical `bitras_core::scene::EllipsizeMode` path.
pub use bitras_types::EllipsizeMode;

/// One run of text with its own font (iced `RichText` spans).
/// `PartialEq`/`Hash` are manual: the F-009 float/Color overrides are
/// compared and hashed by their exact bits (cache-key stability).
#[derive(Debug, Clone, Default)]
pub struct TextSpan {
    /// Span content.
    pub text: String,
    /// Span font.
    pub font: FontDescriptor,
    /// Span font-size override in px (iced `Span::size`).
    pub size: Option<f32>,
    /// Span color override (iced `Span::color`).
    pub color: Option<Color>,
    /// Span line-height override in px (iced `Span::line_height`).
    pub line_height: Option<f32>,
    /// Highlight background color (iced `Span::highlight.background`).
    pub highlight: Option<Color>,
    /// Draw an underline decoration (iced `Span::underline`).
    pub underline: bool,
    /// Draw a strikethrough decoration (iced `Span::strikethrough`).
    pub strikethrough: bool,
}

fn text_span_color_key(c: Option<Color>) -> Option<[u32; 4]> {
    c.map(|c| [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()])
}

impl PartialEq for TextSpan {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && self.font == other.font
            && self.size.map(f32::to_bits) == other.size.map(f32::to_bits)
            && text_span_color_key(self.color) == text_span_color_key(other.color)
            && self.line_height.map(f32::to_bits) == other.line_height.map(f32::to_bits)
            && text_span_color_key(self.highlight) == text_span_color_key(other.highlight)
            && self.underline == other.underline
            && self.strikethrough == other.strikethrough
    }
}

impl Eq for TextSpan {}

impl std::hash::Hash for TextSpan {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.text.hash(state);
        self.font.hash(state);
        self.size.map(f32::to_bits).hash(state);
        text_span_color_key(self.color).hash(state);
        self.line_height.map(f32::to_bits).hash(state);
        text_span_color_key(self.highlight).hash(state);
        self.underline.hash(state);
        self.strikethrough.hash(state);
    }
}

/// Text hinting policy (F-102, audit #9 remainder): maps to
/// cosmic-text metrics hinting (`Buffer::set_hinting`) and the
/// swash raster hinting flag (`CacheKeyFlags::DISABLE_HINTING`).
/// The pinned cosmic-text already exposes both -- bitras previously
/// hardcoded raster-hinted outlines with unhinted metrics on every
/// backend and offered no control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum TextHinting {
    /// Historical bitras behavior (bit-exact): glyph outlines are
    /// raster-hinted by swash, layout metrics keep subpixel
    /// coordinates (cosmic `Hinting::Disabled`).
    #[default]
    Default,
    /// Metrics hinting on: glyph advances/positions snap to integral
    /// coordinates during layout (cosmic `Hinting::Enabled`); raster
    /// hinting stays on. Layout becomes resolution-dependent -- best
    /// at small sizes / low DPI, per cosmic-text guidance.
    Metrics,
    /// Hinting fully off: swash rasterizes unhinted outlines and
    /// metrics keep subpixel coordinates.
    Off,
}

/// A text node with font, alignment, and color.
#[derive(Debug, Clone)]
pub struct TextNode {
    /// Layout rectangle.
    pub rect: Rect,
    /// Text content.
    pub text: String,
    /// Font descriptor.
    pub font: FontDescriptor,
    /// Font size in pixels.
    pub font_size: f32,
    /// Text color.
    pub color: Color,
    /// Horizontal alignment.
    pub horizontal_align: TextAlign,
    /// Vertical alignment.
    pub vertical_align: VerticalAlign,
    /// Base text direction (defaults to [`TextDirection::Auto`]).
    pub direction: TextDirection,
    /// Explicit line height in pixels (`None` -> `font_size * 1.2`).
    pub line_height: Option<f32>,
    /// Wrapping policy applied at `rect.width`.
    pub wrapping: TextWrap,
    /// Extra advance after each glyph in pixels (tracking; F-044,
    /// audit #10). `0.0` = normal spacing. Negative values tighten.
    /// Converted to EM per run at shaping time (`px / font_size`).
    pub letter_spacing: f32,
    /// Sharp offset text shadow (F-045, audit #4), painted under the
    /// glyphs. `None` = no shadow.
    pub shadow: Option<TextShadow>,
    /// Text outline (F-051, audit #4 remainder): the glyphs stamped
    /// in `color` at eight offsets around the main run, under it.
    /// `None` = no outline.
    pub outline: Option<TextOutline>,
    /// Single-line truncation when the run exceeds `rect.width`
    /// (F-056). `Off` (default) keeps legacy overflow behavior.
    pub ellipsize: EllipsizeMode,
    /// Fake-bold emboldening (F-071, audit #9; anyrender
    /// `draw_glyphs(embolden)`): the run is stamped four extra
    /// times at subpixel N/E/S/W offsets under the main run,
    /// thickening glyphs without a bold font face. `false`
    /// (default) = single pass. Advances are unchanged.
    pub embolden: bool,
    /// Hinting policy (F-102, audit #9 remainder).
    /// [`TextHinting::Default`] preserves the historical rendering
    /// bit-exactly on every backend.
    pub hinting: TextHinting,
    /// Gradient text fill (F-073, audit #5; pixi
    /// `TextStyle.fill = FillGradient`): when set, each glyph is
    /// tinted by sampling the gradient at its center (in
    /// rect-local coordinates) instead of `color`/span colors.
    /// Per-glyph flat tint -- large glyphs band across their ink
    /// (documented approximation of skia's per-pixel shader).
    /// Shadow/outline keep their own colors. `None` = solid.
    pub gradient_fill: Option<crate::color::Gradient>,
    /// SDF glyph rendering (F-084, audit #7; pixi `SdfShader`):
    /// glyphs rasterize to signed distance fields and stay crisp
    /// when scaled, on all four backends. `false` (default) =
    /// coverage glyphs.
    pub sdf: bool,
    /// Pattern/image text fill (F-103, audit #5 remainder): when set
    /// to [`Fill::Image`] or [`Fill::Pattern`], each glyph is tinted
    /// by sampling the image at its center in rect-local
    /// coordinates (same per-glyph model as `gradient_fill`, which
    /// it overrides when both are set). Other `Fill` variants are
    /// ignored here. `None` = no pattern fill.
    pub pattern_fill: Option<Fill>,
    /// Per-span fonts (`RichText`); empty -> single [`Self::font`] run.
    pub spans: Vec<TextSpan>,
}

impl Default for TextNode {
    fn default() -> Self {
        Self {
            rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            text: String::new(),
            font: FontDescriptor::default(),
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::Auto,
            line_height: None,
            wrapping: TextWrap::None,
            letter_spacing: 0.0,
            shadow: None,
            outline: None,
            ellipsize: EllipsizeMode::Off,
            embolden: false,
            hinting: TextHinting::Default,
            gradient_fill: None,
            sdf: false,
            pattern_fill: None,
            spans: Vec::new(),
        }
    }
}

/// Horizontal text alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextAlign {
    /// Align to left edge.
    Left,
    /// Center horizontally.
    Center,
    /// Align to right edge.
    Right,
    /// Justify: cosmic stretches spaces so lines span the full width
    /// (mechanism; apps choose this policy explicitly per script).
    Justified,
}

/// Vertical text alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalAlign {
    /// Align to top edge.
    Top,
    /// Center vertically.
    Center,
    /// Align to bottom edge.
    Bottom,
    /// Align the first line's baseline to `rect.y` (F-030: SVG `<text>`
    /// anchoring, where `y` is a baseline, not a box top). Subsequent
    /// lines stack below by their usual line offsets. Iced never
    /// produces this variant; the SVG batcher conversion does.
    Baseline,
}

/// Blend mode for isolated-layer compositing (F-033, #30/#31): the
/// Porter-Duff operators plus the W3C separable CSS blend modes.
/// Software honors all of them (tiny-skia paint blending); OpenGL
/// honors the Porter-Duff subset exactly (fixed-function blend factors),
/// composites separable modes through the F-117 dst-copy shader pass,
/// and applies masks to both the separable and the arithmetic kernel
/// (F-134/F-203); Vulkan/WebGPU honor every mode exactly (F-038/F-039:
/// PD pipelines + separable shader composite over dedicated layer
/// targets).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BlendMode {
    /// Porter-Duff source-over (default; CSS `normal`).
    #[default]
    SourceOver,
    /// Porter-Duff source.
    Src,
    /// Porter-Duff destination.
    Dst,
    /// Porter-Duff source-in.
    SrcIn,
    /// Porter-Duff destination-in.
    DstIn,
    /// Porter-Duff source-out.
    SrcOut,
    /// Porter-Duff destination-out.
    DstOut,
    /// Porter-Duff source-atop.
    SrcAtop,
    /// Porter-Duff destination-atop.
    DstAtop,
    /// Porter-Duff XOR.
    Xor,
    /// Porter-Duff plus (CSS `plus-lighter`).
    Plus,
    /// Separable multiply.
    Multiply,
    /// Separable screen.
    Screen,
    /// Separable overlay.
    Overlay,
    /// Separable darken.
    Darken,
    /// Separable lighten.
    Lighten,
    /// Separable color-dodge.
    ColorDodge,
    /// Separable color-burn.
    ColorBurn,
    /// Separable hard-light.
    HardLight,
    /// Separable soft-light.
    SoftLight,
    /// Separable difference.
    Difference,
    /// Separable exclusion.
    Exclusion,
    /// Separable hue.
    Hue,
    /// Separable saturation.
    Saturation,
    /// Separable color.
    Color,
    /// Separable luminosity.
    Luminosity,
    /// Arithmetic blender (F-078, audit #32; skia
    /// `Blenders::arithmetic`): per channel (premultiplied),
    /// `clamp(k1*Cs*Cb + k2*Cs + k3*Cb + k4, 0, 1)` for all four
    /// channels. Implemented in-shader (VK/WG sep route, GL
    /// dst-copy pass) and per-pixel on software.
    Arithmetic { k1: f32, k2: f32, k3: f32, k4: f32 },
}

/// Image sampling quality (backend-agnostic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageFilter {
    /// Bilinear interpolation (smooth scaling; the previous fixed behavior).
    #[default]
    Bilinear,
    /// Nearest-neighbor sampling (crisp pixels; iced `FilterMethod::Nearest`).
    Nearest,
    /// Trilinear mipmap sampling (F-072, audit #48): minification
    /// averages over the mip chain instead of aliasing texels.
    /// GPU backends upload full chains; software box-downscales.
    MipMap,
    /// Catmull-Rom bicubic resampling (F-077, audit #48
    /// remainder): sharper magnification than bilinear (vello_cpu
    /// `ImageQuality::High` parity). Software uses tiny-skia's
    /// bicubic; GPU shaders run a 16-tap Catmull-Rom kernel.
    Bicubic,
}

/// How an image tiles beyond its natural size (F-069, audit
/// #49; peniko `ImageSampler` extend / raqote `ExtendMode`).
/// Tiling is 1 source pixel = 1 destination unit (pre-transform);
/// the batcher expands repeats into per-tile `DrawImage` commands
/// with UV subrects, so every backend renders them identically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageRepeat {
    /// Stretch to fill the rect (default, historical behavior).
    #[default]
    ClampToEdge,
    /// Tile the image at natural size.
    Repeat,
    /// Tile with alternating mirror flips (seamless tiling).
    Mirror,
}
