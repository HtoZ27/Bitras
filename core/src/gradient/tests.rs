//! Tests extracted from the parent module file (WP-19
//! pure move, no behavior change).

use super::*;

fn linear(start: (f32, f32), end: (f32, f32), stops: &[(f32, Color)]) -> LinearGradient {
    let out: Vec<GradientStop> = stops
        .iter()
        .map(|&(offset, color)| GradientStop { offset, color })
        .collect();
    LinearGradient {
        spread: crate::color::GradientSpread::Pad,
        interp: crate::color::InterpSpace::Srgb,
        start,
        end,
        stops: out,
        dither: false,
    }
}

fn radial(center: (f32, f32), radius: f32, stops: &[(f32, Color)]) -> RadialGradient {
    let out: Vec<GradientStop> = stops
        .iter()
        .map(|&(offset, color)| GradientStop { offset, color })
        .collect();
    RadialGradient {
        spread: crate::color::GradientSpread::Pad,
        interp: crate::color::InterpSpace::Srgb,
        center,
        radius,
        focal_radius: 0.0,
        focal_center: center,
        stops: out,
        dither: false,
    }
}

fn red() -> Color {
    Color::rgba(1.0, 0.0, 0.0, 1.0)
}
fn green() -> Color {
    Color::rgba(0.0, 1.0, 0.0, 1.0)
}
fn blue() -> Color {
    Color::rgba(0.0, 0.0, 1.0, 1.0)
}

#[test]
fn test_sample_stops_pad_and_interpolate() {
    let g = linear((0.0, 0.0), (10.0, 0.0), &[(0.25, red()), (0.75, blue())]);
    assert_eq!(sample_stops(&g.stops, 0.0), red());
    assert_eq!(sample_stops(&g.stops, 0.25), red());
    assert_eq!(sample_stops(&g.stops, 1.0), blue());
    let mid = sample_stops(&g.stops, 0.5);
    assert!((mid.r - 0.5).abs() < 1e-6 && (mid.b - 0.5).abs() < 1e-6);
    // Empty ramps are transparent, never black-opaque.
    assert_eq!(sample_stops(&[], 0.5).a, 0.0);
}

#[test]
fn test_radial_t_focal_anchors() {
    // F-061: concentric reduces to dist/radius.
    let g = radial((0.0, 0.0), 10.0, &[(0.0, red()), (1.0, blue())]);
    assert!((radial_t(&g, 5.0, 0.0) - 0.5).abs() < 1e-5);

    // Well-behaved (nested) focal: t=0 on the start circle, t=1 on
    // the end circle, and negative inside the start circle (the
    // focal centre solves |t|*d = fr + t*dr with t < 0).
    let mut nested = radial((50.0, 50.0), 40.0, &[(0.0, red()), (1.0, blue())]);
    nested.focal_radius = 10.0;
    nested.focal_center = (45.0, 50.0);
    assert_eq!(focal_point(&nested), (45.0, 50.0));
    let t_center = radial_t(&nested, 45.0, 50.0);
    assert!(
        (t_center + 2.0 / 7.0).abs() < 1e-5,
        "focal centre t={t_center}"
    );
    for pt in [(55.0, 50.0), (35.0, 50.0), (45.0, 60.0)] {
        let t = radial_t(&nested, pt.0, pt.1);
        assert!(t.abs() < 1e-4, "start circle {pt:?} t={t}");
    }
    for pt in [(90.0, 50.0), (10.0, 50.0), (50.0, 90.0), (50.0, 10.0)] {
        let t = radial_t(&nested, pt.0, pt.1);
        assert!((t - 1.0).abs() < 1e-4, "end circle {pt:?} t={t}");
    }
    // Pad shows the first stop inside the start circle; Decal is
    // transparent there (negative t is outside its domain).
    assert_color_close(
        sample_radial(&nested, 45.0, 50.0),
        red(),
        1e-4,
        "pad inside",
    );
    nested.spread = GradientSpread::Decal;
    assert_eq!(sample_radial(&nested, 45.0, 50.0).a, 0.0);

    // Intersecting circles (general focal): the greater-root sheet
    // is discontinuous -- the west end-circle point takes the far
    // quadratic root (23/3), the focal centre takes 5/3, and
    // off-axis points past the cone sheet mask transparent (NaN).
    let mut g2 = radial((0.0, 0.0), 10.0, &[(0.0, red()), (1.0, blue())]);
    g2.focal_radius = 5.0;
    g2.focal_center = (8.0, 0.0);
    assert!(
        (radial_t(&g2, 10.0, 0.0) - 1.0).abs() < 1e-4,
        "east end circle"
    );
    let west = radial_t(&g2, -10.0, 0.0);
    assert!((west - 23.0 / 3.0).abs() < 1e-4, "west end circle t={west}");
    let fc = radial_t(&g2, 8.0, 0.0);
    assert!((fc - 5.0 / 3.0).abs() < 1e-4, "focal centre t={fc}");
    // Off-axis points past the cone sheet (discriminant < 0) mask
    // transparent; axial points keep the far root (t=7 at (-8,0)).
    assert!((radial_t(&g2, -8.0, 0.0) - 7.0).abs() < 1e-4);
    assert!(radial_t(&g2, 0.0, 20.0).is_nan(), "masked cone region");
    assert_eq!(sample_radial(&g2, 0.0, 20.0).a, 0.0);
}

#[test]
fn test_radial_t_strip_and_hard_ring() {
    // Strip: equal radii, centres apart. Unit frame (F at origin,
    // C at (1,0)): the midpoint axis t = 0.5 + scaled_r0 = 1, the
    // start point t = scaled_r0 = 0.5, and points beyond the strip
    // (|y| > scaled_r0 in unit space) mask transparent.
    let mut strip = radial((20.0, 0.0), 10.0, &[(0.0, red()), (1.0, blue())]);
    strip.focal_radius = 10.0;
    strip.focal_center = (0.0, 0.0);
    assert!((radial_t(&strip, 10.0, 0.0) - 1.0).abs() < 1e-5);
    assert!((radial_t(&strip, 0.0, 0.0) - 0.5).abs() < 1e-5);
    assert!(radial_t(&strip, 10.0, 30.0).is_nan());
    assert_eq!(sample_radial(&strip, 10.0, 30.0).a, 0.0);

    // Pad hard ring: centres within 1/32768, radii equal within
    // 1/32768 -- first colour inside the end radius, last at/after.
    let mut ring = radial((50.00001, 50.0), 40.0, &[(0.0, red()), (1.0, blue())]);
    ring.focal_radius = 40.0;
    ring.focal_center = (50.0, 50.0);
    assert_color_close(sample_radial(&ring, 60.0, 50.0), red(), 1e-4, "ring inside");
    assert_color_close(
        sample_radial(&ring, 95.0, 50.0),
        blue(),
        1e-4,
        "ring outside",
    );
    // The same geometry under Repeat is invalid in tiny-skia (None).
    ring.spread = GradientSpread::Repeat;
    assert_eq!(sample_radial(&ring, 60.0, 50.0).a, 0.0);
    assert_eq!(sample_radial(&ring, 95.0, 50.0).a, 0.0);
}

