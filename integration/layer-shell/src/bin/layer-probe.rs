//! Real wlr-layer-shell probe for the widget window policy.
//!
//! Three layer surfaces are created on the same connection:
//!
//! * `bitras-layout-sink` -- background layer, fills the output, logs clicks.
//! * `bitras-layer-widget` -- top layer, top-right 260x660 panel whose input
//!   region is exactly the two widget hit rectangles from the iced probe.
//! * `bitras-layer-reserve` -- top layer strip with `exclusive_zone = 44`.
//!
//! It exists to prove three things on a real compositor instead of describing
//! them: the input region makes a hole click reach the surface below, the
//! exclusive zone changes the usable area, and the layer selects stacking.
//!
//! Run under a wlroots compositor:
//!
//! ```text
//! layer-probe
//! ```
//!
//! Clicks are reported with surface-local coordinates so the caller can check
//! that the compositor applied the region in logical pixels.

use std::num::NonZeroU32;

use bitras_core::geometry::Rect;
use bitras_core::widget::{
    Anchor as CoreAnchor, Edge, Edges, PointerPolicy, Reserve, Size, SizePolicy, Stacking,
    WidgetWindowPolicy,
};
use bitras_layer_shell::policy;
use bitras_native_window::InputRegion;
use smithay_client_toolkit::reexports::client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, Proxy, QueueHandle,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};

const WIDGET_WIDTH: u32 = 260;
const WIDGET_HEIGHT: u32 = 660;
const WIDGET_MARGIN_TOP: i32 = 44;
const WIDGET_MARGIN_RIGHT: i32 = 22;
const RESERVE: u32 = 44;

/// The exact logical rectangles `WidgetTree::input_region` produced for the
/// iced probe: the close button (22x33) and the refresh button (51x33) on the
/// footer row. They stay fractional so the shared rounding path is exercised.
const WIDGET_HITS: [(f32, f32, f32, f32); 2] = [
    (10.000004, 531.516, 21.436, 32.444),
    (37.436005, 531.516, 49.934998, 32.444),
];

