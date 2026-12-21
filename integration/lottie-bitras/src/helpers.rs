//! Lottie value/shape/property parsing helpers (split
//! from `lib.rs`, WP-19 pure move).

use super::*;

#[derive(Clone, Copy)]
pub(super) struct Ctx {
    pub(super) fps: f64,
    pub(super) ip: f64,
    pub(super) op: f64,
    pub(super) w: f64,
    pub(super) h: f64,
    /// Precomp instance offset in seconds (nested compositions).
    pub(super) offset: f64,
    /// Lenient morph mode (F-147): resample instead of rejecting.
    pub(super) lenient_morph: bool,
}

impl Ctx {
    pub(super) fn time(&self, frame: f64) -> Time {
        Time::from_seconds(((frame - self.ip) / self.fps).max(0.0) + self.offset)
    }
}

pub(super) fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

pub(super) fn nums(v: &Value) -> Option<Vec<f64>> {
    let arr = v.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        out.push(num(item)?);
    }
    Some(out)
}

pub(super) fn vec2_of(v: &Value, scale: f64) -> Option<Vec2> {
    // Real-world exports commonly carry a third (z) component;
    // the 2D IR takes x/y (nonzero z is reported by callers).
    let a = nums(v)?;
    if a.len() < 2 {
        return None;
    }
    Some(Vec2::new((a[0] * scale) as f32, (a[1] * scale) as f32))
}

/// Scalar animated value: either a bare number (`"k": 100`, the
/// common static form for rotation/opacity) or a one-element array.
pub(super) fn scalar_of(v: &Value) -> Option<f64> {
    if let Some(x) = num(v) {
        return Some(x);
    }
    let a = nums(v)?;
    if a.len() == 1 {
        Some(a[0])
    } else {
        None
    }
}

pub(super) fn warn_if_3d(prop: &Value, label: &str, report: &mut Report) {
    let inner = prop.get("k").unwrap_or(prop);
    let has_z = |arr: &Value| -> bool {
        arr.as_array()
            .and_then(|a| a.get(2))
            .and_then(num)
            .is_some_and(|z| z != 0.0)
    };
    let found = match inner.as_array() {
        Some(a) if a.first().is_some_and(Value::is_object) => {
            a.iter().filter_map(|kf| kf.get("s")).any(has_z)
        }
        _ => has_z(inner),
    };
    if found {
        report.approx_once(format!("{label}: 3D values projected to 2D (z dropped)"));
    }
}

fn vec2_list(v: &Value) -> Option<Vec<Point>> {
    let arr = v.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let p = vec2_of(item, 1.0)?;
        out.push(Point::new(p.x, p.y));
    }
    Some(out)
}

pub(super) fn color_of(v: &Value) -> Option<Color> {
    let a = nums(v)?;
    if a.len() < 3 {
        return None;
    }
    let c = |i: usize, fallback: f64| a.get(i).copied().unwrap_or(fallback) as f32;
    Some(Color::rgba(
        c(0, 0.0).clamp(0.0, 1.0),
        c(1, 0.0).clamp(0.0, 1.0),
        c(2, 0.0).clamp(0.0, 1.0),
        c(3, 1.0).clamp(0.0, 1.0),
    ))
}

fn add_pt(a: Point, b: Point) -> Point {
    Point::new(a.x + b.x, a.y + b.y)
}

/// Lottie shape object
/// (`{"v":[[x,y]..],"i":[[x,y]..],"o":[[x,y]..],"c":bool}`) -> path.
/// Every segment elevates to a cubic so morph topology is fixed by
/// construction (control points at the endpoints give a line).
pub(super) fn shape_path(v: &Value) -> Option<Path> {
    let verts = vec2_list(v.get("v")?)?;
    let ins = vec2_list(v.get("i")?)?;
    let outs = vec2_list(v.get("o")?)?;
    if verts.is_empty() || ins.len() != verts.len() || outs.len() != verts.len() {
        return None;
    }
    let closed = v.get("c").and_then(Value::as_bool).unwrap_or(false);
    let seg = |cmds: &mut Vec<PathCommand>, from: usize, to: usize| {
        cmds.push(PathCommand::CubicTo {
            control1: add_pt(verts[from], outs[from]),
            control2: add_pt(verts[to], ins[to]),
            end: verts[to],
        });
    };
    let mut cmds = Vec::with_capacity(verts.len() * 2);
    cmds.push(PathCommand::MoveTo(verts[0]));
    for j in 1..verts.len() {
        seg(&mut cmds, j - 1, j);
    }
    if closed && verts.len() > 1 {
        seg(&mut cmds, verts.len() - 1, 0);
        cmds.push(PathCommand::Close);
    }
    Some(Path::new(cmds))
}

