//! tests split part 1 (WP-19 pure move).

use super::*;

#[test]
fn morphology_dilate_grows_element() {
    // F-288: dilate radius 2 grows the 4x4 red block by 2px
    // on every side through the capture path.
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let cmds = filtered_layer_cmds(
        Some(Morphology {
            op: MorphOp::Dilate,
            radius: [2.0, 2.0],
        }),
        None,
        fill_rect_cmd(Rect::new(5.0, 5.0, 4.0, 4.0), red),
    );
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "morphology layer stays native"
    );
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(3, 3), [255, 0, 0, 255], "dilated corner paints");
    assert_eq!(at(10, 10), [255, 0, 0, 255], "dilated far corner paints");
    assert_eq!(at(2, 2), [0, 0, 0, 0], "past dilation empty");
}

#[test]
fn convolve_shifts_element() {
    // F-288: kernel [1,0,0] with target x=1 samples x-1, so
    // the 1px dot moves one pixel right.
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let mut kernel = [0.0f32; 49];
    kernel[0] = 1.0;
    let cmds = filtered_layer_cmds(
        None,
        Some(Convolve {
            kernel,
            order: (3, 1),
            divisor: 1.0,
            bias: 0.0,
            preserve_alpha: false,
            target: (1, 0),
        }),
        fill_rect_cmd(Rect::new(5.0, 5.0, 1.0, 1.0), red),
    );
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "convolve layer stays native"
    );
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(6, 5), [255, 0, 0, 255], "dot shifted right");
    assert_eq!(at(5, 5), [0, 0, 0, 0], "origin vacated");
}

#[test]
fn hyperbolic_conic_matches_software() {
    // F-289: w=2 conic (curve midpoint (10, 4.67)) fill
    // agrees with tiny-skia's exact conic rasterization.
    let cmds = [RenderCommand::FillPath {
        path: Path2D {
            commands: vec![
                PathCommand::MoveTo(2.0, 10.0),
                PathCommand::ConicTo(10.0, 2.0, 18.0, 10.0, 2.0),
                PathCommand::LineTo(18.0, 18.0),
                PathCommand::LineTo(2.0, 18.0),
                PathCommand::Close,
            ],
        },
        color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        rule: ClipRule::NonZero,
    }];
    let render = |vello: bool| {
        if vello {
            let mut b = VelloCpuBackend::new(20, 20).expect("backend");
            b.begin_frame();
            b.execute(&cmds);
            b.end_frame();
            assert!(!b.last_frame_fell_back(), "hyperbolic conic stays native");
            b.pixels().2
        } else {
            let mut b = bitras_software::SoftwareBackend::new(20, 20).expect("backend");
            use bitras_core::backend::RenderBackend as _;
            b.begin_frame();
            b.execute(&cmds);
            b.end_frame();
            b.pixels().2.to_vec()
        }
    };
    let vx = render(true);
    let sw = render(false);
    let alpha = |px: &[u8], x: usize, y: usize| px[(y * 20 + x) * 4 + 3];
    for (label, px) in [("vello", &vx), ("software", &sw)] {
        assert!(alpha(px, 10, 6) > 200, "{label}: below arc paints");
        assert_eq!(alpha(px, 10, 3), 0, "{label}: above arc empty");
    }
}

fn render_both(cmds: &[RenderCommand], w: u32, h: u32) -> (Vec<u8>, Vec<u8>) {
    let mut b = VelloCpuBackend::new(w, h).expect("vello backend");
    b.begin_frame();
    b.execute(cmds);
    b.end_frame();
    assert!(!b.last_frame_fell_back(), "frame must stay native");
    let vx = b.pixels().2;
    let mut sw = bitras_software::SoftwareBackend::new(w, h).expect("sw backend");
    use bitras_core::backend::RenderBackend as _;
    sw.begin_frame();
    sw.execute(cmds);
    sw.end_frame();
    (vx, sw.pixels().2.to_vec())
}

