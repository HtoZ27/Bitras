//! widget-kit -- a live-looking dashboard built entirely from the retained
//! widget tree, rendered through `ScenePainter` and the software backend.
//!
//! It exercises the properties the core promises:
//! - measure/arrange with padding, gaps and flex spacers;
//! - Arabic RTL rows, mirrored bars and start/end text alignment;
//! - parts/looks with eased hover/press;
//! - click-through input regions (only the refresh button is hit-testable);
//! - deterministic software capture.
//!
//! ```sh
//! cargo run -p widget-kit -- --screenshot idle.png --state idle
//! cargo run -p widget-kit -- --screenshot hover.png --state hover
//! cargo run -p widget-kit -- --screenshot press.png --state press
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use cosmic_text::{Attrs, Buffer, Family, Metrics, Shaping, Weight, Wrap};
use tiny_skia::Pixmap;

use bitras_core::backend::RenderBackend;
use bitras_core::color::{Color, Gradient, GradientStop, LinearGradient};
use bitras_core::geometry::Rect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{Fill, Node, RectNode, Scene};
use bitras_core::widget::{
    Align, BarSpec, Direction, DotSpec, Edges, LabelAlign, Look, LookSet, Point, ScenePainter,
    Size, SizePolicy, Slot, TextMetrics, TextSpec, WidgetId, WidgetKind, WidgetState, WidgetStyle,
    WidgetTree, WidgetWindowPolicy,
};
use bitras_iced::theme::{palette, ThemeMode};
use bitras_software::SoftwareBackend;

const W: u32 = 420;
const H: u32 = 560;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interaction {
    Idle,
    Hover,
    Press,
}

struct Args {
    screenshot: PathBuf,
    frames: u32,
    width: u32,
    height: u32,
    state: Interaction,
    rtl: bool,
}

fn usage() -> String {
    format!(
        "Usage: widget-kit --screenshot <out.png> [--frames N] [--size WxH]\n\
         \t[--state idle|hover|press] [--ltr]\n\
         \nDefaults: --frames 3 --size {W}x{H} --state idle --rtl"
    )
}

fn parse_args() -> Result<Args, String> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.iter().any(|a| a == "--help" || a == "-h") {
        return Err("help".into());
    }
    let mut screenshot = None;
    let mut frames = 3u32;
    let (mut width, mut height) = (W, H);
    let mut state = Interaction::Idle;
    let mut rtl = true;
    let mut i = 0;
    while i < raw.len() {
        match raw[i].as_str() {
            "--screenshot" => {
                i += 1;
                screenshot = Some(PathBuf::from(
                    raw.get(i).ok_or("--screenshot needs a path")?,
                ));
            }
            "--frames" => {
                i += 1;
                frames = raw
                    .get(i)
                    .ok_or("--frames needs a number")?
                    .parse()
                    .map_err(|_| "bad --frames")?;
                if frames == 0 {
                    return Err("--frames must be >= 1".into());
                }
            }
            "--size" => {
                i += 1;
                let (w, h) = raw
                    .get(i)
                    .ok_or("--size needs WxH")?
                    .split_once('x')
                    .ok_or("--size must look like 420x560")?;
                width = w.parse().map_err(|_| "bad width")?;
                height = h.parse().map_err(|_| "bad height")?;
                // EX-1: reject zero/extreme sizes before layout and the
                // checkerboard (which allocates O(width*height) nodes).
                const MAX_SIDE: u32 = 4096;
                if width == 0 || height == 0 {
                    return Err("--size dimensions must be >= 1".into());
                }
                if width > MAX_SIDE || height > MAX_SIDE {
                    return Err(format!("--size dimensions must be <= {MAX_SIDE}"));
                }
            }
            "--state" => {
                i += 1;
                state = match raw.get(i).map(String::as_str) {
                    Some("idle") => Interaction::Idle,
                    Some("hover") => Interaction::Hover,
                    Some("press") => Interaction::Press,
                    other => return Err(format!("unknown --state: {other:?}")),
                };
            }
            "--ltr" => rtl = false,
            "--rtl" => rtl = true,
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    Ok(Args {
        screenshot: screenshot.ok_or("--screenshot <out.png> is required")?,
        frames,
        width,
        height,
        state,
        rtl,
    })
}

struct CosmicMetrics;

impl TextMetrics for CosmicMetrics {
    fn measure(
        &mut self,
        text: &str,
        font: &FontDescriptor,
        size: f32,
        max_width: Option<f32>,
    ) -> Size {
        let mut fs = bitras_software::shared_font_system()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let line = (size * 1.2).max(1.0);
        let mut buffer = Buffer::new(&mut fs, Metrics::new(size.max(1.0), line));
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
        let attrs = Attrs::new().family(family).weight(Weight(font.weight));
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fs, true);
        let mut width = 0.0f32;
        let mut height = line;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            height = height.max(run.line_y + run.line_height);
        }
        Size::new(width, height)
    }
}