pub(super) fn shape_meta(v: &Value) -> Option<(usize, bool)> {
    let n = v.get("v")?.as_array()?.len();
    let closed = v.get("c").and_then(Value::as_bool).unwrap_or(false);
    Some((n, closed))
}

/// Static numeric property payload (bare scalar or static array);
/// `None` when keyframed or malformed.
pub(super) fn static_nums(prop: &Value) -> Option<Vec<f64>> {
    let inner = prop.get("k").unwrap_or(prop);
    if matches!(inner.as_array(), Some(a) if a.first().is_some_and(Value::is_object)) {
        return None;
    }
    if let Some(x) = num(inner) {
        return Some(vec![x]);
    }
    nums(inner)
}

fn static_pair(prop: &Value) -> Option<(f64, f64)> {
    let a = static_nums(prop)?;
    if a.len() < 2 {
        return None;
    }
    Some((a[0], a[1]))
}

fn pts_json(pts: &[(f64, f64)]) -> Value {
    Value::Array(pts.iter().map(|(x, y)| json!([x, y])).collect())
}

/// Rounded-rect shape object from numeric parameters
/// (8 vertices, arc tangents; see rect_shape_value docs).
pub(super) fn rect_shape_obj(cx: f64, cy: f64, w: f64, h: f64, r_in: f64) -> Value {
    let r = r_in.clamp(0.0, (w.min(h) / 2.0).max(0.0));
    let k = 0.5522847498307936 * r;
    let (x1, x2) = (cx - w / 2.0, cx + w / 2.0);
    let (y1, y2) = (cy - h / 2.0, cy + h / 2.0);
    let v = [
        (x1 + r, y1),
        (x2 - r, y1),
        (x2, y1 + r),
        (x2, y2 - r),
        (x2 - r, y2),
        (x1 + r, y2),
        (x1, y2 - r),
        (x1, y1 + r),
    ];
    let zero = (0.0, 0.0);
    let o = [
        zero,
        (k, 0.0),
        zero,
        (0.0, k),
        zero,
        (-k, 0.0),
        zero,
        (0.0, -k),
    ];
    let i = [
        (k, 0.0),
        zero,
        (0.0, -k),
        zero,
        (k, 0.0),
        zero,
        (0.0, k),
        zero,
    ];
    json!({"v": pts_json(&v), "i": pts_json(&i), "o": pts_json(&o), "c": true})
}

/// Static rounded-rect shape (`rc`: p=center, s=size, r=radius)
/// as an equivalent Lottie shape object (8 vertices, arc tangents).
pub(super) fn rect_shape_value(item: &Value) -> Option<Value> {
    let (cx, cy) = static_pair(item.get("p")?)?;
    let (w, h) = static_pair(item.get("s")?)?;
    let r = item
        .get("r")
        .and_then(static_nums)
        .and_then(|a| a.first().copied())
        .unwrap_or(0.0);
    Some(rect_shape_obj(cx, cy, w, h, r))
}

/// Ellipse shape object from numeric parameters
/// (4 cardinal vertices, kappa arc tangents).
pub(super) fn ellipse_shape_obj(cx: f64, cy: f64, w: f64, h: f64) -> Value {
    let (rx, ry) = (w / 2.0, h / 2.0);
    let k = 0.5522847498307936;
    let v = [(cx + rx, cy), (cx, cy - ry), (cx - rx, cy), (cx, cy + ry)];
    let o = [(0.0, -k * ry), (-k * rx, 0.0), (0.0, k * ry), (k * rx, 0.0)];
    let i = [(0.0, k * ry), (k * rx, 0.0), (0.0, -k * ry), (-k * rx, 0.0)];
    json!({"v": pts_json(&v), "i": pts_json(&i), "o": pts_json(&o), "c": true})
}

