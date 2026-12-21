use iced_core::alignment::Vertical;
use iced_core::gradient;
use iced_core::text::LineHeight;
use iced_core::{Color, Font, Pixels};

use bitras_core::color::Color as BitrasColor;
use bitras_core::geometry::Rect as BitrasRect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{Fill, TextAlign, TextDirection, TextSpan, TextWrap, VerticalAlign};

pub(crate) fn to_bitras_color(c: Color) -> BitrasColor {
    BitrasColor::rgba(c.r, c.g, c.b, c.a)
}

/// iced 0.15 ellipsis strategies map directly onto the scene's modes.
pub(crate) fn to_ellipsize_mode(
    ellipsis: iced_core::text::Ellipsis,
) -> bitras_core::scene::EllipsizeMode {
    use iced_core::text::Ellipsis;
    match ellipsis {
        Ellipsis::None => bitras_core::scene::EllipsizeMode::Off,
        Ellipsis::Start => bitras_core::scene::EllipsizeMode::Start,
        Ellipsis::Middle => bitras_core::scene::EllipsizeMode::Middle,
        Ellipsis::End => bitras_core::scene::EllipsizeMode::End,
    }
}

/// Engine palette back to iced (theme adoption path: `theme::palette`
/// values flow into widget styles through here, one conversion point).
pub fn bitras_color_to_iced(c: BitrasColor) -> Color {
    Color::from_rgba(c.r, c.g, c.b, c.a)
}

pub(crate) fn to_bitras_gradient(grad: &gradient::Gradient, rect: BitrasRect) -> Fill {
    match grad {
        gradient::Gradient::Linear(linear) => {
            // iced's angle convention is not the mathematical one: its
            // `Rectangle::chord` rotates by -pi/2 and clips the half-length to
            // `max(|cos|*w/2, |sin|*h/2)`. Reuse it so the bitras gradient
            // vector matches iced_wgpu exactly (same stops, same direction).
            let bounds = iced_core::Rectangle {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            };
            let (start, end) = bounds.chord(linear.angle);
            let start = (start.x, start.y);
            let end = (end.x, end.y);

            let stops: Vec<bitras_core::color::GradientStop> = linear
                .stops
                .iter()
                .flatten()
                .map(|s| bitras_core::color::GradientStop {
                    offset: s.offset,
                    color: to_bitras_color(s.color),
                })
                .collect();
            Fill::Gradient(bitras_core::color::Gradient::Linear(
                bitras_core::color::LinearGradient {
                    spread: bitras_core::color::GradientSpread::Pad,
                    interp: bitras_core::color::InterpSpace::Srgb,
                    start,
                    end,
                    stops,
                    dither: false,
                },
            ))
        }
    }
}

