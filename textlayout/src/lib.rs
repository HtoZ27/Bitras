//! Shared text-layout conversion helpers for the BITRAS backends
//! (F-211, eval D-04 first slice; F-254 adds the shared shaping loop).
//!
//! These six pure functions used to be copied verbatim into every
//! backend's `text.rs` (software/OpenGL/Vulkan/WebGPU differ only
//! in glyph storage and atlas upload, which stay per-backend):
//! span -> cosmic-text `Attrs` conversion, cosmic color conversion,
//! letter-spacing normalization, stretch mapping, and the shaped
//! layout cache key. They live here -- above both `bitras-core`
//! (zero-dependency by design) and `bitras-fonts` (deliberately
//! core-free) -- because they need core's scene types *and*
//! cosmic-text *and* the fonts system version.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use cosmic_text::{Align as CosmAlign, Wrap as CosmWrap};
use cosmic_text::{Attrs, CacheKeyFlags, Family, Metrics, Shaping, Style};

use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{TextAlign, TextDirection, TextHinting, TextSpan, TextWrap};

/// Map a CSS font-stretch percentage number (1-9) to cosmic-text.
pub fn stretch_from_number(stretch: u16) -> cosmic_text::Stretch {
    use cosmic_text::Stretch;
    match stretch {
        1 => Stretch::UltraCondensed,
        2 => Stretch::ExtraCondensed,
        3 => Stretch::Condensed,
        4 => Stretch::SemiCondensed,
        6 => Stretch::SemiExpanded,
        7 => Stretch::Expanded,
        8 => Stretch::ExtraExpanded,
        9 => Stretch::UltraExpanded,
        _ => Stretch::Normal,
    }
}

/// Letter spacing in px -> em, guarded (0 for unset/non-finite).
pub fn spacing_em(letter_spacing_px: f32, font_size: f32) -> f32 {
    if letter_spacing_px == 0.0
        || !letter_spacing_px.is_finite()
        || font_size <= 0.0
        || !font_size.is_finite()
    {
        0.0
    } else {
        letter_spacing_px / font_size
    }
}

/// Build cosmic-text `Attrs` for one font descriptor.
pub fn attrs_for(fd: &FontDescriptor, spacing_em: f32, hinting: TextHinting) -> Attrs<'_> {
    let mut attrs = Attrs::new();
    attrs = attrs.family(match fd.family.as_str() {
        "serif" => Family::Serif,
        "sans-serif" => Family::SansSerif,
        "monospace" => Family::Monospace,
        "cursive" => Family::Cursive,
        "fantasy" => Family::Fantasy,
        other => Family::Name(other),
    });
    let mut attrs = attrs
        .weight(cosmic_text::Weight(fd.weight))
        .stretch(stretch_from_number(fd.stretch))
        .style(match fd.style {
            1 => Style::Italic,
            2 => Style::Oblique,
            _ => Style::Normal,
        });
    if spacing_em != 0.0 && spacing_em.is_finite() {
        attrs = attrs.letter_spacing(spacing_em);
    }
    if !fd.features.is_empty() {
        let mut ff = cosmic_text::FontFeatures::new();
        for f in &fd.features {
            ff.set(cosmic_text::FeatureTag::new(&f.tag), f.value);
        }
        attrs = attrs.font_features(ff);
    }
    if !fd.variations.is_empty() {
        attrs = attrs.variations(
            fd.variations
                .iter()
                .map(|v| cosmic_text::VariationSetting::new(v.tag, v.value)),
        );
    }
    if hinting == TextHinting::Off {
        attrs = attrs.cache_key_flags(CacheKeyFlags::DISABLE_HINTING);
    }
    attrs
}

/// Convert a cosmic-text color to core RGBA floats.
pub fn cosmic_to_bitras(c: cosmic_text::Color) -> Color {
    Color::rgba(
        c.r() as f32 / 255.0,
        c.g() as f32 / 255.0,
        c.b() as f32 / 255.0,
        c.a() as f32 / 255.0,
    )
}

