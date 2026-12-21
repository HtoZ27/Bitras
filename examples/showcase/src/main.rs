//! showcase -- feature tour built from live Bitras modules.
//!
//! The scene exercises `bitras_core::background`, `bitras_core::chart`,
//! `bitras_core::color`, `SvgDocument::parse`, `Path2D` fills/strokes/clips,
//! physical glass optics, and Latin/Arabic text, then renders through
//! `bitras_software`.
//!
//! ```sh
//! cargo run -p showcase -- --screenshot showcase.png
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use tiny_skia::Pixmap;

use bitras_core::backend::RenderBackend;
use bitras_core::background::{self, Background, Frame, Look as BackgroundLook};
use bitras_core::chart;
use bitras_core::color::{
    Color, Gradient, GradientSpread, GradientStop, InterpSpace, LinearGradient, RadialGradient,
    SweepGradient,
};
use bitras_core::geometry::{mat4_mul, Path2D, Rect, StrokeCap, StrokeJoin};
use bitras_core::lighting::{GlassLight, GlassOptics};
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{
    ClipPath, ClipRule, Fill, MaskStyle, Material, Node, PathNode, PathStroke, RectNode, Scene,
    Shadow, SvgNode, TextAlign, TextDirection, TextNode, VerticalAlign,
};
use bitras_core::svg::SvgDocument;
use bitras_software::SoftwareBackend;

const DESIGN_W: f32 = 1440.0;
const DESIGN_H: f32 = 1440.0;
const FONT_LATIN: &str = "sans-serif";
const FONT_ARABIC: &str = "Noto Naskh Arabic";

// Values mirrored from bitras_iced::theme::palette(ThemeMode::Dark).
const ACCENT: (f32, f32, f32) = (0.545, 0.361, 0.965);
const SHELL_BG: (f32, f32, f32) = (0.04, 0.04, 0.10);
const CARD_BG: (f32, f32, f32) = (36.0 / 255.0, 36.0 / 255.0, 54.0 / 255.0);
const TITLE_TEXT: (f32, f32, f32) = (226.0 / 255.0, 232.0 / 255.0, 240.0 / 255.0);
const ACTIVE_BG: (f32, f32, f32) = (1.0, 200.0 / 255.0, 50.0 / 255.0);
const ACTIVE_EDGE: (f32, f32, f32) = (220.0 / 255.0, 170.0 / 255.0, 30.0 / 255.0);

const SVG_MARKUP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 564 198">
  <defs>
    <linearGradient id="sky" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#242436"/>
      <stop offset="1" stop-color="#0a0a1a"/>
    </linearGradient>
    <radialGradient id="orb" cx="0.35" cy="0.3" r="0.75">
      <stop offset="0" stop-color="#ffe9a3"/>
      <stop offset="0.45" stop-color="#ffc832"/>
      <stop offset="1" stop-color="#b8790a"/>
    </radialGradient>
    <linearGradient id="wave" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0" stop-color="#8b5cf6"/>
      <stop offset="1" stop-color="#c084fc"/>
    </linearGradient>
    <pattern id="grid" width="22" height="22" patternUnits="userSpaceOnUse">
      <path d="M22 0 H0 V22" fill="none" stroke="#e2e8f0" stroke-opacity="0.12" stroke-width="1"/>
    </pattern>
    <clipPath id="frame"><rect x="0" y="0" width="564" height="198" rx="18"/></clipPath>
  </defs>
  <g clip-path="url(#frame)">
    <rect width="564" height="198" fill="url(#sky)"/>
    <rect width="564" height="198" fill="url(#grid)"/>
    <circle cx="116" cy="102" r="58" fill="url(#orb)"/>
    <circle cx="116" cy="102" r="80" fill="none" stroke="#e2e8f0" stroke-opacity="0.25" stroke-width="2" stroke-dasharray="5 7"/>
    <path d="M212 166 C 246 112, 306 58, 378 82 C 434 100, 470 136, 528 94 L 528 184 L 212 184 Z" fill="url(#wave)" opacity="0.92"/>
    <path d="M212 166 C 246 112, 306 58, 378 82 C 434 100, 470 136, 528 94" fill="none" stroke="#e2e8f0" stroke-width="3" stroke-linecap="round"/>
    <rect x="374" y="24" width="154" height="50" rx="16" fill="#0a0a1a" fill-opacity="0.72" stroke="#8b5cf6" stroke-width="2"/>
    <circle cx="427" cy="49" r="5" fill="#ffc832"/>
    <circle cx="451" cy="49" r="5" fill="#c084fc"/>
    <circle cx="475" cy="49" r="5" fill="#8b5cf6" fill-opacity="0.7"/>
  </g>
</svg>"##;

fn rgba(rgb: (f32, f32, f32), a: f32) -> Color {
    Color::rgba(rgb.0, rgb.1, rgb.2, a)
}

fn accent(alpha: f32) -> Color {
    rgba(ACCENT, alpha)
}