#[test]
fn test_radial_t_focal_nested_keeps_far_period_root() {
    // Well-behaved focal (focal circle nested inside the end circle):
    // the valid sheet is the larger quadratic root. At high tiled
    // periods the opposite-side root can lie nearer 1, which used to
    // snap far tiles back to t=0 (the first stop).
    let mut g = radial((50.0, 50.0), 15.0, &[(0.0, red()), (1.0, blue())]);
    g.focal_radius = 5.0;
    g.focal_center = (45.0, 50.0);
    g.spread = GradientSpread::Repeat;
    let t = radial_t(&g, 100.0, 100.0);
    assert!(t > 5.0, "far corner should stay on the far period, got {t}");
    // The returned parameter must satisfy the interpolated-circle
    // equation for the nested (a < 0) sheet.
    let kx = g.focal_center.0 + (g.center.0 - g.focal_center.0) * t;
    let ky = g.focal_center.1 + (g.center.1 - g.focal_center.1) * t;
    let radius = g.focal_radius + (g.radius - g.focal_radius) * t;
    let residual = ((100.0 - kx).powi(2) + (100.0 - ky).powi(2)).sqrt() - radius;
    assert!(residual.abs() < 1e-2, "circle residual {residual}");
    let local = t.fract();
    assert_color_close(
        sample_radial(&g, 100.0, 100.0),
        Color::rgba(1.0 - local, 0.0, local, 1.0),
        1e-4,
        "far Repeat period color",
    );
    let mesh = radial_mesh(Rect::new(0.0, 0.0, 100.0, 100.0), [0.0; 4], &g);
    assert_mesh_matches_sampler(&mesh, &Gradient::Radial(g), 3, 0.02);
}

#[test]
fn test_sample_stops_premultiplied_midpoint() {
    // F-059: red(a=1) -> blue(a=0) midpoint is half-alpha RED
    // in premultiplied interpolation (straight interpolation
    // would give purple (0.5, 0, 0.5, 0.5)).
    let g = linear(
        (0.0, 0.0),
        (10.0, 0.0),
        &[(0.0, red()), (1.0, Color::rgba(0.0, 0.0, 1.0, 0.0))],
    );
    let mid = sample_stops(&g.stops, 0.5);
    assert!(
        mid.r > 0.95 && mid.g < 0.05 && mid.b < 0.05,
        "premul midpoint: {mid:?}"
    );
    assert!((mid.a - 0.5).abs() < 1e-6);
}

#[test]
fn test_linear_mesh_two_stops_is_exact() {
    let g = linear((0.0, 0.0), (100.0, 0.0), &[(0.0, red()), (1.0, blue())]);
    let mesh = linear_mesh(Rect::new(0.0, 0.0, 100.0, 40.0), [0.0; 4], &g);
    assert!(!mesh.is_empty());
    for v in &mesh {
        assert!((0.0..=100.0).contains(&v.x) && (0.0..=40.0).contains(&v.y));
        // Colour must follow x: red at the left, blue at the right.
        let t = v.x / 100.0;
        assert!((v.color.r - (1.0 - t)).abs() < 1e-4);
        assert!((v.color.b - t).abs() < 1e-4);
    }
    let left = mesh.iter().find(|v| v.x <= 0.01).expect("left vertex");
    let right = mesh.iter().find(|v| v.x >= 99.99).expect("right vertex");
    assert_eq!(left.color, red());
    assert_eq!(right.color, blue());
}

#[test]
fn test_linear_mesh_pads_outside_gradient_vector() {
    // Gradient vector spans only the middle half of the rect; the
    // unpainted flanks must still be covered with the clamped edge
    // colours (SpreadMode::Pad), matching tiny-skia and the software
    // backend, instead of leaving transparent holes.
    let g = linear((25.0, 0.0), (75.0, 0.0), &[(0.0, red()), (1.0, blue())]);
    let mesh = linear_mesh(Rect::new(0.0, 0.0, 100.0, 40.0), [0.0; 4], &g);
    assert!(!mesh.is_empty());
    let left = mesh
        .iter()
        .find(|v| v.x <= 0.01)
        .expect("left flank vertex");
    assert_eq!(left.color, red());
    let right = mesh
        .iter()
        .find(|v| v.x >= 99.99)
        .expect("right flank vertex");
    assert_eq!(right.color, blue());
}

#[test]
fn test_linear_mesh_whole_rect_covered_when_vector_inside() {
    // A degenerate-ish short vector inside a rounded rect must still
    // cover every outline vertex (Pad colours beyond both ends).
    let g = linear((40.0, 30.0), (60.0, 30.0), &[(0.0, red()), (1.0, blue())]);
    let mesh = linear_mesh(Rect::new(0.0, 0.0, 100.0, 60.0), [16.0; 4], &g);
    for corner in [(40.0, 0.0), (100.0, 60.0), (0.0, 60.0)] {
        assert!(
            mesh.iter()
                .any(|v| (v.x - corner.0).abs() < 16.5 && (v.y - corner.1).abs() < 16.5),
            "rounded corner near {corner:?} must be covered by the padded mesh"
        );
    }
}

#[test]
fn test_linear_mesh_three_stops_keeps_middle_stop() {
    let g = linear(
        (0.0, 0.0),
        (100.0, 0.0),
        &[(0.0, red()), (0.5, green()), (1.0, blue())],
    );
    let mesh = linear_mesh(Rect::new(0.0, 0.0, 100.0, 20.0), [0.0; 4], &g);
    // Stop boundaries split the rect into two bands (12 vertices, not 6).
    assert!(
        mesh.len() >= 12,
        "expected band split, got {} verts",
        mesh.len()
    );
    let middle = mesh
        .iter()
        .find(|v| (v.x - 50.0).abs() < 1e-3)
        .expect("middle-stop vertex");
    assert_eq!(middle.color, green());
    // The old corner-only interpolation produced purple here.
    assert!(middle.color.g > 0.99 && middle.color.r < 0.01);
}

#[test]
fn test_linear_mesh_honors_rounded_corners() {
    let g = linear((0.0, 0.0), (100.0, 0.0), &[(0.0, red()), (1.0, blue())]);
    let mesh = linear_mesh(Rect::new(0.0, 0.0, 100.0, 60.0), [16.0; 4], &g);
    // No vertex may sit in the cut corner triangle outside the arc.
    assert!(
        !mesh.iter().any(|v| v.x < 4.0 && v.y < 4.0),
        "rounded corner must be cut"
    );
    // The straight edges still reach the rect bounds.
    assert!(mesh.iter().any(|v| (v.x - 100.0).abs() < 0.01));
    assert!(mesh.iter().any(|v| (v.y - 60.0).abs() < 0.01));
}

#[test]
fn test_radial_mesh_center_and_pad_edge() {
    let g = radial(
        (50.0, 30.0),
        20.0,
        &[(0.0, red()), (0.5, green()), (1.0, blue())],
    );
    let mesh = radial_mesh(Rect::new(0.0, 0.0, 100.0, 60.0), [0.0; 4], &g);
    assert!(!mesh.is_empty());
    let center = mesh
        .iter()
        .find(|v| (v.x - 50.0).abs() < 1e-3 && (v.y - 30.0).abs() < 1e-3)
        .expect("centre vertex");
    assert_eq!(center.color, red());
    // Beyond the radius the Pad colour is the last stop (blue).
    let corner = mesh
        .iter()
        .find(|v| v.x < 0.01 && v.y < 0.01)
        .expect("corner vertex");
    assert_eq!(corner.color, blue());
    // A ring sits on the half-radius stop; the old white rectangle had
    // no green anywhere.
    assert!(
        mesh.iter().any(|v| {
            let d = (v.x - 50.0).hypot(v.y - 30.0);
            (d - 10.0).abs() < 1e-3 && v.color.g > 0.99
        }),
        "mesh must carry the intermediate stop ring"
    );
}

#[test]
fn test_radial_mesh_honors_rounded_corners() {
    let g = radial((50.0, 30.0), 40.0, &[(0.0, red()), (1.0, blue())]);
    let mesh = radial_mesh(Rect::new(0.0, 0.0, 100.0, 60.0), [16.0; 4], &g);
    assert!(!mesh.iter().any(|v| v.x < 4.0 && v.y < 4.0));
    assert!(mesh.iter().any(|v| (v.x - 100.0).abs() < 0.01));
}