fn main() {
    let pointer = match std::env::var("LAYER_POINTER").as_deref() {
        Ok("none") => PointerPolicy::None,
        Ok("full") => PointerPolicy::Full,
        _ => PointerPolicy::Widgets,
    };
    let stacking = match std::env::var("LAYER_STACKING").as_deref() {
        Ok("background") => Stacking::Background,
        Ok("bottom") => Stacking::Bottom,
        Ok("overlay") => Stacking::Overlay,
        _ => Stacking::Top,
    };
    let reserve_zone: f32 = std::env::var("LAYER_RESERVE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(RESERVE as f32);

    let policy = WidgetWindowPolicy {
        anchor: CoreAnchor::TopRight,
        margin: Edges {
            top: WIDGET_MARGIN_TOP as f32,
            right: WIDGET_MARGIN_RIGHT as f32,
            bottom: 0.0,
            left: 0.0,
        },
        size: SizePolicy::Fixed(Size::new(WIDGET_WIDTH as f32, WIDGET_HEIGHT as f32)),
        stacking,
        pointer,
        reserve: None,
        // The separate reserve strip owns the exclusive zone; the widget must
        // ignore the usable area so the 44px reserve is not applied twice.
        wm_ignore: true,
        focusable: std::env::var("LAYER_FOCUSABLE").as_deref() == Ok("1"),
        ..WidgetWindowPolicy::default()
    };
    let region = InputRegion::new(
        WIDGET_WIDTH as f32,
        WIDGET_HEIGHT as f32,
        WIDGET_HITS
            .iter()
            .map(|(x, y, w, h)| Rect::new(*x, *y, *w, *h))
            .collect(),
    );
    let hits = policy::input_rects(&policy, &region);

    let mut reserve_policy = policy.clone();
    reserve_policy.wm_ignore = false;
    reserve_policy.reserve = (reserve_zone > 0.0).then(|| Reserve::new(Edge::Top, reserve_zone));
    let zone = policy::exclusive_zone(&reserve_policy);

    let connection = Connection::connect_to_env().expect("wayland connection");
    let (globals, mut queue) = registry_queue_init(&connection).expect("registry");
    let qh = queue.handle();

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("wlr-layer-shell");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");

    let widget_surface = compositor.create_surface(&qh);
    let widget = layer_shell.create_layer_surface(
        &qh,
        widget_surface,
        policy::layer(policy.stacking),
        Some("bitras-layer-widget"),
        None,
    );
    let (margin_top, margin_right, margin_bottom, margin_left) = policy::margins(&policy);
    let (width, height) = policy::size(&policy).unwrap_or((WIDGET_WIDTH, WIDGET_HEIGHT));
    widget.set_anchor(policy::anchor(policy.anchor));
    widget.set_margin(margin_top, margin_right, margin_bottom, margin_left);
    widget.set_size(width, height);
    widget.set_exclusive_zone(policy::exclusive_zone(&policy));
    widget.set_keyboard_interactivity(policy::keyboard_interactivity(&policy));
    widget.commit();

    let reserve_surface = compositor.create_surface(&qh);
    let reserve = layer_shell.create_layer_surface(
        &qh,
        reserve_surface,
        Layer::Top,
        Some("bitras-layer-reserve"),
        None,
    );
    reserve.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
    reserve.set_size(0, RESERVE);
    reserve.set_exclusive_zone(zone);
    reserve.set_keyboard_interactivity(KeyboardInteractivity::None);
    // The strip reserves space but must not steal clicks.
    let empty = Region::new(&compositor).expect("empty region");
    reserve.set_input_region(Some(empty.wl_region()));
    reserve.commit();

    let sink_surface = compositor.create_surface(&qh);
    let sink = layer_shell.create_layer_surface(
        &qh,
        sink_surface,
        Layer::Background,
        Some("bitras-layout-sink"),
        None,
    );
    sink.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    sink.set_size(0, 0);
    sink.set_exclusive_zone(-1);
    sink.set_keyboard_interactivity(KeyboardInteractivity::None);
    sink.commit();

    let widget_pool =
        SlotPool::new((WIDGET_WIDTH * WIDGET_HEIGHT * 4) as usize, &shm).expect("widget pool");
    let reserve_pool = SlotPool::new((1280 * RESERVE * 4) as usize, &shm).expect("reserve pool");
    let sink_pool = SlotPool::new((1280 * 720 * 4) as usize, &shm).expect("sink pool");

    let mut state = LayerProbe {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor_state: compositor,
        shm,
        widget,
        widget_pool,
        widget_hits: hits.clone(),
        widget_size: (WIDGET_WIDTH, WIDGET_HEIGHT),
        widget_configured: false,
        reserve,
        reserve_pool,
        reserve_size: (1280, RESERVE),
        reserve_configured: false,
        sink,
        sink_pool,
        sink_size: (1280, 720),
        sink_configured: false,
        pointer: None,
    };

    eprintln!(
        "[layer] surfaces: widget={:?} {width}x{height} anchor={:?} margin={margin_top},{margin_right} pointer={:?} region={hits:?} zone={}; reserve={zone}; sink=background",
        policy::layer(policy.stacking),
        policy::anchor(policy.anchor),
        policy.pointer,
        policy::exclusive_zone(&policy),
    );
    loop {
        queue.blocking_dispatch(&mut state).expect("dispatch");
    }
}

struct LayerProbe {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor_state: CompositorState,
    shm: Shm,
    widget: LayerSurface,
    widget_hits: Vec<(i32, i32, i32, i32)>,
    widget_pool: SlotPool,
    widget_size: (u32, u32),
    widget_configured: bool,
    reserve: LayerSurface,
    reserve_pool: SlotPool,
    reserve_size: (u32, u32),
    reserve_configured: bool,
    sink: LayerSurface,
    sink_pool: SlotPool,
    sink_size: (u32, u32),
    sink_configured: bool,
    pointer: Option<wl_pointer::WlPointer>,
}

impl LayerProbe {
    fn is_widget(&self, surface: &wl_surface::WlSurface) -> bool {
        surface.id() == self.widget.wl_surface().id()
    }

    fn is_reserve(&self, surface: &wl_surface::WlSurface) -> bool {
        surface.id() == self.reserve.wl_surface().id()
    }

    fn is_sink(&self, surface: &wl_surface::WlSurface) -> bool {
        surface.id() == self.sink.wl_surface().id()
    }

    fn draw_widget(&mut self, qh: &QueueHandle<Self>) {
        let (width, height) = self.widget_size;
        let stride = width as i32 * 4;
        let (buffer, canvas) = self
            .widget_pool
            .create_buffer(
                width as i32,
                height as i32,
                stride,
                wl_shm::Format::Argb8888,
            )
            .expect("widget buffer");

        fill(canvas, 0x220b1626);
        for (x, y, w, h) in &self.widget_hits {
            fill_rect(canvas, width, *x, *y, *w, *h, 0xff00e5ff);
        }

        let region = Region::new(&self.compositor_state).expect("widget region");
        for (x, y, w, h) in &self.widget_hits {
            region.add(*x, *y, *w, *h);
        }
        self.widget.set_input_region(Some(region.wl_region()));
        self.widget
            .wl_surface()
            .damage_buffer(0, 0, width as i32, height as i32);
        self.widget
            .wl_surface()
            .frame(qh, FrameCallbackData(self.widget.wl_surface().clone()));
        buffer.attach_to(self.widget.wl_surface()).expect("attach");
        self.widget.commit();
    }

    fn draw_reserve(&mut self, qh: &QueueHandle<Self>) {
        let (width, height) = self.reserve_size;
        let stride = width as i32 * 4;
        let (buffer, canvas) = self
            .reserve_pool
            .create_buffer(
                width as i32,
                height as i32,
                stride,
                wl_shm::Format::Argb8888,
            )
            .expect("reserve buffer");
        fill(canvas, 0xff11331f);
        self.reserve
            .wl_surface()
            .damage_buffer(0, 0, width as i32, height as i32);
        self.reserve
            .wl_surface()
            .frame(qh, FrameCallbackData(self.reserve.wl_surface().clone()));
        buffer.attach_to(self.reserve.wl_surface()).expect("attach");
        self.reserve.commit();
    }

    fn draw_sink(&mut self, qh: &QueueHandle<Self>) {
        let (width, height) = self.sink_size;
        let stride = width as i32 * 4;
        let (buffer, canvas) = self
            .sink_pool
            .create_buffer(
                width as i32,
                height as i32,
                stride,
                wl_shm::Format::Argb8888,
            )
            .expect("sink buffer");
        fill(canvas, 0xff0d1b2a);
        self.sink
            .wl_surface()
            .damage_buffer(0, 0, width as i32, height as i32);
        self.sink
            .wl_surface()
            .frame(qh, FrameCallbackData(self.sink.wl_surface().clone()));
        buffer.attach_to(self.sink.wl_surface()).expect("attach");
        self.sink.commit();
    }
}

fn fill(canvas: &mut [u8], argb: u32) {
    let [b, g, r, a] = argb.to_le_bytes();
    for pixel in canvas.as_chunks_mut::<4>().0.iter_mut() {
        pixel.copy_from_slice(&[b, g, r, a]);
    }
}

fn fill_rect(canvas: &mut [u8], width: u32, x: i32, y: i32, w: i32, h: i32, argb: u32) {
    let [b, g, r, a] = argb.to_le_bytes();
    for row in y..y + h {
        for col in x..x + w {
            if row < 0 || col < 0 || col >= width as i32 {
                continue;
            }
            let index = (row as usize * width as usize + col as usize) * 4;
            if index + 3 < canvas.len() {
                canvas[index..index + 4].copy_from_slice(&[b, g, r, a]);
            }
        }
    }
}

impl CompositorHandler for LayerProbe {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for LayerProbe {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl LayerShellHandler for LayerProbe {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        eprintln!("[layer] closed");
        std::process::exit(0);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let width = NonZeroU32::new(configure.new_size.0);
        let height = NonZeroU32::new(configure.new_size.1);
        if self.is_widget(layer.wl_surface()) {
            self.widget_size = (
                width.map_or(WIDGET_WIDTH, NonZeroU32::get),
                height.map_or(WIDGET_HEIGHT, NonZeroU32::get),
            );
            if !self.widget_configured {
                self.widget_configured = true;
                self.draw_widget(_qh);
            }
            eprintln!(
                "[layer] widget configured {}x{}",
                self.widget_size.0, self.widget_size.1
            );
        } else if self.is_reserve(layer.wl_surface()) {
            self.reserve_size = (
                width.map_or(1280, NonZeroU32::get),
                height.map_or(RESERVE, NonZeroU32::get),
            );
            if !self.reserve_configured {
                self.reserve_configured = true;
                self.draw_reserve(_qh);
            }
            eprintln!(
                "[layer] reserve configured {}x{}",
                self.reserve_size.0, self.reserve_size.1
            );
        } else if self.is_sink(layer.wl_surface()) {
            self.sink_size = (
                width.map_or(1280, NonZeroU32::get),
                height.map_or(720, NonZeroU32::get),
            );
            if !self.sink_configured {
                self.sink_configured = true;
                self.draw_sink(_qh);
            }
            eprintln!(
                "[layer] sink configured {}x{}",
                self.sink_size.0, self.sink_size.1
            );
        }
    }
}

impl SeatHandler for LayerProbe {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            eprintln!("[layer] pointer capability");
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            if let Some(pointer) = self.pointer.take() {
                pointer.release();
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for LayerProbe {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            match event.kind {
                PointerEventKind::Press { button, .. } => {
                    if self.is_widget(&event.surface) {
                        eprintln!(
                            "[layer] WIDGET press button={button} at {:?}",
                            event.position
                        );
                    } else if self.is_sink(&event.surface) {
                        eprintln!("[layer] SINK press button={button} at {:?}", event.position);
                    } else if self.is_reserve(&event.surface) {
                        eprintln!(
                            "[layer] RESERVE press button={button} at {:?}",
                            event.position
                        );
                    }
                }
                PointerEventKind::Enter { .. } if self.is_widget(&event.surface) => {
                    eprintln!("[layer] WIDGET enter at {:?}", event.position);
                }
                PointerEventKind::Enter { .. } if self.is_sink(&event.surface) => {
                    eprintln!("[layer] SINK enter at {:?}", event.position);
                }
                _ => {}
            }
        }
    }
}

impl ShmHandler for LayerProbe {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(LayerProbe);

impl ProvidesRegistryState for LayerProbe {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(LayerProbe);
