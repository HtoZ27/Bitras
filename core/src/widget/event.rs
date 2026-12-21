//! Pointer, wheel and keyboard dispatch.
//!
//! Events target the topmost hit widget and bubble to the root, like Raven's
//! `rvn_widget_dispatch_event`. A press captures the pointer, so a release
//! outside the widget still reaches it and does not produce a click. Hover is
//! tracked on the target and its ancestors (Raven's `RVN_WF_HOVERED` means
//! "the cursor is over the widget or a descendant").

use crate::geometry::Rect;

use super::{rounded_rect_contains, Point, WidgetId, WidgetState, WidgetTree};

/// A logical key used by the widget core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Tab,
    Enter,
    Space,
    Escape,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    /// Any key the core does not consume.
    Other,
}

/// An input event in tree coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputEvent {
    PointerMoved(Point),
    PointerLeft,
    PointerPressed { position: Point, button: u8 },
    PointerReleased { position: Point, button: u8 },
    Wheel { position: Point, delta: (f32, f32) },
    KeyPressed(Key),
    KeyReleased(Key),
    FocusNext,
    FocusPrev,
}

/// Whether an event is being delivered to its target or bubbling to an
/// ancestor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventPhase {
    Target,
    Bubble,
}

/// What happened, for the host to map onto its own message type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetEventKind {
    HoverEnter,
    HoverLeave,
    Press,
    Release,
    Click,
    Wheel,
    Focus,
    Blur,
    Activate,
}

/// One delivered event. `target` is the widget the interaction began on;
/// `current` is the node at this step of the bubble chain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidgetEvent {
    pub target: WidgetId,
    pub current: WidgetId,
    pub phase: EventPhase,
    pub kind: WidgetEventKind,
    pub position: Option<Point>,
    pub keyboard: bool,
    /// Pointer button for press/release/click (1 = primary; B8#13).
    pub button: u8,
    /// Wheel delta for `Wheel` events (B8#13); (0, 0) otherwise.
    pub wheel_delta: (f32, f32),
}

/// Result of [`WidgetTree::handle`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventResult {
    pub handled: bool,
    /// The tree changed visibly; the host should schedule a frame.
    pub repaint: bool,
    pub events: Vec<WidgetEvent>,
}

impl EventResult {
    fn untouched() -> Self {
        Self::default()
    }
}

impl WidgetTree {
    /// Dispatch one input event and return the events the host should act on.
    pub fn handle(&mut self, event: &InputEvent) -> EventResult {
        match *event {
            InputEvent::PointerMoved(position) => {
                self.pointer = position;
                let target = self.hit_test(position);
                self.set_hover(target, Some(position))
            }
            InputEvent::PointerLeft => self.set_hover(None, None),
            InputEvent::PointerPressed { position, button } => {
                // B8#13: only the primary button (1) drives press/click.
                if button != 1 {
                    return EventResult::untouched();
                }
                self.pointer = position;
                let Some(target) = self.hit_test(position) else {
                    return EventResult::untouched();
                };
                if !self.is_enabled(target) {
                    return EventResult {
                        handled: true,
                        repaint: false,
                        events: Vec::new(),
                    };
                }
                let mut events = Vec::new();
                if self
                    .get(target)
                    .map(|node| node.state.contains(WidgetState::FOCUSABLE))
                    .unwrap_or(false)
                {
                    let focus = self.set_focus(Some(target));
                    events.extend(focus.events);
                }
                self.set_pressed(Some(target));
                let mut press = self.bubble(WidgetEventKind::Press, target, Some(position), false);
                for e in &mut press {
                    e.button = button;
                }
                events.extend(press);
                EventResult {
                    handled: true,
                    repaint: true,
                    events,
                }
            }
            InputEvent::PointerReleased { position, button } => {
                if button != 1 {
                    return EventResult::untouched();
                }
                self.pointer = position;
                let Some(target) = self.pressed else {
                    return EventResult::untouched();
                };
                self.set_pressed(None);
                let mut events =
                    self.bubble(WidgetEventKind::Release, target, Some(position), false);
                for e in &mut events {
                    e.button = button;
                }
                let clicked = self.hit_test(position) == Some(target) && self.is_enabled(target);
                if clicked {
                    let mut click =
                        self.bubble(WidgetEventKind::Click, target, Some(position), false);
                    for e in &mut click {
                        e.button = button;
                    }
                    events.extend(click);
                }
                EventResult {
                    handled: true,
                    repaint: true,
                    events,
                }
            }
            InputEvent::Wheel { position, delta } => {
                self.pointer = position;
                let Some(target) = self.hit_test(position) else {
                    return EventResult::untouched();
                };
                // B8#13: the delta rides the delivered events.
                let mut events = self.bubble(WidgetEventKind::Wheel, target, Some(position), false);
                for e in &mut events {
                    e.wheel_delta = delta;
                }
                EventResult {
                    handled: true,
                    repaint: false,
                    events,
                }
            }
            InputEvent::KeyPressed(key) => self.handle_key(key, true),
            InputEvent::KeyReleased(key) => self.handle_key(key, false),
            InputEvent::FocusNext => self.focus_step(true),
            InputEvent::FocusPrev => self.focus_step(false),
        }
    }