/// Build cosmic-text `Attrs` for one span (color/size/decoration).
pub fn attrs_for_span(
    span: &TextSpan,
    index: usize,
    default_size: f32,
    default_line_height: f32,
    letter_spacing_px: f32,
    hinting: TextHinting,
) -> Attrs<'_> {
    let mut a = attrs_for(
        &span.font,
        spacing_em(letter_spacing_px, span.size.unwrap_or(default_size)),
        hinting,
    )
    .metadata(index);
    if let Some(c) = span.color {
        a.color_opt = Some(cosmic_text::Color::rgba(
            (c.r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (c.g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (c.b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (c.a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        ));
    }
    if span.size.is_some() || span.line_height.is_some() {
        let size = span.size.unwrap_or(default_size).max(1.0);
        let lh = span.line_height.unwrap_or(default_line_height);
        a.metrics_opt = Some(cosmic_text::CacheMetrics::from(cosmic_text::Metrics::new(
            size, lh,
        )));
    }
    if span.underline || span.strikethrough {
        a.text_decoration = cosmic_text::TextDecoration {
            underline: if span.underline {
                cosmic_text::UnderlineStyle::Single
            } else {
                cosmic_text::UnderlineStyle::None
            },
            strikethrough: span.strikethrough,
            ..Default::default()
        };
    }
    a
}

/// Bit-exact color fingerprint used by the layout key.
fn color_key_bits(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

/// Exact font-descriptor comparison for layout-cache keys.
///
/// Mirrors [`FontDescriptor`]'s fields with bit-exact float comparison
/// for variation values, so key equality never depends on `f32`
/// semantics (NaN / signed zero) and always agrees with hashing.
fn font_desc_matches(a: &FontDescriptor, b: &FontDescriptor) -> bool {
    a.family == b.family
        && a.weight == b.weight
        && a.stretch == b.stretch
        && a.style == b.style
        && a.features == b.features
        && a.variations.len() == b.variations.len()
        && a.variations
            .iter()
            .zip(b.variations.iter())
            .all(|(x, y)| x.tag == y.tag && x.value.to_bits() == y.value.to_bits())
}

/// Exact span comparison for layout-cache keys (all fields, floats and
/// colors by bit pattern).
fn span_matches(a: &TextSpan, b: &TextSpan) -> bool {
    a.text == b.text
        && font_desc_matches(&a.font, &b.font)
        && a.size.map(f32::to_bits) == b.size.map(f32::to_bits)
        && a.color.map(color_key_bits) == b.color.map(color_key_bits)
        && a.line_height.map(f32::to_bits) == b.line_height.map(f32::to_bits)
        && a.highlight.map(color_key_bits) == b.highlight.map(color_key_bits)
        && a.underline == b.underline
        && a.strikethrough == b.strikethrough
}

/// Borrowed full layout-cache key: every input that affects the output
/// of [`shape_run`].
///
/// The cache used to index shaped runs by a bare `u64` hash of the
/// inputs, so a hash collision could return another run's shaping; the
/// base `color` was also missing even though it colors decorations when
/// a span has no explicit color. The key now carries the inputs for
/// exact comparison in [`LayoutCache`], and
/// [`text_layout_key`] builds a borrowed view so lookups do not
/// allocate (only a cache-miss insertion stores an owned copy).
#[derive(Clone, Copy, Debug)]
pub struct TextLayoutKey<'a> {
    font_version: u64,
    text: &'a str,
    font_desc: &'a FontDescriptor,
    font_size: f32,
    color: Color,
    align: TextAlign,
    direction: TextDirection,
    rect: Rect,
    line_height: Option<f32>,
    wrapping: TextWrap,
    letter_spacing: f32,
    ellipsize: bitras_core::scene::EllipsizeMode,
    spans: &'a [TextSpan],
    hinting: TextHinting,
}

impl PartialEq for TextLayoutKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.font_version == other.font_version
            && self.text == other.text
            && font_desc_matches(self.font_desc, other.font_desc)
            && self.font_size.to_bits() == other.font_size.to_bits()
            && color_key_bits(self.color) == color_key_bits(other.color)
            && self.align == other.align
            && self.direction == other.direction
            && self.rect.width.to_bits() == other.rect.width.to_bits()
            && self.rect.height.to_bits() == other.rect.height.to_bits()
            && self.line_height.map(f32::to_bits) == other.line_height.map(f32::to_bits)
            && self.wrapping == other.wrapping
            && self.letter_spacing.to_bits() == other.letter_spacing.to_bits()
            && self.ellipsize == other.ellipsize
            && self.spans.len() == other.spans.len()
            && self
                .spans
                .iter()
                .zip(other.spans.iter())
                .all(|(a, b)| span_matches(a, b))
            && self.hinting == other.hinting
    }
}

impl Eq for TextLayoutKey<'_> {}

impl TextLayoutKey<'_> {
    /// 64-bit bucket hash of the full key. Used only to index the
    /// cache; [`LayoutCache`] verifies the stored key with exact
    /// comparison after every lookup, so a collision is a miss -- never
    /// a wrong reuse.
    pub fn hash64(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.font_version.hash(&mut hasher);
        self.text.hash(&mut hasher);
        self.font_desc.hash(&mut hasher);
        self.font_size.to_bits().hash(&mut hasher);
        color_key_bits(self.color).hash(&mut hasher);
        self.align.hash(&mut hasher);
        self.direction.hash(&mut hasher);
        self.rect.width.to_bits().hash(&mut hasher);
        self.rect.height.to_bits().hash(&mut hasher);
        self.line_height.map(f32::to_bits).hash(&mut hasher);
        self.wrapping.hash(&mut hasher);
        self.letter_spacing.to_bits().hash(&mut hasher);
        self.ellipsize.hash(&mut hasher);
        self.spans.hash(&mut hasher);
        self.hinting.hash(&mut hasher);
        hasher.finish()
    }

    fn to_stored(self) -> StoredTextLayoutKey {
        StoredTextLayoutKey {
            font_version: self.font_version,
            text: self.text.into(),
            font_desc: self.font_desc.clone(),
            font_size_bits: self.font_size.to_bits(),
            color_bits: color_key_bits(self.color),
            align: self.align,
            direction: self.direction,
            rect_width_bits: self.rect.width.to_bits(),
            rect_height_bits: self.rect.height.to_bits(),
            line_height_bits: self.line_height.map(f32::to_bits),
            wrapping: self.wrapping,
            letter_spacing_bits: self.letter_spacing.to_bits(),
            ellipsize: self.ellipsize,
            spans: self.spans.to_vec().into_boxed_slice(),
            hinting: self.hinting,
        }
    }
}

/// Owned copy of a [`TextLayoutKey`] stored beside each cache entry.
#[derive(Clone, Debug)]
struct StoredTextLayoutKey {
    font_version: u64,
    text: Box<str>,
    font_desc: FontDescriptor,
    font_size_bits: u32,
    color_bits: [u32; 4],
    align: TextAlign,
    direction: TextDirection,
    rect_width_bits: u32,
    rect_height_bits: u32,
    line_height_bits: Option<u32>,
    wrapping: TextWrap,
    letter_spacing_bits: u32,
    ellipsize: bitras_core::scene::EllipsizeMode,
    spans: Box<[TextSpan]>,
    hinting: TextHinting,
}

