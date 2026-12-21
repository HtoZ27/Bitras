//! svg_c split part 1 (WP-19 pure move).

use super::*;

#[test]
fn test_nested_clip_paths_intersect() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);
    let mut left = Path2D::new();
    left.add_rect(Rect::new(0.0, 0.0, 50.0, 100.0));
    let mut top = Path2D::new();
    top.add_rect(Rect::new(0.0, 0.0, 100.0, 50.0));
    backend.execute(&[
        RenderCommand::set_clip_path(left, ClipRule::NonZero),
        RenderCommand::set_clip_path(top, ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    assert_eq!(
        pixel_at(pixmap, 25, 25),
        (255, 0, 0, 255),
        "the top-left intersection must paint"
    );
    assert_eq!(
        pixel_at(pixmap, 75, 25),
        (0, 0, 0, 0),
        "right of the first clip must stay clear"
    );
    assert_eq!(
        pixel_at(pixmap, 25, 75),
        (0, 0, 0, 0),
        "below the second clip must stay clear"
    );
}

#[test]
fn test_nested_clip_matches_full_surface_intersection() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let (w, h) = (120u32, 90u32);
    let mut outer = Path2D::new();
    outer.add_rounded_rect(Rect::new(5.3, 4.7, 80.2, 60.9), [12.0; 4]);
    let mut inner = Path2D::new();
    inner.add_rounded_rect(Rect::new(40.1, 20.6, 70.4, 50.2), [9.0; 4]);

    let mut backend = SoftwareBackend::new(w, h).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[
        RenderCommand::set_clip_path(outer.clone(), ClipRule::NonZero),
        RenderCommand::set_clip_path(inner.clone(), ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, w as f32, h as f32),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ),
    ]);
    backend.execute(&[RenderCommand::reset_clip_path()]);
    RenderBackend::end_frame(&mut backend);
    let got = backend.pixels().2.to_vec();

    // Reference: the full-surface mask + intersect_path semantics the bounded
    // implementation must preserve byte-for-byte, AA included.
    let mut expected = sk::Pixmap::new(w, h).unwrap();
    let mut mask = sk::Mask::new(w, h).unwrap();
    let outer_sk = SoftwareBackend::path2d_to_sk(&outer).unwrap();
    let inner_sk = SoftwareBackend::path2d_to_sk(&inner).unwrap();
    mask.fill_path(
        &outer_sk,
        sk::FillRule::Winding,
        true,
        sk::Transform::identity(),
    );
    mask.intersect_path(
        &inner_sk,
        sk::FillRule::Winding,
        true,
        sk::Transform::identity(),
    );
    let mut paint = sk::Paint::default();
    paint.set_color(sk::Color::WHITE);
    let full = sk::Rect::from_xywh(0.0, 0.0, w as f32, h as f32).unwrap();
    expected.fill_path(
        &sk::PathBuilder::from_rect(full),
        &paint,
        sk::FillRule::Winding,
        sk::Transform::identity(),
        Some(&mask),
    );

    assert_eq!(
        got,
        expected.data(),
        "nested clips must match full-surface intersect_path byte-for-byte"
    );
}