#[test]
fn displacement_matches_software() {
    // F-291: own-channel displacement (R drives X, A drives Y)
    // pixel-parity with the software mirror.
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let green = Color::rgba(0.0, 1.0, 0.0, 1.0);
    let cmds = vec![
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: Some(Displacement {
                scale: 6.0,
                x_channel: 0,
                y_channel: 3,
                map: None,
            }),
            lighting: None,
            mask_style: bitras_core::scene::MaskStyle::Normal,
            rect: None,
        },
        fill_rect_cmd(Rect::new(0.0, 0.0, 10.0, 20.0), red),
        fill_rect_cmd(Rect::new(10.0, 0.0, 10.0, 20.0), green),
        RenderCommand::PopLayer,
    ];
    let (vx, sw) = render_both(&cmds, 20, 20);
    for (label, px) in [("vello", &vx), ("software", &sw)] {
        assert_eq!(
            px_at(px, 20, 9, 10),
            [0, 255, 0, 255],
            "{label}: boundary displaced to green"
        );
        assert_eq!(
            px_at(px, 20, 5, 10),
            [255, 0, 0, 255],
            "{label}: deep red stays red"
        );
        assert_eq!(
            px_at(px, 20, 15, 10),
            [0, 255, 0, 255],
            "{label}: deep green stays green"
        );
    }
    assert_eq!(
        px_at(&vx, 20, 9, 10),
        px_at(&sw, 20, 9, 10),
        "parity at boundary"
    );
}

#[test]
fn lighting_matches_software() {
    // F-291: alpha-heightmap diffuse lighting, pixel parity
    // at interior/boundary samples vs the software mirror.
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let cmds = vec![
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: Some(Lighting {
                specular: false,
                surface_scale: 1.0,
                constant: 1.0,
                exponent: 1.0,
                kernel_unit_length: 1.0,
                color: white,
                light: bitras_core::scene::LightSource::Distant {
                    azimuth: 45.0,
                    elevation: 60.0,
                },
            }),
            mask_style: bitras_core::scene::MaskStyle::Normal,
            rect: None,
        },
        fill_rect_cmd(Rect::new(0.0, 0.0, 10.0, 20.0), white),
        RenderCommand::PopLayer,
    ];
    let (vx, sw) = render_both(&cmds, 20, 20);
    for &(x, y) in &[(5usize, 10usize), (9, 10), (2, 2)] {
        assert_eq!(
            px_at(&vx, 20, x, y),
            px_at(&sw, 20, x, y),
            "lighting parity at ({x},{y}): vello {:?} vs software {:?}",
            px_at(&vx, 20, x, y),
            px_at(&sw, 20, x, y)
        );
    }
    assert_eq!(
        px_at(&vx, 20, 15, 10)[3],
        0,
        "transparent side stays transparent"
    );
}

fn turb_layer_cmds(
    turbulence: Option<Turbulence>,
    displacement: Option<Displacement>,
) -> Vec<RenderCommand> {
    vec![
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence,
            displacement,
            lighting: None,
            mask_style: bitras_core::scene::MaskStyle::Normal,
            rect: None,
        },
        fill_rect_cmd(
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ]
}

#[test]
fn turbulence_matches_software() {
    // F-292: feTurbulence replaces the surface with the
    // noise field -- bit-exact vs the software mirror.
    let turb = Turbulence {
        base_frequency: (0.05, 0.08),
        octaves: 3,
        seed: 7,
        turb_type: TurbType::FractalNoise,
    };
    let cmds = turb_layer_cmds(Some(turb), None);
    let (vx, sw) = render_both(&cmds, 20, 20);
    assert_eq!(vx, sw, "turbulence field parity (whole frame)");
}