impl StoredTextLayoutKey {
    fn matches(&self, key: &TextLayoutKey<'_>) -> bool {
        self.font_version == key.font_version
            && self.text.as_ref() == key.text
            && font_desc_matches(&self.font_desc, key.font_desc)
            && self.font_size_bits == key.font_size.to_bits()
            && self.color_bits == color_key_bits(key.color)
            && self.align == key.align
            && self.direction == key.direction
            && self.rect_width_bits == key.rect.width.to_bits()
            && self.rect_height_bits == key.rect.height.to_bits()
            && self.line_height_bits == key.line_height.map(f32::to_bits)
            && self.wrapping == key.wrapping
            && self.letter_spacing_bits == key.letter_spacing.to_bits()
            && self.ellipsize == key.ellipsize
            && self.spans.len() == key.spans.len()
            && self
                .spans
                .iter()
                .zip(key.spans.iter())
                .all(|(a, b)| span_matches(a, b))
            && self.hinting == key.hinting
    }
}

/// Full layout-cache key for one shaped run (fonts version + every
/// input that affects [`shape_run`]'s output).
///
/// Includes the base `color` (it colors decorations when no span color
/// is set), the full rect width/height (wrapping and ellipsization
/// depend on them; the rect origin does not affect shaping), and full
/// enum values rather than discriminants. The returned borrow is
/// compared exactly by [`LayoutCache`].
#[allow(clippy::too_many_arguments)] // one flat key over every layout input
pub fn text_layout_key<'a>(
    text: &'a str,
    font_desc: &'a FontDescriptor,
    font_size: f32,
    color: Color,
    align: TextAlign,
    direction: TextDirection,
    rect: Rect,
    line_height: Option<f32>,
    wrapping: TextWrap,
    letter_spacing: f32,
    ellipsize: bitras_core::scene::EllipsizeMode,
    spans: &'a [TextSpan],
    hinting: TextHinting,
) -> TextLayoutKey<'a> {
    TextLayoutKey {
        font_version: bitras_fonts::version(),
        text,
        font_desc,
        font_size,
        color,
        align,
        direction,
        rect,
        line_height,
        wrapping,
        letter_spacing,
        ellipsize,
        spans,
        hinting,
    }
}

/// F-010: a highlight background rectangle for one glyph.
#[derive(Debug, Clone)]
pub struct HighlightRect {
    pub line_top: f32,
    pub line_height: f32,
    pub x: f32,
    pub w: f32,
    pub color: Color,
}

/// F-010: one underline/strikethrough line with font-derived metrics.
#[derive(Debug, Clone)]
pub struct DecorationLine {
    pub baseline: f32,
    pub x0: f32,
    pub x1: f32,
    pub offset: f32,
    pub thickness: f32,
    pub color: Color,
}

/// One shaped run: cosmic-text layout output with position/color
/// removed (the layout-cache value shared by the GPU backends).
/// `glyphs` carries `(line_y, LayoutGlyph)` exactly as
/// `layout_runs` yields; `max_advance`/`line_count` are the
/// aggregate metrics the draw paths need for alignment.
#[derive(Debug, Clone)]
pub struct ShapedRun {
    pub glyphs: Vec<(f32, cosmic_text::LayoutGlyph)>,
    pub max_advance: f32,
    pub line_count: usize,
    pub highlights: Vec<HighlightRect>,
    pub decorations: Vec<DecorationLine>,
}

/// Inputs to [`shape_run`] (one text run's shaping parameters).
pub struct ShapeParams<'a> {
    pub text: &'a str,
    pub rect: Rect,
    pub font_desc: &'a FontDescriptor,
    pub font_size: f32,
    /// Resolved line height in px (`font_size * 1.2` unless overridden).
    pub line_px: f32,
    pub color: Color,
    pub h_align: TextAlign,
    pub direction: TextDirection,
    pub wrapping: TextWrap,
    pub letter_spacing: f32,
    pub ellipsize: bitras_core::scene::EllipsizeMode,
    pub spans: &'a [TextSpan],
    pub hinting: TextHinting,
}

