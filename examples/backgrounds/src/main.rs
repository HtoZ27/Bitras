//! backgrounds -- Aurora, Shimmer, and Spotlight panels rendered through
//! `bitras_software`.
//!
//! Each panel is produced by `bitras_core::background::layers` for a single
//! `Frame`; every layer is an ordinary rounded-rect gradient node.
//!
//! ```sh
//! cargo run -p backgrounds -- --screenshot backgrounds.png --time 1.1
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use tiny_skia::Pixmap;

use bitras_core::backend::RenderBackend;
use bitras_core::background::{self, Background, Frame, Look};
use bitras_core::color::{Color, Gradient, GradientStop, LinearGradient};
use bitras_core::geometry::{Path2D, Rect};
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{
    Fill, Material, Node, PathNode, PathStroke, RectNode, Scene, TextAlign, TextDirection,
    TextNode, VerticalAlign,
};
use bitras_software::SoftwareBackend;

const DESIGN_W: f32 = 1440.0;
const DESIGN_H: f32 = 820.0;
const FONT_LATIN: &str = "sans-serif";
const FONT_ARABIC: &str = "Noto Naskh Arabic";

// Mirrors bitras_iced::theme::palette(ThemeMode::Dark).
const ACCENT: (f32, f32, f32) = (0.545, 0.361, 0.965);
const SHELL_BG: (f32, f32, f32) = (0.04, 0.04, 0.10);
const TITLE_TEXT: (f32, f32, f32) = (226.0 / 255.0, 232.0 / 255.0, 240.0 / 255.0);
const ACTIVE_BG: (f32, f32, f32) = (1.0, 200.0 / 255.0, 50.0 / 255.0);

fn rgba(rgb: (f32, f32, f32), a: f32) -> Color {
    Color::rgba(rgb.0, rgb.1, rgb.2, a)
}

fn accent(alpha: f32) -> Color {
    rgba(ACCENT, alpha)
}

fn stop(offset: f32, rgb: (f32, f32, f32), a: f32) -> GradientStop {
    GradientStop {
        offset,
        color: rgba(rgb, a),
    }
}

fn linear(start: (f32, f32), end: (f32, f32), stops: Vec<GradientStop>) -> Gradient {
    Gradient::Linear(LinearGradient {
        spread: bitras_core::color::GradientSpread::Pad,
        interp: bitras_core::color::InterpSpace::Srgb,
        start,
        end,
        stops,
        dither: false,
    })
}

struct Painter {
    ox: f32,
    oy: f32,
    s: f32,
}

impl Painter {
    fn new(width: u32, height: u32) -> Self {
        let wf = width as f32;
        let hf = height as f32;
        let s = (wf / DESIGN_W).min(hf / DESIGN_H);
        Self {
            ox: (wf - DESIGN_W * s) * 0.5,
            oy: (hf - DESIGN_H * s) * 0.5,
            s,
        }
    }

    fn x(&self, v: f32) -> f32 {
        self.ox + v * self.s
    }

    fn y(&self, v: f32) -> f32 {
        self.oy + v * self.s
    }

    fn w(&self, v: f32) -> f32 {
        v * self.s
    }