#[test]
fn turbulence_displacement_matches_software() {
    // F-292: displacement driven by a turbulence map samples
    // the same noise field as software (interior samples).
    let turb = Turbulence {
        base_frequency: (0.1, 0.1),
        octaves: 2,
        seed: 3,
        turb_type: TurbType::Turbulence,
    };
    let cmds = turb_layer_cmds(
        None,
        Some(Displacement {
            scale: 4.0,
            x_channel: 0,
            y_channel: 1,
            map: Some(DisplacementMap::Turbulence(turb)),
        }),
    );
    let (vx, sw) = render_both(&cmds, 20, 20);
    for &(x, y) in &[(10usize, 10usize), (5, 5), (15, 8)] {
        assert_eq!(
            px_at(&vx, 20, x, y),
            px_at(&sw, 20, x, y),
            "turb-displacement parity at ({x},{y})"
        );
    }
}

#[test]
fn dithered_gradient_renders_native_plain() {
    // F-293: vello quantizes internally; Bayer requantize of
    // u8 bytes is the identity, so a dithered gradient
    // renders native and pixel-identical to the plain ramp
    // (deviation vs dithering backends <= 1 LSB).
    let grad = |dither: bool| {
        let mut g = rb_gradient(
            InterpSpace::Srgb,
            GradientSpread::Pad,
            (0.0, 5.0),
            (40.0, 5.0),
        );
        if let Gradient::Linear(lg) = &mut g {
            lg.dither = dither;
        }
        g
    };
    let render = |dither: bool| {
        let cmds = [RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 40.0, 10.0),
            gradient: grad(dither),
            border_radius: [0.0; 4],
        }];
        let mut b = VelloCpuBackend::new(40, 10).expect("backend");
        b.begin_frame();
        b.execute(&cmds);
        b.end_frame();
        assert!(!b.last_frame_fell_back(), "dithered gradient stays native");
        b.pixels().2
    };
    assert_eq!(
        render(true),
        render(false),
        "dither is identity on u8 raster"
    );
}

#[test]
fn surface_under_clip_is_clipped() {
    // F-294: content drawn into a surface under an active
    // clip is masked by that clip (software clip-mask parity).
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let cmds = [
        RenderCommand::SetClipPath {
            path: Path2D {
                commands: rect_path_cmds(0.0, 0.0, 10.0, 20.0),
            },
            rule: ClipRule::NonZero,
            op: ClipCombine::Intersect,
        },
        RenderCommand::PushSurface { slot: 3 },
        fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 20.0), red),
        RenderCommand::PopSurface,
        RenderCommand::ResetClipPath,
        RenderCommand::DrawSurface { slot: 3 },
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "clipped surface stays native"
    );
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(5, 10), [255, 0, 0, 255], "inside clip paints");
    assert_eq!(at(15, 10), [0, 0, 0, 0], "outside clip masked out");
}

#[test]
fn surface_under_nested_clips_intersects() {
    // F-294: two nested clips intersect for surface coverage.
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let clip = |x0: f32, x1: f32| RenderCommand::SetClipPath {
        path: Path2D {
            commands: rect_path_cmds(x0, 0.0, x1, 20.0),
        },
        rule: ClipRule::NonZero,
        op: ClipCombine::Intersect,
    };
    let cmds = [
        clip(0.0, 15.0),
        clip(5.0, 20.0),
        RenderCommand::PushSurface { slot: 4 },
        fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 20.0), red),
        RenderCommand::PopSurface,
        RenderCommand::ResetClipPath,
        RenderCommand::DrawSurface { slot: 4 },
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back());
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 20 + x) * 4 + 3];
    assert!(
        alpha(10, 10) > 200,
        "intersection paints, got {}",
        alpha(10, 10)
    );
    assert_eq!(alpha(2, 10), 0, "left of second clip empty");
    assert_eq!(alpha(17, 10), 0, "right of first clip empty");
}

#[test]
fn inverse_nonzero_fill_uses_vello_path() {
    // F-295: InverseNonZero fill of the 10x10 square paints
    // everywhere except inside it (captured NZ coverage).
    let cmds = [RenderCommand::FillPath {
        path: Path2D {
            commands: rect_path_cmds(0.0, 0.0, 10.0, 10.0),
        },
        color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        rule: ClipRule::InverseNonZero,
    }];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "inverse-NZ fill stays native"
    );
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 20 + x) * 4 + 3];
    assert_eq!(alpha(5, 5), 0, "inside stays empty");
    assert!(alpha(15, 15) > 200, "outside paints, got {}", alpha(15, 15));
    assert!(alpha(15, 5) > 200, "beside paints, got {}", alpha(15, 5));
}