#[test]
fn test_degenerate_gradients_emit_nothing() {
    let empty = linear((0.0, 0.0), (10.0, 0.0), &[]);
    assert!(linear_mesh(Rect::new(0.0, 0.0, 10.0, 10.0), [0.0; 4], &empty).is_empty());
    let zero = radial((5.0, 5.0), 0.0, &[(0.0, red()), (1.0, blue())]);
    assert!(radial_mesh(Rect::new(0.0, 0.0, 10.0, 10.0), [0.0; 4], &zero).is_empty());
    let zero_rect = linear((0.0, 0.0), (10.0, 0.0), &[(0.0, red()), (1.0, blue())]);
    assert!(linear_mesh(Rect::new(0.0, 0.0, 0.0, 10.0), [0.0; 4], &zero_rect).is_empty());
    // D-17: zero-length linear gradient (start == end) paints
    // nothing in both the mesh and per-point sampling paths.
    let degenerate = linear((5.0, 5.0), (5.0, 5.0), &[(0.0, red()), (1.0, blue())]);
    assert!(
        linear_mesh(Rect::new(0.0, 0.0, 10.0, 10.0), [0.0; 4], &degenerate).is_empty(),
        "degenerate linear mesh must emit nothing"
    );
    let sampled = sample(&Gradient::Linear(degenerate), 5.0, 5.0);
    assert_eq!(
        sampled.a, 0.0,
        "degenerate linear sample must be transparent"
    );
}

#[test]
fn test_transformed_mesh_affine_keeps_diamond() {
    let (s, c) = (45.0f32).to_radians().sin_cos();
    let (cx, cy) = (40.0f32, 40.0f32);
    let rotate = [
        c,
        s,
        0.0,
        0.0,
        -s,
        c,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        cx - c * cx + s * cy,
        cy - s * cx - c * cy,
        0.0,
        1.0,
    ];
    let g = Gradient::Linear(linear(
        (20.0, 40.0),
        (60.0, 40.0),
        &[(0.0, red()), (1.0, blue())],
    ));
    let mesh = transformed_mesh(Rect::new(20.0, 20.0, 40.0, 40.0), [0.0; 4], &g, &rotate);
    assert!(!mesh.is_empty());
    // The 45 deg diamond spans 11.716..68.284; an AABB would span 20..60.
    assert!(mesh.iter().all(|v| v.x >= 11.0 && v.x <= 69.0));
    assert!(mesh.iter().all(|v| v.y >= 11.0 && v.y <= 69.0));
    assert!(
        mesh.iter()
            .any(|v| (v.x - 40.0).abs() < 0.1 && (v.y - 11.716).abs() < 0.1),
        "top vertex must be projected, not kept at the rect corner"
    );
    let top = mesh
        .iter()
        .find(|v| (v.x - 40.0).abs() < 0.1 && (v.y - 11.716).abs() < 0.1)
        .unwrap();
    assert!(
        top.color.r > 0.99,
        "top vertex sits on the local start stop"
    );
    let bottom = mesh
        .iter()
        .find(|v| (v.x - 40.0).abs() < 0.1 && (v.y - 68.284).abs() < 0.1)
        .unwrap();
    assert!(
        bottom.color.b > 0.99,
        "bottom vertex sits on the local end stop"
    );
}

#[test]
fn test_transformed_mesh_projective_shrinks_far_edge() {
    let m = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.001, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let g = Gradient::Linear(linear(
        (0.0, 50.0),
        (100.0, 50.0),
        &[(0.0, red()), (1.0, blue())],
    ));
    let mesh = transformed_mesh(Rect::new(0.0, 0.0, 100.0, 100.0), [0.0; 4], &g, &m);
    assert!(!mesh.is_empty());
    // w = 1 + 0.001*y: the far (bottom) edge shrinks from 100 to 90.9.
    assert!(
        mesh.iter()
            .any(|v| (v.x - 100.0).abs() < 0.1 && v.y.abs() < 0.1),
        "near top-right corner stays at x=100"
    );
    assert!(
        mesh.iter()
            .any(|v| (v.x - 90.909).abs() < 0.1 && (v.y - 90.909).abs() < 0.1),
        "far corner must be divided by w"
    );
    assert!(
        mesh.iter().all(|v| v.x <= 100.1 && v.y <= 100.1),
        "projective shrinkage must not be replaced by the AABB"
    );
}

#[test]
fn test_inverse_homography_roundtrip() {
    let m = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.001, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let inverse = inverse_homography(&m).expect("invertible");
    let (sx, sy) = project_point(&m, 37.0, 82.0).unwrap();
    let (lx, ly) = inverse_project(&inverse, sx, sy).unwrap();
    assert!((lx - 37.0).abs() < 1e-3, "local x roundtrip: {lx}");
    assert!((ly - 82.0).abs() < 1e-3, "local y roundtrip: {ly}");
}
fn sweep(
    center: (f32, f32),
    start_angle: f32,
    end_angle: f32,
    stops: &[(f32, Color)],
) -> SweepGradient {
    let out: Vec<GradientStop> = stops
        .iter()
        .map(|&(offset, color)| GradientStop { offset, color })
        .collect();
    SweepGradient {
        interp: crate::color::InterpSpace::Srgb,
        center,
        start_angle,
        end_angle,
        stops: out,
        dither: false,
    }
}

#[test]
fn test_sample_sweep_angles_and_pad() {
    let g = sweep(
        (50.0, 50.0),
        0.0,
        std::f32::consts::TAU,
        &[(0.0, red()), (1.0, blue())],
    );
    // +X is the start stop; +Y is a quarter turn (clockwise in Y-down).
    let right = sample_sweep(&g, 100.0, 50.0);
    assert!(
        right.r > 0.99 && right.b < 0.01,
        "angle 0 must be red: {right:?}"
    );
    let down = sample_sweep(&g, 50.0, 100.0);
    assert!((down.r - 0.75).abs() < 1e-5 && (down.b - 0.25).abs() < 1e-5);
    let left = sample_sweep(&g, 0.0, 50.0);
    assert!((left.r - 0.5).abs() < 1e-5 && (left.b - 0.5).abs() < 1e-5);
    let up = sample_sweep(&g, 50.0, 0.0);
    assert!((up.r - 0.25).abs() < 1e-5 && (up.b - 0.75).abs() < 1e-5);
}

#[test]
fn test_sample_sweep_partial_arc_and_pad() {
    // A quarter-ish arc from 1 rad to 2 rad.
    let g = sweep((0.0, 0.0), 1.0, 2.0, &[(0.0, red()), (1.0, blue())]);
    let at_start = sample_sweep(&g, 1.0f32.cos(), 1.0f32.sin());
    assert!(
        at_start.r > 0.99 && at_start.b < 0.01,
        "start angle is red: {at_start:?}"
    );
    let at_end = sample_sweep(&g, 2.0f32.cos(), 2.0f32.sin());
    assert!(
        at_end.b > 0.99 && at_end.r < 0.01,
        "end angle is blue: {at_end:?}"
    );
    let between = sample_sweep(&g, 1.5f32.cos(), 1.5f32.sin());
    assert!((between.r - 0.5).abs() < 1e-5 && (between.b - 0.5).abs() < 1e-5);
    // Outside the arc the reference formula clamps: angles after the end
    // pad to the last stop, angles before the start pad to the first.
    let after = sample_sweep(&g, 2.5f32.cos(), 2.5f32.sin());
    assert!(
        after.b > 0.99,
        "past the end clamps to the last stop: {after:?}"
    );
    let before = sample_sweep(&g, 0.5f32.cos(), 0.5f32.sin());
    assert!(
        before.r > 0.99,
        "before the start clamps to the first stop: {before:?}"
    );
}

