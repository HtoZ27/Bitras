//! tiny-skia conversion helpers (split from `lib.rs`,
//! WP-19 pure move).

use super::*;

/// Build a tiny-skia stroke from the bitras stroke style.
///
/// The dash pattern is already validated by [`bitras_core::geometry::DashPattern`]
/// (even, non-negative, finite segments; positive period), so
/// `StrokeDash::new` is expected to succeed; an invalid pattern degrades to
/// a solid stroke instead of failing the frame.
/// F-033: map the core blend mode onto tiny-skia's (all modes native).
pub(crate) fn sk_blend_mode(m: bitras_core::scene::BlendMode) -> sk::BlendMode {
    use bitras_core::scene::BlendMode as B;
    match m {
        B::SourceOver => sk::BlendMode::SourceOver,
        B::Src => sk::BlendMode::Source,
        B::Dst => sk::BlendMode::Destination,
        B::SrcIn => sk::BlendMode::SourceIn,
        B::DstIn => sk::BlendMode::DestinationIn,
        B::SrcOut => sk::BlendMode::SourceOut,
        B::DstOut => sk::BlendMode::DestinationOut,
        B::SrcAtop => sk::BlendMode::SourceAtop,
        B::DstAtop => sk::BlendMode::DestinationAtop,
        B::Xor => sk::BlendMode::Xor,
        B::Plus => sk::BlendMode::Plus,
        B::Multiply => sk::BlendMode::Multiply,
        B::Screen => sk::BlendMode::Screen,
        B::Overlay => sk::BlendMode::Overlay,
        B::Darken => sk::BlendMode::Darken,
        B::Lighten => sk::BlendMode::Lighten,
        B::ColorDodge => sk::BlendMode::ColorDodge,
        B::ColorBurn => sk::BlendMode::ColorBurn,
        B::HardLight => sk::BlendMode::HardLight,
        B::SoftLight => sk::BlendMode::SoftLight,
        B::Difference => sk::BlendMode::Difference,
        B::Exclusion => sk::BlendMode::Exclusion,
        B::Hue => sk::BlendMode::Hue,
        B::Saturation => sk::BlendMode::Saturation,
        B::Color => sk::BlendMode::Color,
        B::Luminosity => sk::BlendMode::Luminosity,
        // F-078: arithmetic has no tiny-skia equivalent; pop_layer
        // intercepts it before this mapping is consulted.
        B::Arithmetic { .. } => sk::BlendMode::SourceOver,
    }
}

pub(crate) fn sk_stroke(
    width: f32,
    cap: bitras_core::geometry::StrokeCap,
    join: bitras_core::geometry::StrokeJoin,
    miter_limit: f32,
    dash: Option<&bitras_core::geometry::DashPattern>,
) -> sk::Stroke {
    use bitras_core::geometry::{StrokeCap, StrokeJoin};
    sk::Stroke {
        width,
        miter_limit,
        line_cap: match cap {
            StrokeCap::Butt => sk::LineCap::Butt,
            StrokeCap::Round => sk::LineCap::Round,
            StrokeCap::Square => sk::LineCap::Square,
        },
        line_join: match join {
            StrokeJoin::Miter => sk::LineJoin::Miter,
            StrokeJoin::Round => sk::LineJoin::Round,
            StrokeJoin::Bevel => sk::LineJoin::Bevel,
        },
        dash: dash.and_then(|d| sk::StrokeDash::new(d.segments().to_vec(), d.offset())),
    }
}

/// Software rasterization backend using tiny-skia.
///
/// Owns a pixmap, font system, glyph cache, and per-frame timing accumulators.
/// The font system is the shared process-wide box: D-016's cached system-font
/// index + historical explicit scan + deferred drain now live in
/// `bitras_fonts` (single DB for every backend and the iced measurement
/// path).
pub fn shared_font_system() -> &'static Mutex<FontSystem> {
    bitras_fonts::font_system()
}