fn arith_layer_cmds(k2: f32, offset: [f32; 2]) -> Vec<RenderCommand> {
    vec![
        // Backdrop: full blue.
        fill_rect_cmd(
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend: BlendMode::Arithmetic {
                k1: 0.0,
                k2,
                k3: 1.0,
                k4: 0.0,
            },
            blur: 0.0,
            offset,
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: bitras_core::scene::MaskStyle::Normal,
            rect: None,
        },
        fill_rect_cmd(
            Rect::new(0.0, 0.0, 10.0, 20.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ]
}

#[test]
fn arithmetic_additive_blend() {
    // F-296: k1=0,k2=1,k3=1,k4=0 -> src+dst (clamped): red
    // element over blue backdrop = magenta on the left,
    // untouched blue on the right.
    let cmds = arith_layer_cmds(1.0, [0.0, 0.0]);
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "arithmetic layer stays native"
    );
    let (_, _, px) = backend.pixels();
    assert_eq!(
        px_at(&px, 20, 5, 10),
        [255, 0, 255, 255],
        "additive magenta"
    );
    assert_eq!(
        px_at(&px, 20, 15, 10),
        [0, 0, 255, 255],
        "backdrop untouched right"
    );
}

#[test]
fn arithmetic_half_strength_and_offset() {
    // F-296: k2=0.5 halves the source term; offset [5,0]
    // shifts the element's effect right by 5px.
    let cmds = arith_layer_cmds(0.5, [5.0, 0.0]);
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back());
    let (_, _, px) = backend.pixels();
    let l = px_at(&px, 20, 7, 10);
    assert!(
        (126..=129).contains(&l[0]) && l[2] == 255,
        "half red over blue at shifted position, got {l:?}"
    );
    assert_eq!(
        px_at(&px, 20, 2, 10),
        [0, 0, 255, 255],
        "before shift untouched"
    );
    assert_eq!(
        px_at(&px, 20, 17, 10),
        [0, 0, 255, 255],
        "past shifted element untouched"
    );
}

#[test]
fn nested_same_slot_surface() {
    // F-297: PushSurface on an already-active slot nests on
    // a temp context; inner PopSurface blits back into the
    // outer surface without disturbing it.
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let green = Color::rgba(0.0, 1.0, 0.0, 1.0);
    let cmds = [
        RenderCommand::PushSurface { slot: 3 },
        fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 20.0), red),
        RenderCommand::PushSurface { slot: 3 },
        fill_rect_cmd(Rect::new(0.0, 0.0, 10.0, 20.0), green),
        RenderCommand::PopSurface,
        RenderCommand::DrawSurface { slot: 3 },
        RenderCommand::PopSurface,
        RenderCommand::DrawSurface { slot: 3 },
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "nested same-slot stays native"
    );
    let (_, _, px) = backend.pixels();
    assert_eq!(
        px_at(&px, 20, 5, 10),
        [0, 255, 0, 255],
        "inner green wins left"
    );
    assert_eq!(
        px_at(&px, 20, 15, 10),
        [255, 0, 0, 255],
        "outer red survives right"
    );
}

#[test]
fn backdrop_filter_blurs_region() {
    // F-298: backdrop blur mixes the red/blue boundary
    // inside the filtered rect; outside stays pure.
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
    let cmds = [
        fill_rect_cmd(Rect::new(0.0, 0.0, 10.0, 20.0), red),
        fill_rect_cmd(Rect::new(10.0, 0.0, 10.0, 20.0), blue),
        RenderCommand::BackdropFilter {
            rect: Rect::new(5.0, 5.0, 10.0, 10.0),
            blur_radius: 8.0,
            border_radius: [0.0; 4],
        },
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "backdrop filter stays native"
    );
    let (_, _, px) = backend.pixels();
    let mid = px_at(&px, 20, 10, 10);
    assert!(
        mid[0] > 40 && mid[2] > 40,
        "boundary blurred mix (red+blue), got {mid:?}"
    );
    assert_eq!(
        px_at(&px, 20, 0, 0),
        [255, 0, 0, 255],
        "outside region untouched"
    );
    assert_eq!(
        px_at(&px, 20, 19, 19),
        [0, 0, 255, 255],
        "far corner untouched"
    );
}

