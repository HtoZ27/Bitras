//! Tests extracted from the parent module file (WP-19
//! pure move, no behavior change).

use super::*;
use bitras_core::color::{GradientStop, LinearGradient};
use bitras_core::scene::{Material, Node, RectNode, Scene};

fn rect_scene() -> Vec<RenderCommand> {
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(10.0, 10.0, 100.0, 60.0),
        border_radius: [8.0; 4],
        border_width: 2.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        material: Material::Solid,
        fill: bitras_core::scene::Fill::Color(Color::rgba(0.8, 0.2, 0.2, 1.0)),
        shadow: None,
    }));
    bitras_core::render_graph::build(&scene)
}

#[test]
fn simple_rect_uses_vello_path_and_paints() {
    let mut backend = VelloCpuBackend::new(200, 120).expect("backend");
    backend.begin_frame();
    backend.execute(&rect_scene());
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "simple scene must use vello"
    );
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (200, 120));
    let painted = px.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
    assert!(painted > 5_000, "expected painted rect area, got {painted}");
}

#[test]
fn gradient_scene_uses_vello_path() {
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 120.0, 80.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: bitras_core::scene::Fill::Gradient(Gradient::Linear(LinearGradient {
            start: (0.0, 0.0),
            end: (120.0, 0.0),
            spread: GradientSpread::Pad,
            interp: InterpSpace::Srgb,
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
        })),
        shadow: None,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VelloCpuBackend::new(200, 120).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back());
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| px[(y * 200 + x) * 4];
    assert!(at(5, 40) > 200, "left edge should be red-dominant");
    assert!(at(114, 40) < 80, "right edge should be blue-dominant");
}

#[test]
fn text_scene_uses_vello_path_and_paints() {
    use bitras_core::scene::{TextAlign, TextNode, VerticalAlign};
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 10.0, 200.0, 40.0),
        text: "hello".into(),
        font: Default::default(),
        font_size: 20.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: Default::default(),
        ..TextNode::default()
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VelloCpuBackend::new(300, 80).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "mono text now renders on the vello path (F-277)"
    );
    let (_, _, px) = backend.pixels();
    let painted = px.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
    assert!(
        painted > 100,
        "vello path must render the text, got {painted}"
    );
}

#[test]
fn text_outline_cache_reuses_outlines_across_frames() {
    use bitras_core::scene::{TextAlign, TextNode, VerticalAlign};
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 10.0, 200.0, 40.0),
        text: "hello".into(),
        font: Default::default(),
        font_size: 20.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: Default::default(),
        ..TextNode::default()
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VelloCpuBackend::new(300, 80).expect("backend");

    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "mono text must stay on the vello path"
    );
    let first = backend.pixels();
    let entries = backend.glyph_outline_cache.len();
    let bytes = backend.glyph_outline_cache.bytes();
    let misses = backend.glyph_outline_cache.misses();
    let hits = backend.glyph_outline_cache.hits();
    let placed = hits + misses;
    assert!(entries > 0, "first frame must populate the outline cache");
    assert!(bytes > 0, "outline cache must account for entry bytes");
    assert!(misses > 0, "first frame must build glyph outlines");
    assert!(hits > 0, "repeated glyphs in the run must hit the cache");

    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back());
    let second = backend.pixels();
    assert_eq!(first, second, "cached outlines must render identically");
    assert_eq!(
        backend.glyph_outline_cache.misses(),
        misses,
        "second frame must not rebuild any outline"
    );
    assert_eq!(
        backend.glyph_outline_cache.hits() - hits,
        placed,
        "second frame must hit the cache for every placed glyph"
    );
    assert_eq!(backend.glyph_outline_cache.len(), entries);
}

#[test]
fn vello_path_encodes_frame_png() {
    let mut backend = VelloCpuBackend::new(200, 120).expect("backend");
    backend.begin_frame();
    backend.execute(&rect_scene());
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "scene must use vello");
    let png = backend.encode_frame_png().expect("vello path must encode");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
    assert_eq!((w, h), (200, 120), "IHDR dimensions");
}

