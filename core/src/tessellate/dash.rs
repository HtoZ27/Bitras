//! Dash runs, trim/corner/discrete path transforms (split
//! from `tessellate.rs`, WP-19 pure move).

use super::*;

/// One maximal run of "on" distance along a stroked subpath.
///
/// Solid strokes produce a single run covering the whole subpath; dashed
/// strokes produce one run per visible dash. Interior points are the
/// original path vertices, so joins are emitted at corners. A single-point
/// run is a zero-length dash and renders through the same marker rule as a
/// zero-length subpath.
pub(super) struct DashRun {
    pub(super) points: Vec<(f32, f32)>,
    /// True when the run covers an entire closed subpath, painted as a
    /// ring (joins around, no end caps).
    pub(super) closed: bool,
}

pub(super) fn push_pt(run: &mut Vec<(f32, f32)>, p: (f32, f32)) {
    if run.last().copied().is_none_or(|last| !near(last, p)) {
        run.push(p);
    }
}

pub(super) fn flush_run(runs: &mut Vec<DashRun>, current: &mut Vec<(f32, f32)>) {
    if !current.is_empty() {
        runs.push(DashRun {
            points: std::mem::take(current),
            closed: false,
        });
    }
}

/// Split a subpath into its "on" dash runs, walking the dash pattern from
/// the start of the subpath (`DashPattern` semantics).
///
/// For closed subpaths the closing edge is walked too. A run whose paint
/// interval straddles the start vertex is merged across the boundary so a
/// closed path stroked with a dash pattern looks like one continuous
/// stroke broken into dashes; only when no paint straddles the vertex does
/// the start vertex behave like an end of the dash pattern. If the whole
/// loop is painted, the result is a single closed ring run.
pub(super) fn dash_runs(points: &[(f32, f32)], closed: bool, dash: &DashPattern) -> Vec<DashRun> {
    let mut walk: Vec<(f32, f32)> = points.to_vec();
    if closed && walk.len() >= 2 {
        let first = walk[0];
        if !near(first, *walk.last().expect("non-empty")) {
            walk.push(first);
        }
    }

    let segs = dash.segments();
    // Normalize the phase into a concrete segment index. `phase < period`,
    // so the loop settles on the right segment; the extra bound guards
    // degenerate float round-off.
    let mut idx = 0usize;
    let mut phase = dash.phase();
    let mut leading: Vec<DashRun> = Vec::new();
    for _ in 0..2 * segs.len() + 1 {
        if phase < segs[idx] {
            break;
        }
        if segs[idx] == 0.0 && idx.is_multiple_of(2) && !closed && phase == 0.0 {
            // A zero-length "on" segment that lands exactly at the path
            // start paints a marker dot (matches tiny-skia's open-contour
            // handling; closed contours skip their first interval).
            leading.push(DashRun {
                points: vec![walk[0]],
                closed: false,
            });
        }
        phase -= segs[idx];
        idx += 1;
        if idx == segs.len() {
            idx = 0;
        }
    }
    let start_on = idx.is_multiple_of(2);
    let mut on = start_on;
    let mut left = segs[idx] - phase;

    let mut runs: Vec<DashRun> = leading;
    let mut current: Vec<(f32, f32)> = Vec::new();
    if on {
        current.push(walk[0]);
    }

    // B7-dash-loop: bound total pattern steps per subpath so a
    // hostile tiny-segment pattern cannot hang the frame.
    const MAX_DASH_STEPS: usize = 4_000_000;
    let mut dash_steps = 0usize;
    let mut ended_painting = false;
    'dash_walk: for edge_idx in 0..walk.len().saturating_sub(1) {
        let a = walk[edge_idx];
        let b = walk[edge_idx + 1];
        let edge_len = (b.0 - a.0).hypot(b.1 - a.1);
        if edge_len <= 0.0 {
            continue;
        }
        let ux = (b.0 - a.0) / edge_len;
        let uy = (b.1 - a.1) / edge_len;
        let at = |d: f32| (a.0 + ux * d, a.1 + uy * d);

        let mut consumed = 0.0f32;
        while consumed < edge_len {
            dash_steps += 1;
            if dash_steps > MAX_DASH_STEPS {
                break 'dash_walk;
            }
            if left == 0.0 {
                // Zero-length pattern segment at the current position.
                let p = at(consumed);
                if on {
                    // Zero-length "on" segment: a marker dot.
                    runs.push(DashRun {
                        points: vec![p],
                        closed: false,
                    });
                }
                idx = (idx + 1) % segs.len();
                on = idx.is_multiple_of(2);
                left = segs[idx];
                if on && left > 0.0 {
                    push_pt(&mut current, p);
                }
                continue;
            }
            let take = left.min(edge_len - consumed);
            consumed += take;
            left -= take;
            if left == 0.0 {
                // B7-dash-merge: remember painting right up to this
                // edge's end before the state flip below.
                if edge_idx + 1 == walk.len().saturating_sub(1) && consumed >= edge_len {
                    ended_painting = on;
                }
                let p = at(consumed);
                if on {
                    // End of a painted dash.
                    push_pt(&mut current, p);
                    flush_run(&mut runs, &mut current);
                }
                idx = (idx + 1) % segs.len();
                on = idx.is_multiple_of(2);
                left = segs[idx];
                if on && left > 0.0 {
                    // Start of the next painted dash.
                    push_pt(&mut current, p);
                }
            }
        }
        if on && left > 0.0 {
            // Edge finished inside a painted dash: keep the vertex so joins
            // are emitted at path corners. `left == 0.0` means we stopped on
            // a zero-length segment, which paints nothing by itself.
            push_pt(&mut current, b);
        }
    }
    if on {
        flush_run(&mut runs, &mut current);
    }

    let end_on = on;
    if closed && start_on && (end_on || ended_painting) {
        if runs.len() == 1 && runs[0].points.len() >= 2 {
            // The whole loop is painted: one closed ring, no end caps.
            let run = &mut runs[0];
            let first = *run.points.first().expect("non-empty run");
            if near(first, *run.points.last().expect("non-empty run")) {
                run.points.pop();
            }
            run.closed = true;
        } else if runs.len() >= 2 {
            // The painted interval straddles the start vertex: merge the
            // trailing and leading runs into one run through the vertex.
            let first = runs.remove(0);
            let mut merged = runs.pop().expect("at least two runs");
            merged.points.extend(first.points.into_iter().skip(1));
            runs.push(merged);
        }
    }
    runs
}