#[test]
fn test_clip_buffer_reuse_does_not_leak() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let (w, h) = (100u32, 100u32);
    let mut left = Path2D::new();
    left.add_rect(Rect::new(0.0, 0.0, 40.0, 100.0));
    let mut right = Path2D::new();
    right.add_rect(Rect::new(60.0, 0.0, 40.0, 100.0));

    let mut recycled = SoftwareBackend::new(w, h).unwrap();
    RenderBackend::begin_frame(&mut recycled);
    // A first clip paints red and resets, recycling the mask buffer...
    recycled.execute(&[
        RenderCommand::set_clip_path(left.clone(), ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ]);
    // ...then the surface is cleared (next frame) and a disjoint clip paints
    // green in the same frame.
    recycled.pixmap.fill(sk::Color::TRANSPARENT);
    recycled.execute(&[
        RenderCommand::set_clip_path(right.clone(), ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ]);
    RenderBackend::end_frame(&mut recycled);

    let mut fresh = SoftwareBackend::new(w, h).unwrap();
    RenderBackend::begin_frame(&mut fresh);
    fresh.execute(&[
        RenderCommand::set_clip_path(right, ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ]);
    RenderBackend::end_frame(&mut fresh);

    let a = recycled.pixels().2.to_vec();
    let b = fresh.pixels().2.to_vec();
    if let Some(i) = (0..(w * h) as usize).find(|&i| a[i * 4..i * 4 + 4] != b[i * 4..i * 4 + 4]) {
        panic!(
            "recycled mask leaked at ({}, {}): recycled={:?} fresh={:?}",
            i as u32 % w,
            i as u32 / w,
            &a[i * 4..i * 4 + 4],
            &b[i * 4..i * 4 + 4]
        );
    }
    assert_eq!(
        pixel_at(recycled.pixmap(), 80, 50),
        (0, 255, 0, 255),
        "the second clip must paint its own region only"
    );
}

#[test]
fn test_offscreen_clip_hides_everything_then_resets() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let mut backend = SoftwareBackend::new(80, 60).unwrap();
    RenderBackend::begin_frame(&mut backend);
    let mut off = Path2D::new();
    off.add_rect(Rect::new(500.0, 500.0, 20.0, 20.0));
    backend.execute(&[
        RenderCommand::set_clip_path(off, ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 80.0, 60.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
        RenderCommand::fill_rect(
            Rect::new(10.0, 10.0, 20.0, 20.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
    ]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    assert_eq!(
        pixel_at(pixmap, 40, 30),
        (0, 0, 0, 0),
        "an off-screen clip must hide every draw"
    );
    assert_eq!(
        pixel_at(pixmap, 20, 20),
        (0, 0, 255, 255),
        "resetting the clip must restore full-surface drawing"
    );
}

#[test]
fn test_svg_fit_preserves_aspect_ratio() {
    use bitras_core::svg::SvgDocument;

    let svg_xml = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
        <rect x="0" y="0" width="20" height="20" fill="#ff0000" />
    </svg>"##;
    let doc = SvgDocument::parse(svg_xml).unwrap();

    let mut backend = SoftwareBackend::new(300, 150).unwrap();
    RenderBackend::begin_frame(&mut backend);
    // Destination is 200x100 (2:1) while the viewBox is 1:1. The SVG default
    // preserveAspectRatio="xMidYMid meet" scales uniformly by 1 and centers
    // the 100x100 content inside the 200x100 rect.
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::draw_svg(
            Rect::new(40.0, 20.0, 200.0, 100.0),
            doc,
            0.0,
        )],
    );
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    let px = |x: usize, y: usize| {
        let i = (y * 300 + x) * 4;
        (pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3])
    };
    // scale=1, tx=40+(200-100)/2=90, ty=20: the square covers x 90..110.
    assert_eq!(
        px(95, 25),
        (255, 0, 0, 255),
        "the shape must land at the centered destination offset"
    );
    assert_eq!(px(45, 25).3, 0, "left letterbox must stay clear");
    assert_eq!(px(150, 25).3, 0, "right letterbox must stay clear");
}

fn sweep_gradient(
    center: (f32, f32),
    start_angle: f32,
    end_angle: f32,
    stops: &[(f32, Color)],
) -> Gradient {
    let out: Vec<GradientStop> = stops
        .iter()
        .map(|&(offset, color)| GradientStop { offset, color })
        .collect();
    Gradient::Sweep(bitras_core::color::SweepGradient {
        center,
        start_angle,
        end_angle,
        interp: bitras_core::color::InterpSpace::Srgb,
        stops: out,
        dither: false,
    })
}

fn assert_pixel_near(got: (u8, u8, u8, u8), want: (u8, u8, u8, u8), what: &str) {
    let near = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() <= 4;
    assert!(
        near(got.0, want.0) && near(got.1, want.1) && near(got.2, want.2) && near(got.3, want.3),
        "{what}: got {got:?}, want {want:?}"
    );
}

#[test]
fn test_sweep_gradient_matches_core_sample() {
    let mut backend = SoftwareBackend::new(96, 96).unwrap();
    let gradient = sweep_gradient(
        (48.0, 48.0),
        0.0,
        std::f32::consts::TAU,
        &[
            (0.0, Color::rgba(1.0, 0.0, 0.0, 1.0)),
            (0.5, Color::rgba(0.0, 1.0, 0.0, 1.0)),
            (1.0, Color::rgba(0.0, 0.0, 1.0, 1.0)),
        ],
    );
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 96.0, 96.0),
            gradient: gradient.clone(),
            border_radius: [0.0; 4],
        }],
    );
    RenderBackend::end_frame(&mut backend);

    for (x, y) in [(80u32, 48u32), (48, 80), (16, 48), (48, 16), (70, 70)] {
        let want = bitras_core::gradient::sample(&gradient, x as f32 + 0.5, y as f32 + 0.5);
        let want = want.to_rgba8();
        assert_pixel_near(
            pixel_at(&backend.pixmap, x, y),
            want,
            &format!("sweep pixel ({x},{y})"),
        );
    }
}

#[test]
fn test_sweep_pad_before_start_and_after_end() {
    let mut backend = SoftwareBackend::new(96, 96).unwrap();
    // A quarter turn from +Y (down) to -X (left), red -> blue.
    let gradient = sweep_gradient(
        (48.0, 48.0),
        std::f32::consts::FRAC_PI_2,
        std::f32::consts::PI,
        &[
            (0.0, Color::rgba(1.0, 0.0, 0.0, 1.0)),
            (1.0, Color::rgba(0.0, 0.0, 1.0, 1.0)),
        ],
    );
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 96.0, 96.0),
            gradient,
            border_radius: [0.0; 4],
        }],
    );
    RenderBackend::end_frame(&mut backend);

    // Before the arc (the +X side) pads to the first stop.
    assert_pixel_near(
        pixel_at(&backend.pixmap, 80, 48),
        (255, 0, 0, 255),
        "before start",
    );
    // The arc itself: down is the start, left is the end.
    assert_pixel_near(
        pixel_at(&backend.pixmap, 48, 80),
        (255, 0, 0, 255),
        "start ray",
    );
    assert_pixel_near(
        pixel_at(&backend.pixmap, 16, 48),
        (0, 0, 255, 255),
        "end ray",
    );
    // After the arc (the +Y/up side) pads to the last stop.
    assert_pixel_near(
        pixel_at(&backend.pixmap, 48, 16),
        (0, 0, 255, 255),
        "after end",
    );
}

#[test]
fn test_sweep_degenerate_paints_first_stop() {
    for (start, end) in [(1.5, 1.0), (1.0, 1.0)] {
        let mut backend = SoftwareBackend::new(64, 64).unwrap();
        let gradient = sweep_gradient(
            (32.0, 32.0),
            start,
            end,
            &[
                (0.0, Color::rgba(1.0, 0.0, 0.0, 1.0)),
                (1.0, Color::rgba(0.0, 0.0, 1.0, 1.0)),
            ],
        );
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(
            &mut backend,
            &[RenderCommand::FillGradient {
                rect: Rect::new(0.0, 0.0, 64.0, 64.0),
                gradient,
                border_radius: [0.0; 4],
            }],
        );
        RenderBackend::end_frame(&mut backend);
        for (x, y) in [(52u32, 32u32), (32, 52), (12, 32), (32, 12)] {
            assert_pixel_near(
                pixel_at(&backend.pixmap, x, y),
                (255, 0, 0, 255),
                "degenerate sweep is the first stop",
            );
        }
    }
}

