use super::*;

pub(super) fn background(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let full = painter.bounds(0.0, 0.0, DESIGN_W, DESIGN_H);
    let mut base = Path2D::new();
    base.add_rect(full);
    scene.add(fill_node(
        base,
        linear(
            (painter.x(0.0), painter.y(0.0)),
            (painter.x(0.0), painter.y(DESIGN_H)),
            vec![
                stop(0.0, (0.030, 0.026, 0.066), 1.0),
                stop(0.40, (0.068, 0.050, 0.082), 1.0),
                stop(0.68, (0.055, 0.036, 0.055), 1.0),
                stop(1.0, (0.022, 0.018, 0.038), 1.0),
            ],
        ),
    ));

    let wall_m = camera.vertical_plane_matrix(painter, -2.9, PLANE_SCALE);
    for (panel_x0, panel_x1) in [(-3.6f32, -1.6f32), (1.6, 3.6)] {
        let mut panel = Path2D::new();
        panel.move_to(panel_x0 * PLANE_SCALE, 0.15 * PLANE_SCALE);
        panel.line_to(panel_x1 * PLANE_SCALE, 0.15 * PLANE_SCALE);
        panel.line_to(panel_x1 * PLANE_SCALE, 2.85 * PLANE_SCALE);
        panel.line_to(panel_x0 * PLANE_SCALE, 2.85 * PLANE_SCALE);
        panel.close();
        scene.add(transformed_fill(
            panel,
            linear(
                (0.0, 2.85 * PLANE_SCALE),
                (0.0, 0.15 * PLANE_SCALE),
                vec![
                    stop(0.0, (0.75, 0.72, 0.78), 0.055),
                    stop(1.0, (0.65, 0.62, 0.72), 0.025),
                ],
            ),
            wall_m,
        ));
        let mut border = Path2D::new();
        border.move_to(panel_x0 * PLANE_SCALE, 0.15 * PLANE_SCALE);
        border.line_to(panel_x1 * PLANE_SCALE, 0.15 * PLANE_SCALE);
        border.line_to(panel_x1 * PLANE_SCALE, 2.85 * PLANE_SCALE);
        border.line_to(panel_x0 * PLANE_SCALE, 2.85 * PLANE_SCALE);
        border.close();
        scene.add(transformed_stroke(
            border,
            rgba((0.02, 0.015, 0.03), 0.22),
            2.2,
            wall_m,
        ));
        let inset = 0.16 * PLANE_SCALE;
        let mut inner = Path2D::new();
        inner.move_to(panel_x0 * PLANE_SCALE + inset, 0.15 * PLANE_SCALE + inset);
        inner.line_to(panel_x1 * PLANE_SCALE - inset, 0.15 * PLANE_SCALE + inset);
        inner.line_to(panel_x1 * PLANE_SCALE - inset, 2.85 * PLANE_SCALE - inset);
        inner.line_to(panel_x0 * PLANE_SCALE + inset, 2.85 * PLANE_SCALE - inset);
        inner.close();
        scene.add(transformed_stroke(
            inner,
            rgba((0.85, 0.82, 0.85), 0.07),
            1.6,
            wall_m,
        ));
    }
    let mut rail = Path2D::new();
    rail.move_to(-4.8 * PLANE_SCALE, 1.04 * PLANE_SCALE);
    rail.line_to(4.8 * PLANE_SCALE, 1.04 * PLANE_SCALE);
    rail.line_to(4.8 * PLANE_SCALE, 1.16 * PLANE_SCALE);
    rail.line_to(-4.8 * PLANE_SCALE, 1.16 * PLANE_SCALE);
    rail.close();
    scene.add(transformed_fill(
        rail,
        Fill::Color(rgba((0.82, 0.80, 0.86), 0.028)),
        wall_m,
    ));
    let mut rail_line = Path2D::new();
    rail_line.move_to(-4.8 * PLANE_SCALE, 1.04 * PLANE_SCALE);
    rail_line.line_to(4.8 * PLANE_SCALE, 1.04 * PLANE_SCALE);
    scene.add(transformed_stroke(
        rail_line,
        rgba((0.02, 0.015, 0.03), 0.08),
        2.0,
        wall_m,
    ));

    for seam_x in [308.0, 716.0, 1128.0] {
        let mut seam = Path2D::new();
        seam.move_to(painter.x(seam_x), painter.y(0.0));
        seam.line_to(painter.x(seam_x), painter.y(520.0));
        scene.add(stroke_node(
            seam,
            rgba((0.0, 0.0, 0.0), 0.030),
            painter.w(2.0),
        ));
        let mut hilite = Path2D::new();
        hilite.move_to(painter.x(seam_x + 3.0), painter.y(0.0));
        hilite.line_to(painter.x(seam_x + 3.0), painter.y(520.0));
        scene.add(stroke_node(
            hilite,
            rgba((0.85, 0.80, 0.75), 0.020),
            painter.w(1.4),
        ));
    }

    for (bx, by, br, warm) in [
        (185.0, 175.0, 52.0, true),
        (1195.0, 145.0, 64.0, true),
        (1275.0, 345.0, 36.0, false),
        (125.0, 430.0, 30.0, false),
        (1035.0, 85.0, 26.0, true),
        (335.0, 95.0, 22.0, false),
    ] {
        let center = (painter.x(bx), painter.y(by));
        let mut disc = screen_ellipse(center, painter.w(br), painter.w(br));
        let tint = if warm {
            (1.0, 0.72, 0.42)
        } else {
            (0.62, 0.72, 1.0)
        };
        scene.add(fill_node(
            std::mem::take(&mut disc),
            radial(
                center,
                painter.w(br),
                vec![
                    stop(0.0, tint, 0.028),
                    stop(0.7, tint, 0.012),
                    stop(1.0, tint, 0.0),
                ],
            ),
        ));
    }

    let mut wall_glow = Path2D::new();
    wall_glow.add_rect(full);
    scene.add(fill_node(
        wall_glow,
        radial(
            (painter.x(720.0), painter.y(330.0)),
            painter.w(560.0),
            vec![
                stop(0.0, (1.0, 0.58, 0.24), 0.20),
                stop(0.35, (0.95, 0.42, 0.18), 0.10),
                stop(0.65, (0.55, 0.28, 0.28), 0.04),
                stop(1.0, (0.0, 0.0, 0.0), 0.0),
            ],
        ),
    ));

    let mut horizon = Path2D::new();
    horizon.add_rect(Rect::new(
        painter.x(0.0),
        painter.y(452.0),
        painter.w(DESIGN_W),
        painter.w(58.0),
    ));
    scene.add(fill_node(
        horizon,
        linear(
            (painter.x(0.0), painter.y(452.0)),
            (painter.x(0.0), painter.y(510.0)),
            vec![
                stop(0.0, (0.0, 0.0, 0.0), 0.0),
                stop(0.45, (0.01, 0.008, 0.015), 0.38),
                stop(1.0, (0.0, 0.0, 0.0), 0.0),
            ],
        ),
    ));

    for i in 0..220u32 {
        let hx = hash01(i * 3 + 11);
        let hy = hash01(i * 3 + 12);
        let speck = (painter.x(hx * DESIGN_W), painter.y(hy * 500.0));
        let r = painter.w(0.7 + 1.6 * hash01(i * 3 + 13));
        let bright = hash01(i * 7 + 3) > 0.45;
        let col = if bright {
            rgba((0.9, 0.88, 0.85), 0.030)
        } else {
            rgba((0.0, 0.0, 0.0), 0.045)
        };
        scene.add(fill_node(screen_ellipse(speck, r, r), Fill::Color(col)));
    }
}

