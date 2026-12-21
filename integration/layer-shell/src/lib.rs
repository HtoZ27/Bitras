//! Wayland layer-shell dock configuration + surface lifecycle
//! helper for bitras (F-233, eval 14-7).
//!
//! [`DockConfig`] carries the dock's static configuration (edge,
//! exclusive zone, size); [`Dock`] owns the live
//! `zwlr_layer_surface_v1` through smithay-client-toolkit: creation
//! applies anchor/exclusive-zone/size/keyboard-interactivity, and
//! the configure/closed hooks below plug into the host's
//! `LayerShellHandler` implementation:
//!
//! ```ignore
//! impl LayerShellHandler for AppState {
//!     fn closed(&mut self, _c: &Connection, _qh: &QueueHandle<Self>, _l: &LayerSurface) {
//!         self.dock.on_closed();
//!     }
//!     fn configure(&mut self, _c: &Connection, _qh: &QueueHandle<Self>,
//!                  layer: &LayerSurface, cfg: LayerSurfaceConfigure, _serial: u32) {
//!         let (w, h) = self.dock.on_configure(cfg.new_size);
//!         layer.set_size(w, h);
//!         // allocate/commit a buffer of (w, h) here (host owns buffers)
//!     }
//! }
//! ```
//!
//! smithay-client-toolkit acknowledges configure events before
//! invoking the handler. Buffer allocation/commit stays with the
//! host (the iced compositor owns its softbuffer/GBM surfaces).
//!
//! This crate is a **host-wired library**, not a standalone
//! shell: the host's event loop owns the Wayland connection and
//! dispatch, and calls the `Dock` hooks from its
//! `LayerShellHandler` implementation (see the example above).

pub mod policy;

use smithay_client_toolkit::compositor::Surface;
use smithay_client_toolkit::reexports::client::protocol::wl_output::WlOutput;
use smithay_client_toolkit::reexports::client::{Dispatch, QueueHandle};
use smithay_client_toolkit::shell::wlr_layer::{
    KeyboardInteractivity, Layer, LayerShell, LayerSurface,
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1;

pub enum Edge {
    Top,
    Bottom,
}

pub struct DockConfig {
    pub edge: Edge,
    pub exclusive_zone: i32,
    pub width: u32,
    pub height: u32,
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            edge: Edge::Bottom,
            exclusive_zone: 320,
            width: 480,
            height: 320,
        }
    }
}

/// Documented safe ceiling for a compositor-suggested configure size.
/// Anything larger (or a total area above [`MAX_SUGGESTED_PIXELS`]) is
/// scaled down proportionally before the host allocates a buffer.
pub const MAX_SUGGESTED_DIM: u32 = 16_384;
/// Boundary for the acknowledged buffer surface from a configure event
/// (48 MiPixels = 192 MiB RGBA, matching the image-store pixel cap).
pub const MAX_SUGGESTED_PIXELS: u64 = 48 * 1024 * 1024;

impl DockConfig {
    pub fn anchor(&self) -> smithay_client_toolkit::shell::wlr_layer::Anchor {
        use smithay_client_toolkit::shell::wlr_layer::Anchor;
        match self.edge {
            Edge::Top => Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
            Edge::Bottom => Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        }
    }

    /// Protocol layer for this edge (Top edge docks on the Top layer).
    pub fn layer(&self) -> Layer {
        match self.edge {
            Edge::Top => Layer::Top,
            Edge::Bottom => Layer::Bottom,
        }
    }

    /// Buffer size to allocate for a configure event: the
    /// compositor-suggested size, falling back to the configured
    /// size per-axis when the suggestion is 0 ("any size").
    ///
    /// Untrusted compositor suggestions are clamped per-axis to
    /// [`MAX_SUGGESTED_DIM`] and proportionally scaled down so the total
    /// area never exceeds [`MAX_SUGGESTED_PIXELS`], preventing an
    /// oversized configure from forcing an OOM buffer allocation.
    pub fn suggested_size(&self, new_size: (u32, u32)) -> (u32, u32) {
        let w = if new_size.0 == 0 {
            self.width
        } else {
            new_size.0
        }
        .clamp(1, MAX_SUGGESTED_DIM);
        let h = if new_size.1 == 0 {
            self.height
        } else {
            new_size.1
        }
        .clamp(1, MAX_SUGGESTED_DIM);
        let area = u64::from(w) * u64::from(h);
        if area <= MAX_SUGGESTED_PIXELS {
            return (w, h);
        }
        let scale = (MAX_SUGGESTED_PIXELS as f64 / area as f64).sqrt();
        let mut cw = ((f64::from(w) * scale).floor() as u32).clamp(1, MAX_SUGGESTED_DIM);
        let mut ch = ((f64::from(h) * scale).floor() as u32).clamp(1, MAX_SUGGESTED_DIM);
        // Guard against floating-point rounding pushing the area back over
        // the cap.
        while u64::from(cw) * u64::from(ch) > MAX_SUGGESTED_PIXELS {
            if cw >= ch && cw > 1 {
                cw -= 1;
            } else if ch > 1 {
                ch -= 1;
            } else {
                break;
            }
        }
        (cw, ch)
    }

    pub fn valid(&self) -> bool {
        self.exclusive_zone >= 0 && self.width > 0 && self.height > 0
    }
}

