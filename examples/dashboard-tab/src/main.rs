//! dashboard-tab -- T4 example.
//!
//! Fake tabbed dashboard (default 900x650): tab bar with three tabs, a
//! frosted-glass content panel, and per-tab rows -- rendered with the software
//! backend. Same A2-style CLI as `widget-glass`:
//! ```sh
//! cargo run -p dashboard-tab -- --screenshot out.png --frames 5 --size 900x650 --layout ara
//! ```
//! `--layout` selects the active tab: `ara` -> tab 0, `fr-afnor` -> tab 1,
//! `empty` -> tab 2 (panel with no rows). All frames must be byte-identical.

use std::path::PathBuf;
use std::process::ExitCode;

use tiny_skia::Pixmap;

use bitras_core::backend::RenderBackend;
use bitras_core::color::{Color, Gradient, GradientStop, LinearGradient};
use bitras_core::geometry::Rect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{
    Fill, Material, Node, NodeKind, RectNode, Scene, Shadow, TextAlign, TextDirection, TextNode,
    VerticalAlign,
};
use bitras_software::SoftwareBackend;

const DEFAULT_W: u32 = 900;
const DEFAULT_H: u32 = 650;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    Empty,
    FrAfnor,
    Ara,
}

struct Args {
    screenshot: PathBuf,
    frames: u32,
    width: u32,
    height: u32,
    layout: Layout,
}

fn usage() -> String {
    format!(
        "Usage: dashboard-tab --screenshot <out.png> [--frames N] [--size WxH] [--layout NAME]\n\
         \n\
         Defaults: --frames 1 --size {DEFAULT_W}x{DEFAULT_H} --layout ara\n\
         Layouts: empty | fr-afnor | ara (selects the active tab 2 | 1 | 0)"
    )
}

fn parse_args() -> Result<Args, String> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.iter().any(|a| a == "--help" || a == "-h") {
        return Err("help".to_string());
    }
    let mut screenshot: Option<PathBuf> = None;
    let mut frames = 1u32;
    let (mut width, mut height) = (DEFAULT_W, DEFAULT_H);
    let mut layout = Layout::Ara;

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
                    .map_err(|_| "--frames must be a positive integer")?;
                if frames == 0 {
                    return Err("--frames must be >= 1".to_string());
                }
            }
            "--size" => {
                i += 1;
                let s = raw.get(i).ok_or("--size needs WxH")?;
                let (w, h) = s.split_once('x').ok_or("--size must look like 900x650")?;
                width = w.parse().map_err(|_| "bad width in --size")?;
                height = h.parse().map_err(|_| "bad height in --size")?;
                if width == 0 || height == 0 {
                    return Err("--size dimensions must be > 0".to_string());
                }
            }
            "--layout" => {
                i += 1;
                layout = match raw.get(i).map(String::as_str) {
                    Some("empty") => Layout::Empty,
                    Some("fr-afnor") => Layout::FrAfnor,
                    Some("ara") => Layout::Ara,
                    other => return Err(format!("unknown --layout: {other:?}")),
                };
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }

    Ok(Args {
        screenshot: screenshot.ok_or("--screenshot <out.png> is required")?,
        frames,
        width,
        height,
        layout,
    })
}

fn gradient_bg(w: f32, h: f32) -> Node {
    let stops = vec![
        GradientStop {
            offset: 0.0,
            color: Color::rgba(0.04, 0.10, 0.16, 1.0),
        },
        GradientStop {
            offset: 1.0,
            color: Color::rgba(0.02, 0.03, 0.06, 1.0),
        },
    ];
    Node {
        transform: None,
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, w, h),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Gradient(Gradient::Linear(LinearGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                start: (0.0, 0.0),
                end: (w, h),
                stops,
                dither: false,
            })),
            shadow: None,
        }),
    }
}

