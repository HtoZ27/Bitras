//! Retained-mode widget tree.
//!
//! The engine's scene layer is immediate: an app pushes [`Node`](crate::scene::Node)s
//! every frame. A desktop widget (a panel, a meter, a label row) instead has
//! identity, state and layout that survive across frames. This module adds that
//! retained layer without any dependency and without moving policy into the
//! backends:
//!
//! - **Measure / arrange** follow Raven's two-pass model
//!   (`Raven-main/src/widget/layout.c`): a bottom-up measure computes desired
//!   sizes, a top-down arrange places children, and dirty flags let clean
//!   subtrees skip both passes.
//! - **Parts and looks** mirror Raven's `rvn_part_look_eased`: a widget has a
//!   surface, an accent and a text part; each part resolves idle -> hover ->
//!   pressed looks with an eased amount supplied by [`WidgetTree::animate`].
//! - **Events** bubble from the hit target to the root, with press capture,
//!   hover enter/leave, Tab focus and keyboard activation.
//! - **Right-to-left** is a tree property: rows place children from the right
//!   edge, labels map `Start`/`End` to the writing direction, and hit-testing
//!   follows the arranged rectangles.
//! - **Window policy** (`window`) is separate from the tree: anchor placement,
//!   stacking, reserve and click-through input regions are pure functions so
//!   the same widget can be an iced surface, a layer-shell panel or an X11
//!   desktop window.
//!
//! The tree owns no fonts, no GPU state and no message type. Text is measured
//! through [`TextMetrics`] and painted through [`Painter`]; [`ScenePainter`]
//! turns the tree into engine [`Scene`](crate::scene::Scene) nodes, while an
//! embedding layer (iced, a window backend, a test) can implement the same
//! traits with its own primitives.

use crate::color::{Color, Gradient, GradientStop, LinearGradient, RadialGradient, SweepGradient};
use crate::geometry::Rect;
use crate::resources::handle::FontDescriptor;
use crate::scene::Shadow;

mod event;
mod layout;
mod paint;
mod window;

pub use event::{EventPhase, EventResult, InputEvent, Key, WidgetEvent, WidgetEventKind};
pub use layout::TextMetrics;
pub use paint::{PaintRect, Painter, ScenePainter};
pub use window::{
    Anchor, Edge, Monitor, MonitorSelector, PointerPolicy, Reserve, SizePolicy, Stacking,
    WidgetWindowPolicy,
};

/// A width/height pair in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    pub fn max(self, other: Self) -> Self {
        Self::new(self.width.max(other.width), self.height.max(other.height))
    }

    pub fn min(self, other: Self) -> Self {
        Self::new(self.width.min(other.width), self.height.min(other.height))
    }

    pub fn expand(self, horizontal: f32, vertical: f32) -> Self {
        Self::new(
            (self.width + horizontal * 2.0).max(0.0),
            (self.height + vertical * 2.0).max(0.0),
        )
    }
}

/// A point in widget/window coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Per-edge spacing or inset.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    pub const fn all(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }

    pub const fn horizontal(self) -> f32 {
        self.left + self.right
    }

    pub const fn vertical(self) -> f32 {
        self.top + self.bottom
    }

    /// Shrink a rectangle by these insets (never below zero size).
    pub fn inset(self, rect: Rect) -> Rect {
        let width = (rect.width - self.horizontal()).max(0.0);
        let height = (rect.height - self.vertical()).max(0.0);
        Rect::new(rect.x + self.left, rect.y + self.top, width, height)
    }
}

/// Stable handle to a node in a [`WidgetTree`].
///
/// The generation makes a handle to a removed node fail closed instead of
/// aliasing a recycled slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WidgetId {
    index: u32,
    generation: u32,
}

impl WidgetId {
    /// Raw slot index (diagnostics only; not stable across removal).
    pub const fn index(self) -> u32 {
        self.index
    }
}

/// Which writing direction a subtree uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Inherit,
    Ltr,
    Rtl,
}

/// Alignment of a child inside the space its parent gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    Start,
    Center,
    End,
    #[default]
    Fill,
}

/// Visibility of a widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Visibility {
    /// Painted, hit-tested and measured.
    #[default]
    Visible,
    /// Laid out, but not painted or hit-tested.
    Hidden,
    /// Measured as zero and skipped by arrange/paint/hit-test.
    Collapsed,
}

/// Boolean state bits kept on every widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WidgetState(u16);

