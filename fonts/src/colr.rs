//! COLRv1 layered color-glyph rendering (F-128, audit #68).
//!
//! `SwashCache` (via swash) renders COLRv0 layers and CBDT bitmaps
//! but not COLRv1 paint graphs. When a glyph exists in a font's
//! COLRv1 table, [`glyph_image`] paints it through skrifa's
//! `ColorPainter` traversal onto a premultiplied RGBA bitmap and
//! returns it in swash's `Image` shape, so every backend's text
//! path consumes it like any other color glyph. Coverage is
//! computed by flattening outlines (adaptive de Casteljau
//! subdivision to a 0.25px chord-error budget, F-229) and
//! evaluating winding per 2x2 supersample -- no core dependency,
//! per the M1 gate.
//!
//! Supported paint subset: solid/linear/radial/sweep brushes,
//! transforms, clip glyphs/boxes, and Porter-Duff layer
//! composites. Sweep gradients use the clockwise convention;
//! radial gradients use the standard two-circle solve.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

use cosmic_text::{CacheKey, FontSystem, SwashCache, SwashContent, SwashImage};
use skrifa::color::{
    Brush, ColorGlyphCollection, ColorPainter, ColorStop, CompositeMode, Extend,
    PaintCachedColorGlyph, PaintError, Transform,
};
use skrifa::instance::{Location, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};

/// Bounded render cache. B-014: entries are evicted one at a time (LRU)
/// instead of clearing all 256 rendered paint graphs on overflow.
const MAX_COLR_CACHE: usize = 256;
/// #55: byte budget for rendered COLRv1 bitmaps (each up to 4096^2 RGBA =
/// 64 MiB). Entries are LRU-evicted until the new image fits; an image
/// larger than the whole budget is rendered but never retained.
const MAX_COLR_CACHE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Default)]
struct ColrCache {
    entries: HashMap<CacheKey, SwashImage>,
    /// Insertion/recency order; the front is the coldest entry.
    order: VecDeque<CacheKey>,
    /// Sum of `image.data.len()` over live entries.
    bytes: usize,
}

impl ColrCache {
    fn get(&mut self, key: &CacheKey) -> Option<SwashImage> {
        let image = self.entries.get(key)?.clone();
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            let key = self.order.remove(pos).expect("position");
            self.order.push_back(key);
        }
        Some(image)
    }

    fn insert(&mut self, key: CacheKey, image: SwashImage) {
        self.insert_limited(key, image, MAX_COLR_CACHE_BYTES, MAX_COLR_CACHE);
    }

    fn insert_limited(
        &mut self,
        key: CacheKey,
        image: SwashImage,
        max_bytes: usize,
        max_entries: usize,
    ) {
        let new_bytes = image.data.len();
        // Replacing an existing key must not leave stale accounting/order.
        if let Some(old) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.data.len());
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        if new_bytes > max_bytes {
            return;
        }
        while self.entries.len() >= max_entries || self.bytes.saturating_add(new_bytes) > max_bytes
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(old.data.len());
            }
        }
        self.bytes = self.bytes.saturating_add(new_bytes);
        self.entries.insert(key, image);
        self.order.push_back(key);
    }
}

static COLR_CACHE: OnceLock<Mutex<ColrCache>> = OnceLock::new();

fn colr_cache() -> &'static Mutex<ColrCache> {
    COLR_CACHE.get_or_init(|| Mutex::new(ColrCache::default()))
}

/// Rasterize `key` through the swash cache, transparently
/// substituting a COLRv1 paint when the glyph has one.
pub fn glyph_image(
    cache: &mut SwashCache,
    fs: &mut FontSystem,
    key: CacheKey,
) -> Option<SwashImage> {
    if let Some(img) = colr_cached(fs, &key) {
        return Some(img);
    }
    cache.get_image(fs, key).clone()
}

fn colr_cached(fs: &mut FontSystem, key: &CacheKey) -> Option<SwashImage> {
    {
        let mut guard = colr_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(img) = guard.get(key) {
            return Some(img);
        }
    }
    let rendered = fs
        .db()
        .with_face_data(key.font_id, |data, index| render_colrv1(data, index, key))
        .flatten()?;
    let mut guard = colr_cache().lock().unwrap_or_else(|e| e.into_inner());
    guard.insert(*key, rendered.clone());
    Some(rendered)
}

