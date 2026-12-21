//! candle-3d -- a 3D candle still life rendered through `bitras_software`.
//!
//! Bitras has no depth-buffered 3D pipeline: scene nodes live on the `z = 0`
//! plane, with projective transforms for planar surfaces. This example builds
//! a real 3D scene in its own code -- a camera, 3D vertices, surface-of-
//! revolution flame shells, and per-point lighting -- then renders it through
//! Bitras. The tabletop and tray are planar and use Bitras projective
//! `Node.transform` homographies; the candle wall, drips, lathe tray wall,
//! wick, and flame silhouettes are projected in the example into `Path2D`.
//!
//! ```sh
//! cargo run -p candle-3d -- --screenshot candle-3d.png
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use tiny_skia::Pixmap;

use bitras_core::backend::RenderBackend;
use bitras_core::color::{
    Color, Gradient, GradientSpread, GradientStop, InterpSpace, LinearGradient, RadialGradient,
};
use bitras_core::geometry::{Path2D, Rect, StrokeCap, StrokeJoin};
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{
    Fill, Node, PathNode, PathStroke, Scene, TextAlign, TextDirection, TextNode, VerticalAlign,
};
use bitras_software::SoftwareBackend;

mod candle;
mod stage;

const DESIGN_W: f32 = 1440.0;
const DESIGN_H: f32 = 900.0;
const PLANE_SCALE: f32 = 360.0;
const FONT_LATIN: &str = "sans-serif";
const FONT_ARABIC: &str = "Noto Naskh Arabic";

const SAUCER_Y: f32 = 0.075;
const SAUCER_R: f32 = 0.95;
const SAUCER_FLOOR_Y: f32 = 0.05;
const CANDLE_BASE: f32 = SAUCER_FLOOR_Y;
const CANDLE_TOP: f32 = 1.16;
const CANDLE_R: f32 = 0.36;
const DRIPS: [(f32, f32, f32, f32, f32); 6] = [
    (-0.88, 0.10, 0.020, 0.044, 2.6),
    (-0.40, 0.23, 0.036, 0.070, 0.4),
    (0.02, 0.44, 0.054, 0.090, 2.1),
    (0.42, 0.10, 0.032, 0.060, 5.0),
    (0.76, 0.27, 0.046, 0.078, 4.3),
    (1.14, 0.13, 0.028, 0.052, 1.2),
];
const WICK_TIP: f32 = 1.255;
const TITLE_TEXT: (f32, f32, f32) = (0.93, 0.90, 0.84);
const GOLD: (f32, f32, f32) = (1.0, 0.78, 0.45);

#[derive(Clone, Copy, Debug)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }

    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }

    fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    fn normalize(self) -> Self {
        let len = self.length().max(1e-6);
        self.scale(1.0 / len)
    }
}

struct Camera {
    eye: Vec3,
    right: Vec3,
    up: Vec3,
    forward: Vec3,
    focal: f32,
    cx: f32,
    cy: f32,
}

impl Camera {
    fn new(eye: Vec3, target: Vec3, fov_y_deg: f32) -> Self {
        let forward = target.sub(eye).normalize();
        let right = forward.cross(Vec3::new(0.0, 1.0, 0.0)).normalize();
        let up = right.cross(forward);
        let focal = (DESIGN_H * 0.5) / (fov_y_deg.to_radians() * 0.5).tan();
        Self {
            eye,
            right,
            up,
            forward,
            focal,
            cx: DESIGN_W * 0.5,
            cy: DESIGN_H * 0.5,
        }
    }

    fn project(&self, p: Vec3) -> (f32, f32) {
        let q = p.sub(self.eye);
        let z = q.dot(self.forward).max(1e-4);
        let x = self.cx + self.focal * q.dot(self.right) / z;
        let y = self.cy - self.focal * q.dot(self.up) / z;
        (x, y)
    }

