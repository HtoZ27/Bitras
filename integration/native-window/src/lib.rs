//! Native window policy for bitras widget surfaces.
//!
//! `bitras-core` computes where a widget tree accepts input and which stacking,
//! reserve and focus rules a panel wants. This crate turns those pure values
//! into native window calls. The X11 backend is behind the `x11` feature so
//! pure consumers (and the core crate) stay free of an X11 client.
//!
//! X11 is the first concrete backend because it exposes both halves directly:
//! `ShapeInput` for per-widget click-through and EWMH for stacking, struts and
//! focus hints. Wayland's `wl_surface.set_input_region` and layer-shell are the
//! same contract but live behind a different backend; they are intentionally
//! not emulated here.

use std::fmt;
use std::sync::{Arc, Mutex};

use bitras_core::geometry::Rect;
use bitras_core::widget::{PointerPolicy, Reserve, Stacking, WidgetWindowPolicy};

/// Latest laid-out hit region of a widget surface, in logical window pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct InputRegion {
    /// Logical surface width.
    pub width: f32,
    /// Logical surface height.
    pub height: f32,
    /// Window-local rectangles that accept pointer input.
    pub rects: Vec<Rect>,
}

impl InputRegion {
    pub fn new(width: f32, height: f32, rects: Vec<Rect>) -> Self {
        Self {
            width: width.max(0.0),
            height: height.max(0.0),
            rects,
        }
    }

    /// Empty region: the whole surface is click-through.
    pub fn empty(width: f32, height: f32) -> Self {
        Self::new(width, height, Vec::new())
    }
}

/// Shared slot a widget surface publishes its hit region into.
///
/// `WidgetView` writes it after every layout; a host reads it when it applies
/// the native window policy. This keeps native window code out of the iced
/// widget tree and out of the renderer.
#[derive(Clone, Default)]
pub struct InputRegionSink(Arc<Mutex<Option<InputRegion>>>);

impl InputRegionSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, region: InputRegion) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(region);
    }

    pub fn get(&self) -> Option<InputRegion> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl fmt::Debug for InputRegionSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("InputRegionSink").field(&self.get()).finish()
    }
}

/// A physical rectangle, in surface pixels, ready for `ShapeInput`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
}

/// Result of applying a policy to a real window.
#[derive(Clone, Debug, PartialEq)]
pub struct ApplyReport {
    pub backend: &'static str,
    /// Number of input rectangles installed, expressed in `input_space`.
    pub input_rects: usize,
    /// Scale used for X11 physical conversion; Wayland echoes the host scale
    /// for diagnostics because `set_input_region` is scale-free.
    pub scale: f32,
    /// EWMH states requested, by short name.
    pub states: Vec<&'static str>,
    /// EWMH window type requested.
    pub window_type: &'static str,
    /// `_NET_WM_STRUT_PARTIAL` payload when the policy reserves an edge.
    pub strut: Option<[u32; 12]>,
    /// Space the input rectangles were expressed in: `"physical"` for X11,
    /// `"surface-local"` for Wayland (`wl_surface.set_input_region`).
    pub input_space: &'static str,
    /// Policy pieces this backend cannot express on this platform. The input
    /// region is still installed; callers can log the remainder.
    pub limitations: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeWindowError {
    /// This window handle platform has no backend in the current build.
    Unsupported(&'static str),
    /// The window handle could not be read.
    Handle(String),
    /// The X11 request failed.
    X11(String),
    /// The Wayland request failed.
    Wayland(String),
}

impl fmt::Display for NativeWindowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(what) => write!(f, "unsupported window backend: {what}"),
            Self::Handle(message) => write!(f, "window handle error: {message}"),
            Self::X11(message) => write!(f, "X11 error: {message}"),
            Self::Wayland(message) => write!(f, "Wayland error: {message}"),
        }
    }
}

impl std::error::Error for NativeWindowError {}

/// Sanitize a host scale factor. Non-finite and non-positive values fall back
/// to 1.0 so a broken monitor report cannot wipe the input shape.
pub fn sanitize_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(0.01, 64.0)
    } else {
        1.0
    }
}

/// Rectangles that accept input after the pointer policy is applied.
///
/// `Full` replaces the widget holes with the whole surface, `None` clears it,
/// and `Widgets` keeps the merged hit rectangles clipped to the surface.
pub fn effective_region(policy: &WidgetWindowPolicy, region: &InputRegion) -> Vec<Rect> {
    let bounds = Rect::new(0.0, 0.0, region.width, region.height);
    match policy.pointer {
        PointerPolicy::Full => vec![bounds],
        PointerPolicy::None => Vec::new(),
        PointerPolicy::Widgets => region
            .rects
            .iter()
            .filter_map(|rect| rect.intersect(bounds))
            .collect(),
    }
}