pub(super) fn table(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let table_m = camera.plane_matrix(painter, 0.0, PLANE_SCALE);
    let x0 = -4.8 * PLANE_SCALE;
    let x1 = 4.8 * PLANE_SCALE;
    let z_far = -2.82 * PLANE_SCALE;
    let z_near = 0.95 * PLANE_SCALE;
    let mut table_path = Path2D::new();
    table_path.move_to(x0, z_far);
    table_path.line_to(x1, z_far);
    table_path.line_to(x1, z_near);
    table_path.line_to(x0, z_near);
    table_path.close();
    let table_fill = linear(
        (0.0, z_far),
        (0.0, z_near),
        vec![
            stop(0.0, (0.060, 0.050, 0.090), 0.0),
            stop(0.14, (0.085, 0.060, 0.085), 0.72),
            stop(0.34, (0.135, 0.090, 0.095), 0.96),
            stop(0.68, (0.145, 0.095, 0.090), 1.0),
            stop(1.0, (0.075, 0.050, 0.060), 1.0),
        ],
    );
    scene.add(transformed_fill(table_path, table_fill, table_m));

    let plank_bounds = [-2.82, -2.3, -1.7, -0.85, 0.0, 0.95];
    let plank_tones: [(f32, f32, f32); 5] = [
        (0.075, 0.058, 0.088),
        (0.098, 0.068, 0.090),
        (0.082, 0.060, 0.092),
        (0.108, 0.075, 0.092),
        (0.090, 0.064, 0.086),
    ];
    for i in 0..5 {
        let za = plank_bounds[i] * PLANE_SCALE;
        let zb = plank_bounds[i + 1] * PLANE_SCALE;
        let mut plank = Path2D::new();
        plank.move_to(x0, za);
        plank.line_to(x1, za);
        plank.line_to(x1, zb);
        plank.line_to(x0, zb);
        plank.close();
        let tone = plank_tones[i];
        let fill = linear(
            (0.0, za),
            (0.0, zb),
            vec![
                stop(0.0, tone, 0.42),
                stop(0.5, tone, 0.62),
                stop(1.0, tone, 0.42),
            ],
        );
        scene.add(transformed_fill(plank, fill, table_m));
    }
    for &zb_world in &plank_bounds[1..5] {
        let zb = zb_world * PLANE_SCALE;
        let mut seam = Path2D::new();
        seam.move_to(x0, zb);
        seam.line_to(x1, zb);
        scene.add(transformed_stroke(
            seam,
            rgba((0.015, 0.01, 0.015), 0.42),
            2.0,
            table_m,
        ));
        let mut hilite = Path2D::new();
        hilite.move_to(x0, zb + 0.035 * PLANE_SCALE);
        hilite.line_to(x1, zb + 0.035 * PLANE_SCALE);
        scene.add(transformed_stroke(
            hilite,
            rgba((0.96, 0.84, 0.70), 0.07),
            1.2,
            table_m,
        ));
    }

    for i in 0..90u32 {
        let z0 = -2.65 + 3.4 * hash01(i * 5 + 21);
        let xa = -4.4 + 4.4 * hash01(i * 5 + 22);
        let len = 1.1 + 2.6 * hash01(i * 5 + 23);
        let phase = hash01(i * 5 + 24) * std::f32::consts::TAU;
        let mut grain = Path2D::new();
        let steps = 8;
        for k in 0..=steps {
            let fx = xa + len * k as f32 / steps as f32;
            let fz = z0 + 0.012 * (k as f32 * 1.7 + phase).sin();
            let (lx, lz) = (fx * PLANE_SCALE, fz * PLANE_SCALE);
            if k == 0 {
                grain.move_to(lx, lz);
            } else {
                grain.line_to(lx, lz);
            }
        }
        let dark = hash01(i * 5 + 25) > 0.5;
        let alpha = 0.035 + 0.035 * hash01(i * 5 + 26);
        let col = if dark {
            rgba((0.02, 0.015, 0.02), alpha)
        } else {
            rgba((0.92, 0.80, 0.66), alpha)
        };
        scene.add(transformed_stroke(grain, col, 1.1, table_m));
    }

    let knot_x = -1.95 * PLANE_SCALE;
    let knot_z = -0.95 * PLANE_SCALE;
    for (kr, ka) in [(0.045, 0.30), (0.085, 0.20), (0.135, 0.11)] {
        let mut ring = Path2D::new();
        ring.ellipse(knot_x, knot_z, kr * PLANE_SCALE, kr * PLANE_SCALE * 0.72);
        scene.add(transformed_stroke(
            ring,
            rgba((0.05, 0.03, 0.03), ka),
            1.4,
            table_m,
        ));
    }

    for (radius, alpha, width) in [(1.38, 0.16, 1.6), (1.50, 0.08, 1.2), (2.05, 0.05, 1.0)] {
        scene.add(transformed_stroke(
            circle_local(radius * PLANE_SCALE),
            rgba(GOLD, alpha),
            width,
            table_m,
        ));
    }

    let front_m = camera.vertical_plane_matrix(painter, 0.95, PLANE_SCALE);
    let mut front_face = Path2D::new();
    front_face.move_to(x0, -0.11 * PLANE_SCALE);
    front_face.line_to(x1, -0.11 * PLANE_SCALE);
    front_face.line_to(x1, 0.0);
    front_face.line_to(x0, 0.0);
    front_face.close();
    scene.add(transformed_fill(
        front_face,
        linear(
            (0.0, 0.0),
            (0.0, -0.11 * PLANE_SCALE),
            vec![
                stop(0.0, (0.16, 0.11, 0.10), 0.98),
                stop(0.4, (0.11, 0.075, 0.075), 0.98),
                stop(1.0, (0.05, 0.035, 0.045), 1.0),
            ],
        ),
        front_m,
    ));
    let mut front_edge = Path2D::new();
    front_edge.move_to(x0, 0.0);
    front_edge.line_to(x1, 0.0);
    scene.add(transformed_stroke(
        front_edge,
        rgba((0.96, 0.82, 0.62), 0.22),
        1.8,
        front_m,
    ));

    let mut pool = Path2D::new();
    let pool_r = 2.7 * PLANE_SCALE;
    pool.ellipse(0.0, 0.0, pool_r, pool_r);
    let pool_fill = radial(
        (0.0, 0.0),
        pool_r,
        vec![
            stop(0.0, (1.0, 0.55, 0.22), 0.30),
            stop(0.34, (1.0, 0.46, 0.14), 0.18),
            stop(0.62, (0.80, 0.30, 0.10), 0.075),
            stop(0.86, (0.50, 0.18, 0.08), 0.020),
            stop(1.0, (0.0, 0.0, 0.0), 0.0),
        ],
    );
    scene.add(transformed_fill(pool, pool_fill, table_m));

    let shadow_dir = (0.58f32, -0.81f32);
    let shadow_perp = (0.81f32, 0.58f32);
    let shadow_center = (0.78 * PLANE_SCALE, -0.52 * PLANE_SCALE);
    for (scale_k, alpha_c) in [(1.0f32, 0.13f32), (0.78, 0.18), (0.55, 0.21)] {
        let pts: Vec<(f32, f32)> = (0..36)
            .map(|i| {
                let a = i as f32 / 36.0 * std::f32::consts::TAU;
                let along = 1.35 * PLANE_SCALE * scale_k * a.cos();
                let across = 0.52 * PLANE_SCALE * scale_k * a.sin();
                (
                    shadow_center.0 + shadow_dir.0 * along + shadow_perp.0 * across,
                    shadow_center.1 + shadow_dir.1 * along + shadow_perp.1 * across,
                )
            })
            .collect();
        scene.add(transformed_fill(
            poly_path(&pts),
            radial(
                shadow_center,
                1.35 * PLANE_SCALE * scale_k,
                vec![
                    stop(0.0, (0.0, 0.0, 0.0), alpha_c),
                    stop(0.7, (0.0, 0.0, 0.0), alpha_c * 0.5),
                    stop(1.0, (0.0, 0.0, 0.0), 0.0),
                ],
            ),
            table_m,
        ));
    }

    let refl_c = (0.03 * PLANE_SCALE, 0.88 * PLANE_SCALE);
    let mut reflection = Path2D::new();
    reflection.ellipse(refl_c.0, refl_c.1, 0.36 * PLANE_SCALE, 1.0 * PLANE_SCALE);
    let refl_fill = radial(
        refl_c,
        1.0 * PLANE_SCALE,
        vec![
            stop(0.0, (1.0, 0.62, 0.26), 0.20),
            stop(0.45, (1.0, 0.50, 0.16), 0.10),
            stop(1.0, (0.9, 0.35, 0.10), 0.0),
        ],
    );
    scene.add(transformed_fill(reflection, refl_fill, table_m));

    let shadow_r = 1.16 * PLANE_SCALE;
    let mut shadow = Path2D::new();
    shadow.ellipse(0.22 * PLANE_SCALE, -0.12 * PLANE_SCALE, shadow_r, shadow_r);
    let shadow_fill = radial(
        (0.22 * PLANE_SCALE, -0.12 * PLANE_SCALE),
        shadow_r,
        vec![
            stop(0.0, (0.0, 0.0, 0.0), 0.72),
            stop(0.55, (0.0, 0.0, 0.0), 0.50),
            stop(0.82, (0.0, 0.0, 0.0), 0.20),
            stop(1.0, (0.0, 0.0, 0.0), 0.0),
        ],
    );
    scene.add(transformed_fill(shadow, shadow_fill, table_m));
}

