//! charts -- line, bar, and sparkline widgets built from `bitras_core::chart`
//! and rendered through `bitras_software`.
//!
//! Every series is a plain `Path2D` from `line_series`, `bar_series`,
//! `sparkline`, `h_grid_lines`, or `x_positions`, filled or stroked like any
//! other path node.
//!
//! ```sh
//! cargo run -p charts -- --screenshot charts.png
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use tiny_skia::Pixmap;

use bitras_core::backend::RenderBackend;
use bitras_core::chart;
use bitras_core::color::{
    Color, Gradient, GradientSpread, GradientStop, InterpSpace, LinearGradient,
};
use bitras_core::geometry::{Path2D, Rect, StrokeCap, StrokeJoin};
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{
    Fill, Material, Node, PathNode, PathStroke, RectNode, Scene, TextAlign, TextDirection,
    TextNode, VerticalAlign,
};
use bitras_software::SoftwareBackend;

const DESIGN_W: f32 = 1440.0;
const DESIGN_H: f32 = 900.0;
const FONT_LATIN: &str = "sans-serif";
const FONT_ARABIC: &str = "Noto Naskh Arabic";

// Mirrors bitras_iced::theme::palette(ThemeMode::Dark).
const ACCENT: (f32, f32, f32) = (0.545, 0.361, 0.965);
const SHELL_BG: (f32, f32, f32) = (0.04, 0.04, 0.10);
const CARD_BG: (f32, f32, f32) = (36.0 / 255.0, 36.0 / 255.0, 54.0 / 255.0);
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
        spread: GradientSpread::Pad,
        interp: InterpSpace::Srgb,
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

    #[allow(clippy::too_many_arguments)]
    fn rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Fill,
        border_width: f32,
        border: Color,
    ) -> Node {
        Node::rect(RectNode {
            rect: self.bounds(x, y, w, h),
            border_radius: [self.w(radius); 4],
            border_width: self.w(border_width),
            border_color: border,
            material: Material::Solid,
            fill,
            shadow: None,
        })
    }

    fn stroke(&self, path: Path2D, color: Color, width: f32) -> Node {
        let mut stroke = PathStroke::solid(color, self.w(width));
        stroke.cap_start = StrokeCap::Round;
        stroke.cap_end = StrokeCap::Round;
        stroke.join = StrokeJoin::Round;
        Node::path(PathNode::stroke_styled(path, stroke))
    }

    fn fill(&self, path: Path2D, fill: Fill) -> Node {
        Node::path(PathNode::filled(path, fill))
    }
}

fn header(p: &Painter, scene: &mut Scene) {
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.62);
    scene.add(p.latin(56.0, 22.0, 640.0, 58.0, "Bitras", 700, 44.0, title));
    scene.add(p.latin(
        58.0,
        80.0,
        860.0,
        30.0,
        "2D charts | line_series, bar_series, sparkline, h_grid_lines, x_positions",
        400,
        19.0,
        muted,
    ));
    scene.add(p.arabic(
        900.0,
        26.0,
        484.0,
        44.0,
        "مخططات ثنائية الأبعاد",
        700,
        28.0,
        title,
        TextAlign::Right,
    ));
    scene.add(p.arabic(
        900.0,
        80.0,
        484.0,
        28.0,
        "خطوط · أعمدة · شبكات · مسارات قابلة للتعبئة",
        400,
        18.0,
        muted,
        TextAlign::Right,
    ));
}

fn card(p: &Painter, scene: &mut Scene, x: f32, y: f32, w: f32, h: f32) {
    scene.add(p.rect(
        x,
        y,
        w,
        h,
        22.0,
        Fill::Gradient(linear(
            (p.x(x), p.y(y)),
            (p.x(x), p.y(y + h)),
            vec![stop(0.0, CARD_BG, 0.92), stop(1.0, SHELL_BG, 0.96)],
        )),
        1.0,
        rgba(TITLE_TEXT, 0.10),
    ));
}