#[test]
fn glass_tint_over_blurred_backdrop() {
    // F-298: gray backdrop + red-tint glass panel: inside
    // reddens, outside stays gray.
    let gray = Color::rgba(0.5, 0.5, 0.5, 1.0);
    let cmds = [
        fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 20.0), gray),
        RenderCommand::DrawGlass {
            rect: Rect::new(5.0, 5.0, 10.0, 10.0),
            blur_radius: 0.0,
            tint: Color::rgba(1.0, 0.0, 0.0, 0.5),
            border_radius: [0.0; 4],
        },
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "glass stays native");
    let (_, _, px) = backend.pixels();
    let inside = px_at(&px, 20, 10, 10);
    assert!(
        inside[0] > inside[1] + 40 && inside[3] == 255,
        "tinted reddish inside, got {inside:?}"
    );
    let outside = px_at(&px, 20, 1, 1);
    assert!(
        (outside[0] as i32 - outside[1] as i32).abs() <= 2,
        "outside stays neutral gray, got {outside:?}"
    );
}

#[test]
fn color_emoji_renders_native_and_matches_software() {
    // F-299: COLR bitmap glyphs render natively (no whole-
    // frame fallback) and pixel-match the software blit,
    // since both rasterize via the same swash color image.
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextNode, VerticalAlign};
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 10.0, 48.0, 48.0),
        text: "\u{1F600}".into(),
        font: FontDescriptor {
            family: "Noto Color Emoji".into(),
            ..Default::default()
        },
        font_size: 32.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: Default::default(),
        ..TextNode::default()
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VelloCpuBackend::new(80, 60).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "color glyphs now render on the vello path (F-299)"
    );
    let (_, _, vx) = backend.pixels();
    let painted = vx.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
    assert!(painted > 200, "emoji painted, got {painted}");
    let colored = vx
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 150 && p[1] > 100 && p[2] < 120)
        .count();
    assert!(colored > 50, "yellow face pixels present, got {colored}");

    let mut sw = bitras_software::SoftwareBackend::new(80, 60).expect("backend");
    use bitras_core::backend::RenderBackend as _;
    sw.begin_frame();
    sw.execute(&cmds);
    sw.end_frame();
    let sw_px = sw.pixels().2.to_vec();
    // Placement matches exactly (identical painted bbox);
    // fully-opaque texels match byte-for-byte. Remaining
    // diffs are semi-transparent edge texels: the software
    // blit treats straight COLR bytes as premultiplied
    // (rgb leaks at low alpha), while vello premultiplies
    // correctly -- accepted cross-backend variance.
    let bbox = |px: &[u8]| {
        let mut b = (usize::MAX, usize::MAX, 0usize, 0usize);
        for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
            if p[3] > 0 {
                let (x, y) = (i % 80, i / 80);
                b.0 = b.0.min(x);
                b.1 = b.1.min(y);
                b.2 = b.2.max(x);
                b.3 = b.3.max(y);
            }
        }
        b
    };
    assert_eq!(bbox(&vx), bbox(&sw_px), "painted bbox matches");
    let mut opaque_diff = 0usize;
    let mut edge_diff = 0usize;
    for (a, b) in vx
        .as_chunks::<4>()
        .0
        .iter()
        .zip(sw_px.as_chunks::<4>().0.iter())
    {
        if a != b {
            if a[3] == 255 && b[3] == 255 {
                opaque_diff += 1;
            } else {
                edge_diff += 1;
            }
        }
    }
    assert_eq!(opaque_diff, 0, "opaque texels byte-identical");
    assert!(
        edge_diff < painted,
        "only edge texels differ, got {edge_diff}"
    );
}

