//! Tests extracted from the parent module file (WP-19
//! pure move, no behavior change).

use super::*;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Vec<(f32, f32)> {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}

fn reverse(contour: &[(f32, f32)]) -> Vec<(f32, f32)> {
    contour.iter().rev().copied().collect()
}

#[test]
fn even_odd_cuts_a_same_winding_ring() {
    let contours = vec![rect(16.0, 8.0, 64.0, 48.0), rect(32.0, 20.0, 32.0, 24.0)];
    let groups = classify_fill(&contours, ClipRule::EvenOdd);
    assert_eq!(
        groups,
        vec![FillGroup {
            outer: 0,
            holes: vec![1]
        }]
    );
}

#[test]
fn non_zero_keeps_a_same_winding_nested_contour_filled() {
    let contours = vec![rect(16.0, 8.0, 64.0, 48.0), rect(32.0, 20.0, 32.0, 24.0)];
    let groups = classify_fill(&contours, ClipRule::NonZero);
    assert_eq!(
        groups,
        vec![FillGroup {
            outer: 0,
            holes: Vec::new()
        }]
    );
}

#[test]
fn non_zero_cuts_an_opposite_winding_ring() {
    let inner = reverse(&rect(32.0, 20.0, 32.0, 24.0));
    let contours = vec![rect(16.0, 8.0, 64.0, 48.0), inner];
    let groups = classify_fill(&contours, ClipRule::NonZero);
    assert_eq!(
        groups,
        vec![FillGroup {
            outer: 0,
            holes: vec![1]
        }]
    );
}

#[test]
fn an_island_inside_a_hole_is_its_own_group() {
    let contours = vec![
        rect(0.0, 0.0, 100.0, 100.0),
        reverse(&rect(10.0, 10.0, 80.0, 80.0)),
        rect(30.0, 30.0, 40.0, 40.0),
    ];
    let groups = classify_fill(&contours, ClipRule::NonZero);
    assert_eq!(
        groups,
        vec![
            FillGroup {
                outer: 0,
                holes: vec![1]
            },
            FillGroup {
                outer: 2,
                holes: Vec::new()
            },
        ]
    );
}

#[test]
fn stroke_outline_closed_rect_is_a_hollow_ring() {
    fn shoelace(pts: &[(f32, f32)]) -> f64 {
        let mut a = 0.0f64;
        for i in 0..pts.len() {
            let (x0, y0) = pts[i];
            let (x1, y1) = pts[(i + 1) % pts.len()];
            a += x0 as f64 * y1 as f64 - x1 as f64 * y0 as f64;
        }
        a * 0.5
    }
    let mut path = Path2D::new();
    path.add_rect(crate::geometry::Rect::new(10.0, 10.0, 40.0, 20.0));
    let outline = stroke_outline_path(
        &path,
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        4.0,
        None,
    );
    let subs = flatten_subpaths(&outline);
    assert_eq!(subs.len(), 2, "outer + inner rings");
    let mut areas: Vec<f64> = subs.iter().map(|s| shoelace(&s.points).abs()).collect();
    areas.sort_by(|a, b| a.total_cmp(b));
    assert!((areas[1] - 1056.0).abs() < 1.0, "outer ring area {areas:?}");
    assert!((areas[0] - 576.0).abs() < 1.0, "inner ring area {areas:?}");
    // Opposite windings so NonZero fill leaves the hole empty.
    let signs: Vec<i32> = subs
        .iter()
        .map(|s| if shoelace(&s.points) > 0.0 { 1 } else { -1 })
        .collect();
    assert_eq!(signs[0] * signs[1], -1);
}

#[test]
fn stroke_outline_open_line_caps() {
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).line_to(100.0, 0.0);
    let butt = stroke_outline_path(
        &path,
        10.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        4.0,
        None,
    );
    let bb = butt.bounding_box().expect("outline bounds");
    assert!(
        (bb.x - 0.0).abs() < 0.01 && (bb.width - 100.0).abs() < 0.01,
        "butt bbox {bb:?}"
    );
    assert!(
        (bb.y + 5.0).abs() < 0.01 && (bb.height - 10.0).abs() < 0.01,
        "butt bbox {bb:?}"
    );
    let round = stroke_outline_path(
        &path,
        10.0,
        StrokeCap::Round,
        StrokeCap::Round,
        StrokeJoin::Miter,
        4.0,
        None,
    );
    let bb = round.bounding_box().expect("outline bounds");
    assert!(
        (bb.x + 5.0).abs() < 0.6 && (bb.width - 110.0).abs() < 1.2,
        "round bbox {bb:?}"
    );
    let square = stroke_outline_path(
        &path,
        10.0,
        StrokeCap::Square,
        StrokeCap::Square,
        StrokeJoin::Miter,
        4.0,
        None,
    );
    let bb = square.bounding_box().expect("outline bounds");
    assert!(
        (bb.x + 5.0).abs() < 0.01 && (bb.width - 110.0).abs() < 0.01,
        "square bbox {bb:?}"
    );
}