/// Shape one run into a [`ShapedRun`]: configure `buffer`, shape via
/// `fs`, then collect glyphs, per-glyph highlights and font-metric
/// decorations (with ellipsization when requested). This is the
/// loop formerly copied into the OpenGL/Vulkan/WebGPU `text.rs`
/// files; the software backend's variant differs (it resolves
/// glyph images inline) and is not yet migrated.
pub fn shape_run(
    buffer: &mut cosmic_text::Buffer,
    fs: &mut cosmic_text::FontSystem,
    p: &ShapeParams<'_>,
) -> ShapedRun {
    let text = p.text;
    let rect = p.rect;
    let font_desc = p.font_desc;
    let font_size = p.font_size;
    let line_px = p.line_px;
    let color = p.color;
    let h_align = p.h_align;
    let direction = p.direction;
    let wrapping = p.wrapping;
    let letter_spacing = p.letter_spacing;
    let ellipsize = p.ellipsize;
    let spans = p.spans;
    let hinting = p.hinting;

    let metrics = Metrics::new(font_size, line_px);
    buffer.set_metrics(metrics);
    // D3: bounded width from the node's wrapping policy; Justified
    // keeps its historical bounded box even without an explicit
    // wrapping value.
    let bounded = wrapping != TextWrap::None
        || h_align == TextAlign::Justified
        || ellipsize != bitras_core::scene::EllipsizeMode::Off;
    if bounded {
        let height = (h_align == TextAlign::Justified)
            .then_some(rect.height)
            .filter(|h| *h > 0.0);
        buffer.set_size(Some(rect.width.max(0.0)), height);
        buffer.set_wrap(match wrapping {
            TextWrap::Glyph => CosmWrap::Glyph,
            TextWrap::Word => CosmWrap::Word,
            TextWrap::WordOrGlyph => CosmWrap::WordOrGlyph,
            TextWrap::None => CosmWrap::Word,
        });
    } else {
        buffer.set_size(None, None);
        buffer.set_wrap(CosmWrap::WordOrGlyph);
    }

    let attrs = attrs_for(font_desc, spacing_em(letter_spacing, font_size), hinting);
    let alignment = if bounded {
        Some(match h_align {
            TextAlign::Left => CosmAlign::Left,
            TextAlign::Center => CosmAlign::Center,
            TextAlign::Right => CosmAlign::Right,
            TextAlign::Justified => CosmAlign::Justified,
        })
    } else {
        None
    };

    buffer.set_hinting(match hinting {
        bitras_core::scene::TextHinting::Metrics => cosmic_text::Hinting::Enabled,
        _ => cosmic_text::Hinting::Disabled,
    });
    // F-010: rich path whenever spans are present (single plain
    // runs arrive with `spans.is_empty()` from `to_text_spans`).
    if !spans.is_empty() {
        let mut rich: Vec<(String, Attrs)> = spans
            .iter()
            .enumerate()
            .map(|(i, span)| {
                (
                    span.text.clone(),
                    attrs_for_span(span, i, font_size, line_px, letter_spacing, hinting),
                )
            })
            .collect();
        // D9: force the requested base direction with a bidi isolate
        // around the whole rich run (default-ignorable controls).
        if !direction.is_auto() {
            if let Some(first) = rich.first_mut() {
                first.0.insert_str(0, direction.isolate_prefix());
            }
            if let Some(last) = rich.last_mut() {
                last.0.push_str(direction.isolate_suffix());
            }
        }
        buffer.set_rich_text(
            rich.iter().map(|(t, a)| (t.as_str(), a.clone())),
            &attrs,
            Shaping::Advanced,
            alignment,
        );
    } else {
        buffer.set_text(
            direction.isolate(text).as_ref(),
            &attrs,
            Shaping::Advanced,
            alignment,
        );
    }
    buffer.shape_until_scroll(fs, true);

    let ellipsize_on = ellipsize != bitras_core::scene::EllipsizeMode::Off;
    // One shared type (bitras-types): core and fonts re-export the
    // same enum, so no per-call-site conversion is needed.
    let ell_mode = ellipsize;
    let ell_template = if ellipsize_on {
        bitras_fonts::ellipsis_template(fs, &attrs, font_size, line_px)
    } else {
        None
    };
    let preserve_end = matches!(h_align, TextAlign::Center | TextAlign::Right);
    let mut first_line = true;
    let mut truncated_end_x: Option<f32> = None;
    let mut glyphs: Vec<(f32, cosmic_text::LayoutGlyph)> = Vec::new();
    let mut highlights = Vec::new();
    let mut decorations = Vec::new();
    // F-010: collect per-glyph highlight backgrounds and
    // font-metric underline/strikethrough lines alongside the
    // glyphs (they share the same layout-cache key).
    for run in buffer.layout_runs() {
        if ellipsize_on && !first_line {
            break;
        }
        first_line = false;
        let owned_glyphs: Vec<cosmic_text::LayoutGlyph> = if ellipsize_on {
            let mut v: Vec<cosmic_text::LayoutGlyph> = run.glyphs.to_vec();
            if let Some(tpl) = &ell_template {
                if let Some(outcome) =
                    bitras_fonts::ellipsize_line(&mut v, ell_mode, rect.width, tpl, preserve_end)
                {
                    truncated_end_x = Some(outcome.end_x);
                }
            }
            v
        } else {
            Vec::new()
        };
        let run_glyphs: &[cosmic_text::LayoutGlyph] = if ellipsize_on {
            &owned_glyphs
        } else {
            run.glyphs
        };
        for g in run_glyphs {
            if direction.is_isolate_cluster(g.start, text.len()) {
                continue;
            }
            if let Some(hl) = spans.get(g.metadata).and_then(|s| s.highlight) {
                highlights.push(HighlightRect {
                    line_top: run.line_top,
                    line_height: run.line_height,
                    x: g.x,
                    w: g.w,
                    color: hl,
                });
            }
            glyphs.push((run.line_y, g.clone()));
        }
        for deco in run.decorations {
            let (Some(first), Some(last)) = (
                run_glyphs.get(deco.glyph_range.start),
                run_glyphs.get(deco.glyph_range.end.saturating_sub(1)),
            ) else {
                continue;
            };
            let color = deco.color_opt.map(cosmic_to_bitras).unwrap_or(color);
            let x0 = first.x;
            let x1 = last.x + last.w;
            let x1 = match truncated_end_x {
                Some(end_x) => x1.min(end_x),
                None => x1,
            };
            if x0 >= x1 {
                continue;
            }
            let td = &deco.data.text_decoration;
            if td.underline != cosmic_text::UnderlineStyle::None {
                decorations.push(DecorationLine {
                    baseline: run.line_y,
                    x0,
                    x1,
                    offset: deco.data.underline_metrics.offset * deco.font_size,
                    thickness: (deco.data.underline_metrics.thickness * deco.font_size).max(1.0),
                    color,
                });
            }
            if td.strikethrough {
                decorations.push(DecorationLine {
                    baseline: run.line_y,
                    x0,
                    x1,
                    offset: deco.data.strikethrough_metrics.offset * deco.font_size,
                    thickness: (deco.data.strikethrough_metrics.thickness * deco.font_size)
                        .max(1.0),
                    color,
                });
            }
        }
    }
    let max_advance = glyphs.iter().map(|(_, g)| g.x + g.w).fold(0.0f32, f32::max);
    let line_count = if ellipsize_on {
        1
    } else {
        buffer.layout_runs().count()
    };
    ShapedRun {
        glyphs,
        max_advance,
        line_count,
        highlights,
        decorations,
    }
}