impl WidgetState {
    pub const DISABLED: Self = Self(1 << 0);
    pub const FOCUSABLE: Self = Self(1 << 1);
    /// The widget itself ignores the mouse; its children still receive it.
    pub const NO_HIT: Self = Self(1 << 2);
    /// Children are clipped to the widget rectangle.
    pub const CLIP: Self = Self(1 << 3);
    pub const CHECKED: Self = Self(1 << 4);
    pub const HOVERED: Self = Self(1 << 5);
    pub const PRESSED: Self = Self(1 << 6);
    pub const FOCUSED: Self = Self(1 << 7);

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn insert(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn remove(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub const fn set(self, other: Self, on: bool) -> Self {
        if on {
            self.insert(other)
        } else {
            self.remove(other)
        }
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn bits(self) -> u16 {
        self.0
    }
}

/// A text run owned by a label or a button.
#[derive(Debug, Clone, PartialEq)]
pub struct TextSpec {
    pub text: String,
    pub font: FontDescriptor,
    pub size: f32,
    /// Fallback colour; the style's text part wins when it has a fill.
    pub color: Color,
    pub align: LabelAlign,
    /// Wrap at the available width instead of overflowing.
    pub wrap: bool,
}

impl TextSpec {
    pub fn new(text: impl Into<String>, size: f32) -> Self {
        Self {
            text: text.into(),
            font: FontDescriptor::default(),
            size,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            align: LabelAlign::Start,
            wrap: false,
        }
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn font(mut self, font: FontDescriptor) -> Self {
        self.font = font;
        self
    }

    pub fn weight(mut self, weight: u16) -> Self {
        self.font.weight = weight;
        self
    }

    pub fn align(mut self, align: LabelAlign) -> Self {
        self.align = align;
        self
    }

    pub fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }
}

/// Horizontal alignment of text; `Start`/`End` follow the tree direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LabelAlign {
    #[default]
    Start,
    Center,
    End,
}

/// A horizontal progress meter.
#[derive(Debug, Clone, PartialEq)]
pub struct BarSpec {
    /// 0..1, clamped when painted.
    pub value: f32,
    pub height: f32,
    pub radius: f32,
    /// Track/fill overrides; the surface/accent looks win when set.
    pub track: Option<Color>,
    pub fill: Option<Color>,
}

impl BarSpec {
    pub fn new(value: f32) -> Self {
        Self {
            value,
            height: 8.0,
            radius: 4.0,
            track: None,
            fill: None,
        }
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }
}

/// A status dot (the "freshness" indicator of a dashboard).
#[derive(Debug, Clone, PartialEq)]
pub struct DotSpec {
    pub diameter: f32,
    pub color: Option<Color>,
}

impl DotSpec {
    pub fn new(diameter: f32) -> Self {
        Self {
            diameter,
            color: None,
        }
    }
}

/// A one-pixel-class separator line.
#[derive(Debug, Clone, PartialEq)]
pub struct SeparatorSpec {
    pub thickness: f32,
    pub color: Option<Color>,
}

impl SeparatorSpec {
    pub fn new(thickness: f32) -> Self {
        Self {
            thickness,
            color: None,
        }
    }
}

/// What a node is. Layout behaviour and intrinsic content live here; style and
/// state stay on [`WidgetNode`] so the same kind can be themed per instance.
#[derive(Debug, Clone, PartialEq)]
pub enum WidgetKind {
    /// One or more children filling the padded content box.
    Container,
    /// Horizontal logical sequence; mirrors in RTL.
    Row,
    /// Vertical sequence.
    Column,
    /// Overlapping children; later children paint above earlier ones.
    Stack,
    Label(TextSpec),
    Bar(BarSpec),
    Dot(DotSpec),
    Separator(SeparatorSpec),
    /// Empty flexible slot (fills remaining space on the main axis).
    Spacer,
    /// Focusable, clickable label.
    Button(TextSpec),
}

impl WidgetKind {
    /// True when the kind's desired size comes from text and must be remeasured
    /// after a text/size change.
    pub fn is_textual(&self) -> bool {
        matches!(self, Self::Label(_) | Self::Button(_))
    }
}

/// A frosted-glass surface: the host blurs the backdrop behind the widget and
/// multiplies this tint over it (engine `Material::Glass`).
#[derive(Debug, Clone, PartialEq)]
pub struct Glass {
    /// Gaussian blur radius in pixels.
    pub blur_radius: f32,
    /// Tint over the blurred backdrop; falls back to the look's fill color.
    pub tint: Option<Color>,
}

impl Glass {
    pub fn new(blur_radius: f32) -> Self {
        Self {
            blur_radius: blur_radius.max(0.0),
            tint: None,
        }
    }

    pub fn tint(mut self, tint: Color) -> Self {
        self.tint = Some(tint);
        self
    }
}

/// A neon halo around a widget, painted as a zero-offset colored shadow.
#[derive(Debug, Clone, PartialEq)]
pub struct Glow {
    pub color: Color,
    /// Gaussian falloff radius in pixels.
    pub radius: f32,
}

impl Glow {
    pub fn new(color: Color, radius: f32) -> Self {
        Self {
            color,
            radius: radius.max(0.0),
        }
    }
}

/// A single resolved visual style.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub fill: Option<Color>,
    /// Gradient fill, painted instead of `fill` (glass uses the solid color
    /// as its tint because the material owns the surface).
    pub gradient: Option<Gradient>,
    pub border_width: f32,
    pub border_color: Color,
    /// `[top-left, top-right, bottom-right, bottom-left]`.
    pub radius: [f32; 4],
    pub shadow: Option<Shadow>,
    /// Backdrop-blur material. `fill` stays the fallback tint.
    pub glass: Option<Glass>,
    /// Neon halo emitted behind the widget.
    pub glow: Option<Glow>,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            fill: None,
            gradient: None,
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            radius: [0.0; 4],
            shadow: None,
            glass: None,
            glow: None,
        }
    }
}