    fn plane_matrix(&self, painter: &Painter, plane_y: f32, scale: f32) -> [f32; 16] {
        let r0 = self
            .right
            .scale(self.focal)
            .add(self.forward.scale(self.cx));
        let r1 = self.up.scale(-self.focal).add(self.forward.scale(self.cy));
        let r2 = self.forward;
        let c0 = -r0.dot(self.eye);
        let c1 = -r1.dot(self.eye);
        let c2 = -r2.dot(self.eye);
        let inv = 1.0 / scale;
        let h0 = [r0.x * inv, r0.z * inv, r0.y * plane_y + c0];
        let h1 = [r1.x * inv, r1.z * inv, r1.y * plane_y + c1];
        let h2 = [r2.x * inv, r2.z * inv, r2.y * plane_y + c2];
        let mut out0 = [0.0f32; 3];
        let mut out1 = [0.0f32; 3];
        for k in 0..3 {
            out0[k] = painter.s * h0[k] + painter.ox * h2[k];
            out1[k] = painter.s * h1[k] + painter.oy * h2[k];
        }
        [
            out0[0], out1[0], 0.0, h2[0], out0[1], out1[1], 0.0, h2[1], 0.0, 0.0, 1.0, 0.0,
            out0[2], out1[2], 0.0, h2[2],
        ]
    }
    fn vertical_plane_matrix(&self, painter: &Painter, plane_z: f32, scale: f32) -> [f32; 16] {
        let r0 = self
            .right
            .scale(self.focal)
            .add(self.forward.scale(self.cx));
        let r1 = self.up.scale(-self.focal).add(self.forward.scale(self.cy));
        let r2 = self.forward;
        let c0 = -r0.dot(self.eye) + r0.z * plane_z;
        let c1 = -r1.dot(self.eye) + r1.z * plane_z;
        let c2 = -r2.dot(self.eye) + r2.z * plane_z;
        let inv = 1.0 / scale;
        let h0 = [r0.x * inv, r0.y * inv, c0];
        let h1 = [r1.x * inv, r1.y * inv, c1];
        let h2 = [r2.x * inv, r2.y * inv, c2];
        let mut out0 = [0.0f32; 3];
        let mut out1 = [0.0f32; 3];
        for k in 0..3 {
            out0[k] = painter.s * h0[k] + painter.ox * h2[k];
            out1[k] = painter.s * h1[k] + painter.oy * h2[k];
        }
        [
            out0[0], out1[0], 0.0, h2[0], out0[1], out1[1], 0.0, h2[1], 0.0, 0.0, 1.0, 0.0,
            out0[2], out1[2], 0.0, h2[2],
        ]
    }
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

    fn map(&self, uv: (f32, f32)) -> (f32, f32) {
        (self.x(uv.0), self.y(uv.1))
    }

    fn project(&self, camera: &Camera, p: Vec3) -> (f32, f32) {
        self.map(camera.project(p))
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
            TextAlign::Right,
            TextDirection::Rtl,
        )
    }
}

fn rgba(rgb: (f32, f32, f32), a: f32) -> Color {
    Color::rgba(rgb.0, rgb.1, rgb.2, a)
}

fn stop(offset: f32, rgb: (f32, f32, f32), a: f32) -> GradientStop {
    GradientStop {
        offset,
        color: rgba(rgb, a),
    }
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp01((x - e0) / (e1 - e0));
    t * t * (3.0 - 2.0 * t)
}

fn mix_rgb(a: (f32, f32, f32), b: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    let t = clamp01(t);
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
}

fn linear(start: (f32, f32), end: (f32, f32), stops: Vec<GradientStop>) -> Fill {
    Fill::Gradient(Gradient::Linear(LinearGradient {
        spread: GradientSpread::Pad,
        interp: InterpSpace::Srgb,
        start,
        end,
        stops,
        dither: false,
    }))
}

fn radial(center: (f32, f32), radius: f32, stops: Vec<GradientStop>) -> Fill {
    Fill::Gradient(Gradient::Radial(RadialGradient {
        center,
        radius,
        focal_center: center,
        focal_radius: 0.0,
        spread: GradientSpread::Pad,
        interp: InterpSpace::Srgb,
        stops,
        dither: false,
    }))
}

fn fill_node(path: Path2D, fill: Fill) -> Node {
    Node::path(PathNode::filled(path, fill))
}

fn stroke_node(path: Path2D, color: Color, width: f32) -> Node {
    let mut stroke = PathStroke::solid(color, width);
    stroke.cap_start = StrokeCap::Round;
    stroke.cap_end = StrokeCap::Round;
    stroke.join = StrokeJoin::Round;
    Node::path(PathNode::stroke_styled(path, stroke))
}