fn image_cmd(id: u64, rect: Rect, rotation: f32, opacity: f32) -> RenderCommand {
    RenderCommand::DrawImage {
        rect,
        handle: bitras_core::resources::handle::ImageHandle(id),
        opacity,
        rotation,
        filter: ImageFilter::Nearest,
        uv_rect: [0.0, 0.0, 1.0, 1.0],
    }
}

#[test]
fn image_scene_uses_vello_path_and_paints() {
    let id = bitras_core::image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let cmds = [image_cmd(id, Rect::new(0.0, 0.0, 4.0, 2.0), 0.0, 1.0)];
    let mut backend = VelloCpuBackend::new(4, 2).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "image now renders on the vello path (F-278)"
    );
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 4 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(0, 0), [255, 0, 0, 255], "left texel");
    assert_eq!(at(2, 0), [0, 255, 0, 255], "right texel");
    bitras_core::image_store::unregister_image(id);
}

#[test]
fn rotated_image_matches_software_direction() {
    // 2x1 red|green, dest 20x10 at (10,10), rotated 90 degrees:
    // red ends up on top (clockwise in y-down) on both backends.
    let id = bitras_core::image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let cmds = [image_cmd(
        id,
        Rect::new(10.0, 10.0, 20.0, 10.0),
        std::f32::consts::FRAC_PI_2,
        1.0,
    )];

    let render = |vello: bool| {
        if vello {
            let mut b = VelloCpuBackend::new(40, 30).expect("backend");
            b.begin_frame();
            b.execute(&cmds);
            b.end_frame();
            assert!(!b.last_frame_fell_back(), "rotated image stays native");
            b.pixels().2
        } else {
            let mut b = bitras_software::SoftwareBackend::new(40, 30).expect("backend");
            bitras_core::backend::RenderBackend::begin_frame(&mut b);
            bitras_core::backend::RenderBackend::execute(&mut b, &cmds);
            bitras_core::backend::RenderBackend::end_frame(&mut b);
            b.pixels().2.to_vec()
        }
    };
    let vx = render(true);
    let sw = render(false);
    let at = |px: &[u8], x: usize, y: usize| {
        let i = (y * 40 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    for (label, px) in [("vello", &vx), ("software", &sw)] {
        assert_eq!(at(px, 20, 8), [255, 0, 0, 255], "{label}: top is red");
        assert_eq!(at(px, 20, 22), [0, 255, 0, 255], "{label}: bottom is green");
    }
    bitras_core::image_store::unregister_image(id);
}

#[test]
fn missing_image_skips_but_stays_native() {
    // Unknown handle: software drops the draw; vello must do
    // the same without falling the whole frame back.
    let cmds = [image_cmd(
        0xdead_beef,
        Rect::new(0.0, 0.0, 4.0, 2.0),
        0.0,
        1.0,
    )];
    let mut backend = VelloCpuBackend::new(4, 2).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "a dropped image stays native"
    );
    let (_, _, px) = backend.pixels();
    assert!(
        px.as_chunks::<4>().0.iter().all(|p| p[3] == 0),
        "nothing painted for a missing image"
    );
}

#[test]
fn image_opacity_scales_alpha() {
    let id = bitras_core::image_store::register_image(1, 1, vec![255, 0, 0, 255])
        .expect("valid test image");
    let cmds = [image_cmd(id, Rect::new(0.0, 0.0, 2.0, 2.0), 0.0, 0.5)];
    let mut backend = VelloCpuBackend::new(2, 2).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back());
    let (_, _, px) = backend.pixels();
    let p = &px[0..4];
    assert!(
        (127..=129).contains(&p[3]),
        "half opacity alpha, got {}",
        p[3]
    );
    bitras_core::image_store::unregister_image(id);
}

fn line_stroke_cmd(stroke: bitras_core::scene::PathStroke) -> RenderCommand {
    RenderCommand::StrokePath {
        path: Path2D {
            commands: vec![
                PathCommand::MoveTo(0.0, 10.0),
                PathCommand::LineTo(40.0, 10.0),
            ],
        },
        stroke,
    }
}

fn base_stroke() -> bitras_core::scene::PathStroke {
    bitras_core::scene::PathStroke {
        color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        width: 4.0,
        cap_start: StrokeCap::Butt,
        cap_end: StrokeCap::Butt,
        join: StrokeJoin::Bevel,
        miter_limit: 4.0,
        dash: None,
        non_scaling_stroke: false,
        gradient: None,
    }
}

