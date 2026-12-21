use super::*;

fn candle_wall(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let (theta_front, span_raw) = tangent_span(camera, CANDLE_R * 1.08);
    let span = (span_raw + 0.05).min(std::f32::consts::PI * 0.5);
    let y_mid = (CANDLE_BASE + CANDLE_TOP) * 0.5;
    let range = CANDLE_TOP - CANDLE_BASE;
    let (x_min, x_max, stops) =
        wall_gradient(camera, painter, theta_front, span, y_mid, 0.004, 0.0);
    let silhouette = candle_silhouette(camera, painter);
    let mid_center = painter.project(camera, Vec3::new(0.0, y_mid, 0.0));
    scene.add(fill_node(
        silhouette.clone(),
        linear((x_min, mid_center.1), (x_max, mid_center.1), stops),
    ));

    let top_center = painter.project(camera, Vec3::new(0.0, CANDLE_TOP, 0.0));
    let base_center = painter.project(camera, Vec3::new(0.0, CANDLE_BASE, 0.0));
    scene.add(fill_node(
        silhouette.clone(),
        linear(top_center, base_center, wall_shade_stops()),
    ));

    for side in [-1.0f32, 1.0] {
        let off = side * (span - 0.040);
        let col = if side < 0.0 {
            (1.0, 0.86, 0.68)
        } else {
            (0.72, 0.70, 0.92)
        };
        let a_top = if side < 0.0 { 0.10 } else { 0.07 };
        let y_top = candle_top_y(theta_front + off, camera) - 0.08;
        let y_bot = CANDLE_BASE + 0.06 * range;
        let strip = surface_strip(camera, painter, theta_front, off, 0.022, y_top, y_bot);
        let g_top = painter.project(camera, surface_point(camera, theta_front + off, y_top));
        let g_bot = painter.project(camera, surface_point(camera, theta_front + off, y_bot));
        scene.add(fill_node(
            strip,
            linear(
                g_top,
                g_bot,
                vec![
                    stop(0.0, col, a_top),
                    stop(0.55, col, a_top * 0.45),
                    stop(1.0, col, 0.0),
                ],
            ),
        ));
    }
}

pub(super) fn candle_body(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    candle_wall(camera, painter, scene);
}

pub(super) fn candle_foot(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let (theta_front, span_raw) = tangent_span(camera, CANDLE_R * 1.12);
    let span = (span_raw + 0.02).min(std::f32::consts::PI * 0.5);
    let steps = 60;
    let a0 = -span * 0.92;
    let a1 = span * 0.40;
    let y = CANDLE_BASE + 0.022;
    let mut pts: Vec<(f32, f32)> = Vec::new();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = theta_front + a0 + (a1 - a0) * t;
        pts.push(painter.project(camera, surface_point(camera, a, y)));
    }
    let widths: Vec<f32> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            painter.w(8.0) * (0.22 + 0.78 * (std::f32::consts::PI * t).sin().powf(0.8))
        })
        .collect();
    let band = tapered_ribbon(&pts, &widths);
    let hl = pts[0];
    let hr = pts[steps];
    scene.add(fill_node(
        band,
        linear(
            hl,
            hr,
            vec![
                stop(0.0, (1.0, 0.90, 0.72), 0.0),
                stop(0.28, (1.0, 0.94, 0.80), 0.20),
                stop(0.68, (1.0, 0.92, 0.74), 0.10),
                stop(1.0, (1.0, 0.88, 0.68), 0.0),
            ],
        ),
    ));
}