fn transformed_fill(path: Path2D, fill: Fill, matrix: [f32; 16]) -> Node {
    let mut node = fill_node(path, fill);
    node.transform = Some(matrix);
    node
}

fn transformed_stroke(path: Path2D, color: Color, width: f32, matrix: [f32; 16]) -> Node {
    let mut stroke = PathStroke::solid(color, width);
    stroke.cap_start = StrokeCap::Round;
    stroke.cap_end = StrokeCap::Round;
    stroke.join = StrokeJoin::Round;
    let mut node = Node::path(PathNode::stroke_styled(path, stroke));
    node.transform = Some(matrix);
    node
}

fn circle_local(radius: f32) -> Path2D {
    let mut path = Path2D::new();
    path.ellipse(0.0, 0.0, radius, radius);
    path
}

fn poly_path(points: &[(f32, f32)]) -> Path2D {
    let mut path = Path2D::new();
    if let Some(&(x, y)) = points.first() {
        path.move_to(x, y);
        for &(px, py) in points.iter().skip(1) {
            path.line_to(px, py);
        }
        path.close();
    }
    path
}

fn hash01(n: u32) -> f32 {
    let mut v = n.wrapping_mul(2_654_435_761);
    v ^= v >> 13;
    v = v.wrapping_mul(1_274_126_177);
    v ^= v >> 16;
    (v & 0x00ff_ffff) as f32 / 16_777_215.0
}

fn blob_local(cx: f32, cy: f32, rx: f32, ry: f32, wobble: f32, phase: f32) -> Path2D {
    let pts: Vec<(f32, f32)> = (0..44)
        .map(|i| {
            let a = i as f32 / 44.0 * std::f32::consts::TAU;
            let w = 1.0
                + wobble * (3.0 * a + phase).sin()
                + 0.5 * wobble * (7.0 * a + phase * 2.0).sin();
            (cx + rx * w * a.cos(), cy + ry * w * a.sin())
        })
        .collect();
    poly_path(&pts)
}

fn arc_local(radius: f32, a0: f32, a1: f32) -> Path2D {
    let mut path = Path2D::new();
    let steps = 40;
    for i in 0..=steps {
        let a = a0 + (a1 - a0) * i as f32 / steps as f32;
        let (x, y) = (radius * a.cos(), radius * a.sin());
        if i == 0 {
            path.move_to(x, y);
        } else {
            path.line_to(x, y);
        }
    }
    path
}

fn tapered_ribbon(points: &[(f32, f32)], widths: &[f32]) -> Path2D {
    let mut left = Vec::with_capacity(points.len());
    let mut right = Vec::with_capacity(points.len());
    for i in 0..points.len() {
        let prev = points[i.saturating_sub(1)];
        let next = points[(i + 1).min(points.len() - 1)];
        let mut dir = (next.0 - prev.0, next.1 - prev.1);
        let len = (dir.0 * dir.0 + dir.1 * dir.1).sqrt().max(1e-4);
        dir = (dir.0 / len, dir.1 / len);
        let perp = (-dir.1, dir.0);
        let half = widths[i] * 0.5;
        left.push((points[i].0 + perp.0 * half, points[i].1 + perp.1 * half));
        right.push((points[i].0 - perp.0 * half, points[i].1 - perp.1 * half));
    }
    right.reverse();
    left.extend(right);
    poly_path(&left)
}

fn screen_ellipse(center: (f32, f32), rx: f32, ry: f32) -> Path2D {
    let mut path = Path2D::new();
    path.ellipse(center.0, center.1, rx, ry);
    path
}

struct FlameShell {
    base_y: f32,
    tip_y: f32,
    max_radius: f32,
    base_radius: f32,
    lean_x: f32,
    sway: f32,
    hook_x: f32,
    p: f32,
    q: f32,
    lopsided: f32,
    seed: f32,
}

