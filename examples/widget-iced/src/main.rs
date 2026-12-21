//! Live iced probe for the retained bitras widget tree.
//!
//! The dashboard mirrors the shape of `vusial 2/crates/mirsad-ui/src/views/widget.rs`
//! (header + freshness dot, uptime, CPU, memory, swap, storage, network,
//! battery, sensors) but every box, bar, label and hit region comes from
//! `bitras_core::widget` and is rendered by [`bitras_iced::WidgetView`] through
//! the normal iced + BitrasRenderer path.
//!
//! Interaction:
//! - the refresh button publishes a message and rewrites a label (live update);
//! - the close button exits;
//! - Tab/Shift-Tab move focus, Enter/Space activate;
//! - every non-button node is `NO_HIT`, so the reported input region (the
//!   click-through shape a window backend would install) is exactly the two
//!   buttons.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iced::widget::container;
use iced::{Length, Subscription, Task, Theme};

use bitras_core::color::{Color, Gradient, GradientStop, LinearGradient};
use bitras_core::widget::{
    Anchor, BarSpec, Direction, DotSpec, Edges, LabelAlign, Look, LookSet, Monitor, PointerPolicy,
    Reserve, SizePolicy, Slot, Stacking, TextSpec, WidgetId, WidgetKind, WidgetState, WidgetStyle,
    WidgetTree, WidgetWindowPolicy,
};
use bitras_iced::{BitrasRenderer, InputRegionSink, WidgetView};

type Renderer = BitrasRenderer;

const WIDTH: f32 = 260.0;
const HEIGHT: f32 = 660.0;

#[derive(Debug, Clone)]
enum Message {
    Tick,
    Refresh,
    Close,
    Native(
        (f32, f32, Vec<bitras_core::geometry::Rect>),
        Result<bitras_native_window::ApplyReport, bitras_native_window::NativeWindowError>,
    ),
}

struct Dashboard {
    tree: WidgetTree,
    revision: u64,
    refresh: WidgetId,
    close: WidgetId,
    clock: WidgetId,
    uptime: WidgetId,
    cpu_bar: WidgetId,
    cpu_text: WidgetId,
    mem_bar: WidgetId,
    mem_text: WidgetId,
    updated: WidgetId,
    last_cpu: Option<(u64, u64)>,
    refreshed_at: Option<Instant>,
    input_region: InputRegionSink,
    policy: WidgetWindowPolicy,
    native_applied: bool,
    native_key: Option<(f32, f32, Vec<bitras_core::geometry::Rect>)>,
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
    Color::rgba(r, g, b, a)
}

// vusial2's dark palette (crates/mirsad-ui/src/theme.rs).
fn surface() -> Color {
    rgba(0.07, 0.09, 0.13, 1.0)
}
fn border() -> Color {
    rgba(1.0, 1.0, 1.0, 0.08)
}
fn text_color() -> Color {
    rgba(0.93, 0.95, 0.98, 1.0)
}
fn dim() -> Color {
    rgba(0.62, 0.68, 0.76, 1.0)
}
fn accent() -> Color {
    rgba(0.23, 0.51, 0.96, 1.0)
}
fn ok() -> Color {
    rgba(0.20, 0.83, 0.60, 1.0)
}
fn danger() -> Color {
    rgba(0.95, 0.44, 0.44, 1.0)
}

fn bar_color(pct: f32) -> Color {
    if pct > 90.0 {
        danger()
    } else if pct > 70.0 {
        rgba(0.98, 0.75, 0.14, 1.0)
    } else {
        accent()
    }
}

fn text_style(color: Color) -> WidgetStyle {
    WidgetStyle {
        text: LookSet::idle(Look::fill(color)),
        ..WidgetStyle::default()
    }
}

fn with_alpha(mut color: Color, alpha: f32) -> Color {
    color.a = alpha;
    color
}

fn two_stop_gradient(from: Color, to: Color) -> Gradient {
    let stops = vec![
        GradientStop {
            offset: 0.0,
            color: from,
        },
        GradientStop {
            offset: 1.0,
            color: to,
        },
    ];
    Gradient::Linear(LinearGradient {
        start: (0.0, 0.0),
        end: (1.0, 0.0),
        spread: Default::default(),
        interp: Default::default(),
        stops,
        dither: false,
    })
}