    fn bounds(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::new(self.x(x), self.y(y), self.w(w), self.w(h))
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        text: &str,
        family: &str,
        weight: u16,
        size: f32,
        color: Color,
        align: TextAlign,
        direction: TextDirection,
    ) -> Node {
        Node::text(TextNode {
            rect: self.bounds(x, y, w, h),
            text: text.to_string(),
            font: FontDescriptor::new(family, weight, 0),
            font_size: self.w(size),
            color,
            horizontal_align: align,
            vertical_align: VerticalAlign::Center,
            direction,
            ..TextNode::default()
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn latin(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        text: &str,
        weight: u16,
        size: f32,
        color: Color,
    ) -> Node {
        self.text(
            x,
            y,
            w,
            h,
            text,
            FONT_LATIN,
            weight,
            size,
            color,
            TextAlign::Left,
            TextDirection::Ltr,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn arabic(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        text: &str,
        weight: u16,
        size: f32,
        color: Color,
        align: TextAlign,
    ) -> Node {
        self.text(
            x,
            y,
            w,
            h,
            text,
            FONT_ARABIC,
            weight,
            size,
            color,
            align,
            TextDirection::Rtl,
        )
    }
}

fn header(p: &Painter, scene: &mut Scene) {
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.62);
    scene.add(p.latin(56.0, 22.0, 640.0, 58.0, "Bitras", 700, 44.0, title));
    scene.add(p.latin(
        58.0,
        80.0,
        800.0,
        30.0,
        "Animated backgrounds | bitras_core::background::layers",
        400,
        19.0,
        muted,
    ));
    scene.add(p.arabic(
        860.0,
        26.0,
        524.0,
        44.0,
        "خلفيات متحركة",
        700,
        28.0,
        title,
        TextAlign::Right,
    ));
    scene.add(p.arabic(
        820.0,
        80.0,
        564.0,
        28.0,
        "Aurora · Shimmer · Spotlight",
        400,
        18.0,
        muted,
        TextAlign::Right,
    ));
}

struct PanelSpec {
    kind: Background,
    label: &'static str,
    arabic: &'static str,
    description: &'static str,
    colors: [Color; 2],
}

fn panels(p: &Painter, scene: &mut Scene, time: f32) {
    let specs = [
        PanelSpec {
            kind: Background::Aurora,
            label: "Aurora",
            arabic: "الشفق القطبي",
            description: "Drifting coloured curtains over a dark sky",
            colors: [rgba((0.03, 0.03, 0.08), 1.0), accent(1.0)],
        },
        PanelSpec {
            kind: Background::Shimmer,
            label: "Shimmer",
            arabic: "وميض",
            description: "A sheen sweeping across the surface",
            colors: [rgba((0.07, 0.06, 0.16), 1.0), accent(1.0)],
        },
        PanelSpec {
            kind: Background::Spotlight,
            label: "Spotlight",
            arabic: "ضوء موضعي",
            description: "A soft light that follows the pointer",
            colors: [rgba((0.46, 0.32, 0.80), 1.0), rgba((0.04, 0.04, 0.10), 1.0)],
        },
    ];

    for (i, spec) in specs.iter().enumerate() {
        let x = 56.0 + i as f32 * 454.0;
        let panel_rect = p.bounds(x, 148.0, 420.0, 460.0);
        let radius = [p.w(24.0); 4];
        let pointer = if spec.kind == Background::Spotlight {
            Some((p.x(x + 286.0), p.y(148.0 + 176.0)))
        } else {
            None
        };
        let look = Look {
            colors: spec.colors,
            speed: 1.0,
            intensity: 1.0,
            radius,
        };
        let frame = Frame { time, pointer };
        for node in background::layers(spec.kind, panel_rect, look, frame) {
            scene.add(node);
        }
        scene.add(Node::rect(RectNode {
            rect: panel_rect,
            border_radius: radius,
            border_width: p.w(1.2),
            border_color: rgba(TITLE_TEXT, 0.16),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            shadow: None,
        }));

        if let Some((px, py)) = pointer {
            let mut ring = Path2D::new();
            ring.ellipse(px, py, p.w(13.0), p.w(13.0));
            let mut stroke = PathStroke::solid(rgba(ACTIVE_BG, 0.85), p.w(2.0));
            stroke.cap_start = bitras_core::geometry::StrokeCap::Round;
            stroke.cap_end = bitras_core::geometry::StrokeCap::Round;
            scene.add(Node::path(PathNode::stroke_styled(ring, stroke)));
            let mut dot = Path2D::new();
            dot.ellipse(px, py, p.w(4.0), p.w(4.0));
            scene.add(Node::path(PathNode::filled(
                dot,
                Fill::Color(rgba(ACTIVE_BG, 0.95)),
            )));
            scene.add(p.latin(
                x + 266.0,
                332.0,
                130.0,
                24.0,
                "pointer",
                400,
                12.5,
                rgba(TITLE_TEXT, 0.70),
            ));
        }

        scene.add(p.latin(
            x + 4.0,
            632.0,
            300.0,
            38.0,
            spec.label,
            700,
            26.0,
            rgba(TITLE_TEXT, 1.0),
        ));
        scene.add(p.arabic(
            x + 250.0,
            632.0,
            166.0,
            38.0,
            spec.arabic,
            700,
            20.0,
            rgba(ACTIVE_BG, 1.0),
            TextAlign::Right,
        ));
        scene.add(p.latin(
            x + 4.0,
            674.0,
            412.0,
            28.0,
            spec.description,
            400,
            14.5,
            rgba(TITLE_TEXT, 0.62),
        ));
    }
}

fn footer(p: &Painter, scene: &mut Scene, time: f32) {
    let muted = rgba(TITLE_TEXT, 0.62);
    let faint = rgba(TITLE_TEXT, 0.44);
    let time_text = format!(
        "Frame {{ time: {time:.2}, pointer: Some(..) for Spotlight }} · each layer is a gradient node"
    );
    scene.add(p.latin(56.0, 752.0, 860.0, 26.0, &time_text, 400, 14.0, muted));
    scene.add(p.text(
        860.0,
        752.0,
        524.0,
        26.0,
        "software / OpenGL / Vulkan / WebGPU / vello-cpu",
        FONT_LATIN,
        400,
        14.0,
        muted,
        TextAlign::Right,
        TextDirection::Ltr,
    ));
    scene.add(p.latin(
        56.0,
        782.0,
        800.0,
        24.0,
        "Color is supplied by the app through Look::colors; no global palette is assumed",
        400,
        12.5,
        faint,
    ));
}

fn build_scene(width: u32, height: u32, time: f32) -> Scene {
    let p = Painter::new(width, height);
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, width as f32, height as f32),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Gradient(linear(
            (0.0, 0.0),
            (0.0, height as f32),
            vec![stop(0.0, SHELL_BG, 1.0), stop(1.0, (0.10, 0.07, 0.22), 1.0)],
        )),
        shadow: None,
    }));
    header(&p, &mut scene);
    panels(&p, &mut scene, time);
    footer(&p, &mut scene, time);
    scene
}