#[test]
fn test_sweep_invalid_angles_are_transparent() {
    let mut backend = SoftwareBackend::new(32, 32).unwrap();
    let gradient = sweep_gradient(
        (f32::NAN, 16.0),
        0.0,
        std::f32::consts::TAU,
        &[
            (0.0, Color::rgba(1.0, 0.0, 0.0, 1.0)),
            (1.0, Color::rgba(0.0, 0.0, 1.0, 1.0)),
        ],
    );
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 32.0, 32.0),
            gradient,
            border_radius: [0.0; 4],
        }],
    );
    RenderBackend::end_frame(&mut backend);
    assert_eq!(
        pixel_at(&backend.pixmap, 16, 16).3,
        0,
        "invalid sweep must not paint"
    );
}

#[test]
fn test_sweep_transformed_moves_the_seam() {
    let mut backend = SoftwareBackend::new(96, 96).unwrap();
    let gradient = sweep_gradient(
        (48.0, 48.0),
        0.0,
        std::f32::consts::TAU,
        &[
            (0.0, Color::rgba(1.0, 0.0, 0.0, 1.0)),
            (0.5, Color::rgba(0.0, 1.0, 0.0, 1.0)),
            (1.0, Color::rgba(0.0, 0.0, 1.0, 1.0)),
        ],
    );
    // +90 degrees around (48,48) in a Y-down frame maps local +X to screen
    // +Y. Column-major: x' = -y + (cx+cy), y' = x + (cy-cx).
    let transform = [
        0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 96.0, 0.0, 0.0, 1.0,
    ];
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::FillGradientTransformed {
            rect: Rect::new(0.0, 0.0, 96.0, 96.0),
            gradient: gradient.clone(),
            border_radius: [0.0; 4],
            transform,
        }],
    );
    RenderBackend::end_frame(&mut backend);

    // The local +X start ray now points down on screen, and local +Y points
    // left. Sampling just left of that ray is just after the start (red);
    // just right of it is just before the end of the turn (blue). This proves
    // the shader transform moved the seam with the path instead of leaving it
    // at screen +X.
    let left_of_seam = bitras_core::gradient::sample(&gradient, 80.0, 51.0).to_rgba8();
    assert_pixel_near(
        pixel_at(&backend.pixmap, 44, 80),
        left_of_seam,
        "rotated seam (start side)",
    );
    let right_of_seam = bitras_core::gradient::sample(&gradient, 80.0, 45.0).to_rgba8();
    assert_pixel_near(
        pixel_at(&backend.pixmap, 52, 80),
        right_of_seam,
        "rotated seam (end side)",
    );
    assert!(
        left_of_seam.0 > 200 && left_of_seam.2 < 60,
        "start side must be red-ish: {left_of_seam:?}"
    );
    assert!(
        right_of_seam.2 > 200 && right_of_seam.0 < 60,
        "end side must be blue-ish: {right_of_seam:?}"
    );
    // Screen right is local -Y (t = 0.75): half green + half blue.
    let want = bitras_core::gradient::sample(&gradient, 48.0, 16.0).to_rgba8();
    assert_pixel_near(pixel_at(&backend.pixmap, 80, 48), want, "rotated quarter");
}

/// D5 helper: 90 deg rotation about `(cx, cy)` in column-major form.
fn rotate_90_about(cx: f32, cy: f32) -> [f32; 16] {
    [
        0.0,
        1.0,
        0.0,
        0.0,
        -1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        cx + cy,
        cy - cx,
        0.0,
        1.0,
    ]
}

/// D5: `PushTransform` must rotate text instead of rendering the AABB
/// axis-aligned (the pre-fix draw_text_run used only the projected rect).
#[test]
fn test_rotated_text_is_transformed() {
    let mut backend = SoftwareBackend::new(120, 120).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[
        RenderCommand::push_transform(rotate_90_about(50.0, 26.0)),
        RenderCommand::DrawTextRun {
            text: "iiiiiiiiiiii".into(),
            rect: Rect::new(10.0, 20.0, 80.0, 12.0),
            font: FontDescriptor::default(),
            font_size: 16.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::Auto,
            line_height: None,
            wrapping: bitras_core::scene::TextWrap::None,
            letter_spacing: 0.0,
            ellipsize: bitras_core::scene::EllipsizeMode::Off,
            spans: Vec::new(),
            fill_gradient: None,
            sdf: false,
            hinting: Default::default(),
            pattern_fill: Default::default(),
        },
        RenderCommand::pop_transform(),
    ]);
    RenderBackend::end_frame(&mut backend);
    let (min_x, min_y, max_x, max_y) = ink_bbox(backend.pixmap()).expect("text ink");
    let (w, h) = (max_x - min_x + 1, max_y - min_y + 1);
    assert!(
        h > w * 2,
        "90°-rotated text must be tall, got {w}x{h} (AABB fallback would be wide)"
    );
}