/// Neon aurora behind the cards; the cards frost it with their glass blur.
fn aurora() -> Gradient {
    let stops = vec![
        GradientStop {
            offset: 0.0,
            color: Color::rgba(0.55, 0.12, 0.78, 0.55),
        },
        GradientStop {
            offset: 0.55,
            color: Color::rgba(0.10, 0.25, 0.88, 0.50),
        },
        GradientStop {
            offset: 1.0,
            color: Color::rgba(0.00, 0.68, 0.64, 0.45),
        },
    ];
    Gradient::Linear(LinearGradient {
        start: (0.0, 0.0),
        end: (WIDTH, HEIGHT),
        spread: Default::default(),
        interp: Default::default(),
        stops,
        dither: false,
    })
}

fn card_style() -> WidgetStyle {
    WidgetStyle {
        surface: LookSet::idle(
            Look::glass(16.0, with_alpha(surface(), 0.22))
                .with_radius(6.0)
                .with_border(1.0, border()),
        ),
        ..WidgetStyle::default()
    }
}

fn label(
    tree: &mut WidgetTree,
    parent: WidgetId,
    text: &str,
    size: f32,
    weight: u16,
    color: Color,
) -> WidgetId {
    let id = tree.add(
        parent,
        WidgetKind::Label(
            TextSpec::new(text, size)
                .weight(weight)
                .color(color)
                .align(LabelAlign::Start),
        ),
    );
    tree.set_style(id, text_style(color));
    id
}

fn spacer(tree: &mut WidgetTree, parent: WidgetId) -> WidgetId {
    let id = tree.add(parent, WidgetKind::Spacer);
    tree.set_slot(id, Slot::fill(1.0));
    id
}

/// `label: value` line, matching vusial2's `line()` row in RTL.
fn line(
    tree: &mut WidgetTree,
    parent: WidgetId,
    label_text: &str,
    value: &str,
    value_size: f32,
) -> (WidgetId, WidgetId) {
    let row = tree.add(parent, WidgetKind::Row);
    tree.set_gap(row, 6.0);
    let label_id = label(tree, row, label_text, 11.0, 400, dim());
    let _ = spacer(tree, row);
    let value_id = label(tree, row, value, value_size, 400, text_color());
    (label_id, value_id)
}

fn section(
    tree: &mut WidgetTree,
    parent: WidgetId,
    title: &str,
    value: f32,
    value_label: &str,
    value_text: &str,
) -> (WidgetId, WidgetId) {
    let card = tree.add(parent, WidgetKind::Column);
    tree.set_padding(card, Edges::all(8.0));
    tree.set_gap(card, 4.0);
    tree.set_style(card, card_style());

    label(tree, card, title, 11.0, 400, accent());
    let bar = tree.add(
        card,
        WidgetKind::Bar(BarSpec::new(value / 100.0).height(4.0).radius(2.0)),
    );
    tree.set_style(
        bar,
        WidgetStyle {
            surface: LookSet::idle(Look::fill(Color::rgba(1.0, 1.0, 1.0, 0.08))),
            accent: LookSet::idle(
                Look::neon(bar_color(value), with_alpha(bar_color(value), 0.55), 8.0)
                    .with_gradient(two_stop_gradient(
                        with_alpha(bar_color(value), 0.55),
                        bar_color(value),
                    )),
            ),
            ..WidgetStyle::default()
        },
    );
    let (_, value_id) = line(tree, card, value_label, value_text, 12.0);
    (bar, value_id)
}

