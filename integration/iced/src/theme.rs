//! Semantic theme roles -- the iced integration's color coupling.
//!
//! Before this module the integration carried only color *primitives*
//! ([`Color`](bitras_core::color::Color), WCAG helpers): every app hardcoded its
//! own palette, so dark/light drifted per call site. Roles defined once
//! here (one value per [`ThemeMode`]) keep all consumers consistent, and
//! [`lighter`]/[`darker`] derive state variants instead of new literals
//! (plasma-keyboard `Qt.lighter/darker` pattern).
//!
//! [`palette`] keeps the values migrated verbatim from the first consumer
//! (a host app's widget tokens), so adopting it is pixel-identical and no
//! existing app drifts. [`accessible_palette`] is the opt-in variant for
//! consumers that want the reference's contrast rules on the latched ramp
//! (Raven `tools/theme_editor/main.c`: 3:1 accent on the window, 4.5:1
//! text on it). The glyph is derived by [`Palette::active_text`] instead
//! of stored, so custom palettes stay readable when the fill moves.

use bitras_core::color::Color;

/// Dark or light variant selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

/// Brand accent hue (purple). Alpha applied per use via [`accent`].
pub const ACCENT: (f32, f32, f32) = (0.545, 0.361, 0.965);

/// Accent wash at the given opacity.
#[inline]
pub fn accent(alpha: f32) -> Color {
    Color::rgba(ACCENT.0, ACCENT.1, ACCENT.2, alpha)
}

/// Semantic surface/text roles. All alphas are final (composited values
/// live at the call site where translucency over a surface is intended).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Panel/shell card background.
    pub shell_bg: Color,
    /// Shell edge (accent wash).
    pub shell_edge: Color,
    /// Shell drop shadow (accent wash).
    pub shell_shadow: Color,
    /// Title-bar wash.
    pub title_wash: Color,
    /// Title-bar text.
    pub title_text: Color,
    /// Title-button wash on hover.
    pub btn_wash_hover: Color,
    /// Title-button text, idle / hover.
    pub btn_text_idle: Color,
    pub btn_text_hover: Color,
    /// Key glyph text.
    pub key_text: Color,
    /// Latched-modifier (active) fill and edge.
    pub active_bg: Color,
    pub active_edge: Color,
    /// Long-press popup card fill and edge.
    pub card_bg: Color,
    pub card_edge: Color,
    /// Disabled key fill and glyph (solid pair; glass/gradient bespoke
    /// treatments stay with their styles until harmonized).
    pub disabled_bg: Color,
    pub disabled_text: Color,
}

fn rgb8(r: u8, g: u8, b: u8) -> Color {
    Color::rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
}

/// The palette for a theme mode. Values are the migrated consumer values
/// (see module docs): same numbers, single home.
pub fn palette(mode: ThemeMode) -> Palette {
    match mode {
        ThemeMode::Dark => Palette {
            shell_bg: Color::rgba(0.04, 0.04, 0.10, 1.0),
            shell_edge: accent(0.35),
            shell_shadow: accent(0.15),
            title_wash: accent(0.05),
            title_text: rgb8(226, 232, 240),
            btn_wash_hover: accent(0.15),
            btn_text_idle: rgb8(226, 232, 240),
            btn_text_hover: rgb8(192, 132, 252),
            key_text: rgb8(226, 232, 240),
            active_bg: rgb8(255, 200, 50),
            active_edge: rgb8(220, 170, 30),
            card_bg: rgb8(36, 36, 54),
            card_edge: accent(0.65),
            disabled_bg: rgb8(40, 40, 40),
            disabled_text: rgb8(90, 90, 90),
        },
        ThemeMode::Light => Palette {
            shell_bg: Color::rgba(0.96, 0.96, 0.98, 1.0),
            shell_edge: accent(0.20),
            shell_shadow: accent(0.08),
            title_wash: accent(0.03),
            title_text: rgb8(30, 30, 40),
            btn_wash_hover: accent(0.10),
            btn_text_idle: rgb8(50, 50, 60),
            btn_text_hover: rgb8(120, 60, 200),
            key_text: rgb8(30, 30, 40),
            active_bg: rgb8(230, 180, 40),
            active_edge: rgb8(190, 140, 20),
            card_bg: rgb8(255, 255, 255),
            card_edge: accent(0.45),
            disabled_bg: rgb8(220, 220, 220),
            disabled_text: rgb8(140, 140, 140),
        },
    }
}

impl Palette {
    /// Glyph for the latched-modifier fill: black or white, whichever
    /// gives the higher WCAG contrast on [`Self::active_bg`]. Derived
    /// rather than stored, so custom palettes stay readable when they
    /// move the fill; the key text is for the key face, not the accent.
    pub fn active_text(&self) -> Color {
        let black = Color::rgba(0.0, 0.0, 0.0, 1.0);
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        let black_ratio = bitras_core::wcag::contrast_ratio(black, self.active_bg);
        let white_ratio = bitras_core::wcag::contrast_ratio(white, self.active_bg);
        if black_ratio >= white_ratio {
            black
        } else {
            white
        }
    }
}