impl Look {
    pub fn fill(color: Color) -> Self {
        Self {
            fill: Some(color),
            ..Self::default()
        }
    }

    /// Gradient surface. `fill` is left empty; the gradient is the surface.
    pub fn gradient(gradient: Gradient) -> Self {
        Self {
            gradient: Some(gradient),
            ..Self::default()
        }
    }

    /// Translucent glass surface with an optional explicit tint.
    pub fn glass(blur_radius: f32, tint: Color) -> Self {
        Self {
            fill: Some(tint),
            glass: Some(Glass::new(blur_radius)),
            ..Self::default()
        }
    }

    /// Neon surface: a bright fill and a matching halo.
    pub fn neon(fill: Color, halo: Color, radius: f32) -> Self {
        Self {
            fill: Some(fill),
            glow: Some(Glow::new(halo, radius)),
            ..Self::default()
        }
    }

    pub fn with_border(mut self, width: f32, color: Color) -> Self {
        self.border_width = width;
        self.border_color = color;
        self
    }

    pub fn with_radius(mut self, radius: f32) -> Self {
        self.radius = [radius; 4];
        self
    }

    pub fn with_corners(mut self, corners: [f32; 4]) -> Self {
        self.radius = corners;
        self
    }

    pub fn with_shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }

    /// Paint a gradient instead of the solid fill.
    pub fn with_gradient(mut self, gradient: Gradient) -> Self {
        self.gradient = Some(gradient);
        self
    }

    /// Add a neon halo; keeps any existing glass/secondary shadow fields.
    pub fn with_glow(mut self, color: Color, radius: f32) -> Self {
        self.glow = Some(Glow::new(color, radius));
        self
    }

    /// Turn this look into a frosted-glass surface.
    pub fn with_glass(mut self, blur_radius: f32) -> Self {
        self.glass = Some(Glass::new(blur_radius));
        self
    }

    /// Use an explicit tint for the glass material instead of `fill`.
    pub fn with_glass_tint(mut self, blur_radius: f32, tint: Color) -> Self {
        self.glass = Some(Glass::new(blur_radius).tint(tint));
        self
    }

    fn is_visible(&self) -> bool {
        self.fill.is_some()
            || self.gradient.is_some()
            || self.border_width > 0.0
            || self.shadow.is_some()
            || self.glass.is_some()
            || self.glow.is_some()
    }
}

/// The looks of one part, selected by state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LookSet {
    pub idle: Look,
    pub hover: Option<Look>,
    pub pressed: Option<Look>,
    pub focused: Option<Look>,
    pub disabled: Option<Look>,
    pub checked: Option<Look>,
}

impl LookSet {
    pub fn idle(look: Look) -> Self {
        Self {
            idle: look,
            ..Self::default()
        }
    }

    pub fn hover(mut self, look: Look) -> Self {
        self.hover = Some(look);
        self
    }

    pub fn pressed(mut self, look: Look) -> Self {
        self.pressed = Some(look);
        self
    }

    pub fn focused(mut self, look: Look) -> Self {
        self.focused = Some(look);
        self
    }

    pub fn disabled(mut self, look: Look) -> Self {
        self.disabled = Some(look);
        self
    }

    pub fn checked(mut self, look: Look) -> Self {
        self.checked = Some(look);
        self
    }

    /// Resolve the part for a state. Precedence: disabled, checked, then the
    /// eased idle -> hover -> pressed chain, with focused as the final override.
    pub fn resolve(&self, state: WidgetState, hover_t: f32, press_t: f32) -> Look {
        if state.contains(WidgetState::DISABLED) {
            if let Some(look) = &self.disabled {
                return look.clone();
            }
            return self.idle.clone();
        }

        let base = if state.contains(WidgetState::CHECKED) {
            self.checked.as_ref().unwrap_or(&self.idle)
        } else {
            &self.idle
        };

        let mut resolved = base.clone();
        if let Some(hover) = &self.hover {
            resolved = mix_look(&resolved, hover, hover_t.clamp(0.0, 1.0));
        }
        if let Some(pressed) = &self.pressed {
            resolved = mix_look(&resolved, pressed, press_t.clamp(0.0, 1.0));
        }
        if state.contains(WidgetState::FOCUSED) {
            if let Some(focused) = &self.focused {
                resolved = focused.clone();
            }
        }
        resolved
    }
}

