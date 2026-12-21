/// Load application font data into the ONE process-wide font system (the box):
/// the shared measurement font system (iced paragraph layout) and EVERY backend
/// `FontSystem` (software/opengl/vulkan) resolve through the same database.
///
/// The on-screen keyboard registers `Noto Naskh Arabic` (U+FEA0 block, RTL
/// Arabic with shaping) as a fallback font via this path. Arabic shaping and
/// bidi ordering are handled by cosmic-text 0.19 -- no separate `harfbuzz`
/// dependency is needed. Loaded font data lives in the font database for the
/// application lifetime (~a few hundred KB per face; not per-frame).
///
/// Refused payloads return the explicit [`bitras_fonts::FontLoadError`]
/// (per-font / total / entry budget); see `bitras_fonts::FontBudget`.
pub fn load_font_data(data: &'static [u8]) -> Result<(), bitras_fonts::FontLoadError> {
    bitras_fonts::load_font_data(data.to_vec())
}

/// Boot-time warm-up of the shared font box.
///
/// The box's one-time init (persistent-index load + the historical system
/// scan, D-016) is the single largest cost of the first compositor creation
/// (~180-410ms measured, cold or warm). Call this on a helper thread AFTER
/// the application fonts were pushed through [`load_font_data`]: the init
/// drains the deferred queue, and the first window then finds the box
/// already live. Safe to call any number of times; only the first pays.
pub fn prewarm() {
    let _ = bitras_fonts::font_system();
}