/// Affine `[a b c d e f]`: `(x, y) -> (a*x + c*y + e, b*x + d*y + f)`.
type Affine = [f32; 6];

fn compose(outer: Affine, inner: Affine) -> Affine {
    [
        outer[0] * inner[0] + outer[2] * inner[1],
        outer[1] * inner[0] + outer[3] * inner[1],
        outer[0] * inner[2] + outer[2] * inner[3],
        outer[1] * inner[2] + outer[3] * inner[3],
        outer[0] * inner[4] + outer[2] * inner[5] + outer[4],
        outer[1] * inner[4] + outer[3] * inner[5] + outer[5],
    ]
}

fn invert(m: Affine) -> Option<Affine> {
    let det = m[0] * m[3] - m[2] * m[1];
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    Some([
        m[3] * inv,
        -m[1] * inv,
        -m[2] * inv,
        m[0] * inv,
        (m[2] * m[5] - m[3] * m[4]) * inv,
        (m[1] * m[4] - m[0] * m[5]) * inv,
    ])
}

fn apply(m: Affine, x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// Flattened outline in device pixels (polylines per subpath).
struct FlatPath {
    subpaths: Vec<Vec<(f32, f32)>>,
}

/// Pen collecting a font-unit outline into flattened device-space
/// polylines under `transform`. Curves subdivide adaptively
/// (de Casteljau at t=0.5) until their chord deviation fits the
/// tolerance budget -- replacing the former fixed 8/12-step counts,
/// which under-resolved large glyphs and over-resolved small ones
/// (F-229, eval D-25). Depth caps bound pathological curves.
struct FlatPen {
    transform: Affine,
    subpaths: Vec<Vec<(f32, f32)>>,
    cur: (f32, f32),
    start: (f32, f32),
    /// Chord-error budget in device pixels.
    tol: f32,
}

/// Adaptive-subdivision chord-error budget (device px), mirroring
/// the core tessellator's 0.25px sagitta budget.
const FLATTEN_TOL: f32 = 0.25;
const MAX_QUAD_DEPTH: u32 = 10;
const MAX_CURVE_DEPTH: u32 = 12;

fn mid(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

impl FlatPen {
    fn pt(&self, x: f32, y: f32) -> (f32, f32) {
        apply(self.transform, x, y)
    }
    fn push(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        match self.subpaths.last_mut() {
            Some(sp) => sp.push(p),
            None => self.subpaths.push(vec![p]),
        }
        self.cur = p;
    }
    fn emit(&mut self, p: (f32, f32)) {
        if let Some(sp) = self.subpaths.last_mut() {
            sp.push(p);
        }
        self.cur = p;
    }
    fn quad_flat(&mut self, s: (f32, f32), c: (f32, f32), e: (f32, f32), depth: u32) {
        // Max deviation of a quadratic from its chord is half the
        // control-point distance to the chord midpoint.
        let flat = dist(c, mid(s, e)) * 0.5;
        if flat <= self.tol || depth >= MAX_QUAD_DEPTH {
            self.emit(e);
            return;
        }
        let q0 = mid(s, c);
        let q1 = mid(c, e);
        let r = mid(q0, q1);
        self.quad_flat(s, q0, r, depth + 1);
        self.quad_flat(r, q1, e, depth + 1);
    }
    fn curve_flat(
        &mut self,
        s: (f32, f32),
        c1: (f32, f32),
        c2: (f32, f32),
        e: (f32, f32),
        depth: u32,
    ) {
        // Cubic deviation from the chord is bounded by 3/4 of the
        // larger control-point distance to the chord line.
        let flat = 0.75 * dist_point_line(c1, s, e).max(dist_point_line(c2, s, e));
        if flat <= self.tol || depth >= MAX_CURVE_DEPTH {
            self.emit(e);
            return;
        }
        let q0 = mid(s, c1);
        let q1 = mid(c1, c2);
        let q2 = mid(c2, e);
        let r0 = mid(q0, q1);
        let r1 = mid(q1, q2);
        let r = mid(r0, r1);
        self.curve_flat(s, q0, r0, r, depth + 1);
        self.curve_flat(r, r1, q2, e, depth + 1);
    }
}

fn dist_point_line(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len <= f32::EPSILON {
        return dist(p, a);
    }
    ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / len
}

impl OutlinePen for FlatPen {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.pt(x, y);
        self.subpaths.push(vec![p]);
        self.cur = p;
        self.start = p;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.push(x, y);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let s = self.cur;
        let c = self.pt(cx0, cy0);
        let e = self.pt(x, y);
        self.quad_flat(s, c, e, 0);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let s = self.cur;
        let c1 = self.pt(cx0, cy0);
        let c2 = self.pt(cx1, cy1);
        let e = self.pt(x, y);
        self.curve_flat(s, c1, c2, e, 0);
    }
    fn close(&mut self) {
        if let Some(sp) = self.subpaths.last_mut() {
            sp.push(self.start);
        }
        self.cur = self.start;
    }
}

/// Non-zero winding coverage (0..1) of flattened subpaths at a
/// point, 2x2 supersampled.
fn coverage(path: &FlatPath, x: f32, y: f32) -> f32 {
    let mut inside = 0u32;
    for (ox, oy) in [
        (-0.25f32, -0.25f32),
        (0.25, -0.25),
        (-0.25, 0.25),
        (0.25, 0.25),
    ] {
        if winding_number(path, x + ox, y + oy) != 0 {
            inside += 1;
        }
    }
    inside as f32 / 4.0
}

fn winding_number(path: &FlatPath, x: f32, y: f32) -> i32 {
    let mut wn = 0i32;
    for sp in &path.subpaths {
        let n = sp.len();
        if n < 2 {
            continue;
        }
        for i in 0..n {
            let (x0, y0) = sp[i];
            let (x1, y1) = sp[(i + 1) % n];
            let is_left = (x1 - x0) * (y - y0) - (x - x0) * (y1 - y0);
            if y0 <= y {
                if y1 > y && is_left > 0.0 {
                    wn += 1;
                }
            } else if y1 <= y && is_left < 0.0 {
                wn -= 1;
            }
        }
    }
    wn
}

fn glyph_path(font: &FontRef, gid: GlyphId, transform: Affine, location: &Location) -> FlatPath {
    let size = Size::unscaled();
    let settings = DrawSettings::unhinted(size, location);
    let mut pen = FlatPen {
        tol: FLATTEN_TOL,
        transform,
        subpaths: Vec::new(),
        cur: (0.0, 0.0),
        start: (0.0, 0.0),
    };
    let og = font.outline_glyphs().get(gid);
    if let Some(glyph) = og {
        let _ = glyph.draw(settings, &mut pen);
    }
    FlatPath {
        subpaths: pen.subpaths,
    }
}

/// Premultiplied RGBA f32 pixel.
type Px = [f32; 4];

fn palette_color(palette: &[[f32; 4]], index: u16, alpha: f32) -> Px {
    if index == 0xFFFF {
        return [0.0; 4];
    }
    let c = palette.get(index as usize).copied().unwrap_or([0.0; 4]);
    let a = c[3] * alpha;
    [c[0] * a, c[1] * a, c[2] * a, a]
}

fn extend_t(t: f32, extend: Extend) -> f32 {
    match extend {
        Extend::Pad => t.clamp(0.0, 1.0),
        Extend::Repeat => t.fract(),
        Extend::Reflect => {
            let m = t.rem_euclid(2.0);
            if m <= 1.0 {
                m
            } else {
                2.0 - m
            }
        }
        // Future/unknown extend modes degrade to padding.
        _ => t.clamp(0.0, 1.0),
    }
}

fn sample_stops(palette: &[[f32; 4]], stops: &[ColorStop], t: f32) -> Px {
    if stops.is_empty() {
        return [0.0; 4];
    }
    let first = &stops[0];
    if t <= first.offset || stops.len() == 1 {
        return palette_color(palette, first.palette_index, first.alpha);
    }
    let last = &stops[stops.len() - 1];
    if t >= last.offset {
        return palette_color(palette, last.palette_index, last.alpha);
    }
    for w in stops.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if t >= a.offset && t <= b.offset {
            let span = (b.offset - a.offset).max(1e-9);
            let f = (t - a.offset) / span;
            let ca = palette_color(palette, a.palette_index, a.alpha);
            let cb = palette_color(palette, b.palette_index, b.alpha);
            return [
                ca[0] + (cb[0] - ca[0]) * f,
                ca[1] + (cb[1] - ca[1]) * f,
                ca[2] + (cb[2] - ca[2]) * f,
                ca[3] + (cb[3] - ca[3]) * f,
            ];
        }
    }
    palette_color(palette, last.palette_index, last.alpha)
}