/// Static ellipse shape (`el`: p=center, s=size) as an equivalent
/// shape object (4 cardinal vertices, kappa arc tangents).
pub(super) fn ellipse_shape_value(item: &Value) -> Option<Value> {
    let (cx, cy) = static_pair(item.get("p")?)?;
    let (w, h) = static_pair(item.get("s")?)?;
    Some(ellipse_shape_obj(cx, cy, w, h))
}
pub(super) fn prop_samples(
    prop: &Value,
    ctx: &Ctx,
    label: &str,
    report: &mut Report,
) -> Result<Vec<(Time, Vec<f64>, Interpolation)>, CompileError> {
    if expr_only(prop) {
        report.unsupported_once(format!(
            "{label}: expression-driven property unsupported (zero fallback)"
        ));
        return Ok(vec![(Time::ZERO, vec![0.0], Interpolation::Linear)]);
    }
    let inner = prop.get("k").unwrap_or(prop);
    let keyframed = matches!(inner.as_array(), Some(a) if a.first().is_some_and(Value::is_object));
    if !keyframed {
        let vals = if let Some(x) = num(inner) {
            vec![x]
        } else {
            nums(inner).ok_or_else(|| CompileError::InvalidValue(label.to_string()))?
        };
        return Ok(vec![(Time::ZERO, vals, Interpolation::Linear)]);
    }
    let arr = inner.as_array().expect("checked above");
    let mut out = Vec::with_capacity(arr.len());
    for (idx, kf) in arr.iter().enumerate() {
        let frame = kf
            .get("t")
            .and_then(num)
            .ok_or_else(|| CompileError::InvalidKeyframes(label.to_string()))?;
        let s = kf
            .get("s")
            .ok_or_else(|| CompileError::InvalidValue(label.to_string()))?;
        let vals = if let Some(x) = num(s) {
            vec![x]
        } else {
            nums(s).ok_or_else(|| CompileError::InvalidValue(label.to_string()))?
        };
        let interpolation = if idx + 1 < arr.len() {
            easing_for(kf, &arr[idx + 1], vals.len().max(1), label, report)
        } else {
            Interpolation::Linear
        };
        out.push((ctx.time(frame), vals, interpolation));
    }
    if out.windows(2).any(|w| w[1].0 <= w[0].0) {
        return Err(CompileError::InvalidKeyframes(label.to_string()));
    }
    Ok(out)
}