/// F-226 (eval D-12): software approximates a projective push by
/// its affine part (tiny-skia is affine-only) -- a pure perspective
/// row over identity therefore renders identically to identity.
#[test]
fn test_perspective_push_approximates_affine_on_software() {
    let run = |m: [f32; 16]| -> Vec<u8> {
        let mut backend = SoftwareBackend::new(120, 120).unwrap();
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&[
            RenderCommand::push_transform(m),
            RenderCommand::DrawTextRun {
                text: "iiiiiiiiiiii".into(),
                rect: Rect::new(10.0, 20.0, 80.0, 12.0),
                font: FontDescriptor::default(),
                font_size: 16.0,
                color: Color::rgba(1.0, 1.0, 1.0, 1.0),
                horizontal_align: TextAlign::Left,
                vertical_align: VerticalAlign::Top,
                direction: TextDirection::Auto,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: 0.0,
                ellipsize: bitras_core::scene::EllipsizeMode::Off,
                spans: Vec::new(),
                fill_gradient: None,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
            },
            RenderCommand::pop_transform(),
        ]);
        RenderBackend::end_frame(&mut backend);
        backend.pixels().2.to_vec()
    };
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let mut persp = identity;
    persp[7] = 0.02;
    persp[15] = 0.4;
    assert_eq!(
        run(persp),
        run(identity),
        "software drops the projective row (affine approximation)"
    );
}

/// D5: `PushTransform` must rotate image quads.
#[test]
fn test_rotated_image_is_transformed() {
    let id =
        image_store::register_image(2, 2, [255u8, 0, 0, 255].repeat(4)).expect("valid test image");
    let mut backend = SoftwareBackend::new(120, 120).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[
        RenderCommand::push_transform(rotate_90_about(50.0, 30.0)),
        RenderCommand::draw_image(Rect::new(30.0, 25.0, 40.0, 10.0), ImageHandle(id), 1.0),
        RenderCommand::pop_transform(),
    ]);
    RenderBackend::end_frame(&mut backend);
    image_store::unregister_image(id);
    let (min_x, min_y, max_x, max_y) = ink_bbox(backend.pixmap()).expect("image ink");
    let (w, h) = (max_x - min_x + 1, max_y - min_y + 1);
    assert!(
        h > w * 2,
        "90°-rotated 40x10 image must be tall, got {w}x{h}"
    );
}

/// #7: scaling a rotated command stream must scale it exactly once -- the
/// backend applies the PushTransform matrix to already-scaled geometry, so
/// the matrix must be conjugated (`S * M * S^-1`), not pre-multiplied.
#[test]
fn test_scale_commands_rotated_image_scales_once() {
    let id =
        image_store::register_image(2, 2, [255u8, 0, 0, 255].repeat(4)).expect("valid test image");
    let render = |scale: f32| {
        let logical = 64u32;
        let physical = (logical as f32 * scale) as u32;
        let mut cmds = vec![
            RenderCommand::push_transform(rotate_90_about(32.0, 32.0)),
            RenderCommand::draw_image(Rect::new(12.0, 27.0, 40.0, 10.0), ImageHandle(id), 1.0),
            RenderCommand::pop_transform(),
        ];
        bitras_core::command::scale_commands(&mut cmds, scale);
        let mut backend = SoftwareBackend::new(physical, physical).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let (min_x, min_y, max_x, max_y) = ink_bbox(backend.pixmap()).expect("image ink");
        (max_x - min_x + 1, max_y - min_y + 1)
    };
    let (w1, h1) = render(1.0);
    let (w2, h2) = render(2.0);
    assert!(
        h1 > w1 * 2,
        "1x rotated 40x10 image must be tall: {w1}x{h1}"
    );
    assert!(
        (w2 as i32 - 2 * w1 as i32).abs() <= 4,
        "scaled width {w2} must be ~2x {w1} (not 4x)"
    );
    assert!(
        (h2 as i32 - 2 * h1 as i32).abs() <= 6,
        "scaled height {h2} must be ~2x {h1} (not 4x)"
    );
    image_store::unregister_image(id);
}

/// #7: same single-scale contract for a rotated transformed gradient.
#[test]
fn test_scale_commands_rotated_gradient_scales_once() {
    use bitras_core::color::{Gradient, GradientSpread, GradientStop, LinearGradient};
    let render = |scale: f32| {
        let physical = (64.0 * scale) as u32;
        let gradient = Gradient::Linear(LinearGradient {
            start: (12.0, 27.0),
            end: (52.0, 27.0),
            spread: GradientSpread::Pad,
            interp: Default::default(),
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                },
                GradientStop {
                    offset: 1.0,
                    color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                },
            ],
            dither: false,
        });
        let mut cmds = vec![RenderCommand::fill_gradient_transformed(
            Rect::new(12.0, 27.0, 40.0, 10.0),
            gradient,
            [0.0; 4],
            rotate_90_about(32.0, 32.0),
        )];
        bitras_core::command::scale_commands(&mut cmds, scale);
        let mut backend = SoftwareBackend::new(physical, physical).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let (min_x, min_y, max_x, max_y) = ink_bbox(backend.pixmap()).expect("gradient ink");
        (max_x - min_x + 1, max_y - min_y + 1)
    };
    let (w1, h1) = render(1.0);
    let (w2, h2) = render(2.0);
    assert!(h1 > w1 * 2, "1x rotated gradient must be tall: {w1}x{h1}");
    assert!(
        (w2 as i32 - 2 * w1 as i32).abs() <= 4,
        "scaled width {w2} must be ~2x {w1} (not 4x)"
    );
    assert!(
        (h2 as i32 - 2 * h1 as i32).abs() <= 6,
        "scaled height {h2} must be ~2x {h1} (not 4x)"
    );
}