fn mix_look(a: &Look, b: &Look, t: f32) -> Look {
    let t = t.clamp(0.0, 1.0);
    Look {
        fill: mix_fill(a.fill, b.fill, t),
        gradient: mix_gradient(a.gradient.as_ref(), b.gradient.as_ref(), t),
        border_width: a.border_width + (b.border_width - a.border_width) * t,
        border_color: mix_color(a.border_color, b.border_color, t),
        radius: [
            a.radius[0] + (b.radius[0] - a.radius[0]) * t,
            a.radius[1] + (b.radius[1] - a.radius[1]) * t,
            a.radius[2] + (b.radius[2] - a.radius[2]) * t,
            a.radius[3] + (b.radius[3] - a.radius[3]) * t,
        ],
        shadow: if t < 0.5 {
            a.shadow.clone()
        } else {
            b.shadow.clone()
        },
        glass: mix_glass(a.glass.as_ref(), b.glass.as_ref(), t),
        glow: mix_glow(a.glow.as_ref(), b.glow.as_ref(), t),
    }
}

fn mix_glass(a: Option<&Glass>, b: Option<&Glass>, t: f32) -> Option<Glass> {
    match (a, b) {
        (Some(a), Some(b)) => Some(Glass {
            blur_radius: a.blur_radius + (b.blur_radius - a.blur_radius) * t,
            tint: mix_optional_color(a.tint, b.tint, t),
        }),
        (Some(a), None) => {
            let mut glass = a.clone();
            glass.tint = a.tint.map(|mut c| {
                c.a *= 1.0 - t;
                c
            });
            Some(glass)
        }
        (None, Some(b)) => {
            let mut glass = b.clone();
            glass.tint = b.tint.map(|mut c| {
                c.a *= t;
                c
            });
            Some(glass)
        }
        (None, None) => None,
    }
}

fn mix_glow(a: Option<&Glow>, b: Option<&Glow>, t: f32) -> Option<Glow> {
    match (a, b) {
        (Some(a), Some(b)) => Some(Glow {
            color: mix_color(a.color, b.color, t),
            radius: a.radius + (b.radius - a.radius) * t,
        }),
        (Some(a), None) => {
            let mut c = a.color;
            c.a *= 1.0 - t;
            Some(Glow {
                color: c,
                radius: a.radius,
            })
        }
        (None, Some(b)) => {
            let mut c = b.color;
            c.a *= t;
            Some(Glow {
                color: c,
                radius: b.radius,
            })
        }
        (None, None) => None,
    }
}

fn mix_optional_color(a: Option<Color>, b: Option<Color>, t: f32) -> Option<Color> {
    match (a, b) {
        (Some(a), Some(b)) => Some(mix_color(a, b, t)),
        (Some(a), None) => {
            let mut c = a;
            c.a *= 1.0 - t;
            Some(c)
        }
        (None, Some(b)) => {
            let mut c = b;
            c.a *= t;
            Some(c)
        }
        (None, None) => None,
    }
}

fn mix_fill(a: Option<Color>, b: Option<Color>, t: f32) -> Option<Color> {
    match (a, b) {
        (Some(a), Some(b)) => Some(mix_color(a, b, t)),
        (Some(a), None) => {
            let mut c = a;
            c.a *= 1.0 - t;
            Some(c)
        }
        (None, Some(b)) => {
            let mut c = b;
            c.a *= t;
            Some(c)
        }
        (None, None) => None,
    }
}

/// Cross-fade gradients during state easing. Matching geometry interpolates
/// every stop; mismatched geometry snaps at the midpoint (structural changes
/// do not have a meaningful pointwise interpolation).
fn mix_gradient(a: Option<&Gradient>, b: Option<&Gradient>, t: f32) -> Option<Gradient> {
    let t = t.clamp(0.0, 1.0);
    match (a, b) {
        (Some(a), Some(b)) => Some(lerp_gradient(a, b, t)),
        (Some(a), None) => {
            let mut g = a.clone();
            g.for_each_stop_mut(|stop| stop.color.a *= 1.0 - t);
            Some(g)
        }
        (None, Some(b)) => {
            let mut g = b.clone();
            g.for_each_stop_mut(|stop| stop.color.a *= t);
            Some(g)
        }
        (None, None) => None,
    }
}

fn lerp_gradient(a: &Gradient, b: &Gradient, t: f32) -> Gradient {
    match (a, b) {
        (Gradient::Linear(a), Gradient::Linear(b)) if a.stops.len() == b.stops.len() => {
            Gradient::Linear(LinearGradient {
                start: lerp_point(a.start, b.start, t),
                end: lerp_point(a.end, b.end, t),
                spread: a.spread,
                interp: a.interp,
                stops: lerp_stops(&a.stops, &b.stops, t),
                dither: a.dither,
            })
        }
        (Gradient::Radial(a), Gradient::Radial(b)) if a.stops.len() == b.stops.len() => {
            Gradient::Radial(RadialGradient {
                center: lerp_point(a.center, b.center, t),
                radius: a.radius + (b.radius - a.radius) * t,
                focal_radius: a.focal_radius + (b.focal_radius - a.focal_radius) * t,
                focal_center: lerp_point(a.focal_center, b.focal_center, t),
                spread: a.spread,
                interp: a.interp,
                stops: lerp_stops(&a.stops, &b.stops, t),
                dither: a.dither,
            })
        }
        (Gradient::Sweep(a), Gradient::Sweep(b)) if a.stops.len() == b.stops.len() => {
            Gradient::Sweep(SweepGradient {
                center: lerp_point(a.center, b.center, t),
                start_angle: a.start_angle + (b.start_angle - a.start_angle) * t,
                end_angle: a.end_angle + (b.end_angle - a.end_angle) * t,
                interp: a.interp,
                stops: lerp_stops(&a.stops, &b.stops, t),
                dither: a.dither,
            })
        }
        _ => {
            if t < 0.5 {
                a.clone()
            } else {
                b.clone()
            }
        }
    }
}