fn flame_silhouette(camera: &Camera, painter: &Painter, shell: &FlameShell) -> Path2D {
    let rings = 72;
    let t0 = shell.p / (shell.p + shell.q);
    let peak = t0.powf(shell.p) * (1.0 - t0).powf(shell.q);
    let mut right_edge: Vec<(f32, f32)> = Vec::with_capacity(rings + 1);
    let mut left_edge: Vec<(f32, f32)> = Vec::with_capacity(rings + 1);
    for i in 0..=rings {
        let t = i as f32 / rings as f32;
        let y = shell.base_y + (shell.tip_y - shell.base_y) * t;
        let axis_x = shell.lean_x * t.powf(1.7)
            + shell.sway * (t * std::f32::consts::PI).sin() * t
            + shell.hook_x * t.powf(3.2);
        let axis_z = shell.sway * 0.35 * (t * std::f32::consts::PI).sin() * t;
        let profile = if i == rings {
            0.0
        } else {
            (t.powf(shell.p) * (1.0 - t).powf(shell.q)) / peak
        };
        let wobble = 1.0
            + 0.012 * (t * 7.0 + shell.seed).sin() * (std::f32::consts::PI * t).sin()
            + 0.006 * (t * 15.0 + shell.seed * 2.0).sin() * (std::f32::consts::PI * t).sin();
        let r_center =
            shell.max_radius * profile * wobble + shell.base_radius * (1.0 - t).powf(3.4);
        let bulge = 4.0 * t * (1.0 - t) * (1.0 - 0.55 * t);
        let r_right = r_center * (1.0 + shell.lopsided * bulge);
        let r_left = r_center * (1.0 - shell.lopsided * bulge);
        let center = Vec3::new(axis_x, y, axis_z);
        let rp = center.add(camera.right.scale(r_right));
        let lp = center.add(camera.right.scale(-r_left));
        right_edge.push(painter.project(camera, rp));
        left_edge.push(painter.project(camera, lp));
    }
    right_edge.extend(left_edge.iter().rev().copied());
    poly_path(&right_edge)
}

const FLAME_POS: Vec3 = Vec3::new(0.0, 1.43, 0.0);
const WAX_ALBEDO: (f32, f32, f32) = (1.0, 0.97, 0.92);

fn wax_lit(normal: Vec3, point: Vec3, camera: &Camera) -> (f32, f32, f32) {
    let to_flame = FLAME_POS.sub(point);
    let flame_dist2 = to_flame.dot(to_flame);
    let flame_dir = to_flame.normalize();
    let flame_atten = 1.28 / (0.58 + flame_dist2 * 1.45);
    let flame_wrap = clamp01((normal.dot(flame_dir) + 0.42) / 1.42);
    let flame_ndl = normal.dot(flame_dir).max(0.0);

    let key_dir = Vec3::new(-0.32, 0.46, 0.83).normalize();
    let key_ndl = normal.dot(key_dir).max(0.0);

    let view = camera.eye.sub(point).normalize();
    let grazing = (1.0 - normal.dot(view).abs()).clamp(0.0, 1.0);
    let fresnel = grazing.powf(2.2);
    let half_key = key_dir.add(view).normalize();
    let key_align = normal.dot(half_key).max(0.0);
    let spec_key = key_align.powf(42.0) * 0.17 + key_align.powf(8.0) * 0.065;
    let half_flame = flame_dir.add(view).normalize();
    let spec_flame = normal.dot(half_flame).max(0.0).powf(24.0) * flame_atten * 0.22;
    let rim_dir = Vec3::new(-0.82, 0.25, -0.52).normalize();
    let rim_cool = grazing.powf(3.2) * normal.dot(rim_dir).max(0.0) * 0.06;
    let height = clamp01((point.y - CANDLE_BASE) / (CANDLE_TOP - CANDLE_BASE));
    let angle = point.z.atan2(point.x);
    let streak = 1.0
        + 0.012 * (angle * 8.0 + point.y * 5.0 + angle.sin() * 1.2).sin()
        + 0.008 * (angle * 19.0 - point.y * 8.0).sin()
        + 0.004 * (point.y * 31.0 + angle * 3.0).sin();

    let ambient = [0.30, 0.278, 0.262];
    let key = [1.0, 0.98, 0.94];
    let flame = [1.0, 0.64, 0.32];
    let bounce = [0.48, 0.32, 0.20];
    let albedo = [WAX_ALBEDO.0, WAX_ALBEDO.1, WAX_ALBEDO.2];
    let glint = [1.0, 0.95, 0.86];
    let cool = [0.64, 0.72, 1.0];

    let mut rgb = [0.0f32; 3];
    let weights = [
        1.0,
        key_ndl * 0.70,
        flame_atten * (0.40 * flame_wrap + 0.60 * flame_ndl),
        0.58 * (1.0 - height).powf(1.35),
    ];
    for ch in 0..3 {
        let direct = ambient[ch] * weights[0]
            + key[ch] * weights[1]
            + flame[ch] * weights[2]
            + bounce[ch] * weights[3];
        let mut lit = albedo[ch] * direct * streak;
        let near_top = smoothstep(0.50, 1.0, height);
        let scatter = (0.06 + 0.32 * height.powf(1.7) + 0.22 * near_top)
            * (0.55 + 0.45 * fresnel)
            * flame_atten
            * flame[ch]
            * 0.80;
        lit += scatter;
        lit += glint[ch] * (fresnel * 0.06 + spec_key);
        lit += flame[ch] * spec_flame;
        lit += cool[ch] * rim_cool;
        rgb[ch] = lit.clamp(0.0, 1.0);
    }
    (rgb[0], rgb[1], rgb[2])
}