/// Trim every subpath to the `[start, end]` fraction of its own
/// length (F-046, audit #17 subset: skia's Trim path effect).
///
/// Fractions are clamped to `[0, 1]` (non-finite `start` reads as 0,
/// non-finite `end` as 1); `end <= start` yields an empty path, and
/// the full range `[0, 1]` returns a clone of the original (curves
/// preserved). Otherwise the result is a flattened polyline -- curves
/// are flattened at tessellation step counts, so the output may
/// contain more line segments than the input had verbs. Closed
/// subpaths are cut open (the trimmed piece is an open subpath
/// unless the range covers the whole contour). Corner/discrete/sum/
/// compose path effects are not modeled (audit #17 remainder).
pub fn trim_path(path: &Path2D, start: f32, end: f32) -> Path2D {
    let start = if start.is_finite() {
        start.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let end = if end.is_finite() {
        end.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if end <= start {
        return Path2D::new();
    }
    if start <= 0.0 && end >= 1.0 {
        return path.clone();
    }
    let mut out = Path2D::new();
    for sub in flatten_subpaths(path) {
        let pts = &sub.points;
        if pts.len() < 2 {
            continue;
        }
        let seg_count = if sub.closed { pts.len() } else { pts.len() - 1 };
        // (cumulative length at vertex, point) along the walk; a
        // closed contour's last vertex is its first point again.
        let mut verts: Vec<(f32, (f32, f32))> = Vec::with_capacity(seg_count + 1);
        verts.push((0.0, pts[0]));
        let mut cum = 0.0f32;
        for i in 0..seg_count {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            cum += (b.0 - a.0).hypot(b.1 - a.1);
            verts.push((cum, b));
        }
        let total = cum;
        if total <= 0.0 || !total.is_finite() {
            continue;
        }
        let (d0, d1) = (start * total, end * total);
        let at = |d: f32| -> (f32, f32) {
            for w in verts.windows(2) {
                let (da, pa) = w[0];
                let (db, pb) = w[1];
                if d <= db {
                    let span = db - da;
                    if span <= 1e-12 {
                        return pb;
                    }
                    let t = (d - da) / span;
                    return (pa.0 + (pb.0 - pa.0) * t, pa.1 + (pb.1 - pa.1) * t);
                }
            }
            verts[verts.len() - 1].1
        };
        let p0 = at(d0);
        out.move_to(p0.0, p0.1);
        for &(d, pt) in &verts[1..verts.len() - 1] {
            if d > d0 + 1e-9 && d < d1 - 1e-9 {
                out.line_to(pt.0, pt.1);
            }
        }
        let p1 = at(d1);
        out.line_to(p1.0, p1.1);
    }
    out
}

impl Path2D {
    /// [`trim_path`] as a builder-style convenience (F-046).
    pub fn trimmed(&self, start: f32, end: f32) -> Path2D {
        trim_path(self, start, end)
    }
}

/// Round sharp corners with quadratic arcs (F-049, audit #17
/// subset: skia's Corner path effect).
///
/// Works on flattened subpaths (like [`trim_path`]): at every
/// interior vertex whose interior angle is sharper than
/// `threshold_deg`, the corner is cut back along both segments by
/// `radius / tan(theta / 2)` (clamped to half the shorter adjacent
/// segment) and replaced with a quadratic arc whose control point
/// is the original vertex. Smooth joints (flattened curves) have
/// angles near 180 degrees and pass through untouched at any sane
/// threshold. `radius <= 0` (or non-finite) returns a clone;
/// `threshold_deg <= 0` rounds nothing. Closed subpaths round every
/// vertex including the wrap-around corner.
pub fn corner_path(path: &Path2D, radius: f32, threshold_deg: f32) -> Path2D {
    if !radius.is_finite() || radius <= 0.0 {
        return path.clone();
    }
    let threshold = if threshold_deg.is_finite() {
        threshold_deg.to_radians()
    } else {
        0.0
    };
    if threshold <= 0.0 {
        return path.clone();
    }

    // Cut-back point pair for vertex `v` between neighbors `prev`
    // and `next`: Some((in_cut, out_cut)) when the corner rounds.
    fn cuts(
        prev: (f32, f32),
        v: (f32, f32),
        next: (f32, f32),
        radius: f32,
        threshold: f32,
    ) -> Option<((f32, f32), (f32, f32))> {
        let to_prev = (prev.0 - v.0, prev.1 - v.1);
        let to_next = (next.0 - v.0, next.1 - v.1);
        let len_in = to_prev.0.hypot(to_prev.1);
        let len_out = to_next.0.hypot(to_next.1);
        if len_in <= 1e-9 || len_out <= 1e-9 {
            return None;
        }
        let cos =
            ((to_prev.0 * to_next.0 + to_prev.1 * to_next.1) / (len_in * len_out)).clamp(-1.0, 1.0);
        let theta = cos.acos();
        if theta >= threshold {
            return None;
        }
        let half_tan = (theta * 0.5).tan();
        if half_tan <= 1e-9 {
            return None;
        }
        let mut d = radius / half_tan;
        d = d.min(0.5 * len_in).min(0.5 * len_out);
        if d <= 1e-9 {
            return None;
        }
        let in_cut = (v.0 + to_prev.0 / len_in * d, v.1 + to_prev.1 / len_in * d);
        let out_cut = (v.0 + to_next.0 / len_out * d, v.1 + to_next.1 / len_out * d);
        Some((in_cut, out_cut))
    }

    let mut out = Path2D::new();
    for sub in flatten_subpaths(path) {
        let mut pts = sub.points;
        pts.dedup_by(|a, b| near(*a, *b));
        if sub.closed && pts.len() > 1 && near(pts[0], pts[pts.len() - 1]) {
            pts.pop();
        }
        if pts.len() < 2 {
            // Single points carry no corners; emit as-is.
            if let Some(&(x, y)) = pts.first() {
                out.move_to(x, y);
            }
            continue;
        }
        if sub.closed {
            // Every vertex is a potential corner; start at vertex 0's
            // out-cut (or the vertex itself when it stays sharp) and
            // walk the ring, closing back to the start.
            let n = pts.len();
            let first_cut = cuts(pts[n - 1], pts[0], pts[1], radius, threshold);
            let start_pt = first_cut.map(|(_, o)| o).unwrap_or(pts[0]);
            out.move_to(start_pt.0, start_pt.1);
            for i in 1..n {
                let prev = pts[i - 1];
                let v = pts[i];
                let next = pts[(i + 1) % n];
                match cuts(prev, v, next, radius, threshold) {
                    Some((in_cut, out_cut)) => {
                        out.line_to(in_cut.0, in_cut.1);
                        out.quad_to(v.0, v.1, out_cut.0, out_cut.1);
                    }
                    None => {
                        out.line_to(v.0, v.1);
                    }
                }
            }
            // Vertex 0's in-cut (or the vertex) closes the ring.
            match first_cut {
                Some((in_cut, _)) => {
                    out.line_to(in_cut.0, in_cut.1);
                    out.quad_to(pts[0].0, pts[0].1, start_pt.0, start_pt.1);
                }
                None => {
                    out.line_to(pts[0].0, pts[0].1);
                }
            }
            out.close();
        } else {
            out.move_to(pts[0].0, pts[0].1);
            let n = pts.len();
            for i in 1..n - 1 {
                let prev = pts[i - 1];
                let v = pts[i];
                let next = pts[i + 1];
                match cuts(prev, v, next, radius, threshold) {
                    Some((in_cut, out_cut)) => {
                        out.line_to(in_cut.0, in_cut.1);
                        out.quad_to(v.0, v.1, out_cut.0, out_cut.1);
                    }
                    None => {
                        out.line_to(v.0, v.1);
                    }
                }
            }
            let last = pts[n - 1];
            out.line_to(last.0, last.1);
        }
    }
    out
}

impl Path2D {
    /// [`corner_path`] as a builder-style convenience (F-049).
    pub fn corner_rounded(&self, radius: f32, threshold_deg: f32) -> Path2D {
        corner_path(self, radius, threshold_deg)
    }
}

/// Displace resampled points perpendicular to the path by a seeded
/// pseudo-random amount (F-050, audit #17 remainder: skia's Discrete
/// path effect).
///
/// Each flattened subpath is resampled every `segment_length` pixels
/// (closed loops distribute evenly: `floor(L / segment_length)`
/// steps of `L / n`); every interior resampled point is displaced
/// along its local normal by `(hash(seed, index) * 2 - 1) *
/// deviation`. Open-subpath endpoints stay anchored; closed loops
/// displace every point. Non-positive/non-finite `segment_length`
/// or `deviation` returns a clone. Output is a flattened polyline.
///
/// Composition needs no helper: effects apply sequentially
/// (`path.corner_rounded(..).trimmed(..)`), and [`sum_paths`]
/// concatenates independently-effected copies (skia Sum).
pub fn discrete_path(path: &Path2D, segment_length: f32, deviation: f32, seed: u32) -> Path2D {
    if !segment_length.is_finite()
        || segment_length <= 0.0
        || !deviation.is_finite()
        || deviation <= 0.0
    {
        return path.clone();
    }
    fn hash01(seed: u32, index: u32) -> f32 {
        // splitmix32 finalizer (deterministic across runs/platforms).
        let mut z = seed.wrapping_add(index.wrapping_mul(0x9E37_79B9));
        z = (z ^ (z >> 16)).wrapping_mul(0x85EB_CA6B);
        z = (z ^ (z >> 13)).wrapping_mul(0xC2B2_AE35);
        z ^= z >> 16;
        (z >> 8) as f32 / 16_777_216.0
    }
    fn point_at(verts: &[(f32, (f32, f32))], d: f32) -> (f32, f32) {
        for w in verts.windows(2) {
            let (da, pa) = w[0];
            let (db, pb) = w[1];
            if d <= db {
                let span = db - da;
                if span <= 1e-12 {
                    return pb;
                }
                let t = (d - da) / span;
                return (pa.0 + (pb.0 - pa.0) * t, pa.1 + (pb.1 - pa.1) * t);
            }
        }
        verts[verts.len() - 1].1
    }

    let mut out = Path2D::new();
    let mut index: u32 = 0;
    for sub in flatten_subpaths(path) {
        let pts = &sub.points;
        if pts.len() < 2 {
            continue;
        }
        let seg_count = if sub.closed { pts.len() } else { pts.len() - 1 };
        let mut verts: Vec<(f32, (f32, f32))> = Vec::with_capacity(seg_count + 1);
        verts.push((0.0, pts[0]));
        let mut cum = 0.0f32;
        for i in 0..seg_count {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            cum += (b.0 - a.0).hypot(b.1 - a.1);
            verts.push((cum, b));
        }
        let total = cum;
        if total <= 0.0 || !total.is_finite() {
            continue;
        }
        // Bound the resample count: a huge finite path with a tiny finite
        // segment_length makes total/segment_length overflow or explode the
        // allocation. Past the cap we redistribute points evenly over the
        // whole contour instead of aborting.
        const MAX_DISCRETE_POINTS: usize = 1_000_000;
        let ratio = total / segment_length;
        let (mono, step, count) = if sub.closed {
            if ratio.is_finite() && ratio <= MAX_DISCRETE_POINTS as f32 {
                let n = (ratio.floor() as usize).clamp(1, MAX_DISCRETE_POINTS);
                (true, total / n as f32, n)
            } else {
                (
                    true,
                    total / MAX_DISCRETE_POINTS as f32,
                    MAX_DISCRETE_POINTS,
                )
            }
        } else if ratio.is_finite() && ratio <= MAX_DISCRETE_POINTS as f32 {
            (
                false,
                segment_length,
                (ratio.ceil() as usize).min(MAX_DISCRETE_POINTS),
            )
        } else {
            (
                false,
                total / MAX_DISCRETE_POINTS as f32,
                MAX_DISCRETE_POINTS,
            )
        };
        let mut displaced: Vec<(f32, f32)> = Vec::with_capacity(count + 1);
        for k in 0..count {
            let d = k as f32 * step;
            let p = point_at(&verts, d);
            let anchored = !mono && (k == 0 || d >= total);
            if anchored {
                displaced.push(p);
            } else {
                let q = point_at(&verts, (d + 0.01 * step).min(total));
                let (tx, ty) = (q.0 - p.0, q.1 - p.1);
                let len = tx.hypot(ty);
                let (nx, ny) = if len > 1e-12 {
                    (-ty / len, tx / len)
                } else {
                    (0.0, 0.0)
                };
                let amt = (hash01(seed, index) * 2.0 - 1.0) * deviation;
                index = index.wrapping_add(1);
                displaced.push((p.0 + nx * amt, p.1 + ny * amt));
            }
        }
        if !mono {
            displaced.push(point_at(&verts, total));
        }
        let Some(&(x0, y0)) = displaced.first() else {
            continue;
        };
        out.move_to(x0, y0);
        for &(x, y) in &displaced[1..] {
            out.line_to(x, y);
        }
        if sub.closed {
            out.close();
        }
    }
    out
}

/// Concatenate independently-effected path copies into one path
/// (F-050: skia's Sum path effect at the geometry level -- strokes/
/// fills of the result draw every copy).
pub fn sum_paths(paths: &[Path2D]) -> Path2D {
    let mut out = Path2D::new();
    for p in paths {
        out.commands.extend(p.commands.iter().copied());
    }
    out
}

impl Path2D {
    /// [`discrete_path`] as a builder-style convenience (F-050).
    pub fn discretized(&self, segment_length: f32, deviation: f32, seed: u32) -> Path2D {
        discrete_path(self, segment_length, deviation, seed)
    }
}