    fn handle_key(&mut self, key: Key, pressed: bool) -> EventResult {
        match key {
            Key::Tab if pressed => self.focus_step(true),
            Key::Escape if pressed => {
                let result = self.set_focus(None);
                EventResult {
                    handled: true,
                    repaint: result.repaint,
                    events: result.events,
                }
            }
            Key::Enter | Key::Space => {
                if pressed {
                    let Some(target) = self.focused else {
                        return EventResult::untouched();
                    };
                    if !self.is_enabled(target) || self.get(target).is_none() {
                        return EventResult::untouched();
                    }
                    // R-036/B8#11: activation (Click/Activate) fires on
                    // release, delivered to the pressed node even if
                    // focus moved meanwhile.
                    self.key_press_target = Some(target);
                    self.set_pressed(Some(target));
                    EventResult {
                        handled: true,
                        repaint: true,
                        events: self.bubble(WidgetEventKind::Press, target, None, true),
                    }
                } else {
                    let Some(target) = self.key_press_target.take().or(self.focused) else {
                        return EventResult::untouched();
                    };
                    if self.get(target).is_none() {
                        return EventResult::untouched();
                    }
                    if self.pressed == Some(target) {
                        self.set_pressed(None);
                    }
                    let mut events = self.bubble(WidgetEventKind::Release, target, None, true);
                    if self.focused == Some(target) && self.is_enabled(target) {
                        events.extend(self.bubble(WidgetEventKind::Click, target, None, true));
                        events.extend(self.bubble(WidgetEventKind::Activate, target, None, true));
                    }
                    EventResult {
                        handled: true,
                        repaint: true,
                        events,
                    }
                }
            }
            _ => EventResult::untouched(),
        }
    }

    /// Topmost widget at `point`, or `None` where the window should let the
    /// pointer through.
    pub fn hit_test(&self, point: Point) -> Option<WidgetId> {
        self.hit_node(self.root, point, None)
    }

    fn hit_node(&self, id: WidgetId, point: Point, clip: Option<Rect>) -> Option<WidgetId> {
        let node = self.get(id)?;
        if node.visibility != super::Visibility::Visible {
            return None;
        }
        let clip = if node.state.contains(WidgetState::CLIP) {
            match clip {
                Some(parent) => Some(parent.intersect(node.rect)?),
                None => Some(node.rect),
            }
        } else {
            clip
        };
        if let Some(clip) = clip {
            if !clip.contains(point.x, point.y) {
                return None;
            }
        }
        if !node.rect.contains(point.x, point.y) {
            return None;
        }

        for child in node.children.iter().rev() {
            if let Some(hit) = self.hit_node(*child, point, clip) {
                return Some(hit);
            }
        }

        if node.state.contains(WidgetState::NO_HIT) {
            return None;
        }
        let look = node
            .style
            .surface
            .resolve(node.state, node.hover_t, node.press_t);
        if rounded_rect_contains(node.rect, look.radius, point) {
            Some(id)
        } else {
            None
        }
    }

    /// Rectangles that should accept pointer input, merged and clipped.
    ///
    /// A window shape (X11 `ShapeInput`, Wayland input regions) can be built
    /// from these; widgets marked `NO_HIT` and their holes are absent, which is
    /// the click-through contract used by conky/eww panels.
    pub fn input_region(&self) -> Vec<Rect> {
        let mut rects = Vec::new();
        self.collect_input(self.root, None, &mut rects);
        merge_rects(rects)
    }