pub(super) fn candle_rim(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let (theta_front, span_raw) = tangent_span(camera, CANDLE_R * 1.12);
    let span = (span_raw + 0.05).min(std::f32::consts::PI * 0.5);
    let wave = |a: f32| 1.0 + 0.008 * (3.0 * a + 0.4).sin() + 0.005 * (2.0 * a + 1.0).cos();
    let y_inner = CANDLE_TOP - 0.002;
    let inner_r = |a: f32| CANDLE_R * 0.885 * wave(a);

    let samples = 72;
    let mut samples_xy: Vec<(f32, (f32, f32, f32))> = Vec::with_capacity(samples + 1);
    for i in 0..=samples {
        let a = theta_front - span + 2.0 * span * i as f32 / samples as f32;
        let y_out = candle_top_y(a, camera);
        let r_out = candle_radius(a, y_out, camera);
        let r_in = inner_r(a);
        let p_in = painter.project(camera, Vec3::new(r_in * a.cos(), y_inner, r_in * a.sin()));
        let p_out = painter.project(
            camera,
            Vec3::new(
                r_out * 1.006 * a.cos(),
                y_out - 0.004,
                r_out * 1.006 * a.sin(),
            ),
        );
        let radial = Vec3::new(a.cos(), 0.0, a.sin());
        let normal = Vec3::new(radial.x * 0.42, 0.91, radial.z * 0.42).normalize();
        let pos = Vec3::new(
            r_out * 0.93 * a.cos(),
            y_out - 0.004,
            r_out * 0.93 * a.sin(),
        );
        let mut col = wax_lit(normal, pos, camera);
        col = mix_rgb(col, (1.0, 0.90, 0.72), 0.10);
        samples_xy.push((0.5 * (p_in.0 + p_out.0), col));
    }

    let ring_count = 144;
    let mut outline = Vec::with_capacity(ring_count);
    for i in 0..ring_count {
        let a = i as f32 / ring_count as f32 * std::f32::consts::TAU;
        let y_out = candle_top_y(a, camera);
        let r_out = candle_radius(a, y_out, camera) * 1.006;
        outline.push(painter.project(
            camera,
            Vec3::new(r_out * a.cos(), y_out - 0.004, r_out * a.sin()),
        ));
    }
    let outline_path = poly_path(&outline);
    let x_min = outline.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let x_max = outline
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max);
    samples_xy.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut stops: Vec<GradientStop> = Vec::new();
    let mut last_u = -1.0f32;
    for (sx, c) in &samples_xy {
        let u = clamp01((*sx - x_min) / (x_max - x_min).max(1e-4));
        if u - last_u > 0.008 {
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
    let y_avg = outline.iter().map(|p| p.1).sum::<f32>() / outline.len() as f32;
    scene.add(fill_node(
        outline_path.clone(),
        linear((x_min, y_avg), (x_max, y_avg), stops),
    ));

    let top_c = painter.project(camera, Vec3::new(0.0, CANDLE_TOP, 0.0));
    let front_y = candle_top_y(theta_front, camera);
    let front_r = candle_radius(theta_front, front_y, camera);
    let front_pt = painter.project(
        camera,
        Vec3::new(
            front_r * theta_front.cos(),
            front_y,
            front_r * theta_front.sin(),
        ),
    );
    scene.add(fill_node(
        outline_path.clone(),
        linear(
            top_c,
            front_pt,
            vec![
                stop(0.0, (1.0, 0.76, 0.46), 0.14),
                stop(0.42, (1.0, 0.72, 0.42), 0.05),
                stop(1.0, (1.0, 0.68, 0.36), 0.01),
            ],
        ),
    ));

    let hl_steps = 44;
    let mut pts: Vec<(f32, f32)> = Vec::new();
    for i in 0..=hl_steps {
        let t = i as f32 / hl_steps as f32;
        let a = theta_front - 1.20 + 1.75 * t;
        let y_out = candle_top_y(a, camera);
        let r_out = candle_radius(a, y_out, camera);
        let r_in = inner_r(a);
        let rr = r_in + (r_out - r_in) * 0.64;
        let yy = y_inner + (y_out - y_inner) * 0.64 + 0.001;
        pts.push(painter.project(camera, Vec3::new(rr * a.cos(), yy, rr * a.sin())));
    }
    let widths: Vec<f32> = (0..=hl_steps)
        .map(|i| {
            let t = i as f32 / hl_steps as f32;
            let w = (std::f32::consts::PI * t).sin().powf(0.75);
            painter.w(5.2) * (0.20 + 0.80 * w)
        })
        .collect();
    let band = tapered_ribbon(&pts, &widths);
    let hl = pts[0];
    let hr = pts[hl_steps];
    scene.add(fill_node(
        band,
        linear(
            hl,
            hr,
            vec![
                stop(0.0, (1.0, 0.95, 0.84), 0.0),
                stop(0.26, (1.0, 0.97, 0.88), 0.22),
                stop(0.66, (1.0, 0.94, 0.80), 0.09),
                stop(1.0, (1.0, 0.92, 0.76), 0.0),
            ],
        ),
    ));
}

pub(super) fn candle_top(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let top_m = camera.plane_matrix(painter, CANDLE_TOP, PLANE_SCALE);
    let r_local = CANDLE_R * PLANE_SCALE;
    let (theta_front, _) = tangent_span(camera, CANDLE_R);
    let front = (theta_front.cos(), theta_front.sin());
    let tangent = (-front.1, front.0);
    let wave = |a: f32| 1.0 + 0.008 * (3.0 * a + 0.4).sin() + 0.005 * (2.0 * a + 1.0).cos();

    let mut disc_pts: Vec<(f32, f32)> = Vec::new();
    for i in 0..120 {
        let a = i as f32 / 120.0 * std::f32::consts::TAU;
        let rr = r_local * 0.925 * wave(a);
        disc_pts.push((rr * a.cos(), rr * a.sin()));
    }
    let top_disc = poly_path(&disc_pts);
    scene.add(transformed_fill(
        top_disc.clone(),
        radial(
            (0.0, 0.0),
            r_local * 0.94,
            vec![
                stop(0.0, (1.0, 0.92, 0.72), 1.0),
                stop(0.18, (0.99, 0.90, 0.70), 1.0),
                stop(0.42, (0.96, 0.87, 0.69), 1.0),
                stop(0.68, (0.93, 0.84, 0.67), 1.0),
                stop(0.88, (0.94, 0.85, 0.68), 1.0),
                stop(1.0, (0.96, 0.88, 0.72), 1.0),
            ],
        ),
        top_m,
    ));

    let pool_r = r_local * 0.47;
    let mut pool_pts: Vec<(f32, f32)> = Vec::new();
    for i in 0..72 {
        let a = i as f32 / 72.0 * std::f32::consts::TAU;
        let rr = pool_r * (1.0 + 0.055 * (3.0 * a + 2.4).sin() + 0.035 * (5.0 * a + 0.7).sin());
        pool_pts.push((rr * a.cos(), rr * a.sin()));
    }
    let pool = poly_path(&pool_pts);
    scene.add(transformed_fill(
        pool.clone(),
        radial(
            (0.0, 0.0),
            pool_r * 1.22,
            vec![
                stop(0.0, (1.0, 0.84, 0.54), 0.94),
                stop(0.32, (1.0, 0.73, 0.38), 0.84),
                stop(0.62, (0.92, 0.60, 0.32), 0.62),
                stop(0.86, (0.87, 0.65, 0.42), 0.24),
                stop(1.0, (0.85, 0.68, 0.48), 0.0),
            ],
        ),
        top_m,
    ));
    scene.add(transformed_stroke(
        arc_local(pool_r * 1.01, theta_front - 0.95, theta_front + 0.72),
        rgba((1.0, 0.91, 0.70), 0.20),
        1.6,
        top_m,
    ));
    scene.add(transformed_stroke(
        arc_local(pool_r * 1.05, theta_front + 1.15, theta_front + 2.15),
        rgba((0.52, 0.33, 0.18), 0.14),
        1.8,
        top_m,
    ));

    let refl_center = (front.0 * r_local * 0.17, front.1 * r_local * 0.17);
    let refl_pts: Vec<(f32, f32)> = (0..36)
        .map(|i| {
            let a = i as f32 / 36.0 * std::f32::consts::TAU;
            (
                refl_center.0
                    + tangent.0 * r_local * 0.115 * a.cos()
                    + front.0 * r_local * 0.24 * a.sin(),
                refl_center.1
                    + tangent.1 * r_local * 0.115 * a.cos()
                    + front.1 * r_local * 0.24 * a.sin(),
            )
        })
        .collect();
    scene.add(transformed_fill(
        poly_path(&refl_pts),
        radial(
            refl_center,
            r_local * 0.24,
            vec![
                stop(0.0, (1.0, 0.98, 0.86), 0.40),
                stop(0.45, (1.0, 0.84, 0.50), 0.18),
                stop(1.0, (1.0, 0.68, 0.28), 0.0),
            ],
        ),
        top_m,
    ));

    let spark_center = (front.0 * r_local * 0.27, front.1 * r_local * 0.27);
    scene.add(transformed_fill(
        blob_local(
            spark_center.0,
            spark_center.1,
            r_local * 0.040,
            r_local * 0.070,
            0.12,
            0.5,
        ),
        radial(
            spark_center,
            r_local * 0.080,
            vec![
                stop(0.0, (1.0, 1.0, 0.94), 0.32),
                stop(1.0, (1.0, 0.82, 0.44), 0.0),
            ],
        ),
        top_m,
    ));

    let mut hole = Path2D::new();
    hole.ellipse(0.0, 0.0, r_local * 0.075, r_local * 0.056);
    scene.add(transformed_fill(
        hole,
        Fill::Color(rgba((0.18, 0.10, 0.055), 1.0)),
        top_m,
    ));
    let mut char_ring = Path2D::new();
    char_ring.ellipse(0.0, 0.0, r_local * 0.095, r_local * 0.073);
    scene.add(transformed_stroke(
        char_ring,
        rgba((0.40, 0.23, 0.12), 0.38),
        1.3,
        top_m,
    ));

    for (off, span_l, alpha, width) in [
        (-0.52f32, 1.15f32, 0.20f32, 2.0f32),
        (2.15, 0.85, 0.11, 1.6),
    ] {
        let mut arc = Path2D::new();
        let steps = 32;
        for i in 0..=steps {
            let a = theta_front + off - span_l * 0.5 + span_l * i as f32 / steps as f32;
            let rr = r_local * 0.885 * wave(a);
            let px = rr * a.cos();
            let py = rr * a.sin();
            if i == 0 {
                arc.move_to(px, py);
            } else {
                arc.line_to(px, py);
            }
        }
        scene.add(transformed_stroke(
            arc,
            rgba((1.0, 0.95, 0.84), alpha),
            width,
            top_m,
        ));
    }

    let wick_uv = painter.project(camera, Vec3::new(0.0, CANDLE_TOP, 0.0));
    let mut glow = Path2D::new();
    glow.ellipse(wick_uv.0, wick_uv.1, painter.w(98.0), painter.w(44.0));
    scene.add(fill_node(
        glow,
        radial(
            wick_uv,
            painter.w(98.0),
            vec![
                stop(0.0, (1.0, 0.74, 0.34), 0.30),
                stop(0.45, (1.0, 0.56, 0.20), 0.12),
                stop(1.0, (1.0, 0.42, 0.12), 0.0),
            ],
        ),
    ));
}

struct Drip {
    theta: f32,
    length: f32,
    stem_w: f32,
    bulb_w: f32,
    phase: f32,
}

struct DripDraw {
    outline: Vec<(f32, f32)>,
    grad_pts: [(f32, f32); 2],
    highlight: Vec<(f32, f32)>,
    hl_top: (f32, f32),
    hl_bot: (f32, f32),
    edge_dark: Vec<(f32, f32)>,
    bulb_pt: (f32, f32),
    bulb_rx: f32,
    left_col: (f32, f32, f32),
    right_col: (f32, f32, f32),
    center_col: (f32, f32, f32),
}

fn drip_draw(camera: &Camera, painter: &Painter, drip: &Drip) -> DripDraw {
    let y_top = candle_top_y(drip.theta, camera) - 0.001;
    let cap_ry = drip.bulb_w * CANDLE_R * 0.92;
    let y_bulb = y_top - drip.length + cap_ry;
    let body_samples = 34;
    let root_blend = |y: f32| -> f32 {
        let s_ = clamp01((y_top - y) / drip.length.max(0.01));
        0.004 * (1.0 - smoothstep(0.0, 0.14, s_)) + 0.0020
    };
    let sample_3d = |theta: f32, y: f32| {
        let base_r = candle_radius(theta, y, camera);
        let r = base_r + root_blend(y);
        Vec3::new(r * theta.cos(), y, r * theta.sin())
    };
    let theta_at = |s_: f32| {
        drip.theta
            + 0.022 * (s_ * 3.8 + drip.phase).sin() * s_
            + 0.006 * (s_ * 7.0 + drip.phase * 1.3).sin() * s_
    };
    let width_at = |s_: f32| {
        let base = (drip.stem_w + (drip.bulb_w - drip.stem_w) * smoothstep(0.50, 0.96, s_))
            * (1.0 - 0.07 * (s_ * std::f32::consts::PI).sin());
        let root = drip.stem_w
            * (0.20
                + 0.65 * smoothstep(0.0, 0.045, s_) * (1.0 - smoothstep(0.07, 0.26, s_)).powf(1.2));
        base + root
    };
    let mut left3d = Vec::new();
    let mut right3d = Vec::new();
    let mut centers: Vec<(f32, f32, f32)> = Vec::new();
    for k in 0..=body_samples {
        let s_ = k as f32 / body_samples as f32;
        let y = y_top + (y_bulb - y_top) * s_;
        let tc = theta_at(s_);
        let w = width_at(s_);
        left3d.push(sample_3d(tc - w, y));
        right3d.push(sample_3d(tc + w, y));
        centers.push((tc, w, y));
    }
    let tc_end = theta_at(1.0);
    let cap_samples = 18;
    let mut cap3d = Vec::new();
    for k in 1..cap_samples {
        let phi = std::f32::consts::PI * (1.0 - k as f32 / cap_samples as f32);
        let theta = tc_end + drip.bulb_w * phi.cos();
        let y = y_bulb - cap_ry * phi.sin();
        cap3d.push(sample_3d(theta, y));
    }
    let mut poly3d: Vec<Vec3> = Vec::new();
    poly3d.extend(left3d.iter().copied());
    poly3d.extend(cap3d.iter().copied());
    poly3d.extend(right3d.iter().rev().copied());
    let outline: Vec<(f32, f32)> = poly3d
        .iter()
        .map(|&pt| painter.project(camera, pt))
        .collect();

    let mid_y = (y_top + y_bulb) * 0.5;
    let y_sample = (CANDLE_BASE + CANDLE_TOP) * 0.5;
    let eval_col = |ang: f32, y: f32| -> (f32, f32, f32) {
        let radial = Vec3::new(ang.cos(), 0.0, ang.sin());
        wax_lit(radial, surface_point(camera, ang, y), camera)
    };
    let tc_mid = theta_at(0.5);
    let ang_l = tc_mid - drip.bulb_w * 0.92;
    let ang_r = tc_mid + drip.bulb_w * 0.92;
    let pl = painter.project(camera, sample_3d(ang_l, mid_y));
    let pr = painter.project(camera, sample_3d(ang_r, mid_y));
    let c_neg = eval_col(ang_l, y_sample);
    let c_pos = eval_col(ang_r, y_sample);
    let (grad_left, grad_right, left_col, right_col) = if pl.0 <= pr.0 {
        (pl, pr, c_neg, c_pos)
    } else {
        (pr, pl, c_pos, c_neg)
    };
    let center_col = eval_col(tc_mid, y_sample);
    let lum = |c: (f32, f32, f32)| c.0 * 0.2126 + c.1 * 0.7152 + c.2 * 0.0722;
    let left_brighter = lum(left_col) >= lum(right_col);
    let theta_left_sign = if pl.0 <= pr.0 { -1.0f32 } else { 1.0 };
    let hl_off_sign = if left_brighter {
        theta_left_sign
    } else {
        -theta_left_sign
    };
    let dark_sign = -hl_off_sign;

    let mut hl_a: Vec<(f32, f32)> = Vec::new();
    let mut hl_b: Vec<(f32, f32)> = Vec::new();
    for &(tc, w, y) in &centers {
        let off = hl_off_sign * w * 0.28;
        hl_a.push(painter.project(camera, sample_3d(tc + off - w * 0.20, y)));
        hl_b.push(painter.project(camera, sample_3d(tc + off + w * 0.20, y)));
    }
    let mut highlight = hl_a.clone();
    highlight.extend(hl_b.iter().rev().copied());

    let mut ed_a: Vec<(f32, f32)> = Vec::new();
    let mut ed_b: Vec<(f32, f32)> = Vec::new();
    for &(tc, w, y) in &centers {
        ed_a.push(painter.project(camera, sample_3d(tc + dark_sign * w * 1.0, y)));
        ed_b.push(painter.project(camera, sample_3d(tc + dark_sign * w * 0.84, y)));
    }
    let mut edge_dark = ed_a;
    edge_dark.extend(ed_b.iter().rev().copied());

    let bulb_pt = painter.project(camera, sample_3d(tc_end, y_bulb));
    let bulb_l = painter.project(camera, sample_3d(tc_end - drip.bulb_w, y_bulb));
    let bulb_r = painter.project(camera, sample_3d(tc_end + drip.bulb_w, y_bulb));
    let bulb_rx = ((bulb_r.0 - bulb_l.0).abs() * 0.5).max(painter.w(2.0));
    let hl_top = painter.project(
        camera,
        sample_3d(
            theta_at(0.0) + hl_off_sign * width_at(0.0) * 0.28,
            y_top - 0.05,
        ),
    );
    let hl_bot = bulb_pt;
    DripDraw {
        outline,
        grad_pts: [grad_left, grad_right],
        highlight,
        hl_top,
        hl_bot,
        edge_dark,
        bulb_pt,
        bulb_rx,
        left_col,
        right_col,
        center_col,
    }
}

pub(super) fn drips(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let theta_front = camera.eye.z.atan2(camera.eye.x);
    let mut items: Vec<Drip> = DRIPS
        .iter()
        .map(|&(off, length, stem_w, bulb_w, phase)| Drip {
            theta: theta_front + off,
            length,
            stem_w,
            bulb_w,
            phase,
        })
        .collect();
    items.sort_by(|a, b| {
        (CANDLE_R * a.theta.sin())
            .partial_cmp(&(CANDLE_R * b.theta.sin()))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let lum = |c: (f32, f32, f32)| c.0 * 0.2126 + c.1 * 0.7152 + c.2 * 0.0722;
    let top_center = painter.project(camera, Vec3::new(0.0, CANDLE_TOP, 0.0));
    let base_center = painter.project(camera, Vec3::new(0.0, CANDLE_BASE, 0.0));
    for drip in &items {
        let draw = drip_draw(camera, painter, drip);
        let lift = mix_rgb(draw.center_col, (1.0, 0.95, 0.86), 0.12);
        let (bright, dark) = if lum(draw.left_col) >= lum(draw.right_col) {
            (draw.left_col, draw.right_col)
        } else {
            (draw.right_col, draw.left_col)
        };
        let edge_a = mix_rgb(bright, lift, 0.08);
        let edge_b = mix_rgb(dark, lift, 0.05);

        let centroid = (
            draw.outline.iter().map(|pt| pt.0).sum::<f32>() / draw.outline.len() as f32,
            draw.outline.iter().map(|pt| pt.1).sum::<f32>() / draw.outline.len() as f32,
        );
        let soft: Vec<(f32, f32)> = draw
            .outline
            .iter()
            .map(|&(x, y)| {
                (
                    centroid.0 + (x - centroid.0) * 1.028 + painter.w(2.0),
                    centroid.1 + (y - centroid.1) * 1.016 + painter.w(1.4),
                )
            })
            .collect();
        scene.add(fill_node(
            poly_path(&soft),
            Fill::Color(rgba((0.10, 0.05, 0.035), 0.032)),
        ));

        let stops = vec![
            stop(0.0, draw.left_col, 0.995),
            stop(0.20, edge_a, 0.99),
            stop(0.48, mix_rgb(lift, draw.center_col, 0.55), 0.99),
            stop(0.76, edge_b, 0.99),
            stop(1.0, draw.right_col, 0.995),
        ];
        scene.add(fill_node(
            poly_path(&draw.outline),
            linear(draw.grad_pts[0], draw.grad_pts[1], stops),
        ));
        scene.add(fill_node(
            poly_path(&draw.outline),
            linear(top_center, base_center, wall_shade_stops()),
        ));
        scene.add(fill_node(
            poly_path(&draw.edge_dark),
            Fill::Color(rgba((0.30, 0.16, 0.09), 0.04)),
        ));
        scene.add(fill_node(
            poly_path(&draw.highlight),
            linear(
                draw.hl_top,
                draw.hl_bot,
                vec![
                    stop(0.0, (1.0, 0.97, 0.91), 0.15),
                    stop(0.58, (1.0, 0.95, 0.87), 0.07),
                    stop(1.0, (1.0, 0.94, 0.84), 0.02),
                ],
            ),
        ));
        let bulb_shade_c = (draw.bulb_pt.0, draw.bulb_pt.1 + draw.bulb_rx * 0.45);
        scene.add(fill_node(
            screen_ellipse(bulb_shade_c, draw.bulb_rx * 0.66, draw.bulb_rx * 0.34),
            radial(
                bulb_shade_c,
                draw.bulb_rx * 0.85,
                vec![
                    stop(0.0, (0.26, 0.14, 0.08), 0.12),
                    stop(1.0, (0.26, 0.14, 0.08), 0.0),
                ],
            ),
        ));
        scene.add(fill_node(
            screen_ellipse(draw.bulb_pt, draw.bulb_rx * 0.40, draw.bulb_rx * 0.54),
            radial(
                draw.bulb_pt,
                draw.bulb_rx * 0.78,
                vec![
                    stop(0.0, (1.0, 0.97, 0.90), 0.21),
                    stop(0.55, (1.0, 0.93, 0.82), 0.08),
                    stop(1.0, (1.0, 0.93, 0.82), 0.0),
                ],
            ),
        ));
        let caustic_c = (draw.bulb_pt.0, draw.bulb_pt.1 + draw.bulb_rx * 0.58);
        scene.add(fill_node(
            screen_ellipse(caustic_c, draw.bulb_rx * 0.28, draw.bulb_rx * 0.11),
            radial(
                caustic_c,
                draw.bulb_rx * 0.40,
                vec![
                    stop(0.0, (1.0, 0.84, 0.58), 0.16),
                    stop(1.0, (1.0, 0.8, 0.5), 0.0),
                ],
            ),
        ));
    }
}

pub(super) fn wick(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let pts3d = [
        Vec3::new(0.0, CANDLE_TOP + 0.002, 0.0),
        Vec3::new(0.004, CANDLE_TOP + 0.030, 0.004),
        Vec3::new(0.010, CANDLE_TOP + 0.058, 0.008),
        Vec3::new(0.016, CANDLE_TOP + 0.082, 0.010),
        Vec3::new(0.013, WICK_TIP, 0.006),
    ];
    let center: Vec<(f32, f32)> = pts3d
        .iter()
        .map(|&pt| painter.project(camera, pt))
        .collect();
    let widths = [
        painter.w(5.2),
        painter.w(4.6),
        painter.w(3.8),
        painter.w(3.0),
        painter.w(2.2),
    ];
    let ribbon = tapered_ribbon(&center, &widths);
    scene.add(fill_node(
        ribbon,
        linear(
            center[0],
            center[4],
            vec![
                stop(0.0, (0.23, 0.14, 0.09), 1.0),
                stop(0.55, (0.12, 0.07, 0.05), 1.0),
                stop(0.85, (0.10, 0.06, 0.045), 1.0),
                stop(1.0, (0.38, 0.13, 0.05), 1.0),
            ],
        ),
    ));
    let mut hilite = Path2D::new();
    for (i, &pt) in center.iter().enumerate() {
        let x = pt.0 - widths[i] * 0.30;
        let y = pt.1 - painter.w(0.8);
        if i == 0 {
            hilite.move_to(x, y);
        } else {
            hilite.line_to(x, y);
        }
    }
    scene.add(stroke_node(
        hilite,
        rgba((1.0, 0.82, 0.62), 0.20),
        painter.w(1.0),
    ));
    let tip = center[4];
    let mut ember = Path2D::new();
    ember.ellipse(tip.0, tip.1, painter.w(2.6), painter.w(2.6));
    scene.add(fill_node(
        ember,
        radial(
            tip,
            painter.w(7.0),
            vec![
                stop(0.0, (1.0, 0.52, 0.16), 0.95),
                stop(1.0, (0.8, 0.15, 0.03), 0.0),
            ],
        ),
    ));
}

pub(super) fn flame(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let flame_center = painter.project(camera, Vec3::new(0.01, 1.47, 0.0));
    let halo_r = painter.w(520.0);
    let mut halo = Path2D::new();
    halo.ellipse(flame_center.0, flame_center.1, halo_r, halo_r);
    scene.add(fill_node(
        halo,
        radial(
            flame_center,
            halo_r,
            vec![
                stop(0.0, (1.0, 0.56, 0.18), 0.22),
                stop(0.18, (1.0, 0.44, 0.11), 0.13),
                stop(0.42, (0.95, 0.31, 0.06), 0.055),
                stop(0.70, (0.88, 0.24, 0.05), 0.016),
                stop(1.0, (0.8, 0.2, 0.04), 0.0),
            ],
        ),
    ));

    let shell_grad = |base_y: f32, tip_y: f32, tip_x: f32, stops: Vec<GradientStop>| {
        let b = painter.project(camera, Vec3::new(0.005, base_y, 0.0));
        let t = painter.project(camera, Vec3::new(tip_x, tip_y, 0.0));
        linear(b, t, stops)
    };

    let outer = flame_silhouette(
        camera,
        painter,
        &FlameShell {
            base_y: 1.246,
            tip_y: 1.868,
            max_radius: 0.101,
            base_radius: 0.0038,
            lean_x: 0.030,
            sway: 0.006,
            hook_x: 0.024,
            p: 0.88,
            q: 2.08,
            lopsided: 0.045,
            seed: 1.3,
        },
    );
    scene.add(fill_node(
        outer.clone(),
        shell_grad(
            1.246,
            1.868,
            0.060,
            vec![
                stop(0.0, (1.0, 0.90, 0.58), 0.97),
                stop(0.16, (1.0, 0.78, 0.33), 0.96),
                stop(0.42, (1.0, 0.56, 0.14), 0.94),
                stop(0.66, (0.99, 0.37, 0.07), 0.89),
                stop(0.85, (0.92, 0.22, 0.04), 0.76),
                stop(1.0, (0.76, 0.13, 0.025), 0.46),
            ],
        ),
    ));
    let outer_center = painter.project(camera, Vec3::new(0.010, 1.40, 0.0));
    scene.add(fill_node(
        outer,
        radial(
            outer_center,
            painter.w(185.0),
            vec![
                stop(0.0, (1.0, 0.95, 0.70), 0.32),
                stop(0.34, (1.0, 0.80, 0.38), 0.17),
                stop(0.64, (1.0, 0.56, 0.14), 0.05),
                stop(1.0, (0.9, 0.3, 0.05), 0.0),
            ],
        ),
    ));

    let blue = flame_silhouette(
        camera,
        painter,
        &FlameShell {
            base_y: 1.246,
            tip_y: 1.300,
            max_radius: 0.010,
            base_radius: 0.0028,
            lean_x: 0.022,
            sway: 0.003,
            hook_x: 0.014,
            p: 0.88,
            q: 1.60,
            lopsided: 0.03,
            seed: 1.3,
        },
    );
    scene.add(fill_node(
        blue.clone(),
        shell_grad(
            1.246,
            1.300,
            0.032,
            vec![
                stop(0.0, (0.22, 0.36, 1.0), 0.50),
                stop(0.36, (0.30, 0.48, 1.0), 0.30),
                stop(0.72, (0.42, 0.58, 1.0), 0.08),
                stop(1.0, (0.45, 0.58, 1.0), 0.0),
            ],
        ),
    ));
    let blue_center = painter.project(camera, Vec3::new(0.004, 1.254, 0.0));
    scene.add(fill_node(
        blue,
        radial(
            blue_center,
            painter.w(20.0),
            vec![
                stop(0.0, (0.74, 0.88, 1.0), 0.30),
                stop(0.52, (0.38, 0.56, 1.0), 0.12),
                stop(1.0, (0.15, 0.28, 0.9), 0.0),
            ],
        ),
    ));

    let middle = flame_silhouette(
        camera,
        painter,
        &FlameShell {
            base_y: 1.262,
            tip_y: 1.705,
            max_radius: 0.060,
            base_radius: 0.0030,
            lean_x: 0.020,
            sway: 0.004,
            hook_x: 0.016,
            p: 0.88,
            q: 1.90,
            lopsided: 0.04,
            seed: 2.2,
        },
    );
    scene.add(fill_node(
        middle,
        shell_grad(
            1.262,
            1.705,
            0.046,
            vec![
                stop(0.0, (1.0, 0.96, 0.78), 0.98),
                stop(0.36, (1.0, 0.90, 0.50), 0.95),
                stop(0.70, (1.0, 0.76, 0.24), 0.88),
                stop(1.0, (1.0, 0.60, 0.10), 0.58),
            ],
        ),
    ));

    let core = flame_silhouette(
        camera,
        painter,
        &FlameShell {
            base_y: 1.285,
            tip_y: 1.548,
            max_radius: 0.034,
            base_radius: 0.0018,
            lean_x: 0.011,
            sway: 0.003,
            hook_x: 0.010,
            p: 0.92,
            q: 1.75,
            lopsided: 0.03,
            seed: 3.1,
        },
    );
    scene.add(fill_node(
        core.clone(),
        shell_grad(
            1.285,
            1.548,
            0.024,
            vec![
                stop(0.0, (1.0, 1.0, 0.97), 0.99),
                stop(0.46, (1.0, 0.97, 0.78), 0.96),
                stop(1.0, (1.0, 0.86, 0.46), 0.80),
            ],
        ),
    ));
    let core_center = painter.project(camera, Vec3::new(0.004, 1.375, 0.0));
    scene.add(fill_node(
        core,
        radial(
            core_center,
            painter.w(66.0),
            vec![
                stop(0.0, (1.0, 1.0, 0.98), 0.52),
                stop(0.52, (1.0, 0.97, 0.80), 0.22),
                stop(1.0, (1.0, 0.85, 0.42), 0.0),
            ],
        ),
    ));

    let hot = flame_silhouette(
        camera,
        painter,
        &FlameShell {
            base_y: 1.302,
            tip_y: 1.468,
            max_radius: 0.018,
            base_radius: 0.0010,
            lean_x: 0.005,
            sway: 0.0015,
            hook_x: 0.005,
            p: 0.95,
            q: 1.65,
            lopsided: 0.02,
            seed: 4.0,
        },
    );
    scene.add(fill_node(
        hot,
        shell_grad(
            1.302,
            1.468,
            0.014,
            vec![
                stop(0.0, (1.0, 1.0, 1.0), 0.82),
                stop(0.58, (1.0, 0.98, 0.88), 0.56),
                stop(1.0, (1.0, 0.90, 0.58), 0.28),
            ],
        ),
    ));

    let wick_pts = [
        Vec3::new(0.015, CANDLE_TOP + 0.055, 0.009),
        Vec3::new(0.013, WICK_TIP - 0.002, 0.006),
        Vec3::new(0.011, WICK_TIP + 0.010, 0.005),
    ];
    let wick_screen: Vec<(f32, f32)> = wick_pts
        .iter()
        .map(|&pt| painter.project(camera, pt))
        .collect();
    let wick_widths = [painter.w(3.2), painter.w(2.6), painter.w(1.8)];
    scene.add(fill_node(
        tapered_ribbon(&wick_screen, &wick_widths),
        linear(
            wick_screen[0],
            wick_screen[2],
            vec![
                stop(0.0, (0.14, 0.08, 0.05), 0.92),
                stop(0.7, (0.10, 0.05, 0.035), 0.92),
                stop(1.0, (0.30, 0.10, 0.04), 0.92),
            ],
        ),
    ));
    let tip2 = wick_screen[2];
    scene.add(fill_node(
        screen_ellipse(tip2, painter.w(2.4), painter.w(3.4)),
        radial(
            tip2,
            painter.w(9.5),
            vec![
                stop(0.0, (1.0, 0.88, 0.50), 1.0),
                stop(0.42, (1.0, 0.44, 0.10), 0.92),
                stop(1.0, (0.8, 0.12, 0.02), 0.0),
            ],
        ),
    ));

    let bloom_r = painter.w(210.0);
    let mut bloom = Path2D::new();
    bloom.ellipse(flame_center.0, flame_center.1, bloom_r, bloom_r);
    scene.add(fill_node(
        bloom,
        radial(
            flame_center,
            bloom_r,
            vec![
                stop(0.0, (1.0, 0.68, 0.28), 0.13),
                stop(0.38, (1.0, 0.48, 0.13), 0.05),
                stop(0.74, (1.0, 0.35, 0.08), 0.014),
                stop(1.0, (0.9, 0.25, 0.05), 0.0),
            ],
        ),
    ));
}