/// D5: `PushTransform` must rotate SVG primitives.
#[test]
fn test_rotated_svg_is_transformed() {
    use bitras_core::svg::SvgDocument;
    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 10"><rect x="0" y="0" width="40" height="10" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    let mut backend = SoftwareBackend::new(120, 120).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[
        RenderCommand::push_transform(rotate_90_about(50.0, 30.0)),
        RenderCommand::draw_svg(Rect::new(30.0, 25.0, 40.0, 10.0), doc, 0.0),
        RenderCommand::pop_transform(),
    ]);
    RenderBackend::end_frame(&mut backend);
    let (min_x, min_y, max_x, max_y) = ink_bbox(backend.pixmap()).expect("svg ink");
    let (w, h) = (max_x - min_x + 1, max_y - min_y + 1);
    assert!(h > w * 2, "90°-rotated 40x10 SVG must be tall, got {w}x{h}");
}

/// F-047: split caps -- square start extends, butt end flush
/// (software mesh route for differing caps).
#[test]
fn test_stroke_path_split_caps_pixels() {
    use bitras_core::geometry::{Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    let mut path = Path2D::new();
    path.move_to(10.0, 20.5);
    path.line_to(50.0, 20.5);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::stroke_path_styled(
            path,
            PathStroke {
                gradient: None,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                width: 4.0,
                cap_start: StrokeCap::Square,
                cap_end: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
                dash: None,
                non_scaling_stroke: false,
            },
        )],
    );
    RenderBackend::end_frame(&mut backend);
    let (_, _, pixels) = RenderBackend::pixels(&backend);
    let red_at = |x: usize| pixels[(20 * 60 + x) * 4] > 200;
    assert!(red_at(9), "square start cap extends to x=8..10");
    assert!(red_at(30), "middle paints");
    assert!(!red_at(52), "butt end cap stops at x=50");
}

/// D-09: `PathStroke::miter_limit` reaches the rasterizer. A 20-degree
/// spike has a miter ratio of ~5.76, so limit 4 bevels it and limit 10
/// keeps the tip (which reaches ~(41.3, 28)).
#[test]
fn test_stroke_path_miter_limit_pixels() {
    use bitras_core::geometry::{Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    let spike = || {
        let mut path = Path2D::new();
        let out = 160f32.to_radians();
        path.move_to(20.0, 30.0)
            .line_to(30.0, 30.0)
            .line_to(30.0 + 10.0 * out.cos(), 30.0 + 10.0 * out.sin());
        path
    };
    let render = |limit: f32| {
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(
            &mut backend,
            &[RenderCommand::stroke_path_styled(
                spike(),
                PathStroke {
                    gradient: None,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                    width: 4.0,
                    cap_start: StrokeCap::Butt,
                    cap_end: StrokeCap::Butt,
                    join: StrokeJoin::Miter,
                    miter_limit: limit,
                    dash: None,
                    non_scaling_stroke: false,
                },
            )],
        );
        RenderBackend::end_frame(&mut backend);
        let (_, _, pixels) = RenderBackend::pixels(&backend);
        pixels
    };
    let red = |pixels: &[u8], x: usize, y: usize| pixels[(y * 60 + x) * 4] > 200;
    let beveled = render(4.0);
    let mitered = render(10.0);
    assert!(
        red(&mitered, 36, 28),
        "limit 10 keeps the spike wedge past x=36"
    );
    assert!(
        !red(&beveled, 36, 28),
        "limit 4 bevels the spike before x=31"
    );
    // Both still paint the segments away from the tip.
    assert!(red(&beveled, 25, 30) && red(&mitered, 25, 30));
}

/// F-050: a discretized stroke deviates from the straight line at
/// the displaced points (self-calibrating: expectations are read
/// from the discretized geometry itself).
#[test]
fn test_stroke_path_discretized_pixels() {
    use bitras_core::geometry::{Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    let mut path = Path2D::new();
    path.move_to(2.0, 20.0);
    path.line_to(58.0, 20.0);
    let cut = path.discretized(8.0, 6.0, 42);
    // Find the most-displaced vertex to aim assertions at.
    let peak = cut
        .commands
        .iter()
        .filter_map(|c| match c {
            PathCommand::MoveTo(x, y) | PathCommand::LineTo(x, y) => Some((*x, *y)),
            _ => None,
        })
        .filter(|&(_, y)| (y - 20.0).abs() > 3.0)
        .max_by(|a, b| (a.1 - 20.0).abs().partial_cmp(&(b.1 - 20.0).abs()).unwrap())
        .expect("discrete effect must displace some point");

    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::stroke_path_styled(
            cut,
            PathStroke {
                gradient: None,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                width: 3.0,
                cap_start: StrokeCap::Butt,
                cap_end: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
                dash: None,
                non_scaling_stroke: false,
            },
        )],
    );
    RenderBackend::end_frame(&mut backend);
    let (_, _, pixels) = RenderBackend::pixels(&backend);
    let red_at = |x: usize, y: usize| pixels[(y * 60 + x) * 4] > 200;
    let (px, py) = (peak.0.round() as usize, peak.1.round() as usize);
    assert!(
        red_at(px, py),
        "stroke must paint at the displaced vertex ({px},{py})"
    );
}

/// F-049: corner-rounded fill cuts the square corner -- the corner
/// pixel stays clear, the interior paints.
#[test]
fn test_corner_rounded_fill_pixels() {
    use bitras_core::geometry::Path2D;

    let mut backend = SoftwareBackend::new(60, 60).unwrap();
    RenderBackend::begin_frame(&mut backend);
    let mut path = Path2D::new();
    path.move_to(10.0, 10.0)
        .line_to(50.0, 10.0)
        .line_to(50.0, 50.0)
        .line_to(10.0, 50.0)
        .close();
    let rounded = path.corner_rounded(10.0, 120.0);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::fill_path(
            rounded,
            Color::rgba(1.0, 0.0, 0.0, 1.0),
            bitras_core::scene::ClipRule::NonZero,
        )],
    );
    RenderBackend::end_frame(&mut backend);
    let (_, _, pixels) = RenderBackend::pixels(&backend);
    let red_at = |x: usize, y: usize| pixels[(y * 60 + x) * 4] > 200;
    assert!(!red_at(11, 11), "rounded-off corner must stay clear");
    assert!(red_at(30, 30), "interior must paint");
    assert!(red_at(15, 15), "inside the arc must paint");
}