pub(crate) fn to_border_radius(r: iced_core::border::Radius) -> [f32; 4] {
    [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
}

pub(crate) fn to_font_descriptor(f: Font) -> FontDescriptor {
    let family = match f.family {
        iced_core::font::Family::Name(n) => n.to_string(),
        iced_core::font::Family::Serif => "serif".to_string(),
        iced_core::font::Family::SansSerif => "sans-serif".to_string(),
        iced_core::font::Family::Cursive => "cursive".to_string(),
        iced_core::font::Family::Fantasy => "fantasy".to_string(),
        iced_core::font::Family::Monospace => "monospace".to_string(),
    };
    let weight = match f.weight {
        iced_core::font::Weight::Thin => 100,
        iced_core::font::Weight::ExtraLight => 200,
        iced_core::font::Weight::Light => 300,
        iced_core::font::Weight::Normal => 400,
        iced_core::font::Weight::Medium => 500,
        iced_core::font::Weight::Semibold => 600,
        iced_core::font::Weight::Bold => 700,
        iced_core::font::Weight::ExtraBold => 800,
        iced_core::font::Weight::Black => 900,
    };
    let style = match f.style {
        iced_core::font::Style::Normal => 0,
        iced_core::font::Style::Italic => 1,
        iced_core::font::Style::Oblique => 2,
    };
    // D21: OpenType width class 1-9, normal = 5.
    let stretch = match f.stretch {
        iced_core::font::Stretch::UltraCondensed => 1,
        iced_core::font::Stretch::ExtraCondensed => 2,
        iced_core::font::Stretch::Condensed => 3,
        iced_core::font::Stretch::SemiCondensed => 4,
        iced_core::font::Stretch::Normal => 5,
        iced_core::font::Stretch::SemiExpanded => 6,
        iced_core::font::Stretch::Expanded => 7,
        iced_core::font::Stretch::ExtraExpanded => 8,
        iced_core::font::Stretch::UltraExpanded => 9,
    };
    FontDescriptor::new(&family, weight, style).with_stretch(stretch)
}

/// Layering (supersedes F1 2026-09-17): the engine is mechanism, apps are
/// policy. `Justified` passes through so any script can request true
/// justification; apps wanting the Latin-legacy behavior map
/// Justified->Left on their side (no in-tree app passes Justified, so the
/// default rendering is unchanged). Arabic consumers keep setting `Right`
/// explicitly; `to_text_params` stays direction-correct.
pub(crate) fn to_text_align_from_text(a: iced_core::text::Alignment) -> TextAlign {
    match a {
        iced_core::text::Alignment::Default | iced_core::text::Alignment::Left => TextAlign::Left,
        iced_core::text::Alignment::Center => TextAlign::Center,
        iced_core::text::Alignment::Right => TextAlign::Right,
        iced_core::text::Alignment::Justified => TextAlign::Justified,
    }
}

/// D3: map iced's wrapping policy onto the engine's text nodes.
pub(crate) fn to_text_wrap(w: iced_core::text::Wrapping) -> TextWrap {
    match w {
        iced_core::text::Wrapping::None => TextWrap::None,
        iced_core::text::Wrapping::Word => TextWrap::Word,
        iced_core::text::Wrapping::Glyph => TextWrap::Glyph,
        iced_core::text::Wrapping::WordOrGlyph => TextWrap::WordOrGlyph,
    }
}

/// D3: explicit line height in pixels.
///
/// iced's default is `Relative(1.3)` while the engine's legacy default is
/// `1.2x`; mapping the iced default to `None` preserves the reference
/// rendering (and the OSK pixel gate) while still honouring every explicit
/// custom value.
pub(crate) fn to_line_height(lh: iced_core::text::LineHeight, font_size: f32) -> Option<f32> {
    let px = lh.to_absolute(Pixels(font_size)).0;
    let is_iced_default =
        matches!(lh, iced_core::text::LineHeight::Relative(f) if (f - 1.3).abs() < 1e-4);
    if is_iced_default || !px.is_finite() || px <= 0.0 {
        None
    } else {
        Some(px)
    }
}

/// A rich-text span carrying the full iced `Span` property set (F-009).
/// Plain spans (text + font, no overrides) keep the old single-run fast path.
#[derive(Debug, Clone)]
pub(crate) struct RichSpan {
    pub text: String,
    pub font: Font,
    pub size: Option<Pixels>,
    pub line_height: Option<LineHeight>,
    pub color: Option<Color>,
    /// Highlight background color (gradient highlights are not supported).
    pub highlight: Option<Color>,
    pub underline: bool,
    pub strikethrough: bool,
}

impl RichSpan {
    pub(crate) fn plain(text: String, font: Font) -> Self {
        Self {
            text,
            font,
            size: None,
            line_height: None,
            color: None,
            highlight: None,
            underline: false,
            strikethrough: false,
        }
    }

    /// True when any non-font override is set (forces the rich path even
    /// for a single span).
    pub(crate) fn has_custom_props(&self) -> bool {
        self.size.is_some()
            || self.line_height.is_some()
            || self.color.is_some()
            || self.highlight.is_some()
            || self.underline
            || self.strikethrough
    }
}

/// Effective line height in pixels for a span/paragraph size.
pub(crate) fn line_height_to_px(lh: LineHeight, size: f32) -> f32 {
    match lh {
        LineHeight::Absolute(px) => f32::from(px),
        LineHeight::Relative(scale) => size * scale,
    }
}

/// D3/F-009: convert the paragraph's rich span list to engine spans.
/// A single *plain* default-font span still collapses to the single-run
/// fast path; a single span with a custom font or any override is kept
/// (previously it was silently flattened and lost its properties).
pub(crate) fn to_text_spans(spans: &[RichSpan], default_size: f32) -> Vec<TextSpan> {
    if spans.len() <= 1
        && spans
            .first()
            .is_none_or(|s| !s.has_custom_props() && s.font == Font::DEFAULT)
    {
        return Vec::new();
    }
    spans
        .iter()
        .map(|s| {
            let effective_size = s.size.map(|p| p.0).unwrap_or(default_size);
            TextSpan {
                text: s.text.clone(),
                font: to_font_descriptor(s.font),
                size: s.size.map(|p| p.0),
                color: s.color.map(to_bitras_color),
                line_height: s
                    .line_height
                    .map(|lh| line_height_to_px(lh, effective_size)),
                highlight: s.highlight.map(to_bitras_color),
                underline: s.underline,
                strikethrough: s.strikethrough,
            }
        })
        .collect()
}

pub(crate) fn to_vertical_align(a: Vertical) -> VerticalAlign {
    match a {
        Vertical::Top => VerticalAlign::Top,
        Vertical::Center => VerticalAlign::Center,
        Vertical::Bottom => VerticalAlign::Bottom,
    }
}

/// Map `iced` alignment + RTL language hint to a text base direction.
///
/// The renderer layer has no layout/language context, so callers pass
/// `lang_is_rtl` explicitly. For Latin (`lang_is_rtl == false`) we always
/// return [`TextDirection::Auto`]: cosmic-text 0.19 detects the base
/// direction from the first strong character, so Arabicated runs lay out
/// right-to-left automatically.
pub(crate) fn to_text_direction(align: TextAlign, lang_is_rtl: bool) -> TextDirection {
    if lang_is_rtl {
        match align {
            TextAlign::Left | TextAlign::Right | TextAlign::Justified => TextDirection::Rtl,
            TextAlign::Center => TextDirection::Auto,
        }
    } else {
        TextDirection::Auto
    }
}

/// True if `s` contains any RTL-script (Hebrew/Arabic) character.
///
/// Arabic is written and read right-to-left; when the content is Arabic the
/// renderer must anchor it and drive its base direction accordingly instead of
/// leaving layout decision to the consumer.
pub(crate) fn contains_rtl_script(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '\u{0590}'..='\u{05ff}'  // Hebrew
            | '\u{0600}'..='\u{06ff}' // Arabic
            | '\u{0750}'..='\u{077f}' // Arabic Supplement
            | '\u{08a0}'..='\u{08ff}' // Arabic Extended-A
            | '\u{fb1d}'..='\u{fb4f}' // Hebrew presentation forms
            | '\u{fb50}'..='\u{fdff}' // Arabic Presentation Forms-A
            | '\u{fe70}'..='\u{fefc}' // Arabic Presentation Forms-B
        )
    })
}