#[test]
fn pattern_fill_text_renders_native() {
    // F-300: per-glyph pattern tint sampled at glyph bitmap
    // centers -- different glyphs land in different pattern
    // tiles and take different flat tints, natively.
    use bitras_core::command::PatternTextFill;
    use bitras_core::scene::{ImageRepeat, TextAlign, VerticalAlign};
    // 16x16 pattern: left half red, right half blue.
    let mut px = Vec::new();
    for y in 0..16 {
        for x in 0..16 {
            let _ = y;
            if x < 8 {
                px.extend_from_slice(&[255, 0, 0, 255]);
            } else {
                px.extend_from_slice(&[0, 0, 255, 255]);
            }
        }
    }
    let id = bitras_core::image_store::register_image(16, 16, px).expect("pattern image");
    let cmds = [RenderCommand::DrawTextRun {
        text: "HHHH".into(),
        rect: Rect::new(0.0, 0.0, 120.0, 40.0),
        font: Default::default(),
        font_size: 32.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: Default::default(),
        line_height: None,
        wrapping: Default::default(),
        letter_spacing: 0.0,
        ellipsize: Default::default(),
        spans: vec![],
        fill_gradient: None,
        sdf: false,
        hinting: Default::default(),
        pattern_fill: Some(PatternTextFill {
            handle: bitras_core::resources::handle::ImageHandle(id),
            repeat: ImageRepeat::Repeat,
            tile_scale: 1.0,
            transform: None,
        }),
    }];
    let mut backend = VelloCpuBackend::new(120, 40).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "pattern-filled text stays native (F-300)"
    );
    let (_, _, px) = backend.pixels();
    let reds = px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 150 && p[2] < 100 && p[3] > 200)
        .count();
    let blues = px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[2] > 150 && p[0] < 100 && p[3] > 200)
        .count();
    assert!(reds > 50, "red-tinted glyphs present, got {reds}");
    assert!(blues > 50, "blue-tinted glyphs present, got {blues}");
    bitras_core::image_store::unregister_image(id);
}

#[test]
fn sdf_text_renders_native_matches_software() {
    // F-301: SDF runs render as tinted distance-field
    // bitmaps, pixel-matching the software SDF blit.
    use bitras_core::scene::{TextAlign, VerticalAlign};
    let cmds = [RenderCommand::DrawTextRun {
        text: "H".into(),
        rect: Rect::new(5.0, 5.0, 60.0, 40.0),
        font: Default::default(),
        font_size: 32.0,
        color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: Default::default(),
        line_height: None,
        wrapping: Default::default(),
        letter_spacing: 0.0,
        ellipsize: Default::default(),
        spans: vec![],
        fill_gradient: None,
        sdf: true,
        hinting: Default::default(),
        pattern_fill: None,
    }];
    let (vx, sw) = render_both(&cmds, 80, 50);
    let painted = vx.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
    assert!(painted > 100, "SDF glyph painted, got {painted}");
    let mut opaque_diff = 0usize;
    let mut max_delta = 0i32;
    for (a, b) in vx
        .as_chunks::<4>()
        .0
        .iter()
        .zip(sw.as_chunks::<4>().0.iter())
    {
        if a != b {
            if a[3] == 255 {
                opaque_diff += 1;
            }
            for c in 0..4 {
                max_delta = max_delta.max((a[c] as i32 - b[c] as i32).abs());
            }
        }
    }
    assert_eq!(opaque_diff, 0, "opaque SDF texels byte-identical");
    assert!(max_delta <= 2, "edge variance <= 2 LSB, got {max_delta}");
}