/// Porter-Duff composite of premultiplied `src` over `dst`.
fn composite(mode: CompositeMode, s: Px, d: Px) -> Px {
    let (sa, da) = (s[3], d[3]);
    let porter = |cs: f32, cd: f32, fs: f32, fd: f32| cs * fs + cd * fd;
    let (fs, fd) = match mode {
        CompositeMode::Clear => return [0.0; 4],
        CompositeMode::Src => return s,
        CompositeMode::Dest => return d,
        CompositeMode::SrcOver => (1.0, 1.0 - sa),
        CompositeMode::DestOver => (1.0 - da, 1.0),
        CompositeMode::SrcIn => (da, 0.0),
        CompositeMode::DestIn => (0.0, sa),
        CompositeMode::SrcOut => (1.0 - da, 0.0),
        CompositeMode::DestOut => (0.0, 1.0 - sa),
        CompositeMode::SrcAtop => (da, 1.0 - sa),
        CompositeMode::DestAtop => (1.0 - da, sa),
        CompositeMode::Xor => (1.0 - da, 1.0 - sa),
        CompositeMode::Plus => (1.0, 1.0),
        _ => (1.0, 1.0 - sa),
    };
    [
        porter(s[0], d[0], fs, fd),
        porter(s[1], d[1], fs, fd),
        porter(s[2], d[2], fs, fd),
        porter(sa, da, fs, fd),
    ]
}