#[test]
fn bowtie_splits_into_two_filled_lobes() {
    // Audit: a bowtie's signed area cancels to zero, so
    // classify_fill dropped it (groups=[]) and VK/WG filled
    // nothing. Splitting at the crossing yields two lobes
    // that classify as filled regions under both rules.
    let bowtie = vec![vec![(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (0.0, 100.0)]];
    assert!(classify_fill(&bowtie, ClipRule::NonZero).is_empty());
    let split = split_self_intersecting(&bowtie);
    assert_eq!(split.len(), 2, "one crossing splits into two lobes");
    for rule in [ClipRule::NonZero, ClipRule::EvenOdd] {
        let groups = classify_fill(&split, rule);
        assert_eq!(groups.len(), 2, "{rule:?}: both lobes filled");
    }
    // Simple contours pass through unchanged.
    let plain = vec![rect(0.0, 0.0, 10.0, 10.0)];
    assert_eq!(split_self_intersecting(&plain), plain);
}

#[test]
fn flatten_keeps_subpaths_separate() {
    let mut path = Path2D::new();
    path.add_rect(crate::geometry::Rect::new(0.0, 0.0, 10.0, 10.0));
    path.add_rect(crate::geometry::Rect::new(2.0, 2.0, 6.0, 6.0));
    let contours = flatten_contours(&path);
    assert_eq!(contours.len(), 2);
    assert_eq!(contours[0].len(), 4);
    assert_eq!(contours[1].len(), 4);
}

#[test]
fn flatten_subpaths_preserves_open_and_closed_state() {
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).line_to(10.0, 0.0);
    path.move_to(20.0, 0.0)
        .line_to(30.0, 0.0)
        .line_to(30.0, 10.0)
        .close();

    let subpaths = flatten_subpaths(&path);
    assert_eq!(subpaths.len(), 2);
    assert!(!subpaths[0].closed);
    assert_eq!(subpaths[0].points, vec![(0.0, 0.0), (10.0, 0.0)]);
    assert!(subpaths[1].closed);
    assert_eq!(
        subpaths[1].points,
        vec![(20.0, 0.0), (30.0, 0.0), (30.0, 10.0)]
    );
}

fn line() -> Path2D {
    let mut path = Path2D::new();
    path.move_to(10.0, 10.0).line_to(20.0, 10.0);
    path
}

fn max_x(tris: &[[f32; 2]]) -> f32 {
    tris.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max)
}

fn has_near(tris: &[[f32; 2]], target: (f32, f32)) -> bool {
    tris.iter()
        .any(|p| (p[0] - target.0).abs() < 1e-3 && (p[1] - target.1).abs() < 1e-3)
}

