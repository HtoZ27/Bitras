//! Window policy for widget surfaces.
//!
//! eww exposes `monitor`, `geometry`, `stacking`, `reserve`, `wm-ignore` and
//! `focusable`; conky maps the same intent onto layer-shell and rebuilds an
//! input shape for click-through. These are pure placement/policy functions so
//! the same widget works on X11, Wayland layer-shell and an iced window.

use crate::geometry::Rect;

use super::{Edges, Point, Size, WidgetTree};

/// Which monitor a widget asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonitorSelector {
    Primary,
    Active,
    Index(usize),
    Name(String),
}

/// Monitor geometry in logical pixels. `work_area` excludes panels/docks.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub rect: Rect,
    pub work_area: Rect,
    pub scale: f32,
    pub primary: bool,
    pub active: bool,
}

impl Monitor {
    pub fn new(name: impl Into<String>, rect: Rect) -> Self {
        Self {
            name: name.into(),
            rect,
            work_area: rect,
            scale: 1.0,
            primary: false,
            active: false,
        }
    }
}

/// Nine-point anchor plus an explicit offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    /// Offset from the work-area top-left (before [`Edges`] margins).
    Custom {
        x: f32,
        y: f32,
    },
}

/// layer-shell stacking layers (eww's `stacking` values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stacking {
    /// Below normal windows, above the wallpaper.
    #[default]
    Background,
    Bottom,
    Top,
    Overlay,
}

/// A monitor edge a widget reserves for itself (a bar/panel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reserve {
    pub edge: Edge,
    pub thickness: f32,
}

impl Reserve {
    pub fn new(edge: Edge, thickness: f32) -> Self {
        Self {
            edge,
            thickness: thickness.max(0.0),
        }
    }
}

/// How the window size is derived.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum SizePolicy {
    /// The tree's measured desired size.
    #[default]
    Content,
    Fixed(Size),
    /// The monitor work area minus margins.
    Fill,
}

/// What the window does with pointer input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PointerPolicy {
    /// The whole window accepts input, including empty areas.
    Full,
    /// Only widgets that pass hit-testing accept input; holes pass through.
    /// (conky's input shape / eww's click-through panels)
    #[default]
    Widgets,
    /// The window is fully click-through (`wm-ignore`).
    None,
}

/// Everything a window backend needs to place a widget surface.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetWindowPolicy {
    pub monitor: MonitorSelector,
    pub anchor: Anchor,
    pub margin: Edges,
    pub size: SizePolicy,
    pub stacking: Stacking,
    pub pointer: PointerPolicy,
    pub reserve: Option<Reserve>,
    /// Ask the backend for an ARGB surface. Holds only when the compositor
    /// supports per-pixel alpha; opaque fills still render correctly if not.
    pub transparent: bool,
    pub focusable: bool,
    pub wm_ignore: bool,
    pub sticky: bool,
    pub skip_taskbar: bool,
}

impl Default for WidgetWindowPolicy {
    fn default() -> Self {
        Self {
            monitor: MonitorSelector::Primary,
            anchor: Anchor::TopRight,
            margin: Edges::all(16.0),
            size: SizePolicy::Content,
            stacking: Stacking::Background,
            pointer: PointerPolicy::Widgets,
            reserve: None,
            transparent: true,
            focusable: false,
            wm_ignore: false,
            sticky: true,
            skip_taskbar: true,
        }
    }
}