#[test]
fn test_sample_sweep_degenerate_and_empty() {
    // peniko/vello require end > start; a reversed or zero-width sweep is
    // degenerate and paints the first stop (never an invented reverse
    // ramp), matching vello's encoder.
    for (start, end) in [(2.0, 1.0), (1.0, 1.0)] {
        let g = sweep((0.0, 0.0), start, end, &[(0.0, red()), (1.0, blue())]);
        for angle in [0.0f32, 0.5, 1.5, 3.0, 5.0] {
            let c = sample_sweep(&g, angle.cos(), angle.sin());
            assert!(
                c.r > 0.99 && c.b < 0.01,
                "degenerate sweep is the first stop: {c:?}"
            );
        }
    }

    let empty = sweep((0.0, 0.0), 0.0, 1.0, &[]);
    assert_eq!(sample_sweep(&empty, 1.0, 0.0).a, 0.0);
}

#[test]
fn test_sample_sweep_seam_matches_reference_unwrapped_formula() {
    // Reference contract: angles are not wrapped relative to start_angle.
    // A 315deg -> 401deg arc therefore paints its [315, 360) part and
    // pads the wrapped [0, 41) part to the first stop. Callers rotate the
    // paint transform to move the seam; this test pins the reference
    // behavior so software and GPU cannot disagree silently.
    let g = sweep(
        (0.0, 0.0),
        std::f32::consts::TAU * 0.875,
        std::f32::consts::TAU * 1.125,
        &[(0.0, red()), (1.0, blue())],
    );
    let before_seam = sample_sweep(&g, 6.1f32.cos(), 6.1f32.sin());
    // t = (6.1 - 5.4978) / 1.5708 = 0.3834 -> red 0.6166.
    assert!(
        (before_seam.r - 0.6166).abs() < 0.02 && before_seam.b > 0.36,
        "mid-arc: {before_seam:?}"
    );
    let after_seam = sample_sweep(&g, 0.2f32.cos(), 0.2f32.sin());
    assert!(
        after_seam.r > 0.99,
        "wrapped side pads to first: {after_seam:?}"
    );
}

#[test]
fn test_sweep_mesh_center_and_stop_alignment() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let g = sweep(
        (50.0, 50.0),
        0.0,
        std::f32::consts::TAU,
        &[(0.0, red()), (0.5, green()), (1.0, blue())],
    );
    let mesh = sweep_mesh(rect, [0.0; 4], &g);
    assert!(!mesh.is_empty());
    assert!(
        mesh.iter()
            .all(|v| v.x >= -0.01 && v.x <= 100.01 && v.y >= -0.01 && v.y <= 100.01),
        "sweep mesh must stay inside the rect"
    );
    let at = |x: f32, y: f32| {
        mesh.iter()
            .filter(|v| (v.x - x).abs() < 0.6 && (v.y - y).abs() < 0.6)
            .map(|v| v.color)
            .next()
    };
    let right = at(100.0, 50.0).expect("start ray vertex");
    assert!(
        right.r > 0.99 && right.g < 0.01,
        "start ray is red: {right:?}"
    );
    let down = at(50.0, 100.0).expect("quarter-turn vertex");
    assert!(
        down.r > 0.48 && down.r < 0.52 && down.g > 0.48 && down.g < 0.52,
        "quarter turn sits between red and green: {down:?}"
    );
    let left = at(0.0, 50.0).expect("half-turn vertex");
    assert!(
        left.g > 0.99 && left.r < 0.01 && left.b < 0.01,
        "half turn is green: {left:?}"
    );
    let up = at(50.0, 0.0).expect("three-quarter vertex");
    assert!(
        up.g > 0.48 && up.g < 0.52 && up.b > 0.48 && up.b < 0.52,
        "three-quarter turn sits between green and blue: {up:?}"
    );
}

#[test]
fn test_sweep_mesh_outside_center_covers_rect() {
    let rect = Rect::new(0.0, 0.0, 100.0, 80.0);
    let g = sweep(
        (-40.0, 40.0),
        0.0,
        std::f32::consts::TAU,
        &[(0.0, red()), (1.0, blue())],
    );
    let mesh = sweep_mesh(rect, [0.0; 4], &g);
    assert!(
        !mesh.is_empty(),
        "an outside centre must still cover the shape"
    );
    assert!(
        mesh.iter()
            .all(|v| v.x >= -0.01 && v.x <= 100.01 && v.y >= -0.01 && v.y <= 80.01),
        "mesh vertices must stay on the outline"
    );
    assert!(
        mesh.iter().any(|v| v.x > 99.0),
        "the far edge must be covered when the centre is outside"
    );
    let colours: std::collections::BTreeSet<(u8, u8)> = mesh
        .iter()
        .map(|v| ((v.color.r * 255.0) as u8, (v.color.b * 255.0) as u8))
        .collect();
    assert!(colours.len() > 1, "an outside-centre sweep must still vary");
}

#[test]
fn test_sample_stops_decal_transparent_outside() {
    // F-042: Decal is transparent outside [0, 1], Pad inside.
    let mut g = linear((0.0, 0.0), (10.0, 0.0), &[(0.0, red()), (1.0, blue())]);
    g.spread = GradientSpread::Decal;
    assert_eq!(sample_stops_spread(&g.stops, -0.25, g.spread).a, 0.0);
    assert_eq!(sample_stops_spread(&g.stops, 1.25, g.spread).a, 0.0);
    assert_eq!(sample_stops_spread(&g.stops, 0.0, g.spread), red());
    assert_eq!(sample_stops_spread(&g.stops, 1.0, g.spread), blue());
    let mid = sample_stops_spread(&g.stops, 0.5, g.spread);
    assert!((mid.r - 0.5).abs() < 1e-6 && (mid.b - 0.5).abs() < 1e-6);
}

#[test]
fn test_linear_mesh_decal_confined_to_domain() {
    // F-042: mesh geometry must not extend past the [start, end]
    // strip (outer Pad regions are dropped, not clamped).
    let mut g = linear((25.0, 0.0), (75.0, 0.0), &[(0.0, red()), (1.0, blue())]);
    g.spread = GradientSpread::Decal;
    let mesh = linear_mesh(Rect::new(0.0, 0.0, 100.0, 40.0), [0.0; 4], &g);
    assert!(!mesh.is_empty(), "the domain strip must still paint");
    assert!(
        mesh.iter().all(|v| (24.9..=75.1).contains(&v.x)),
        "decal mesh must stay inside the domain strip"
    );
    assert!(
        mesh.iter().any(|v| v.x > 74.0 && v.color.b > 0.9),
        "the end edge must carry the last stop"
    );
}

#[test]
fn test_radial_mesh_decal_confined_to_radius() {
    // F-042: radial mesh geometry stops at the gradient radius.
    let mut g = radial((50.0, 50.0), 20.0, &[(0.0, red()), (1.0, blue())]);
    g.spread = GradientSpread::Decal;
    let mesh = radial_mesh(Rect::new(0.0, 0.0, 100.0, 100.0), [0.0; 4], &g);
    assert!(!mesh.is_empty(), "the disc must still paint");
    assert!(
        mesh.iter().all(|v| (v.x - 50.0).hypot(v.y - 50.0) <= 20.1),
        "decal mesh must stay inside the gradient radius"
    );
}