fn build() -> Dashboard {
    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    tree.set_padding(root, Edges::all(10.0));
    tree.set_gap(root, 8.0);
    tree.set_direction(root, Direction::Rtl);
    tree.set_flag(root, WidgetState::CLIP, true);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(
                Look::gradient(aurora())
                    .with_radius(10.0)
                    .with_border(1.0, Color::rgba(1.0, 1.0, 1.0, 0.14))
                    .with_shadow(bitras_core::scene::Shadow {
                        color: Color::rgba(0.0, 0.0, 0.0, 0.45),
                        offset: (0.0, 8.0),
                        blur_radius: 24.0,
                        style: bitras_core::scene::MaskStyle::Normal,
                    }),
            ),
            ..WidgetStyle::default()
        },
    );

    // Header: title, flex, freshness dot, clock.
    let header = tree.add(root, WidgetKind::Row);
    tree.set_gap(header, 6.0);
    label(&mut tree, header, "مرصاد", 14.0, 700, text_color());
    let _ = spacer(&mut tree, header);
    let dot = tree.add(header, WidgetKind::Dot(DotSpec::new(8.0)));
    tree.set_slot(
        dot,
        Slot {
            align: bitras_core::widget::Align::Center,
            ..Slot::default()
        },
    );
    tree.set_style(
        dot,
        WidgetStyle {
            accent: LookSet::idle(Look::fill(ok())),
            ..WidgetStyle::default()
        },
    );
    let clock = label(&mut tree, header, "00:00", 12.0, 400, dim());

    let rule = tree.add(
        root,
        WidgetKind::Separator(bitras_core::widget::SeparatorSpec::new(1.0)),
    );
    tree.set_style(
        rule,
        WidgetStyle {
            accent: LookSet::idle(Look::fill(border())),
            ..WidgetStyle::default()
        },
    );

    // Uptime: label row only.
    let (_, uptime) = line(&mut tree, root, "مدة التشغيل:", "0d 0h", 12.0);

    let (cpu_bar, cpu_text) = section(&mut tree, root, "المعالج", 34.0, "الاستخدام:", "34% 2400MHz");
    let (mem_bar, mem_text) = section(&mut tree, root, "الذاكرة", 60.0, "رام", "9.4G / 15.6G");
    let _ = line(&mut tree, root, "التبديل", "1.2G / 2.0G", 12.0);
    let _ = section(&mut tree, root, "التخزين", 62.0, "نظام الملفات:", "/ — 62%");
    let _ = line(&mut tree, root, "الشبكة", "wlan0 up ▲12K/s ▼3K/s", 11.0);
    let _ = section(
        &mut tree,
        root,
        "البطارية",
        84.0,
        "البطارية",
        "84% charging",
    );
    let _ = line(&mut tree, root, "المستشعرات", "CPU Package 47C", 11.0);

    // Footer: refresh + close, the only nodes that accept the pointer.
    let footer = tree.add(root, WidgetKind::Row);
    tree.set_gap(footer, 6.0);
    let updated = label(&mut tree, footer, "آخر تحديث: --:--:--", 10.0, 400, dim());
    let _ = spacer(&mut tree, footer);

    let refresh = tree.add(
        footer,
        WidgetKind::Button(
            TextSpec::new("تحديث", 11.0)
                .weight(700)
                .color(text_color())
                .align(LabelAlign::Center),
        ),
    );
    tree.set_padding(refresh, Edges::symmetric(8.0, 4.0));
    tree.set_flag(refresh, WidgetState::FOCUSABLE, true);
    tree.set_style(
        refresh,
        WidgetStyle {
            surface: LookSet::idle(
                Look::fill(rgba(0.23, 0.51, 0.96, 0.20))
                    .with_radius(6.0)
                    .with_border(1.0, rgba(0.23, 0.51, 0.96, 0.45)),
            )
            .hover(
                Look::fill(rgba(0.23, 0.51, 0.96, 0.36))
                    .with_radius(6.0)
                    .with_border(1.0, rgba(0.23, 0.51, 0.96, 0.80)),
            )
            .pressed(
                Look::fill(rgba(0.23, 0.51, 0.96, 0.60))
                    .with_radius(6.0)
                    .with_border(1.0, rgba(1.0, 1.0, 1.0, 0.70)),
            )
            .focused(
                Look::fill(rgba(0.23, 0.51, 0.96, 0.28))
                    .with_radius(6.0)
                    .with_border(1.5, rgba(1.0, 1.0, 1.0, 0.85)),
            ),
            text: LookSet::idle(Look::fill(text_color())),
            ..WidgetStyle::default()
        },
    );

    let close = tree.add(
        footer,
        WidgetKind::Button(
            TextSpec::new("×", 13.0)
                .weight(700)
                .color(dim())
                .align(LabelAlign::Center),
        ),
    );
    tree.set_padding(close, Edges::symmetric(7.0, 2.0));
    tree.set_flag(close, WidgetState::FOCUSABLE, true);
    tree.set_style(
        close,
        WidgetStyle {
            surface: LookSet::idle(Look::fill(rgba(1.0, 1.0, 1.0, 0.04)).with_radius(6.0))
                .hover(
                    Look::fill(rgba(0.95, 0.44, 0.44, 0.25))
                        .with_radius(6.0)
                        .with_border(1.0, rgba(0.95, 0.44, 0.44, 0.55)),
                )
                .pressed(
                    Look::fill(rgba(0.95, 0.44, 0.44, 0.50))
                        .with_radius(6.0)
                        .with_border(1.0, rgba(1.0, 1.0, 1.0, 0.60)),
                )
                .focused(
                    Look::fill(rgba(0.95, 0.44, 0.44, 0.20))
                        .with_radius(6.0)
                        .with_border(1.5, rgba(1.0, 1.0, 1.0, 0.80)),
                ),
            text: LookSet::idle(Look::fill(dim())),
            ..WidgetStyle::default()
        },
    );

    // Click-through: only the two buttons hit; the panel is a hole.
    let root = tree.root();
    make_click_through(&mut tree, root, &[refresh, close]);

    let (policy, _monitor) = placement();
    Dashboard {
        tree,
        revision: 0,
        refresh,
        close,
        clock,
        uptime,
        cpu_bar,
        cpu_text,
        mem_bar,
        mem_text,
        updated,
        last_cpu: None,
        refreshed_at: None,
        input_region: InputRegionSink::new(),
        policy,
        native_applied: false,
        native_key: None,
    }
}