/// Parse a gradient fill item (`gf`: `g{p,k}`, `s`, `e`, `t`).
/// Static properties broadcast across keyframed ones; mismatched
/// keyframe times are an explicit error, never a silent zip.
pub(super) fn parse_gradient_fill(
    gf: &Value,
    ctx: &Ctx,
    alpha: f32,
    label: &str,
    report: &mut Report,
) -> Result<Option<Vec<Keyframe>>, CompileError> {
    let gtype = gf.get("t").and_then(num).unwrap_or(1.0);
    if gtype != 1.0 && gtype != 2.0 {
        report.unsupported_once(format!("{label}: gradient type {gtype} unsupported"));
        return Ok(None);
    }
    if gf.get("h").is_some() || gf.get("a").is_some() {
        report.approx_once(format!("{label}: gradient highlight ignored"));
    }
    let g = gf
        .get("g")
        .ok_or_else(|| CompileError::InvalidValue(label.to_string()))?;
    let p = g
        .get("p")
        .and_then(Value::as_u64)
        .ok_or_else(|| CompileError::InvalidValue(label.to_string()))? as usize;
    if p == 0 {
        return Err(CompileError::InvalidValue(label.to_string()));
    }
    let p4 = p
        .checked_mul(4)
        .ok_or_else(|| CompileError::InvalidValue(label.to_string()))?;
    if [g.get("k"), gf.get("s"), gf.get("e")]
        .into_iter()
        .flatten()
        .any(expr_only)
    {
        report.unsupported_once(format!(
            "{label}: expression-driven gradient property unsupported"
        ));
        return Ok(None);
    }
    let colors = prop_samples(
        g.get("k")
            .ok_or_else(|| CompileError::InvalidValue(label.to_string()))?,
        ctx,
        label,
        report,
    )?;
    let starts = prop_samples(
        gf.get("s")
            .ok_or_else(|| CompileError::InvalidValue(label.to_string()))?,
        ctx,
        label,
        report,
    )?;
    let ends = prop_samples(
        gf.get("e")
            .ok_or_else(|| CompileError::InvalidValue(label.to_string()))?,
        ctx,
        label,
        report,
    )?;
    let lists = [&colors, &starts, &ends];
    let n = lists.iter().map(|l| l.len()).max().unwrap_or(0);
    if lists.iter().any(|l| l.len() != 1 && l.len() != n) {
        return Err(CompileError::InvalidKeyframes(label.to_string()));
    }
    fn pick(
        list: &[(Time, Vec<f64>, Interpolation)],
        idx: usize,
    ) -> &(Time, Vec<f64>, Interpolation) {
        &list[idx.min(list.len() - 1)]
    }
    let base_time = pick(&colors, 0).0;
    for list in [&starts, &ends] {
        if list.len() == n && n > 1 && list.iter().zip(&colors).any(|(a, b)| a.0 != b.0) {
            return Err(CompileError::InvalidKeyframes(label.to_string()));
        }
    }
    let interp_source = [&colors, &starts, &ends]
        .into_iter()
        .find(|l| l.len() == n)
        .expect("one list has length n");
    let mut frames = Vec::with_capacity(n);
    for idx in 0..n {
        let cvals = &pick(&colors, idx).1;
        if cvals.len() < p4 || !(cvals.len() - p4).is_multiple_of(2) {
            return Err(CompileError::InvalidValue(label.to_string()));
        }
        let alpha_stops = &cvals[p4..];
        let stops: Vec<GradientStop> = (0..p)
            .map(|i| {
                let off = cvals[i * 4];
                let alpha_stop = alpha_stops
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .find(|pair| pair[0] == off)
                    .map_or(1.0, |pair| pair[1]);
                let channel = |j: usize| (cvals[i * 4 + j] as f32).clamp(0.0, 1.0);
                GradientStop {
                    offset: off as f32,
                    color: Color::rgba(
                        channel(1),
                        channel(2),
                        channel(3),
                        (alpha_stop as f32 * alpha).clamp(0.0, 1.0),
                    ),
                }
            })
            .collect();
        let pair = |list: &[(Time, Vec<f64>, Interpolation)]| -> Result<(f32, f32), CompileError> {
            let v = &pick(list, idx).1;
            if v.len() < 2 {
                return Err(CompileError::InvalidValue(label.to_string()));
            }
            Ok((v[0] as f32, v[1] as f32))
        };
        let (sx, sy) = pair(&starts)?;
        let (ex, ey) = pair(&ends)?;
        let gradient = if gtype == 1.0 {
            Gradient::Linear {
                start: Vec2::new(sx, sy),
                end: Vec2::new(ex, ey),
                stops,
            }
        } else {
            let dx = f64::from(ex - sx);
            let dy = f64::from(ey - sy);
            let radius = (dx * dx + dy * dy).sqrt() as f32;
            if radius <= 0.0 {
                return Err(CompileError::InvalidValue(label.to_string()));
            }
            Gradient::Radial {
                center: Vec2::new(sx, sy),
                radius,
                stops,
            }
        };
        let time = if interp_source.len() == 1 {
            if idx == 0 {
                base_time
            } else {
                pick(&colors, idx).0
            }
        } else {
            pick(interp_source, idx).0
        };
        frames.push(Keyframe::with_interpolation(
            time,
            AnimValue::Gradient(gradient),
            pick(interp_source, idx).2,
        ));
    }
    Ok(Some(frames))
}

/// Flatten a path to a polyline (cubics subdivided deterministically).
/// Returns (points without duplicated closing point, closed flag).
pub(super) fn flatten_path(path: &Path) -> (Vec<Point>, bool) {
    fn cubic_at(p0: Point, c1: Point, c2: Point, p1: Point, t: f64) -> Point {
        let u = 1.0 - t;
        let w0 = u * u * u;
        let w1 = 3.0 * u * u * t;
        let w2 = 3.0 * u * t * t;
        let w3 = t * t * t;
        Point::new(
            (w0 * f64::from(p0.x)
                + w1 * f64::from(c1.x)
                + w2 * f64::from(c2.x)
                + w3 * f64::from(p1.x)) as f32,
            (w0 * f64::from(p0.y)
                + w1 * f64::from(c1.y)
                + w2 * f64::from(c2.y)
                + w3 * f64::from(p1.y)) as f32,
        )
    }
    let mut pts: Vec<Point> = Vec::new();
    let mut closed = false;
    let mut start = Point::default();
    for cmd in &path.commands {
        match *cmd {
            PathCommand::MoveTo(p) => {
                pts.push(p);
                start = p;
            }
            PathCommand::LineTo(p) => pts.push(p),
            PathCommand::CubicTo {
                control1,
                control2,
                end,
            } => {
                let p0 = pts.last().copied().unwrap_or(start);
                for i in 1..=20 {
                    pts.push(cubic_at(p0, control1, control2, end, f64::from(i) / 20.0));
                }
            }
            PathCommand::Close => {
                closed = true;
                if pts.last().copied() != Some(start) {
                    pts.push(start);
                }
            }
        }
    }
    if closed && pts.len() > 1 && pts.last().copied() == Some(pts[0]) {
        pts.pop();
    }
    (pts, closed)
}

