/// Single-line truncation mode when shaped text exceeds the layout
/// width (F-056, audit #6; CSS `text-overflow` / pango ellipsize).
/// Only the first line survives; the ellipsis glyph is shaped from
/// the run's base font.
///
/// Canonical definition lives here in the leaf types crate so
/// `bitras-core` (scene/`RenderCommand`) and `bitras-fonts`
/// (`ellipsize_line`) share one type instead of two mirrored enums
/// kept in sync by a conversion at every backend call site. Both
/// crates re-export it at their historical paths
/// (`bitras_core::scene::EllipsizeMode`, `bitras_fonts::EllipsizeMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum EllipsizeMode {
    /// No truncation (overflow paints past the rect).
    #[default]
    Off,
    /// Keep the tail: `...tail`.
    Start,
    /// Keep both ends: `head...tail`.
    Middle,
    /// Keep the head: `head...`.
    End,
}