fn make_click_through(tree: &mut WidgetTree, id: WidgetId, keep: &[WidgetId]) {
    if !keep.contains(&id) {
        tree.set_flag(id, WidgetState::NO_HIT, true);
    }
    for child in tree.children(id).to_vec() {
        make_click_through(tree, child, keep);
    }
}

fn clock_now() -> (String, String) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let day = secs % 86400;
    (
        format!("{:02}:{:02}", day / 3600, (day % 3600) / 60),
        format!("{:02}:{:02}:{:02}", day / 3600, (day % 3600) / 60, day % 60),
    )
}

fn cpu_usage(last: Option<(u64, u64)>) -> (f32, Option<(u64, u64)>) {
    let Ok(stat) = std::fs::read_to_string("/proc/stat") else {
        return (0.0, last);
    };
    let Some(line) = stat.lines().next() else {
        return (0.0, last);
    };
    let fields: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|value| value.parse().ok())
        .collect();
    if fields.len() < 4 {
        return (0.0, last);
    }
    let idle = fields[3] + fields.get(4).copied().unwrap_or(0);
    let total: u64 = fields.iter().sum();
    let pct = match last {
        Some((last_busy, last_total)) if total > last_total => {
            let busy = total - idle;
            let d_busy = busy.saturating_sub(last_busy);
            let d_total = total - last_total;
            (d_busy as f32 / d_total as f32) * 100.0
        }
        _ => 0.0,
    };
    (pct.clamp(0.0, 100.0), Some((total - idle, total)))
}

fn memory_usage() -> (f32, String) {
    let Ok(info) = std::fs::read_to_string("/proc/meminfo") else {
        return (0.0, "n/a".into());
    };
    let read = |key: &str| -> Option<u64> {
        info.lines()
            .find(|line| line.starts_with(key))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse().ok())
    };
    let total = read("MemTotal:").unwrap_or(0);
    let available = read("MemAvailable:").unwrap_or(0);
    if total == 0 {
        return (0.0, "n/a".into());
    }
    let used = total.saturating_sub(available);
    let pct = used as f32 / total as f32 * 100.0;
    let gib = |kb: u64| format!("{:.1}G", kb as f64 / 1_048_576.0);
    (pct, format!("{} / {}", gib(used), gib(total)))
}