#[derive(Debug, Clone, PartialEq)]
struct Args {
    screenshot: PathBuf,
    frames: u32,
    width: u32,
    height: u32,
    time: f32,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let raw: Vec<String> = std::env::args().skip(1).collect();
        if raw.iter().any(|a| a == "--help" || a == "-h") {
            return Err("help".to_string());
        }
        let mut screenshot: Option<PathBuf> = None;
        let mut frames = 3u32;
        let (mut width, mut height) = (1440u32, 820u32);
        let mut time = 1.1f32;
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
                "--time" => {
                    i += 1;
                    time = raw
                        .get(i)
                        .ok_or("--time needs seconds")?
                        .parse()
                        .map_err(|_| "--time must be a finite number")?;
                    if !time.is_finite() {
                        return Err("--time must be finite".to_string());
                    }
                }
                "--size" => {
                    i += 1;
                    let s = raw.get(i).ok_or("--size needs WxH")?;
                    let (w, h) = s.split_once('x').ok_or("--size must look like 1440x820")?;
                    width = w.parse().map_err(|_| "bad width in --size")?;
                    height = h.parse().map_err(|_| "bad height in --size")?;
                    if width == 0 || height == 0 || width > 8192 || height > 8192 {
                        return Err("--size dimensions must be in 1..=8192".to_string());
                    }
                }
                other => return Err(format!("unknown argument: {other}")),
            }
            i += 1;
        }
        Ok(Self {
            screenshot: screenshot.ok_or("--screenshot <out.png> is required")?,
            frames,
            width,
            height,
            time,
        })
    }

    fn usage() -> &'static str {
        "Usage: backgrounds --screenshot <out.png> [--time S] [--frames N] [--size WxH]\n\
         \n\
         Defaults: --time 1.1 --frames 3 --size 1440x820"
    }
}

fn main() -> ExitCode {
    let args = match Args::parse() {
        Ok(a) => a,
        Err(e) if e == "help" => {
            println!("{}", Args::usage());
            return ExitCode::from(0);
        }
        Err(e) => {
            eprintln!("{e}\n{}", Args::usage());
            return ExitCode::from(2);
        }
    };

    let scene = build_scene(args.width, args.height, args.time);
    let mut backend = match SoftwareBackend::new(args.width, args.height) {
        Some(b) => b,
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
        let (_, _, px) = backend.pixels();
        let px = px.to_vec();
        match &first {
            Some(f) if *f != px => {
                eprintln!("ERROR: frame {frame} differs -- render is non-deterministic");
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
        "backgrounds: size={}x{} time={:.2} frames={} -> {} ({} bytes, deterministic)",
        args.width,
        args.height,
        args.time,
        args.frames,
        args.screenshot.display(),
        px.len()
    );
    ExitCode::from(0)
}
