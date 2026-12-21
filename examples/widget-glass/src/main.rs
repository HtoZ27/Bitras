//! widget-glass -- T4 example.
//!
//! Transparent-style window (default 230x600): title + accent bar + Arabic RTL
//! text over a frosted-glass panel, rendered with the software backend.
//!
//! CLI mirrors `scripts/a2/candidate.sh` so the example doubles as an A2
//! capture binary:
//! ```sh
//! cargo run -p widget-glass -- --screenshot out.png --frames 5 --size 230x600 --layout ara
//! ```
//! Layouts: `ara` (Arabic RTL content), `fr-afnor` (Latin content),
//! `empty` (backdrop + panel, no text). All frames of a run must be
//! byte-identical or the example fails (determinism gate).
//!
//! Text uses two fonts embedded in the binary (`fonts/`): DejaVu Sans for
//! Latin and Noto Naskh Arabic for Arabic. Explicit families plus embedded
//! bytes keep A2 reference/candidate pixels independent of the host font
//! stack (CI runners without the local desktop fonts still match).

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

const DEFAULT_W: u32 = 230;
const DEFAULT_H: u32 = 600;

/// Explicit families of the embedded A2 fonts (no generic/fontconfig lookup).
const LATIN_FAMILY: &str = "DejaVu Sans";
const ARABIC_FAMILY: &str = "Noto Naskh Arabic";
const LATIN_FONT: &[u8] = include_bytes!("../fonts/DejaVuSans.ttf");
const ARABIC_FONT: &[u8] = include_bytes!("../fonts/NotoNaskhArabic-Regular.ttf");

fn register_a2_fonts() -> Result<(), String> {
    bitras_fonts::load_font_data(LATIN_FONT.to_vec())
        .map_err(|e| format!("cannot register embedded Latin font: {e}"))?;
    bitras_fonts::load_font_data(ARABIC_FONT.to_vec())
        .map_err(|e| format!("cannot register embedded Arabic font: {e}"))?;
    Ok(())
}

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
        "Usage: widget-glass --screenshot <out.png> [--frames N] [--size WxH] [--layout NAME]\n\
         \n\
         Defaults: --frames 1 --size {DEFAULT_W}x{DEFAULT_H} --layout ara\n\
         Layouts: empty | fr-afnor | ara"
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
                let (w, h) = s.split_once('x').ok_or("--size must look like 230x600")?;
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
            color: Color::rgba(0.05, 0.25, 0.30, 1.0),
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
            vertical_align: VerticalAlign::Top,
            direction,
            ..TextNode::default()
        }),
    }
}

/// Fixed scene graph; `layout` only switches the text content.
fn build_scene(w: u32, h: u32, layout: Layout) -> Scene {
    let (wf, hf) = (w as f32, h as f32);
    let mut scene = Scene::new();
    scene.add(gradient_bg(wf, hf));

    // Warm accent behind the panel so the blur has something to smear.
    scene.add(solid_rect(
        36.0,
        96.0,
        158.0,
        120.0,
        28.0,
        Color::rgba(1.0, 0.45, 0.12, 1.0),
    ));
    // Accent bar under the title.
    scene.add(solid_rect(
        24.0,
        58.0,
        120.0,
        4.0,
        2.0,
        Color::rgba(0.35, 0.80, 1.0, 1.0),
    ));

    // Frosted-glass panel.
    scene.add(Node {
        transform: None,
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(16.0, 120.0, 198.0, 300.0),
            border_radius: [14.0; 4],
            border_width: 2.0,
            border_color: Color::rgba(1.0, 1.0, 1.0, 0.6),
            material: Material::Glass {
                blur_radius: 8.0,
                tint: Color::rgba(0.70, 0.85, 0.90, 0.35),
            },
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: Some(Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.4),
                offset: (0.0, 6.0),
                blur_radius: 10.0,
                style: bitras_core::scene::MaskStyle::Normal,
            }),
        }),
    });

    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let dim = Color::rgba(0.75, 0.82, 0.88, 1.0);
    match layout {
        Layout::Empty => {}
        Layout::FrAfnor => {
            scene.add(text_node(
                24.0,
                22.0,
                182.0,
                30.0,
                "BITRAS Glass",
                LATIN_FAMILY,
                22.0,
                white,
                TextAlign::Left,
                TextDirection::Ltr,
            ));
            scene.add(text_node(
                28.0,
                160.0,
                174.0,
                34.0,
                "Clavier BITRAS",
                LATIN_FAMILY,
                20.0,
                white,
                TextAlign::Left,
                TextDirection::Ltr,
            ));
            scene.add(text_node(
                28.0,
                200.0,
                174.0,
                30.0,
                "Panneau vitré",
                LATIN_FAMILY,
                16.0,
                dim,
                TextAlign::Left,
                TextDirection::Ltr,
            ));
        }
        Layout::Ara => {
            scene.add(text_node(
                24.0,
                22.0,
                182.0,
                30.0,
                "BITRAS Glass",
                LATIN_FAMILY,
                22.0,
                white,
                TextAlign::Left,
                TextDirection::Ltr,
            ));
            scene.add(text_node(
                28.0,
                160.0,
                174.0,
                34.0,
                "لوحة المفاتيح",
                ARABIC_FAMILY,
                20.0,
                white,
                TextAlign::Right,
                TextDirection::Rtl,
            ));
            scene.add(text_node(
                28.0,
                200.0,
                174.0,
                30.0,
                "زجاج ضبابي حي",
                ARABIC_FAMILY,
                16.0,
                dim,
                TextAlign::Right,
                TextDirection::Rtl,
            ));
        }
    }
    // Footer caption (Latin in every layout so `empty` stays comparable).
    if layout != Layout::Empty {
        scene.add(text_node(
            24.0,
            540.0,
            182.0,
            20.0,
            "deterministic · software",
            LATIN_FAMILY,
            12.0,
            dim,
            TextAlign::Left,
            TextDirection::Ltr,
        ));
    }
    scene
}

fn main() -> ExitCode {
    if let Err(e) = register_a2_fonts() {
        eprintln!("ERROR: {e}");
        return ExitCode::from(2);
    }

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

    // Every frame must be byte-identical (determinism gate).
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

    // Sanity: the glass panel interior must not be black (blur+tint ran).
    let pw = args.width as usize;
    let cx = (115.min(args.width - 1)) as usize;
    let cy = (270.min(args.height - 1)) as usize;
    let c = ((cy * pw + cx) * 4).min(px.len().saturating_sub(4));
    if px[c] == 0 && px[c + 1] == 0 && px[c + 2] == 0 {
        eprintln!("ERROR: glass panel interior is black — blur/tint path did not run");
        return ExitCode::from(2);
    }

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
        "widget-glass: layout={:?} size={}x{} frames={} -> {} ({} bytes, deterministic)",
        args.layout,
        args.width,
        args.height,
        args.frames,
        args.screenshot.display(),
        px.len()
    );
    ExitCode::from(0)
}