/// One rasterized glyph: atlas rectangle plus the swash bearings relative to
/// the integer pen origin returned by the cache key. Both bearings belong
/// to the *same* image that produced the atlas mask; re-querying swash at a
/// different subpixel position can return a different bearing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphEntry {
    pub atlas: (u32, u32, u32, u32),
    pub left: i32,
    pub top: i32,
}

/// CPU-side glyph atlas (shelf packing, no GPU texture): owns the
/// pixel buffer and the dirty-rect list; backends upload dirty rects
/// to their own textures. Shared by the Vulkan/WebGPU backends
/// (F-256); OpenGL/software keep their own storage shapes.
pub struct AtlasState {
    pub data: Vec<u8>,
    pub w: u32,
    pub h: u32,
    pub x: u32,
    pub row_y: u32,
    pub row_h: u32,
    /// Dirty rects (ax, ay, gw, gh) that need GPU upload this frame.
    pub dirty: Vec<(u32, u32, u32, u32)>,
}

impl Default for AtlasState {
    fn default() -> Self {
        Self::new()
    }
}

impl AtlasState {
    pub fn new() -> Self {
        Self {
            data: Vec::new(),
            // Must match the fixed 2048 GPU texture: quad UVs divide
            // by packer dims, so a 1024 packer on a 2048 texture
            // sampled the wrong texels.
            w: 2048,
            h: 2048,
            // F-010: glyph packing starts at x = 1 so texel (0,0) stays
            // reserved as opaque white for solid quads.
            x: 1,
            row_y: 0,
            row_h: 0,
            dirty: Vec::new(),
        }
    }

    fn expected_len(&self) -> Option<usize> {
        (self.w as usize)
            .checked_mul(self.h as usize)
            .and_then(|n| n.checked_mul(4))
    }

    fn ensure_size(&mut self) {
        if self.data.is_empty() {
            let Some(len) = self.expected_len() else {
                return;
            };
            let mut data = vec![0u8; len];
            // F-010: reserve texel (0,0) as opaque white for solid quads.
            if data.len() >= 4 {
                data[..4].fill(255);
            }
            self.data = data;
        }
    }

    /// Pack a glyph image into the atlas (shelf packing).
    /// Returns (ax, ay, gw, gh) or None if the atlas is full.
    pub fn pack_glyph(&mut self, gw: u32, gh: u32, mask: &[u8]) -> Option<(u32, u32, u32, u32)> {
        if gw == 0 || gh == 0 || gw > self.w || gh > self.h {
            return None;
        }
        let pixels = (gw as usize).checked_mul(gh as usize)?;
        if mask.len() < pixels {
            return None;
        }
        self.ensure_size();
        if self.data.len() < self.expected_len()? {
            return None;
        }
        if self.x.checked_add(gw).is_none_or(|v| v > self.w) {
            self.x = 0;
            self.row_y = self.row_y.checked_add(self.row_h)?.checked_add(1)?;
            self.row_h = 0;
        }
        if self.row_y.checked_add(gh).is_none_or(|v| v > self.h) {
            return None;
        }

        let ax = self.x;
        let ay = self.row_y;
        for row in 0..gh {
            let src_off = (row as usize) * (gw as usize);
            let dst_off = ((ay + row) as usize * self.w as usize + ax as usize).checked_mul(4)?;
            for col in 0..gw {
                let alpha = mask[src_off + col as usize];
                let di = dst_off + col as usize * 4;
                if di + 3 < self.data.len() {
                    self.data[di] = 255;
                    self.data[di + 1] = 255;
                    self.data[di + 2] = 255;
                    self.data[di + 3] = alpha;
                }
            }
        }
        self.x = self.x.saturating_add(gw).saturating_add(1);
        if gh > self.row_h {
            self.row_h = gh;
        }
        self.dirty.push((ax, ay, gw, gh));
        Some((ax, ay, gw, gh))
    }

    /// Pack a straight-RGBA colour glyph (same shelf packing).
    pub fn pack_color_glyph(
        &mut self,
        gw: u32,
        gh: u32,
        rgba: &[u8],
    ) -> Option<(u32, u32, u32, u32)> {
        if gw == 0 || gh == 0 || gw > self.w || gh > self.h {
            return None;
        }
        let row_bytes = (gw as usize).checked_mul(4)?;
        let total = row_bytes.checked_mul(gh as usize)?;
        if rgba.len() < total {
            return None;
        }
        self.ensure_size();
        if self.data.len() < self.expected_len()? {
            return None;
        }
        if self.x.checked_add(gw).is_none_or(|v| v > self.w) {
            self.x = 0;
            self.row_y = self.row_y.checked_add(self.row_h)?.checked_add(1)?;
            self.row_h = 0;
        }
        if self.row_y.checked_add(gh).is_none_or(|v| v > self.h) {
            return None;
        }
        let ax = self.x;
        let ay = self.row_y;
        for row in 0..gh {
            let src_off = (row as usize).checked_mul(row_bytes)?;
            let dst_off = ((ay + row) as usize * self.w as usize + ax as usize).checked_mul(4)?;
            if let (Some(src), Some(dst)) = (
                rgba.get(src_off..src_off + row_bytes),
                self.data.get_mut(dst_off..dst_off + row_bytes),
            ) {
                dst.copy_from_slice(src);
            }
        }
        self.x = self.x.saturating_add(gw).saturating_add(1);
        if gh > self.row_h {
            self.row_h = gh;
        }
        self.dirty.push((ax, ay, gw, gh));
        Some((ax, ay, gw, gh))
    }