fn darker(c: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::rgba(c.r * (1.0 - t), c.g * (1.0 - t), c.b * (1.0 - t), c.a)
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

fn radial(center: (f32, f32), radius: f32, stops: Vec<GradientStop>) -> Gradient {
    Gradient::Radial(RadialGradient {
        center,
        radius,
        focal_center: center,
        focal_radius: 0.0,
        spread: GradientSpread::Pad,
        interp: InterpSpace::Srgb,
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

    fn frame(&self, node: &mut RectNode) {
        node.rect = self.bounds(node.rect.x, node.rect.y, node.rect.width, node.rect.height);
        for r in &mut node.border_radius {
            *r = self.w(*r);
        }
        node.border_width = self.w(node.border_width);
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
        let mut node = RectNode {
            rect: Rect::new(x, y, w, h),
            border_radius: [radius; 4],
            border_width,
            border_color: border,
            material: Material::Solid,
            fill,
            shadow: None,
        };
        self.frame(&mut node);
        Node::rect(node)
    }

    #[allow(clippy::too_many_arguments)]
    fn card(&self, x: f32, y: f32, w: f32, h: f32, fill: Fill, material: Material) -> Node {
        let mut node = RectNode {
            rect: Rect::new(x, y, w, h),
            border_radius: [22.0; 4],
            border_width: 1.2,
            border_color: rgba(TITLE_TEXT, 0.14),
            material,
            fill,
            shadow: Some(Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.38),
                offset: (0.0, self.w(10.0)),
                blur_radius: self.w(26.0),
                style: MaskStyle::Normal,
            }),
        };
        self.frame(&mut node);
        Node::rect(node)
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
        760.0,
        30.0,
        "2D / 2.5D render engine | scene graph -> command stream -> five backends",
        400,
        19.0,
        muted,
    ));
    scene.add(p.arabic(
        860.0,
        28.0,
        524.0,
        44.0,
        "محرك رسم 2D و 2.5D",
        700,
        28.0,
        title,
        TextAlign::Right,
    ));
    scene.add(p.arabic(
        800.0,
        80.0,
        584.0,
        28.0,
        "خلفيات متحركة · مسارات · تدرجات · زجاج · نص",
        400,
        18.0,
        muted,
        TextAlign::Right,
    ));
}

fn card_shell() -> (Fill, Material) {
    (Fill::Color(rgba(CARD_BG, 0.78)), Material::Solid)
}

fn backgrounds_card(p: &Painter, scene: &mut Scene) {
    let (fill, material) = card_shell();
    scene.add(p.card(56.0, 132.0, 676.0, 316.0, fill, material));
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.60);
    scene.add(p.latin(
        94.0,
        150.0,
        420.0,
        34.0,
        "Animated backgrounds",
        700,
        24.0,
        title,
    ));
    scene.add(p.latin(
        94.0,
        186.0,
        580.0,
        24.0,
        "bitras_core::background::layers / Aurora, Shimmer, Spotlight",
        400,
        14.5,
        muted,
    ));
    scene.add(p.arabic(
        520.0,
        150.0,
        174.0,
        34.0,
        "خلفيات متحركة",
        700,
        20.0,
        rgba(ACTIVE_BG, 1.0),
        TextAlign::Right,
    ));

    let indigo = (0.20, 0.14, 0.46);
    let kinds = [
        (
            Background::Aurora,
            "Aurora",
            [rgba(indigo, 1.0), accent(1.0)],
        ),
        (
            Background::Shimmer,
            "Shimmer",
            [rgba((0.08, 0.07, 0.18), 1.0), accent(1.0)],
        ),
        (
            Background::Spotlight,
            "Spotlight",
            [rgba(SHELL_BG, 1.0), darker(accent(1.0), 0.55)],
        ),
    ];
    for (i, (kind, label, colors)) in kinds.into_iter().enumerate() {
        let x = 94.0 + i as f32 * 206.0;
        let tile = p.bounds(x, 226.0, 188.0, 132.0);
        let look = BackgroundLook {
            colors,
            speed: 1.0,
            intensity: 1.0,
            radius: [p.w(16.0); 4],
        };
        let frame = Frame {
            time: 1.1,
            pointer: Some((p.x(x + 140.0), p.y(226.0 + 48.0))),
        };
        for node in background::layers(kind, tile, look, frame) {
            scene.add(node);
        }
        scene.add(p.text(
            x,
            368.0,
            188.0,
            28.0,
            label,
            FONT_LATIN,
            700,
            17.0,
            title,
            TextAlign::Center,
            TextDirection::Ltr,
        ));
    }
    scene.add(p.latin(
        94.0,
        402.0,
        600.0,
        24.0,
        "Frame::at(1.1 s) · every layer is a portable gradient node",
        400,
        13.5,
        muted,
    ));
}

fn svg_card(p: &Painter, scene: &mut Scene) {
    let (fill, material) = card_shell();
    scene.add(p.card(756.0, 132.0, 628.0, 316.0, fill, material));
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.60);
    scene.add(p.latin(788.0, 150.0, 360.0, 34.0, "SVG document", 700, 24.0, title));
    scene.add(p.latin(
        788.0,
        186.0,
        560.0,
        24.0,
        "SvgDocument::parse / gradients, pattern, clipPath, dasharray",
        400,
        14.5,
        muted,
    ));
    let document = SvgDocument::parse(SVG_MARKUP).expect("embedded SVG parses");
    scene.add(Node::svg(SvgNode {
        rect: p.bounds(788.0, 222.0, 564.0, 198.0),
        document: Arc::new(document),
        color: None,
        rotation: 0.0,
    }));
}