impl WidgetWindowPolicy {
    /// Resolve the selector against the current monitor list.
    pub fn monitor<'a>(&self, monitors: &'a [Monitor]) -> Option<&'a Monitor> {
        match &self.monitor {
            MonitorSelector::Primary => monitors
                .iter()
                .find(|monitor| monitor.primary)
                .or_else(|| monitors.first()),
            MonitorSelector::Active => monitors
                .iter()
                .find(|monitor| monitor.active)
                .or_else(|| monitors.iter().find(|monitor| monitor.primary))
                .or_else(|| monitors.first()),
            MonitorSelector::Index(index) => monitors.get(*index),
            MonitorSelector::Name(name) => monitors.iter().find(|monitor| &monitor.name == name),
        }
    }

    /// Size of the window before placement.
    pub fn resolve_size(&self, tree: &WidgetTree, monitor: &Monitor) -> Size {
        match self.size {
            SizePolicy::Content => tree.desired_size(),
            SizePolicy::Fixed(size) => size,
            SizePolicy::Fill => Size::new(
                (monitor.work_area.width - self.margin.horizontal()).max(0.0),
                (monitor.work_area.height - self.margin.vertical()).max(0.0),
            ),
        }
    }

    /// Place a content size on a monitor's work area.
    pub fn place(&self, size: Size, monitor: &Monitor) -> Rect {
        place(self.anchor, size, monitor.work_area, self.margin)
    }

    /// Input rectangles in window-local coordinates.
    ///
    /// `Widgets` uses [`WidgetTree::input_region`] so holes in the layout let
    /// clicks reach the desktop; `None` is empty (fully click-through);
    /// `Full` keeps the entire surface.
    pub fn input_region(&self, tree: &WidgetTree, size: Size) -> Vec<Rect> {
        match self.pointer {
            PointerPolicy::None => Vec::new(),
            PointerPolicy::Full => vec![Rect::new(0.0, 0.0, size.width, size.height)],
            PointerPolicy::Widgets => tree
                .input_region()
                .into_iter()
                .filter_map(|rect| rect.intersect(Rect::new(0.0, 0.0, size.width, size.height)))
                .collect(),
        }
    }

    /// True when the backend must install a non-rectangular input shape.
    pub fn needs_input_shape(&self, tree: &WidgetTree, size: Size) -> bool {
        match self.pointer {
            PointerPolicy::None => true,
            PointerPolicy::Full => false,
            PointerPolicy::Widgets => {
                let rects = self.input_region(tree, size);
                rects.is_empty()
                    || rects.len() > 1
                    || rects[0] != (Rect::new(0.0, 0.0, size.width, size.height))
            }
        }
    }
}

/// Pure anchor placement. Positions are clamped so a widget larger than the
/// work area keeps its top/left edge visible instead of going off-screen.
pub fn place(anchor: Anchor, size: Size, work_area: Rect, margin: Edges) -> Rect {
    let area = work_area;
    let (width, height) = (size.width.max(0.0), size.height.max(0.0));
    let (x, y) = match anchor {
        Anchor::TopLeft => (area.x + margin.left, area.y + margin.top),
        Anchor::TopCenter => (area.x + (area.width - width) * 0.5, area.y + margin.top),
        Anchor::TopRight => (area.right() - width - margin.right, area.y + margin.top),
        Anchor::CenterLeft => (area.x + margin.left, area.y + (area.height - height) * 0.5),
        Anchor::Center => (
            area.x + (area.width - width) * 0.5,
            area.y + (area.height - height) * 0.5,
        ),
        Anchor::CenterRight => (
            area.right() - width - margin.right,
            area.y + (area.height - height) * 0.5,
        ),
        Anchor::BottomLeft => (area.x + margin.left, area.bottom() - height - margin.bottom),
        Anchor::BottomCenter => (
            area.x + (area.width - width) * 0.5,
            area.bottom() - height - margin.bottom,
        ),
        Anchor::BottomRight => (
            area.right() - width - margin.right,
            area.bottom() - height - margin.bottom,
        ),
        Anchor::Custom { x, y } => (area.x + margin.left + x, area.y + margin.top + y),
    };
    let x = clamp_axis(x, area.x, area.right(), width);
    let y = clamp_axis(y, area.y, area.bottom(), height);
    Rect::new(x, y, width, height)
}

fn clamp_axis(value: f32, start: f32, end: f32, length: f32) -> f32 {
    if length >= end - start {
        start
    } else {
        value.max(start).min(end - length)
    }
}

impl Point {
    pub fn distance_squared(self, other: Point) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        dx * dx + dy * dy
    }
}