#[test]
fn test_apply_spread_wraps_parameter() {
    // Pad clamps.
    assert_eq!(apply_spread(GradientSpread::Pad, -0.5), 0.0);
    assert_eq!(apply_spread(GradientSpread::Pad, 1.5), 1.0);
    assert_eq!(apply_spread(GradientSpread::Pad, 0.25), 0.25);
    // Repeat tiles with period 1.
    assert_eq!(apply_spread(GradientSpread::Repeat, 1.25), 0.25);
    assert_eq!(apply_spread(GradientSpread::Repeat, 2.0), 0.0);
    assert_eq!(apply_spread(GradientSpread::Repeat, -0.25), 0.75);
    // Reflect mirrors every period (triangle wave).
    assert_eq!(apply_spread(GradientSpread::Reflect, 1.25), 0.75);
    assert_eq!(apply_spread(GradientSpread::Reflect, 2.25), 0.25);
    assert_eq!(apply_spread(GradientSpread::Reflect, 3.0), 1.0);
    assert_eq!(apply_spread(GradientSpread::Reflect, -0.25), 0.25);
    // NaN maps to the ramp start for direct callers. +inf follows
    // the clamp/tile limits (Pad clamps to 1; the tile formulas
    // normalize the inf-inf NaN to 0), matching tiny-skia overflow.
    assert_eq!(apply_spread(GradientSpread::Repeat, f32::NAN), 0.0);
    assert_eq!(apply_spread(GradientSpread::Pad, f32::NAN), 0.0);
    assert_eq!(apply_spread(GradientSpread::Pad, f32::INFINITY), 1.0);
    assert_eq!(apply_spread(GradientSpread::Repeat, f32::INFINITY), 0.0);
    assert_eq!(apply_spread(GradientSpread::Reflect, f32::INFINITY), 0.0);
    assert_eq!(apply_spread(GradientSpread::Pad, f32::NEG_INFINITY), 0.0);
}

#[test]
fn test_linear_mesh_repeat_and_reflect_tile_beyond_vector() {
    let rect = Rect::new(0.0, 0.0, 100.0, 20.0);
    let stops = [
        (0.0, red()),
        (0.5, Color::rgba(0.0, 1.0, 0.0, 1.0)),
        (1.0, blue()),
    ];
    let base = linear((0.0, 0.0), (50.0, 0.0), &stops);
    let pad = linear_mesh(rect, [0.0; 4], &base);

    let mut repeat = base.clone();
    repeat.spread = GradientSpread::Repeat;
    let mesh = linear_mesh(rect, [0.0; 4], &repeat);
    assert!(
        mesh.len() > pad.len(),
        "repeat bands must tessellate more than pad ({} vs {})",
        mesh.len(),
        pad.len()
    );
    // At x=50 (t=1) the seam is hard: the left band ends blue, the
    // right band restarts red (both vertices exist at the boundary).
    let seam: Vec<&GradientVertex> = mesh.iter().filter(|v| (v.x - 50.0).abs() < 0.5).collect();
    assert!(
        seam.iter().any(|v| v.color.b > 0.9),
        "left band must end at the last stop (blue) at t=1"
    );
    assert!(
        seam.iter().any(|v| v.color.r > 0.9),
        "right band must restart at the first stop (red) at t=1"
    );
    // x=75 is t=1.5 -> wrapped 0.5 -> the green middle stop.
    let green = mesh
        .iter()
        .find(|v| (v.x - 75.0).abs() < 0.5)
        .expect("a band boundary vertex at x=75");
    assert!(
        green.color.g > 0.9,
        "repeat wraps t=1.5 to the middle stop, got {:?}",
        green.color
    );

    let mut reflect = base.clone();
    reflect.spread = GradientSpread::Reflect;
    let mesh = linear_mesh(rect, [0.0; 4], &reflect);
    // At x=50 (t=1) reflect mirrors: still the last stop (blue).
    let at50 = mesh
        .iter()
        .find(|v| (v.x - 50.0).abs() < 0.5)
        .expect("a band boundary vertex at x=50");
    assert!(
        at50.color.b > 0.9 && at50.color.r < 0.1,
        "reflect reaches the last stop at t=1, got {:?}",
        at50.color
    );
    // x=75 is t=1.5 -> mirrored 0.5 -> green.
    let green = mesh
        .iter()
        .find(|v| (v.x - 75.0).abs() < 0.5)
        .expect("a band boundary vertex at x=75");
    assert!(
        green.color.g > 0.9,
        "reflect mirrors t=1.5 onto the middle stop, got {:?}",
        green.color
    );
}

#[test]
fn test_radial_mesh_repeat_tiles_beyond_radius() {
    let rect = Rect::new(0.0, 0.0, 200.0, 200.0);
    let stops = [(0.0, red()), (1.0, blue())];
    let base = radial((100.0, 100.0), 50.0, &stops);
    let pad = radial_mesh(rect, [0.0; 4], &base);

    let mut repeat = base.clone();
    repeat.spread = GradientSpread::Repeat;
    let mesh = radial_mesh(rect, [0.0; 4], &repeat);
    assert!(
        mesh.len() > pad.len(),
        "repeat rings must tessellate more than pad ({} vs {})",
        mesh.len(),
        pad.len()
    );
    // On the +x ray at distance 50 (t=1) the seam is hard: inner band
    // ends blue, next tile restarts red -- both at the same point.
    let seam: Vec<&GradientVertex> = mesh
        .iter()
        .filter(|v| (v.x - 150.0).abs() < 0.5 && (v.y - 100.0).abs() < 0.5)
        .collect();
    assert!(!seam.is_empty(), "ring vertices one radius out on +x");
    assert!(
        seam.iter().any(|v| v.color.r > 0.9),
        "repeat restarts the ramp at t=1 (red vertex present)"
    );
    assert!(
        seam.iter().any(|v| v.color.b > 0.9),
        "inner band ends at the last stop at t=1 (blue vertex present)"
    );
}

#[test]
fn test_radial_mesh_off_center_hard_stop_stays_hard() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let stops = [(0.0, green()), (0.5, red()), (0.5, blue()), (1.0, blue())];
    let g = radial((-10.0, 50.0), 30.0, &stops);
    let mesh = radial_mesh(rect, [0.0; 4], &g);
    let gradient = Gradient::Radial(g);
    // (2.5, 64.5) is t=0.638, past the t=0.5 hard stop: it must be
    // solid blue, not a red/blue blend pulled by the seam vertex.
    assert_color_close(
        mesh_color_at(&mesh, 2.5, 64.5),
        blue(),
        0.02,
        "off-centre radial past hard stop",
    );
    for (x, y) in [(0.5, 55.5), (0.5, 58.5), (0.5, 62.5), (58.5, 62.5)] {
        let expected = sample(&gradient, x, y);
        assert_color_close(
            mesh_color_at(&mesh, x, y),
            expected,
            0.02,
            "off-centre radial pad hard stop",
        );
    }
}

#[test]
fn test_radial_mesh_off_center_repeat_and_reflect_bands() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let points = [
        (7.5, 0.5),
        (0.5, 55.5),
        (25.5, 50.5),
        (53.5, 50.5),
        (58.5, 62.5),
        (0.5, 10.5),
    ];
    let base = radial((-10.0, 50.0), 30.0, &[(0.0, red()), (1.0, blue())]);
    for spread in [GradientSpread::Repeat, GradientSpread::Reflect] {
        let mut g = base.clone();
        g.spread = spread;
        let mesh = radial_mesh(rect, [0.0; 4], &g);
        let gradient = Gradient::Radial(g);
        for (x, y) in points {
            let expected = sample(&gradient, x, y);
            assert_color_close(
                mesh_color_at(&mesh, x, y),
                expected,
                0.02,
                "off-centre tiled radial band",
            );
        }
    }
    // (7.5, 0.5) sits at t=1.750 on a sector starting at the t=1 ring:
    // rounding that boundary a hair below 1 used to classify the whole
    // band as the increasing period and smear the wrong tile.
    let mut repeat = base.clone();
    repeat.spread = GradientSpread::Repeat;
    let mesh = radial_mesh(rect, [0.0; 4], &repeat);
    assert_color_close(
        mesh_color_at(&mesh, 7.5, 0.5),
        Color::rgba(0.25, 0.0, 0.75, 1.0),
        0.02,
        "off-centre repeat third tile",
    );
    let mut reflect = base.clone();
    reflect.spread = GradientSpread::Reflect;
    let mesh = radial_mesh(rect, [0.0; 4], &reflect);
    assert_color_close(
        mesh_color_at(&mesh, 7.5, 0.5),
        Color::rgba(0.75, 0.0, 0.25, 1.0),
        0.02,
        "off-centre reflect odd period",
    );

    // Hard stop repeated across tiles stays hard away from seams.
    let mut hard = radial(
        (-10.0, 50.0),
        30.0,
        &[(0.0, green()), (0.5, red()), (0.5, blue()), (1.0, blue())],
    );
    hard.spread = GradientSpread::Repeat;
    let mesh = radial_mesh(rect, [0.0; 4], &hard);
    let gradient = Gradient::Radial(hard);
    for (x, y) in [(0.5, 10.5), (0.5, 1.5), (58.5, 62.5)] {
        let expected = sample(&gradient, x, y);
        assert_color_close(
            mesh_color_at(&mesh, x, y),
            expected,
            0.02,
            "off-centre repeat hard stop",
        );
    }
}