    fn collect_input(&self, id: WidgetId, clip: Option<Rect>, out: &mut Vec<Rect>) {
        let Some(node) = self.get(id) else { return };
        if node.visibility != super::Visibility::Visible {
            return;
        }
        let clip = if node.state.contains(WidgetState::CLIP) {
            match clip {
                Some(parent) => match parent.intersect(node.rect) {
                    Some(rect) => Some(rect),
                    None => return,
                },
                None => Some(node.rect),
            }
        } else {
            clip
        };
        if node.state.contains(WidgetState::NO_HIT) {
            for child in &node.children {
                self.collect_input(*child, clip, out);
            }
            return;
        }
        let rect = match clip {
            Some(clip) => match clip.intersect(node.rect) {
                Some(rect) => rect,
                None => return,
            },
            None => node.rect,
        };
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        // B8#12: rounded corners decompose into axis-aligned strips
        // approximating `rounded_rect_contains` (hit_test), so points
        // inside the corner arc stay hit and only the outer corner
        // area is click-through.
        let look = node
            .style
            .surface
            .resolve(node.state, node.hover_t, node.press_t);
        let mut pieces = rounded_rect_pieces(rect, look.radius);
        // R-036: NO_HIT children punch holes in this node's rect
        // (their own hit children are collected below and re-added).
        for child in &node.children {
            let Some(child_node) = self.get(*child) else {
                continue;
            };
            if child_node.visibility != super::Visibility::Visible
                || !child_node.state.contains(WidgetState::NO_HIT)
            {
                continue;
            }
            let hole = match clip {
                Some(clip) => clip.intersect(child_node.rect),
                None => Some(child_node.rect),
            };
            if let Some(hole) = hole {
                pieces = subtract_rect(pieces, hole);
            }
        }
        out.extend(pieces);
        for child in &node.children {
            self.collect_input(*child, clip, out);
        }
    }

    pub(crate) fn set_hover(
        &mut self,
        target: Option<WidgetId>,
        position: Option<Point>,
    ) -> EventResult {
        if self.hovered == target {
            return EventResult::untouched();
        }
        let mut events = Vec::new();
        let mut repaint = false;

        if let Some(old) = self.hovered {
            if self.get(old).is_some() {
                for node_id in self.path_to_root(old) {
                    if let Some(node) = self.get_mut(node_id) {
                        node.state = node.state.remove(WidgetState::HOVERED);
                    }
                }
                events.push(WidgetEvent {
                    target: old,
                    current: old,
                    phase: EventPhase::Target,
                    kind: WidgetEventKind::HoverLeave,
                    position,
                    keyboard: false,
                    button: 0,
                    wheel_delta: (0.0, 0.0),
                });
                repaint = true;
            }
        }

        if let Some(new) = target {
            for node_id in self.path_to_root(new) {
                if let Some(node) = self.get_mut(node_id) {
                    node.state = node.state.insert(WidgetState::HOVERED);
                }
            }
            events.push(WidgetEvent {
                target: new,
                current: new,
                phase: EventPhase::Target,
                kind: WidgetEventKind::HoverEnter,
                position,
                keyboard: false,
                button: 0,
                wheel_delta: (0.0, 0.0),
            });
            repaint = true;
        }

        self.hovered = target;
        EventResult {
            handled: repaint,
            repaint,
            events,
        }
    }

    pub(crate) fn set_pressed(&mut self, target: Option<WidgetId>) {
        if let Some(old) = self.pressed {
            if let Some(node) = self.get_mut(old) {
                node.state = node.state.remove(WidgetState::PRESSED);
            }
        }
        if let Some(new) = target {
            if let Some(node) = self.get_mut(new) {
                node.state = node.state.insert(WidgetState::PRESSED);
            }
        }
        self.pressed = target;
    }

    fn field(&self, id: WidgetId) -> Option<&super::WidgetNode> {
        self.get(id)
    }