    /// Grow the atlas (double, capped at 2048), preserving existing content.
    /// The cap matches the fixed 2048^2 GPU texture, so a CPU atlas
    /// larger than the image would make UVs/copies OOB.
    ///
    /// Runtime growth is intentionally unreachable: the atlas starts at the
    /// 2048^2 cap, so a full atlas is reclaimed through [`Self::reset`] at the
    /// next frame boundary instead. The method remains as the cap contract
    /// exercised by the backends' `atlas_fill_grow_stays_capped` tests.
    pub fn grow(&mut self) -> bool {
        let new_w = self.w.saturating_mul(2).min(2048);
        let new_h = self.h.saturating_mul(2).min(2048);
        if new_w <= self.w && new_h <= self.h {
            return false;
        }
        let new_size = (new_w as usize)
            .checked_mul(new_h as usize)
            .and_then(|n| n.checked_mul(4))
            .unwrap_or(0);
        if new_size == 0 {
            return false;
        }
        let mut new_data = vec![0u8; new_size];
        for y in 0..self.h.min(new_h) {
            let src_start = (y as usize) * (self.w as usize) * 4;
            let src_end = src_start + (self.w as usize) * 4;
            let dst_start = (y as usize) * (new_w as usize) * 4;
            let dst_end = dst_start + (self.w as usize) * 4;
            if let (Some(src_row), Some(dst_row)) = (
                self.data.get(src_start..src_end),
                new_data.get_mut(dst_start..dst_end),
            ) {
                dst_row.copy_from_slice(src_row);
            }
        }
        self.w = new_w;
        self.h = new_h;
        self.data = new_data;
        self.dirty.clear();
        self.dirty.push((0, 0, self.w, self.h));
        true
    }

    /// Take the dirty rects (drain).
    pub fn take_dirty(&mut self) -> Vec<(u32, u32, u32, u32)> {
        std::mem::take(&mut self.dirty)
    }

    /// Reclaim the atlas for a full repack. The CPU image is zeroed; the GPU
    /// texture does not need a full clear because every quad recorded after
    /// this point references a freshly packed rect, and packing uploads that
    /// rect. A full 2048^2 upload would also consume the 4 MiB staging buffer
    /// and make every other dirty rect in that frame get dropped.
    pub fn reset(&mut self) {
        self.ensure_size();
        self.data.fill(0);
        // F-010: restore the opaque-white guard texel at (0,0) and start
        // packing at x = 1, matching new()/ensure_size() and OpenGL.
        if self.data.len() >= 4 {
            self.data[0] = 255;
            self.data[1] = 255;
            self.data[2] = 255;
            self.data[3] = 255;
        }
        self.x = 1;
        self.row_y = 0;
        self.row_h = 0;
        self.dirty.clear();
        // Re-upload the restored guard texel next frame.
        self.dirty.push((0, 0, 1, 1));
    }
}

/// Upper bound on cached shaped runs (same policy as the software backend).
const MAX_TEXT_LAYOUTS: usize = 1024;
/// Byte budget for shaped-layout cache entries (F-145/B-014; the entry-count
/// cap above remains the primary bound in practice).
const TEXT_LAYOUT_MAX_BYTES: u64 = 32 * 1024 * 1024;

fn text_layout_bytes(e: &ShapedRun) -> u64 {
    let glyphs = e.glyphs.len() as u64;
    let highlights = e.highlights.len() as u64;
    let decorations = e.decorations.len() as u64;
    256u64
        .saturating_add(
            glyphs.saturating_mul(std::mem::size_of::<cosmic_text::LayoutGlyph>() as u64 + 16),
        )
        .saturating_add(highlights.saturating_mul(64))
        .saturating_add(decorations.saturating_mul(64))
}

fn font_desc_bytes(f: &FontDescriptor) -> u64 {
    (f.family.len() as u64)
        .saturating_add((f.features.len() as u64).saturating_mul(16))
        .saturating_add((f.variations.len() as u64).saturating_mul(16))
}

/// Estimated heap cost of the stored input key accounted in the same
/// byte budget as the shaped run itself (struct, text, spans, descriptors).
fn layout_key_bytes(k: &StoredTextLayoutKey) -> u64 {
    let mut bytes = std::mem::size_of::<StoredTextLayoutKey>() as u64;
    bytes = bytes.saturating_add(k.text.len() as u64);
    bytes = bytes.saturating_add(font_desc_bytes(&k.font_desc));
    for span in k.spans.iter() {
        bytes = bytes
            .saturating_add(std::mem::size_of::<TextSpan>() as u64)
            .saturating_add(span.text.len() as u64)
            .saturating_add(font_desc_bytes(&span.font));
    }
    bytes
}

/// B-014: evict the least-recently-used shaped runs one at a time until one
/// more `entry_bytes` entry fits both the count and byte budget. Never clears
/// the whole map, so a burst of new layouts does not force every live run to
/// reshape on the next frame.
fn evict_layouts(
    cache: &mut HashMap<u64, ShapedRun>,
    keys: &mut HashMap<u64, StoredTextLayoutKey>,
    last_used: &mut HashMap<u64, u64>,
    bytes: &mut u64,
    entry_bytes: u64,
) -> u64 {
    let mut evicted = 0u64;
    while (cache.len() >= MAX_TEXT_LAYOUTS
        || bytes.saturating_add(entry_bytes) > TEXT_LAYOUT_MAX_BYTES)
        && !cache.is_empty()
    {
        let Some(victim) = cache
            .keys()
            .min_by_key(|k| last_used.get(*k).copied().unwrap_or(0))
            .copied()
        else {
            break;
        };
        if let Some(old) = cache.remove(&victim) {
            *bytes = bytes.saturating_sub(text_layout_bytes(&old));
            evicted += 1;
        }
        if let Some(old_key) = keys.remove(&victim) {
            *bytes = bytes.saturating_sub(layout_key_bytes(&old_key));
        }
        last_used.remove(&victim);
    }
    evicted
}