#[test]
fn dashed_stroke_uses_vello_path() {
    let mut stroke = base_stroke();
    stroke.dash = DashPattern::new(&[6.0, 4.0], 0.0);
    let cmds = [line_stroke_cmd(stroke)];
    let mut backend = VelloCpuBackend::new(40, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "dashed stroke stays native (F-279)"
    );
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize| px[(10 * 40 + x) * 4 + 3];
    assert!(alpha(2) > 200, "on-segment paints, got {}", alpha(2));
    assert!(alpha(8) < 50, "off-segment gap, got {}", alpha(8));
    assert!(alpha(12) > 200, "next on-segment, got {}", alpha(12));
}

#[test]
fn gradient_stroke_uses_vello_path() {
    let mut stroke = base_stroke();
    stroke.gradient = Some(Gradient::Linear(LinearGradient {
        start: (0.0, 10.0),
        end: (40.0, 10.0),
        spread: GradientSpread::Pad,
        interp: InterpSpace::Srgb,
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
    }));
    let cmds = [line_stroke_cmd(stroke)];
    let mut backend = VelloCpuBackend::new(40, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "gradient stroke stays native (F-279)"
    );
    let (_, _, px) = backend.pixels();
    let at = |x: usize| {
        let i = (10 * 40 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert!(at(2)[0] > 200, "left end red, got {:?}", at(2));
    assert!(at(37)[2] > 200, "right end blue, got {:?}", at(37));
}

#[test]
fn blurred_layer_uses_vello_path() {
    let cmds = [
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 4.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: bitras_core::scene::MaskStyle::Normal,
            rect: None,
        },
        RenderCommand::FillRect {
            rect: Rect::new(10.0, 10.0, 20.0, 20.0),
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            border_radius: [0.0; 4],
        },
        RenderCommand::PopLayer,
    ];
    let mut backend = VelloCpuBackend::new(40, 40).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "blur layer stays native (F-279)"
    );
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 40 + x) * 4 + 3];
    assert_eq!(alpha(20, 20), 255, "interior stays opaque");
    let edge = alpha(31, 20);
    assert!(edge > 0 && edge < 255, "edge softened by blur, got {edge}");
    assert_eq!(alpha(2, 2), 0, "far field untouched");
}

#[test]
fn filter_then_plain_frames_on_one_backend() {
    // F-279: the single-threaded context swap must round-trip:
    // a blur frame followed by a plain frame on the same
    // backend both stay native and paint correctly.
    let mut backend = VelloCpuBackend::new(40, 40).expect("backend");
    let blur_cmds = [
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 4.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: bitras_core::scene::MaskStyle::Normal,
            rect: None,
        },
        RenderCommand::FillRect {
            rect: Rect::new(10.0, 10.0, 20.0, 20.0),
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            border_radius: [0.0; 4],
        },
        RenderCommand::PopLayer,
    ];
    backend.begin_frame();
    backend.execute(&blur_cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "blur frame native");

    backend.begin_frame();
    backend.execute(&rect_scene());
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "plain frame after blur swaps back and stays native"
    );
    let (_, _, px) = backend.pixels();
    let painted = px.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
    assert!(
        painted > 700,
        "clipped rect painted on 40x40, got {painted}"
    );
}

fn offset_layer_cmds(offset: [f32; 2], opacity: f32) -> Vec<RenderCommand> {
    vec![
        RenderCommand::PushLayer {
            opacity,
            blend: BlendMode::SourceOver,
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
        RenderCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            border_radius: [0.0; 4],
        },
        RenderCommand::PopLayer,
    ]
}

#[test]
fn offset_layer_shifts_composite() {
    // F-280: feOffset-style layer offset lands the content
    // shifted by (+10, +5) while staying on the vello path.
    let cmds = offset_layer_cmds([10.0, 5.0], 1.0);
    let mut backend = VelloCpuBackend::new(30, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "offset layer stays native");
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 30 + x) * 4 + 3];
    assert_eq!(alpha(15, 10), 255, "shifted interior paints");
    assert_eq!(alpha(5, 5), 0, "unshifted origin stays empty");
    assert_eq!(alpha(25, 10), 0, "past shifted edge empty");
}