fn saucer_wall(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let (theta_front, span_raw) = tangent_span(camera, SAUCER_R + 0.01);
    let span = span_raw + 0.02;
    let segments = 150;
    let profile = [
        (SAUCER_R - 0.16, 0.0),
        (SAUCER_R - 0.055, 0.014),
        (SAUCER_R + 0.008, 0.038),
        (SAUCER_R + 0.004, 0.055),
        (SAUCER_R, SAUCER_Y),
    ];
    let golds = [0.02f32, 0.08, 0.38, 0.22];
    let sub = 4usize;
    for band in 0..4 {
        let (ar, ay) = profile[band];
        let (br, by) = profile[band + 1];
        for s_i in 0..sub {
            let t0 = s_i as f32 / sub as f32;
            let t1 = (s_i + 1) as f32 / sub as f32;
            let r0 = ar + (br - ar) * t0;
            let r1 = ar + (br - ar) * t1;
            let y0 = ay + (by - ay) * t0;
            let y1 = ay + (by - ay) * t1;
            let gold = golds[band] * (1.0 - 0.35 * t0);
            let dr = r1 - r0;
            let dy = y1 - y0;
            for i in 0..segments {
                let a0 = theta_front - span + 2.0 * span * (i as f32 / segments as f32);
                let a1 = theta_front - span + 2.0 * span * ((i + 1) as f32 / segments as f32);
                let am = 0.5 * (a0 + a1);
                let radial = Vec3::new(am.cos(), 0.0, am.sin());
                let normal = Vec3::new(radial.x * dy, -dr, radial.z * dy).normalize();
                let mid = Vec3::new(
                    radial.x * (r0 + r1) * 0.5,
                    (y0 + y1) * 0.5,
                    radial.z * (r0 + r1) * 0.5,
                );
                let color = ceramic_lit(normal, mid, camera, gold);
                let eps = 0.0025;
                let pts = [
                    painter.project(
                        camera,
                        Vec3::new(r0 * (a0 - eps).cos(), y0, r0 * (a0 - eps).sin()),
                    ),
                    painter.project(
                        camera,
                        Vec3::new(r0 * (a1 + eps).cos(), y0, r0 * (a1 + eps).sin()),
                    ),
                    painter.project(
                        camera,
                        Vec3::new(r1 * (a1 + eps).cos(), y1, r1 * (a1 + eps).sin()),
                    ),
                    painter.project(
                        camera,
                        Vec3::new(r1 * (a0 - eps).cos(), y1, r1 * (a0 - eps).sin()),
                    ),
                ];
                scene.add(fill_node(poly_path(&pts), Fill::Color(rgba(color, 1.0))));
            }
        }
    }
}