/// Convert logical rectangles to integer surface pixels.
///
/// Edges are rounded outward (`floor` start, `ceil` end) so sub-pixel widget
/// borders keep their full hit target. Rectangles are clipped to the surface
/// and to the X11 `i16`/`u16` coordinate limits.
pub fn physical_rects(region: &InputRegion, rects: &[Rect], scale: f32) -> Vec<PixelRect> {
    let scale = sanitize_scale(scale);
    let max = i16::MAX as f32;
    let surface_w = (region.width * scale).min(max).max(0.0);
    let surface_h = (region.height * scale).min(max).max(0.0);
    let mut out = Vec::with_capacity(rects.len());
    for rect in rects {
        if !rect.width.is_finite()
            || !rect.height.is_finite()
            || !rect.x.is_finite()
            || !rect.y.is_finite()
        {
            continue;
        }
        let x0 = (rect.x * scale).floor().clamp(0.0, surface_w);
        let y0 = (rect.y * scale).floor().clamp(0.0, surface_h);
        let x1 = ((rect.x + rect.width) * scale).ceil().clamp(0.0, surface_w);
        let y1 = ((rect.y + rect.height) * scale)
            .ceil()
            .clamp(0.0, surface_h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        out.push(PixelRect {
            x: x0 as i16,
            y: y0 as i16,
            width: (x1 - x0) as u16,
            height: (y1 - y0) as u16,
        });
    }
    out
}

/// Integer surface-local rectangle for Wayland `wl_region`.
///
/// Wayland accepts signed i32 coordinates, unlike the X11 `ShapeInput`
/// `i16`/`u16` `PixelRect`; keep a separate type so large logical
/// surfaces are not clipped to `i16::MAX`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Convert logical input rectangles to Wayland surface-local integer
/// rectangles (outward floor/ceil, clipped to the logical surface).
///
/// Uses the full i32 protocol range instead of the X11 i16 cap in
/// [`physical_rects`].
pub fn wayland_rects(region: &InputRegion, rects: &[Rect]) -> Vec<SurfaceRect> {
    let max = i32::MAX as f32;
    let surface_w = if region.width.is_finite() {
        region.width.max(0.0).min(max)
    } else {
        0.0
    };
    let surface_h = if region.height.is_finite() {
        region.height.max(0.0).min(max)
    } else {
        0.0
    };
    let mut out = Vec::with_capacity(rects.len());
    for rect in rects {
        if !rect.width.is_finite()
            || !rect.height.is_finite()
            || !rect.x.is_finite()
            || !rect.y.is_finite()
        {
            continue;
        }
        let x0 = rect.x.floor().clamp(0.0, surface_w);
        let y0 = rect.y.floor().clamp(0.0, surface_h);
        let x1 = (rect.x + rect.width).ceil().clamp(0.0, surface_w);
        let y1 = (rect.y + rect.height).ceil().clamp(0.0, surface_h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        out.push(SurfaceRect {
            x: x0 as i32,
            y: y0 as i32,
            width: (x1 - x0) as i32,
            height: (y1 - y0) as i32,
        });
    }
    out
}

/// EWMH states owned by this integration and the action for each
/// (1 = add, 0 = remove). States not requested by the policy must be
/// explicitly removed when re-applying a policy, otherwise stale
/// sticky/skip-taskbar/above hints persist on the window.
pub fn managed_state_actions(states: &[&str]) -> Vec<(&'static str, u32)> {
    const MANAGED: [&str; 5] = ["above", "below", "sticky", "skip_taskbar", "skip_pager"];
    MANAGED
        .iter()
        .map(|name| (*name, u32::from(states.contains(name))))
        .collect()
}

/// EWMH state names a policy asks for.
pub fn planned_states(policy: &WidgetWindowPolicy) -> Vec<&'static str> {
    let mut states = Vec::new();
    match policy.stacking {
        Stacking::Top | Stacking::Overlay => states.push("above"),
        Stacking::Bottom | Stacking::Background => states.push("below"),
    }
    if policy.sticky {
        states.push("sticky");
    }
    if policy.skip_taskbar {
        states.push("skip_taskbar");
        states.push("skip_pager");
    }
    states
}

/// EWMH window type for a policy. Reserving panels and ignored windows are
/// docks; everything else stays a normal application window.
pub fn planned_window_type(policy: &WidgetWindowPolicy) -> &'static str {
    if policy.reserve.is_some() || policy.wm_ignore {
        "dock"
    } else {
        "normal"
    }
}