struct ColrPainter<'a> {
    font: FontRef<'a>,
    location: Location,
    palette: Vec<[f32; 4]>,
    width: u32,
    height: u32,
    canvas: Vec<Px>,
    /// Current transform (font units -> device px), stacked.
    transforms: Vec<Affine>,
    /// Merged clip coverage per pixel; stack saves prior buffers.
    clip: Vec<f32>,
    clip_stack: Vec<Vec<f32>>,
    /// (saved canvas, composite mode) per open layer.
    layers: Vec<(Vec<Px>, CompositeMode)>,
}

impl<'a> ColrPainter<'a> {
    fn current(&self) -> Affine {
        // Balanced save/restore invariant (see `ColrPainter::new`):
        // the stack always holds at least the identity transform.
        *self
            .transforms
            .last()
            .expect("ColrPainter transform stack is never empty")
    }

    fn brush_at(&self, brush: &Brush, ux: f32, uy: f32) -> Px {
        match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => palette_color(&self.palette, *palette_index, *alpha),
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => {
                let dx = p1.x - p0.x;
                let dy = p1.y - p0.y;
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 0.0 {
                    ((ux - p0.x) * dx + (uy - p0.y) * dy) / len2
                } else {
                    0.0
                };
                sample_stops(&self.palette, color_stops, extend_t(t, *extend))
            }
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => {
                let mx = c1.x - c0.x;
                let my = c1.y - c0.y;
                let dr = r1 - r0;
                let px = ux - c0.x;
                let py = uy - c0.y;
                let mm = mx * mx + my * my;
                let t = if mm < 1e-12 {
                    if dr.abs() > 1e-12 {
                        ((px * px + py * py).sqrt() - r0) / dr
                    } else {
                        0.0
                    }
                } else {
                    let a = mm - dr * dr;
                    let b = -2.0 * (px * mx + py * my + r0 * dr);
                    let c = px * px + py * py - r0 * r0;
                    if a.abs() < 1e-12 {
                        if b.abs() > 1e-12 {
                            -c / b
                        } else {
                            0.0
                        }
                    } else {
                        let disc = (b * b - 4.0 * a * c).max(0.0).sqrt();
                        ((-b + disc) / (2.0 * a)).max((-b - disc) / (2.0 * a))
                    }
                };
                sample_stops(&self.palette, color_stops, extend_t(t, *extend))
            }
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => {
                let dx = ux - c0.x;
                let dy = uy - c0.y;
                // COLRv1 sweep runs clockwise in y-up font space.
                let ang = (-dy).atan2(dx).to_degrees().rem_euclid(360.0);
                let mut span = (end_angle - start_angle).rem_euclid(360.0);
                if span == 0.0 {
                    span = 360.0;
                }
                let rel = (start_angle - ang).rem_euclid(360.0);
                let t = match extend {
                    Extend::Pad => (rel / span).clamp(0.0, 1.0),
                    _ => extend_t(rel / span, *extend),
                };
                sample_stops(&self.palette, color_stops, t)
            }
        }
    }

    /// Composite `brush` over pixels where `cov` (per-pixel
    /// coverage) is nonzero, evaluating the brush in the current
    /// user space (inverse-transformed pixel centers).
    fn paint_with_coverage(&mut self, brush: &Brush, cov: &[f32]) {
        let inv = invert(self.current());
        for j in 0..self.height {
            for i in 0..self.width {
                let idx = (j * self.width + i) as usize;
                let c = cov[idx];
                if c <= 0.0 || self.clip[idx] <= 0.0 {
                    continue;
                }
                let (ux, uy) = match inv {
                    Some(inv) => apply(inv, i as f32 + 0.5, j as f32 + 0.5),
                    None => (0.0, 0.0),
                };
                let mut src = self.brush_at(brush, ux, uy);
                let k = c * self.clip[idx];
                src = [src[0] * k, src[1] * k, src[2] * k, src[3] * k];
                let dst = self.canvas[idx];
                self.canvas[idx] = composite(CompositeMode::SrcOver, src, dst);
            }
        }
    }

    fn glyph_coverage(&self, gid: GlyphId) -> Vec<f32> {
        let path = glyph_path(&self.font, gid, self.current(), &self.location);
        let mut cov = vec![0.0f32; (self.width * self.height) as usize];
        // Restrict supersampling to the path bbox (device px).
        let (mut x0, mut y0, mut x1, mut y1) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        for sp in &path.subpaths {
            for &(px, py) in sp {
                x0 = x0.min(px);
                y0 = y0.min(py);
                x1 = x1.max(px);
                y1 = y1.max(py);
            }
        }
        if !x0.is_finite() {
            return cov;
        }
        let ix0 = (x0.floor().max(0.0) as u32).min(self.width);
        let iy0 = (y0.floor().max(0.0) as u32).min(self.height);
        let ix1 = (x1.ceil().max(0.0) as u32).min(self.width);
        let iy1 = (y1.ceil().max(0.0) as u32).min(self.height);
        for j in iy0..iy1 {
            for i in ix0..ix1 {
                cov[(j * self.width + i) as usize] =
                    coverage(&path, i as f32 + 0.5, j as f32 + 0.5);
            }
        }
        cov
    }
}