fn text_style(color: Color) -> WidgetStyle {
    WidgetStyle {
        text: LookSet::idle(Look::fill(color)),
        ..WidgetStyle::default()
    }
}

fn surface_style(fill: Color, radius: f32, border: Color) -> WidgetStyle {
    WidgetStyle {
        surface: LookSet::idle(
            Look::fill(fill)
                .with_glass(16.0)
                .with_radius(radius)
                .with_border(1.0, border),
        ),
        ..WidgetStyle::default()
    }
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

fn with_alpha(mut color: Color, alpha: f32) -> Color {
    color.a = alpha;
    color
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

fn build_ui(rtl: bool) -> (WidgetTree, WidgetId) {
    let pal = palette(ThemeMode::Dark);
    let accent = Color::rgba(0.545, 0.361, 0.965, 1.0);
    let fresh = Color::rgba(0.30, 0.90, 0.55, 1.0);
    let muted = Color::rgba(0.70, 0.74, 0.84, 1.0);

    let mut tree = WidgetTree::new(WidgetKind::Column);
    let root = tree.root();
    tree.set_padding(root, Edges::all(18.0));
    tree.set_gap(root, 12.0);
    tree.set_direction(root, if rtl { Direction::Rtl } else { Direction::Ltr });
    tree.set_flag(root, WidgetState::CLIP, true);
    tree.set_style(
        root,
        WidgetStyle {
            surface: LookSet::idle(
                Look::fill(with_alpha(pal.shell_bg, 0.18))
                    .with_radius(18.0)
                    .with_border(1.0, pal.shell_edge)
                    .with_shadow(bitras_core::scene::Shadow {
                        color: Color::rgba(0.0, 0.0, 0.0, 0.35),
                        offset: (0.0, 10.0),
                        blur_radius: 24.0,
                        style: bitras_core::scene::MaskStyle::Normal,
                    }),
            ),
            ..WidgetStyle::default()
        },
    );

    // Header: title, spacer, freshness dot.
    let header = tree.add(root, WidgetKind::Row);
    tree.set_gap(header, 8.0);
    label(
        &mut tree,
        header,
        "مرصد · لوحة النظام",
        18.0,
        700,
        pal.title_text,
    );
    let spacer = tree.add(header, WidgetKind::Spacer);
    tree.set_slot(spacer, Slot::fill(1.0));
    let dot = tree.add(header, WidgetKind::Dot(DotSpec::new(10.0)));
    tree.set_slot(
        dot,
        Slot {
            align: Align::Center,
            ..Slot::default()
        },
    );
    tree.set_style(
        dot,
        WidgetStyle {
            accent: LookSet::idle(Look::neon(fresh, with_alpha(fresh, 0.85), 10.0)),
            ..WidgetStyle::default()
        },
    );

    let sections: [(&str, &str, f32, Color); 3] = [
        ("المعالج", "34%", 0.34, accent),
        (
            "الذاكرة",
            "9.4 / 15.6 GiB",
            0.60,
            Color::rgba(0.25, 0.70, 0.95, 1.0),
        ),
        ("كرت الرسوم", "11%", 0.11, fresh),
    ];
    for (title, value, fraction, tint) in sections {
        let section = tree.add(root, WidgetKind::Column);
        tree.set_padding(section, Edges::all(12.0));
        tree.set_gap(section, 8.0);
        tree.set_style(
            section,
            surface_style(with_alpha(pal.shell_bg, 0.26), 12.0, pal.shell_edge),
        );

        let row = tree.add(section, WidgetKind::Row);
        tree.set_gap(row, 8.0);
        label(&mut tree, row, title, 13.0, 700, pal.key_text);
        let spacer = tree.add(row, WidgetKind::Spacer);
        tree.set_slot(spacer, Slot::fill(1.0));
        label(&mut tree, row, value, 13.0, 400, muted);

        let bar = tree.add(
            section,
            WidgetKind::Bar(BarSpec::new(fraction).height(10.0).radius(5.0)),
        );
        let fade = with_alpha(tint, 0.55);
        tree.set_style(
            bar,
            WidgetStyle {
                surface: LookSet::idle(Look::fill(Color::rgba(1.0, 1.0, 1.0, 0.10))),
                accent: LookSet::idle(
                    Look::neon(tint, with_alpha(tint, 0.55), 12.0)
                        .with_gradient(two_stop_gradient(fade, tint)),
                ),
                ..WidgetStyle::default()
            },
        );
    }

    // Footer: last-update text, spacer, refresh button.
    let footer = tree.add(root, WidgetKind::Row);
    tree.set_gap(footer, 8.0);
    label(&mut tree, footer, "آخر تحديث: قبل 3 ثوان", 12.0, 400, muted);
    let spacer = tree.add(footer, WidgetKind::Spacer);
    tree.set_slot(spacer, Slot::fill(1.0));
    let button = tree.add(
        footer,
        WidgetKind::Button(
            TextSpec::new("تحديث", 13.0)
                .weight(700)
                .color(Color::rgba(1.0, 1.0, 1.0, 1.0))
                .align(LabelAlign::Center),
        ),
    );
    tree.set_padding(button, Edges::symmetric(14.0, 8.0));
    tree.set_flag(button, WidgetState::FOCUSABLE, true);
    tree.set_style(
        button,
        WidgetStyle {
            surface: LookSet::idle(
                Look::fill(Color::rgba(0.545, 0.361, 0.965, 0.22))
                    .with_radius(9.0)
                    .with_border(1.0, Color::rgba(0.545, 0.361, 0.965, 0.55)),
            )
            .hover(
                Look::fill(Color::rgba(0.545, 0.361, 0.965, 0.38))
                    .with_radius(9.0)
                    .with_border(1.0, Color::rgba(0.545, 0.361, 0.965, 0.85))
                    .with_glow(accent, 10.0),
            )
            .pressed(
                Look::fill(Color::rgba(0.545, 0.361, 0.965, 0.62))
                    .with_radius(9.0)
                    .with_border(1.0, Color::rgba(1.0, 1.0, 1.0, 0.75))
                    .with_glow(accent, 16.0),
            )
            .focused(
                Look::fill(Color::rgba(0.545, 0.361, 0.965, 0.30))
                    .with_radius(9.0)
                    .with_border(1.5, Color::rgba(1.0, 1.0, 1.0, 0.9)),
            ),
            text: LookSet::idle(Look::fill(Color::rgba(1.0, 1.0, 1.0, 1.0))),
            ..WidgetStyle::default()
        },
    );
    (tree, button)
}

/// Only the refresh button accepts the pointer; every other node is a hole.
fn make_click_through(tree: &mut WidgetTree, id: WidgetId, keep: WidgetId) {
    if id != keep {
        tree.set_flag(id, WidgetState::NO_HIT, true);
    }
    for child in tree.children(id).to_vec() {
        make_click_through(tree, child, keep);
    }
}

fn settle(tree: &mut WidgetTree) {
    for _ in 0..240 {
        if !tree.animate(1.0 / 60.0) {
            break;
        }
    }
}

fn apply_interaction(tree: &mut WidgetTree, button: WidgetId, state: Interaction) {
    if state == Interaction::Idle {
        return;
    }
    let rect = tree.get(button).expect("button").rect;
    let center = Point::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
    tree.handle(&bitras_core::widget::InputEvent::PointerMoved(center));
    if state == Interaction::Press {
        tree.handle(&bitras_core::widget::InputEvent::PointerPressed {
            position: center,
            button: 1,
        });
    }
    settle(tree);
}

fn backdrop(width: u32, height: u32) -> Node {
    let stops = vec![
        GradientStop {
            offset: 0.0,
            color: Color::rgba(0.90, 0.20, 0.62, 1.0),
        },
        GradientStop {
            offset: 0.55,
            color: Color::rgba(0.22, 0.26, 0.92, 1.0),
        },
        GradientStop {
            offset: 1.0,
            color: Color::rgba(0.02, 0.78, 0.68, 1.0),
        },
    ];
    Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, width as f32, height as f32),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: bitras_core::scene::Material::Solid,
        fill: Fill::Gradient(Gradient::Linear(LinearGradient {
            start: (0.0, 0.0),
            end: (width as f32, height as f32),
            spread: Default::default(),
            interp: Default::default(),
            stops,
            dither: false,
        })),
        shadow: None,
    })
}