/// `_NET_WM_STRUT_PARTIAL` for a place on screen.
///
/// X11 struts are relative to the whole screen. On multi-monitor desktops this
/// cannot express "reserve on monitor 2 only" -- that is one of the concrete
/// reasons layer-shell exists on Wayland. The partial start/end fields at least
/// keep the reservation to this window's edge span.
pub fn planned_strut(
    reserve: Option<Reserve>,
    window_x: i32,
    window_y: i32,
    window_width: u32,
    window_height: u32,
    scale: f32,
) -> Option<[u32; 12]> {
    let reserve = reserve?;
    let thickness = (reserve.thickness.max(0.0) * sanitize_scale(scale)).round() as u32;
    if thickness == 0 {
        return None;
    }
    let x0 = window_x.max(0) as u32;
    let y0 = window_y.max(0) as u32;
    let x1 = x0.saturating_add(window_width.saturating_sub(1));
    let y1 = y0.saturating_add(window_height.saturating_sub(1));
    let mut strut = [0u32; 12];
    match reserve.edge {
        bitras_core::widget::Edge::Top => {
            strut[2] = thickness;
            strut[8] = x0;
            strut[9] = x1;
        }
        bitras_core::widget::Edge::Bottom => {
            strut[3] = thickness;
            strut[10] = x0;
            strut[11] = x1;
        }
        bitras_core::widget::Edge::Left => {
            strut[0] = thickness;
            strut[4] = y0;
            strut[5] = y1;
        }
        bitras_core::widget::Edge::Right => {
            strut[1] = thickness;
            strut[6] = y0;
            strut[7] = y1;
        }
    }
    Some(strut)
}

/// Policy pieces Wayland `xdg_toplevel` cannot express.
///
/// Wayland is deliberately compositor-controlled: a normal toplevel has no
/// client-side stacking, strut, focusability or taskbar hints. Those controls
/// belong to a layer-shell surface, which has to own its `wl_surface` instead
/// of borrowing winit's. The input region below is still exact.
pub fn wayland_limitations(policy: &WidgetWindowPolicy) -> Vec<&'static str> {
    let mut limitations = vec!["stacking (needs layer-shell)"];
    if policy.reserve.is_some() {
        limitations.push("reserve (needs layer-shell)");
    }
    if !policy.focusable {
        limitations.push("focusable=false (needs layer-shell keyboard interactivity)");
    }
    if policy.wm_ignore {
        limitations.push("wm_ignore (needs layer-shell)");
    }
    if policy.sticky {
        limitations.push("sticky (compositor policy)");
    }
    if policy.skip_taskbar {
        limitations.push("skip_taskbar (compositor policy)");
    }
    limitations
}

/// Apply the policy to a live window.
///
/// The handle determines the backend: Xlib/XCB goes through EWMH and
/// `ShapeInput` when the `x11` feature is enabled; Wayland goes through
/// `wl_surface.set_input_region` when the `wayland` feature is enabled. A host
/// that already holds raw handles can call [`apply_raw`] directly.
#[cfg(any(feature = "x11", feature = "wayland"))]
pub fn apply<W>(
    window: &W,
    policy: &WidgetWindowPolicy,
    region: &InputRegion,
    scale: f32,
) -> Result<ApplyReport, NativeWindowError>
where
    W: raw_window_handle::HasWindowHandle + raw_window_handle::HasDisplayHandle + ?Sized,
{
    let window_handle = window
        .window_handle()
        .map_err(|error| NativeWindowError::Handle(error.to_string()))?
        .as_raw();
    let display_handle = window
        .display_handle()
        .map_err(|error| NativeWindowError::Handle(error.to_string()))?
        .as_raw();
    apply_raw(window_handle, display_handle, policy, region, scale)
}

/// Apply the policy to raw window and display handles.
#[cfg(any(feature = "x11", feature = "wayland"))]
pub fn apply_raw(
    window_handle: raw_window_handle::RawWindowHandle,
    display_handle: raw_window_handle::RawDisplayHandle,
    policy: &WidgetWindowPolicy,
    region: &InputRegion,
    scale: f32,
) -> Result<ApplyReport, NativeWindowError> {
    #[cfg(feature = "x11")]
    match window_handle {
        raw_window_handle::RawWindowHandle::Xlib(handle) => {
            let xid = u32::try_from(handle.window).map_err(|_| {
                NativeWindowError::Handle(String::from("Xlib window id does not fit in u32"))
            })?;
            return x11::apply_to_id(xid, policy, region, scale);
        }
        raw_window_handle::RawWindowHandle::Xcb(handle) => {
            return x11::apply_to_id(handle.window.get(), policy, region, scale);
        }
        _ => {}
    }

    #[cfg(feature = "wayland")]
    if matches!(
        window_handle,
        raw_window_handle::RawWindowHandle::Wayland(_)
    ) {
        return wayland::apply(window_handle, display_handle, policy, region, scale);
    }

    let _ = display_handle;
    Err(NativeWindowError::Unsupported(
        "no native backend for this window handle",
    ))
}

/// Apply the policy to a live window.
#[cfg(not(any(feature = "x11", feature = "wayland")))]
pub fn apply<W>(
    _window: &W,
    _policy: &WidgetWindowPolicy,
    _region: &InputRegion,
    _scale: f32,
) -> Result<ApplyReport, NativeWindowError>
where
    W: raw_window_handle::HasWindowHandle + raw_window_handle::HasDisplayHandle + ?Sized,
{
    Err(NativeWindowError::Unsupported(
        "bitras-native-window was built without the `x11` or `wayland` feature",
    ))
}