fn charts_card(p: &Painter, scene: &mut Scene) {
    let (fill, material) = card_shell();
    scene.add(p.card(56.0, 468.0, 404.0, 356.0, fill, material));
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.60);
    scene.add(p.latin(88.0, 486.0, 320.0, 34.0, "2D charts", 700, 24.0, title));
    scene.add(p.latin(
        88.0,
        522.0,
        340.0,
        24.0,
        "bitras_core::chart / bars, sparkline, grid, dots",
        400,
        14.0,
        muted,
    ));

    let bounds = p.bounds(96.0, 572.0, 324.0, 180.0);
    let grid = chart::h_grid_lines(bounds, p.w(45.0));
    let mut grid_node = PathNode::stroke(grid, rgba(TITLE_TEXT, 0.14), p.w(1.2));
    grid_node.stroke = Some(PathStroke::solid(rgba(TITLE_TEXT, 0.14), p.w(1.2)));
    scene.add(Node::path(grid_node));

    let values = [0.32_f32, 0.55, 0.42, 0.78, 0.63, 0.90, 0.70];
    let xs = chart::x_positions(bounds, values.len());
    let point_y = |v: f32| bounds.bottom() - bounds.height * v;

    let bar_width = p.w(24.0);
    let bar_points: Vec<(f32, f32)> = xs
        .iter()
        .zip(values.iter())
        .map(|(&x, &v)| (x - bar_width * 0.5, point_y(v)))
        .collect();
    let bars = chart::bar_series(&bar_points, bar_width, bounds.bottom(), 1.0);
    scene.add(Node::path(PathNode::filled(
        bars,
        Fill::Gradient(linear(
            (bounds.x, bounds.y),
            (bounds.x, bounds.bottom()),
            vec![stop(0.0, ACCENT, 0.72), stop(1.0, ACCENT, 0.14)],
        )),
    )));

    let line_points: Vec<(f32, f32)> = xs
        .iter()
        .copied()
        .zip(values.iter().map(|&v| point_y(v)))
        .collect();
    let mut area = chart::line_series(&line_points);
    area.line_to(*xs.last().unwrap(), bounds.bottom())
        .line_to(xs[0], bounds.bottom())
        .close();
    scene.add(Node::path(PathNode::filled(
        area,
        Fill::Gradient(linear(
            (bounds.x, bounds.y),
            (bounds.x, bounds.bottom()),
            vec![stop(0.0, ACTIVE_BG, 0.24), stop(1.0, ACTIVE_BG, 0.0)],
        )),
    )));

    let spark = chart::sparkline(&values, bounds);
    let mut spark_stroke = PathStroke::solid(rgba(ACTIVE_BG, 1.0), p.w(3.2));
    spark_stroke.cap_start = StrokeCap::Round;
    spark_stroke.cap_end = StrokeCap::Round;
    spark_stroke.join = StrokeJoin::Round;
    scene.add(Node::path(PathNode::stroke_styled(spark, spark_stroke)));

    for &(x, y) in &line_points {
        let mut dot = Path2D::new();
        dot.ellipse(x, y, p.w(5.0), p.w(5.0));
        scene.add(Node::path(PathNode::fill(dot, rgba(SHELL_BG, 1.0))));
        let mut core = Path2D::new();
        core.ellipse(x, y, p.w(3.0), p.w(3.0));
        scene.add(Node::path(PathNode::fill(core, rgba(ACTIVE_BG, 1.0))));
    }

    scene.add(p.latin(
        88.0,
        774.0,
        340.0,
        26.0,
        "bar_series · sparkline · line_series · x_positions",
        400,
        13.5,
        muted,
    ));
}

fn paths_card(p: &Painter, scene: &mut Scene) {
    let (fill, material) = card_shell();
    scene.add(p.card(476.0, 468.0, 420.0, 356.0, fill, material));
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.60);
    scene.add(p.latin(508.0, 486.0, 360.0, 34.0, "Vector paths", 700, 24.0, title));
    scene.add(p.latin(
        508.0,
        522.0,
        356.0,
        24.0,
        "Path2D / arc, cubic, conic, clip, gradient stroke",
        400,
        14.0,
        muted,
    ));

    let frame = p.rect(
        508.0,
        556.0,
        356.0,
        196.0,
        18.0,
        Fill::Gradient(linear(
            (p.x(508.0), p.y(556.0)),
            (p.x(864.0), p.y(752.0)),
            vec![stop(0.0, CARD_BG, 0.9), stop(1.0, SHELL_BG, 0.95)],
        )),
        1.0,
        rgba(TITLE_TEXT, 0.10),
    );
    scene.add(frame);

    let mut content: Vec<Node> = Vec::new();

    let mut halo = Path2D::new();
    halo.ellipse(p.x(864.0), p.y(752.0), p.w(120.0), p.w(120.0));
    content.push(Node::path(PathNode::filled(
        halo,
        Fill::Color(accent(0.16)),
    )));

    let mut ring = Path2D::new();
    ring.arc(p.x(584.0), p.y(654.0), p.w(46.0), -2.45, 1.95);
    let mut ring_stroke = PathStroke::solid(rgba(ACTIVE_BG, 1.0), p.w(10.0));
    ring_stroke.cap_start = StrokeCap::Round;
    ring_stroke.cap_end = StrokeCap::Round;
    ring_stroke.join = StrokeJoin::Round;
    ring_stroke.gradient = Some(linear(
        (p.x(536.0), p.y(606.0)),
        (p.x(632.0), p.y(704.0)),
        vec![stop(0.0, ACTIVE_BG, 1.0), stop(1.0, ACCENT, 1.0)],
    ));
    content.push(Node::path(PathNode::stroke_styled(ring, ring_stroke)));

    let mut dot = Path2D::new();
    dot.ellipse(p.x(584.0), p.y(654.0), p.w(20.0), p.w(20.0));
    content.push(Node::path(PathNode::filled(
        dot,
        Fill::Gradient(radial(
            (p.x(578.0), p.y(646.0)),
            p.w(30.0),
            vec![stop(0.0, TITLE_TEXT, 0.95), stop(1.0, ACCENT, 0.85)],
        )),
    )));

    let mut wave = Path2D::new();
    wave.move_to(p.x(660.0), p.y(684.0))
        .cubic_to(
            p.x(696.0),
            p.y(618.0),
            p.x(766.0),
            p.y(584.0),
            p.x(832.0),
            p.y(618.0),
        )
        .cubic_to(
            p.x(806.0),
            p.y(668.0),
            p.x(746.0),
            p.y(704.0),
            p.x(660.0),
            p.y(684.0),
        )
        .close();
    let mut wave_node = PathNode::filled(
        wave,
        Fill::Gradient(Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Oklab,
            start: (p.x(660.0), p.y(612.0)),
            end: (p.x(832.0), p.y(700.0)),
            stops: vec![stop(0.0, ACCENT, 0.95), stop(1.0, ACTIVE_BG, 0.92)],
            dither: false,
        })),
    );
    let mut wave_stroke = PathStroke::solid(rgba(TITLE_TEXT, 0.50), p.w(2.0));
    wave_stroke.join = StrokeJoin::Round;
    wave_node.stroke = Some(wave_stroke);
    content.push(Node::path(wave_node));

    let mut leaf = Path2D::new();
    leaf.move_to(p.x(692.0), p.y(716.0))
        .conic_to(p.x(700.0), p.y(684.0), p.x(730.0), p.y(700.0), 0.72)
        .quad_to(p.x(720.0), p.y(720.0), p.x(692.0), p.y(716.0))
        .close();
    content.push(Node::path(PathNode::filled(
        leaf,
        Fill::Gradient(linear(
            (p.x(692.0), p.y(684.0)),
            (p.x(730.0), p.y(720.0)),
            vec![stop(0.0, ACTIVE_BG, 0.95), stop(1.0, ACTIVE_EDGE, 0.85)],
        )),
    )));

    let mut badge = Path2D::new();
    badge.add_rounded_rect(p.bounds(660.0, 574.0, 136.0, 34.0), [p.w(17.0); 4]);
    content.push(Node::path(PathNode::filled(
        badge,
        Fill::Gradient(linear(
            (p.x(660.0), p.y(574.0)),
            (p.x(796.0), p.y(608.0)),
            vec![stop(0.0, ACTIVE_BG, 0.95), stop(1.0, ACTIVE_EDGE, 0.95)],
        )),
    )));
    content.push(p.text(
        660.0,
        574.0,
        136.0,
        34.0,
        "Path2D",
        FONT_LATIN,
        700,
        15.5,
        rgba(SHELL_BG, 1.0),
        TextAlign::Center,
        TextDirection::Ltr,
    ));

    let mut clip_rect = Path2D::new();
    clip_rect.add_rounded_rect(p.bounds(508.0, 556.0, 356.0, 196.0), [p.w(18.0); 4]);
    let mut group = Node::group(content);
    group.clip_path = Some(ClipPath {
        path: clip_rect,
        rule: ClipRule::NonZero,
    });
    scene.add(group);

    scene.add(p.latin(
        508.0,
        780.0,
        356.0,
        24.0,
        "arc + conic + cubic curves / round caps / clip path",
        400,
        13.5,
        muted,
    ));
}