fn lerp_point(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn lerp_stops(a: &[GradientStop], b: &[GradientStop], t: f32) -> Vec<GradientStop> {
    a.iter()
        .zip(b.iter())
        .map(|(a, b)| GradientStop {
            offset: a.offset + (b.offset - a.offset) * t,
            color: mix_color(a.color, b.color, t),
        })
        .collect()
}

fn mix_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

/// Three style parts shared by every kind. Widgets use the parts they need:
/// panels use `surface`, bars use `surface` as track and `accent` as fill,
/// labels use `text`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetStyle {
    pub surface: LookSet,
    pub accent: LookSet,
    pub text: LookSet,
}

impl WidgetStyle {
    pub fn new(surface: Look, accent: Look, text: Look) -> Self {
        Self {
            surface: LookSet::idle(surface),
            accent: LookSet::idle(accent),
            text: LookSet::idle(text),
        }
    }
}

/// How a parent places a child.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    pub padding: Edges,
    pub align: Align,
    /// Main-axis flex weight for row/column children. 0 = intrinsic size.
    pub fill: f32,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            padding: Edges::ZERO,
            align: Align::Fill,
            fill: 0.0,
        }
    }
}

impl Slot {
    pub fn fill(weight: f32) -> Self {
        Self {
            fill: weight.max(0.0),
            ..Self::default()
        }
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn padding(mut self, padding: Edges) -> Self {
        self.padding = padding;
        self
    }
}

/// One widget in the tree.
#[derive(Debug, Clone)]
pub struct WidgetNode {
    pub kind: WidgetKind,
    pub parent: Option<WidgetId>,
    pub children: Vec<WidgetId>,
    pub slot: Slot,
    /// Inset applied to this node's own content (text/bar/children).
    pub padding: Edges,
    /// Space between children of a row/column.
    pub gap: f32,
    pub style: WidgetStyle,
    pub state: WidgetState,
    pub visibility: Visibility,
    pub direction: Direction,
    pub opacity: f32,
    /// Absolute rectangle after arrange, in tree coordinates.
    pub rect: Rect,
    /// Desired size from the last measure pass.
    pub desired: Size,
    pub(crate) measure_dirty: bool,
    pub(crate) arrange_dirty: bool,
    pub(crate) measured: bool,
    /// Available size the cached `desired` was measured at (B8#4:
    /// a clean cache must not survive a viewport change).
    pub(crate) measured_available: Size,
    /// Eased 0..1 state amounts, advanced by [`WidgetTree::animate`].
    pub(crate) hover_t: f32,
    pub(crate) press_t: f32,
}

impl WidgetNode {
    fn new(kind: WidgetKind) -> Self {
        Self {
            kind,
            parent: None,
            children: Vec::new(),
            slot: Slot::default(),
            padding: Edges::ZERO,
            gap: 0.0,
            style: WidgetStyle::default(),
            state: WidgetState::empty(),
            visibility: Visibility::Visible,
            direction: Direction::Inherit,
            opacity: 1.0,
            rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            desired: Size::ZERO,
            measure_dirty: true,
            arrange_dirty: true,
            measured: false,
            measured_available: Size::ZERO,
            hover_t: 0.0,
            press_t: 0.0,
        }
    }
}

#[derive(Debug, Clone)]
struct SlotEntry {
    generation: u32,
    node: Option<WidgetNode>,
}

/// A retained widget tree with generation-checked handles.
#[derive(Debug, Clone)]
pub struct WidgetTree {
    slots: Vec<SlotEntry>,
    free: Vec<u32>,
    root: WidgetId,
    hovered: Option<WidgetId>,
    pressed: Option<WidgetId>,
    /// Target of the current Enter/Space press (B8#11: release goes
    /// to the pressed node even if focus moved meanwhile).
    key_press_target: Option<WidgetId>,
    focused: Option<WidgetId>,
    pointer: Point,
}

impl WidgetTree {
    /// Create a tree with a single root node.
    pub fn new(root: WidgetKind) -> Self {
        let mut node = WidgetNode::new(root);
        node.measure_dirty = true;
        node.arrange_dirty = true;
        Self {
            slots: vec![SlotEntry {
                generation: 0,
                node: Some(node),
            }],
            free: Vec::new(),
            root: WidgetId {
                index: 0,
                generation: 0,
            },
            hovered: None,
            pressed: None,
            key_press_target: None,
            focused: None,
            pointer: Point::ZERO,
        }
    }