/// Apply the policy to an X11 window id (useful for tests and non-iced hosts).
#[cfg(feature = "x11")]
pub fn apply_to_x11_window(
    xid: u32,
    policy: &WidgetWindowPolicy,
    region: &InputRegion,
    scale: f32,
) -> Result<ApplyReport, NativeWindowError> {
    x11::apply_to_id(xid, policy, region, scale)
}

/// Read the current `ShapeInput` rectangles of an X11 window.
#[cfg(feature = "x11")]
pub fn query_x11_input_region(xid: u32) -> Result<Vec<PixelRect>, NativeWindowError> {
    x11::query_input_region(xid)
}

#[cfg(feature = "x11")]
mod x11 {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
    use x11rb::protocol::xproto::{
        Atom, AtomEnum, ClientMessageEvent, ClipOrdering, ConfigureWindowAux, ConnectionExt as _,
        EventMask, PropMode, Rectangle, StackMode,
    };
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    fn xerr(error: impl fmt::Display) -> NativeWindowError {
        NativeWindowError::X11(error.to_string())
    }

    fn atom(conn: &RustConnection, name: &str) -> Result<Atom, NativeWindowError> {
        Ok(conn
            .intern_atom(false, name.as_bytes())
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?
            .atom)
    }

    struct Atoms {
        net_wm_state: Atom,
        net_wm_window_type: Atom,
        net_wm_strut: Atom,
        net_wm_strut_partial: Atom,
        net_wm_desktop: Atom,
        state_above: Atom,
        state_below: Atom,
        state_sticky: Atom,
        state_skip_taskbar: Atom,
        state_skip_pager: Atom,
        type_dock: Atom,
        type_normal: Atom,
        type_utility: Atom,
    }

    impl Atoms {
        fn new(conn: &RustConnection) -> Result<Self, NativeWindowError> {
            Ok(Self {
                net_wm_state: atom(conn, "_NET_WM_STATE")?,
                net_wm_window_type: atom(conn, "_NET_WM_WINDOW_TYPE")?,
                net_wm_strut: atom(conn, "_NET_WM_STRUT")?,
                net_wm_strut_partial: atom(conn, "_NET_WM_STRUT_PARTIAL")?,
                net_wm_desktop: atom(conn, "_NET_WM_DESKTOP")?,
                state_above: atom(conn, "_NET_WM_STATE_ABOVE")?,
                state_below: atom(conn, "_NET_WM_STATE_BELOW")?,
                state_sticky: atom(conn, "_NET_WM_STATE_STICKY")?,
                state_skip_taskbar: atom(conn, "_NET_WM_STATE_SKIP_TASKBAR")?,
                state_skip_pager: atom(conn, "_NET_WM_STATE_SKIP_PAGER")?,
                type_dock: atom(conn, "_NET_WM_WINDOW_TYPE_DOCK")?,
                type_normal: atom(conn, "_NET_WM_WINDOW_TYPE_NORMAL")?,
                type_utility: atom(conn, "_NET_WM_WINDOW_TYPE_UTILITY")?,
            })
        }

        fn state(&self, name: &str) -> Option<Atom> {
            match name {
                "above" => Some(self.state_above),
                "below" => Some(self.state_below),
                "sticky" => Some(self.state_sticky),
                "skip_taskbar" => Some(self.state_skip_taskbar),
                "skip_pager" => Some(self.state_skip_pager),
                _ => None,
            }
        }

        fn window_type(&self, name: &str) -> Atom {
            match name {
                "dock" => self.type_dock,
                "utility" => self.type_utility,
                _ => self.type_normal,
            }
        }
    }

    pub(super) fn apply_to_id(
        xid: u32,
        policy: &WidgetWindowPolicy,
        region: &InputRegion,
        scale: f32,
    ) -> Result<ApplyReport, NativeWindowError> {
        let scale = sanitize_scale(scale);
        let (conn, screen_num) = x11rb::connect(None).map_err(xerr)?;
        let root = conn.setup().roots[screen_num].root;
        let atoms = Atoms::new(&conn)?;

        let geometry = conn
            .get_geometry(xid)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;
        let position = conn
            .translate_coordinates(xid, root, 0, 0)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;

        let logical = effective_region(policy, region);
        let physical = physical_rects(region, &logical, scale);
        let rectangles: Vec<Rectangle> = physical
            .iter()
            .map(|rect| Rectangle {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            })
            .collect();
        conn.shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            xid,
            0,
            0,
            &rectangles,
        )
        .map_err(xerr)?
        .check()
        .map_err(xerr)?;