impl<'a> ColorPainter for ColrPainter<'a> {
    fn push_transform(&mut self, transform: Transform) {
        let t: Affine = [
            transform.xx,
            transform.xy,
            transform.yx,
            transform.yy,
            transform.dx,
            transform.dy,
        ];
        let cur = self.current();
        self.transforms.push(compose(cur, t));
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    fn push_clip_glyph(&mut self, glyph_id: GlyphId) {
        let cov = self.glyph_coverage(glyph_id);
        let merged: Vec<f32> = self.clip.iter().zip(&cov).map(|(a, b)| a * b).collect();
        let saved = std::mem::replace(&mut self.clip, merged);
        self.clip_stack.push(saved);
    }

    fn push_clip_box(&mut self, clip_box: read_fonts::types::BoundingBox<f32>) {
        let inv = invert(self.current());
        let mut cov = vec![0.0f32; (self.width * self.height) as usize];
        for j in 0..self.height {
            for i in 0..self.width {
                let (ux, uy) = match inv {
                    Some(inv) => apply(inv, i as f32 + 0.5, j as f32 + 0.5),
                    None => continue,
                };
                if ux >= clip_box.x_min
                    && ux <= clip_box.x_max
                    && uy >= clip_box.y_min
                    && uy <= clip_box.y_max
                {
                    cov[(j * self.width + i) as usize] = 1.0;
                }
            }
        }
        let merged: Vec<f32> = self.clip.iter().zip(&cov).map(|(a, b)| a * b).collect();
        let saved = std::mem::replace(&mut self.clip, merged);
        self.clip_stack.push(saved);
    }

    fn pop_clip(&mut self) {
        if let Some(saved) = self.clip_stack.pop() {
            self.clip = saved;
        }
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let ones = vec![1.0f32; (self.width * self.height) as usize];
        self.paint_with_coverage(&brush, &ones);
    }

    fn fill_glyph(
        &mut self,
        glyph_id: GlyphId,
        brush_transform: Option<Transform>,
        brush: Brush<'_>,
    ) {
        if let Some(wrap) = brush_transform {
            self.push_transform(wrap);
            let cov = self.glyph_coverage(glyph_id);
            self.paint_with_coverage(&brush, &cov);
            self.pop_transform();
        } else {
            let cov = self.glyph_coverage(glyph_id);
            self.paint_with_coverage(&brush, &cov);
        }
    }

    fn paint_cached_color_glyph(
        &mut self,
        _glyph: GlyphId,
    ) -> Result<PaintCachedColorGlyph, PaintError> {
        Ok(PaintCachedColorGlyph::Unimplemented)
    }

    fn push_layer(&mut self, composite_mode: CompositeMode) {
        let saved = std::mem::replace(
            &mut self.canvas,
            vec![[0.0; 4]; (self.width * self.height) as usize],
        );
        self.layers.push((saved, composite_mode));
    }

    fn pop_layer(&mut self) {
        self.pop_layer_with_mode(CompositeMode::SrcOver);
    }

    fn pop_layer_with_mode(&mut self, mode: CompositeMode) {
        if let Some((below, _pushed_mode)) = self.layers.pop() {
            let layer = std::mem::replace(&mut self.canvas, below);
            for (px, dst) in self.canvas.iter_mut().zip(&layer) {
                *px = composite(mode, *dst, *px);
            }
        }
    }
}

fn render_colrv1(data: &[u8], index: u32, key: &CacheKey) -> Option<SwashImage> {
    let font = FontRef::from_index(data, index).ok()?;
    let gid = GlyphId::new(key.glyph_id as u32);
    let collection = ColorGlyphCollection::new(&font);
    let glyph = collection.get_with_format(gid, skrifa::color::ColorGlyphFormat::ColrV1)?;

    let size_px = f32::from_bits(key.font_size_bits);
    // B0#5: non-finite sizes must not reach shaping/rasterization.
    if !size_px.is_finite() || size_px <= 0.0 {
        return None;
    }
    let location: Location =
        font.axes()
            .location(key.variations.iter().filter(|s| !s.is_empty()).map(|s| {
                skrifa::setting::VariationSetting::new(skrifa::Tag::new(&s.tag_bytes()), s.value())
            }));
    let bb = glyph.bounding_box(&location, Size::new(size_px))?;
    let upem = font.metrics(Size::unscaled(), &location).units_per_em;
    if upem == 0 || size_px <= 0.0 {
        return None;
    }
    let scale = size_px / upem as f32;
    let ox = key.x_bin.as_float();
    let oy = key.y_bin.as_float();
    let min_x = bb.x_min + ox;
    let max_x = bb.x_max + ox;
    let min_y_down = -bb.y_max + oy;
    let max_y_down = -bb.y_min + oy;
    // B0#5: compute extents in i64 so saturated casts cannot
    // overflow-subtract (panic in debug / wrap in release).
    let left64 = min_x.floor() as i64;
    let top64 = -(min_y_down.floor() as i64);
    let width64 = (max_x.ceil() as i64).saturating_sub(left64);
    let height64 = (max_y_down.ceil() as i64).saturating_sub(min_y_down.floor() as i64);
    if width64 <= 0 || height64 <= 0 || width64 > 4096 || height64 > 4096 {
        return None;
    }
    let clamp_i32 = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let left = clamp_i32(left64);
    let top = clamp_i32(top64);
    let width = width64 as u32;
    let height = height64 as u32;
    let base: Affine = [
        scale,
        0.0,
        0.0,
        -scale,
        ox - left as f32,
        oy - min_y_down.floor(),
    ];
    let palette: Vec<[f32; 4]> = skrifa::color::ColorPalettes::new(&font)
        .get(0)
        .map(|p| {
            p.colors()
                .iter()
                .map(|c| {
                    [
                        c.red as f32 / 255.0,
                        c.green as f32 / 255.0,
                        c.blue as f32 / 255.0,
                        c.alpha as f32 / 255.0,
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    let mut painter = ColrPainter {
        font,
        location: location.clone(),
        palette,
        width,
        height,
        canvas: vec![[0.0; 4]; (width * height) as usize],
        transforms: vec![base],
        clip: vec![1.0; (width * height) as usize],
        clip_stack: Vec::new(),
        layers: Vec::new(),
    };
    glyph.paint(&location, &mut painter).ok()?;
    let mut data_out = Vec::with_capacity((width * height * 4) as usize);
    for px in &painter.canvas {
        for c in px {
            data_out.push((c.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    Some(SwashImage {
        source: swash::scale::Source::ColorOutline(0),
        content: SwashContent::Color,
        placement: cosmic_text::Placement {
            left,
            top,
            width,
            height,
        },
        data: data_out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(glyph: u16) -> CacheKey {
        CacheKey::new(
            fontdb::ID::dummy(),
            glyph,
            12.0,
            (0.0, 0.0),
            fontdb::Weight::NORMAL,
            cosmic_text::CacheKeyFlags::empty(),
        )
        .0
    }

    fn image() -> SwashImage {
        let mut image = SwashImage::new();
        image.data = vec![0; 4];
        image
    }

    /// B-014: the COLR cache keeps its 256-entry bound by evicting exactly
    /// the least-recently-used glyph, not by clearing all rendered layers.
    #[test]
    fn colr_cache_evicts_oldest_not_whole_map() {
        let mut cache = ColrCache::default();
        for glyph in 0..MAX_COLR_CACHE as u16 {
            cache.insert(key(glyph), image());
        }
        assert_eq!(cache.entries.len(), MAX_COLR_CACHE);

        // Touch glyph 0; glyph 1 is now the coldest entry.
        assert!(cache.get(&key(0)).is_some());
        cache.insert(key(MAX_COLR_CACHE as u16), image());
        assert_eq!(cache.entries.len(), MAX_COLR_CACHE, "stays bounded");
        assert!(cache.entries.contains_key(&key(0)), "touched survives");
        assert!(!cache.entries.contains_key(&key(1)), "oldest evicted");
        assert_eq!(cache.order.len(), MAX_COLR_CACHE, "order stays in sync");
        assert_eq!(
            cache.bytes,
            MAX_COLR_CACHE * 4,
            "byte accounting tracks entries"
        );
    }

    /// #55: byte budget evicts LRU entries and refuses to retain an image
    /// larger than the entire budget.
    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn colr_cache_enforces_byte_budget() {
        let mut cache = ColrCache::default();
        let sized = |n: usize| {
            let mut image = SwashImage::new();
            image.data = vec![1; n];
            image
        };
        cache.insert_limited(key(0), sized(4), 10, 256);
        cache.insert_limited(key(1), sized(4), 10, 256);
        assert_eq!(cache.bytes, 8);
        // Touching key 0 makes key 1 the coldest entry.
        assert!(cache.get(&key(0)).is_some());
        cache.insert_limited(key(2), sized(4), 10, 256);
        assert_eq!(cache.bytes, 8);
        assert!(cache.entries.contains_key(&key(0)), "touched survives");
        assert!(!cache.entries.contains_key(&key(1)), "cold entry evicted");
        assert_eq!(cache.order.len(), cache.entries.len());
        // Single entry above the budget is not stored and does not evict.
        cache.insert_limited(key(3), sized(11), 10, 256);
        assert!(!cache.entries.contains_key(&key(3)));
        assert_eq!(cache.bytes, 8);
        assert_eq!(cache.entries.len(), 2);
        // Default budget is the documented constant.
        assert!(MAX_COLR_CACHE_BYTES >= 64 * 1024 * 1024);
    }

    /// F-128 (#68): COLRv1 glyphs paint layered colors (not the
    /// monochrome outline fallback) through `glyph_image`.
    #[test]
    fn colrv1_glyph_paints_color_layers() {
        let bytes = include_bytes!("../test-data/colr/test_glyphs-glyf_colr_1.ttf");
        let mut db = fontdb::Database::new();
        db.load_font_data(bytes.to_vec());
        let mut fs = FontSystem::new_with_locale_and_db(String::new(), db);
        let face_id = fs.db().faces().next().expect("one face").id;
        let mut cache = SwashCache::new();
        let mut found = false;
        let mut gradient_found = false;
        for gid in 1..24u32 {
            let (key, _, _) = CacheKey::new(
                face_id,
                gid as u16,
                40.0,
                (0.0, 0.0),
                cosmic_text::Weight(400),
                cosmic_text::CacheKeyFlags::empty(),
            );
            let Some(img) = glyph_image(&mut cache, &mut fs, key) else {
                continue;
            };
            if !matches!(img.content, SwashContent::Color) {
                continue;
            }
            let mut max_spread = 0i32;
            for px in img.data.as_chunks::<4>().0.iter() {
                let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
                max_spread = max_spread.max(r.max(g).max(b) - r.min(g).min(b));
            }
            if max_spread > 40 && img.placement.width > 4 {
                found = true;
                // A horizontal gradient glyph (if present in this
                // range) must vary left-to-right on its middle row.
                let w = img.placement.width as usize;
                let h = img.placement.height as usize;
                if w >= 4 && h >= 2 {
                    let mid = (h / 2) * w * 4;
                    let l = &img.data[mid..mid + 4];
                    let r = &img.data[mid + (w - 1) * 4..mid + w * 4];
                    if l != r && l[3] > 100 && r[3] > 100 {
                        gradient_found = true;
                    }
                }
                break;
            }
        }
        assert!(
            found,
            "expected a COLRv1 layered-color glyph among ids 1..24"
        );
        assert!(
            gradient_found,
            "expected a horizontal-gradient COLRv1 glyph among ids 1..24"
        );
    }

    #[test]
    fn flat_pen_adapts_subdivision_to_curve_size() {
        // F-229 (eval D-25): subdivision follows the error budget --
        // a huge quad needs many segments, a tiny one almost none
        // (the old fixed counts were 8 quad / 12 cubic regardless).
        let mut pen = FlatPen {
            transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            subpaths: Vec::new(),
            cur: (0.0, 0.0),
            start: (0.0, 0.0),
            tol: FLATTEN_TOL,
        };
        pen.move_to(0.0, 0.0);
        pen.quad_to(500.0, 1000.0, 1000.0, 0.0);
        let big = pen.subpaths[0].len();
        assert!(big > 8, "large quad needs >8 segments, got {big}");

        let mut pen = FlatPen {
            transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            subpaths: Vec::new(),
            cur: (0.0, 0.0),
            start: (0.0, 0.0),
            tol: FLATTEN_TOL,
        };
        pen.move_to(0.0, 0.0);
        pen.quad_to(0.5, 1.0, 1.0, 0.0);
        let small = pen.subpaths[0].len();
        assert!(small < 8, "tiny quad needs <8 segments, got {small}");

        // Straight cubic (collinear controls) emits just the endpoint.
        let mut pen = FlatPen {
            transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            subpaths: Vec::new(),
            cur: (0.0, 0.0),
            start: (0.0, 0.0),
            tol: FLATTEN_TOL,
        };
        pen.move_to(0.0, 0.0);
        pen.curve_to(10.0, 0.0, 20.0, 0.0, 30.0, 0.0);
        assert_eq!(pen.subpaths[0].len(), 2, "collinear cubic is one segment");
    }
}