fn ceramic_lit(normal: Vec3, point: Vec3, camera: &Camera, gold_tint: f32) -> (f32, f32, f32) {
    let to_flame = FLAME_POS.sub(point);
    let flame_dist2 = to_flame.dot(to_flame);
    let flame_dir = to_flame.normalize();
    let flame_atten = 1.05 / (0.62 + flame_dist2 * 1.55);
    let flame_ndl = normal.dot(flame_dir).max(0.0);
    let flame_wrap = clamp01((normal.dot(flame_dir) + 0.35) / 1.35);

    let key_dir = Vec3::new(-0.32, 0.46, 0.83).normalize();
    let key_ndl = normal.dot(key_dir).max(0.0);
    let view = camera.eye.sub(point).normalize();
    let grazing = (1.0 - normal.dot(view).abs()).clamp(0.0, 1.0);
    let fresnel = grazing.powf(2.5);
    let half_flame = flame_dir.add(view).normalize();
    let spec_flame = normal.dot(half_flame).max(0.0).powf(38.0) * flame_atten * 1.05;
    let half_key = key_dir.add(view).normalize();
    let spec_key = normal.dot(half_key).max(0.0).powf(46.0) * 0.46;

    let base = mix_rgb((0.17, 0.105, 0.088), (0.74, 0.49, 0.23), gold_tint);
    let ambient = [0.34, 0.27, 0.23];
    let key = [0.86, 0.74, 0.58];
    let flame = [1.0, 0.68, 0.34];
    let warm = [1.0, 0.76, 0.46];
    let dye_rgb = [base.0, base.1, base.2];
    let mut rgb = [0.0f32; 3];
    for ch in 0..3 {
        let lit = dye_rgb[ch]
            * (ambient[ch]
                + key[ch] * key_ndl * 0.62
                + flame[ch] * flame_atten * (0.28 * flame_wrap + 0.72 * flame_ndl));
        let spec = warm[ch] * fresnel * 0.38
            + flame[ch] * flame_atten * flame_ndl * 0.22
            + flame[ch] * spec_flame
            + key[ch] * spec_key;
        rgb[ch] = (lit + spec).clamp(0.0, 1.0);
    }
    (rgb[0], rgb[1], rgb[2])
}

fn tangent_span(camera: &Camera, radius: f32) -> (f32, f32) {
    let theta_front = camera.eye.z.atan2(camera.eye.x);
    let distance = (camera.eye.x * camera.eye.x + camera.eye.z * camera.eye.z).sqrt();
    let span = (radius / distance).clamp(0.0, 1.0).acos();
    (theta_front, span)
}

fn angle_delta(a: f32, b: f32) -> f32 {
    let mut d = (a - b) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    }
    if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d
}

fn overflow_lobe(theta: f32, camera: &Camera) -> f32 {
    let theta_front = camera.eye.z.atan2(camera.eye.x);
    let mut sum = 0.0f32;
    for &(off, len, _, bulb_w, _) in DRIPS.iter() {
        let d = angle_delta(theta, theta_front + off);
        let width = 0.060 + 0.62 * bulb_w;
        let w = (-(d * d) / (width * width)).exp();
        let strength = 0.40 + 0.60 * smoothstep(0.10, 0.52, len);
        sum += w * strength;
    }
    sum
}