        let window_type = planned_window_type(policy);
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            atoms.net_wm_window_type,
            AtomEnum::ATOM,
            &[atoms.window_type(window_type)],
        )
        .map_err(xerr)?
        .check()
        .map_err(xerr)?;

        let hints = [
            (1u32 << 0) | (1u32 << 1),
            u32::from(policy.focusable),
            1, // NormalState
            0,
            0,
            0,
            0,
            0,
            0,
        ];
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            AtomEnum::WM_HINTS,
            AtomEnum::WM_HINTS,
            &hints,
        )
        .map_err(xerr)?
        .check()
        .map_err(xerr)?;

        let states = planned_states(policy);
        for (name, action) in managed_state_actions(&states) {
            if let Some(atom) = atoms.state(name) {
                send_state(&conn, root, xid, atoms.net_wm_state, action, atom)?;
            }
        }

        if policy.sticky {
            conn.change_property32(
                PropMode::REPLACE,
                xid,
                atoms.net_wm_desktop,
                AtomEnum::CARDINAL,
                &[u32::MAX],
            )
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        }

        let strut = planned_strut(
            policy.reserve,
            position.dst_x as i32,
            position.dst_y as i32,
            u32::from(geometry.width),
            u32::from(geometry.height),
            scale,
        );
        if let Some(strut) = strut {
            conn.change_property32(
                PropMode::REPLACE,
                xid,
                atoms.net_wm_strut_partial,
                AtomEnum::CARDINAL,
                &strut,
            )
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
            conn.change_property32(
                PropMode::REPLACE,
                xid,
                atoms.net_wm_strut,
                AtomEnum::CARDINAL,
                &strut[..4],
            )
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        } else {
            // Policy no longer reserves space: remove both strut
            // properties so the WM stops reserving the old edge.
            conn.delete_property(xid, atoms.net_wm_strut_partial)
                .map_err(xerr)?
                .check()
                .map_err(xerr)?;
            conn.delete_property(xid, atoms.net_wm_strut)
                .map_err(xerr)?
                .check()
                .map_err(xerr)?;
        }

        let stack_mode = match policy.stacking {
            Stacking::Top | Stacking::Overlay => StackMode::ABOVE,
            Stacking::Bottom | Stacking::Background => StackMode::BELOW,
        };
        conn.configure_window(xid, &ConfigureWindowAux::new().stack_mode(stack_mode))
            .map_err(xerr)?
            .check()
            .map_err(xerr)?;
        conn.flush().map_err(xerr)?;

        Ok(ApplyReport {
            backend: "x11",
            input_rects: physical.len(),
            scale,
            states,
            window_type,
            strut,
            input_space: "physical",
            limitations: Vec::new(),
        })
    }

    fn send_state(
        conn: &RustConnection,
        root: u32,
        xid: u32,
        wm_state: Atom,
        action: u32,
        state: Atom,
    ) -> Result<(), NativeWindowError> {
        let event = ClientMessageEvent::new(32, xid, wm_state, [action, state, 0, 1, 0]);
        conn.send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        )
        .map_err(xerr)?
        .check()
        .map_err(xerr)?;
        Ok(())
    }

    pub(super) fn query_input_region(xid: u32) -> Result<Vec<PixelRect>, NativeWindowError> {
        let (conn, _) = x11rb::connect(None).map_err(xerr)?;
        let reply = conn
            .shape_get_rectangles(xid, SK::INPUT)
            .map_err(xerr)?
            .reply()
            .map_err(xerr)?;
        Ok(reply
            .rectangles
            .into_iter()
            .map(|rect| PixelRect {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            })
            .collect())
    }
}

/// Wayland input regions on the `wl_surface` winit already owns.
///
/// The surface must stay winit's: creating a second layer surface would need a
/// second render path. `wayland-client` is therefore pointed at winit's
/// `wl_display` with `Backend::from_foreign_display`, a *new* event queue is
/// created for the registry roundtrip, and only that queue is dispatched.
/// winit's queue is never touched.
#[cfg(feature = "wayland")]
mod wayland {
    use super::*;
    use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
    use wayland_client::backend::{Backend, ObjectId};
    use wayland_client::globals::{registry_queue_init, GlobalListContents};
    use wayland_client::protocol::{
        wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry::WlRegistry,
        wl_surface::WlSurface,
    };
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

    /// Dispatch state for the private registry queue. None of the bound
    /// objects emit events we need; the registry is only a lookup table.
    struct State;