/// D11/B-014: shaped-layout cache shared by all backends: LRU stamps
/// and byte accounting; insertion evicts the coldest entry
/// incrementally instead of clearing the map.
///
/// `entries` is indexed by a 64-bit bucket hash, but `get_touch` also
/// compares the full [`StoredTextLayoutKey`] stored for that bucket, so
/// a hash collision is a miss rather than a wrong layout reuse.
#[derive(Debug, Default)]
pub struct LayoutCache {
    pub entries: HashMap<u64, ShapedRun>,
    /// Full input identity per `entries` bucket; private because it is
    /// an implementation detail of the collision check.
    keys: HashMap<u64, StoredTextLayoutKey>,
    pub last_used: HashMap<u64, u64>,
    pub seq: u64,
    pub bytes: u64,
    /// Font generation the cache was built against.
    pub generation: u64,
}

impl LayoutCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop every entry when the font generation moved (wholesale
    /// clear is the correct reset, not an eviction-policy shortcut).
    pub fn invalidate_stale_generation(&mut self, generation: u64) {
        if generation != self.generation {
            self.entries.clear();
            self.keys.clear();
            self.last_used.clear();
            self.bytes = 0;
            self.generation = generation;
        }
    }

    /// Cached run for `key`, cloned, with its LRU stamp refreshed.
    ///
    /// A bucket-hash hit only counts when the stored inputs match `key`
    /// exactly; collisions and stale inputs return `None` (a miss).
    pub fn get_touch(&mut self, key: &TextLayoutKey<'_>) -> Option<ShapedRun> {
        let hash = key.hash64();
        if !self
            .keys
            .get(&hash)
            .is_some_and(|stored| stored.matches(key))
        {
            return None;
        }
        let entry = self.entries.get(&hash).cloned()?;
        self.seq += 1;
        let seq = self.seq;
        self.last_used.insert(hash, seq);
        Some(entry)
    }

    /// Insert a shaped run, evicting the coldest entries
    /// incrementally when the count or byte budget would be exceeded.
    /// Returns how many entries were evicted (for per-frame
    /// eviction counters on backends that keep one).
    ///
    /// An entry larger than [`TEXT_LAYOUT_MAX_BYTES`] on its own is
    /// skipped without touching the cache: it could never stay cached
    /// and would otherwise evict every healthy entry on each insert.
    ///
    /// On a bucket collision (same 64-bit hash, different inputs) the
    /// existing bucket is replaced by the new run and its full key, so
    /// lookups can never serve the other layout.
    pub fn insert(&mut self, key: &TextLayoutKey<'_>, entry: ShapedRun) -> u64 {
        let hash = key.hash64();
        let stored_key = key.to_stored();
        let entry_bytes = text_layout_bytes(&entry).saturating_add(layout_key_bytes(&stored_key));
        if entry_bytes > TEXT_LAYOUT_MAX_BYTES {
            return 0;
        }
        if let Some(old) = self.entries.remove(&hash) {
            self.bytes = self.bytes.saturating_sub(text_layout_bytes(&old));
            self.last_used.remove(&hash);
        }
        if let Some(old_key) = self.keys.remove(&hash) {
            self.bytes = self.bytes.saturating_sub(layout_key_bytes(&old_key));
        }
        let evicted = evict_layouts(
            &mut self.entries,
            &mut self.keys,
            &mut self.last_used,
            &mut self.bytes,
            entry_bytes,
        );
        self.bytes = self.bytes.saturating_add(entry_bytes);
        self.seq += 1;
        let seq = self.seq;
        self.last_used.insert(hash, seq);
        self.keys.insert(hash, stored_key);
        self.entries.insert(hash, entry);
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_pack_rejects_overflowing_or_short_glyphs() {
        let mut a = AtlasState::new();
        a.w = 64;
        a.h = 64;
        // Short mask must be rejected rather than panicking on indexing.
        assert!(a.pack_glyph(16, 16, &[0u8; 255]).is_none());
        // Wider than the atlas must be rejected (not wrapped across rows).
        let wide = vec![255u8; 128 * 8];
        assert!(a.pack_glyph(128, 8, &wide).is_none());
        // Color glyph bounds are checked as well.
        assert!(a
            .pack_color_glyph(128, 8, &vec![0u8; 128 * 8 * 4])
            .is_none());
        assert!(a.pack_color_glyph(16, 16, &[0u8; 10]).is_none());
        // A valid glyph still packs.
        let ok = a.pack_glyph(8, 8, &[255u8; 64]);
        assert_eq!(ok, Some((1, 0, 8, 8)));
        // Reset restores guard + packing origin.
        a.reset();
        assert_eq!(a.x, 1);
        assert_eq!(&a.data[..4], &[255; 4]);
        assert_eq!(a.dirty, vec![(0, 0, 1, 1)]);
    }

    #[test]
    fn spacing_em_guards_degenerate_inputs() {
        assert_eq!(spacing_em(0.0, 16.0), 0.0);
        assert_eq!(spacing_em(2.0, 0.0), 0.0);
        assert_eq!(spacing_em(f32::NAN, 16.0), 0.0);
        assert!((spacing_em(4.0, 16.0) - 0.25).abs() < f32::EPSILON);
    }

    #[test]
    fn stretch_mapping_matches_css_numbers() {
        assert_eq!(stretch_from_number(1), cosmic_text::Stretch::UltraCondensed);
        assert_eq!(stretch_from_number(5), cosmic_text::Stretch::Normal);
        assert_eq!(stretch_from_number(9), cosmic_text::Stretch::UltraExpanded);
    }

    fn key_for<'a>(
        text: &'a str,
        fd: &'a FontDescriptor,
        color: Color,
        rect: Rect,
        ellipsize: bitras_core::scene::EllipsizeMode,
        wrapping: TextWrap,
    ) -> TextLayoutKey<'a> {
        text_layout_key(
            text,
            fd,
            16.0,
            color,
            TextAlign::Left,
            TextDirection::Ltr,
            rect,
            None,
            wrapping,
            0.0,
            ellipsize,
            &[],
            TextHinting::Default,
        )
    }

    fn empty_run(marker: f32) -> ShapedRun {
        ShapedRun {
            glyphs: Vec::new(),
            max_advance: marker,
            line_count: 1,
            highlights: Vec::new(),
            decorations: Vec::new(),
        }
    }

    #[test]
    fn layout_key_changes_with_text() {
        let fd = FontDescriptor::default();
        let color = Color::rgba(1.0, 1.0, 1.0, 1.0);
        let rect = Rect::new(0.0, 0.0, 100.0, 20.0);
        let off = bitras_core::scene::EllipsizeMode::Off;
        let a = key_for("abc", &fd, color, rect, off, TextWrap::Word);
        let b = key_for("abd", &fd, color, rect, off, TextWrap::Word);
        assert_ne!(a, b);
        assert_eq!(a, a);
    }

    #[test]
    fn layout_key_includes_base_color_and_ellipsis_width() {
        let fd = FontDescriptor::default();
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        let rect_a = Rect::new(0.0, 0.0, 100.0, 20.0);
        let rect_b = Rect::new(0.0, 0.0, 100.0, 20.0);
        let off = bitras_core::scene::EllipsizeMode::Off;
        assert_ne!(
            key_for("abc", &fd, white, rect_a, off, TextWrap::Word),
            key_for("abc", &fd, red, rect_b, off, TextWrap::Word),
            "base color colors decoration fallbacks and must key the cache"
        );

        // Ellipsize-only runs are width-bounded in `shape_run`, so the
        // width must participate even with wrapping None/Word and Left.
        let end = bitras_core::scene::EllipsizeMode::End;
        let narrower = Rect::new(0.0, 0.0, 60.0, 20.0);
        assert_ne!(
            key_for("abc", &fd, white, rect_a, end, TextWrap::Word),
            key_for("abc", &fd, white, narrower, end, TextWrap::Word),
            "ellipsized layouts depend on rect.width"
        );
        assert_ne!(
            key_for("abc", &fd, white, rect_a, end, TextWrap::None),
            key_for("abc", &fd, white, narrower, end, TextWrap::None),
            "ellipsized layouts depend on rect.width even without wrapping"
        );
    }

    #[test]
    fn layout_cache_requires_exact_input_match_not_just_bucket_hash() {
        let fd = FontDescriptor::default();
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        let rect = Rect::new(0.0, 0.0, 100.0, 20.0);
        let off = bitras_core::scene::EllipsizeMode::Off;
        let a = key_for("abc", &fd, white, rect, off, TextWrap::Word);
        let b = key_for("abc", &fd, red, rect, off, TextWrap::Word);
        let mut cache = LayoutCache::new();
        cache.insert(&a, empty_run(1.0));
        assert!(cache.get_touch(&a).is_some());
        assert!(
            cache.get_touch(&b).is_none(),
            "same text with a different color must miss"
        );

        // Simulate a 64-bit bucket collision: park `a`'s stored key under
        // `b`'s bucket. The full-key comparison must reject it.
        let bucket = b.hash64();
        cache.keys.insert(bucket, a.to_stored());
        cache.entries.insert(bucket, empty_run(2.0));
        assert!(
            cache.get_touch(&b).is_none(),
            "hash collision must never return another key's layout"
        );
        cache.keys.insert(bucket, b.to_stored());
        assert!(
            cache.get_touch(&b).is_some(),
            "an exact stored key still hits"
        );
    }

    #[test]
    fn oversized_layout_entry_is_skipped_without_evicting_cache() {
        let fd = FontDescriptor::default();
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        let rect = Rect::new(0.0, 0.0, 100.0, 20.0);
        let off = bitras_core::scene::EllipsizeMode::Off;
        let small_key = key_for("small", &fd, white, rect, off, TextWrap::Word);
        let huge_key = key_for("huge", &fd, white, rect, off, TextWrap::Word);

        let mut cache = LayoutCache::new();
        cache.insert(&small_key, empty_run(1.0));
        assert_eq!(cache.entries.len(), 1);

        let mut huge = empty_run(2.0);
        let count = (TEXT_LAYOUT_MAX_BYTES / 64 + 1) as usize;
        huge.highlights = vec![
            HighlightRect {
                line_top: 0.0,
                line_height: 0.0,
                x: 0.0,
                w: 0.0,
                color: white,
            };
            count
        ];
        assert!(text_layout_bytes(&huge) > TEXT_LAYOUT_MAX_BYTES);

        let evicted = cache.insert(&huge_key, huge);
        assert_eq!(evicted, 0, "oversized entry must not evict healthy entries");
        assert!(
            cache.get_touch(&small_key).is_some(),
            "existing entry survives a skipped oversized insert"
        );
        assert!(
            cache.get_touch(&huge_key).is_none(),
            "oversized entry is not cached"
        );
        assert_eq!(cache.entries.len(), 1);
        assert!(
            cache.bytes <= TEXT_LAYOUT_MAX_BYTES,
            "cache stays within its byte budget"
        );
    }
}