fn solid_rect(x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color) -> Node {
    Node {
        transform: None,
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(x, y, w, h),
            border_radius: [radius; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(color),
            shadow: None,
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn text_node(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    text: &str,
    family: &str,
    size: f32,
    color: Color,
    align: TextAlign,
    valign: VerticalAlign,
    direction: TextDirection,
) -> Node {
    Node {
        transform: None,
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Text(TextNode {
            rect: Rect::new(x, y, w, h),
            text: text.to_string(),
            font: FontDescriptor::new(family, 400, 0),
            font_size: size,
            color,
            horizontal_align: align,
            vertical_align: valign,
            direction,
            ..TextNode::default()
        }),
    }
}

const TAB_W: f32 = 300.0;
const TAB_H: f32 = 64.0;

/// (title, is_rtl) per tab; the active tab is highlighted.
fn tabs() -> [(&'static str, bool); 3] {
    [("نظرة عامة", true), ("Clavier", false), ("فارغ", true)]
}

fn rows_for(active: usize) -> &'static [&'static str] {
    match active {
        0 => &["الإعدادات العامة", "اللغة والإدخال", "المظهر والشفافية"],
        1 => &["Paramètres", "Langue et saisie", "Apparence"],
        _ => &[],
    }
}

fn build_scene(w: u32, h: u32, layout: Layout) -> Scene {
    let (wf, hf) = (w as f32, h as f32);
    let active = match layout {
        Layout::Ara => 0,
        Layout::FrAfnor => 1,
        Layout::Empty => 2,
    };
    let mut scene = Scene::new();
    scene.add(gradient_bg(wf, hf));

    // Tab bar.
    scene.add(solid_rect(
        0.0,
        0.0,
        wf,
        TAB_H,
        0.0,
        Color::rgba(0.03, 0.05, 0.09, 1.0),
    ));
    for (i, (title, rtl)) in tabs().iter().enumerate() {
        let x = i as f32 * TAB_W;
        let is_active = i == active;
        let fill = if is_active {
            Color::rgba(0.10, 0.16, 0.24, 1.0)
        } else {
            Color::rgba(0.05, 0.08, 0.14, 1.0)
        };
        scene.add(solid_rect(x, 0.0, TAB_W, TAB_H, 0.0, fill));
        if is_active {
            scene.add(solid_rect(
                x,
                TAB_H - 4.0,
                TAB_W,
                4.0,
                0.0,
                Color::rgba(0.35, 0.80, 1.0, 1.0),
            ));
        }
        let (family, align, dir, color) = if *rtl {
            (
                "Noto Naskh Arabic",
                TextAlign::Center,
                TextDirection::Rtl,
                Color::rgba(1.0, 1.0, 1.0, 1.0),
            )
        } else {
            (
                "sans-serif",
                TextAlign::Center,
                TextDirection::Ltr,
                Color::rgba(0.85, 0.90, 0.95, 1.0),
            )
        };
        let color = if is_active {
            color
        } else {
            Color::rgba(0.55, 0.60, 0.68, 1.0)
        };
        scene.add(text_node(
            x + 12.0,
            8.0,
            TAB_W - 24.0,
            48.0,
            title,
            family,
            20.0,
            color,
            align,
            VerticalAlign::Center,
            dir,
        ));
    }

    // Glass content panel.
    scene.add(Node {
        transform: None,
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(40.0, 110.0, 820.0, 440.0),
            border_radius: [16.0; 4],
            border_width: 2.0,
            border_color: Color::rgba(1.0, 1.0, 1.0, 0.5),
            material: Material::Glass {
                blur_radius: 10.0,
                tint: Color::rgba(0.70, 0.85, 0.90, 0.30),
            },
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: Some(Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.4),
                offset: (0.0, 8.0),
                blur_radius: 12.0,
                style: bitras_core::scene::MaskStyle::Normal,
            }),
        }),
    });

    // Rows for the active tab (empty tab -> panel only).
    let row_rtl = active != 1;
    for (i, row) in rows_for(active).iter().enumerate() {
        let y = 160.0 + i as f32 * 90.0;
        scene.add(solid_rect(
            80.0,
            y,
            740.0,
            64.0,
            10.0,
            Color::rgba(1.0, 1.0, 1.0, 0.06),
        ));
        let (family, align, dir) = if row_rtl {
            ("Noto Naskh Arabic", TextAlign::Right, TextDirection::Rtl)
        } else {
            ("sans-serif", TextAlign::Left, TextDirection::Ltr)
        };
        scene.add(text_node(
            100.0,
            y,
            700.0,
            64.0,
            row,
            family,
            20.0,
            Color::rgba(1.0, 1.0, 1.0, 1.0),
            align,
            VerticalAlign::Center,
            dir,
        ));
    }

    scene.add(text_node(
        40.0,
        600.0,
        500.0,
        24.0,
        "dashboard-tab · deterministic software render",
        "sans-serif",
        13.0,
        Color::rgba(0.55, 0.60, 0.68, 1.0),
        TextAlign::Left,
        VerticalAlign::Top,
        TextDirection::Ltr,
    ));
    scene
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) if e == "help" => {
            println!("{}", usage());
            return ExitCode::from(0);
        }
        Err(e) => {
            eprintln!("{e}\n{}", usage());
            return ExitCode::from(2);
        }
    };

    let scene = build_scene(args.width, args.height, args.layout);
    let mut backend = match SoftwareBackend::new(args.width, args.height) {
        Some(b) => b,
        None => {
            eprintln!("ERROR: cannot create SoftwareBackend");
            return ExitCode::from(2);
        }
    };

    let mut first: Option<Vec<u8>> = None;
    for frame in 0..args.frames {
        let cmds = bitras_core::render_graph::build(&scene);
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        let px = px.to_vec();
        match &first {
            Some(f) if *f != px => {
                eprintln!("ERROR: frame {frame} differs — render is non-deterministic");
                return ExitCode::from(2);
            }
            Some(_) => {}
            None => first = Some(px),
        }
    }
    let px = first.expect("at least one frame");

    let mut pixmap = match Pixmap::new(args.width, args.height) {
        Some(p) => p,
        None => {
            eprintln!("ERROR: cannot allocate pixmap");
            return ExitCode::from(2);
        }
    };
    pixmap.data_mut().copy_from_slice(&px);
    match pixmap.encode_png() {
        Ok(png) => {
            if let Err(e) = std::fs::write(&args.screenshot, &png) {
                eprintln!("ERROR: cannot write {}: {e}", args.screenshot.display());
                return ExitCode::from(2);
            }
        }
        Err(e) => {
            eprintln!("ERROR: cannot encode PNG: {e}");
            return ExitCode::from(2);
        }
    }

    println!(
        "dashboard-tab: layout={:?} size={}x{} frames={} -> {} ({} bytes, deterministic)",
        args.layout,
        args.width,
        args.height,
        args.frames,
        args.screenshot.display(),
        px.len()
    );
    ExitCode::from(0)
}