/// F-048: a conic segment fills through its cubic equivalent --
/// inside just below the curve paints, above it stays clear.
#[test]
fn test_conic_fill_pixels() {
    use bitras_core::geometry::Path2D;

    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    let mut path = Path2D::new();
    path.move_to(5.0, 35.0);
    path.conic_to(30.0, -10.0, 55.0, 35.0, 0.5);
    path.close();
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::fill_path(
            path,
            Color::rgba(1.0, 0.0, 0.0, 1.0),
            bitras_core::scene::ClipRule::NonZero,
        )],
    );
    RenderBackend::end_frame(&mut backend);
    let (_, _, pixels) = RenderBackend::pixels(&backend);
    let red_at = |x: usize, y: usize| pixels[(y * 60 + x) * 4] > 200;
    assert!(red_at(30, 24), "just below the conic apex must paint");
    assert!(!red_at(30, 10), "above the conic apex must stay clear");
}

/// F-046: a trimmed path strokes only the kept middle section.
#[test]
fn test_stroke_path_trimmed_pixels() {
    use bitras_core::geometry::{Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    let mut backend = SoftwareBackend::new(60, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    let mut path = Path2D::new();
    path.move_to(2.0, 10.0);
    path.line_to(58.0, 10.0);
    let trimmed = path.trimmed(0.25, 0.75);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::stroke_path_styled(
            trimmed,
            PathStroke {
                gradient: None,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                width: 4.0,
                cap_start: StrokeCap::Butt,
                cap_end: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
                dash: None,
                non_scaling_stroke: false,
            },
        )],
    );
    RenderBackend::end_frame(&mut backend);
    let (_, _, pixels) = RenderBackend::pixels(&backend);
    let red_at = |x: usize| pixels[(10 * 60 + x) * 4] > 200;
    assert!(!red_at(5), "trimmed-away start must stay clear");
    assert!(red_at(30), "kept middle must paint");
    assert!(!red_at(55), "trimmed-away end must stay clear");
}

#[test]
fn test_stroke_path_dashes_leave_gaps() {
    use bitras_core::geometry::{DashPattern, Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    let mut backend = SoftwareBackend::new(60, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);

    let mut path = Path2D::new();
    path.move_to(2.0, 10.0);
    path.line_to(58.0, 10.0);

    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::stroke_path_styled(
            path,
            PathStroke {
                gradient: None,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                width: 4.0,
                cap_start: StrokeCap::Butt,
                cap_end: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
                dash: DashPattern::new(&[6.0, 6.0], 0.0),
                non_scaling_stroke: false,
            },
        )],
    );
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    // Dash pattern anchored at x=2: painted [2,8], gap [8,14], painted [14,20].
    let painted = |x: i32| {
        let idx = (10 * 60 + x) as usize * 4;
        pixels[idx] > 200 // red
    };
    assert!(painted(5), "first dash must paint");
    assert!(!painted(11), "the gap between dashes stays clear");
    assert!(painted(17), "the next dash paints after the gap");
}

/// F-118: displacement by an independent turbulence map wobbles
/// the white/black boundary; far-field pixels are unchanged.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_displacement_turbulence_map_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;
    let render = |svg: &str| {
        let doc = SvgDocument::parse(svg).unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().data().to_vec()
    };
    let plain = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></svg>"##,
    );
    let disp = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feTurbulence type="fractalNoise" baseFrequency="0.08" numOctaves="3" seed="11" result="t"/><feDisplacementMap in="SourceGraphic" in2="t" scale="20" xChannelSelector="R" yChannelSelector="G"/></filter></defs><g filter="url(#d)"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></g></svg>"##,
    );
    let mut diffs = 0usize;
    for y in 5..35 {
        for x in 18..42 {
            let i = (y * 60 + x) * 4;
            if plain[i] != disp[i] {
                diffs += 1;
            }
        }
    }
    assert!(
        diffs > 20,
        "turbulence displacement must wobble the boundary: {diffs} diffs"
    );
    let far_l = (20 * 60 + 5) * 4;
    let far_r = (20 * 60 + 55) * 4;
    assert!(disp[far_l] > 200, "far-left stays white: {}", disp[far_l]);
    assert!(disp[far_r] < 80, "far-right stays black: {}", disp[far_r]);
}