/// Resample the arc-length window [start+offset, +end-start] of a
/// flattened contour to exactly `k` points (constant topology).
/// Percentages are of total contour length. For open contours the
/// window clamps inside [0, L] (offset wrap is a documented subset
/// limitation); for closed contours it wraps around the loop.
pub(super) fn trim_resample(
    pts: &[Point],
    closed: bool,
    start_pct: f64,
    end_pct: f64,
    offset_pct: f64,
    k: usize,
) -> Vec<Point> {
    if pts.is_empty() || k == 0 {
        return Vec::new();
    }
    // Walk sequence (closed loops get the seam point appended, then
    // one extra repetition so windows wrapping past L resolve).
    let mut walk: Vec<Point> = pts.to_vec();
    if closed {
        walk.push(pts[0]);
    }
    let mut cum: Vec<f64> = vec![0.0];
    for w in walk.windows(2) {
        let dx = f64::from(w[1].x - w[0].x);
        let dy = f64::from(w[1].y - w[0].y);
        cum.push(cum.last().copied().unwrap_or(0.0) + (dx * dx + dy * dy).sqrt());
    }
    let total = cum.last().copied().unwrap_or(0.0);
    if total <= 0.0 {
        return vec![pts[0]; k];
    }
    let win = if end_pct > start_pct {
        ((end_pct - start_pct) / 100.0 * total).min(total)
    } else {
        0.0
    };
    let a0 = (start_pct / 100.0 + offset_pct / 100.0) * total;
    let a = if closed {
        a0.rem_euclid(total)
    } else {
        a0.clamp(0.0, total)
    };
    let b = if closed {
        a + win
    } else {
        (a + win).min(total)
    };
    // Extended walk for closed loops so b can pass L once.
    let (mut ext_walk, mut ext_cum) = (walk.clone(), cum.clone());
    if closed {
        for p in pts.iter().skip(1) {
            let prev = ext_walk.last().copied().unwrap_or(*p);
            let dx = f64::from(p.x - prev.x);
            let dy = f64::from(p.y - prev.y);
            let last = ext_cum.last().copied().unwrap_or(0.0);
            ext_cum.push(last + (dx * dx + dy * dy).sqrt());
            ext_walk.push(*p);
        }
    }
    let point_at = |d: f64, walk: &[Point], cum: &[f64]| -> Point {
        if d <= 0.0 {
            return walk[0];
        }
        for i in 1..cum.len() {
            if d <= cum[i] {
                let seg = cum[i] - cum[i - 1];
                let f = if seg > 0.0 {
                    (d - cum[i - 1]) / seg
                } else {
                    0.0
                };
                return Point::new(
                    (f64::from(walk[i - 1].x) + f64::from(walk[i].x - walk[i - 1].x) * f) as f32,
                    (f64::from(walk[i - 1].y) + f64::from(walk[i].y - walk[i - 1].y) * f) as f32,
                );
            }
        }
        walk[walk.len() - 1]
    };
    // Window polyline, then resample to k equispaced points.
    let mut seq: Vec<Point> = vec![point_at(a, &ext_walk, &ext_cum)];
    for (i, p) in ext_walk.iter().enumerate() {
        if ext_cum[i] > a && ext_cum[i] < b {
            seq.push(*p);
        }
    }
    seq.push(point_at(b, &ext_walk, &ext_cum));
    let mut seq_cum: Vec<f64> = vec![0.0];
    for w in seq.windows(2) {
        let dx = f64::from(w[1].x - w[0].x);
        let dy = f64::from(w[1].y - w[0].y);
        seq_cum.push(seq_cum.last().copied().unwrap_or(0.0) + (dx * dx + dy * dy).sqrt());
    }
    let seq_total = seq_cum.last().copied().unwrap_or(0.0);
    if seq_total <= 0.0 {
        return vec![seq[0]; k];
    }
    let mut out = Vec::with_capacity(k);
    for j in 0..k {
        let d = seq_total * (j as f64) / ((k - 1).max(1) as f64);
        out.push(point_at(d, &seq, &seq_cum));
    }
    out
}