#[test]
fn plain_layer_after_offset_layer_unaffected() {
    // The transform restore at PopLayer must not leak the
    // offset into subsequent plain content.
    let mut cmds = offset_layer_cmds([10.0, 0.0], 1.0);
    cmds.push(RenderCommand::FillRect {
        rect: Rect::new(20.0, 0.0, 5.0, 5.0),
        color: Color::rgba(0.0, 1.0, 0.0, 1.0),
        border_radius: [0.0; 4],
    });
    let mut backend = VelloCpuBackend::new(30, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back());
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 30 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(22, 2), [0, 255, 0, 255], "plain rect unshifted");
    assert_eq!(at(15, 5), [255, 0, 0, 255], "offset layer content shifted");
}

#[test]
fn conic_quarter_circle_fill_uses_vello_path() {
    // F-281: quarter-disc (radius 10 about the origin) via a
    // single conic segment (w = cos(45deg)); the arc bulges
    // through (7.07, 7.07).
    let w = std::f32::consts::FRAC_PI_4.cos();
    let cmds = [RenderCommand::FillPath {
        path: Path2D {
            commands: vec![
                PathCommand::MoveTo(10.0, 0.0),
                PathCommand::ConicTo(10.0, 10.0, 0.0, 10.0, w),
                PathCommand::LineTo(0.0, 0.0),
                PathCommand::Close,
            ],
        },
        color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        rule: ClipRule::NonZero,
    }];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "conic path stays native (F-281)"
    );
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 20 + x) * 4 + 3];
    assert!(
        alpha(3, 3) > 200,
        "inside the disc paints, got {}",
        alpha(3, 3)
    );
    assert_eq!(alpha(9, 9), 0, "past the arc (dist ~13.4) stays empty");
    assert!(
        alpha(6, 4) > 200,
        "near-arc interior paints, got {}",
        alpha(6, 4)
    );
}

fn rect_path_cmds(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<PathCommand> {
    vec![
        PathCommand::MoveTo(x0, y0),
        PathCommand::LineTo(x1, y0),
        PathCommand::LineTo(x1, y1),
        PathCommand::LineTo(x0, y1),
        PathCommand::Close,
    ]
}

#[test]
fn evenodd_clip_donut_uses_vello_path() {
    // F-282: EvenOdd clip (outer 0..30, hole 10..20) must be
    // honored -- previously the rule was silently ignored and
    // the hole painted.
    let mut clip = rect_path_cmds(0.0, 0.0, 30.0, 30.0);
    clip.extend(rect_path_cmds(10.0, 10.0, 20.0, 20.0));
    let cmds = [
        RenderCommand::SetClipPath {
            path: Path2D { commands: clip },
            rule: ClipRule::EvenOdd,
            op: ClipCombine::Intersect,
        },
        RenderCommand::FillRect {
            rect: Rect::new(0.0, 0.0, 30.0, 30.0),
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            border_radius: [0.0; 4],
        },
        RenderCommand::ResetClipPath,
    ];
    let mut backend = VelloCpuBackend::new(30, 30).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "evenodd clip stays native");
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 30 + x) * 4 + 3];
    assert!(alpha(5, 15) > 200, "ring paints, got {}", alpha(5, 15));
    assert_eq!(alpha(15, 15), 0, "hole stays empty");
}

#[test]
fn inverse_clip_paths() {
    // F-282/F-290/F-295: Intersect+InverseEvenOdd and
    // Intersect+InverseNonZero both capture natively
    // (outside paints, inside empty).
    let clip_cmds = |rule: ClipRule| {
        [
            RenderCommand::SetClipPath {
                path: Path2D {
                    commands: rect_path_cmds(0.0, 0.0, 10.0, 10.0),
                },
                rule,
                op: ClipCombine::Intersect,
            },
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::ResetClipPath,
        ]
    };
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&clip_cmds(ClipRule::InverseEvenOdd));
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "inverse-evenodd clip captures natively (F-290)"
    );
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 20 + x) * 4 + 3];
    assert!(alpha(15, 15) > 200, "outside the clip path paints");
    assert_eq!(alpha(5, 5), 0, "inside the clip path empty");

    backend.begin_frame();
    backend.execute(&clip_cmds(ClipRule::InverseNonZero));
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "inverse-nonzero clip captures natively (F-295)"
    );
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 20 + x) * 4 + 3];
    assert!(alpha(15, 15) > 200, "outside-NZ paints");
    assert_eq!(alpha(5, 5), 0, "inside-NZ empty");
}