fn candle_top_y(theta: f32, camera: &Camera) -> f32 {
    let lobe = overflow_lobe(theta, camera).min(1.6);
    CANDLE_TOP
        + 0.006 * (2.0 * theta + 0.6).sin()
        + 0.004 * (3.0 * theta + 2.0).sin()
        + 0.002 * (5.0 * theta + 0.3).sin()
        - 0.013 * lobe
}

fn candle_radius(theta: f32, y: f32, camera: &Camera) -> f32 {
    let range = CANDLE_TOP - CANDLE_BASE;
    let h = clamp01((y - CANDLE_BASE) / range);
    let oval = 1.0
        + 0.023 * (2.0 * theta + 0.6).cos()
        + 0.013 * (3.0 * theta + 1.3).sin()
        + 0.008 * (5.0 * theta + 0.2).sin();
    let hand = 1.0 + 0.007 * (h * 5.8 + 1.2 * theta + 0.8).sin();
    let belly = 1.0 + 0.020 * (std::f32::consts::PI * h).sin();
    let top_melt = smoothstep(0.64, 1.0, h);
    let lobe = overflow_lobe(theta, camera).min(1.6);
    let shoulder = 1.0 + 0.022 * top_melt + 0.038 * top_melt * lobe;
    let foot_t = 1.0 - smoothstep(0.0, 0.12, h);
    let foot = 1.0 + (0.036 + 0.012 * (4.0 * theta + 1.1).sin()) * foot_t.powf(1.55);
    CANDLE_R * oval * hand * belly * shoulder * foot
}

fn surface_point(camera: &Camera, theta: f32, y: f32) -> Vec3 {
    let r = candle_radius(theta, y, camera);
    Vec3::new(r * theta.cos(), y, r * theta.sin())
}

fn surface_strip(
    camera: &Camera,
    painter: &Painter,
    theta_front: f32,
    center_off: f32,
    half_width: f32,
    y_top: f32,
    y_bot: f32,
) -> Path2D {
    let rows = 16;
    let mut pts = Vec::with_capacity((rows + 1) * 2);
    for i in 0..=rows {
        let y = y_top + (y_bot - y_top) * i as f32 / rows as f32;
        let a = theta_front + center_off - half_width;
        pts.push(painter.project(camera, surface_point(camera, a, y)));
    }
    for i in (0..=rows).rev() {
        let y = y_top + (y_bot - y_top) * i as f32 / rows as f32;
        let a = theta_front + center_off + half_width;
        pts.push(painter.project(camera, surface_point(camera, a, y)));
    }
    poly_path(&pts)
}

fn candle_silhouette(camera: &Camera, painter: &Painter) -> Path2D {
    let (theta_front, span_raw) = tangent_span(camera, CANDLE_R * 1.10);
    let span = (span_raw + 0.04).min(std::f32::consts::PI * 0.5);
    let samples = 110;
    let mut pts = Vec::with_capacity((samples + 1) * 2);
    for i in 0..=samples {
        let a = theta_front - span + 2.0 * span * i as f32 / samples as f32;
        let y = candle_top_y(a, camera);
        let r = candle_radius(a, y, camera);
        pts.push(painter.project(camera, Vec3::new(r * a.cos(), y, r * a.sin())));
    }
    for i in (0..=samples).rev() {
        let a = theta_front - span + 2.0 * span * i as f32 / samples as f32;
        let r = candle_radius(a, CANDLE_BASE, camera);
        pts.push(painter.project(camera, Vec3::new(r * a.cos(), CANDLE_BASE, r * a.sin())));
    }
    poly_path(&pts)
}

