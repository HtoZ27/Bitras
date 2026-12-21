//! Window-corner rendering mode (zero-dep, std-only).
//!
//! Two environments exist in the wild:
//!
//! * **Compositor-rounded** (Wayland compositors, cosmic-comp with the
//!   corner-radius protocol): per-pixel alpha just works -- the compositor
//!   clips, shadows and outlines the surface itself. Transparent corner
//!   cutouts are correct there.
//! * **Client-rounded** (plain X11 stacks like XFCE without corner clipping):
//!   nothing rounds the surface for you. Transparent cutouts either show raw
//!   desktop (gaps at a docked edge) or turn black where no compositor runs
//!   (the classic picom/Onboard 24-bit failure). The robust answer is an
//!   **opaque frame**: the app paints its window background fully opaque so
//!   cutouts blend into the shell instead of leaking through.
//!
//! Contract (for every consumer, enforced by `corner_mode()`):
//!
//! * `Transparent` -> keep doing what you do; alpha cutouts are honored.
//! * `OpaqueFrame` -> the app MUST supply an opaque window background
//!   (ideally its shell color); the engine guarantees nothing about
//!   transparent pixels there.
//!
//! Selection is environment sniffing only -- no window-system calls, no new
//! dependencies -- plus an explicit override for power users and tests:
//! `BITRAS_CORNER_MODE=transparent|opaque|auto` (default `auto`).

/// How window corners must be rendered on this host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CornerMode {
    /// Per-pixel alpha cutouts are honored by the environment.
    Transparent,
    /// No corner clipping exists: paint the window background fully opaque.
    OpaqueFrame,
}

/// Resolve the mode from explicit inputs (pure -- unit-testable).
///
/// * `override_value`: contents of `BITRAS_CORNER_MODE` (`None` = unset).
/// * `wayland`: a Wayland session is active (`WAYLAND_DISPLAY` set).
/// * `x11`: an X11 session is active (`DISPLAY` set, no Wayland).
pub fn resolve_corner_mode(override_value: Option<&str>, wayland: bool, x11: bool) -> CornerMode {
    if let Some(v) = override_value {
        match v.trim().to_ascii_lowercase().as_str() {
            "transparent" => return CornerMode::Transparent,
            "opaque" | "opaque_frame" | "opaque-frame" => return CornerMode::OpaqueFrame,
            // Unknown values fall through to auto (never fail closed-open).
            _ => {}
        }
    }
    if wayland {
        // Wayland always composites: alpha cutouts are honored.
        CornerMode::Transparent
    } else if x11 {
        // Plain X11 never clips client corners: opaque frame, works with
        // AND without a running compositor (no black-corner failure mode).
        CornerMode::OpaqueFrame
    } else {
        // Headless/tests/unknown: preserve historical behavior exactly.
        CornerMode::Transparent
    }
}

/// Detect the corner mode for this host (reads process environment once per
/// call -- callers are expected to cache it; it never changes at runtime).
pub fn corner_mode() -> CornerMode {
    let override_value = std::env::var("BITRAS_CORNER_MODE").ok();
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let x11 = !wayland && std::env::var_os("DISPLAY").is_some();
    resolve_corner_mode(override_value.as_deref(), wayland, x11)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn override_transparent_wins_everywhere() {
        assert_eq!(
            resolve_corner_mode(Some("transparent"), false, true),
            CornerMode::Transparent
        );
        assert_eq!(
            resolve_corner_mode(Some("transparent"), true, false),
            CornerMode::Transparent
        );
    }

    #[test]
    fn override_opaque_wins_everywhere() {
        for v in ["opaque", "opaque_frame", "opaque-frame", " OPAQUE "] {
            assert_eq!(
                resolve_corner_mode(Some(v), true, false),
                CornerMode::OpaqueFrame,
                "override {v:?}"
            );
        }
    }

    #[test]
    fn unknown_override_falls_back_to_auto() {
        assert_eq!(
            resolve_corner_mode(Some("banana"), true, false),
            CornerMode::Transparent
        );
        assert_eq!(
            resolve_corner_mode(Some("banana"), false, true),
            CornerMode::OpaqueFrame
        );
    }

    #[test]
    fn auto_wayland_is_transparent() {
        assert_eq!(
            resolve_corner_mode(None, true, false),
            CornerMode::Transparent
        );
        // Wayland wins when both hints are set (XWayland hosts).
        assert_eq!(
            resolve_corner_mode(None, true, true),
            CornerMode::Transparent
        );
    }

    #[test]
    fn auto_x11_is_opaque_frame() {
        assert_eq!(
            resolve_corner_mode(None, false, true),
            CornerMode::OpaqueFrame
        );
    }

    #[test]
    fn auto_headless_preserves_history() {
        assert_eq!(
            resolve_corner_mode(None, false, false),
            CornerMode::Transparent
        );
    }
}