    /// Change focus; emits Blur then Focus.
    pub fn set_focus(&mut self, target: Option<WidgetId>) -> EventResult {
        // B8#10: a dead/invisible/non-focusable/disabled target is
        // coerced to None instead of being focused + announced.
        let target = target.filter(|id| {
            self.get(*id).is_some_and(|node| {
                node.visibility == super::Visibility::Visible
                    && node.state.contains(WidgetState::FOCUSABLE)
            }) && self.is_enabled(*id)
        });
        if self.focused == target {
            return EventResult::untouched();
        }
        let mut events = Vec::new();
        if let Some(old) = self.focused {
            if let Some(node) = self.get_mut(old) {
                node.state = node.state.remove(WidgetState::FOCUSED);
            }
            events.push(WidgetEvent {
                target: old,
                current: old,
                phase: EventPhase::Target,
                kind: WidgetEventKind::Blur,
                position: None,
                keyboard: true,
                button: 0,
                wheel_delta: (0.0, 0.0),
            });
        }
        if let Some(new) = target {
            if let Some(node) = self.get_mut(new) {
                node.state = node.state.insert(WidgetState::FOCUSED);
            }
            events.push(WidgetEvent {
                target: new,
                current: new,
                phase: EventPhase::Target,
                kind: WidgetEventKind::Focus,
                position: None,
                keyboard: true,
                button: 0,
                wheel_delta: (0.0, 0.0),
            });
        }
        self.focused = target;
        EventResult {
            handled: true,
            repaint: true,
            events,
        }
    }

    fn focus_step(&mut self, forward: bool) -> EventResult {
        let order = self.focus_order();
        if order.is_empty() {
            return self.set_focus(None);
        }
        let index = self
            .focused
            .and_then(|focused| order.iter().position(|id| *id == focused));
        let next = match (index, forward) {
            (Some(index), true) => (index + 1) % order.len(),
            (Some(index), false) => (index + order.len() - 1) % order.len(),
            (None, true) => 0,
            (None, false) => order.len() - 1,
        };
        self.set_focus(Some(order[next]))
    }

    fn focus_order(&self) -> Vec<WidgetId> {
        let mut order = Vec::new();
        self.collect_focus(self.root, &mut order);
        order
    }

    fn collect_focus(&self, id: WidgetId, out: &mut Vec<WidgetId>) {
        let Some(node) = self.get(id) else { return };
        if node.visibility != super::Visibility::Visible {
            return;
        }
        if node.state.contains(WidgetState::FOCUSABLE) && self.is_enabled(id) {
            out.push(id);
        }
        for child in &node.children {
            self.collect_focus(*child, out);
        }
    }

    fn path_to_root(&self, id: WidgetId) -> Vec<WidgetId> {
        let mut path = Vec::new();
        let mut current = Some(id);
        while let Some(node_id) = current {
            path.push(node_id);
            current = self.field(node_id).and_then(|node| node.parent);
        }
        path
    }

    fn bubble(
        &self,
        kind: WidgetEventKind,
        target: WidgetId,
        position: Option<Point>,
        keyboard: bool,
    ) -> Vec<WidgetEvent> {
        let mut events = Vec::new();
        let mut current = Some(target);
        let mut first = true;
        while let Some(node_id) = current {
            let Some(node) = self.get(node_id) else { break };
            events.push(WidgetEvent {
                target,
                current: node_id,
                phase: if first {
                    EventPhase::Target
                } else {
                    EventPhase::Bubble
                },
                kind,
                position,
                keyboard,
                button: 0,
                wheel_delta: (0.0, 0.0),
            });
            first = false;
            current = node.parent;
        }
        events
    }
}

