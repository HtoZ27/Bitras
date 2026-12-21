//! depth-25d -- a 2.5D stage rendered through `bitras_software`.
//!
//! Every tilted surface is a `z = 0` plane carrying a projective
//! `Node.transform` (`[f32; 16]`). Rects and paths are projected through the
//! matrix, and gradient fills sample their local paint space through the
//! inverse homography.
//!
//! ```sh
//! cargo run -p depth-25d -- --screenshot depth-25d.png
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use tiny_skia::Pixmap;

use bitras_core::backend::RenderBackend;
use bitras_core::background::{self, Background, Frame as BackgroundFrame, Look as BackgroundLook};
use bitras_core::chart;
use bitras_core::color::{
    Color, Gradient, GradientSpread, GradientStop, InterpSpace, LinearGradient, RadialGradient,
};
use bitras_core::geometry::{mat4_mul, Path2D, Rect, StrokeCap, StrokeJoin};
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{
    ClipPath, ClipRule, Fill, Material, Node, PathNode, PathStroke, RectNode, Scene, TextAlign,
    TextDirection, TextNode, VerticalAlign,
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
const ACTIVE_EDGE: (f32, f32, f32) = (220.0 / 255.0, 170.0 / 255.0, 30.0 / 255.0);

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

fn tilt_matrix(cx: f32, cy: f32, rx_deg: f32, ry_deg: f32, camera: f32) -> [f32; 16] {
    let rot = mat4_mul(&rotation_x(rx_deg), &rotation_y(ry_deg));
    let view = mat4_mul(&perspective(camera), &rot);
    mat4_mul(&translation(cx, cy), &view)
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

    fn matrix(&self, cx: f32, cy: f32, rx: f32, ry: f32, camera: f32) -> [f32; 16] {
        tilt_matrix(self.x(cx), self.y(cy), rx, ry, self.w(camera))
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

    #[allow(clippy::too_many_arguments)]
    fn panel(
        &self,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        rx: f32,
        ry: f32,
        camera: f32,
        radius: f32,
        fill: Fill,
        border_width: f32,
        border: Color,
    ) -> Node {
        let ww = self.w(w);
        let hh = self.w(h);
        let mut node = Node::rect(RectNode {
            rect: Rect::new(-ww * 0.5, -hh * 0.5, ww, hh),
            border_radius: [self.w(radius); 4],
            border_width: self.w(border_width),
            border_color: border,
            material: Material::Solid,
            fill,
            shadow: None,
        });
        node.transform = Some(self.matrix(cx, cy, rx, ry, camera));
        node
    }

    fn transformed_path(&self, path: Path2D, fill: Fill, matrix: [f32; 16]) -> Node {
        let mut node = Node::path(PathNode::filled(path, fill));
        node.transform = Some(matrix);
        node
    }

    fn transformed_stroke(
        &self,
        path: Path2D,
        color: Color,
        width: f32,
        matrix: [f32; 16],
    ) -> Node {
        let mut stroke = PathStroke::solid(color, self.w(width));
        stroke.cap_start = StrokeCap::Round;
        stroke.cap_end = StrokeCap::Round;
        stroke.join = StrokeJoin::Round;
        let mut node = Node::path(PathNode::stroke_styled(path, stroke));
        node.transform = Some(matrix);
        node
    }
}

fn rounded_bar(x: f32, y: f32, w: f32, h: f32, p: &Painter) -> Path2D {
    let mut path = Path2D::new();
    path.add_rounded_rect(Rect::new(p.w(x), p.w(y), p.w(w), p.w(h)), [p.w(h * 0.5); 4]);
    path
}

fn header(p: &Painter, scene: &mut Scene) {
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.62);
    scene.add(p.latin(56.0, 22.0, 640.0, 58.0, "Bitras", 700, 44.0, title));
    scene.add(p.latin(
        58.0,
        80.0,
        720.0,
        30.0,
        "2.5D stage | projective z = 0 planes, projected paths, exact gradients",
        400,
        19.0,
        muted,
    ));
    scene.add(p.arabic(
        820.0,
        26.0,
        564.0,
        44.0,
        "إسقاط منظوري 2.5D",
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
        "مستويات مائلة · مسارات · تدرجات · عمق",
        400,
        18.0,
        muted,
        TextAlign::Right,
    ));
}

fn stage(p: &Painter, scene: &mut Scene) {
    let card = p.rect(
        56.0,
        132.0,
        1328.0,
        660.0,
        26.0,
        Fill::Gradient(linear(
            (p.x(56.0), p.y(132.0)),
            (p.x(56.0), p.y(792.0)),
            vec![
                stop(0.0, CARD_BG, 0.62),
                stop(0.55, SHELL_BG, 0.78),
                stop(1.0, (0.02, 0.02, 0.06), 0.90),
            ],
        )),
        1.2,
        rgba(TITLE_TEXT, 0.12),
    );
    scene.add(card);

    let mut content: Vec<Node> = Vec::new();

    let mut glow = Path2D::new();
    glow.ellipse(p.x(720.0), p.y(560.0), p.w(520.0), p.w(120.0));
    content.push(Node::path(PathNode::filled(
        glow,
        Fill::Gradient(radial(
            (p.x(720.0), p.y(560.0)),
            p.w(520.0),
            vec![
                stop(0.0, ACCENT, 0.24),
                stop(0.55, ACCENT, 0.08),
                stop(1.0, ACCENT, 0.0),
            ],
        )),
    )));

    let floor_center = (720.0, 640.0);
    let floor_m = tilt_matrix(
        p.x(floor_center.0),
        p.y(floor_center.1),
        60.0,
        0.0,
        p.w(900.0),
    );
    let lw = 1000.0;
    let lh = 420.0;
    let cols = 6;
    let rows = 5;
    let cw = lw / cols as f32;
    let ch = lh / rows as f32;
    for row in 0..rows {
        for col in 0..cols {
            let accented = (row + col) % 2 == 0;
            let color = if accented { ACCENT } else { ACTIVE_BG };
            let alpha = if accented { 0.17 } else { 0.07 };
            let tile = RectNode {
                rect: Rect::new(
                    p.w(-lw * 0.5 + col as f32 * cw + cw * 0.06),
                    p.w(-lh * 0.5 + row as f32 * ch + ch * 0.08),
                    p.w(cw * 0.88),
                    p.w(ch * 0.84),
                ),
                border_radius: [p.w(4.0); 4],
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
                    vec![stop(0.0, color, alpha), stop(1.0, color, alpha * 0.2)],
                )),
                shadow: None,
            };
            let mut node = Node::rect(tile);
            node.transform = Some(floor_m);
            content.push(node);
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
    content.push(p.transformed_stroke(grid, accent(0.36), 1.3, floor_m));

    let mut lane = Path2D::new();
    lane.ellipse(p.w(0.0), p.w(40.0), p.w(240.0), p.w(100.0));
    content.push(p.transformed_path(
        lane,
        Fill::Gradient(radial(
            (p.w(0.0), p.w(40.0)),
            p.w(240.0),
            vec![stop(0.0, ACCENT, 0.30), stop(1.0, ACCENT, 0.0)],
        )),
        floor_m,
    ));

    for (dx, dy, alpha) in [(28.0, 16.0, 0.10), (14.0, 8.0, 0.18)] {
        content.push(p.panel(
            720.0 + dx,
            350.0 + dy,
            540.0,
            300.0,
            15.0,
            -14.0,
            1100.0,
            26.0,
            Fill::Color(Color::rgba(0.0, 0.0, 0.0, 0.0)),
            1.4,
            accent(alpha),
        ));
    }

    content.push(p.panel(
        155.0,
        300.0,
        170.0,
        105.0,
        10.0,
        38.0,
        900.0,
        16.0,
        Fill::Gradient(linear(
            (p.w(-85.0), p.w(-52.0)),
            (p.w(85.0), p.w(52.0)),
            vec![stop(0.0, CARD_BG, 0.94), stop(1.0, ACCENT, 0.34)],
        )),
        1.3,
        accent(0.42),
    ));
    let far_left_m = p.matrix(155.0, 300.0, 10.0, 38.0, 900.0);
    for r in [26.0, 17.0, 8.0] {
        let mut ring = Path2D::new();
        ring.arc(p.w(-10.0), p.w(0.0), p.w(r), -2.6, 1.6);
        content.push(p.transformed_stroke(
            ring,
            if r == 17.0 {
                rgba(ACTIVE_BG, 0.95)
            } else {
                rgba(TITLE_TEXT, 0.38)
            },
            2.4,
            far_left_m,
        ));
    }

    content.push(p.panel(
        1285.0,
        290.0,
        170.0,
        105.0,
        10.0,
        -38.0,
        900.0,
        16.0,
        Fill::Gradient(linear(
            (p.w(-85.0), p.w(-52.0)),
            (p.w(85.0), p.w(52.0)),
            vec![stop(0.0, ACTIVE_BG, 0.88), stop(1.0, ACTIVE_EDGE, 0.70)],
        )),
        1.3,
        rgba(TITLE_TEXT, 0.32),
    ));
    let far_right_m = p.matrix(1285.0, 290.0, 10.0, -38.0, 900.0);
    for (x, w, h) in [(-52.0, 26.0, 46.0), (-18.0, 26.0, 66.0), (16.0, 26.0, 34.0)] {
        let mut bar = Path2D::new();
        bar.add_rounded_rect(
            Rect::new(p.w(x), p.w(34.0 - h), p.w(w), p.w(h)),
            [p.w(6.0); 4],
        );
        content.push(p.transformed_path(bar, Fill::Color(rgba(SHELL_BG, 0.72)), far_right_m));
    }

    content.push(p.panel(
        280.0,
        506.0,
        236.0,
        150.0,
        10.0,
        28.0,
        1000.0,
        18.0,
        Fill::Gradient(linear(
            (p.w(-118.0), p.w(-75.0)),
            (p.w(118.0), p.w(75.0)),
            vec![stop(0.0, CARD_BG, 0.96), stop(1.0, SHELL_BG, 0.97)],
        )),
        1.4,
        rgba(ACTIVE_BG, 0.52),
    ));
    let left_m = p.matrix(280.0, 506.0, 10.0, 28.0, 1000.0);
    let left_vals = [0.32_f32, 0.54, 0.44, 0.72, 0.61, 0.86, 0.74];
    let left_bounds = Rect::new(p.w(-90.0), p.w(-36.0), p.w(180.0), p.w(70.0));
    let left_spark = chart::sparkline(&left_vals, left_bounds);
    content.push(p.transformed_stroke(left_spark, rgba(ACTIVE_BG, 1.0), 3.0, left_m));
    content.push(p.transformed_path(
        rounded_bar(-90.0, -56.0, 74.0, 8.0, p),
        Fill::Color(rgba(TITLE_TEXT, 0.42)),
        left_m,
    ));
    content.push(p.transformed_path(
        rounded_bar(-90.0, -43.0, 110.0, 5.0, p),
        Fill::Color(rgba(TITLE_TEXT, 0.20)),
        left_m,
    ));
    content.push(p.transformed_path(
        rounded_bar(-90.0, 46.0, 54.0, 5.0, p),
        Fill::Color(rgba(TITLE_TEXT, 0.22)),
        left_m,
    ));

    content.push(p.panel(
        1160.0,
        472.0,
        254.0,
        158.0,
        12.0,
        -28.0,
        1000.0,
        18.0,
        Fill::Gradient(linear(
            (p.w(-127.0), p.w(-79.0)),
            (p.w(127.0), p.w(79.0)),
            vec![stop(0.0, ACCENT, 0.94), stop(1.0, (0.22, 0.15, 0.44), 0.96)],
        )),
        1.4,
        rgba(TITLE_TEXT, 0.34),
    ));
    let right_m = p.matrix(1160.0, 472.0, 12.0, -28.0, 1000.0);
    let right_vals = [0.50_f32, 0.40, 0.66, 0.58, 0.82, 0.70, 0.90];
    let right_bounds = Rect::new(p.w(-98.0), p.w(-34.0), p.w(196.0), p.w(68.0));
    let right_spark = chart::sparkline(&right_vals, right_bounds);
    content.push(p.transformed_stroke(right_spark, rgba(TITLE_TEXT, 0.92), 2.8, right_m));
    for (x, w, h) in [
        (-104.0, 22.0, 34.0),
        (-78.0, 22.0, 52.0),
        (-52.0, 22.0, 42.0),
    ] {
        let mut bar = Path2D::new();
        bar.add_rounded_rect(
            Rect::new(p.w(x), p.w(16.0 - h), p.w(w), p.w(h)),
            [p.w(5.0); 4],
        );
        content.push(p.transformed_path(bar, Fill::Color(rgba(TITLE_TEXT, 0.25)), right_m));
    }

    let hero_m = p.matrix(720.0, 350.0, 15.0, -14.0, 1100.0);
    content.push(p.panel(
        720.0,
        350.0,
        540.0,
        300.0,
        15.0,
        -14.0,
        1100.0,
        26.0,
        Fill::Gradient(linear(
            (p.w(-270.0), p.w(-150.0)),
            (p.w(270.0), p.w(150.0)),
            vec![
                stop(0.0, (0.36, 0.24, 0.72), 0.97),
                stop(0.45, (0.19, 0.14, 0.40), 0.97),
                stop(1.0, (0.07, 0.06, 0.17), 0.98),
            ],
        )),
        1.6,
        rgba(TITLE_TEXT, 0.42),
    ));

    let mut icon = Path2D::new();
    icon.ellipse(p.w(-214.0), p.w(-101.0), p.w(14.0), p.w(14.0));
    content.push(p.transformed_path(icon, Fill::Color(rgba(ACTIVE_BG, 1.0)), hero_m));
    content.push(p.transformed_path(
        rounded_bar(-188.0, -110.0, 150.0, 13.0, p),
        Fill::Color(rgba(TITLE_TEXT, 0.52)),
        hero_m,
    ));
    content.push(p.transformed_path(
        rounded_bar(-188.0, -91.0, 104.0, 7.0, p),
        Fill::Color(rgba(TITLE_TEXT, 0.25)),
        hero_m,
    ));
    let mut pill = Path2D::new();
    pill.add_rounded_rect(
        Rect::new(p.w(112.0), p.w(-116.0), p.w(112.0), p.w(28.0)),
        [p.w(14.0); 4],
    );
    content.push(p.transformed_path(pill, Fill::Color(rgba(TITLE_TEXT, 0.14)), hero_m));
    content.push(p.transformed_path(
        rounded_bar(130.0, -106.0, 76.0, 8.0, p),
        Fill::Color(rgba(TITLE_TEXT, 0.42)),
        hero_m,
    ));

    let chart_bounds = Rect::new(p.w(-236.0), p.w(-56.0), p.w(472.0), p.w(170.0));
    let grid = chart::h_grid_lines(chart_bounds, p.w(42.5));
    content.push(p.transformed_stroke(grid, rgba(TITLE_TEXT, 0.14), 1.2, hero_m));

    let values = [0.32_f32, 0.50, 0.42, 0.68, 0.58, 0.84, 0.72, 0.92];
    let xs = chart::x_positions(chart_bounds, values.len());
    let plot_top = chart_bounds.y + p.w(18.0);
    let plot_bottom = chart_bounds.y + chart_bounds.height - p.w(12.0);
    let point_y = |v: f32| plot_bottom - (plot_bottom - plot_top) * v;
    let bar_w = p.w(30.0);
    let bar_pts: Vec<(f32, f32)> = xs
        .iter()
        .zip(values.iter())
        .map(|(&x, &v)| (x - bar_w * 0.5, point_y(v)))
        .collect();
    let bars = chart::bar_series(&bar_pts, bar_w, plot_bottom, 1.0);
    content.push(p.transformed_path(
        bars,
        Fill::Gradient(linear(
            (p.w(-236.0), p.w(-56.0)),
            (p.w(-236.0), p.w(114.0)),
            vec![stop(0.0, ACCENT, 0.50), stop(1.0, ACCENT, 0.10)],
        )),
        hero_m,
    ));

    let line_pts: Vec<(f32, f32)> = xs
        .iter()
        .copied()
        .zip(values.iter().map(|&v| point_y(v)))
        .collect();
    let mut area = chart::line_series(&line_pts);
    area.line_to(*xs.last().unwrap(), plot_bottom)
        .line_to(xs[0], plot_bottom)
        .close();
    content.push(p.transformed_path(
        area,
        Fill::Gradient(linear(
            (p.w(0.0), plot_top),
            (p.w(0.0), plot_bottom),
            vec![stop(0.0, ACTIVE_BG, 0.22), stop(1.0, ACTIVE_BG, 0.0)],
        )),
        hero_m,
    ));

    let spark = chart::line_series(&line_pts);
    content.push(p.transformed_stroke(spark, rgba(ACTIVE_BG, 1.0), 4.0, hero_m));
    for &(x, y) in &line_pts {
        let mut dot = Path2D::new();
        dot.ellipse(x, y, p.w(5.2), p.w(5.2));
        content.push(p.transformed_path(dot, Fill::Color(rgba(SHELL_BG, 0.95)), hero_m));
        let mut core = Path2D::new();
        core.ellipse(x, y, p.w(3.2), p.w(3.2));
        content.push(p.transformed_path(core, Fill::Color(rgba(ACTIVE_BG, 1.0)), hero_m));
    }
    content.push(p.transformed_path(
        rounded_bar(-236.0, 128.0, 86.0, 9.0, p),
        Fill::Color(rgba(TITLE_TEXT, 0.34)),
        hero_m,
    ));

    let mut clip = Path2D::new();
    clip.add_rounded_rect(p.bounds(56.0, 132.0, 1328.0, 660.0), [p.w(26.0); 4]);
    let mut group = Node::group(content);
    group.clip_path = Some(ClipPath {
        path: clip,
        rule: ClipRule::NonZero,
    });
    scene.add(group);

    let shell = p.rect(
        470.0,
        152.0,
        206.0,
        34.0,
        17.0,
        Fill::Color(rgba(SHELL_BG, 0.72)),
        1.0,
        rgba(TITLE_TEXT, 0.16),
    );
    scene.add(shell);
    scene.add(p.latin(
        486.0,
        152.0,
        180.0,
        34.0,
        "z = 0 / Node.transform",
        400,
        12.5,
        rgba(TITLE_TEXT, 0.78),
    ));
}

fn footer(p: &Painter, scene: &mut Scene) {
    let muted = rgba(TITLE_TEXT, 0.62);
    let faint = rgba(TITLE_TEXT, 0.44);
    scene.add(p.latin(
        56.0,
        808.0,
        760.0,
        26.0,
        "floor grid + five tilted panels built from 4x4 matrices and projected paths",
        400,
        14.0,
        muted,
    ));
    scene.add(p.text(
        760.0,
        808.0,
        624.0,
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
        838.0,
        760.0,
        24.0,
        "inverse-homography gradient sampling on CPU / deterministic frames verified byte-identical",
        400,
        12.5,
        faint,
    ));
    scene.add(p.arabic(
        760.0,
        838.0,
        624.0,
        24.0,
        "مستويات منظورية · مسارات · تدرجات",
        400,
        13.5,
        faint,
        TextAlign::Right,
    ));
}

fn build_scene(width: u32, height: u32) -> Scene {
    let p = Painter::new(width, height);
    let mut scene = Scene::new();

    let aurora = BackgroundLook {
        colors: [
            Color::rgba(SHELL_BG.0, SHELL_BG.1, SHELL_BG.2, 1.0),
            Color::rgba(0.24, 0.17, 0.52, 1.0),
        ],
        speed: 1.0,
        intensity: 0.9,
        radius: [0.0; 4],
    };
    for node in background::layers(
        Background::Aurora,
        Rect::new(0.0, 0.0, width as f32, height as f32),
        aurora,
        BackgroundFrame {
            time: 1.1,
            pointer: None,
        },
    ) {
        scene.add(node);
    }

    header(&p, &mut scene);
    stage(&p, &mut scene);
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
        "Usage: depth-25d --screenshot <out.png> [--frames N] [--size WxH]\n\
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
        "depth-25d: size={}x{} frames={} -> {} ({} bytes, deterministic)",
        args.width,
        args.height,
        args.frames,
        args.screenshot.display(),
        px.len()
    );
    ExitCode::from(0)
}