fn trimmed_path(base: &Path, start_pct: f64, end_pct: f64, offset_pct: f64) -> Path {
    let (pts, closed) = flatten_path(base);
    if pts.len() < 2 {
        return base.clone();
    }
    let k = pts.len();
    let points = trim_resample(&pts, closed, start_pct, end_pct, offset_pct, k);
    // Never emit Close: a full-loop window ends back at its start
    // point geometrically, and a constant command topology across
    // samples is what makes the baked track morph-compatible.
    let mut cmds = Vec::with_capacity(k);
    cmds.push(PathCommand::MoveTo(points[0]));
    for p in &points[1..] {
        cmds.push(PathCommand::LineTo(*p));
    }
    Path::new(cmds)
}

fn sample_prop(
    tm: &Value,
    key: &str,
    default: f64,
    ctx: &Ctx,
    label: &str,
    report: &mut Report,
) -> Result<Vec<(Time, Vec<f64>, Interpolation)>, CompileError> {
    match tm.get(key) {
        Some(prop) => prop_samples(prop, ctx, label, report),
        None => Ok(vec![(Time::ZERO, vec![default], Interpolation::Linear)]),
    }
}

pub(super) fn pick_sample(
    list: &[(Time, Vec<f64>, Interpolation)],
    idx: usize,
) -> &(Time, Vec<f64>, Interpolation) {
    &list[idx.min(list.len() - 1)]
}

/// Apply a trim-paths item (`tm`) to a static path by baking:
/// sample times are the aligned keyframe times of s/e/o (static
/// values broadcast); every sample resamples to the same command
/// count. Returns None for a no-op trim (full range at all times).
pub(super) fn trim_frames(
    base: &Path,
    tm: &Value,
    ctx: &Ctx,
    label: &str,
    report: &mut Report,
) -> Result<Option<Vec<Keyframe>>, CompileError> {
    if tm.get("m").and_then(num) == Some(1.0) {
        report.approx_once(format!(
            "{label}: trim multiple=parallel treated as sequential"
        ));
    }
    let starts = sample_prop(tm, "s", 0.0, ctx, label, report)?;
    let ends = sample_prop(tm, "e", 100.0, ctx, label, report)?;
    let offsets = sample_prop(tm, "o", 0.0, ctx, label, report)?;
    let lists = [&starts, &ends, &offsets];
    let n = lists.iter().map(|l| l.len()).max().unwrap_or(0);
    if lists.iter().any(|l| l.len() != 1 && l.len() != n) {
        return Err(CompileError::InvalidKeyframes(label.to_string()));
    }
    let scalar = |list: &[(Time, Vec<f64>, Interpolation)], idx: usize| {
        pick_sample(list, idx).1.first().copied().unwrap_or(0.0)
    };
    let all_full = (0..n).all(|idx| {
        scalar(&starts, idx) <= 0.0 && scalar(&ends, idx) >= 100.0 && scalar(&offsets, idx) == 0.0
    });
    if all_full {
        return Ok(None);
    }
    // Dense deterministic sampling: morph-lerping between sparse
    // keyframes would scale the window instead of growing it, so
    // emit true window geometry at least every 5 percentage
    // points of trim change (like the spring baker's grid).
    let to_track = |list: &[(Time, Vec<f64>, Interpolation)]| -> Track {
        Track::new(
            NodeId(0),
            Property::Opacity,
            list.iter()
                .map(|(time, vals, interp)| {
                    Keyframe::with_interpolation(
                        *time,
                        AnimValue::Number(vals.first().copied().unwrap_or(0.0) as f32),
                        *interp,
                    )
                })
                .collect(),
        )
    };
    let to_value = |track: &Track, time: Time| -> f64 {
        match track.sample(time) {
            Some(AnimValue::Number(v)) => f64::from(v),
            _ => 0.0,
        }
    };
    let starts_track = to_track(&starts);
    let ends_track = to_track(&ends);
    let offsets_track = to_track(&offsets);
    let base_list = [&starts, &ends, &offsets]
        .into_iter()
        .find(|l| l.len() == n)
        .expect("one list has length n");
    let times: Vec<Time> = base_list.iter().map(|s| s.0).collect();
    let mut frames: Vec<Keyframe> = Vec::new();
    let push_frame = |frames: &mut Vec<Keyframe>, time: Time| {
        let path = trimmed_path(
            base,
            to_value(&starts_track, time),
            to_value(&ends_track, time),
            to_value(&offsets_track, time),
        );
        frames.push(Keyframe::new(time, AnimValue::Path(path)));
    };
    if n == 1 {
        push_frame(&mut frames, times[0]);
    } else {
        for w in times.windows(2) {
            let (t0, t1) = (w[0], w[1]);
            let delta = [
                (to_value(&starts_track, t1) - to_value(&starts_track, t0)).abs(),
                (to_value(&ends_track, t1) - to_value(&ends_track, t0)).abs(),
                (to_value(&offsets_track, t1) - to_value(&offsets_track, t0)).abs(),
            ]
            .into_iter()
            .fold(0.0_f64, f64::max);
            let steps = ((delta / 5.0).ceil() as usize).clamp(1, 200);
            for i in 0..steps {
                let time = Time(t0.0 + (t1.0 - t0.0) * (i as f64) / (steps as f64));
                push_frame(&mut frames, time);
            }
            if frames.len() > 4096 {
                return Err(CompileError::InvalidKeyframes(label.to_string()));
            }
        }
        push_frame(&mut frames, *times.last().expect("non-empty checked"));
    }
    if frames.windows(2).any(|w| w[1].time <= w[0].time) {
        return Err(CompileError::InvalidKeyframes(label.to_string()));
    }
    if frames.windows(2).any(|w| match (&w[0].value, &w[1].value) {
        (AnimValue::Path(a), AnimValue::Path(b)) => !paths_compatible(a, b),
        _ => false,
    }) {
        return Err(CompileError::UnsupportedMorph(label.to_string()));
    }
    Ok(Some(frames))
}