fn uptime_text() -> String {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|line| line.split_whitespace().next()?.parse::<f64>().ok())
        .map(|secs| {
            let secs = secs as u64;
            format!("{}d {}h", secs / 86400, (secs % 86400) / 3600)
        })
        .unwrap_or_else(|| "0d 0h".into())
}

impl Dashboard {
    fn new() -> Self {
        build()
    }

    fn sample(&mut self) -> Task<Message> {
        let (clock, stamp) = clock_now();
        self.tree.set_text(self.clock, clock);
        self.tree.set_text(self.uptime, uptime_text());

        let (cpu_pct, last) = cpu_usage(self.last_cpu);
        self.last_cpu = last;
        self.tree.set_value(self.cpu_bar, cpu_pct / 100.0);
        self.tree.set_text(
            self.cpu_text,
            format!("{cpu_pct:.0}% {}MHz", cpu_mhz().unwrap_or(0)),
        );
        let (mem_pct, mem_text) = memory_usage();
        self.tree.set_value(self.mem_bar, mem_pct / 100.0);
        self.tree.set_text(self.mem_text, mem_text);

        let footer = if self
            .refreshed_at
            .map(|at| at.elapsed() < Duration::from_secs(10))
            .unwrap_or(false)
        {
            String::from("آخر تحديث: الآن")
        } else {
            format!("آخر تحديث: {stamp}")
        };
        self.tree.set_text(self.updated, footer);
        self.revision += 1;
        Task::none()
    }

    fn native_task(&mut self) -> Task<Message> {
        if !env_bool("PROBE_NATIVE", true) {
            return Task::none();
        }
        let Some(region) = self.input_region.get() else {
            return Task::none();
        };
        let key = (region.width, region.height, region.rects.clone());
        if self.native_key.as_ref() == Some(&key) {
            return Task::none();
        }
        // L11: record the key only after a successful apply (in the
        // Native message handler) so failures retry next tick.
        let task_key = key.clone();
        let policy = self.policy.clone();
        let first = !self.native_applied;
        iced::window::latest()
            .and_then(move |id| {
                let policy = policy.clone();
                let region = region.clone();
                iced::window::scale_factor(id).then(move |scale| {
                    let policy = policy.clone();
                    let region = region.clone();
                    iced::window::run(id, move |window| {
                        let report = bitras_native_window::apply(window, &policy, &region, scale);
                        if first {
                            eprintln!("[probe] region: {region:?}");
                            match &report {
                                Ok(report) => eprintln!("[probe] native: {report:?}"),
                                Err(error) => eprintln!("[probe] native error: {error}"),
                            }
                        }
                        report
                    })
                })
            })
            .map(move |res| Message::Native(task_key.clone(), res))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                let sample = self.sample();
                let native = self.native_task();
                Task::batch([sample, native])
            }
            Message::Refresh => {
                eprintln!("[probe] refresh clicked");
                self.refreshed_at = Some(Instant::now());
                self.sample()
            }
            Message::Close => {
                eprintln!("[probe] close clicked");
                iced::window::latest().and_then(iced::window::close)
            }
            Message::Native(key, Ok(_)) => {
                self.native_key = Some(key);
                self.native_applied = true;
                Task::none()
            }
            Message::Native(_, Err(error)) => {
                eprintln!("[probe] native apply failed: {error}");
                Task::none()
            }
        }
    }

    fn view(&self) -> impl iced::Widget<Message, Theme, Renderer> + '_ {
        let widget = WidgetView::new(self.tree.clone())
            .with_revision(self.revision)
            .with_input_region_sink(self.input_region.clone())
            .on_click(self.refresh, Message::Refresh)
            .on_click(self.close, Message::Close);
        container(widget).width(Length::Fill).height(Length::Fill)
    }

    fn subscription(&self) -> Subscription<Message> {
        iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick)
    }
}