#[test]
fn test_radial_mesh_off_center_decal_and_rounded_clip() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let mut decal = radial((-10.0, 50.0), 30.0, &[(0.0, red()), (1.0, blue())]);
    decal.spread = GradientSpread::Decal;
    let mesh = radial_mesh(rect, [0.0; 4], &decal);
    let gradient = Gradient::Radial(decal.clone());
    // Points inside the end circle; (0.5, 75.5) is near the circle's
    // outline crossing and used to be uncovered when the closing ray
    // was dropped as if tangent.
    for (x, y) in [(0.5, 75.5), (0.5, 60.5), (2.5, 64.5), (10.5, 55.5)] {
        let expected = sample(&gradient, x, y);
        assert!(expected.a > 0.0);
        assert_color_close(
            mesh_color_at(&mesh, x, y),
            expected,
            0.02,
            "off-centre decal inside cap",
        );
    }
    assert!(
        mesh_color_at_opt(&mesh, 50.5, 50.5).is_none(),
        "decal mesh must stop at the gradient radius"
    );
    assert!(
        mesh_color_at_opt(&mesh, 90.5, 50.5).is_none(),
        "decal mesh must not cover points beyond the cap"
    );

    let mut decal_hard = radial(
        (-10.0, 50.0),
        30.0,
        &[(0.0, green()), (0.5, red()), (0.5, blue()), (1.0, blue())],
    );
    decal_hard.spread = GradientSpread::Decal;
    let hard_mesh = radial_mesh(rect, [0.0; 4], &decal_hard);
    assert_color_close(
        mesh_color_at(&hard_mesh, 0.5, 75.5),
        blue(),
        0.02,
        "off-centre decal hard stop near cap edge",
    );

    let empty = radial((-20.0, 50.0), 5.0, &[(0.0, red()), (1.0, blue())]);
    let mut empty_decal = empty;
    empty_decal.spread = GradientSpread::Decal;
    assert!(radial_mesh(rect, [0.0; 4], &empty_decal).is_empty());

    // Rounded outline with an off-shape centre: interior bands clip to
    // the rounded outline, and the rounded corner stays unpainted.
    let rounded = radial(
        (-15.0, 45.0),
        35.0,
        &[(0.0, red()), (0.5, green()), (1.0, blue())],
    );
    let rounded_mesh = radial_mesh(rect, [16.0; 4], &rounded);
    let rounded_grad = Gradient::Radial(rounded.clone());
    for (x, y) in [(0.5, 75.5), (30.5, 50.5), (50.5, 50.5), (50.5, 10.5)] {
        let expected = sample(&rounded_grad, x, y);
        assert_color_close(
            mesh_color_at(&rounded_mesh, x, y),
            expected,
            0.02,
            "off-centre rounded radial interior",
        );
    }
    assert!(
        mesh_color_at_opt(&rounded_mesh, 0.5, 0.5).is_none(),
        "rounded corner must stay clipped"
    );
    let mut rounded_decal = rounded;
    rounded_decal.spread = GradientSpread::Decal;
    let rounded_decal_mesh = radial_mesh(rect, [16.0; 4], &rounded_decal);
    assert_color_close(
        mesh_color_at(&rounded_decal_mesh, 0.5, 75.5),
        sample(&Gradient::Radial(rounded_decal), 0.5, 75.5),
        0.02,
        "off-centre rounded decal near cap edge",
    );
    assert!(
        mesh_color_at_opt(&rounded_decal_mesh, 0.5, 0.5).is_none(),
        "rounded decal corner must stay clipped"
    );
}

#[test]
fn test_transparent_stop_hue_does_not_bleed_through_mesh() {
    // A fully transparent stop with nonzero RGB has no premultiplied
    // light; canonicalizing it keeps straight vertex-colour
    // interpolation from bleeding green into the fading red band.
    let mut g = radial(
        (-10.0, 50.0),
        30.0,
        &[
            (0.0, red()),
            (0.5, Color::rgba(0.0, 1.0, 0.0, 0.0)),
            (1.0, blue()),
        ],
    );
    g.spread = GradientSpread::Repeat;
    let mesh = radial_mesh(Rect::new(0.0, 0.0, 100.0, 100.0), [0.0; 4], &g);
    let c = mesh_color_at(&mesh, 92.5, 44.5);
    assert!(
        c.g <= 0.01 && c.b <= 0.01,
        "transparent green stop must not bleed into the fade: {c:?}"
    );
    let expected = sample(&Gradient::Radial(g), 92.5, 44.5);
    assert!(
        (c.r * c.a - expected.r * expected.a).abs() < 0.08,
        "premultiplied fade stays close to the sampler: mesh {c:?}, sample {expected:?}"
    );
}

fn mesh_color_at_opt(mesh: &[GradientVertex], x: f32, y: f32) -> Option<Color> {
    for tri in mesh.as_chunks::<3>().0.iter() {
        let (a, b, c) = (tri[0], tri[1], tri[2]);
        let den = (b.y - c.y) * (a.x - c.x) + (c.x - b.x) * (a.y - c.y);
        if den.abs() < 1e-9 {
            continue;
        }
        let w0 = ((b.y - c.y) * (x - c.x) + (c.x - b.x) * (y - c.y)) / den;
        let w1 = ((c.y - a.y) * (x - c.x) + (a.x - c.x) * (y - c.y)) / den;
        let w2 = 1.0 - w0 - w1;
        if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
            let mix = |c0: f32, c1: f32, c2: f32| w0 * c0 + w1 * c1 + w2 * c2;
            return Some(Color::rgba(
                mix(a.color.r, b.color.r, c.color.r),
                mix(a.color.g, b.color.g, c.color.g),
                mix(a.color.b, b.color.b, c.color.b),
                mix(a.color.a, b.color.a, c.color.a),
            ));
        }
    }
    None
}

fn mesh_color_at(mesh: &[GradientVertex], x: f32, y: f32) -> Color {
    mesh_color_at_opt(mesh, x, y)
        .unwrap_or_else(|| panic!("point ({x}, {y}) is not covered by the mesh"))
}

fn assert_color_close(actual: Color, expected: Color, tol: f32, label: &str) {
    assert!(
        (actual.r - expected.r).abs() <= tol
            && (actual.g - expected.g).abs() <= tol
            && (actual.b - expected.b).abs() <= tol
            && (actual.a - expected.a).abs() <= tol,
        "{label}: actual {actual:?}, expected {expected:?}"
    );
}

#[test]
fn test_linear_mesh_hard_stop_is_not_smeared_into_next_band() {
    let g = linear(
        (0.0, 0.0),
        (100.0, 0.0),
        &[(0.0, red()), (0.5, red()), (0.5, blue()), (1.0, blue())],
    );
    let mesh = linear_mesh(Rect::new(0.0, 0.0, 100.0, 20.0), [0.0; 4], &g);
    // The band before the seam is constant red, the band after is
    // constant blue. Sampling both seam vertices from the shared stop
    // used to turn the following band into a red->blue ramp.
    assert_color_close(
        mesh_color_at(&mesh, 25.0, 10.0),
        red(),
        1e-4,
        "before hard stop",
    );
    assert_color_close(
        mesh_color_at(&mesh, 75.0, 10.0),
        blue(),
        1e-4,
        "after hard stop",
    );
}