    impl Dispatch<WlRegistry, GlobalListContents> for State {
        fn event(
            _state: &mut Self,
            _proxy: &WlRegistry,
            _event: wayland_client::protocol::wl_registry::Event,
            _data: &GlobalListContents,
            _conn: &Connection,
            _qhandle: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<WlCompositor, ()> for State {
        fn event(
            _state: &mut Self,
            _proxy: &WlCompositor,
            _event: wayland_client::protocol::wl_compositor::Event,
            _data: &(),
            _conn: &Connection,
            _qhandle: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<WlRegion, ()> for State {
        fn event(
            _state: &mut Self,
            _proxy: &WlRegion,
            _event: wayland_client::protocol::wl_region::Event,
            _data: &(),
            _conn: &Connection,
            _qhandle: &QueueHandle<Self>,
        ) {
        }
    }

    pub(super) fn apply(
        window_handle: RawWindowHandle,
        display_handle: RawDisplayHandle,
        policy: &WidgetWindowPolicy,
        region: &InputRegion,
        scale: f32,
    ) -> Result<ApplyReport, NativeWindowError> {
        let surface_ptr = match window_handle {
            RawWindowHandle::Wayland(handle) => handle.surface.as_ptr(),
            _ => {
                return Err(NativeWindowError::Unsupported(
                    "the window handle is not Wayland",
                ))
            }
        };
        let display_ptr = match display_handle {
            RawDisplayHandle::Wayland(handle) => handle.display.as_ptr(),
            _ => {
                return Err(NativeWindowError::Handle(String::from(
                    "a Wayland window needs a Wayland display handle",
                )))
            }
        };

        // Surface-local coordinates are logical pixels; the compositor applies
        // the output scale. Multiplying by `scale` here would break HiDPI.
        let logical = effective_region(policy, region);
        let rects = wayland_rects(region, &logical);

        // SAFETY: the pointers come from a live iced/winit window. The backend
        // borrows the display (`owns_display == false`), so dropping it will not
        // disconnect winit. We only dispatch the private queue created here.
        unsafe {
            let backend = Backend::from_foreign_display(display_ptr.cast());
            let conn = Connection::from_backend(backend);
            let (globals, queue) = registry_queue_init::<State>(&conn)
                .map_err(|error| NativeWindowError::Wayland(error.to_string()))?;
            let qh = queue.handle();

            let compositor: WlCompositor = globals
                .bind(&qh, 1..=6, ())
                .map_err(|error| NativeWindowError::Wayland(error.to_string()))?;
            let region_object = compositor.create_region(&qh, ());
            for rect in &rects {
                region_object.add(rect.x, rect.y, rect.width, rect.height);
            }

            let surface_id = ObjectId::from_ptr(WlSurface::interface(), surface_ptr.cast())
                .map_err(|error| NativeWindowError::Wayland(format!("{error:?}")))?;
            let surface = WlSurface::from_id(&conn, surface_id)
                .map_err(|error| NativeWindowError::Wayland(format!("{error:?}")))?;
            surface.set_input_region(Some(&region_object));
            region_object.destroy();
            conn.flush()
                .map_err(|error| NativeWindowError::Wayland(error.to_string()))?;
        }

        Ok(ApplyReport {
            backend: "wayland",
            input_rects: rects.len(),
            scale: sanitize_scale(scale),
            input_space: "surface-local",
            states: Vec::new(),
            window_type: "xdg_toplevel",
            strut: None,
            limitations: wayland_limitations(policy),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitras_core::widget::{Edge, Reserve};

    fn policy(pointer: PointerPolicy) -> WidgetWindowPolicy {
        WidgetWindowPolicy {
            pointer,
            ..WidgetWindowPolicy::default()
        }
    }

    #[test]
    fn full_pointer_replaces_holes() {
        let region = InputRegion::new(100.0, 50.0, vec![Rect::new(5.0, 5.0, 10.0, 10.0)]);
        assert_eq!(
            effective_region(&policy(PointerPolicy::Full), &region),
            vec![Rect::new(0.0, 0.0, 100.0, 50.0)]
        );
    }

    #[test]
    fn none_pointer_clears_every_rect() {
        let region = InputRegion::new(100.0, 50.0, vec![Rect::new(5.0, 5.0, 10.0, 10.0)]);
        assert!(effective_region(&policy(PointerPolicy::None), &region).is_empty());
    }

    #[test]
    fn widgets_pointer_keeps_widget_rects_and_clips() {
        let region = InputRegion::new(
            100.0,
            50.0,
            vec![
                Rect::new(5.0, 5.0, 10.0, 10.0),
                Rect::new(90.0, 40.0, 30.0, 30.0),
            ],
        );
        assert_eq!(
            effective_region(&policy(PointerPolicy::Widgets), &region),
            vec![
                Rect::new(5.0, 5.0, 10.0, 10.0),
                Rect::new(90.0, 40.0, 10.0, 10.0),
            ]
        );
    }

    #[test]
    fn physical_rects_scale_outward_and_clip() {
        let region = InputRegion::new(100.0, 50.0, Vec::new());
        let rects = vec![
            Rect::new(10.25, 10.25, 20.5, 10.5),
            Rect::new(95.0, 45.0, 20.0, 20.0),
            Rect::new(-5.0, -5.0, 4.0, 4.0),
        ];
        assert_eq!(
            physical_rects(&region, &rects, 2.0),
            vec![
                PixelRect {
                    x: 20,
                    y: 20,
                    width: 42,
                    height: 22
                },
                PixelRect {
                    x: 190,
                    y: 90,
                    width: 10,
                    height: 10
                },
            ]
        );
    }

    #[test]
    fn bad_scale_falls_back_to_one() {
        let region = InputRegion::new(10.0, 10.0, Vec::new());
        let rect = [Rect::new(1.0, 1.0, 5.0, 5.0)];
        for scale in [0.0, -3.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                physical_rects(&region, &rect, scale),
                vec![PixelRect {
                    x: 1,
                    y: 1,
                    width: 5,
                    height: 5
                }]
            );
        }
    }

    #[test]
    fn stacked_states_are_planned() {
        let top = WidgetWindowPolicy {
            stacking: Stacking::Top,
            sticky: true,
            skip_taskbar: true,
            ..WidgetWindowPolicy::default()
        };
        assert_eq!(
            planned_states(&top),
            vec!["above", "sticky", "skip_taskbar", "skip_pager"]
        );
        let bottom = WidgetWindowPolicy {
            stacking: Stacking::Bottom,
            sticky: false,
            skip_taskbar: false,
            ..WidgetWindowPolicy::default()
        };
        assert_eq!(planned_states(&bottom), vec!["below"]);
    }

    #[test]
    fn reserve_makes_a_dock() {
        let mut panel = policy(PointerPolicy::Widgets);
        panel.reserve = Some(Reserve::new(Edge::Top, 44.0));
        assert_eq!(planned_window_type(&panel), "dock");
        assert_eq!(
            planned_window_type(&policy(PointerPolicy::Widgets)),
            "normal"
        );
    }

    #[test]
    fn top_strut_covers_the_window_edge_only() {
        let strut = planned_strut(Some(Reserve::new(Edge::Top, 44.0)), 618, 44, 260, 660, 1.0)
            .expect("strut");
        assert_eq!(strut, [0, 0, 44, 0, 0, 0, 0, 0, 618, 877, 0, 0]);
    }

    #[test]
    fn strut_scales_and_rejects_zero_thickness() {
        let strut = planned_strut(
            Some(Reserve::new(Edge::Bottom, 32.0)),
            10,
            20,
            200,
            100,
            2.0,
        )
        .expect("strut");
        assert_eq!(strut, [0, 0, 0, 64, 0, 0, 0, 0, 0, 0, 10, 209]);
        assert!(planned_strut(Some(Reserve::new(Edge::Left, 0.0)), 0, 0, 100, 100, 1.0).is_none());
    }

    #[test]
    fn sink_publishes_and_clones() {
        let sink = InputRegionSink::new();
        assert!(sink.get().is_none());
        let region = InputRegion::empty(10.0, 20.0);
        sink.set(region.clone());
        assert_eq!(sink.get(), Some(region));
        assert_eq!(sink.clone().get(), sink.get());
    }

    #[cfg(feature = "x11")]
    #[test]
    #[ignore = "requires a running X server (DISPLAY)"]
    fn x11_input_region_and_properties_roundtrip() {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, WindowClass};

        let (conn, screen_num) = x11rb::connect(None).expect("DISPLAY");
        let screen = &conn.setup().roots[screen_num];
        let win = conn.generate_id().expect("window id");
        conn.create_window(
            screen.root_depth,
            win,
            screen.root,
            0,
            0,
            200,
            100,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new().background_pixel(screen.white_pixel),
        )
        .expect("create window")
        .check()
        .expect("create window checked");

        let policy = WidgetWindowPolicy {
            pointer: PointerPolicy::Widgets,
            stacking: Stacking::Top,
            focusable: false,
            ..WidgetWindowPolicy::default()
        };
        let region = InputRegion::new(100.0, 50.0, vec![Rect::new(10.0, 10.0, 20.0, 10.0)]);
        let report = apply_to_x11_window(win, &policy, &region, 2.0).expect("apply");
        assert_eq!(report.backend, "x11");
        assert_eq!(report.input_rects, 1);
        assert_eq!(
            query_x11_input_region(win).expect("query shape"),
            vec![PixelRect {
                x: 20,
                y: 20,
                width: 40,
                height: 20
            }]
        );

        let intern = |name: &str| {
            conn.intern_atom(false, name.as_bytes())
                .expect("intern")
                .reply()
                .expect("intern reply")
                .atom
        };
        let type_atom = intern("_NET_WM_WINDOW_TYPE");
        let normal = intern("_NET_WM_WINDOW_TYPE_NORMAL");
        let dock = intern("_NET_WM_WINDOW_TYPE_DOCK");
        let type_reply = conn
            .get_property(false, win, type_atom, AtomEnum::ATOM, 0, 1)
            .expect("get type")
            .reply()
            .expect("type reply");
        assert_eq!(type_reply.value32().expect("type32").next(), Some(normal));

        let hints = conn
            .get_property(false, win, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS, 0, 9)
            .expect("get hints")
            .reply()
            .expect("hints reply");
        let hints: Vec<u32> = hints.value32().expect("hints32").collect();
        assert_eq!(hints[1], 0, "focusable=false must clear WM_HINTS input");

        let mut reserved = policy.clone();
        reserved.reserve = Some(Reserve::new(Edge::Top, 44.0));
        let report = apply_to_x11_window(win, &reserved, &region, 2.0).expect("apply reserve");
        assert_eq!(report.window_type, "dock");
        assert_eq!(report.strut.expect("strut")[2], 88);
        let type_reply = conn
            .get_property(false, win, type_atom, AtomEnum::ATOM, 0, 1)
            .expect("get type")
            .reply()
            .expect("type reply");
        assert_eq!(type_reply.value32().expect("type32").next(), Some(dock));
        let partial = intern("_NET_WM_STRUT_PARTIAL");
        let strut = conn
            .get_property(false, win, partial, AtomEnum::CARDINAL, 0, 12)
            .expect("get strut")
            .reply()
            .expect("strut reply");
        let strut: Vec<u32> = strut.value32().expect("strut32").collect();
        assert_eq!(strut[2], 88);
        assert_eq!(strut[8], 0);
        assert_eq!(strut[9], 199);

        // Removing the reservation must delete both strut properties.
        let report = apply_to_x11_window(win, &policy, &region, 2.0).expect("apply no reserve");
        assert!(report.strut.is_none());
        for name in ["_NET_WM_STRUT_PARTIAL", "_NET_WM_STRUT"] {
            let atom = intern(name);
            let reply = conn
                .get_property(false, win, atom, AtomEnum::CARDINAL, 0, 12)
                .expect("get deleted strut")
                .reply()
                .expect("deleted strut reply");
            assert_eq!(reply.value_len, 0, "{name} must be deleted");
        }

        conn.destroy_window(win)
            .expect("destroy")
            .check()
            .expect("destroy checked");
        conn.flush().expect("flush");
    }

    #[test]
    fn wayland_reports_the_policy_parts_it_cannot_express() {
        let plain = WidgetWindowPolicy {
            focusable: true,
            sticky: false,
            skip_taskbar: false,
            ..WidgetWindowPolicy::default()
        };
        let limitations = wayland_limitations(&plain);
        assert_eq!(limitations, vec!["stacking (needs layer-shell)"]);

        let full = WidgetWindowPolicy {
            reserve: Some(Reserve::new(Edge::Top, 44.0)),
            focusable: false,
            wm_ignore: true,
            sticky: true,
            skip_taskbar: true,
            ..WidgetWindowPolicy::default()
        };
        let limitations = wayland_limitations(&full);
        assert!(limitations.contains(&"reserve (needs layer-shell)"));
        assert!(limitations.contains(&"focusable=false (needs layer-shell keyboard interactivity)"));
        assert!(limitations.contains(&"wm_ignore (needs layer-shell)"));
        assert!(limitations.contains(&"sticky (compositor policy)"));
        assert!(limitations.contains(&"skip_taskbar (compositor policy)"));
    }

    #[test]
    fn managed_states_remove_disabled_ewmh_hints() {
        let enabled = planned_states(&WidgetWindowPolicy {
            stacking: Stacking::Top,
            sticky: true,
            skip_taskbar: true,
            ..WidgetWindowPolicy::default()
        });
        let actions = managed_state_actions(&enabled);
        assert_eq!(
            actions,
            vec![
                ("above", 1),
                ("below", 0),
                ("sticky", 1),
                ("skip_taskbar", 1),
                ("skip_pager", 1),
            ]
        );
        let disabled = planned_states(&WidgetWindowPolicy {
            sticky: false,
            skip_taskbar: false,
            ..WidgetWindowPolicy::default()
        });
        let actions = managed_state_actions(&disabled);
        for name in ["above", "sticky", "skip_taskbar", "skip_pager"] {
            assert_eq!(
                actions.iter().find(|(n, _)| *n == name).map(|(_, a)| *a),
                Some(0),
                "{name} must be explicitly removed"
            );
        }
    }

    #[test]
    fn wayland_rects_exceed_x11_i16_limit() {
        let region = InputRegion::new(40_000.0, 100.0, Vec::new());
        let rects = vec![
            Rect::new(35_000.5, 10.25, 100.0, 20.5),
            Rect::new(39_990.0, 90.0, 100.0, 100.0),
        ];
        assert_eq!(
            wayland_rects(&region, &rects),
            vec![
                SurfaceRect {
                    x: 35_000,
                    y: 10,
                    width: 101,
                    height: 21
                },
                SurfaceRect {
                    x: 39_990,
                    y: 90,
                    width: 10,
                    height: 10
                },
            ]
        );
    }

    #[test]
    fn wayland_rects_stay_in_surface_local_coordinates() {
        let region = InputRegion::new(260.0, 660.0, vec![Rect::new(10.0, 531.5, 21.4, 32.4)]);
        let logical = effective_region(&policy(PointerPolicy::Widgets), &region);
        // Scale 2.0 must not leak into Wayland: the compositor scales the
        // surface, and `set_input_region` takes logical surface coordinates.
        let rects = physical_rects(&region, &logical, 1.0);
        assert_eq!(
            rects,
            vec![PixelRect {
                x: 10,
                y: 531,
                width: 22,
                height: 33
            }]
        );
    }
}