/// [`palette`] with the light latched-modifier ramp harmonized to the
/// reference's Check pairs (Raven `tools/theme_editor/main.c`): the fill
/// is 3:1 against the shell and the derived text 4.5:1 on it. The dark
/// ramp already passes. Opt-in: [`palette`] keeps the legacy values, so
/// existing apps do not change appearance.
pub fn accessible_palette(mode: ThemeMode) -> Palette {
    let mut p = palette(mode);
    if mode == ThemeMode::Light {
        // Raven's light Warning amber (0x9A6700): 4.43:1 on the shell and
        // 4.80:1 with the derived white glyph; the legacy gold is 1.77:1.
        p.active_bg = rgb8(154, 103, 0);
        p.active_edge = rgb8(110, 72, 0);
    }
    p
}

/// Mix toward `target` by `t` (clamped to [0, 1]). The single derivation
/// primitive: state variants come from here, not new literals.
pub fn mix_towards(c: Color, target: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::rgba(
        c.r + (target.r - c.r) * t,
        c.g + (target.g - c.g) * t,
        c.b + (target.b - c.b) * t,
        c.a,
    )
}

/// Lighten toward white by `t` (state hover sheen, pressed lift).
pub fn lighter(c: Color, t: f32) -> Color {
    mix_towards(c, Color::rgba(1.0, 1.0, 1.0, c.a), t)
}

/// Darken toward black by `t` (pressed depth, borders).
pub fn darker(c: Color, t: f32) -> Color {
    mix_towards(c, Color::rgba(0.0, 0.0, 0.0, c.a), t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitras_core::wcag::{contrast_ratio, AAA_NORMAL, AA_LARGE, AA_NORMAL};

    #[test]
    fn modes_differ_where_they_must() {
        let (d, l) = (palette(ThemeMode::Dark), palette(ThemeMode::Light));
        assert_ne!(d.shell_bg, l.shell_bg);
        assert_ne!(d.key_text, l.key_text);
        assert_eq!(accent(0.5).a, 0.5);
        // Alpha is the only accent degree of freedom.
        assert_eq!(
            (accent(0.2).r, accent(0.2).g, accent(0.2).b),
            (ACCENT.0, ACCENT.1, ACCENT.2)
        );
    }

    #[test]
    fn derivation_stays_in_gamut_and_orders() {
        let c = Color::rgba(0.4, 0.5, 0.6, 1.0);
        for t in [0.0, 0.25, 1.0, 1.5, -0.5] {
            for f in [lighter(c, t), darker(c, t)] {
                for v in [f.r, f.g, f.b, f.a] {
                    assert!((0.0..=1.0).contains(&v), "out of gamut: {f:?}");
                }
            }
        }
        assert!(bitras_core::wcag::luminance(lighter(c, 0.5)) > bitras_core::wcag::luminance(c));
        assert!(bitras_core::wcag::luminance(darker(c, 0.5)) < bitras_core::wcag::luminance(c));
    }

    #[test]
    fn key_text_reads_on_shell_both_modes() {
        // Body text must clear AAA comfortably.
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let p = palette(mode);
            assert!(
                contrast_ratio(p.key_text, p.shell_bg) >= AAA_NORMAL,
                "{mode:?} key text too weak"
            );
        }
    }

    #[test]
    fn default_palette_stays_pixel_identical() {
        // Existing apps pin this look: `palette` must not drift when the
        // opt-in accessible ramp changes.
        let dark = palette(ThemeMode::Dark);
        assert_eq!(dark.active_bg, rgb8(255, 200, 50));
        assert_eq!(dark.active_edge, rgb8(220, 170, 30));
        let light = palette(ThemeMode::Light);
        assert_eq!(light.active_bg, rgb8(230, 180, 40));
        assert_eq!(light.active_edge, rgb8(190, 140, 20));
    }

    #[test]
    fn active_text_reads_on_both_ramps() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for p in [palette(mode), accessible_palette(mode)] {
                let text = contrast_ratio(p.active_text(), p.active_bg);
                assert!(
                    text >= AA_NORMAL,
                    "{mode:?} derived active text: {text:.2}:1"
                );
            }
        }
    }

    #[test]
    fn accessible_active_state_stays_visible() {
        // Raven's Check pairs: "The accent on the window" is 3:1 and
        // "Text on the accent" is 4.5:1 (tools/theme_editor/main.c
        // g_pairs). The opt-in ramp must satisfy both; the edge also
        // marks the key boundary.
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let p = accessible_palette(mode);
            let fill = contrast_ratio(p.active_bg, p.shell_bg);
            assert!(
                fill >= AA_LARGE,
                "{mode:?} active fill on shell: {fill:.2}:1"
            );
            let text = contrast_ratio(p.active_text(), p.active_bg);
            assert!(
                text >= AA_NORMAL,
                "{mode:?} active text on fill: {text:.2}:1"
            );
            let edge = contrast_ratio(p.active_edge, p.shell_bg);
            assert!(
                edge >= AA_LARGE,
                "{mode:?} active edge on shell: {edge:.2}:1"
            );
        }
        // The dark ramp already passes: opting in changes nothing there.
        assert_eq!(
            accessible_palette(ThemeMode::Dark),
            palette(ThemeMode::Dark)
        );
    }
}