fn cpu_mhz() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    let mut total = 0u64;
    let mut count = 0u64;
    for line in info.lines() {
        if let Some(value) = line.strip_prefix("cpu MHz") {
            if let Some(value) = value.split(':').nth(1) {
                if let Ok(mhz) = value.trim().parse::<f64>() {
                    total += mhz as u64;
                    count += 1;
                }
            }
        }
    }
    (count > 0).then(|| total / count)
}

fn env_f32(key: &str, default: f32) -> f32 {
    // L11: non-finite values (NaN/Inf from a hostile env) fall back.
    std::env::var(key)
        .ok()
        .and_then(|value| value.parse().ok())
        .filter(|v: &f32| v.is_finite())
        .unwrap_or(default)
}

fn env_bool(key: &str, default: bool) -> bool {
    match std::env::var(key).ok().as_deref() {
        Some("1" | "true" | "yes" | "on") => true,
        Some("0" | "false" | "no" | "off") => false,
        _ => default,
    }
}

fn env_str(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn placement() -> (WidgetWindowPolicy, Monitor) {
    let screen_width = env_f32("PROBE_SCREEN_W", 1920.0).max(1.0);
    let screen_height = env_f32("PROBE_SCREEN_H", 1080.0).max(1.0);
    let monitor = Monitor::new(
        "probe",
        bitras_core::geometry::Rect::new(0.0, 0.0, screen_width, screen_height),
    );

    let pointer = match env_str("PROBE_POINTER").as_deref() {
        Some("full") => PointerPolicy::Full,
        Some("none") => PointerPolicy::None,
        _ => PointerPolicy::Widgets,
    };
    let stacking = match env_str("PROBE_STACKING").as_deref() {
        Some("background") => Stacking::Background,
        Some("bottom") => Stacking::Bottom,
        Some("overlay") => Stacking::Overlay,
        _ => Stacking::Top,
    };
    let reserve = env_f32("PROBE_RESERVE", 0.0);
    let reserve = (reserve > 0.0).then(|| Reserve::new(bitras_core::widget::Edge::Top, reserve));

    let policy = WidgetWindowPolicy {
        anchor: Anchor::TopRight,
        margin: Edges {
            top: 44.0,
            right: 22.0,
            bottom: 0.0,
            left: 0.0,
        },
        size: SizePolicy::Fixed(bitras_core::widget::Size::new(WIDTH, HEIGHT)),
        pointer,
        stacking,
        reserve,
        focusable: env_bool("PROBE_FOCUSABLE", true),
        wm_ignore: env_bool("PROBE_WM_IGNORE", false),
        ..WidgetWindowPolicy::default()
    };
    (policy, monitor)
}

/// Placement the way a layer-shell/X11 backend would compute it: top-right of
/// the primary monitor's work area, 22px/44px in (vusial2's defaults).
fn window_settings() -> iced::window::Settings {
    let (policy, monitor) = placement();
    let placed = policy.place(
        policy.resolve_size(&WidgetTree::new(WidgetKind::Container), &monitor),
        &monitor,
    );
    iced::window::Settings {
        size: iced::Size::new(WIDTH, HEIGHT),
        position: iced::window::Position::Specific(iced::Point::new(placed.x, placed.y)),
        decorations: false,
        transparent: true,
        blur: env_bool("PROBE_BLUR", false),
        resizable: false,
        exit_on_close_request: true,
        ..iced::window::Settings::default()
    }
}

fn app_title(_: &Dashboard) -> String {
    String::from("مرصاد — widget-kit")
}

fn app_theme(_: &Dashboard) -> Theme {
    Theme::Dark
}

fn app_style(_: &Dashboard, _: &Theme) -> iced::theme::Style {
    iced::theme::Style {
        background_color: iced::Color::TRANSPARENT,
        text_color: iced::Color::WHITE,
    }
}

fn main() -> iced::Result {
    iced::application(Dashboard::new, Dashboard::update, Dashboard::view)
        .title(app_title)
        .theme(app_theme)
        .style(app_style)
        .subscription(Dashboard::subscription)
        .window(window_settings())
        .antialiasing(true)
        .run()
}