#[test]
fn masked_blur_solid_style_plateaus_alpha() {
    // F-303: masked layer with blur + Solid mask style:
    // interior alpha plateaus to opaque despite blur, the
    // blurred halo outside stays semi-transparent, and the
    // mask's right half stays clear.
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let mut cmds = vec![RenderCommand::PushLayer {
        opacity: 1.0,
        blend: BlendMode::SourceOver,
        blur: 4.0,
        offset: [0.0, 0.0],
        morphology: None,
        convolve: None,
        turbulence: None,
        displacement: None,
        lighting: None,
        mask_style: MaskStyle::Solid,
        rect: None,
    }];
    cmds.push(fill_rect_cmd(
        Rect::new(5.0, 5.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    ));
    cmds.push(RenderCommand::PushMask { alpha: false });
    cmds.push(fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 20.0), white));
    cmds.push(RenderCommand::PopMask);
    cmds.push(RenderCommand::PopLayer);
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "masked blur+style captures"
    );
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| px_at(&px, 20, x, y);
    assert_eq!(at(10, 10), [255, 0, 0, 255], "interior plateaued opaque");
    let halo = at(4, 10); // 1px outside the element (Kawase offset 1 at r=4)
    assert!(
        halo[3] > 0 && halo[3] < 255,
        "blur halo semi-transparent outside, got {halo:?}"
    );
}

#[test]
fn plain_mask_style_layer_falls_back() {
    // F-303: a plain (uncaptured) layer with a mask style
    // must fall back, never silently drop the style.
    let cmds = [
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 2.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: MaskStyle::Inner,
            rect: None,
        },
        fill_rect_cmd(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        backend.last_frame_fell_back(),
        "plain mask-style layer falls back whole"
    );
}

fn plain_layer_cmd() -> RenderCommand {
    RenderCommand::PushLayer {
        opacity: 1.0,
        blend: BlendMode::SourceOver,
        blur: 0.0,
        offset: [0.0, 0.0],
        morphology: None,
        convolve: None,
        turbulence: None,
        displacement: None,
        lighting: None,
        mask_style: MaskStyle::Normal,
        rect: None,
    }
}

#[test]
fn nested_masked_layers_capture() {
    // F-305: a masked layer inside a masked layer -- inner
    // mask keeps the top half, outer mask keeps the left
    // half; only the top-left quadrant survives.
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let cmds = [
        plain_layer_cmd(),
        plain_layer_cmd(),
        fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 20.0), red),
        RenderCommand::PushMask { alpha: false },
        fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 10.0), white),
        RenderCommand::PopMask,
        RenderCommand::PopLayer,
        RenderCommand::PushMask { alpha: false },
        fill_rect_cmd(Rect::new(0.0, 0.0, 10.0, 20.0), white),
        RenderCommand::PopMask,
        RenderCommand::PopLayer,
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "nested masks stay native");
    let (_, _, px) = backend.pixels();
    assert_eq!(
        px_at(&px, 20, 5, 5),
        [255, 0, 0, 255],
        "top-left survives both masks"
    );
    assert_eq!(px_at(&px, 20, 15, 5), [0, 0, 0, 0], "outer mask cuts right");
    assert_eq!(
        px_at(&px, 20, 5, 15),
        [0, 0, 0, 0],
        "inner mask cuts bottom"
    );
}