/// T1: resolve iced alignment + content text into `(anchor, base direction)`.
///
/// The renderer has no layout/language context, so the single reliable signal
/// is the content itself. Arabic layout rules:
/// - justified Arabic anchors RIGHT (even spacing, flush right) -- not Left;
/// - any Left/Right/Justified anchor also gets an explicit RTL base direction
///   (cosmic-text would infer it from the first strong char anyway; making it
///   explicit keeps the software/GL offset math identical).
///
/// Latin content is untouched: `Auto` direction, `Justified`->`Left`.
pub(crate) fn to_text_params(
    align: iced_core::text::Alignment,
    content: &str,
) -> (TextAlign, TextDirection) {
    let is_rtl = contains_rtl_script(content);
    let h_align = match (align, is_rtl) {
        // Justified is now engine mechanism for every script: Arabic keeps
        // its RTL base direction (reading start at the right edge) while
        // cosmic stretches the line; Latin justifies symmetrically. The old
        // F1 anchors (Right/Left) live on only as app-side policy.
        (iced_core::text::Alignment::Justified, _) => TextAlign::Justified,
        _ => to_text_align_from_text(align),
    };
    (h_align, to_text_direction(h_align, is_rtl))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_core::font::Family;

    #[test]
    fn test_bitras_color_roundtrip() {
        let c = to_bitras_color(Color::from_rgba(0.5, 0.25, 0.125, 1.0));
        assert_eq!((c.r, c.g, c.b, c.a), (0.5, 0.25, 0.125, 1.0));
    }

    #[test]
    fn test_font_descriptor_conversion() {
        let d = to_font_descriptor(Font {
            family: Family::Monospace,
            ..Font::DEFAULT
        });
        assert_eq!(d.family, "monospace");
        assert_eq!(d.weight, 400);
        assert_eq!(d.stretch, 5);
        assert_eq!(d.style, 0);

        let b = to_font_descriptor(Font {
            weight: iced_core::font::Weight::Bold,
            style: iced_core::font::Style::Italic,
            ..Font::DEFAULT
        });
        assert_eq!((b.weight, b.style), (700, 1));

        // D21: iced's Condensed/Expanded widths reach the descriptor.
        let condensed = to_font_descriptor(Font {
            stretch: iced_core::font::Stretch::Condensed,
            ..Font::DEFAULT
        });
        let expanded = to_font_descriptor(Font {
            stretch: iced_core::font::Stretch::Expanded,
            ..Font::DEFAULT
        });
        assert_eq!(condensed.stretch, 3);
        assert_eq!(expanded.stretch, 7);
        assert_ne!(condensed, expanded);
    }

    /// iced defines the gradient vector from `Radians::to_distance`:
    /// angle 0 runs bottom->top, pi/2 left->right, and the half-length is
    /// `max(|cos|*w/2, |sin|*h/2)` after the -pi/2 rotation. Using the rect
    /// diagonal instead rotates every gradient 90 deg and stretches the stops.
    #[test]
    fn gradient_direction_matches_iced_angle_convention() {
        use bitras_core::color::Gradient as BitrasGradient;
        use iced_core::gradient::{Gradient as IcedGradient, Linear as IcedLinear};
        use iced_core::Radians;

        let rect = BitrasRect::new(0.0, 0.0, 100.0, 50.0);
        let cases = [
            (0.0, (50.0, 50.0), (50.0, 0.0)),
            (std::f32::consts::FRAC_PI_2, (0.0, 25.0), (100.0, 25.0)),
            (std::f32::consts::PI, (50.0, 0.0), (50.0, 50.0)),
        ];

        for (angle, want_start, want_end) in cases {
            let grad = IcedGradient::Linear(IcedLinear::new(Radians(angle)));
            let Fill::Gradient(BitrasGradient::Linear(lg)) = to_bitras_gradient(&grad, rect) else {
                panic!("expected a linear bitras gradient");
            };
            assert_eq!(lg.start, want_start, "start for angle {angle}");
            assert_eq!(lg.end, want_end, "end for angle {angle}");
        }
    }

    #[test]
    fn test_border_radius_order() {
        let r = to_border_radius(iced_core::border::Radius {
            top_left: 1.0,
            top_right: 2.0,
            bottom_right: 3.0,
            bottom_left: 4.0,
        });
        assert_eq!(r, [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn test_text_align_exhaustive() {
        use iced_core::text::Alignment as A;
        assert_eq!(to_text_align_from_text(A::Left), TextAlign::Left);
        assert_eq!(to_text_align_from_text(A::Center), TextAlign::Center);
        assert_eq!(to_text_align_from_text(A::Right), TextAlign::Right);
        assert_eq!(to_text_align_from_text(A::Default), TextAlign::Left);
        // Layering (was F1): Justified passes through as engine mechanism;
        // apps wanting Latin-legacy map it to Left on their side.
        assert_eq!(to_text_align_from_text(A::Justified), TextAlign::Justified);
    }

    #[test]
    fn test_vertical_align_exhaustive() {
        assert_eq!(to_vertical_align(Vertical::Top), VerticalAlign::Top);
        assert_eq!(to_vertical_align(Vertical::Center), VerticalAlign::Center);
        assert_eq!(to_vertical_align(Vertical::Bottom), VerticalAlign::Bottom);
    }

    #[test]
    fn test_text_direction_mapping() {
        use bitras_core::scene::TextAlign as A;
        use bitras_core::scene::TextDirection as D;
        assert_eq!(to_text_direction(A::Left, true), D::Rtl);
        assert_eq!(to_text_direction(A::Right, true), D::Rtl);
        assert_eq!(to_text_direction(A::Center, true), D::Auto);
        assert_eq!(to_text_direction(A::Left, false), D::Auto);
        assert_eq!(to_text_direction(A::Right, false), D::Auto);
        assert_eq!(to_text_direction(A::Center, false), D::Auto);
    }

    /// Layering: justified text stretches in every script (engine mechanism);
    /// Arabic keeps its RTL base direction. The old F1 anchors (Right for
    /// Arabic, Left for Latin) survive only as app-side policy, not here.
    #[test]
    fn justified_ar_to_right() {
        use bitras_core::scene::TextAlign as A;
        use bitras_core::scene::TextDirection as D;
        use iced_core::text::Alignment as IA;

        // Arabic content: justified + RTL base direction.
        let (align, dir) = to_text_params(IA::Justified, "مرحبا بالعالم");
        assert_eq!(align, A::Justified, "justified Arabic must stretch");
        assert_eq!(dir, D::Rtl, "Arabic content must get an RTL base direction");

        // Latin content: justified + Auto (unchanged direction).
        let (align, dir) = to_text_params(IA::Justified, "Hello world");
        assert_eq!(align, A::Justified);
        assert_eq!(dir, D::Auto);

        // Explicit Left-aligned Arabic: left anchor is honored, but the text
        // still gets an RTL base direction (Arabic reads RTL regardless).
        let (align, dir) = to_text_params(IA::Left, "مرحبا");
        assert_eq!(align, A::Left);
        assert_eq!(dir, D::Rtl);

        // Explicit Right-aligned Arabic: right anchor + RTL.
        let (align, dir) = to_text_params(IA::Right, "مرحبا");
        assert_eq!(align, A::Right);
        assert_eq!(dir, D::Rtl);

        // Mixed content with any Arabic char counts as RTL for anchoring.
        let (align, dir) = to_text_params(IA::Justified, "BITRAS مرحبا");
        assert_eq!(align, A::Justified);
        assert_eq!(dir, D::Rtl);
    }

    #[test]
    fn test_contains_rtl_script() {
        assert!(contains_rtl_script("مرحبا"));
        assert!(contains_rtl_script("שלום עולם"));
        assert!(contains_rtl_script("mixed مرحبا"));
        assert!(!contains_rtl_script(""));
        assert!(!contains_rtl_script("Hello world 123"));
        assert!(!contains_rtl_script("café déjà"));
    }
}