    pub fn root(&self) -> WidgetId {
        self.root
    }

    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.node.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Resolve a handle; `None` after the node was removed.
    pub fn get(&self, id: WidgetId) -> Option<&WidgetNode> {
        self.slots
            .get(id.index as usize)
            .filter(|slot| slot.generation == id.generation)
            .and_then(|slot| slot.node.as_ref())
    }

    pub fn get_mut(&mut self, id: WidgetId) -> Option<&mut WidgetNode> {
        self.slots
            .get_mut(id.index as usize)
            .filter(|slot| slot.generation == id.generation)
            .and_then(|slot| slot.node.as_mut())
    }

    /// Add a child at the end of `parent`'s children.
    ///
    /// # Panics
    /// Panics when `parent` is not a live handle in this tree.
    pub fn add(&mut self, parent: WidgetId, kind: WidgetKind) -> WidgetId {
        assert!(
            self.get(parent).is_some(),
            "WidgetTree::add: dead parent handle"
        );
        let id = self.alloc(kind);
        if let Some(node) = self.get_mut(parent) {
            node.children.push(id);
        }
        if let Some(node) = self.get_mut(id) {
            node.parent = Some(parent);
        }
        self.invalidate_layout(parent);
        id
    }

    fn alloc(&mut self, kind: WidgetKind) -> WidgetId {
        let node = WidgetNode::new(kind);
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.generation = slot.generation.wrapping_add(1);
            slot.node = Some(node);
            WidgetId {
                index,
                generation: slot.generation,
            }
        } else {
            let index = self.slots.len() as u32;
            self.slots.push(SlotEntry {
                generation: 0,
                node: Some(node),
            });
            WidgetId {
                index,
                generation: 0,
            }
        }
    }