/// Polygon/star shape object from numeric parameters
/// (sy: 1 = star, 2 = polygon, per velato schema semantics).
pub(super) fn star_shape_obj(
    cx: f64,
    cy: f64,
    outer: f64,
    inner: Option<f64>,
    points: usize,
    rot_deg: f64,
    is_star: bool,
) -> Option<Value> {
    // Lottie JSON is untrusted: cap the vertex count before building
    // vertices so a huge `pt` cannot spin or exhaust memory.
    const MAX_SHAPE_POINTS: usize = 4096;
    if !(3..=MAX_SHAPE_POINTS).contains(&points) || outer <= 0.0 {
        return None;
    }
    let rotation = rot_deg * std::f64::consts::PI / 180.0;
    let mut verts: Vec<(f64, f64)> = Vec::new();
    if is_star {
        let inner = inner?;
        if inner <= 0.0 {
            return None;
        }
        for i in 0..points * 2 {
            let ang = -std::f64::consts::FRAC_PI_2
                + rotation
                + (i as f64) * std::f64::consts::PI / points as f64;
            let rad = if i % 2 == 0 { outer } else { inner };
            verts.push((cx + rad * ang.cos(), cy + rad * ang.sin()));
        }
    } else {
        for i in 0..points {
            let ang = -std::f64::consts::FRAC_PI_2
                + rotation
                + (i as f64) * 2.0 * std::f64::consts::PI / points as f64;
            verts.push((cx + outer * ang.cos(), cy + outer * ang.sin()));
        }
    }
    let zeros = vec![(0.0, 0.0); verts.len()];
    Some(json!({"v": pts_json(&verts), "i": pts_json(&zeros), "o": pts_json(&zeros), "c": true}))
}

/// Static polygon/star shape (`sr`) as an equivalent shape object.
/// Roundness (`os`/`is`) is reported approximated by callers when
/// nonzero; vertices stay sharp here.
pub(super) fn star_shape_value(item: &Value) -> Option<Value> {
    fn scalar_static(prop: &Value) -> Option<f64> {
        static_nums(prop).and_then(|a| a.first().copied())
    }
    let (cx, cy) = static_pair(item.get("p")?)?;
    let outer = scalar_static(item.get("or")?)?;
    let points = scalar_static(item.get("pt")?)?.round() as usize;
    let rotation = item.get("r").and_then(scalar_static).unwrap_or(0.0);
    let sy = item.get("sy").and_then(scalar_static).unwrap_or(2.0);
    let inner = item.get("ir").and_then(scalar_static);
    star_shape_obj(cx, cy, outer, inner, points, rotation, sy == 1.0)
}
