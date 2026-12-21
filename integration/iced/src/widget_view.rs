//! iced 0.14 surface for a [`bitras_core::widget::WidgetTree`].
//!
//! `WidgetView` is a normal iced widget: it lays the retained tree out inside
//! the limits iced gives it, forwards mouse/wheel events to the tree, paints
//! through [`ScenePainter`] into the [`BitrasRenderer`] scene, and publishes
//! app messages on clicks. It is the bridge vusial2 uses to render dashboard
//! widgets without reimplementing layout, RTL or hit-testing in iced.

use std::sync::MutexGuard;
use std::time::Instant;

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics as CosmicMetrics, Shaping, Style, Weight, Wrap,
};
use iced_core::keyboard::key::Named;
use iced_core::keyboard::{self, Key as IcedKey};
use iced_core::layout::{self, Limits};
use iced_core::mouse::{self, Cursor};
use iced_core::widget::tree::{self, Tree};
use iced_core::window;
use iced_core::{Element, Event, Length, Rectangle, Shell, Size, Widget};

use bitras_core::geometry::Rect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::widget::{
    InputEvent, Key, Point, ScenePainter, TextMetrics, WidgetEventKind, WidgetId, WidgetTree,
};
use bitras_native_window::{InputRegion, InputRegionSink};

use crate::renderer::BitrasRenderer;

/// Persistent state stored in the iced widget tree.
#[derive(Default)]
pub struct SurfaceState {
    tree: Option<WidgetTree>,
    size: Size,
    /// Last template revision applied to `tree`.
    revision: u64,
    /// Timestamp of the last animation step, for frame-paced easing.
    last_frame: Option<Instant>,
}

/// An iced widget backed by a retained bitras widget tree.
pub struct WidgetView<Message> {
    template: WidgetTree,
    revision: u64,
    clicks: Vec<(WidgetId, Message)>,
    input_region: Option<InputRegionSink>,
}

impl<Message> WidgetView<Message> {
    pub fn new(template: WidgetTree) -> Self {
        Self {
            template,
            revision: 0,
            clicks: Vec::new(),
            input_region: None,
        }
    }

    /// Publish the laid-out hit region after every layout.
    ///
    /// The host reads the sink when it applies the native window policy
    /// (`bitras_native_window::apply`); this keeps window-system calls out of
    /// the widget and out of the renderer.
    pub fn with_input_region_sink(mut self, sink: InputRegionSink) -> Self {
        self.input_region = Some(sink);
        self
    }

    /// Bump this whenever the template's content changed, so the retained
    /// tree is replaced while hover/focus/press carry over by id.
    pub fn with_revision(mut self, revision: u64) -> Self {
        self.revision = revision;
        self
    }

    /// Publish `message` when the widget `id` is clicked (pointer or keyboard).
    pub fn on_click(mut self, id: WidgetId, message: Message) -> Self {
        self.clicks.push((id, message));
        self
    }

    fn message_for(&self, id: WidgetId) -> Option<&Message> {
        self.clicks
            .iter()
            .find_map(|(clicked, message)| (*clicked == id).then_some(message))
    }
}

fn to_core_key(key: &IcedKey) -> Option<Key> {
    match key {
        IcedKey::Named(Named::Tab) => Some(Key::Tab),
        IcedKey::Named(Named::Enter) => Some(Key::Enter),
        IcedKey::Named(Named::Space) => Some(Key::Space),
        IcedKey::Named(Named::Escape) => Some(Key::Escape),
        IcedKey::Named(Named::ArrowLeft) => Some(Key::ArrowLeft),
        IcedKey::Named(Named::ArrowRight) => Some(Key::ArrowRight),
        IcedKey::Named(Named::ArrowUp) => Some(Key::ArrowUp),
        IcedKey::Named(Named::ArrowDown) => Some(Key::ArrowDown),
        IcedKey::Named(Named::Home) => Some(Key::Home),
        IcedKey::Named(Named::End) => Some(Key::End),
        _ => None,
    }
}

impl<Message> iced_core::widget::Meta for WidgetView<Message> {}