    /// Remove a node and its subtree. The root cannot be removed.
    pub fn remove(&mut self, id: WidgetId) -> bool {
        if id == self.root || self.get(id).is_none() {
            return false;
        }
        let parent = self.get(id).and_then(|node| node.parent);
        if let Some(parent) = parent {
            if let Some(node) = self.get_mut(parent) {
                node.children.retain(|child| *child != id);
            }
            self.invalidate_layout(parent);
        }

        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            if let Some(node) = self.get(current) {
                stack.extend(node.children.iter().copied());
            }
            if self.hovered.map(|h| h == current).unwrap_or(false) {
                self.hovered = None;
            }
            if self.pressed.map(|p| p == current).unwrap_or(false) {
                self.pressed = None;
            }
            if self.focused.map(|f| f == current).unwrap_or(false) {
                self.focused = None;
            }
            let index = current.index as usize;
            if let Some(slot) = self.slots.get_mut(index) {
                if slot.generation == current.generation && slot.node.is_some() {
                    slot.node = None;
                    slot.generation = slot.generation.wrapping_add(1);
                    self.free.push(current.index);
                }
            }
        }
        true
    }

    pub fn children(&self, id: WidgetId) -> &[WidgetId] {
        self.get(id)
            .map(|node| node.children.as_slice())
            .unwrap_or(&[])
    }

    pub fn hovered(&self) -> Option<WidgetId> {
        self.hovered
    }

    pub fn pressed(&self) -> Option<WidgetId> {
        self.pressed
    }

    pub fn focused(&self) -> Option<WidgetId> {
        self.focused
    }

    /// Last pointer position seen by [`WidgetTree::handle`].
    pub fn pointer(&self) -> Point {
        self.pointer
    }

    /// Set a single state bit. `DISABLED`, `FOCUSABLE`, `NO_HIT`, `CLIP` and
    /// `CHECKED` are application-owned; hover/press/focus are managed by
    /// [`WidgetTree::handle`].
    pub fn set_flag(&mut self, id: WidgetId, flag: WidgetState, on: bool) {
        // R-036: interactive flags route through their setters so the
        // tree's hovered/pressed/focused fields stay in sync with
        // node state (a raw state write desynchronizes them).
        if flag.bits() == WidgetState::FOCUSED.bits() {
            if on {
                let _ = self.set_focus(Some(id));
            } else if self.focused == Some(id) {
                let _ = self.set_focus(None);
            }
            return;
        }
        if flag.bits() == WidgetState::PRESSED.bits() {
            self.set_pressed(if on { Some(id) } else { None });
            return;
        }
        if flag.bits() == WidgetState::HOVERED.bits() {
            if on {
                let _ = self.set_hover(Some(id), None);
            } else if self.hovered == Some(id) {
                let _ = self.set_hover(None, None);
            } else if let Some(node) = self.get_mut(id) {
                node.state = node.state.remove(WidgetState::HOVERED);
            }
            return;
        }
        if let Some(node) = self.get_mut(id) {
            node.state = node.state.set(flag, on);
        }
        if on && flag.bits() == WidgetState::DISABLED.bits() {
            if self.focused == Some(id) {
                let _ = self.set_focus(None);
            }
            if self.pressed == Some(id) {
                self.set_pressed(None);
            }
            if self.hovered == Some(id) {
                let _ = self.set_hover(None, None);
            }
        }
    }

    pub fn set_visibility(&mut self, id: WidgetId, visibility: Visibility) {
        let old = match self.get(id) {
            Some(node) if node.visibility != visibility => node.visibility,
            _ => return,
        };
        if let Some(node) = self.get_mut(id) {
            node.visibility = visibility;
        }
        // Hidden keeps its slot; collapsed changes both passes.
        if old == Visibility::Collapsed || visibility == Visibility::Collapsed {
            self.invalidate_layout(id);
        }
    }

    pub fn set_direction(&mut self, id: WidgetId, direction: Direction) {
        if let Some(node) = self.get_mut(id) {
            if node.direction != direction {
                node.direction = direction;
                self.invalidate_layout(id);
            }
        }
    }

    pub fn set_gap(&mut self, id: WidgetId, gap: f32) {
        if let Some(node) = self.get_mut(id) {
            let gap = gap.max(0.0);
            if node.gap != gap {
                node.gap = gap;
                self.invalidate_layout(id);
            }
        }
    }

    pub fn set_padding(&mut self, id: WidgetId, padding: Edges) {
        if let Some(node) = self.get_mut(id) {
            if node.padding != padding {
                node.padding = padding;
                self.invalidate_layout(id);
            }
        }
    }

    pub fn set_slot(&mut self, id: WidgetId, slot: Slot) {
        if let Some(node) = self.get_mut(id) {
            if node.slot != slot {
                node.slot = slot;
                self.invalidate_layout(id);
            }
        }
    }

    pub fn set_style(&mut self, id: WidgetId, style: WidgetStyle) {
        if let Some(node) = self.get_mut(id) {
            node.style = style;
        }
    }

    pub fn set_opacity(&mut self, id: WidgetId, opacity: f32) {
        if let Some(node) = self.get_mut(id) {
            node.opacity = opacity.clamp(0.0, 1.0);
        }
    }

    /// Replace the text of a label or button. Returns false for other kinds.
    pub fn set_text(&mut self, id: WidgetId, text: impl Into<String>) -> bool {
        let text = text.into();
        let changed = match self.get_mut(id) {
            Some(node) => match &mut node.kind {
                WidgetKind::Label(spec) | WidgetKind::Button(spec) => {
                    if spec.text == text {
                        false
                    } else {
                        spec.text = text;
                        true
                    }
                }
                _ => return false,
            },
            None => return false,
        };
        if changed {
            self.invalidate_layout(id);
        }
        changed
    }

    /// Set a bar value (paint-only). Returns false for other kinds.
    pub fn set_value(&mut self, id: WidgetId, value: f32) -> bool {
        match self.get_mut(id) {
            Some(node) => match &mut node.kind {
                WidgetKind::Bar(spec) => {
                    spec.value = value.clamp(0.0, 1.0);
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    /// Update the text colour of a label/button.
    pub fn set_text_color(&mut self, id: WidgetId, color: Color) -> bool {
        match self.get_mut(id) {
            Some(node) => match &mut node.kind {
                WidgetKind::Label(spec) | WidgetKind::Button(spec) => {
                    spec.color = color;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    /// True when the node and all its ancestors are visible.
    pub fn is_shown(&self, id: WidgetId) -> bool {
        let mut current = Some(id);
        while let Some(node_id) = current {
            let Some(node) = self.get(node_id) else {
                return false;
            };
            if node.visibility != Visibility::Visible {
                return false;
            }
            current = node.parent;
        }
        true
    }

    /// True when neither the node nor an ancestor is disabled.
    pub fn is_enabled(&self, id: WidgetId) -> bool {
        let mut current = Some(id);
        while let Some(node_id) = current {
            let Some(node) = self.get(node_id) else {
                return false;
            };
            if node.state.contains(WidgetState::DISABLED) {
                return false;
            }
            current = node.parent;
        }
        true
    }

    /// Resolve inherited writing direction.
    pub fn is_rtl(&self, id: WidgetId) -> bool {
        let mut current = Some(id);
        while let Some(node_id) = current {
            let Some(node) = self.get(node_id) else {
                return false;
            };
            match node.direction {
                Direction::Ltr => return false,
                Direction::Rtl => return true,
                Direction::Inherit => current = node.parent,
            }
        }
        false
    }

    /// True when `ancestor` is `id` or one of its ancestors.
    pub fn is_inside(&self, id: WidgetId, ancestor: WidgetId) -> bool {
        let mut current = Some(id);
        while let Some(node_id) = current {
            if node_id == ancestor {
                return true;
            }
            current = self.get(node_id).and_then(|node| node.parent);
        }
        false
    }

    /// Mark layout dirty from `id` to the root.
    ///
    /// This intentionally does not stop at an already-dirty node: a collapsed
    /// child is skipped by measure and may still carry its dirty bit while its
    /// parent is clean, so a stop would leave the parent's cached size stale.
    pub(crate) fn invalidate_layout(&mut self, id: WidgetId) {
        let mut current = Some(id);
        while let Some(node_id) = current {
            let Some(node) = self.get_mut(node_id) else {
                break;
            };
            node.measure_dirty = true;
            node.arrange_dirty = true;
            node.measured = false;
            current = node.parent;
        }
    }

    /// Advance eased hover/press amounts. Returns true while anything moves.
    pub fn animate(&mut self, dt_seconds: f32) -> bool {
        let dt = dt_seconds.max(0.0);
        let rate = 14.0;
        let blend = 1.0 - (-rate * dt).exp();
        let mut moving = false;
        for entry in &mut self.slots {
            let Some(node) = entry.node.as_mut() else {
                continue;
            };
            let hover_target = if node.state.contains(WidgetState::HOVERED) {
                1.0
            } else {
                0.0
            };
            let press_target = if node.state.contains(WidgetState::PRESSED) {
                1.0
            } else {
                0.0
            };
            let hover = node.hover_t + (hover_target - node.hover_t) * blend;
            let press = node.press_t + (press_target - node.press_t) * blend;
            let hover = if (hover - hover_target).abs() < 0.001 {
                hover_target
            } else {
                hover
            };
            let press = if (press - press_target).abs() < 0.001 {
                press_target
            } else {
                press
            };
            if (hover - node.hover_t).abs() > f32::EPSILON
                || (press - node.press_t).abs() > f32::EPSILON
            {
                moving = true;
            }
            node.hover_t = hover;
            node.press_t = press;
        }
        moving
    }

    /// Eased hover amount in `0..=1` for a node.
    pub fn hover_amount(&self, id: WidgetId) -> f32 {
        self.get(id).map(|node| node.hover_t).unwrap_or(0.0)
    }

    /// Eased press amount in `0..=1` for a node.
    pub fn press_amount(&self, id: WidgetId) -> f32 {
        self.get(id).map(|node| node.press_t).unwrap_or(0.0)
    }

    /// Copy retained interaction state from an older tree onto matching ids.
    ///
    /// Used when an embedding layer replaces its retained template (new
    /// revision) without wanting hover/focus/press to visibly reset: ids that
    /// survive structurally keep their eased amounts and state bits.
    pub fn adopt_interaction_from(&mut self, old: &WidgetTree) {
        // Iterate by index so the borrowed `old` lookup stays immutable.
        for index in 0..self.slots.len() {
            let generation = self.slots[index].generation;
            if self.slots[index].node.is_none() {
                continue;
            }
            let id = WidgetId {
                index: index as u32,
                generation,
            };
            let Some(source) = old.get(id) else { continue };
            let Some(node) = self.slots[index].node.as_mut() else {
                continue;
            };
            node.hover_t = source.hover_t;
            node.press_t = source.press_t;
            node.state = node
                .state
                .set(
                    WidgetState::HOVERED,
                    source.state.contains(WidgetState::HOVERED),
                )
                .set(
                    WidgetState::PRESSED,
                    source.state.contains(WidgetState::PRESSED),
                )
                .set(
                    WidgetState::FOCUSED,
                    source.state.contains(WidgetState::FOCUSED),
                );
        }
        if old
            .hovered
            .map(|id| self.get(id).is_some())
            .unwrap_or(false)
        {
            self.hovered = old.hovered;
        }
        if old
            .pressed
            .map(|id| self.get(id).is_some())
            .unwrap_or(false)
        {
            self.pressed = old.pressed;
        }
        if old
            .focused
            .map(|id| self.get(id).is_some())
            .unwrap_or(false)
        {
            self.focused = old.focused;
        }
        self.pointer = old.pointer;
    }

    /// Number of nodes whose layout is dirty (diagnostics/test hook).
    pub fn dirty_count(&self) -> usize {
        self.slots
            .iter()
            .filter_map(|slot| slot.node.as_ref())
            .filter(|node| node.measure_dirty || node.arrange_dirty)
            .count()
    }
}

/// Point-in-rounded-rectangle test used by hit-testing.
pub fn rounded_rect_contains(rect: Rect, radii: [f32; 4], point: Point) -> bool {
    if !rect.contains(point.x, point.y) {
        return false;
    }
    let half = rect.width.min(rect.height) * 0.5;
    let [tl, tr, br, bl] = radii.map(|r| r.max(0.0).min(half));
    let left = point.x - rect.x;
    let right = rect.right() - point.x;
    let top = point.y - rect.y;
    let bottom = rect.bottom() - point.y;

    if left < tl && top < tl {
        let dx = left - tl;
        let dy = top - tl;
        return dx * dx + dy * dy <= tl * tl;
    }
    if right < tr && top < tr {
        let dx = right - tr;
        let dy = top - tr;
        return dx * dx + dy * dy <= tr * tr;
    }
    if right < br && bottom < br {
        let dx = right - br;
        let dy = bottom - br;
        return dx * dx + dy * dy <= br * br;
    }
    if left < bl && bottom < bl {
        let dx = left - bl;
        let dy = bottom - bl;
        return dx * dx + dy * dy <= bl * bl;
    }
    true
}

#[cfg(test)]
mod tests;