fn line_chart(p: &Painter, scene: &mut Scene, x: f32, y: f32, w: f32, h: f32) {
    card(p, scene, x, y, w, h);
    scene.add(p.latin(
        x + 24.0,
        y + 18.0,
        w - 48.0,
        34.0,
        "Requests / second",
        700,
        21.0,
        rgba(TITLE_TEXT, 0.96),
    ));
    scene.add(p.latin(
        x + 24.0,
        y + 54.0,
        w - 48.0,
        24.0,
        "line_series + gradient area fill",
        400,
        13.5,
        rgba(TITLE_TEXT, 0.56),
    ));

    let bounds = Rect::new(p.x(x + 28.0), p.y(y + 96.0), p.w(w - 56.0), p.w(h - 148.0));
    let grid = chart::h_grid_lines(bounds, p.w(46.0));
    scene.add(p.stroke(grid, rgba(TITLE_TEXT, 0.11), 1.2));
    let axis = chart::line_series(&[
        (bounds.x, bounds.y + bounds.height),
        (bounds.x + bounds.width, bounds.y + bounds.height),
    ]);
    scene.add(p.stroke(axis, rgba(TITLE_TEXT, 0.22), 1.3));

    let values = [0.24_f32, 0.42, 0.34, 0.60, 0.48, 0.78, 0.66, 0.92];
    let xs = chart::x_positions(bounds, values.len());
    let top = bounds.y + p.w(16.0);
    let bottom = bounds.y + bounds.height - p.w(8.0);
    let point_y = |v: f32| bottom - (bottom - top) * v;
    let points: Vec<(f32, f32)> = xs
        .iter()
        .copied()
        .zip(values.iter().map(|&v| point_y(v)))
        .collect();

    let mut area = chart::line_series(&points);
    area.line_to(*xs.last().unwrap(), bottom)
        .line_to(xs[0], bottom)
        .close();
    scene.add(p.fill(
        area,
        Fill::Gradient(linear(
            (p.x(x), top),
            (p.x(x), bottom),
            vec![stop(0.0, ACCENT, 0.42), stop(1.0, ACCENT, 0.0)],
        )),
    ));
    scene.add(p.stroke(chart::line_series(&points), accent(0.96), 3.4));
    for &(px, py) in &points {
        let mut dot = Path2D::new();
        dot.ellipse(px, py, p.w(5.0), p.w(5.0));
        scene.add(p.fill(dot, Fill::Color(rgba(SHELL_BG, 0.96))));
        let mut core = Path2D::new();
        core.ellipse(px, py, p.w(3.0), p.w(3.0));
        scene.add(p.fill(core, Fill::Color(accent(1.0))));
    }
}

fn bar_chart(p: &Painter, scene: &mut Scene, x: f32, y: f32, w: f32, h: f32) {
    card(p, scene, x, y, w, h);
    scene.add(p.latin(
        x + 24.0,
        y + 18.0,
        w - 48.0,
        34.0,
        "Frame time by scene",
        700,
        21.0,
        rgba(TITLE_TEXT, 0.96),
    ));
    scene.add(p.latin(
        x + 24.0,
        y + 54.0,
        w - 48.0,
        24.0,
        "bar_series + vertical gradient",
        400,
        13.5,
        rgba(TITLE_TEXT, 0.56),
    ));

    let bounds = Rect::new(p.x(x + 28.0), p.y(y + 96.0), p.w(w - 56.0), p.w(h - 148.0));
    scene.add(p.stroke(
        chart::h_grid_lines(bounds, p.w(46.0)),
        rgba(TITLE_TEXT, 0.11),
        1.2,
    ));
    let baseline = bounds.y + bounds.height;
    let values = [0.46_f32, 0.72, 0.38, 0.86, 0.56, 0.68, 0.94];
    let xs = chart::x_positions(bounds, values.len());
    let bar_w = p.w(30.0);
    let top = bounds.y + p.w(10.0);
    let span = baseline - top;
    let pts: Vec<(f32, f32)> = xs
        .iter()
        .zip(values.iter())
        .map(|(&cx, &v)| (cx - bar_w * 0.5, baseline - span * v))
        .collect();
    let bars = chart::bar_series(&pts, bar_w, baseline, 1.0);
    scene.add(p.fill(
        bars,
        Fill::Gradient(linear(
            (p.x(x), top),
            (p.x(x), baseline),
            vec![stop(0.0, ACTIVE_BG, 0.92), stop(1.0, ACCENT, 0.55)],
        )),
    ));
    scene.add(p.stroke(
        chart::line_series(&[(bounds.x, baseline), (bounds.x + bounds.width, baseline)]),
        rgba(TITLE_TEXT, 0.22),
        1.3,
    ));
}