#[test]
fn difference_clip_combinations() {
    // F-290/F-295: Difference+EvenOdd and Difference+NonZero
    // = outside coverage (captured); Difference+
    // InverseEvenOdd reduces to the plain EvenOdd clip.
    let cmds = |rule: ClipRule, op: ClipCombine| {
        [
            RenderCommand::SetClipPath {
                path: Path2D {
                    commands: rect_path_cmds(0.0, 0.0, 10.0, 10.0),
                },
                rule,
                op,
            },
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::ResetClipPath,
        ]
    };
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");

    backend.begin_frame();
    backend.execute(&cmds(ClipRule::EvenOdd, ClipCombine::Difference));
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "difference-evenodd captures"
    );
    let (_, _, px) = backend.pixels();
    let alpha = |px: &[u8], x: usize, y: usize| px[(y * 20 + x) * 4 + 3];
    assert!(alpha(&px, 15, 15) > 200, "difference: outside paints");
    assert_eq!(alpha(&px, 5, 5), 0, "difference: inside empty");

    backend.begin_frame();
    backend.execute(&cmds(ClipRule::InverseEvenOdd, ClipCombine::Difference));
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "difference-inverse is plain clip"
    );
    let (_, _, px) = backend.pixels();
    assert!(alpha(&px, 5, 5) > 200, "plain clip: inside paints");
    assert_eq!(alpha(&px, 15, 15), 0, "plain clip: outside empty");

    backend.begin_frame();
    backend.execute(&cmds(ClipRule::NonZero, ClipCombine::Difference));
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "difference-nonzero captures natively (F-295)"
    );
    let (_, _, px) = backend.pixels();
    assert!(alpha(&px, 15, 15) > 200, "difference-NZ: outside paints");
    assert_eq!(alpha(&px, 5, 5), 0, "difference-NZ: inside empty");
}

#[test]
fn inverse_evenodd_fill_uses_vello_path() {
    // F-282: inverse-evenodd fill of the 10x10 square at the
    // origin paints everywhere except inside the square.
    let cmds = [RenderCommand::FillPath {
        path: Path2D {
            commands: rect_path_cmds(0.0, 0.0, 10.0, 10.0),
        },
        color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        rule: ClipRule::InverseEvenOdd,
    }];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "inverse-evenodd fill stays native"
    );
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 20 + x) * 4 + 3];
    assert_eq!(alpha(5, 5), 0, "inside the path stays empty");
    assert!(alpha(15, 15) > 200, "outside paints, got {}", alpha(15, 15));
    assert!(alpha(15, 5) > 200, "beside paints, got {}", alpha(15, 5));
}

#[test]
fn draw_shadow_rect_already_includes_offset() {
    // WP-01: the batcher applies `shadow.offset` to `rect` before
    // emitting `DrawShadow`; the backend must not add it again
    // (that painted shadows at twice the offset).
    let cmds = [RenderCommand::draw_shadow(
        Rect::new(10.0, 10.0, 20.0, 20.0),
        bitras_core::scene::Shadow {
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            blur_radius: 0.0,
            style: MaskStyle::Normal,
            offset: (30.0, 30.0),
        },
    )];
    let mut backend = VelloCpuBackend::new(80, 80).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "shadow stays native");
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 80 + x) * 4 + 3];
    assert_eq!(alpha(15, 15), 255, "shadow paints at the emitted rect");
    assert_eq!(alpha(45, 45), 0, "offset must not be applied twice");

    let mut sw = bitras_software::SoftwareBackend::new(80, 80).expect("backend");
    use bitras_core::backend::RenderBackend as _;
    sw.begin_frame();
    sw.execute(&cmds);
    sw.end_frame();
    let (_, _, sw_px) = sw.pixels();
    assert_eq!(px, sw_px, "vello shadow matches software exactly");
}