impl<Message, Theme> Widget<Message, Theme, BitrasRenderer> for WidgetView<Message>
where
    Message: Clone,
{
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SurfaceState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(SurfaceState::default())
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &BitrasRenderer, limits: &Limits) {
        let state = tree.state.downcast_mut::<SurfaceState>();
        if state.tree.is_none() || state.revision != self.revision {
            let mut fresh = self.template.clone();
            if let Some(old) = &state.tree {
                fresh.adopt_interaction_from(old);
            }
            state.tree = Some(fresh);
            state.revision = self.revision;
        }
        let surface = state.tree.as_mut().expect("surface tree");

        let max = limits.bounds();
        let width = if max.width.is_finite() {
            max.width.max(0.0)
        } else {
            4096.0
        };
        let height = if max.height.is_finite() {
            max.height.max(0.0)
        } else {
            4096.0
        };
        let size = limits.resolve(Length::Fill, Length::Fill, Size::new(width, height));
        state.size = size;
        surface.layout(
            Rect::new(0.0, 0.0, size.width, size.height),
            &mut IcedMetrics,
        );
        if let Some(sink) = &self.input_region {
            sink.set(InputRegion::new(
                size.width,
                size.height,
                surface.input_region(),
            ));
        }
        tree.size = size;
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut BitrasRenderer,
        _theme: &Theme,
        _style: &iced_core::renderer::Style,
        layout: layout::Layout,
        _cursor: Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<SurfaceState>();
        let Some(surface) = &state.tree else { return };
        let bounds = layout.bounds();
        let mut scene = bitras_core::scene::Scene::new();
        {
            let mut painter = ScenePainter::new(&mut scene).with_origin(bounds.x, bounds.y);
            surface.paint(
                &mut painter,
                Rect::new(0.0, 0.0, state.size.width, state.size.height),
            );
        }
        // The widget owns its scene contribution; iced's renderer already
        // carries every other primitive recorded this frame.
        renderer.scene.nodes.extend(scene.nodes);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: layout::Layout,
        cursor: Cursor,
        _renderer: &BitrasRenderer,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<SurfaceState>();
        let bounds = layout.bounds();

        // Frame-paced easing: a state change requests a redraw, each redraw
        // advances hover/press towards its flag, and settles after ~0.5s.
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let Some(surface) = state.tree.as_mut() else {
                return;
            };
            let dt = state
                .last_frame
                .map(|last| now.saturating_duration_since(last).as_secs_f32())
                .unwrap_or(1.0 / 60.0)
                .min(0.1);
            state.last_frame = Some(*now);
            if surface.animate(dt) {
                shell.request_redraw();
            }
            return;
        }

        let Some(surface) = state.tree.as_mut() else {
            return;
        };
        if matches!(event, Event::Mouse(_)) {
            state.last_frame = Some(Instant::now());
        }

        let input = match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => Some(InputEvent::PointerMoved(
                Point::new(position.x - bounds.x, position.y - bounds.y),
            )),
            Event::Mouse(mouse::Event::CursorEntered) => cursor
                .position_in(bounds)
                .map(|p| InputEvent::PointerMoved(Point::new(p.x, p.y))),
            Event::Mouse(mouse::Event::CursorLeft) => Some(InputEvent::PointerLeft),
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                cursor
                    .position_in(bounds)
                    .map(|p| InputEvent::PointerPressed {
                        position: Point::new(p.x, p.y),
                        button: mouse_button(*button),
                    })
            }
            Event::Mouse(mouse::Event::ButtonReleased(button)) => {
                cursor
                    .position_in(bounds)
                    .map(|p| InputEvent::PointerReleased {
                        position: Point::new(p.x, p.y),
                        button: mouse_button(*button),
                    })
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                cursor.position_in(bounds).map(|p| {
                    let (dx, dy) = match delta {
                        mouse::ScrollDelta::Lines { x, y } => (*x * 20.0, *y * 20.0),
                        mouse::ScrollDelta::Pixels { x, y } => (*x, *y),
                    };
                    InputEvent::Wheel {
                        position: Point::new(p.x, p.y),
                        delta: (dx, dy),
                    }
                })
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) => {
                to_core_key(key).map(InputEvent::KeyPressed)
            }
            Event::Keyboard(keyboard::Event::KeyReleased { key, .. }) => {
                to_core_key(key).map(InputEvent::KeyReleased)
            }
            _ => None,
        };

        let Some(input) = input else { return };
        let result = surface.handle(&input);
        if result.repaint {
            shell.request_redraw();
        }
        if result.handled {
            shell.capture_event();
        }
        for event in &result.events {
            if event.phase != bitras_core::widget::EventPhase::Target {
                continue;
            }
            if event.kind != WidgetEventKind::Click {
                continue;
            }
            if let Some(message) = self.message_for(event.target) {
                shell.publish(message.clone());
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: layout::Layout,
        cursor: Cursor,
        _viewport: &Rectangle,
        _renderer: &BitrasRenderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<SurfaceState>();
        let Some(surface) = &state.tree else {
            return mouse::Interaction::None;
        };
        let Some(position) = cursor.position_in(layout.bounds()) else {
            return mouse::Interaction::None;
        };
        if surface
            .hit_test(Point::new(position.x, position.y))
            .is_some()
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.children.clear();
    }
}

impl<'a, Message, Theme> From<WidgetView<Message>> for Element<'a, Message, Theme, BitrasRenderer>
where
    Message: Clone + 'a,
    Theme: 'a,
{
    fn from(view: WidgetView<Message>) -> Self {
        view._boxed()
    }
}

fn mouse_button(button: mouse::Button) -> u8 {
    match button {
        mouse::Button::Left => 1,
        mouse::Button::Right => 3,
        mouse::Button::Middle => 2,
        mouse::Button::Back => 8,
        mouse::Button::Forward => 9,
        mouse::Button::Other(button) => u8::try_from(button).unwrap_or(1),
    }
}

struct IcedMetrics;

impl TextMetrics for IcedMetrics {
    fn measure(
        &mut self,
        text: &str,
        font: &FontDescriptor,
        size: f32,
        max_width: Option<f32>,
    ) -> bitras_core::widget::Size {
        let mut fs: MutexGuard<'_, FontSystem> = crate::paragraph::cm_font_system()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let line = (size * 1.2).max(1.0);
        let mut buffer = Buffer::new(&mut fs, CosmicMetrics::new(size.max(1.0), line));
        match max_width {
            Some(width) if width.is_finite() && width > 0.0 => {
                buffer.set_size(Some(width), None);
                buffer.set_wrap(Wrap::WordOrGlyph);
            }
            _ => {
                buffer.set_size(None, None);
                buffer.set_wrap(Wrap::None);
            }
        }
        let family = if font.family.eq_ignore_ascii_case("monospace") {
            Family::Monospace
        } else if font.family.eq_ignore_ascii_case("serif") {
            Family::Serif
        } else {
            Family::SansSerif
        };
        let attrs = Attrs::new()
            .family(family)
            .weight(Weight(font.weight))
            .style(match font.style {
                1 => Style::Italic,
                2 => Style::Oblique,
                _ => Style::Normal,
            });
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fs, true);
        let mut width = 0.0f32;
        let mut height = line;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            height = height.max(run.line_y + run.line_height);
        }
        bitras_core::widget::Size::new(width, height)
    }
}