/// High-frequency checkerboard so the glass cards have something visible to
/// blur: the header sits on the sharp pattern, the cards frost it.
fn add_checker(scene: &mut Scene, width: u32, height: u32) {
    let cell = 24.0;
    let cols = (width as f32 / cell).ceil() as i32;
    let rows = (height as f32 / cell).ceil() as i32;
    for row in 0..rows {
        for col in 0..cols {
            let (color, alpha) = if (row + col) % 2 == 0 {
                (Color::rgba(0.95, 0.25, 0.65, 1.0), 0.32)
            } else {
                (Color::rgba(0.10, 0.75, 0.95, 1.0), 0.28)
            };
            let rect = Rect::new(col as f32 * cell, row as f32 * cell, cell, cell);
            scene.add(Node::rect(RectNode {
                rect,
                border_radius: [0.0; 4],
                border_width: 0.0,
                border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                material: bitras_core::scene::Material::Solid,
                fill: Fill::Color(with_alpha(color, alpha)),
                shadow: None,
            }));
        }
    }
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) if message == "help" => {
            println!("{}", usage());
            return ExitCode::from(0);
        }
        Err(message) => {
            eprintln!("{message}\n{}", usage());
            return ExitCode::from(2);
        }
    };

    let (mut tree, button) = build_ui(args.rtl);
    let mut metrics = CosmicMetrics;
    let viewport = Rect::new(0.0, 0.0, args.width as f32, args.height as f32);
    tree.layout(viewport, &mut metrics);
    let root = tree.root();
    make_click_through(&mut tree, root, button);
    apply_interaction(&mut tree, button, args.state);

    // Re-layout after interactions is unnecessary (state does not resize), but
    // proves the clean-cache path: the desired size must not change.
    let desired_before = tree.desired_size();
    tree.layout(viewport, &mut metrics);
    let desired = tree.desired_size();
    assert_eq!(
        desired_before, desired,
        "state changes must not invalidate layout"
    );

    let region = tree.input_region();
    let button_rect = tree.get(button).expect("button").rect;
    assert_eq!(
        region,
        vec![button_rect],
        "only the button may accept input"
    );
    assert!(desired.width > 0.0 && desired.height > 0.0);
    assert!(tree.get(button).expect("button").rect.width > 0.0);

    let monitor = bitras_core::widget::Monitor::new(
        "demo",
        Rect::new(0.0, 0.0, args.width as f32, args.height as f32),
    );
    let policy = WidgetWindowPolicy {
        anchor: bitras_core::widget::Anchor::TopLeft,
        margin: Edges::ZERO,
        size: SizePolicy::Fixed(Size::new(args.width as f32, args.height as f32)),
        ..WidgetWindowPolicy::default()
    };
    let placed = policy.place(policy.resolve_size(&tree, &monitor), &monitor);
    assert_eq!(
        placed,
        Rect::new(0.0, 0.0, args.width as f32, args.height as f32)
    );

    let mut scene = Scene::new();
    scene.add(backdrop(args.width, args.height));
    add_checker(&mut scene, args.width, args.height);
    {
        let mut painter = ScenePainter::new(&mut scene);
        tree.paint(&mut painter, viewport);
    }

    let mut backend = match SoftwareBackend::new(args.width, args.height) {
        Some(backend) => backend,
        None => {
            eprintln!("ERROR: cannot create SoftwareBackend");
            return ExitCode::from(2);
        }
    };
    let commands = bitras_core::render_graph::build(&scene);
    let mut first: Option<Vec<u8>> = None;
    for frame in 0..args.frames {
        backend.begin_frame();
        backend.execute(&commands);
        backend.end_frame();
        let (_, _, pixels) = backend.pixels();
        let pixels = pixels.to_vec();
        match &first {
            Some(expected) if *expected != pixels => {
                eprintln!("ERROR: frame {frame} differs — render is non-deterministic");
                return ExitCode::from(2);
            }
            Some(_) => {}
            None => first = Some(pixels),
        }
    }
    let pixels = first.expect("at least one frame");

    let mut pixmap = match Pixmap::new(args.width, args.height) {
        Some(pixmap) => pixmap,
        None => {
            eprintln!("ERROR: cannot allocate pixmap");
            return ExitCode::from(2);
        }
    };
    pixmap.data_mut().copy_from_slice(&pixels);
    match pixmap.encode_png() {
        Ok(png) => {
            if let Err(error) = std::fs::write(&args.screenshot, &png) {
                eprintln!("ERROR: cannot write {}: {error}", args.screenshot.display());
                return ExitCode::from(2);
            }
        }
        Err(error) => {
            eprintln!("ERROR: cannot encode PNG: {error}");
            return ExitCode::from(2);
        }
    }

    println!(
        "widget-kit: state={:?} rtl={} size={}x{} frames={} nodes={} desired={:.0}x{:.0} input={}x{:.0} -> {} ({} bytes)",
        args.state,
        args.rtl,
        args.width,
        args.height,
        args.frames,
        tree.len(),
        desired.width,
        desired.height,
        region.len(),
        region[0].height,
        args.screenshot.display(),
        pixels.len(),
    );
    if args.state == Interaction::Hover {
        assert!(tree.hover_amount(button) > 0.9);
    }
    if args.state == Interaction::Press {
        assert!(tree.press_amount(button) > 0.9);
    }
    ExitCode::from(0)
}