fn translation(x: f32, y: f32) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, 0.0, 1.0,
    ]
}

fn rotation_x(deg: f32) -> [f32; 16] {
    let (s, c) = deg.to_radians().sin_cos();
    [
        1.0, 0.0, 0.0, 0.0, 0.0, c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

fn rotation_y(deg: f32) -> [f32; 16] {
    let (s, c) = deg.to_radians().sin_cos();
    [
        c, 0.0, -s, 0.0, 0.0, 1.0, 0.0, 0.0, s, 0.0, c, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

fn perspective(camera_distance: f32) -> [f32; 16] {
    let mut m = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    m[11] = -1.0 / camera_distance.max(1.0);
    m
}

fn tilt_matrix(cx: f32, cy: f32, rx_deg: f32, ry_deg: f32, camera_distance: f32) -> [f32; 16] {
    let rot = mat4_mul(&rotation_x(rx_deg), &rotation_y(ry_deg));
    let view = mat4_mul(&perspective(camera_distance), &rot);
    mat4_mul(&translation(cx, cy), &view)
}

#[allow(clippy::too_many_arguments)]
fn tilted_rect(
    p: &Painter,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    rx_deg: f32,
    ry_deg: f32,
    camera_distance: f32,
    radius: f32,
    fill: Fill,
    border_width: f32,
    border: Color,
) -> Node {
    let ww = p.w(w);
    let hh = p.w(h);
    let node = RectNode {
        rect: Rect::new(-ww * 0.5, -hh * 0.5, ww, hh),
        border_radius: [p.w(radius); 4],
        border_width: p.w(border_width),
        border_color: border,
        material: Material::Solid,
        fill,
        shadow: None,
    };
    let mut out = Node::rect(node);
    out.transform = Some(tilt_matrix(
        p.x(cx),
        p.y(cy),
        rx_deg,
        ry_deg,
        p.w(camera_distance),
    ));
    out
}

fn glass_card(p: &Painter, scene: &mut Scene) {
    let (fill, material) = card_shell();
    scene.add(p.card(920.0, 468.0, 464.0, 356.0, fill, material));
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.60);
    scene.add(p.latin(
        952.0,
        486.0,
        320.0,
        34.0,
        "Physical glass",
        700,
        24.0,
        title,
    ));
    scene.add(p.latin(
        952.0,
        522.0,
        400.0,
        24.0,
        "Material::LitGlass / GlassOptics::physical_default()",
        400,
        14.0,
        muted,
    ));

    scene.add(p.rect(
        952.0,
        556.0,
        400.0,
        196.0,
        20.0,
        Fill::Gradient(linear(
            (p.x(952.0), p.y(556.0)),
            (p.x(1352.0), p.y(752.0)),
            vec![stop(0.0, CARD_BG, 0.96), stop(1.0, SHELL_BG, 0.98)],
        )),
        1.0,
        rgba(TITLE_TEXT, 0.08),
    ));

    let mut orb_a = Path2D::new();
    orb_a.ellipse(p.x(1030.0), p.y(654.0), p.w(48.0), p.w(48.0));
    scene.add(Node::path(PathNode::filled(
        orb_a,
        Fill::Gradient(radial(
            (p.x(1014.0), p.y(638.0)),
            p.w(76.0),
            vec![
                stop(0.0, (1.0, 0.90, 0.64), 1.0),
                stop(0.55, ACTIVE_BG, 0.95),
                stop(1.0, ACTIVE_EDGE, 0.35),
            ],
        )),
    )));
    let mut orb_b = Path2D::new();
    orb_b.ellipse(p.x(1188.0), p.y(690.0), p.w(58.0), p.w(58.0));
    scene.add(Node::path(PathNode::filled(
        orb_b,
        Fill::Gradient(radial(
            (p.x(1170.0), p.y(672.0)),
            p.w(86.0),
            vec![
                stop(0.0, (0.84, 0.70, 1.0), 0.95),
                stop(0.6, ACCENT, 0.9),
                stop(
                    1.0,
                    (ACCENT.0 * 0.45, ACCENT.1 * 0.45, ACCENT.2 * 0.45),
                    0.4,
                ),
            ],
        )),
    )));
    let mut orb_c = Path2D::new();
    orb_c.ellipse(p.x(1304.0), p.y(618.0), p.w(34.0), p.w(34.0));
    scene.add(Node::path(PathNode::filled(
        orb_c,
        Fill::Gradient(radial(
            (p.x(1296.0), p.y(608.0)),
            p.w(50.0),
            vec![
                stop(0.0, TITLE_TEXT, 0.95),
                stop(0.5, ACTIVE_BG, 0.85),
                stop(1.0, ACTIVE_EDGE, 0.3),
            ],
        )),
    )));

    let mut glass = RectNode {
        rect: Rect::new(990.0, 586.0, 324.0, 140.0),
        border_radius: [28.0; 4],
        border_width: 1.5,
        border_color: rgba(TITLE_TEXT, 0.32),
        material: Material::LitGlass {
            blur_radius: 0.0,
            tint: accent(0.10),
            optics: GlassOptics::physical_default(),
            fluence: None,
            lights: Vec::new(),
            glass_lights: vec![GlassLight {
                pos: [p.x(1152.0), p.y(630.0), p.w(180.0), p.w(22.0)],
                color: [255.0, 214.0, 120.0, 0.0],
            }],
        },
        fill: Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
        shadow: None,
    };
    p.frame(&mut glass);
    scene.add(Node::rect(glass));

    scene.add(p.text(
        1010.0,
        632.0,
        286.0,
        34.0,
        "Physical glass",
        FONT_LATIN,
        700,
        21.0,
        rgba(TITLE_TEXT, 1.0),
        TextAlign::Left,
        TextDirection::Ltr,
    ));
    scene.add(p.arabic(
        1010.0,
        670.0,
        286.0,
        30.0,
        "زجاج فيزيائي",
        700,
        19.0,
        rgba(ACTIVE_BG, 1.0),
        TextAlign::Right,
    ));
    scene.add(p.latin(
        952.0,
        780.0,
        400.0,
        24.0,
        "Snell trace · Fresnel · dispersion · GGX",
        400,
        13.5,
        muted,
    ));
}

fn depth_card(p: &Painter, scene: &mut Scene) {
    let (fill, material) = card_shell();
    scene.add(p.card(56.0, 840.0, 1328.0, 218.0, fill, material));
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.62);
    scene.add(p.latin(
        94.0,
        850.0,
        260.0,
        32.0,
        "2.5D projection",
        700,
        22.0,
        title,
    ));
    scene.add(p.arabic(
        280.0,
        850.0,
        170.0,
        32.0,
        "إسقاط منظوري",
        700,
        17.5,
        rgba(ACTIVE_BG, 1.0),
        TextAlign::Right,
    ));
    scene.add(p.latin(
        94.0,
        882.0,
        366.0,
        24.0,
        "Projective matrices on the z = 0 plane",
        400,
        13.5,
        muted,
    ));
    let lines = [
        "Node.transform: [f32; 16]",
        "projected rects + paths, clipped at the horizon",
        "inverse-homography gradient sampling",
        "GPU warps text / images / SVG; CPU affine",
    ];
    for (i, line) in lines.iter().enumerate() {
        scene.add(p.latin(
            94.0,
            912.0 + i as f32 * 21.0,
            374.0,
            20.0,
            line,
            400,
            12.5,
            rgba(TITLE_TEXT, if i == 0 { 0.86 } else { 0.58 }),
        ));
    }
    scene.add(p.arabic(
        94.0,
        1006.0,
        358.0,
        26.0,
        "مستويات مائلة · مسارات · تدرجات دقيقة",
        400,
        14.0,
        muted,
        TextAlign::Right,
    ));

    scene.add(p.rect(
        474.0,
        852.0,
        872.0,
        194.0,
        16.0,
        Fill::Gradient(linear(
            (p.x(474.0), p.y(852.0)),
            (p.x(474.0), p.y(1046.0)),
            vec![stop(0.0, CARD_BG, 0.92), stop(1.0, SHELL_BG, 0.98)],
        )),
        1.0,
        rgba(TITLE_TEXT, 0.08),
    ));

    let floor_center = (910.0, 982.0);
    let floor_transform = tilt_floor(p, floor_center.0, floor_center.1, 60.0, 560.0);
    let cols = 5;
    let rows = 4;
    let lw = 700.0;
    let lh = 190.0;
    let cw = lw / cols as f32;
    let ch = lh / rows as f32;
    for row in 0..rows {
        for col in 0..cols {
            let shade = if (row + col) % 2 == 0 {
                ACCENT
            } else {
                ACTIVE_BG
            };
            let alpha = if (row + col) % 2 == 0 { 0.16 } else { 0.07 };
            let tile = RectNode {
                rect: Rect::new(
                    p.w(-lw * 0.5 + col as f32 * cw + cw * 0.04),
                    p.w(-lh * 0.5 + row as f32 * ch + ch * 0.06),
                    p.w(cw * 0.92),
                    p.w(ch * 0.88),
                ),
                border_radius: [p.w(3.0); 4],
                border_width: 0.0,
                border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                material: Material::Solid,
                fill: Fill::Gradient(linear(
                    (
                        p.w(-lw * 0.5 + col as f32 * cw),
                        p.w(-lh * 0.5 + row as f32 * ch),
                    ),
                    (
                        p.w(-lw * 0.5 + (col + 1) as f32 * cw),
                        p.w(-lh * 0.5 + (row + 1) as f32 * ch),
                    ),
                    vec![stop(0.0, shade, alpha), stop(1.0, shade, alpha * 0.25)],
                )),
                shadow: None,
            };
            let mut node = Node::rect(tile);
            node.transform = Some(floor_transform);
            scene.add(node);
        }
    }
    let mut grid = Path2D::new();
    let x0 = p.w(-lw * 0.5);
    let x1 = p.w(lw * 0.5);
    let y0 = p.w(-lh * 0.5);
    let y1 = p.w(lh * 0.5);
    for i in 0..=cols {
        let x = x0 + (x1 - x0) * i as f32 / cols as f32;
        grid.move_to(x, y0).line_to(x, y1);
    }
    for j in 0..=rows {
        let y = y0 + (y1 - y0) * j as f32 / rows as f32;
        grid.move_to(x0, y).line_to(x1, y);
    }
    let mut grid_stroke = PathStroke::solid(accent(0.42), p.w(1.1));
    grid_stroke.join = StrokeJoin::Round;
    let mut grid_node = Node::path(PathNode::stroke_styled(grid, grid_stroke));
    grid_node.transform = Some(floor_transform);
    scene.add(grid_node);

    let mut glow = Path2D::new();
    glow.ellipse(p.x(910.0), p.y(920.0), p.w(250.0), p.w(56.0));
    scene.add(Node::path(PathNode::filled(
        glow,
        Fill::Gradient(radial(
            (p.x(910.0), p.y(920.0)),
            p.w(260.0),
            vec![stop(0.0, ACCENT, 0.32), stop(1.0, ACCENT, 0.0)],
        )),
    )));

    for (dx, dy, alpha) in [(24.0, 14.0, 0.10), (12.0, 7.0, 0.18)] {
        scene.add(tilted_rect(
            p,
            910.0 + dx,
            902.0 + dy,
            250.0,
            124.0,
            7.0,
            -7.0,
            560.0,
            16.0,
            Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            1.2,
            accent(alpha),
        ));
    }

    scene.add(tilted_rect(
        p,
        668.0,
        908.0,
        168.0,
        98.0,
        9.0,
        26.0,
        560.0,
        14.0,
        Fill::Gradient(linear(
            (p.w(-84.0), p.w(-49.0)),
            (p.w(84.0), p.w(49.0)),
            vec![stop(0.0, CARD_BG, 0.94), stop(1.0, ACCENT, 0.28)],
        )),
        1.2,
        accent(0.42),
    ));
    scene.add(tilted_rect(
        p,
        1162.0,
        900.0,
        160.0,
        94.0,
        8.0,
        -26.0,
        560.0,
        14.0,
        Fill::Gradient(linear(
            (p.w(-80.0), p.w(-47.0)),
            (p.w(80.0), p.w(47.0)),
            vec![stop(0.0, ACTIVE_BG, 0.80), stop(1.0, CARD_BG, 0.90)],
        )),
        1.2,
        rgba(TITLE_TEXT, 0.30),
    ));

    let hero_m = tilt_matrix(p.x(910.0), p.y(902.0), 7.0, -7.0, 560.0);
    scene.add(tilted_rect(
        p,
        910.0,
        902.0,
        250.0,
        124.0,
        7.0,
        -7.0,
        560.0,
        16.0,
        Fill::Gradient(linear(
            (p.w(-125.0), p.w(-62.0)),
            (p.w(125.0), p.w(62.0)),
            vec![
                stop(0.0, ACCENT, 0.96),
                stop(
                    1.0,
                    (ACCENT.0 * 0.38, ACCENT.1 * 0.38, ACCENT.2 * 0.38),
                    0.96,
                ),
            ],
        )),
        1.4,
        rgba(TITLE_TEXT, 0.48),
    ));

    for (x, y, w, h, alpha) in [
        (-96.0, -46.0, 72.0, 8.0, 0.42),
        (-96.0, -28.0, 108.0, 5.0, 0.22),
        (-96.0, 30.0, 50.0, 5.0, 0.20),
    ] {
        let mut bar = Path2D::new();
        bar.add_rounded_rect(Rect::new(p.w(x), p.w(y), p.w(w), p.w(h)), [p.w(h * 0.5); 4]);
        let mut node = Node::path(PathNode::filled(bar, Fill::Color(rgba(TITLE_TEXT, alpha))));
        node.transform = Some(hero_m);
        scene.add(node);
    }

    let values = [0.28_f32, 0.52, 0.40, 0.74, 0.60, 0.90, 0.68];
    let chart_bounds = Rect::new(p.w(-92.0), p.w(-10.0), p.w(184.0), p.w(52.0));
    let chart_path = chart::sparkline(&values, chart_bounds);
    let mut chart_stroke = PathStroke::solid(rgba(ACTIVE_BG, 1.0), p.w(2.6));
    chart_stroke.cap_start = StrokeCap::Round;
    chart_stroke.cap_end = StrokeCap::Round;
    chart_stroke.join = StrokeJoin::Round;
    let mut chart_node = Node::path(PathNode::stroke_styled(chart_path, chart_stroke));
    chart_node.transform = Some(hero_m);
    scene.add(chart_node);
    for (i, _v) in values.iter().enumerate() {
        let t = i as f32 / (values.len() - 1) as f32;
        let px = chart_bounds.x + chart_bounds.width * t;
        let min = values.iter().copied().fold(f32::INFINITY, f32::min);
        let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let py = chart_bounds.y
            + chart_bounds.height * (1.0 - (values[i] - min) / (max - min).max(f32::EPSILON));
        let mut dot = Path2D::new();
        dot.ellipse(px, py, p.w(3.4), p.w(3.4));
        let mut node = Node::path(PathNode::filled(dot, Fill::Color(rgba(TITLE_TEXT, 0.95))));
        node.transform = Some(hero_m);
        scene.add(node);
    }
}

fn tilt_floor(p: &Painter, cx: f32, cy: f32, rx_deg: f32, camera_distance: f32) -> [f32; 16] {
    let rot = rotation_x(rx_deg);
    let view = mat4_mul(&perspective(p.w(camera_distance)), &rot);
    mat4_mul(&translation(p.x(cx), p.y(cy)), &view)
}

fn colors_card(p: &Painter, scene: &mut Scene) {
    let (fill, material) = card_shell();
    scene.add(p.card(56.0, 1074.0, 1328.0, 312.0, fill, material));
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.60);
    scene.add(p.latin(
        94.0,
        1090.0,
        420.0,
        34.0,
        "Color & gradients",
        700,
        24.0,
        title,
    ));
    scene.add(p.latin(
        94.0,
        1124.0,
        760.0,
        24.0,
        "bitras_core::color / linear, radial, sweep, sRGB + OKLab stops, Bayer dither",
        400,
        14.5,
        muted,
    ));
    scene.add(p.arabic(
        1000.0,
        1090.0,
        346.0,
        34.0,
        "ألوان وتدرجات",
        700,
        20.0,
        rgba(ACTIVE_BG, 1.0),
        TextAlign::Right,
    ));

    let neon_violet = ACCENT;
    let neon_magenta = (244.0 / 255.0, 114.0 / 255.0, 182.0 / 255.0);
    let neon_cyan = (34.0 / 255.0, 211.0 / 255.0, 238.0 / 255.0);
    let neon_lime = (163.0 / 255.0, 230.0 / 255.0, 53.0 / 255.0);
    let neon_amber = ACTIVE_BG;

    let tile_y = 1162.0;
    let tile_h = 112.0;
    let tile_w = 148.0;
    let gap = 14.0;
    let tw = p.w(tile_w);
    let th = p.w(tile_h);
    let tiles: [(&str, &str, Fill); 4] = [
        (
            "Linear",
            "3-stop sRGB",
            Fill::Gradient(linear(
                (0.0, 0.0),
                (tw, th),
                vec![
                    stop(0.0, neon_violet, 1.0),
                    stop(0.55, neon_magenta, 1.0),
                    stop(1.0, neon_amber, 1.0),
                ],
            )),
        ),
        (
            "Radial",
            "focal highlight",
            Fill::Gradient(radial(
                (tw * 0.36, th * 0.34),
                tw * 0.82,
                vec![
                    stop(0.0, (0.88, 0.98, 1.0), 1.0),
                    stop(0.24, neon_cyan, 1.0),
                    stop(0.62, neon_violet, 1.0),
                    stop(1.0, (0.07, 0.06, 0.20), 1.0),
                ],
            )),
        ),
        (
            "Sweep",
            "conic hue ring",
            Fill::Gradient(Gradient::Sweep(SweepGradient {
                center: (tw * 0.5, th * 0.5),
                start_angle: 0.0,
                end_angle: std::f32::consts::TAU,
                interp: InterpSpace::Srgb,
                stops: vec![
                    stop(0.0, neon_cyan, 1.0),
                    stop(0.20, neon_lime, 1.0),
                    stop(0.40, neon_amber, 1.0),
                    stop(0.60, neon_magenta, 1.0),
                    stop(0.80, neon_violet, 1.0),
                    stop(1.0, neon_cyan, 1.0),
                ],
                dither: false,
            })),
        ),
        (
            "OKLab",
            "interp + dither",
            Fill::Gradient(Gradient::Linear(LinearGradient {
                spread: GradientSpread::Pad,
                interp: InterpSpace::Oklab,
                start: (p.x(94.0 + (tile_w + gap) * 3.0), p.y(tile_y)),
                end: (
                    p.x(94.0 + (tile_w + gap) * 3.0 + tile_w),
                    p.y(tile_y + tile_h),
                ),
                stops: vec![
                    stop(0.0, neon_lime, 1.0),
                    stop(0.42, neon_violet, 1.0),
                    stop(1.0, neon_magenta, 1.0),
                ],
                dither: true,
            })),
        ),
    ];

    for (i, (name, sub, fill)) in tiles.into_iter().enumerate() {
        let x = 94.0 + i as f32 * (tile_w + gap);
        scene.add(p.rect(
            x,
            tile_y,
            tile_w,
            tile_h,
            16.0,
            fill,
            1.0,
            rgba(TITLE_TEXT, 0.16),
        ));
        scene.add(p.text(
            x,
            1280.0,
            tile_w,
            20.0,
            name,
            FONT_LATIN,
            700,
            13.5,
            title,
            TextAlign::Center,
            TextDirection::Ltr,
        ));
        scene.add(p.text(
            x,
            1300.0,
            tile_w,
            18.0,
            sub,
            FONT_LATIN,
            400,
            10.5,
            muted,
            TextAlign::Center,
            TextDirection::Ltr,
        ));
    }

    let neon_x = 756.0;
    scene.add(p.latin(
        neon_x,
        1162.0,
        284.0,
        22.0,
        "Neon accents",
        700,
        15.0,
        title,
    ));
    let neons = [
        ("Violet", "#8B5CF6", neon_violet),
        ("Magenta", "#F472B6", neon_magenta),
        ("Cyan", "#22D3EE", neon_cyan),
        ("Lime", "#A3E635", neon_lime),
        ("Amber", "#FFC832", neon_amber),
    ];
    let sw_w = 48.0;
    let sw_gap = 11.0;
    for (i, (name, hex, rgb)) in neons.into_iter().enumerate() {
        let x = neon_x + i as f32 * (sw_w + sw_gap);
        let light = (
            rgb.0 + (1.0 - rgb.0) * 0.32,
            rgb.1 + (1.0 - rgb.1) * 0.32,
            rgb.2 + (1.0 - rgb.2) * 0.32,
        );
        let dark = (rgb.0 * 0.72, rgb.1 * 0.72, rgb.2 * 0.72);
        scene.add(p.rect(
            x,
            1192.0,
            sw_w,
            82.0,
            14.0,
            Fill::Gradient(linear(
                (0.0, 0.0),
                (0.0, p.w(82.0)),
                vec![
                    stop(0.0, light, 1.0),
                    stop(0.45, rgb, 1.0),
                    stop(1.0, dark, 1.0),
                ],
            )),
            1.0,
            rgba(rgb, 0.55),
        ));
        scene.add(p.text(
            x,
            1280.0,
            sw_w,
            18.0,
            name,
            FONT_LATIN,
            700,
            11.0,
            title,
            TextAlign::Center,
            TextDirection::Ltr,
        ));
        scene.add(p.text(
            x,
            1298.0,
            sw_w,
            16.0,
            hex,
            FONT_LATIN,
            400,
            9.2,
            muted,
            TextAlign::Center,
            TextDirection::Ltr,
        ));
    }

    let pal_x = 1068.0;
    scene.add(p.latin(
        pal_x,
        1162.0,
        278.0,
        22.0,
        "Dark theme palette",
        700,
        15.0,
        title,
    ));
    let palette = [
        ("Shell", "#0A0A1A", SHELL_BG),
        ("Card", "#242436", CARD_BG),
        ("Title", "#E2E8F0", TITLE_TEXT),
        ("Active", "#FFC832", ACTIVE_BG),
        ("Edge", "#DCAA1E", ACTIVE_EDGE),
        (
            "Hover",
            "#C084FC",
            (192.0 / 255.0, 132.0 / 255.0, 252.0 / 255.0),
        ),
        (
            "Off bg",
            "#282828",
            (40.0 / 255.0, 40.0 / 255.0, 40.0 / 255.0),
        ),
        (
            "Off text",
            "#5A5A5A",
            (90.0 / 255.0, 90.0 / 255.0, 90.0 / 255.0),
        ),
    ];
    for (i, (name, hex, rgb)) in palette.into_iter().enumerate() {
        let col = i % 2;
        let row = i / 2;
        let x = pal_x + col as f32 * 139.0;
        let y = 1194.0 + row as f32 * 32.0;
        scene.add(p.rect(
            x,
            y,
            22.0,
            22.0,
            6.0,
            Fill::Color(rgba(rgb, 1.0)),
            1.0,
            rgba(TITLE_TEXT, 0.18),
        ));
        let label = format!("{name} {hex}");
        scene.add(p.latin(
            x + 30.0,
            y,
            109.0,
            22.0,
            &label,
            400,
            10.5,
            rgba(TITLE_TEXT, 0.82),
        ));
    }

    scene.add(p.latin(
        94.0,
        1338.0,
        900.0,
        22.0,
        "sRGB + OKLab interpolation · ordered Bayer dithering · linear / radial / sweep gradients",
        400,
        12.5,
        muted,
    ));
    scene.add(p.arabic(
        900.0,
        1338.0,
        446.0,
        22.0,
        "تدرجات خطية وشعاعية ومخروطية",
        400,
        13.0,
        muted,
        TextAlign::Right,
    ));
}

fn footer(p: &Painter, scene: &mut Scene) {
    let muted = rgba(TITLE_TEXT, 0.55);
    scene.add(p.latin(
        56.0,
        1398.0,
        620.0,
        26.0,
        "software backend / deterministic frames verified byte-identical",
        400,
        14.0,
        muted,
    ));
    scene.add(p.text(
        700.0,
        1398.0,
        684.0,
        26.0,
        "software / OpenGL / Vulkan / WebGPU / vello-cpu",
        FONT_LATIN,
        400,
        14.0,
        muted,
        TextAlign::Right,
        TextDirection::Ltr,
    ));
}

fn build_scene(width: u32, height: u32) -> Scene {
    let p = Painter::new(width, height);
    let mut scene = Scene::new();

    let look = BackgroundLook {
        colors: [rgba(SHELL_BG, 1.0), darker(accent(1.0), 0.60)],
        speed: 1.0,
        intensity: 0.85,
        radius: [0.0; 4],
    };
    for node in background::layers(
        Background::Aurora,
        Rect::new(0.0, 0.0, width as f32, height as f32),
        look,
        Frame::at(2.4),
    ) {
        scene.add(node);
    }

    header(&p, &mut scene);
    backgrounds_card(&p, &mut scene);
    svg_card(&p, &mut scene);
    charts_card(&p, &mut scene);
    paths_card(&p, &mut scene);
    glass_card(&p, &mut scene);
    depth_card(&p, &mut scene);
    colors_card(&p, &mut scene);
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
        let (mut width, mut height) = (1440u32, 1440u32);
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
                    let (w, h) = s.split_once('x').ok_or("--size must look like 1440x1440")?;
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
        "Usage: showcase --screenshot <out.png> [--frames N] [--size WxH]\n\
         \n\
         Defaults: --frames 3 --size 1440x1440"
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
        "showcase: size={}x{} frames={} -> {} ({} bytes, deterministic)",
        args.width,
        args.height,
        args.frames,
        args.screenshot.display(),
        px.len()
    );
    ExitCode::from(0)
}