fn saucer_inner(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let (theta_front, span_raw) = tangent_span(camera, SAUCER_R);
    let span = span_raw + 0.015;
    let segments = 150;
    let profile = [
        (SAUCER_R, SAUCER_Y),
        (0.82, 0.060),
        (0.66, 0.050),
        (0.625, SAUCER_FLOOR_Y),
    ];
    let sub = 3usize;
    for band in 0..3 {
        let (ar, ay) = profile[band];
        let (br, by) = profile[band + 1];
        for s_i in 0..sub {
            let t0 = s_i as f32 / sub as f32;
            let t1 = (s_i + 1) as f32 / sub as f32;
            let r0 = ar + (br - ar) * t0;
            let r1 = ar + (br - ar) * t1;
            let y0 = ay + (by - ay) * t0;
            let y1 = ay + (by - ay) * t1;
            let gold = 0.04 * (2 - band) as f32 * (1.0 - 0.25 * t0);
            let dr = r1 - r0;
            let dy = y1 - y0;
            for i in 0..segments {
                let a0 = theta_front - span + 2.0 * span * (i as f32 / segments as f32);
                let a1 = theta_front - span + 2.0 * span * ((i + 1) as f32 / segments as f32);
                let am = 0.5 * (a0 + a1);
                let radial = Vec3::new(am.cos(), 0.0, am.sin());
                let normal = Vec3::new(radial.x * dy, -dr, radial.z * dy).normalize();
                let mid = Vec3::new(
                    radial.x * (r0 + r1) * 0.5,
                    (y0 + y1) * 0.5,
                    radial.z * (r0 + r1) * 0.5,
                );
                let color = ceramic_lit(normal, mid, camera, gold);
                let eps = 0.0025;
                let pts = [
                    painter.project(
                        camera,
                        Vec3::new(r0 * (a0 - eps).cos(), y0, r0 * (a0 - eps).sin()),
                    ),
                    painter.project(
                        camera,
                        Vec3::new(r0 * (a1 + eps).cos(), y0, r0 * (a1 + eps).sin()),
                    ),
                    painter.project(
                        camera,
                        Vec3::new(r1 * (a1 + eps).cos(), y1, r1 * (a1 + eps).sin()),
                    ),
                    painter.project(
                        camera,
                        Vec3::new(r1 * (a0 - eps).cos(), y1, r1 * (a0 - eps).sin()),
                    ),
                ];
                scene.add(fill_node(poly_path(&pts), Fill::Color(rgba(color, 1.0))));
            }
        }
    }
}

pub(super) fn saucer(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    saucer_wall(camera, painter, scene);
    saucer_inner(camera, painter, scene);
    let top_m = camera.plane_matrix(painter, SAUCER_Y, PLANE_SCALE);
    let floor_m = camera.plane_matrix(painter, SAUCER_FLOOR_Y, PLANE_SCALE);
    let floor_r = 0.625 * PLANE_SCALE;
    let r_local = SAUCER_R * PLANE_SCALE;
    let floor_fill = radial(
        (0.0, 0.0),
        floor_r,
        vec![
            stop(0.0, (0.50, 0.34, 0.22), 1.0),
            stop(0.45, (0.42, 0.28, 0.19), 1.0),
            stop(0.75, (0.34, 0.23, 0.16), 1.0),
            stop(1.0, (0.29, 0.20, 0.145), 1.0),
        ],
    );
    scene.add(transformed_fill(circle_local(floor_r), floor_fill, floor_m));
    scene.add(transformed_stroke(
        circle_local(floor_r - 2.0),
        rgba((0.06, 0.04, 0.05), 0.20),
        1.6,
        floor_m,
    ));

    let (theta_front, _) = tangent_span(camera, SAUCER_R);
    let front = (theta_front.cos(), theta_front.sin());
    let tangent = (-front.1, front.0);
    let refl_center = (front.0 * 0.28 * PLANE_SCALE, front.1 * 0.28 * PLANE_SCALE);
    let refl_pts: Vec<(f32, f32)> = (0..36)
        .map(|i| {
            let a = i as f32 / 36.0 * std::f32::consts::TAU;
            let w = 1.0 + 0.10 * (a * 3.0 + 1.0).sin();
            (
                refl_center.0
                    + tangent.0 * 0.28 * PLANE_SCALE * w * a.cos()
                    + front.0 * 0.38 * PLANE_SCALE * w * a.sin(),
                refl_center.1
                    + tangent.1 * 0.28 * PLANE_SCALE * w * a.cos()
                    + front.1 * 0.38 * PLANE_SCALE * w * a.sin(),
            )
        })
        .collect();
    scene.add(transformed_fill(
        poly_path(&refl_pts),
        radial(
            refl_center,
            0.42 * PLANE_SCALE,
            vec![
                stop(0.0, (1.0, 0.74, 0.40), 0.22),
                stop(0.42, (1.0, 0.60, 0.26), 0.10),
                stop(1.0, (0.9, 0.4, 0.14), 0.0),
            ],
        ),
        floor_m,
    ));

    scene.add(transformed_fill(
        circle_local(0.44 * PLANE_SCALE),
        radial(
            (0.0, 0.0),
            0.44 * PLANE_SCALE,
            vec![
                stop(0.0, (0.05, 0.03, 0.02), 0.42),
                stop(0.78, (0.05, 0.03, 0.02), 0.34),
                stop(0.90, (0.05, 0.03, 0.02), 0.15),
                stop(1.0, (0.05, 0.03, 0.02), 0.0),
            ],
        ),
        floor_m,
    ));

    let mut rim_arc = Path2D::new();
    let steps = 40;
    for k in 0..=steps {
        let a = theta_front - 1.20 + 2.40 * k as f32 / steps as f32;
        let px = r_local * 0.992 * a.cos();
        let py = r_local * 0.992 * a.sin();
        if k == 0 {
            rim_arc.move_to(px, py);
        } else {
            rim_arc.line_to(px, py);
        }
    }
    scene.add(transformed_stroke(
        rim_arc,
        rgba((1.0, 0.88, 0.64), 0.24),
        2.2,
        top_m,
    ));
    scene.add(transformed_stroke(
        circle_local(r_local - 3.0),
        rgba(GOLD, 0.20),
        1.8,
        top_m,
    ));
}

pub(super) fn vignette(painter: &Painter, scene: &mut Scene) {
    let full = painter.bounds(0.0, 0.0, DESIGN_W, DESIGN_H);
    let mut path = Path2D::new();
    path.add_rect(full);
    scene.add(fill_node(
        path,
        radial(
            (painter.x(720.0), painter.y(440.0)),
            painter.w(880.0),
            vec![
                stop(0.0, (0.0, 0.0, 0.0), 0.0),
                stop(0.56, (0.0, 0.0, 0.0), 0.0),
                stop(0.82, (0.02, 0.01, 0.03), 0.22),
                stop(1.0, (0.015, 0.01, 0.025), 0.58),
            ],
        ),
    ));
}