/// F-121 (#8): variation-axis settings reach the rasterizer.
/// Ubuntu ships a variable face (wght/wdth axes) in the system
/// fonts; wght=900 bolds the outline, wght=400 matches the
/// default instance pixel-for-pixel, wdth squeezes it.
#[test]
fn test_variation_axes_rasterize() {
    // Serialize against layout-cache assertions in sibling tests:
    // loading bumps the global font generation.
    let _guard = FONT_MUTATION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use bitras_core::resources::handle::{FontDescriptor, FontVariation};
    let var_path = "/usr/share/fonts/truetype/ubuntu/Ubuntu[wdth,wght].ttf";
    let Ok(bytes) = std::fs::read(var_path) else {
        eprintln!("SKIP variation_axes_rasterize: no Ubuntu variable font");
        return;
    };
    let _ = bitras_fonts::load_font_data(bytes);
    let render = |variations: Vec<FontVariation>| {
        let font = FontDescriptor::new("Ubuntu", 400, 0).with_variations(variations);
        let mut backend = SoftwareBackend::new(160, 48).unwrap();
        backend.begin_frame();
        backend.execute(&[RenderCommand::DrawTextRun {
            text: "Hamburgve".to_string(),
            rect: bitras_core::geometry::Rect::new(0.0, 0.0, 160.0, 48.0),
            font,
            font_size: 32.0,
            color: bitras_core::color::Color::rgba(0.0, 0.0, 0.0, 1.0),
            horizontal_align: bitras_core::scene::TextAlign::Left,
            vertical_align: bitras_core::scene::VerticalAlign::Top,
            direction: bitras_core::scene::TextDirection::Ltr,
            line_height: None,
            wrapping: bitras_core::scene::TextWrap::None,
            letter_spacing: 0.0,
            ellipsize: bitras_core::scene::EllipsizeMode::Off,
            spans: Vec::new(),
            fill_gradient: None,
            sdf: false,
            hinting: Default::default(),
            pattern_fill: Default::default(),
        }]);
        let (_w, _h, px) = backend.pixels();
        px.to_vec()
    };
    let diff = |a: &[u8], b: &[u8]| a.iter().zip(b.iter()).filter(|(x, y)| x != y).count();
    let plain = render(Vec::new());
    let at_default = render(vec![
        FontVariation::try_new("wght", 400.0).expect("valid axis")
    ]);
    assert_eq!(
        plain, at_default,
        "wght=400 must match the default instance"
    );
    let bold = render(vec![
        FontVariation::try_new("wght", 900.0).expect("valid axis")
    ]);
    assert!(
        diff(&plain, &bold) > 100,
        "wght=900 must bolden the outline: {} diffs",
        diff(&plain, &bold)
    );
    let condensed = render(vec![
        FontVariation::try_new("wdth", 50.0).expect("valid axis")
    ]);
    assert!(
        diff(&plain, &condensed) > 100,
        "wdth=50 must squeeze the outline: {} diffs",
        diff(&plain, &condensed)
    );
    assert_ne!(bold, condensed);
}

/// F-123: custom WGSL shaders are a documented skip on the
/// software backend (cannot execute WGSL): pixels unchanged.
#[test]
fn test_custom_shader_skipped_on_software() {
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::fill_rect(
            bitras_core::geometry::Rect::new(0.0, 0.0, 60.0, 40.0),
            bitras_core::color::Color::rgba(1.0, 1.0, 1.0, 1.0),
        ),
        RenderCommand::DrawCustomShader {
            rect: bitras_core::geometry::Rect::new(10.0, 10.0, 40.0, 20.0),
            wgsl: std::sync::Arc::from(
                "@fragment fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> { return vec4<f32>(1.0, 0.0, 0.0, 1.0); }",
            ),
            uniforms: [0.0; 16],
        },
    ]);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let i = (15 * 60 + 15) * 4;
    assert!(
        px[i] > 240 && px[i + 1] > 240 && px[i + 2] > 240,
        "software must skip custom shaders: ({},{},{})",
        px[i],
        px[i + 1],
        px[i + 2]
    );
}

/// F-124: displacement by a distinct *rendered* map surface
/// (blurred source) wobbles the boundary; far field unchanged.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_displacement_surface_map_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;
    let render = |svg: &str| {
        let doc = SvgDocument::parse(svg).unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().data().to_vec()
    };
    let plain = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></svg>"##,
    );
    let disp = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feGaussianBlur in="SourceGraphic" stdDeviation="3" result="b"/><feDisplacementMap in="SourceGraphic" in2="b" scale="20" xChannelSelector="R" yChannelSelector="G"/></filter></defs><g filter="url(#d)"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></g></svg>"##,
    );
    let mut diffs = 0usize;
    for y in 5..35 {
        for x in 18..42 {
            let i = (y * 60 + x) * 4;
            if plain[i] != disp[i] {
                diffs += 1;
            }
        }
    }
    assert!(
        diffs > 20,
        "surface-map displacement must wobble the boundary: {diffs} diffs"
    );
    let far_l = (20 * 60 + 5) * 4;
    let far_r = (20 * 60 + 55) * 4;
    assert!(disp[far_l] > 200, "far-left stays white: {}", disp[far_l]);
    assert!(disp[far_r] < 80, "far-right stays black: {}", disp[far_r]);
}

/// F-125 (#72): scene-level non-scaling stroke keeps device-px
/// thickness under a 2x node transform (scaling stroke doubles).
#[test]
fn test_stroke_nonscaling_thickness_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::resources::handle::FontDescriptor;
    let _ = FontDescriptor::default();
    let render = |non_scaling: bool| {
        let mut path = Path2D::new();
        path.move_to(0.0, 10.0).line_to(30.0, 10.0);
        let mut stroke =
            bitras_core::scene::PathStroke::solid(Color::rgba(0.0, 0.0, 0.0, 1.0), 3.0);
        stroke.non_scaling_stroke = non_scaling;
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node {
            transform: Some([
                2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ]),
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: bitras_core::scene::NodeKind::Path(bitras_core::scene::PathNode {
                path,
                fill: None,
                stroke: Some(stroke),
                fill_rule: bitras_core::scene::ClipRule::NonZero,
            }),
        });
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(80, 48).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let (_w, _h, px) = backend.pixels();
        // Thickness = dark rows in column x=30 (line spans x 0..60).
        (0..48).filter(|&y| px[(y * 80 + 30) * 4 + 3] > 128).count()
    };
    let scaling = render(false);
    let pinned = render(true);
    assert!(scaling >= 5, "scaling stroke ~6px thick, got {scaling}");
    assert!(
        (2..=3).contains(&pinned),
        "non-scaling stroke ~3px thick, got {pinned}"
    );
}