#[test]
fn resize_larger_paints_in_new_area_natively() {
    // WP-05a: `resize` must re-dimension the vello context
    // (`reset_with`), not merely reset it at the old size.
    let red = [RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 40.0, 40.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )];
    let mut backend = VelloCpuBackend::new(40, 40).expect("backend");
    backend.begin_frame();
    backend.execute(&red);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back());

    backend.resize(80, 80);
    let green = [RenderCommand::fill_rect(
        Rect::new(60.0, 60.0, 10.0, 10.0),
        Color::rgba(0.0, 1.0, 0.0, 1.0),
    )];
    backend.begin_frame();
    backend.execute(&green);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "resized frame stays native"
    );
    let (w, _, px) = backend.pixels();
    assert_eq!(w, 80);
    let i = (65 * 80 + 65) * 4;
    assert_eq!(px[i + 3], 255, "new area paints after enlargement");
    assert!(px[i + 1] > 200, "green channel painted, got {}", px[i + 1]);
}

fn rb_gradient(
    interp: InterpSpace,
    spread: GradientSpread,
    start: (f32, f32),
    end: (f32, f32),
) -> Gradient {
    Gradient::Linear(LinearGradient {
        start,
        end,
        spread,
        interp,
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
    })
}

#[test]
fn oklab_gradient_matches_software_midpoint() {
    // F-283: OKLab interpolation runs natively; the midpoint
    // must match the software backend's OKLab result.
    let grad = rb_gradient(
        InterpSpace::Oklab,
        GradientSpread::Pad,
        (0.0, 5.0),
        (40.0, 5.0),
    );
    let cmds = [RenderCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 40.0, 10.0),
        gradient: grad,
        border_radius: [0.0; 4],
    }];
    let mut backend = VelloCpuBackend::new(40, 10).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "oklab gradient stays native"
    );
    let (_, _, vx) = backend.pixels();

    let mut sw = bitras_software::SoftwareBackend::new(40, 10).expect("backend");
    use bitras_core::backend::RenderBackend as _;
    sw.begin_frame();
    sw.execute(&cmds);
    sw.end_frame();
    let (_, _, sw_px) = sw.pixels();

    let at = |px: &[u8]| {
        let i = (5 * 40 + 20) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    let (v, s) = (at(&vx), at(sw_px));
    for ch in 0..3 {
        assert!(
            (i32::from(v[ch]) - i32::from(s[ch])).abs() <= 3,
            "midpoint ch{ch}: vello {} vs software {}",
            v[ch],
            s[ch]
        );
    }
}

#[test]
fn decal_gradient_transparent_outside_domain() {
    // F-283: Decal spread -- transparent before/after the
    // ramp domain, opaque blend inside.
    let grad = rb_gradient(
        InterpSpace::Srgb,
        GradientSpread::Decal,
        (10.0, 5.0),
        (20.0, 5.0),
    );
    let cmds = [RenderCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 30.0, 10.0),
        gradient: grad,
        border_radius: [0.0; 4],
    }];
    let mut backend = VelloCpuBackend::new(30, 10).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "decal gradient stays native"
    );
    let (_, _, px) = backend.pixels();
    let at = |x: usize| {
        let i = (5 * 30 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(5)[3], 0, "before domain transparent, got {:?}", at(5));
    assert_eq!(at(25)[3], 0, "after domain transparent, got {:?}", at(25));
    let mid = at(15);
    assert!(
        mid[0] > 80 && mid[2] > 80 && mid[3] == 255,
        "midpoint blends, got {mid:?}"
    );
}

fn svg_cmd(svg: &str, rect: Rect) -> RenderCommand {
    use std::sync::Arc;
    RenderCommand::DrawSvg {
        rect,
        document: Arc::new(SvgDocument::parse(svg).expect("valid svg")),
        rotation: 0.0,
    }
}

#[test]
fn svg_scene_uses_vello_path_and_paints() {
    let cmds = [svg_cmd(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect x="2" y="2" width="8" height="8" fill="#ff0000"/><circle cx="15" cy="15" r="3" fill="#00ff00"/></svg>"##,
        Rect::new(0.0, 0.0, 20.0, 20.0),
    )];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "svg stays native (F-284)");
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(5, 5), [255, 0, 0, 255], "rect paints red");
    assert_eq!(at(15, 15), [0, 255, 0, 255], "circle paints green");
    assert_eq!(at(19, 2), [0, 0, 0, 0], "background empty");
}