/// Decompose a rounded rectangle into axis-aligned rectangles that
/// approximate [`rounded_rect_contains`] (B8#12). The central bands
/// cover the full-width/full-height middle, and each corner quarter
/// disk is approximated with vertical strips sampled at slice centers.
fn rounded_rect_pieces(rect: Rect, radii: [f32; 4]) -> Vec<Rect> {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return Vec::new();
    }
    let max_r = rect.width.min(rect.height) * 0.5;
    let sane = |v: f32| {
        if v.is_finite() && v > 0.0 {
            v.min(max_r)
        } else {
            0.0
        }
    };
    let [tl, tr, br, bl] = [
        sane(radii[0]),
        sane(radii[1]),
        sane(radii[2]),
        sane(radii[3]),
    ];
    let mut out = Vec::new();
    // Full-width horizontal band between the top and bottom corners.
    let top_cover = tl.max(tr);
    let bottom_cover = bl.max(br);
    if rect.height > top_cover + bottom_cover {
        out.push(Rect::new(
            rect.x,
            rect.y + top_cover,
            rect.width,
            rect.height - top_cover - bottom_cover,
        ));
    }
    // Full-height vertical band between the left and right corners.
    let left_cover = tl.max(bl);
    let right_cover = tr.max(br);
    if rect.width > left_cover + right_cover {
        out.push(Rect::new(
            rect.x + left_cover,
            rect.y,
            rect.width - left_cover - right_cover,
            rect.height,
        ));
    }
    // Corner quarter disks: slice along the radius axis and keep the
    // strip height implied by the circle at the slice midpoint.
    let mut add_corner = |cx: f32, cy: f32, r: f32, dir_x: f32, dir_y: f32| {
        if r <= 0.01 {
            return;
        }
        let steps = ((r * 2.0).ceil() as usize).clamp(2, 16);
        let step = r / steps as f32;
        for i in 0..steps {
            let offset = (i as f32 + 0.5) * step;
            let dx = offset.min(r);
            let reach = (r * r - dx * dx).max(0.0).sqrt();
            if reach <= 0.0 {
                continue;
            }
            let x = if dir_x < 0.0 {
                cx - (i + 1) as f32 * step
            } else {
                cx + i as f32 * step
            };
            let y = if dir_y < 0.0 { cy - reach } else { cy };
            out.push(Rect::new(x, y, step, reach));
        }
    };
    add_corner(rect.x + tl, rect.y + tl, tl, -1.0, -1.0);
    add_corner(rect.right() - tr, rect.y + tr, tr, 1.0, -1.0);
    add_corner(rect.right() - br, rect.bottom() - br, br, 1.0, 1.0);
    add_corner(rect.x + bl, rect.bottom() - bl, bl, -1.0, 1.0);
    out
}

/// Subtract `hole` from every rect in `pieces` (split into strips),
/// for NO_HIT click-through holes in input regions (R-036).
fn subtract_rect(pieces: Vec<Rect>, hole: Rect) -> Vec<Rect> {
    let mut out = Vec::new();
    for r in pieces {
        let Some(ix) = r.intersect(hole) else {
            out.push(r);
            continue;
        };
        if ix.x > r.x {
            out.push(Rect::new(r.x, r.y, ix.x - r.x, r.height));
        }
        if ix.right() < r.right() {
            out.push(Rect::new(ix.right(), r.y, r.right() - ix.right(), r.height));
        }
        if ix.y > r.y {
            out.push(Rect::new(ix.x, r.y, ix.width, ix.y - r.y));
        }
        if ix.bottom() < r.bottom() {
            out.push(Rect::new(
                ix.x,
                ix.bottom(),
                ix.width,
                r.bottom() - ix.bottom(),
            ));
        }
    }
    out.retain(|r| r.width > 0.0 && r.height > 0.0);
    out
}

fn merge_rects(mut rects: Vec<Rect>) -> Vec<Rect> {
    rects.retain(|rect| rect.width > 0.0 && rect.height > 0.0);
    let mut merged = true;
    while merged {
        merged = false;
        'outer: for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                if let Some(union) = union_rect(rects[i], rects[j]) {
                    rects[i] = union;
                    rects.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }
    rects.sort_by(|a, b| {
        a.y.partial_cmp(&b.y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
    });
    rects
}

fn union_rect(a: Rect, b: Rect) -> Option<Rect> {
    let eps = 0.01;
    let same_x = (a.x - b.x).abs() <= eps && (a.width - b.width).abs() <= eps;
    let same_y = (a.y - b.y).abs() <= eps && (a.height - b.height).abs() <= eps;
    // Only axis-aligned strips merge; a bounding box over an L-shape would
    // swallow holes that must stay click-through.
    if same_x && a.y <= b.bottom() + eps && b.y <= a.bottom() + eps {
        let y = a.y.min(b.y);
        let bottom = a.bottom().max(b.bottom());
        return Some(Rect::new(a.x, y, a.width, bottom - y));
    }
    if same_y && a.x <= b.right() + eps && b.x <= a.right() + eps {
        let x = a.x.min(b.x);
        let right = a.right().max(b.right());
        return Some(Rect::new(x, a.y, right - x, a.height));
    }
    if contains_rect(a, b) {
        return Some(a);
    }
    if contains_rect(b, a) {
        return Some(b);
    }
    None
}

fn contains_rect(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.right() <= outer.right() + 0.01
        && inner.bottom() <= outer.bottom() + 0.01
}