/// F-131 (#52): `<textPath>` glyphs follow the arc (ink rises
/// above the chord in the middle) on software.
#[cfg(feature = "svg-text")]
#[test]
fn test_svg_textpath_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;
    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 60"><defs><path id="p" d="M5 45 Q60 5 115 45"/></defs><text font-family="sans-serif" font-size="16" fill="#000000"><textPath href="#p">Hamburg</textPath></text></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 120.0, 60.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(120, 60).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let (_w, _h, px) = backend.pixels();
    let dark = |x: usize, y: usize| px[(y * 120 + x) * 4 + 3] > 100;
    // Middle glyphs ride the arc crest (~y 20-30), well above the
    // chord endpoints (~y 45): ink must exist high in the middle.
    let high_middle = (0..60).any(|y| (50..70).any(|x| dark(x, y)));
    assert!(high_middle, "textPath glyphs must rise along the arc crest");
    // And ink near the start point at the path's left foot.
    let low_left = (35..55).any(|y| (0..25).any(|x| dark(x, y)));
    assert!(low_left, "textPath glyphs start at the path foot");
}

/// F-223 (eval D-18): `side="right"` lays glyphs back from the path
/// end, rotated 180 degrees (ink hangs below the path line at the
/// right end for a left-to-right horizontal path).
#[cfg(feature = "svg-text")]
#[test]
fn test_svg_textpath_side_right_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::{SvgDocument, SvgElement};
    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 60"><defs><path id="p" d="M5 30 H115"/></defs><text font-family="sans-serif" font-size="16" fill="#000000"><textPath href="#p" side="right">HH</textPath></text></svg>"##,
    )
    .unwrap();
    match &doc.elements[0] {
        SvgElement::Text(t) => {
            let tp = t.text_path.as_ref().expect("textPath resolved");
            assert!(tp.right_side, "side=right must parse to right_side");
        }
        other => panic!("expected text element, got {other:?}"),
    }
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 120.0, 60.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(120, 60).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let (_w, _h, px) = backend.pixels();
    let dark = |x: usize, y: usize| px[(y * 120 + x) * 4 + 3] > 100;
    // Right side: ink at the path's right end, hanging BELOW the
    // path line (180-degree rotation puts the ascent downward).
    let right_below = (30..55).any(|y| (90..120).any(|x| dark(x, y)));
    assert!(
        right_below,
        "side=right glyphs sit at the path end, below the line"
    );
    // Left side stays empty (startOffset 0 anchors at the end).
    let left_any = (0..60).any(|y| (0..40).any(|x| dark(x, y)));
    assert!(!left_any, "side=right with offset 0 must not ink the left");
}

#[test]
fn image_store_counters_flow_into_frame_timing() {
    // F-149: registrations/store_evictions deltas from the global
    // image store land in FrameTiming per frame.
    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    let _id =
        bitras_core::image_store::register_image(1, 1, vec![0u8; 4]).expect("valid test image");
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::end_frame(&mut backend);
    let timing = backend.take_frame_timing();
    assert!(
        timing.registrations >= 1,
        "registrations delta = {}",
        timing.registrations
    );
}

#[test]
fn test_fill_gradient_keeps_stops_beyond_32() {
    let mut backend = SoftwareBackend::new(100, 20).unwrap();
    let stops: Vec<GradientStop> = (0..40)
        .map(|i| GradientStop {
            offset: i as f32 / 39.0,
            color: if i < 32 {
                Color::rgba(0.0, 0.0, 0.0, 1.0)
            } else {
                Color::rgba(1.0, 0.0, 0.0, 1.0)
            },
        })
        .collect();
    let gradient = Gradient::Linear(LinearGradient {
        spread: GradientSpread::Pad,
        interp: bitras_core::color::InterpSpace::Srgb,
        start: (0.0, 0.0),
        end: (100.0, 0.0),
        stops,
        dither: false,
    });
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_gradient(
        Rect::new(0.0, 0.0, 100.0, 20.0),
        gradient,
    )]);
    RenderBackend::end_frame(&mut backend);
    let (r, g, b, a) = pixel_at(backend.pixmap(), 90, 10);
    assert!(
        r > 200 && g < 40 && b < 40 && a == 255,
        "stops 32..40 must render red at t=0.9, got ({r},{g},{b},{a})"
    );
    let (r, _, b, a) = pixel_at(backend.pixmap(), 50, 10);
    assert!(
        r < 20 && b < 20 && a == 255,
        "stop 19..20 region stays black at t=0.5, got ({r},{b},{a})"
    );
}

/// WP-08: regression for the libfuzzer-found `decode_png` crash
/// artifact (70-byte PNG, IHDR 511x264 with a truncated IDAT).
/// The decoder must reject it gracefully -- never panic -- and any
/// accepted decode must honour the fuzz invariant (dimensions
/// within `MAX_IMAGE_PIXELS`, buffer exactly `w*h*4`).
#[test]
fn decode_png_truncated_idat_artifact_never_panics() {
    let artifact: [u8; 70] = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0xff, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x21, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc,
        0x48, 0x44, 0x41, 0x54, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xa9, 0x8c, 0x21, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    if let Some((w, h, px)) = crate::decode_png(&artifact) {
        let px_count = (w as u64).saturating_mul(h as u64);
        assert!(
            px_count <= crate::MAX_IMAGE_PIXELS,
            "decoded dimensions exceed MAX_IMAGE_PIXELS: {w}x{h}"
        );
        assert_eq!(px.len(), (px_count * 4) as usize);
    }
}