#[test]
fn test_linear_mesh_repeat_hard_stop_stays_hard() {
    let mut g = linear(
        (0.0, 0.0),
        (50.0, 0.0),
        &[(0.0, red()), (0.5, red()), (0.5, blue()), (1.0, blue())],
    );
    g.spread = GradientSpread::Repeat;
    let rect = Rect::new(0.0, 0.0, 100.0, 20.0);
    let mesh = linear_mesh(rect, [0.0; 4], &g);
    // Tile 0: red on [0, 0.5], blue on [0.5, 1]. Tile 1 restarts at x=50.
    assert_color_close(
        mesh_color_at(&mesh, 10.0, 10.0),
        red(),
        1e-4,
        "tile 0 left half",
    );
    assert_color_close(
        mesh_color_at(&mesh, 40.0, 10.0),
        blue(),
        1e-4,
        "tile 0 right half",
    );
    assert_color_close(
        mesh_color_at(&mesh, 60.0, 10.0),
        red(),
        1e-4,
        "tile 1 left half",
    );
    assert_color_close(
        mesh_color_at(&mesh, 90.0, 10.0),
        blue(),
        1e-4,
        "tile 1 right half",
    );
}

#[test]
fn test_radial_mesh_hard_stop_stays_hard() {
    let g = radial(
        (50.0, 10.0),
        60.0,
        &[(0.0, green()), (0.5, red()), (0.5, blue()), (1.0, blue())],
    );
    let mesh = radial_mesh(Rect::new(0.0, 0.0, 100.0, 20.0), [0.0; 4], &g);
    // Inside t=0.5 the ramp runs green->red; outside the hard stop it
    // is constantly blue. The old outer band mixed red at the seam
    // ring toward a clamped outline colour.
    assert_color_close(
        mesh_color_at(&mesh, 35.0, 10.0),
        Color::rgba(0.5, 0.5, 0.0, 1.0),
        0.02,
        "inside radial hard stop",
    );
    assert_color_close(
        mesh_color_at(&mesh, 15.0, 10.0),
        blue(),
        1e-4,
        "outside radial hard stop",
    );
}

#[test]
fn test_radial_mesh_repeat_hard_stop_and_period_boundary() {
    // Last stop is at t=0.5, so the tile boundary at t=1 has no stop.
    // It must still be a ring or the band straddles periods and breaks.
    let mut g = radial((50.0, 50.0), 20.0, &[(0.0, red()), (0.5, blue())]);
    g.spread = GradientSpread::Repeat;
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let mesh = radial_mesh(rect, [0.0; 4], &g);
    let expected = Color::rgba(0.5, 0.0, 0.5, 1.0);
    assert_color_close(
        mesh_color_at(&mesh, 55.0, 50.0),
        expected,
        0.05,
        "first tile first half",
    );
    assert_color_close(
        mesh_color_at(&mesh, 65.0, 50.0),
        blue(),
        0.02,
        "first tile second half",
    );
    assert_color_close(
        mesh_color_at(&mesh, 75.0, 50.0),
        expected,
        0.05,
        "second tile first half",
    );
    assert_color_close(
        mesh_color_at(&mesh, 85.0, 50.0),
        blue(),
        0.02,
        "second tile second half",
    );
}

#[test]
fn test_radial_mesh_drops_rings_clamped_to_outline() {
    let rect = Rect::new(0.0, 0.0, 100.0, 20.0);
    let stops = [(0.0, red()), (0.5, green()), (1.0, blue())];
    // A radius much larger than the shape clamps every stop ring onto
    // the outline; those dead rings must not be emitted as duplicate
    // zero-area bands.
    let huge = radial((50.0, 10.0), 1000.0, &stops);
    let small = radial((50.0, 10.0), 10.0, &stops);
    let huge_mesh = radial_mesh(rect, [0.0; 4], &huge);
    let small_mesh = radial_mesh(rect, [0.0; 4], &small);
    assert!(!huge_mesh.is_empty());
    assert!(
        huge_mesh.len() < small_mesh.len(),
        "clamped stop rings should be dropped ({} vs {})",
        huge_mesh.len(),
        small_mesh.len()
    );
    // Colors are still interpolated from the origin to the outline.
    let expected = sample(&Gradient::Radial(huge), 75.0, 10.0);
    assert_color_close(
        mesh_color_at(&huge_mesh, 75.0, 10.0),
        expected,
        0.02,
        "clamped-ring mesh color",
    );
}

fn assert_mesh_matches_sampler(
    mesh: &[GradientVertex],
    gradient: &Gradient,
    stride: usize,
    tol: f32,
) {
    let mut checked = 0usize;
    for yi in (0..100).step_by(stride) {
        for xi in (0..100).step_by(stride) {
            let x = xi as f32 + 0.5;
            let y = yi as f32 + 0.5;
            let expected = sample(gradient, x, y);
            if expected.a == 0.0 {
                continue;
            }
            let actual = mesh_color_at(mesh, x, y);
            let mix = |a0: f32, b0: f32, a1: f32, b1: f32| (a0 * a1 - b0 * b1).abs();
            let dr = mix(actual.r, expected.r, actual.a, expected.a);
            let dg = mix(actual.g, expected.g, actual.a, expected.a);
            let db = mix(actual.b, expected.b, actual.a, expected.a);
            let da = (actual.a - expected.a).abs();
            assert!(
                dr <= tol && dg <= tol && db <= tol && da <= tol,
                "mesh mismatch at ({x}, {y}): mesh {actual:?}, sample {expected:?}"
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "grid must hit the painted region");
}

#[test]
fn test_radial_mesh_focal_plateau_is_flat() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let mut g = radial((50.0, 50.0), 40.0, &[(0.0, red()), (1.0, blue())]);
    g.focal_radius = 10.0;
    g.focal_center = (45.0, 50.0);
    let mesh = radial_mesh(rect, [0.0; 4], &g);
    assert!(!mesh.is_empty());
    // Inside the focal circle radial_t is negative (0 on the start
    // circle); under Pad the plateau is the first stop either way,
    // with no false ramp fanned from the focal point.
    for (x, y) in [(45.0, 50.0), (42.0, 50.0), (45.0, 55.0), (39.5, 50.0)] {
        assert!(
            radial_t(&g, x, y) < 0.0,
            "point ({x}, {y}) is inside the start circle"
        );
        assert_color_close(mesh_color_at(&mesh, x, y), red(), 1e-4, "focal plateau");
    }
    let gradient = Gradient::Radial(g);
    assert_mesh_matches_sampler(&mesh, &gradient, 4, 0.02);
}

#[test]
fn test_radial_mesh_focal_pad_hard_stop_stays_hard() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let mut g = radial(
        (50.0, 50.0),
        40.0,
        &[(0.0, red()), (0.5, red()), (0.5, blue()), (1.0, blue())],
    );
    g.focal_radius = 10.0;
    g.focal_center = (45.0, 50.0);
    let mesh = radial_mesh(rect, [0.0; 4], &g);
    assert!(radial_t(&g, 60.0, 50.0) < 0.5);
    assert!(radial_t(&g, 80.0, 50.0) > 0.5);
    assert_color_close(
        mesh_color_at(&mesh, 60.0, 50.0),
        red(),
        1e-4,
        "inside focal hard stop",
    );
    assert_color_close(
        mesh_color_at(&mesh, 80.0, 50.0),
        blue(),
        1e-4,
        "outside focal hard stop",
    );
    let gradient = Gradient::Radial(g);
    assert_mesh_matches_sampler(&mesh, &gradient, 3, 0.02);
}