#[allow(clippy::too_many_arguments)]
fn small_cards(
    p: &Painter,
    scene: &mut Scene,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    title: &str,
    values: &[f32],
) {
    card(p, scene, x, y, w, h);
    scene.add(p.latin(
        x + 22.0,
        y + 16.0,
        w - 44.0,
        30.0,
        title,
        700,
        19.0,
        rgba(TITLE_TEXT, 0.96),
    ));
    scene.add(p.latin(
        x + 22.0,
        y + 46.0,
        w - 44.0,
        22.0,
        "sparkline() normalised to bounds",
        400,
        12.5,
        rgba(TITLE_TEXT, 0.52),
    ));
    let bounds = Rect::new(p.x(x + 22.0), p.y(y + 82.0), p.w(w - 44.0), p.w(h - 108.0));
    let path = chart::sparkline(values, bounds);
    scene.add(p.stroke(path, rgba(ACTIVE_BG, 0.95), 3.0));
    let min = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let last = *values.last().unwrap();
    let last_x = bounds.x + bounds.width;
    let last_y = bounds.y + bounds.height * (1.0 - (last - min) / (max - min).max(f32::EPSILON));
    let mut dot = Path2D::new();
    dot.ellipse(last_x, last_y, p.w(5.5), p.w(5.5));
    scene.add(p.fill(dot, Fill::Color(rgba(SHELL_BG, 0.95))));
    let mut core = Path2D::new();
    core.ellipse(last_x, last_y, p.w(3.2), p.w(3.2));
    scene.add(p.fill(core, Fill::Color(rgba(ACTIVE_BG, 1.0))));
}

fn footer(p: &Painter, scene: &mut Scene) {
    let muted = rgba(TITLE_TEXT, 0.62);
    let faint = rgba(TITLE_TEXT, 0.44);
    scene.add(p.latin(
        56.0,
        836.0,
        820.0,
        26.0,
        "Pure Path2D builders; the same paths feed scene nodes or the iced canvas bridge",
        400,
        14.0,
        muted,
    ));
    scene.add(p.text(
        820.0,
        836.0,
        564.0,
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
        866.0,
        820.0,
        24.0,
        "Charts are library-only by design: no backend owns chart state",
        400,
        12.5,
        faint,
    ));
}

fn build_scene(width: u32, height: u32) -> Scene {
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
            vec![stop(0.0, SHELL_BG, 1.0), stop(1.0, (0.09, 0.07, 0.20), 1.0)],
        )),
        shadow: None,
    }));
    header(&p, &mut scene);
    line_chart(&p, &mut scene, 56.0, 140.0, 830.0, 440.0);
    bar_chart(&p, &mut scene, 910.0, 140.0, 474.0, 440.0);
    small_cards(
        &p,
        &mut scene,
        56.0,
        604.0,
        414.0,
        200.0,
        "Latency",
        &[0.42, 0.38, 0.56, 0.48, 0.66, 0.52, 0.74, 0.62, 0.58, 0.70],
    );
    small_cards(
        &p,
        &mut scene,
        488.0,
        604.0,
        414.0,
        200.0,
        "Cache hit rate",
        &[0.30, 0.44, 0.52, 0.48, 0.64, 0.72, 0.68, 0.80, 0.86, 0.92],
    );
    small_cards(
        &p,
        &mut scene,
        920.0,
        604.0,
        464.0,
        200.0,
        "Queue depth",
        &[0.82, 0.68, 0.74, 0.52, 0.60, 0.44, 0.50, 0.34, 0.28, 0.18],
    );
    footer(&p, &mut scene);
    scene
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Args {
    screenshot: PathBuf,
    frames: u32,
    width: u32,
    height: u32,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let raw: Vec<String> = std::env::args().skip(1).collect();
        if raw.iter().any(|a| a == "--help" || a == "-h") {
            return Err("help".to_string());
        }
        let mut screenshot: Option<PathBuf> = None;
        let mut frames = 3u32;
        let (mut width, mut height) = (1440u32, 900u32);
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
                    let (w, h) = s.split_once('x').ok_or("--size must look like 1440x900")?;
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
        })
    }

    fn usage() -> &'static str {
        "Usage: charts --screenshot <out.png> [--frames N] [--size WxH]\n\
         \n\
         Defaults: --frames 3 --size 1440x900"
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

    let scene = build_scene(args.width, args.height);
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
        "charts: size={}x{} frames={} -> {} ({} bytes, deterministic)",
        args.width,
        args.height,
        args.frames,
        args.screenshot.display(),
        px.len()
    );
    ExitCode::from(0)
}