#[test]
fn nested_inverse_clips_capture() {
    // F-305: two stacked outside-coverage clips intersect:
    // red survives only outside both squares.
    let inv_clip = |x0: f32, y0: f32, x1: f32, y1: f32| RenderCommand::SetClipPath {
        path: Path2D {
            commands: rect_path_cmds(x0, y0, x1, y1),
        },
        rule: ClipRule::InverseEvenOdd,
        op: ClipCombine::Intersect,
    };
    let cmds = [
        inv_clip(0.0, 0.0, 10.0, 10.0),
        inv_clip(10.0, 10.0, 20.0, 20.0),
        fill_rect_cmd(
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::ResetClipPath,
        RenderCommand::ResetClipPath,
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "nested inverse clips stay native"
    );
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| px_at(&px, 20, x, y);
    assert_eq!(
        at(15, 5),
        [255, 0, 0, 255],
        "outside both (top-right) paints"
    );
    assert_eq!(
        at(5, 15),
        [255, 0, 0, 255],
        "outside both (bottom-left) paints"
    );
    assert_eq!(at(5, 5), [0, 0, 0, 0], "inside first square cut");
    assert_eq!(at(15, 15), [0, 0, 0, 0], "inside second square cut");
}

#[test]
fn repeated_plain_clip_set_reset_balances_layers() {
    // WP-19 review regression: ResetClipPath must clear clip_depth, not
    // only pop the layers. A second SetClipPath/ResetClipPath pair in
    // the same execute previously popped one extra layer.
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let green = Color::rgba(0.0, 1.0, 0.0, 1.0);
    let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
    let plain_clip = |x0: f32, x1: f32| RenderCommand::SetClipPath {
        path: Path2D {
            commands: rect_path_cmds(x0, 0.0, x1, 20.0),
        },
        rule: ClipRule::NonZero,
        op: ClipCombine::Intersect,
    };
    let cmds = [
        plain_clip(0.0, 10.0),
        fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 20.0), red),
        RenderCommand::ResetClipPath,
        plain_clip(10.0, 20.0),
        fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 20.0), green),
        RenderCommand::ResetClipPath,
        fill_rect_cmd(Rect::new(0.0, 0.0, 5.0, 5.0), blue),
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "sequential plain clips stay native"
    );
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| px_at(&px, 20, x, y);
    assert_eq!(at(2, 2), [0, 0, 255, 255], "clip reset before final fill");
    assert_eq!(at(5, 10), [255, 0, 0, 255], "first clip painted left half");
    assert_eq!(
        at(15, 10),
        [0, 255, 0, 255],
        "second clip painted right half"
    );
    assert_eq!(
        at(5, 15),
        [255, 0, 0, 255],
        "first clip stayed inside its half"
    );
}

#[test]
fn masked_layer_inside_surface() {
    // F-305: captures work inside surface contexts (parked
    // contexts stack through surface swaps).
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let cmds = [
        RenderCommand::PushSurface { slot: 3 },
        plain_layer_cmd(),
        fill_rect_cmd(Rect::new(0.0, 0.0, 20.0, 20.0), red),
        RenderCommand::PushMask { alpha: false },
        fill_rect_cmd(Rect::new(0.0, 0.0, 10.0, 20.0), white),
        RenderCommand::PopMask,
        RenderCommand::PopLayer,
        RenderCommand::PopSurface,
        RenderCommand::DrawSurface { slot: 3 },
    ];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "masked layer in surface stays native"
    );
    let (_, _, px) = backend.pixels();
    assert_eq!(
        px_at(&px, 20, 5, 10),
        [255, 0, 0, 255],
        "masked-in half paints"
    );
    assert_eq!(
        px_at(&px, 20, 15, 10),
        [0, 0, 0, 0],
        "masked-out half clear"
    );
}

#[test]
fn oversized_and_zero_surfaces_rejected() {
    assert!(VelloCpuBackend::new(0, 10).is_none());
    assert!(VelloCpuBackend::new(10, 0).is_none());
    assert!(VelloCpuBackend::new(70_000, 10).is_none());
}

/// WP-05b: the software fallback is created lazily on the first
/// fallback frame, not at construction.
#[test]
fn fallback_is_lazy_until_first_fallback_frame() {
    use bitras_core::backend::RenderBackend as _;
    let mut backend = VelloCpuBackend::new(32, 32).expect("backend");
    assert!(
        backend.fallback.is_none(),
        "no software surface allocated before any fallback frame"
    );
    // A plain mask-style layer cannot record natively and forces
    // the whole-frame fallback (same trigger as
    // `plain_mask_style_layer_falls_back`).
    let cmds = [
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend: bitras_core::scene::BlendMode::SourceOver,
            blur: 2.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: bitras_core::scene::MaskStyle::Inner,
            rect: None,
        },
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(backend.last_frame_fell_back());
    assert!(
        backend.fallback.is_some(),
        "fallback backend created on first fallback frame"
    );
    let (_, _, px) = backend.pixels();
    assert!(
        px.iter().take(4).any(|&b| b > 0),
        "fallback frame must paint something"
    );
}