fn wall_gradient(
    camera: &Camera,
    painter: &Painter,
    theta_front: f32,
    span: f32,
    y_sample: f32,
    step: f32,
    warm_mix: f32,
) -> (f32, f32, Vec<GradientStop>) {
    let samples = 140;
    let mut samples_xy: Vec<(f32, (f32, f32, f32))> = Vec::with_capacity(samples + 1);
    for i in 0..=samples {
        let t = i as f32 / samples as f32;
        let a = theta_front - span + 2.0 * span * t;
        let normal = Vec3::new(a.cos(), 0.0, a.sin());
        let pt = surface_point(camera, a, y_sample);
        let mut col = wax_lit(normal, pt, camera);
        if warm_mix > 0.0 {
            col = mix_rgb(col, (1.0, 0.82, 0.55), warm_mix);
        }
        let sx = painter.project(camera, pt).0;
        samples_xy.push((sx, col));
    }
    let x_min = samples_xy.iter().map(|v| v.0).fold(f32::INFINITY, f32::min);
    let x_max = samples_xy
        .iter()
        .map(|v| v.0)
        .fold(f32::NEG_INFINITY, f32::max);
    samples_xy.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut stops: Vec<GradientStop> = Vec::new();
    let mut last_u = -1.0f32;
    for (sx, c) in &samples_xy {
        let u = clamp01((*sx - x_min) / (x_max - x_min).max(1e-4));
        if u - last_u > step {
            stops.push(stop(u, *c, 1.0));
            last_u = u;
        }
    }
    if let Some(first) = stops.first_mut() {
        first.offset = 0.0;
    }
    if let Some(last) = stops.last_mut() {
        last.offset = 1.0;
    }
    (x_min, x_max, stops)
}

fn wall_shade_stops() -> Vec<GradientStop> {
    vec![
        stop(0.0, (1.0, 0.66, 0.34), 0.34),
        stop(0.12, (1.0, 0.62, 0.31), 0.19),
        stop(0.30, (1.0, 0.60, 0.30), 0.06),
        stop(0.46, (1.0, 0.62, 0.34), 0.015),
        stop(0.56, (0.20, 0.10, 0.07), 0.0),
        stop(0.82, (0.78, 0.46, 0.24), 0.03),
        stop(1.0, (0.14, 0.07, 0.045), 0.18),
    ]
}

fn bg_shade_stops() -> Vec<GradientStop> {
    vec![
        stop(0.0, (1.0, 0.76, 0.46), 0.20),
        stop(0.22, (1.0, 0.72, 0.42), 0.07),
        stop(0.52, (0.25, 0.14, 0.09), 0.0),
        stop(0.82, (0.62, 0.36, 0.20), 0.04),
        stop(1.0, (0.10, 0.055, 0.04), 0.26),
    ]
}

fn shade_dim(c: (f32, f32, f32), k: f32) -> (f32, f32, f32) {
    (c.0 * k, c.1 * k, c.2 * k)
}

fn build_scene(width: u32, height: u32) -> Scene {
    let painter = Painter::new(width, height);
    let camera = Camera::new(Vec3::new(2.0, 1.85, 3.3), Vec3::new(0.0, 0.72, 0.0), 40.0);
    let mut scene = Scene::new();
    stage::background(&camera, &painter, &mut scene);
    stage::table(&camera, &painter, &mut scene);
    stage::foreground_matches(&camera, &painter, &mut scene);
    stage::background_candle(&camera, &painter, &mut scene);
    stage::saucer(&camera, &painter, &mut scene);
    candle::candle_body(&camera, &painter, &mut scene);
    candle::candle_foot(&camera, &painter, &mut scene);
    candle::drips(&camera, &painter, &mut scene);
    candle::candle_rim(&camera, &painter, &mut scene);
    candle::candle_top(&camera, &painter, &mut scene);
    candle::wick(&camera, &painter, &mut scene);
    candle::flame(&camera, &painter, &mut scene);
    stage::vignette(&painter, &mut scene);
    stage::header(&painter, &mut scene);
    stage::footer(&painter, &mut scene);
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
        let (mut width, mut height) = (1280u32, 800u32);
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
                    let (w, h) = s.split_once('x').ok_or("--size must look like 1280x800")?;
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
        "Usage: candle-3d --screenshot <out.png> [--frames N] [--size WxH]\n\
         \n\
         Defaults: --frames 3 --size 1280x800"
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
        "candle-3d: size={}x{} frames={} -> {} ({} bytes, deterministic)",
        args.width,
        args.height,
        args.frames,
        args.screenshot.display(),
        px.len()
    );
    ExitCode::from(0)
}