/// Live dock surface: creation + configure/closed bookkeeping for
/// one [`DockConfig`]. The host drives it from its event loop and
/// `LayerShellHandler` impl (see crate docs); buffer allocation
/// and commit stay host-side.
pub struct Dock {
    config: DockConfig,
    surface: Option<LayerSurface>,
    closed: bool,
}

impl Dock {
    pub fn new(config: DockConfig) -> Self {
        Self {
            config,
            surface: None,
            closed: false,
        }
    }

    pub fn config(&self) -> &DockConfig {
        &self.config
    }

    pub fn surface(&self) -> Option<&LayerSurface> {
        self.surface.as_ref()
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Create the layer surface on `wl_surface` and apply the dock
    /// configuration (anchor, exclusive zone, size, on-demand
    /// keyboard interactivity -- a keyboard dock must take focus on
    /// demand without becoming the default keyboard target).
    /// Panics-free: callers must have validated `config.valid()`
    /// and own a live `LayerShell` binding.
    pub fn create<S>(
        &mut self,
        shell: &LayerShell,
        qh: &QueueHandle<S>,
        surface: impl Into<Surface>,
        output: Option<&WlOutput>,
    ) -> &LayerSurface
    where
        S: Dispatch<ZwlrLayerSurfaceV1, smithay_client_toolkit::shell::wlr_layer::LayerSurfaceData>
            + 'static,
    {
        let layer = shell.create_layer_surface(
            qh,
            surface,
            self.config.layer(),
            Some("bitras-dock"),
            output,
        );
        layer.set_anchor(self.config.anchor());
        layer.set_exclusive_zone(self.config.exclusive_zone);
        layer.set_size(self.config.width, self.config.height);
        layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        self.surface = Some(layer);
        self.closed = false;
        self.surface.as_ref().expect("just stored")
    }

    /// Configure hook (call from `LayerShellHandler::configure`
    /// after ack -- sctk acks before invoking the handler, passing
    /// `configure.new_size`): returns the buffer size the host
    /// should allocate and commit.
    pub fn on_configure(&self, new_size: (u32, u32)) -> (u32, u32) {
        self.config.suggested_size(new_size)
    }

    /// Closed hook (call from `LayerShellHandler::closed`): the
    /// compositor tore the surface down; drop our handle so the
    /// protocol object destroys in order (role before surface).
    pub fn on_closed(&mut self) {
        self.closed = true;
        self.surface = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay_client_toolkit::shell::wlr_layer::Anchor;

    #[test]
    fn default_docks_bottom_with_zone() {
        let cfg = DockConfig::default();
        assert!(cfg.anchor().contains(Anchor::BOTTOM));
        assert!(!cfg.anchor().contains(Anchor::TOP));
        assert_eq!(cfg.exclusive_zone, 320);
        assert!(cfg.valid());
    }

    #[test]
    fn top_edge_anchors_top() {
        let cfg = DockConfig {
            edge: Edge::Top,
            ..Default::default()
        };
        assert!(cfg.anchor().contains(Anchor::TOP));
        assert!(!cfg.anchor().contains(Anchor::BOTTOM));
    }

    #[test]
    fn invalid_rejects_negative_zone_and_zero_size() {
        let neg = DockConfig {
            exclusive_zone: -1,
            ..Default::default()
        };
        assert!(!neg.valid());
        let zero = DockConfig {
            width: 0,
            ..Default::default()
        };
        assert!(!zero.valid());
    }

    #[test]
    fn layer_matches_edge() {
        assert_eq!(
            DockConfig {
                edge: Edge::Top,
                ..Default::default()
            }
            .layer(),
            Layer::Top
        );
        assert_eq!(DockConfig::default().layer(), Layer::Bottom);
    }

    #[test]
    fn suggested_size_falls_back_per_axis() {
        let cfg = DockConfig::default();
        assert_eq!(cfg.suggested_size((0, 0)), (480, 320));
        assert_eq!(cfg.suggested_size((800, 0)), (800, 320));
        assert_eq!(cfg.suggested_size((0, 200)), (480, 200));
        assert_eq!(cfg.suggested_size((1024, 768)), (1024, 768));
    }

    #[test]
    fn suggested_size_clamps_hostile_compositor_configures() {
        let cfg = DockConfig::default();
        let (w, h) = cfg.suggested_size((u32::MAX, u32::MAX));
        assert!(w >= 1 && h >= 1);
        assert!(w <= MAX_SUGGESTED_DIM && h <= MAX_SUGGESTED_DIM);
        assert!(u64::from(w) * u64::from(h) <= MAX_SUGGESTED_PIXELS);
        // Per-axis cap applies before area math.
        assert_eq!(cfg.suggested_size((100_000, 100)), (MAX_SUGGESTED_DIM, 100));
        // A huge square is scaled down proportionally and stays within cap.
        let (w, h) = cfg.suggested_size((MAX_SUGGESTED_DIM, MAX_SUGGESTED_DIM));
        assert_eq!(w, h);
        assert!(u64::from(w) * u64::from(h) <= MAX_SUGGESTED_PIXELS);
        assert!(w > 1000, "should remain usefully large, got {w}");
    }

    #[test]
    fn dock_lifecycle_bookkeeping_without_surface() {
        let mut dock = Dock::new(DockConfig::default());
        assert!(dock.surface().is_none());
        assert!(!dock.is_closed());
        dock.on_closed();
        assert!(dock.is_closed());
        assert_eq!(dock.on_configure((0, 240)), (480, 240));
    }
}