#[test]
fn butt_stops_at_endpoint_while_square_and_round_extend() {
    let butt = stroke_triangles(
        &line(),
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    let square = stroke_triangles(
        &line(),
        4.0,
        StrokeCap::Square,
        StrokeCap::Square,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    let round = stroke_triangles(
        &line(),
        4.0,
        StrokeCap::Round,
        StrokeCap::Round,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );

    assert!(max_x(&butt) <= 20.0 + 1e-3, "butt must stop at x=20");
    assert!((max_x(&square) - 22.0).abs() < 1e-3, "square reaches x=22");
    assert!((max_x(&round) - 22.0).abs() < 1e-3, "round reaches x=22");
    // The square cap fills the corner (22, 12); the round cap arcs
    // away from it, leaving that corner outside the stroke.
    assert!(has_near(&square, (22.0, 12.0)));
    assert!(!has_near(&round, (22.0, 12.0)));
}

#[test]
fn miter_join_reaches_the_corner_and_bevel_does_not() {
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(10.0, 0.0)
        .line_to(10.0, 10.0);
    let miter = stroke_triangles(
        &path,
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    let bevel = stroke_triangles(
        &path,
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Bevel,
        DEFAULT_MITER_LIMIT,
        None,
    );

    assert!(
        has_near(&miter, (12.0, -2.0)),
        "miter tip missing: {miter:?}"
    );
    assert!(!has_near(&bevel, (12.0, -2.0)), "bevel must not miter");
    // Both cover the segment bodies.
    assert!(max_x(&miter) >= 10.0 && max_x(&bevel) >= 10.0);
}

#[test]
fn miter_limit_controls_sharp_join_tips() {
    // A 20-degree spike: the miter ratio is 1/sin(10deg) ~= 5.76,
    // above the SVG default 4 but below an explicit limit of 10.
    let mut path = Path2D::new();
    path.move_to(-2.0, 0.0).line_to(0.0, 0.0).line_to(
        2.0 * 160f32.to_radians().cos(),
        2.0 * 160f32.to_radians().sin(),
    );
    let far = |tris: &[[f32; 2]]| {
        tris.iter()
            .map(|p| (p[0] * p[0] + p[1] * p[1]).sqrt())
            .fold(0.0f32, f32::max)
    };
    let at = |limit: f32| {
        stroke_triangles(
            &path,
            4.0,
            StrokeCap::Butt,
            StrokeCap::Butt,
            StrokeJoin::Miter,
            limit,
            None,
        )
    };
    let default = at(4.0);
    let wide = at(10.0);
    assert!(
        far(&default) < 4.0,
        "limit 4 must bevel the 20-degree spike, max {:?}",
        far(&default)
    );
    assert!(
        far(&wide) > 10.0,
        "limit 10 must keep the ~11.5px miter tip, max {:?}",
        far(&wide)
    );
    // Invalid limits (non-finite or < 1) behave like the default.
    assert_eq!(far(&at(0.5)), far(&default));
    assert_eq!(far(&at(f32::NAN)), far(&default));
}

#[test]
fn closed_subpath_never_gets_end_caps() {
    let mut path = Path2D::new();
    path.add_rect(crate::geometry::Rect::new(0.0, 0.0, 10.0, 10.0));
    let butt = stroke_triangles(
        &path,
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    let square = stroke_triangles(
        &path,
        4.0,
        StrokeCap::Square,
        StrokeCap::Square,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    assert_eq!(butt, square, "closed rings ignore stroke-linecap");
}

#[test]
fn zero_length_subpath_uses_cap_markers() {
    let mut path = Path2D::new();
    path.move_to(5.0, 5.0).line_to(5.0, 5.0);

    assert!(stroke_triangles(
        &path,
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None
    )
    .is_empty());

    let round = stroke_triangles(
        &path,
        4.0,
        StrokeCap::Round,
        StrokeCap::Round,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    assert!(!round.is_empty());
    assert!(round
        .iter()
        .all(|p| { ((p[0] - 5.0).powi(2) + (p[1] - 5.0).powi(2)).sqrt() <= 2.0 + 1e-3 }));

    let square = stroke_triangles(
        &path,
        4.0,
        StrokeCap::Square,
        StrokeCap::Square,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    assert!(has_near(&square, (3.0, 3.0)) && has_near(&square, (7.0, 7.0)));
}

#[test]
fn degenerate_width_emits_nothing() {
    assert!(stroke_triangles(
        &line(),
        f32::NAN,
        StrokeCap::Round,
        StrokeCap::Round,
        StrokeJoin::Round,
        DEFAULT_MITER_LIMIT,
        None
    )
    .is_empty());
    assert!(stroke_triangles(
        &line(),
        -2.0,
        StrokeCap::Round,
        StrokeCap::Round,
        StrokeJoin::Round,
        DEFAULT_MITER_LIMIT,
        None
    )
    .is_empty());
}

#[test]
fn conic_point_evaluates_rational_quad() {
    // F-048: w=1 is the plain quad (midpoint (10,5)); w=0.5 pulls
    // the midpoint toward the chord; invalid weight = chord point.
    assert_eq!(
        crate::geometry::conic_point((0.0, 0.0), (10.0, 10.0), (20.0, 0.0), 1.0, 0.5),
        (10.0, 5.0)
    );
    let mid = crate::geometry::conic_point((0.0, 0.0), (10.0, 10.0), (20.0, 0.0), 0.5, 0.5);
    // denom = .25+.25+.25 = .75; x = (0+5+5)/.75? numerator x: 0 + 2*.5*.25*10 + .25*20 = 2.5+5=7.5 -> 10
    assert!((mid.0 - 10.0).abs() < 1e-5, "mid x: {}", mid.0);
    assert!(
        (mid.1 - 10.0 / 3.0).abs() < 1e-5,
        "mid y pulled to chord: {}",
        mid.1
    );
    assert_eq!(
        crate::geometry::conic_point((0.0, 0.0), (10.0, 10.0), (20.0, 0.0), -1.0, 0.5),
        (10.0, 0.0)
    );
}

#[test]
fn conic_flattens_through_midpoint() {
    // F-048: w=1 conic midpoint = quad midpoint (10, 5) for
    // p0=(0,0), c=(10,10), p2=(20,0).
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).conic_to(10.0, 10.0, 20.0, 0.0, 1.0);
    let subs = flatten_subpaths(&path);
    assert_eq!(subs.len(), 1);
    let pts = &subs[0].points;
    // Adaptive count need not sample t=0.5 exactly; the
    // polyline itself must pass within tolerance of (10, 5).
    assert!(
        pts.windows(2).any(|w| {
            let mx = (w[0].0 + w[1].0) / 2.0;
            let my = (w[0].1 + w[1].1) / 2.0;
            (mx - 10.0).abs() < 0.6 && (my - 5.0).abs() < 0.6
        }),
        "flattened conic must pass near (10,5): {pts:?}"
    );
    assert_eq!(*pts.last().unwrap(), (20.0, 0.0));
}

#[test]
fn discrete_displaces_interior_points_deterministically() {
    // F-050: endpoints anchored, interior displaced within
    // +-deviation, same seed reproduces exactly.
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).line_to(100.0, 0.0);
    let cut = path.discretized(10.0, 5.0, 42);
    let pts: Vec<(f32, f32)> = cut
        .commands
        .iter()
        .filter_map(|c| match c {
            PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => Some((*x, *y)),
            _ => None,
        })
        .collect();
    assert_eq!(pts.first(), Some(&(0.0, 0.0)), "start anchored");
    assert_eq!(pts.last(), Some(&(100.0, 0.0)), "end anchored");
    assert!(
        pts.iter().any(|&(_, y)| y.abs() > 1.0),
        "some interior point must displace: {pts:?}"
    );
    assert!(
        pts.iter().all(|&(_, y)| y.abs() <= 5.01),
        "displacement bounded by deviation: {pts:?}"
    );
    assert_eq!(cut.commands, path.discretized(10.0, 5.0, 42).commands);
    assert_ne!(cut.commands, path.discretized(10.0, 5.0, 7).commands);
    // Non-positive inputs clone.
    assert_eq!(path.discretized(0.0, 5.0, 1).commands, path.commands);
}

#[test]
fn sum_paths_concatenates_copies() {
    let mut a = Path2D::new();
    a.move_to(0.0, 0.0).line_to(1.0, 1.0);
    let mut b = Path2D::new();
    b.move_to(2.0, 2.0).line_to(3.0, 3.0);
    let summed = sum_paths(&[a.clone(), b]);
    assert_eq!(summed.commands.len(), a.commands.len() + 2);
}

#[test]
fn corner_rounds_sharp_open_corner() {
    // F-049: L corner (90 deg) with radius 10, threshold 120:
    // cut distance = 10 / tan(45deg) = 10 along each edge.
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(50.0, 0.0)
        .line_to(50.0, 50.0);
    let cut = path.corner_rounded(10.0, 120.0);
    assert_eq!(
        cut.commands,
        vec![
            PathCommand::MoveTo(0.0, 0.0),
            PathCommand::LineTo(40.0, 0.0),
            PathCommand::QuadTo(50.0, 0.0, 50.0, 10.0),
            PathCommand::LineTo(50.0, 50.0),
        ]
    );
}

#[test]
fn corner_skips_shallow_and_zero_radius() {
    // A 170-degree joint is not sharper than a 90-degree threshold.
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(50.0, 0.0)
        .line_to(50.0 + 49.24, 8.68);
    let same = path.corner_rounded(10.0, 90.0);
    assert!(
        !same
            .commands
            .iter()
            .any(|c| matches!(c, PathCommand::QuadTo(..))),
        "shallow joint must stay sharp: {:?}",
        same.commands
    );
    assert_eq!(path.corner_rounded(0.0, 120.0).commands, path.commands);
}

#[test]
fn corner_rounds_closed_square() {
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(40.0, 0.0)
        .line_to(40.0, 40.0)
        .line_to(0.0, 40.0)
        .close();
    let cut = path.corner_rounded(10.0, 120.0);
    let quads = cut
        .commands
        .iter()
        .filter(|c| matches!(c, PathCommand::QuadTo(..)))
        .count();
    assert_eq!(
        quads, 4,
        "all four square corners round: {:?}",
        cut.commands
    );
    assert!(matches!(cut.commands.last(), Some(PathCommand::Close)));
    // First point is the out-cut of vertex (0,0): 10 along +x.
    assert_eq!(cut.commands[0], PathCommand::MoveTo(10.0, 0.0));
}

#[test]
fn trim_line_cuts_by_fraction() {
    // F-046: a 100px line trimmed to [0.25, 0.75] spans x=25..75.
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).line_to(100.0, 0.0);
    let cut = path.trimmed(0.25, 0.75);
    assert_eq!(
        cut.commands,
        vec![
            PathCommand::MoveTo(25.0, 0.0),
            PathCommand::LineTo(75.0, 0.0),
        ]
    );
}

#[test]
fn trim_closed_square_half() {
    // F-046: half of a closed 40x40 square (perimeter 160) walks
    // two full edges: (0,0) -> (40,0) -> (40,40).
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0)
        .line_to(40.0, 0.0)
        .line_to(40.0, 40.0)
        .line_to(0.0, 40.0)
        .close();
    let cut = path.trimmed(0.0, 0.5);
    assert_eq!(
        cut.commands,
        vec![
            PathCommand::MoveTo(0.0, 0.0),
            PathCommand::LineTo(40.0, 0.0),
            PathCommand::LineTo(40.0, 40.0),
        ]
    );
}

#[test]
fn trim_full_range_clones_and_empty_range_clears() {
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0).quad_to(10.0, 20.0, 30.0, 0.0);
    assert_eq!(path.trimmed(0.0, 1.0).commands, path.commands);
    assert!(path.trimmed(0.6, 0.4).commands.is_empty());
    assert!(path.trimmed(0.5, 0.5).commands.is_empty());
    // Clamping: out-of-range fractions behave as 0..1 (clone).
    assert_eq!(path.trimmed(-1.0, 2.0).commands, path.commands);
}

#[test]
fn split_caps_apply_per_end() {
    // F-047: square start extends past x=10 (to x=8 for width 4);
    // butt end stops flush at x=20.
    let tris = stroke_triangles(
        &line(),
        4.0,
        StrokeCap::Square,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    assert!(!tris.is_empty());
    assert!(
        tris.iter().any(|pt| pt[0] < 9.0),
        "square start cap must extend before the start point: {tris:?}"
    );
    assert!(
        tris.iter().all(|pt| pt[0] <= 20.01),
        "butt end cap must not extend past the end point: {tris:?}"
    );
    // Mirror image: butt start / square end.
    let tris = stroke_triangles(
        &line(),
        4.0,
        StrokeCap::Butt,
        StrokeCap::Square,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    assert!(
        tris.iter().all(|pt| pt[0] >= 9.99),
        "butt start must not extend before the start point: {tris:?}"
    );
    assert!(
        tris.iter().any(|pt| pt[0] > 21.0),
        "square end cap must extend past the end point: {tris:?}"
    );
}

#[test]
fn zero_width_is_hairline() {
    // F-043: width 0 emits a 1px ribbon (half = 0.5), not nothing.
    let tris = stroke_triangles(
        &line(),
        0.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    assert!(!tris.is_empty(), "hairline must emit geometry");
    for pt in &tris {
        assert!(
            (pt[1] - 10.0).abs() <= 0.51,
            "hairline points stay within 0.5px of the path: {pt:?}"
        );
    }
}

fn long_line() -> Path2D {
    let mut path = Path2D::new();
    path.move_to(10.0, 10.0).line_to(30.0, 10.0);
    path
}

fn dash(segments: &[f32], offset: f32) -> DashPattern {
    DashPattern::new(segments, offset).expect("valid dash pattern")
}

fn min_x(tris: &[[f32; 2]]) -> f32 {
    tris.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min)
}

#[test]
fn dash_splits_an_open_line_into_on_runs() {
    let tris = stroke_triangles(
        &long_line(),
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        Some(&dash(&[4.0, 4.0], 0.0)),
    );
    // Length 20, on 4 / off 4: runs [10,14], [18,22], [26,30].
    assert_eq!(tris.len(), 3 * 6, "three butt-capped quads");
    assert!((min_x(&tris) - 10.0).abs() < 1e-3);
    assert!((max_x(&tris) - 30.0).abs() < 1e-3);
    assert!(
        !tris.iter().any(|p| p[0] > 14.01 && p[0] < 17.99),
        "the first gap must stay unpainted"
    );
}

#[test]
fn dash_offset_rotates_the_pattern() {
    let tris = stroke_triangles(
        &long_line(),
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        Some(&dash(&[4.0, 4.0], 4.0)),
    );
    // Starting 4 into the pattern: runs at [14,18] and [22,26].
    assert!((min_x(&tris) - 14.0).abs() < 1e-3);
    assert!((max_x(&tris) - 26.0).abs() < 1e-3);
}

#[test]
fn dash_caps_extend_each_run() {
    let round = stroke_triangles(
        &long_line(),
        4.0,
        StrokeCap::Round,
        StrokeCap::Round,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        Some(&dash(&[4.0, 4.0], 0.0)),
    );
    // Each run grows by half the width at both ends: [8,16], [16,24],
    // [24,32]; the round caps touch without leaving a gap.
    assert!((min_x(&round) - 8.0).abs() < 1e-3);
    assert!((max_x(&round) - 32.0).abs() < 1e-3);

    let square = stroke_triangles(
        &long_line(),
        4.0,
        StrokeCap::Square,
        StrokeCap::Square,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        Some(&dash(&[4.0, 4.0], 0.0)),
    );
    // Square caps fill the corner the round cap arcs away from.
    assert!(has_near(&square, (8.0, 12.0)));
    assert!(!has_near(&round, (8.0, 12.0)));
}

#[test]
fn zero_length_dash_segment_paints_a_dot() {
    // On-length zero, gap 4: a dot every 4 units. Length 20 places dots
    // at 10, 14, 18, 22 and 26 (the distance-20 boundary is not painted,
    // matching tiny-skia's `distance < length` walk).
    let round = stroke_triangles(
        &long_line(),
        4.0,
        StrokeCap::Round,
        StrokeCap::Round,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        Some(&dash(&[0.0, 4.0], 0.0)),
    );
    // D-08: the dot fan follows the radius, not a fixed 12-gon
    // (r=2 only needs 9 segments at the 0.25px sagitta budget).
    let steps = arc_steps(std::f32::consts::TAU, 2.0);
    assert_eq!(round.len(), 5 * steps * 3, "five round dots");
    assert!(round
        .iter()
        .all(|p| p[1] >= 8.0 - 1e-3 && p[1] <= 12.0 + 1e-3));

    let butt = stroke_triangles(
        &long_line(),
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        Some(&dash(&[0.0, 4.0], 0.0)),
    );
    assert!(butt.is_empty(), "butt caps cannot paint a zero-length dash");
}

#[test]
fn closed_loop_fully_painted_stays_a_ring() {
    let mut path = Path2D::new();
    path.add_rect(crate::geometry::Rect::new(0.0, 0.0, 10.0, 10.0));
    let solid = stroke_triangles(
        &path,
        4.0,
        StrokeCap::Square,
        StrokeCap::Square,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    let dashed = stroke_triangles(
        &path,
        4.0,
        StrokeCap::Square,
        StrokeCap::Square,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        Some(&dash(&[100.0, 5.0], 0.0)),
    );
    assert_eq!(dashed, solid, "a fully painted loop must ignore caps");
}

#[test]
fn closed_loop_dash_wraps_across_the_start_vertex() {
    let mut path = Path2D::new();
    path.add_rect(crate::geometry::Rect::new(0.0, 0.0, 10.0, 10.0));
    // Perimeter 40; phase 15 leaves paint on [0,15] and [25,40], which is
    // one continuous run through the start vertex.
    let tris = stroke_triangles(
        &path,
        4.0,
        StrokeCap::Butt,
        StrokeCap::Butt,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        Some(&dash(&[30.0, 10.0], 15.0)),
    );
    assert!(!tris.is_empty());
    // The miter tip at the (0,0) corner proves the two ends are joined
    // there instead of being capped.
    assert!(has_near(&tris, (-2.0, -2.0)), "start vertex must be a join");
}
/// F-126 (#74): fill hit test honors winding rules + holes;
/// outline distance drives stroke hit tests.
#[test]
fn hit_test_fill_rules_and_distance() {
    let mut square = Path2D::new();
    square
        .move_to(0.0, 0.0)
        .line_to(10.0, 0.0)
        .line_to(10.0, 10.0)
        .line_to(0.0, 10.0)
        .close();
    assert!(hit_test_fill(&square, 5.0, 5.0, ClipRule::NonZero));
    assert!(!hit_test_fill(&square, 15.0, 5.0, ClipRule::NonZero));
    assert!(hit_test_fill(&square, 15.0, 5.0, ClipRule::InverseNonZero));
    assert!(!hit_test_fill(&square, 5.0, 5.0, ClipRule::InverseEvenOdd));

    // Ring: outer CW + inner CCW -> hole under NonZero.
    let mut ring = Path2D::new();
    ring.move_to(0.0, 0.0)
        .line_to(20.0, 0.0)
        .line_to(20.0, 20.0)
        .line_to(0.0, 20.0)
        .close()
        .move_to(5.0, 5.0)
        .line_to(5.0, 15.0)
        .line_to(15.0, 15.0)
        .line_to(15.0, 5.0)
        .close();
    assert!(
        hit_test_fill(&ring, 2.0, 10.0, ClipRule::NonZero),
        "band inside"
    );
    assert!(
        !hit_test_fill(&ring, 10.0, 10.0, ClipRule::NonZero),
        "hole empty"
    );
    assert!(
        hit_test_fill(&ring, 10.0, 10.0, ClipRule::InverseNonZero),
        "hole is inverse-inside"
    );

    // Same-direction inner ring: NonZero fills the hole,
    // EvenOdd leaves it empty.
    let mut filled_ring = Path2D::new();
    filled_ring
        .move_to(0.0, 0.0)
        .line_to(20.0, 0.0)
        .line_to(20.0, 20.0)
        .line_to(0.0, 20.0)
        .close()
        .move_to(5.0, 5.0)
        .line_to(15.0, 5.0)
        .line_to(15.0, 15.0)
        .line_to(5.0, 15.0)
        .close();
    assert!(hit_test_fill(&filled_ring, 10.0, 10.0, ClipRule::NonZero));
    assert!(!hit_test_fill(&filled_ring, 10.0, 10.0, ClipRule::EvenOdd));

    // Outline distance: on-edge 0, perpendicular exact, far finite.
    assert!(distance_to_outline(&square, 5.0, 0.0) < 1e-6);
    assert!((distance_to_outline(&square, 5.0, -3.0) - 3.0).abs() < 1e-6);
    assert!(distance_to_outline(&square, 50.0, 50.0).is_finite());
    assert!(distance_to_outline(&Path2D::new(), 0.0, 0.0).is_infinite());

    // Open subpath: closing edge excluded from distance.
    let mut open = Path2D::new();
    open.move_to(0.0, 0.0).line_to(10.0, 0.0);
    let d = distance_to_outline(&open, 5.0, 4.0);
    assert!((d - 4.0).abs() < 1e-6, "open segment distance {d}");
}

/// F-146 (#71): SIMD blocks must be bit-identical to the scalar
/// formulas (separate mul/add, no FMA contraction).
#[test]
fn flatten_blocks_match_scalar_bit_exact() {
    let p0 = (1.5f32, -2.25f32);
    let c1 = (10.0f32, 3.5f32);
    let c2 = (-4.0f32, 9.75f32);
    let p1 = (7.25f32, 0.5f32);
    for i in 0..8 {
        let t = (1 + i) as f32 / 12.0f32;
        let it = 1.0 - t;
        let expected = (
            it * it * it * p0.0
                + 3.0 * it * it * t * c1.0
                + 3.0 * it * t * t * c2.0
                + t * t * t * p1.0,
            it * it * it * p0.1
                + 3.0 * it * it * t * c1.1
                + 3.0 * it * t * t * c2.1
                + t * t * t * p1.1,
        );
        let got = cubic_block8(p0, c1, c2, p1, 12, 1)[i];
        assert_eq!(got.0.to_bits(), expected.0.to_bits(), "cubic x lane {i}");
        assert_eq!(got.1.to_bits(), expected.1.to_bits(), "cubic y lane {i}");
    }
    for i in 0..8 {
        let t = (1 + i) as f32 / 8.0f32;
        let it = 1.0 - t;
        let expected = (
            it * it * p0.0 + 2.0 * it * t * c1.0 + t * t * p1.0,
            it * it * p0.1 + 2.0 * it * t * c1.1 + t * t * p1.1,
        );
        let got = quad_block8(p0, c1, p1, 8, 1)[i];
        assert_eq!(got.0.to_bits(), expected.0.to_bits(), "quad x lane {i}");
        assert_eq!(got.1.to_bits(), expected.1.to_bits(), "quad y lane {i}");
        let cexp = crate::geometry::conic_point(p0, c1, p1, 0.7, t);
        let cgot = conic_block8(p0, c1, p1, 0.7, 8, 1)[i];
        assert_eq!(cgot.0.to_bits(), cexp.0.to_bits(), "conic x lane {i}");
        assert_eq!(cgot.1.to_bits(), cexp.1.to_bits(), "conic y lane {i}");
    }
}

#[test]
fn adaptive_flatten_chord_error_within_tolerance() {
    // F-150 (audit D-06 probe): a 1000px cubic at fixed 12 steps
    // measured 5.21px chord error. Adaptive steps must hold
    // the 0.25px tolerance (0.35 with float slack).
    let mut path = crate::geometry::Path2D::new();
    path.move_to(0.0, 0.0)
        .cubic_to(100.0, 1000.0, 900.0, 1000.0, 1000.0, 0.0);
    let subs = flatten_subpaths(&path);
    let pts = &subs[0].points;
    assert!(
        pts.len() > 20,
        "adaptive subdivision engaged: {}",
        pts.len()
    );
    fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 {
            (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let qx = a.0 + t * dx;
        let qy = a.1 + t * dy;
        ((p.0 - qx).powi(2) + (p.1 - qy).powi(2)).sqrt()
    }
    let mut max_err = 0.0f32;
    for i in 0..=2000 {
        let t = i as f32 / 2000.0;
        let it = 1.0 - t;
        let true_pt = (
            it * it * it * 0.0
                + 3.0 * it * it * t * 100.0
                + 3.0 * it * t * t * 900.0
                + t * t * t * 1000.0,
            it * it * it * 0.0
                + 3.0 * it * it * t * 1000.0
                + 3.0 * it * t * t * 1000.0
                + t * t * t * 0.0,
        );
        let d = pts
            .windows(2)
            .map(|w| seg_dist(true_pt, w[0], w[1]))
            .fold(f32::MAX, f32::min);
        max_err = max_err.max(d);
    }
    assert!(max_err <= 0.35, "chord error {max_err}px exceeds tolerance");
    // Tiny curves need fewer steps than the old fixed counts.
    assert!(adaptive_quad_steps((0.0, 0.0), (5.0, 1.0), (10.0, 0.0), FLATTEN_TOLERANCE) < 8);
}

#[test]
fn test_adaptive_conic_steps_bounds_chord_error() {
    fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
        let vx = b.0 - a.0;
        let vy = b.1 - a.1;
        let wx = p.0 - a.0;
        let wy = p.1 - a.1;
        let len2 = vx * vx + vy * vy;
        let t = if len2 <= 0.0 {
            0.0
        } else {
            ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0)
        };
        ((wx - t * vx).powi(2) + (wy - t * vy).powi(2)).sqrt()
    }
    // D-06 remainder: conic was fixed at 12 steps (~3.8px error
    // on a 1000px segment). At w=1 the deviation matches the
    // quad rule (steps within the safety-factor band of it).
    let quad_steps = adaptive_quad_steps(
        (0.0, 0.0),
        (500.0, 1000.0),
        (1000.0, 0.0),
        FLATTEN_TOLERANCE,
    );
    let conic_steps_w1 = adaptive_conic_steps(
        (0.0, 0.0),
        (500.0, 1000.0),
        (1000.0, 0.0),
        1.0,
        FLATTEN_TOLERANCE,
    );
    assert!(
        conic_steps_w1 >= quad_steps && conic_steps_w1 <= quad_steps * 2,
        "w=1 conic {conic_steps_w1} vs quad {quad_steps}"
    );
    for w in [0.25f32, 0.5, 1.0, 2.0] {
        let steps = adaptive_conic_steps(
            (0.0, 0.0),
            (500.0, 1000.0),
            (1000.0, 0.0),
            w,
            FLATTEN_TOLERANCE,
        );
        assert!(
            steps > 12,
            "large conic w={w}: steps {steps} must exceed legacy 12"
        );
        let pts: Vec<(f32, f32)> = (0..=steps)
            .map(|i| {
                crate::geometry::conic_point(
                    (0.0, 0.0),
                    (500.0, 1000.0),
                    (1000.0, 0.0),
                    w,
                    i as f32 / steps as f32,
                )
            })
            .collect();
        let mut max_err = 0.0f32;
        for i in 0..=2000 {
            let true_pt = crate::geometry::conic_point(
                (0.0, 0.0),
                (500.0, 1000.0),
                (1000.0, 0.0),
                w,
                i as f32 / 2000.0,
            );
            let d = pts
                .windows(2)
                .map(|win| seg_dist(true_pt, win[0], win[1]))
                .fold(f32::MAX, f32::min);
            max_err = max_err.max(d);
        }
        assert!(
            max_err <= 0.35,
            "conic w={w} chord error {max_err}px exceeds tolerance"
        );
    }
    // Tiny segments and invalid weights.
    assert!(adaptive_conic_steps((0.0, 0.0), (5.0, 1.0), (10.0, 0.0), 0.5, FLATTEN_TOLERANCE) < 12);
    assert_eq!(
        adaptive_conic_steps((0.0, 0.0), (5.0, 1.0), (10.0, 0.0), 0.0, FLATTEN_TOLERANCE),
        12
    );
}

#[test]
fn round_arcs_adapt_to_radius_and_keep_chord_error_small() {
    // D-08: a 100px-wide stroke (r=50) must not render as a 12-gon.
    assert!(arc_steps(std::f32::consts::TAU, 50.0) > 12);
    assert_eq!(arc_steps(std::f32::consts::TAU, 0.1), 1);
    assert!(arc_steps(std::f32::consts::PI, 80.0) > arc_steps(std::f32::consts::PI, 8.0));
    // Every emitted fan segment stays within the sagitta budget.
    let r = 50.0f32;
    let steps = arc_steps(std::f32::consts::TAU, r);
    let step = std::f32::consts::TAU / steps as f32;
    let sagitta = r * (1.0 - (step * 0.5).cos());
    assert!(sagitta <= ARC_TOLERANCE + 1e-3, "sagitta {sagitta}");
}

#[test]
fn thick_round_cap_emits_a_smooth_fan() {
    // A zero-length round-capped subpath is a full circle of radius 50;
    // the old fixed 12-triangle fan is now radius-driven.
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0);
    let tris = stroke_triangles(
        &path,
        100.0,
        StrokeCap::Round,
        StrokeCap::Round,
        StrokeJoin::Miter,
        DEFAULT_MITER_LIMIT,
        None,
    );
    let steps = arc_steps(std::f32::consts::TAU, 50.0);
    assert_eq!(tris.len(), steps * 3);
    assert!(steps > 12, "r=50 needs more than the old 12 segments");
}