#[test]
fn test_radial_mesh_focal_repeat_and_reflect_tile() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    for spread in [GradientSpread::Repeat, GradientSpread::Reflect] {
        let mut g = radial((50.0, 50.0), 20.0, &[(0.0, red()), (1.0, blue())]);
        g.focal_radius = 5.0;
        g.focal_center = (45.0, 50.0);
        g.spread = spread;
        // The shape reaches past the first period, so missing period /
        // mirror rings would smear whole tiles across one triangle.
        assert!(radial_t(&g, 95.0, 50.0) > 1.0);
        let mesh = radial_mesh(rect, [0.0; 4], &g);
        let gradient = Gradient::Radial(g);
        assert_mesh_matches_sampler(&mesh, &gradient, 4, 0.02);
    }
}

#[test]
fn test_radial_mesh_focal_decal_stops_at_end_circle() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let mut g = radial((50.0, 50.0), 20.0, &[(0.0, red()), (1.0, blue())]);
    g.focal_radius = 5.0;
    g.focal_center = (45.0, 50.0);
    g.spread = GradientSpread::Decal;
    let mesh = radial_mesh(rect, [0.0; 4], &g);
    assert!(!mesh.is_empty());
    assert!(radial_t(&g, 99.0, 50.0) > 1.5);
    assert!(
        mesh.iter().all(|v| radial_t(&g, v.x, v.y) <= 1.005),
        "focal decal vertices must stay in the t<=1 end circle"
    );
    assert!(
        mesh_color_at_opt(&mesh, 99.0, 50.0).is_none(),
        "focal decal must not paint past t=1"
    );
    let gradient = Gradient::Radial(g);
    assert_mesh_matches_sampler(&mesh, &gradient, 4, 0.02);
}

#[test]
fn test_radial_mesh_focal_outside_pad_hard_stop_and_plateau() {
    // Focal point outside the rect (to the left) but the start circle is
    // nested inside the end circle: the polar mesh is built around the
    // focal point itself, not the rect centre. The focal circle (radius 5
    // around x=-2) reaches x=3 inside the rect, so the left strip is the
    // flat (Pad) negative-t plateau; the hard stop at t=0.5 lies at x=56.5 on y=50.
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let mut g = radial(
        (50.0, 50.0),
        60.0,
        &[(0.0, red()), (0.5, red()), (0.5, blue()), (1.0, blue())],
    );
    g.focal_radius = 5.0;
    g.focal_center = (-2.0, 50.0);
    let mesh = radial_mesh(rect, [0.0; 4], &g);
    assert!(!mesh.is_empty());
    // Plateau: points inside the start circle have negative t and
    // paint the first stop under Pad.
    for (x, y) in [(0.5, 50.0), (2.0, 50.0), (1.0, 49.0)] {
        assert!(radial_t(&g, x, y) < 0.0, "({x},{y}) inside start circle");
        assert_color_close(mesh_color_at(&mesh, x, y), red(), 1e-4, "plateau");
    }
    // Either side of the hard stop stays on its own side of the seam.
    assert!(radial_t(&g, 50.0, 50.0) < 0.5);
    assert!(radial_t(&g, 60.0, 50.0) > 0.5);
    assert_color_close(mesh_color_at(&mesh, 50.0, 50.0), red(), 1e-4, "inside seam");
    assert_color_close(
        mesh_color_at(&mesh, 60.0, 50.0),
        blue(),
        1e-4,
        "outside seam",
    );
}

#[test]
fn test_radial_mesh_focal_outside_repeat_reflect_match_sampler() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    for spread in [GradientSpread::Repeat, GradientSpread::Reflect] {
        let mut g = radial((50.0, 50.0), 60.0, &[(0.0, red()), (1.0, blue())]);
        g.focal_radius = 5.0;
        g.focal_center = (-2.0, 50.0);
        g.spread = spread;
        // The far corner reaches past the first period, so the mesh must
        // carry period / mirror rings for an exterior focal point too.
        assert!(radial_t(&g, 100.0, 100.0) > 1.0);
        let mesh = radial_mesh(rect, [0.0; 4], &g);
        let gradient = Gradient::Radial(g);
        assert_mesh_matches_sampler(&mesh, &gradient, 4, 0.02);
    }
}

#[test]
fn test_radial_mesh_focal_outside_decal_and_rounded_outline() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let mut g = radial((50.0, 50.0), 60.0, &[(0.0, red()), (1.0, blue())]);
    g.focal_radius = 5.0;
    g.focal_center = (-2.0, 50.0);
    g.spread = GradientSpread::Decal;
    let mesh = radial_mesh(rect, [0.0; 4], &g);
    assert!(!mesh.is_empty());
    assert!(
        mesh.iter().all(|v| radial_t(&g, v.x, v.y) <= 1.005),
        "exterior focal decal vertices must stay inside the t<=1 cap"
    );
    assert!(
        mesh_color_at_opt(&mesh, 100.0, 100.0).is_none(),
        "exterior focal decal must not paint past t=1"
    );
    let gradient = Gradient::Radial(g.clone());
    assert_mesh_matches_sampler(&mesh, &gradient, 4, 0.02);

    // Rounded corners clip the exterior focal mesh like the other
    // radial paths: the square corner is not covered.
    let rounded = radial_mesh(rect, [16.0; 4], &g);
    assert!(!rounded.is_empty());
    assert!(
        mesh_color_at_opt(&rounded, 0.5, 0.5).is_none(),
        "rounded corner must be clipped out of the focal mesh"
    );
    assert!(
        mesh_color_at_opt(&rounded, 50.0, 50.0).is_some(),
        "interior of rounded rect stays covered"
    );
}

#[test]
fn test_radial_mesh_repeat_reflect_hard_stop_matches_sampler() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    for spread in [GradientSpread::Repeat, GradientSpread::Reflect] {
        let mut g = radial(
            (50.0, 50.0),
            20.0,
            &[(0.0, red()), (0.5, red()), (0.5, blue()), (1.0, blue())],
        );
        g.spread = spread;
        let mesh = radial_mesh(rect, [0.0; 4], &g);
        let gradient = Gradient::Radial(g);
        assert_mesh_matches_sampler(&mesh, &gradient, 3, 0.02);
    }
}

#[test]
fn test_sweep_mesh_hard_stop_stays_hard() {
    use std::f32::consts::PI;
    let g = sweep(
        (50.0, 10.0),
        0.0,
        std::f32::consts::TAU,
        &[(0.0, red()), (0.5, red()), (0.5, blue()), (1.0, blue())],
    );
    let mesh = sweep_mesh(Rect::new(0.0, 0.0, 100.0, 20.0), [0.0; 4], &g);
    let at = |angle: f32| (50.0 + 8.0 * angle.cos(), 10.0 + 8.0 * angle.sin());
    let before = at(PI - 0.2);
    let after = at(PI + 0.2);
    assert_color_close(
        mesh_color_at(&mesh, before.0, before.1),
        red(),
        0.05,
        "sweep before hard stop",
    );
    assert_color_close(
        mesh_color_at(&mesh, after.0, after.1),
        blue(),
        0.05,
        "sweep after hard stop",
    );
}

#[test]
fn test_sweep_mesh_degenerate_is_solid_first_stop() {
    let rect = Rect::new(0.0, 0.0, 20.0, 20.0);
    let g = sweep((10.0, 10.0), 1.0, 1.0, &[(0.0, red()), (1.0, blue())]);
    let mesh = sweep_mesh(rect, [0.0; 4], &g);
    assert!(!mesh.is_empty());
    assert!(
        mesh.iter().all(|v| v.color.r > 0.99 && v.color.b < 0.01),
        "a zero-width sweep is the first stop"
    );
}
