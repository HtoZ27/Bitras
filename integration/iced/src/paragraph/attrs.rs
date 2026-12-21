//! iced<->cosmic attribute mapping for paragraphs (facade leaf of `paragraph`).
//!
//! Pure translators: iced font descriptions become cosmic `Attrs`.
//! No shaping, no buffers, no shared state.

use cosmic_text::{Attrs, Family, Style, Weight};
use iced_core::Font;

fn font_weight_to_u16(w: iced_core::font::Weight) -> u16 {
    match w {
        iced_core::font::Weight::Thin => 100,
        iced_core::font::Weight::ExtraLight => 200,
        iced_core::font::Weight::Light => 300,
        iced_core::font::Weight::Normal => 400,
        iced_core::font::Weight::Medium => 500,
        iced_core::font::Weight::Semibold => 600,
        iced_core::font::Weight::Bold => 700,
        iced_core::font::Weight::ExtraBold => 800,
        iced_core::font::Weight::Black => 900,
    }
}

fn font_stretch_to_cosmic(stretch: iced_core::font::Stretch) -> cosmic_text::Stretch {
    match stretch {
        iced_core::font::Stretch::UltraCondensed => cosmic_text::Stretch::UltraCondensed,
        iced_core::font::Stretch::ExtraCondensed => cosmic_text::Stretch::ExtraCondensed,
        iced_core::font::Stretch::Condensed => cosmic_text::Stretch::Condensed,
        iced_core::font::Stretch::SemiCondensed => cosmic_text::Stretch::SemiCondensed,
        iced_core::font::Stretch::Normal => cosmic_text::Stretch::Normal,
        iced_core::font::Stretch::SemiExpanded => cosmic_text::Stretch::SemiExpanded,
        iced_core::font::Stretch::Expanded => cosmic_text::Stretch::Expanded,
        iced_core::font::Stretch::ExtraExpanded => cosmic_text::Stretch::ExtraExpanded,
        iced_core::font::Stretch::UltraExpanded => cosmic_text::Stretch::UltraExpanded,
    }
}

pub(crate) fn attrs_for(font: Font) -> Attrs<'static> {
    let mut a = Attrs::new();
    a = a.family(match font.family {
        iced_core::font::Family::Name(n) => Family::Name(n),
        iced_core::font::Family::Serif => Family::Serif,
        iced_core::font::Family::SansSerif => Family::SansSerif,
        iced_core::font::Family::Cursive => Family::Cursive,
        iced_core::font::Family::Fantasy => Family::Fantasy,
        iced_core::font::Family::Monospace => Family::Monospace,
    });
    a = a.weight(Weight(font_weight_to_u16(font.weight)));
    a = a.stretch(font_stretch_to_cosmic(font.stretch));
    a = a.style(match font.style {
        iced_core::font::Style::Italic => Style::Italic,
        iced_core::font::Style::Oblique => Style::Oblique,
        iced_core::font::Style::Normal => Style::Normal,
    });
    a
}

/// iced RGBA float color -> cosmic-text byte color (round-half-up, same
/// convention as the engine's `Color::to_rgba8`).
pub(crate) fn cosmic_color(c: iced_core::Color) -> cosmic_text::Color {
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    cosmic_text::Color::rgba(to8(c.r), to8(c.g), to8(c.b), to8(c.a))
}

/// F-009: attributes for one rich span -- font + the full iced `Span`
/// property set. `index` becomes cosmic `metadata` (hit_span/span_bounds
/// used to see `0` for every span because this was never set).
pub(crate) fn attrs_for_span(
    span: &crate::conversions::RichSpan,
    index: usize,
    default_size: f32,
    default_line_height: f32,
) -> Attrs<'static> {
    let mut a = attrs_for(span.font).metadata(index);
    if let Some(c) = span.color {
        a.color_opt = Some(cosmic_color(c));
    }
    if span.size.is_some() || span.line_height.is_some() {
        let size = span.size.map(|p| p.0).unwrap_or(default_size).max(1.0);
        let lh = span
            .line_height
            .map(|lh| crate::conversions::line_height_to_px(lh, size))
            .unwrap_or(default_line_height);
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