#[cfg(feature = "svg-group-opacity")]
#[test]
fn svg_matches_software_pixels() {
    // Group transform + opacity + stroke: pixel parity with
    // the software painter at sampled points.
    let cmds = [svg_cmd(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><g transform="translate(2 2)" opacity="0.5"><rect x="0" y="0" width="8" height="8" fill="#ff0000"/><path d="M12 2 L18 8" stroke="#0000ff" stroke-width="2" fill="none"/></g></svg>"##,
        Rect::new(0.0, 0.0, 20.0, 20.0),
    )];
    let render = |vello: bool| {
        if vello {
            let mut b = VelloCpuBackend::new(20, 20).expect("backend");
            b.begin_frame();
            b.execute(&cmds);
            b.end_frame();
            assert!(!b.last_frame_fell_back(), "svg stays native");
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
    let at = |px: &[u8], x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    for (label, px) in [("vello", &vx), ("software", &sw)] {
        let r = at(px, 5, 5);
        // Premultiplied storage: half-alpha red is (127,0,0,127).
        assert!(
            (126..=129).contains(&r[0]),
            "{label}: group rect premultiplied red, got {r:?}"
        );
        assert!(
            (126..=129).contains(&r[3]),
            "{label}: group opacity 0.5 alpha, got {}",
            r[3]
        );
        let s = at(px, 17, 7);
        assert!(s[2] > 100, "{label}: stroke premultiplied blue, got {s:?}");
    }
}

#[test]
fn svg_viewbox_scaling_fits_rect() {
    // viewBox 0 0 10 10 into a 20x20 dest: user rect 0..5
    // covers device 0..10.
    let cmds = [svg_cmd(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect x="0" y="0" width="5" height="5" fill="#ff0000"/></svg>"##,
        Rect::new(0.0, 0.0, 20.0, 20.0),
    )];
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back());
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 20 + x) * 4 + 3];
    assert!(alpha(8, 8) > 200, "scaled interior paints");
    assert_eq!(alpha(12, 12), 0, "past scaled edge empty");
}

#[test]
fn non_scaling_stroke_flag_renders_native() {
    // F-285: the flag is batcher-consumed; at command level
    // width is used as-is (software parity), no fallback.
    let mut stroke = base_stroke();
    stroke.non_scaling_stroke = true;
    let cmds = [line_stroke_cmd(stroke)];
    let mut backend = VelloCpuBackend::new(40, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "non-scaling flag stays native"
    );
    let (_, _, px) = backend.pixels();
    let alpha = |x: usize, y: usize| px[(y * 40 + x) * 4 + 3];
    assert!(alpha(20, 10) > 200, "centerline paints");
    assert_eq!(alpha(20, 5), 0, "outside width-4 band empty");
}

fn fill_rect_cmd(rect: Rect, color: Color) -> RenderCommand {
    RenderCommand::FillRect {
        rect,
        color,
        border_radius: [0.0; 4],
    }
}

#[test]
fn surface_round_trip_and_reuse() {
    // F-286: surface content blits at identity, twice lacks
    // double-draw artifacts (replace semantics of pool), and
    // a reused slot in the next frame starts cleared.
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
    let green = Color::rgba(0.0, 1.0, 0.0, 1.0);
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");

    let frame1 = [
        fill_rect_cmd(Rect::new(0.0, 0.0, 5.0, 5.0), blue),
        RenderCommand::PushSurface { slot: 3 },
        fill_rect_cmd(Rect::new(10.0, 0.0, 10.0, 10.0), red),
        RenderCommand::PopSurface,
        RenderCommand::DrawSurface { slot: 3 },
        RenderCommand::DrawSurface { slot: 3 },
    ];
    backend.begin_frame();
    backend.execute(&frame1);
    backend.end_frame();
    assert!(
        !backend.last_frame_fell_back(),
        "surface frame stays native"
    );
    let (_, _, px) = backend.pixels();
    let at = |px: &[u8], x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(&px, 2, 2), [0, 0, 255, 255], "main content kept");
    assert_eq!(at(&px, 15, 5), [255, 0, 0, 255], "surface blitted");

    let frame2 = [
        RenderCommand::PushSurface { slot: 3 },
        fill_rect_cmd(Rect::new(0.0, 15.0, 5.0, 5.0), green),
        RenderCommand::PopSurface,
        RenderCommand::DrawSurface { slot: 3 },
    ];
    backend.begin_frame();
    backend.execute(&frame2);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "reused slot stays native");
    let (_, _, px2) = backend.pixels();
    assert_eq!(at(&px2, 2, 17), [0, 255, 0, 255], "new surface content");
    assert_eq!(at(&px2, 15, 5), [0, 0, 0, 0], "previous surface cleared");
}