pub(super) fn header(painter: &Painter, scene: &mut Scene) {
    let title = rgba(TITLE_TEXT, 1.0);
    let muted = rgba(TITLE_TEXT, 0.66);
    scene.add(painter.latin(56.0, 22.0, 640.0, 58.0, "Bitras", 700, 44.0, title));
    scene.add(painter.latin(
        58.0,
        82.0,
        760.0,
        30.0,
        "3D candle still life | perspective camera in the example, rendered with Bitras",
        400,
        18.0,
        muted,
    ));
    scene.add(painter.arabic(
        780.0,
        26.0,
        604.0,
        44.0,
        "شمعة ثلاثية الأبعاد عبر Bitras",
        700,
        28.0,
        title,
    ));
    scene.add(painter.arabic(
        780.0,
        82.0,
        604.0,
        28.0,
        "هندسة ثلاثية الأبعاد في المثال · مسارات وتدرجات Bitras",
        400,
        17.5,
        muted,
    ));
}

pub(super) fn footer(painter: &Painter, scene: &mut Scene) {
    let muted = rgba(TITLE_TEXT, 0.64);
    let faint = rgba(TITLE_TEXT, 0.44);
    scene.add(painter.latin(
        56.0,
        806.0,
        960.0,
        26.0,
        "camera, 3D vertices, and lighting are computed in this example; planar table and tray use Bitras projective transforms",
        400,
        13.5,
        muted,
    ));
    scene.add(painter.arabic(
        1000.0,
        806.0,
        384.0,
        26.0,
        "إسقاط 3D داخل المثال · رسم عبر Bitras",
        400,
        13.5,
        muted,
    ));
    scene.add(painter.latin(
        56.0,
        836.0,
        960.0,
        24.0,
        "candle wall, drips, lathe tray rim, wick, and flame silhouettes drawn with bitras_core Path2D fills and gradients",
        400,
        12.5,
        faint,
    ));
    scene.add(painter.arabic(
        1000.0,
        836.0,
        384.0,
        24.0,
        "bitras_software · إطارات حتمية",
        400,
        12.5,
        faint,
    ));
}

pub(super) fn foreground_matches(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let table_m = camera.plane_matrix(painter, 0.0, PLANE_SCALE);
    let mut draw_match = |p0: (f32, f32), p1: (f32, f32), head_at_start: bool| {
        let r = 0.020f32;
        let dir = (p1.0 - p0.0, p1.1 - p0.1);
        let len = (dir.0 * dir.0 + dir.1 * dir.1).sqrt();
        let dir = (dir.0 / len, dir.1 / len);
        let perp = (-dir.1, dir.0);
        let wood = |sign: f32| -> Vec<(f32, f32)> {
            let mut pts = Vec::new();
            for k in 0..=6 {
                let t = k as f32 / 6.0;
                let w = r * sign;
                let wx = p0.0 + dir.0 * len * t + perp.0 * w;
                let wz = p0.1 + dir.1 * len * t + perp.1 * w;
                pts.push((wx * PLANE_SCALE, wz * PLANE_SCALE));
            }
            pts
        };
        let mut outline: Vec<(f32, f32)> = wood(1.0);
        outline.extend(wood(-1.0).iter().rev().copied());
        for (expand, off, alpha) in [
            (1.35f32, 0.08f32, 0.10f32),
            (1.18, 0.05, 0.16),
            (1.05, 0.03, 0.20),
        ] {
            let cx = (p0.0 + p1.0) * 0.5;
            let cz = (p0.1 + p1.1) * 0.5;
            let sh: Vec<(f32, f32)> = outline
                .iter()
                .map(|&(x, y)| {
                    (
                        (cx * PLANE_SCALE + (x - cx * PLANE_SCALE) * expand) + off * PLANE_SCALE,
                        (cz * PLANE_SCALE + (y - cz * PLANE_SCALE) * expand)
                            - off * PLANE_SCALE * 0.65,
                    )
                })
                .collect();
            scene.add(transformed_fill(
                poly_path(&sh),
                Fill::Color(rgba((0.015, 0.012, 0.018), alpha)),
                table_m,
            ));
        }
        let t0 = {
            let (wx, wz) = (p0.0 + perp.0 * r, p0.1 + perp.1 * r);
            painter.project(camera, Vec3::new(wx, r, wz))
        };
        let t1 = {
            let (wx, wz) = (p0.0 - perp.0 * r, p0.1 - perp.1 * r);
            painter.project(camera, Vec3::new(wx, r, wz))
        };
        scene.add(transformed_fill(
            poly_path(&outline),
            linear(
                t0,
                t1,
                vec![
                    stop(0.0, (0.80, 0.60, 0.40), 0.96),
                    stop(0.35, (0.66, 0.47, 0.30), 0.98),
                    stop(0.70, (0.44, 0.30, 0.18), 1.0),
                    stop(1.0, (0.22, 0.14, 0.08), 1.0),
                ],
            ),
            table_m,
        ));
        for k in 0..5 {
            let off = (k as f32 - 2.0) / 2.0 * r * 0.62;
            let mut fiber = Path2D::new();
            for t_i in 0..=5 {
                let t = 0.10 + 0.78 * t_i as f32 / 5.0;
                let wx = p0.0 + dir.0 * len * t + perp.0 * off;
                let wz = p0.1 + dir.1 * len * t + perp.1 * off;
                let px = wx * PLANE_SCALE;
                let pz = wz * PLANE_SCALE;
                if t_i == 0 {
                    fiber.move_to(px, pz);
                } else {
                    fiber.line_to(px, pz);
                }
            }
            scene.add(transformed_stroke(
                fiber,
                if k % 2 == 0 {
                    rgba((0.18, 0.11, 0.06), 0.22)
                } else {
                    rgba((0.92, 0.78, 0.56), 0.13)
                },
                painter.w(1.0),
                table_m,
            ));
        }
        let head_c = if head_at_start {
            (p0.0 - dir.0 * r * 0.5, p0.1 - dir.1 * r * 0.5)
        } else {
            (p1.0 + dir.0 * r * 0.5, p1.1 + dir.1 * r * 0.5)
        };
        let a = head_c.0 * PLANE_SCALE;
        let b = head_c.1 * PLANE_SCALE;
        let head_pts: Vec<(f32, f32)> = (0..28)
            .map(|i| {
                let t = i as f32 / 28.0 * std::f32::consts::TAU;
                let taper = 1.0 - 0.18 * t.cos().abs() * 0.0;
                let along = r * 3.6 * PLANE_SCALE * t.cos() * taper;
                let across = r * 2.35 * PLANE_SCALE * t.sin() * (1.0 + 0.10 * t.cos());
                (
                    a + dir.0 * along + perp.0 * across,
                    b + dir.1 * along + perp.1 * across,
                )
            })
            .collect();
        for (expand, off, alpha) in [(1.28f32, 0.055f32, 0.10f32), (1.10, 0.03, 0.16)] {
            let sh: Vec<(f32, f32)> = head_pts
                .iter()
                .map(|&(x, y)| {
                    (
                        a + (x - a) * expand + off * PLANE_SCALE,
                        b + (y - b) * expand - off * PLANE_SCALE * 0.6,
                    )
                })
                .collect();
            scene.add(transformed_fill(
                poly_path(&sh),
                Fill::Color(rgba((0.02, 0.012, 0.012), alpha)),
                table_m,
            ));
        }
        scene.add(transformed_fill(
            poly_path(&head_pts),
            radial(
                (
                    a + dir.0 * r * 1.1 * PLANE_SCALE - perp.0 * r * 0.9 * PLANE_SCALE,
                    b + dir.1 * r * 1.1 * PLANE_SCALE - perp.1 * r * 0.9 * PLANE_SCALE,
                ),
                r * 4.4 * PLANE_SCALE,
                vec![
                    stop(0.0, (0.58, 0.24, 0.16), 1.0),
                    stop(0.42, (0.42, 0.14, 0.10), 1.0),
                    stop(0.74, (0.26, 0.075, 0.065), 1.0),
                    stop(1.0, (0.10, 0.028, 0.032), 1.0),
                ],
            ),
            table_m,
        ));
        let head_hl = (
            a + dir.0 * r * 1.2 * PLANE_SCALE - perp.0 * r * 1.1 * PLANE_SCALE,
            b + dir.1 * r * 1.2 * PLANE_SCALE - perp.1 * r * 1.1 * PLANE_SCALE,
        );
        scene.add(transformed_fill(
            blob_local(
                head_hl.0,
                head_hl.1,
                r * 1.5 * PLANE_SCALE,
                r * 0.62 * PLANE_SCALE,
                0.10,
                0.3,
            ),
            radial(
                head_hl,
                r * 1.7 * PLANE_SCALE,
                vec![
                    stop(0.0, (1.0, 0.84, 0.70), 0.50),
                    stop(0.6, (1.0, 0.66, 0.46), 0.18),
                    stop(1.0, (1.0, 0.58, 0.38), 0.0),
                ],
            ),
            table_m,
        ));
        let tip_dir = if head_at_start { 1.0f32 } else { -1.0f32 };
        let collar_c = (
            head_c.0 - dir.0 * tip_dir * r * 1.45,
            head_c.1 - dir.1 * tip_dir * r * 1.45,
        );
        let collar_pts: Vec<(f32, f32)> = (0..20)
            .map(|i| {
                let t = i as f32 / 20.0 * std::f32::consts::TAU;
                let along = r * 0.34 * PLANE_SCALE * t.cos();
                let across = r * 1.04 * PLANE_SCALE * t.sin();
                (
                    collar_c.0 * PLANE_SCALE + dir.0 * along + perp.0 * across,
                    collar_c.1 * PLANE_SCALE + dir.1 * along + perp.1 * across,
                )
            })
            .collect();
        scene.add(transformed_fill(
            poly_path(&collar_pts),
            Fill::Color(rgba((0.34, 0.20, 0.11), 0.50)),
            table_m,
        ));
    };
    draw_match((-1.88, 0.92), (-1.38, 0.70), false);
    draw_match((-1.72, 0.50), (-1.24, 0.30), true);
}