fn masked_layer_cmds(blend: BlendMode, alpha_mode: bool, mask_color: Color) -> Vec<RenderCommand> {
    vec![
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: bitras_core::scene::MaskStyle::Normal,
            rect: None,
        },
        // Element: full red field.
        fill_rect_cmd(
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PushMask { alpha: alpha_mode },
        // Mask: left half white, right half black.
        fill_rect_cmd(Rect::new(0.0, 0.0, 10.0, 20.0), mask_color),
        RenderCommand::PopMask,
        RenderCommand::PopLayer,
    ]
}

#[test]
fn luminance_mask_multiplies_element() {
    // F-287: left half (mask luminance 1) keeps red, right
    // half (luminance 0) goes transparent.
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let cmds = masked_layer_cmds(BlendMode::SourceOver, false, white);
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "masked layer stays native");
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(5, 10), [255, 0, 0, 255], "masked-in half keeps element");
    assert_eq!(at(15, 10), [0, 0, 0, 0], "masked-out half transparent");
}

#[test]
fn alpha_mask_uses_alpha_channel() {
    // F-287: alpha-mode mask multiplies by mask alpha:
    // half-alpha white mask dims the element to ~50%.
    let half_white = Color::rgba(1.0, 1.0, 1.0, 0.5);
    let cmds = masked_layer_cmds(BlendMode::SourceOver, true, half_white);
    let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    assert!(!backend.last_frame_fell_back(), "alpha mask stays native");
    let (_, _, px) = backend.pixels();
    let i = (10 * 20 + 5) * 4;
    let p = [px[i], px[i + 1], px[i + 2], px[i + 3]];
    assert!(
        (126..=129).contains(&p[0]) && (126..=129).contains(&p[3]),
        "half-alpha mask halves premultiplied red+alpha, got {p:?}"
    );
    let j = (10 * 20 + 15) * 4;
    assert_eq!(px[j + 3], 0, "right half (no mask) transparent");
}

#[test]
fn masked_blend_layers_capture_and_composite() {
    // F-302: masked layers with separable blends capture and
    // composite on the CPU over the replayed backdrop:
    // Multiply(red, blue) = black; Screen = magenta. The
    // mask's left half admits the element, right half not.
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let render = |blend: BlendMode| {
        let mut cmds = vec![fill_rect_cmd(
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        )];
        cmds.extend(masked_layer_cmds(blend, false, white));
        let mut backend = VelloCpuBackend::new(20, 20).expect("backend");
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        assert!(
            !backend.last_frame_fell_back(),
            "masked {:?} layer captures natively",
            blend
        );
        backend.pixels().2
    };
    let mul = render(BlendMode::Multiply);
    assert_eq!(
        px_at(&mul, 20, 5, 10),
        [0, 0, 0, 255],
        "multiply: red*blue = black"
    );
    assert_eq!(
        px_at(&mul, 20, 15, 10),
        [0, 0, 255, 255],
        "masked-out stays backdrop"
    );
    let scr = render(BlendMode::Screen);
    assert_eq!(
        px_at(&scr, 20, 5, 10),
        [255, 0, 255, 255],
        "screen: red+blue = magenta"
    );
}

fn filtered_layer_cmds(
    morphology: Option<Morphology>,
    convolve: Option<Convolve>,
    element: RenderCommand,
) -> Vec<RenderCommand> {
    vec![
        RenderCommand::PushLayer {
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology,
            convolve,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: bitras_core::scene::MaskStyle::Normal,
            rect: None,
        },
        element,
        RenderCommand::PopLayer,
    ]
}

fn px_at(px: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    let i = (y * w + x) * 4;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

// WP-19: remaining tests split into submodules (pure move).
mod part1;