pub(super) fn background_candle(camera: &Camera, painter: &Painter, scene: &mut Scene) {
    let cx = 1.45f32;
    let cz = -1.30f32;
    let radius = 0.21f32;
    let top_y = 0.58f32;
    let table_m = camera.plane_matrix(painter, 0.0, PLANE_SCALE);

    let cast_c = ((cx + 0.20) * PLANE_SCALE, (cz - 0.16) * PLANE_SCALE);
    let mut cast_shadow = Path2D::new();
    cast_shadow.ellipse(cast_c.0, cast_c.1, 0.38 * PLANE_SCALE, 0.38 * PLANE_SCALE);
    scene.add(transformed_fill(
        cast_shadow,
        radial(
            cast_c,
            0.38 * PLANE_SCALE,
            vec![
                stop(0.0, (0.0, 0.0, 0.0), 0.36),
                stop(0.55, (0.0, 0.0, 0.0), 0.18),
                stop(1.0, (0.0, 0.0, 0.0), 0.0),
            ],
        ),
        table_m,
    ));
    let con_c = (cx * PLANE_SCALE, cz * PLANE_SCALE);
    let mut contact = Path2D::new();
    contact.ellipse(
        con_c.0,
        con_c.1,
        radius * 1.38 * PLANE_SCALE,
        radius * 1.12 * PLANE_SCALE,
    );
    scene.add(transformed_fill(
        contact,
        radial(
            con_c,
            radius * 1.48 * PLANE_SCALE,
            vec![
                stop(0.0, (0.0, 0.0, 0.0), 0.52),
                stop(0.60, (0.0, 0.0, 0.0), 0.34),
                stop(0.84, (0.0, 0.0, 0.0), 0.10),
                stop(1.0, (0.0, 0.0, 0.0), 0.0),
            ],
        ),
        table_m,
    ));

    let theta_c = (camera.eye.z - cz).atan2(camera.eye.x - cx);
    let dist_h = ((camera.eye.x - cx).powi(2) + (camera.eye.z - cz).powi(2)).sqrt();
    let span_c = (radius * 1.06 / dist_h).clamp(0.0, 1.0).acos() + 0.015;
    let rad_at = |a: f32, y: f32| -> f32 {
        let h = clamp01(y / top_y);
        let oval = 1.0 + 0.014 * (2.0 * a + 0.4).cos() + 0.008 * (3.0 * a + 1.7).sin();
        let flare =
            1.0 + 0.024 * smoothstep(0.80, 1.0, h) + 0.020 * (1.0 - smoothstep(0.0, 0.10, h));
        radius * oval * flare
    };
    let point_at = |a: f32, y: f32| -> Vec3 {
        let r = rad_at(a, y);
        Vec3::new(cx + r * a.cos(), y, cz + r * a.sin())
    };
    let bg_lit = |a: f32, y: f32| -> (f32, f32, f32) {
        let pt = point_at(a, y);
        let normal = Vec3::new(a.cos(), 0.0, a.sin());
        let c = wax_lit(normal, pt, camera);
        let dim = shade_dim(c, 0.75);
        mix_rgb(dim, (0.75, 0.55, 0.37), 0.34)
    };
    let bg_top_lit = |a: f32| -> (f32, f32, f32) {
        let radial = Vec3::new(a.cos(), 0.0, a.sin());
        let normal = Vec3::new(radial.x * 0.38, 0.92, radial.z * 0.38).normalize();
        let pt = Vec3::new(
            cx + radius * 0.88 * a.cos(),
            top_y - 0.004,
            cz + radius * 0.88 * a.sin(),
        );
        let c = wax_lit(normal, pt, camera);
        let dim = shade_dim(c, 0.76);
        mix_rgb(dim, (0.78, 0.58, 0.38), 0.30)
    };

    let y_mid = top_y * 0.48;
    let samples = 44;
    let mut samples_xy: Vec<(f32, (f32, f32, f32))> = Vec::new();
    for i in 0..=samples {
        let a = theta_c - span_c + 2.0 * span_c * i as f32 / samples as f32;
        let pt = point_at(a, y_mid);
        samples_xy.push((painter.project(camera, pt).0, bg_lit(a, y_mid)));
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
        if u - last_u > 0.012 {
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

    let mut silhouette: Vec<(f32, f32)> = Vec::new();
    for i in 0..=samples {
        let a = theta_c - span_c + 2.0 * span_c * i as f32 / samples as f32;
        silhouette.push(painter.project(camera, point_at(a, top_y)));
    }
    for i in (0..=samples).rev() {
        let a = theta_c - span_c + 2.0 * span_c * i as f32 / samples as f32;
        silhouette.push(painter.project(camera, point_at(a, 0.0)));
    }
    let mid_screen = painter.project(camera, Vec3::new(cx, y_mid, cz));
    scene.add(fill_node(
        poly_path(&silhouette),
        linear((x_min, mid_screen.1), (x_max, mid_screen.1), stops),
    ));
    let top_c = painter.project(camera, Vec3::new(cx, top_y, cz));
    let bot_c = painter.project(camera, Vec3::new(cx, 0.0, cz));
    scene.add(fill_node(
        poly_path(&silhouette),
        linear(top_c, bot_c, bg_shade_stops()),
    ));

    let bg_drip_list: [(f32, f32, f32, f32, f32); 3] = [
        (0.42, 0.22, 0.050, 0.092, 1.1),
        (-0.22, 0.12, 0.040, 0.072, 2.4),
        (-0.78, 0.075, 0.032, 0.060, 0.6),
    ];
    let lum = |c: (f32, f32, f32)| c.0 * 0.2126 + c.1 * 0.7152 + c.2 * 0.0722;
    let mut drip_items: Vec<(f32, f32, f32, f32, f32)> = bg_drip_list
        .iter()
        .map(|&(off, len, stem, bulb, phase)| (theta_c + off, len, stem, bulb, phase))
        .collect();
    drip_items.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    for &(theta, len, stem, bulb, phase) in &drip_items {
        let y_top = top_y - 0.001;
        let cap_ry = bulb * radius * 0.90;
        let y_bulb = y_top - len + cap_ry;
        let theta_at = |s_: f32| theta + 0.05 * (s_ * 3.4 + phase).sin() * s_;
        let width_at = |s_: f32| {
            let base = (stem + (bulb - stem) * smoothstep(0.50, 0.96, s_))
                * (1.0 - 0.07 * (s_ * std::f32::consts::PI).sin());
            let root = stem
                * (0.20
                    + 0.62
                        * smoothstep(0.0, 0.045, s_)
                        * (1.0 - smoothstep(0.07, 0.26, s_)).powf(1.2));
            base + root
        };
        let sample = |a: f32, y: f32| -> Vec3 {
            let base = rad_at(a, y);
            Vec3::new(
                cx + (base + 0.0035) * a.cos(),
                y,
                cz + (base + 0.0035) * a.sin(),
            )
        };
        let body_rows = 24;
        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut centers: Vec<(f32, f32, f32)> = Vec::new();
        for k in 0..=body_rows {
            let s_ = k as f32 / body_rows as f32;
            let y = y_top + (y_bulb - y_top) * s_;
            let tc = theta_at(s_);
            let w = width_at(s_);
            left.push(painter.project(camera, sample(tc - w, y)));
            right.push(painter.project(camera, sample(tc + w, y)));
            centers.push((tc, w, y));
        }
        let tc_end = theta_at(1.0);
        let mut cap = Vec::new();
        for k in 1..15 {
            let phi = std::f32::consts::PI * (1.0 - k as f32 / 15.0);
            let a = tc_end + bulb * phi.cos();
            let y = y_bulb - cap_ry * phi.sin();
            cap.push(painter.project(camera, sample(a, y)));
        }
        let mut outline = left.clone();
        outline.extend(cap.iter().copied());
        outline.extend(right.iter().rev().copied());

        let mid_y = y_top - len * 0.50;
        let tc_mid = theta_at(0.5);
        let ang_l = tc_mid - bulb * 0.95;
        let ang_r = tc_mid + bulb * 0.95;
        let pl = painter.project(camera, sample(ang_l, mid_y));
        let pr = painter.project(camera, sample(ang_r, mid_y));
        let c_neg = bg_lit(ang_l, y_mid);
        let c_pos = bg_lit(ang_r, y_mid);
        let (gp_l, gp_r, col_l, col_r) = if pl.0 <= pr.0 {
            (pl, pr, c_neg, c_pos)
        } else {
            (pr, pl, c_pos, c_neg)
        };
        let c_center = bg_lit(tc_mid, y_mid);
        let lift = mix_rgb(c_center, (1.0, 0.90, 0.72), 0.12);
        let hl_sign = if lum(col_l) >= lum(col_r) {
            -1.0f32
        } else {
            1.0
        };
        let theta_left_sign = if pl.0 <= pr.0 { -1.0f32 } else { 1.0 };
        let hl_off = if lum(col_l) >= lum(col_r) {
            theta_left_sign
        } else {
            -theta_left_sign
        };
        let _ = hl_sign;
        let mut hl_a = Vec::new();
        let mut hl_b = Vec::new();
        for &(tc, w, y) in &centers {
            let off = hl_off * w * 0.26;
            hl_a.push(painter.project(camera, sample(tc + off - w * 0.18, y)));
            hl_b.push(painter.project(camera, sample(tc + off + w * 0.18, y)));
        }
        let mut highlight = hl_a;
        highlight.extend(hl_b.iter().rev().copied());
        let bulb_pt = painter.project(camera, sample(tc_end, y_bulb));
        scene.add(fill_node(
            poly_path(&outline),
            linear(
                gp_l,
                gp_r,
                vec![
                    stop(0.0, col_l, 0.995),
                    stop(0.22, mix_rgb(col_l, lift, 0.12), 0.99),
                    stop(0.50, lift, 0.99),
                    stop(0.78, mix_rgb(col_r, lift, 0.10), 0.99),
                    stop(1.0, col_r, 0.995),
                ],
            ),
        ));
        scene.add(fill_node(
            poly_path(&outline),
            linear(top_c, bot_c, bg_shade_stops()),
        ));
        scene.add(fill_node(
            poly_path(&highlight),
            linear(
                painter.project(camera, sample(tc_mid + hl_off * stem, y_top - 0.04)),
                bulb_pt,
                vec![
                    stop(0.0, (1.0, 0.96, 0.86), 0.20),
                    stop(0.60, (1.0, 0.94, 0.82), 0.09),
                    stop(1.0, (1.0, 0.92, 0.80), 0.02),
                ],
            ),
        ));
    }

    let bg_wave = |a: f32| 1.0 + 0.007 * (3.0 * a + 0.4).sin() + 0.004 * (2.0 * a + 1.0).cos();
    let rim_samples = 64;
    let span_rim = 1.50f32;
    let mut rim_xy: Vec<(f32, (f32, f32, f32))> = Vec::new();
    for i in 0..=rim_samples {
        let a = theta_c - span_rim + 2.0 * span_rim * i as f32 / rim_samples as f32;
        let r_out = rad_at(a, top_y) * 1.006;
        let r_in = radius * 0.885 * bg_wave(a);
        let p_out = painter.project(
            camera,
            Vec3::new(cx + r_out * a.cos(), top_y - 0.004, cz + r_out * a.sin()),
        );
        let p_in = painter.project(
            camera,
            Vec3::new(cx + r_in * a.cos(), top_y - 0.002, cz + r_in * a.sin()),
        );
        let mut c = bg_top_lit(a);
        c = mix_rgb(c, (1.0, 0.86, 0.62), 0.06);
        rim_xy.push((0.5 * (p_in.0 + p_out.0), c));
    }
    rim_xy.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut rim_stops: Vec<GradientStop> = Vec::new();
    let mut last_u = -1.0f32;
    for (sx, c) in &rim_xy {
        let u = clamp01((*sx - x_min) / (x_max - x_min).max(1e-4));
        if u - last_u > 0.02 {
            rim_stops.push(stop(u, *c, 1.0));
            last_u = u;
        }
    }
    if let Some(first) = rim_stops.first_mut() {
        first.offset = 0.0;
    }
    if let Some(last) = rim_stops.last_mut() {
        last.offset = 1.0;
    }
    let ring_count = 96;
    let mut rim_outline = Vec::with_capacity(ring_count);
    for i in 0..ring_count {
        let a = i as f32 / ring_count as f32 * std::f32::consts::TAU;
        let r_out = rad_at(a, top_y) * 1.006;
        rim_outline.push(painter.project(
            camera,
            Vec3::new(cx + r_out * a.cos(), top_y - 0.004, cz + r_out * a.sin()),
        ));
    }
    scene.add(fill_node(
        poly_path(&rim_outline),
        linear((x_min, top_c.1), (x_max, top_c.1), rim_stops),
    ));
    let rim_bot_c = painter.project(camera, Vec3::new(cx, top_y - 0.05, cz));
    scene.add(fill_node(
        poly_path(&rim_outline),
        linear(
            top_c,
            rim_bot_c,
            vec![
                stop(0.0, (1.0, 0.86, 0.62), 0.10),
                stop(0.55, (1.0, 0.80, 0.52), 0.035),
                stop(1.0, (0.40, 0.22, 0.10), 0.0),
            ],
        ),
    ));

    let top_m = camera.plane_matrix(painter, top_y, PLANE_SCALE);
    let tc_local = (cx * PLANE_SCALE, cz * PLANE_SCALE);
    let mut top_disc = Path2D::new();
    for i in 0..80 {
        let a = i as f32 / 80.0 * std::f32::consts::TAU;
        let rr = radius * PLANE_SCALE * 0.925 * bg_wave(a);
        let px = tc_local.0 + rr * a.cos();
        let py = tc_local.1 + rr * a.sin();
        if i == 0 {
            top_disc.move_to(px, py);
        } else {
            top_disc.line_to(px, py);
        }
    }
    top_disc.close();
    scene.add(transformed_fill(
        top_disc,
        radial(
            tc_local,
            radius * PLANE_SCALE * 0.94,
            vec![
                stop(0.0, (0.92, 0.74, 0.48), 1.0),
                stop(0.28, (0.83, 0.67, 0.47), 1.0),
                stop(0.58, (0.74, 0.60, 0.44), 1.0),
                stop(0.85, (0.69, 0.56, 0.42), 1.0),
                stop(1.0, (0.67, 0.54, 0.40), 1.0),
            ],
        ),
        top_m,
    ));
    let mut pool = Path2D::new();
    pool.ellipse(
        tc_local.0,
        tc_local.1,
        radius * PLANE_SCALE * 0.44,
        radius * PLANE_SCALE * 0.44,
    );
    scene.add(transformed_fill(
        pool,
        radial(
            tc_local,
            radius * PLANE_SCALE * 0.50,
            vec![
                stop(0.0, (0.82, 0.63, 0.38), 0.92),
                stop(0.50, (0.62, 0.46, 0.29), 0.70),
                stop(1.0, (0.48, 0.36, 0.24), 0.0),
            ],
        ),
        top_m,
    ));
    let mut rim_arc = Path2D::new();
    for k in 0..=36 {
        let a = theta_c - 1.15 + 2.3 * k as f32 / 36.0;
        let px = tc_local.0 + radius * PLANE_SCALE * 0.855 * a.cos();
        let py = tc_local.1 + radius * PLANE_SCALE * 0.855 * a.sin();
        if k == 0 {
            rim_arc.move_to(px, py);
        } else {
            rim_arc.line_to(px, py);
        }
    }
    scene.add(transformed_stroke(
        rim_arc,
        rgba((1.0, 0.93, 0.78), 0.17),
        1.8,
        top_m,
    ));

    let wick_a = painter.project(camera, Vec3::new(cx, top_y, cz));
    let wick_b = painter.project(camera, Vec3::new(cx + 0.012, top_y + 0.058, cz + 0.005));
    let mut wick_path = Path2D::new();
    wick_path.move_to(wick_a.0, wick_a.1);
    wick_path.line_to(wick_b.0, wick_b.1);
    scene.add(stroke_node(
        wick_path,
        rgba((0.09, 0.055, 0.045), 0.92),
        painter.w(2.4),
    ));
    let mut hole = Path2D::new();
    hole.ellipse(
        tc_local.0,
        tc_local.1,
        radius * PLANE_SCALE * 0.09,
        radius * PLANE_SCALE * 0.07,
    );
    scene.add(transformed_fill(
        hole,
        Fill::Color(rgba((0.22, 0.15, 0.10), 1.0)),
        top_m,
    ));
}
