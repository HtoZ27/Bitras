use super::*;
use bitras_core::backend::{BackendSurface, RenderBackend};
use bitras_core::color::{
    Color, Gradient, GradientSpread, GradientStop, LinearGradient, RadialGradient,
};
use bitras_core::command::RenderCommand;
use bitras_core::geometry::Rect;
use bitras_core::render_graph;
use bitras_core::resources::handle::{FontDescriptor, ImageHandle};
use bitras_core::scene::{
    Fill, ImageNode, Material, Node, NodeKind, RectNode, Scene, Shadow, TextAlign, TextDirection,
    VerticalAlign,
};

/// `(x, y, RGBA)` located by a damage-test pixel probe.
type ProbePixel = (u32, u32, (u8, u8, u8, u8));

/// Serializes tests against global font-version mutations
/// (`load_font_data` bumps the process-wide font generation,
/// which wholesale-invalidates backend layout caches): the
/// variation-axes test holds it while loading, layout-cache
/// assertions hold it while measuring entry counts.
pub(crate) static FONT_MUTATION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// F-008: nearest sampling must keep quadrant colors exact on upscale;
/// bilinear blends them (iced `FilterMethod` parity).
#[test]
fn image_filter_nearest_vs_bilinear() {
    #[rustfmt::skip]
    let pixels = vec![
        255, 0, 0, 255,    0, 255, 0, 255,
        0, 0, 255, 255,    255, 255, 255, 255,
    ];
    let id = bitras_core::image_store::register_image(2, 2, pixels).expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);
    let rect = bitras_core::geometry::Rect::new(0.0, 0.0, 8.0, 8.0);

    let sample = |filter| {
        let mut backend = SoftwareBackend::new(8, 8).expect("backend");
        backend.begin_frame();
        backend.execute(&[RenderCommand::draw_image_styled(
            rect, handle, 1.0, 0.0, filter,
        )]);
        let (_w, _h, px) = backend.pixels();
        let i = (3 * 8 + 3) * 4; // pixel (3,3), quadrant boundary
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };

    let nearest = sample(bitras_core::scene::ImageFilter::Nearest);
    let bilinear = sample(bitras_core::scene::ImageFilter::Bilinear);
    assert_eq!(nearest, [255, 0, 0, 255], "nearest keeps quadrant color");
    assert_ne!(bilinear, [255, 0, 0, 255], "bilinear blends the boundary");
}

/// F-197: a full-image draw keeps its decoded pixmap between frames. Frame 2
/// must render from that buffer, so the store is not cloned again.
#[test]
fn test_image_pixmap_reused_across_frames() {
    let id = bitras_core::image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let cmds = [RenderCommand::DrawImage {
        rect: Rect::new(0.0, 0.0, 4.0, 2.0),
        handle: ImageHandle(id),
        opacity: 1.0,
        rotation: 0.0,
        filter: bitras_core::scene::ImageFilter::Nearest,
        uv_rect: [0.0, 0.0, 1.0, 1.0],
    }];
    let mut backend = SoftwareBackend::new(4, 2).expect("backend");
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    assert_eq!(backend.image_pixmaps.len(), 1, "full image is cached");
    assert_eq!(
        backend.image_pixmaps[&id].width(),
        2,
        "cache holds the source"
    );

    // Repaint the cached buffer: frame 2 must show it, proving the draw read
    // the cache instead of cloning the store a second time.
    {
        let cached = backend.image_pixmaps.get_mut(&id).expect("cached");
        for px in cached.data_mut().as_chunks_mut::<4>().0.iter_mut() {
            px.copy_from_slice(&[0, 0, 255, 255]);
        }
    }
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let (_w, _h, px) = backend.pixels();
    assert_eq!(
        &px[0..4],
        &[0, 0, 255, 255],
        "frame 2 sampled the cached pixmap"
    );
    image_store::unregister_image(id);
}

/// F-197: a UV-cropped draw is built per frame and must not be cached as if
/// it were the whole image; a later full draw must still see the full source.
#[test]
fn test_image_uv_crop_is_not_cached() {
    let id = bitras_core::image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let draw = |uv: [f32; 4]| {
        [RenderCommand::DrawImage {
            rect: Rect::new(0.0, 0.0, 4.0, 2.0),
            handle: ImageHandle(id),
            opacity: 1.0,
            rotation: 0.0,
            filter: bitras_core::scene::ImageFilter::Nearest,
            uv_rect: uv,
        }]
    };
    let mut backend = SoftwareBackend::new(4, 2).expect("backend");
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &draw([0.0, 0.0, 0.5, 1.0]));
    RenderBackend::end_frame(&mut backend);
    let (_w, _h, px) = backend.pixels();
    assert_eq!(&px[0..4], &[255, 0, 0, 255], "left half is red");
    assert!(
        backend.image_pixmaps.is_empty(),
        "a cropped variant is per-draw, not the cached source"
    );

    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &draw([0.0, 0.0, 1.0, 1.0]));
    RenderBackend::end_frame(&mut backend);
    let (_w, _h, px) = backend.pixels();
    assert_eq!(
        &px[12..16],
        &[0, 255, 0, 255],
        "full draw still sees the right half"
    );
    assert_eq!(backend.image_pixmaps[&id].width(), 2, "full image cached");
    image_store::unregister_image(id);
}

/// F-197: unregistering an image must invalidate its cached pixmap and count
/// the draw as dropped, like a store miss.
#[test]
fn test_image_pixmap_cache_forgets_unregistered_handle() {
    let id = bitras_core::image_store::register_image(1, 1, vec![255, 0, 0, 255])
        .expect("valid test image");
    let cmds = [RenderCommand::DrawImage {
        rect: Rect::new(0.0, 0.0, 2.0, 2.0),
        handle: ImageHandle(id),
        opacity: 1.0,
        rotation: 0.0,
        filter: bitras_core::scene::ImageFilter::Nearest,
        uv_rect: [0.0, 0.0, 1.0, 1.0],
    }];
    let mut backend = SoftwareBackend::new(2, 2).expect("backend");
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    assert_eq!(backend.image_pixmaps.len(), 1);
    image_store::unregister_image(id);

    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    assert!(
        backend.image_pixmaps.is_empty(),
        "stale cache entry must be dropped"
    );
    let timing = backend.take_frame_timing();
    assert_eq!(timing.dropped_images, 1, "invalid handle is reported");
}

/// F-008: 180 deg rotation about the destination center swaps left/right.
#[test]
fn image_rotation_180_swaps_left_right() {
    let pixels = vec![255, 0, 0, 255, 0, 255, 0, 255]; // red | green
    let id = bitras_core::image_store::register_image(2, 1, pixels).expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);
    let rect = bitras_core::geometry::Rect::new(0.0, 0.0, 4.0, 2.0);

    let mut backend = SoftwareBackend::new(4, 2).expect("backend");
    backend.begin_frame();
    backend.execute(&[RenderCommand::draw_image_styled(
        rect,
        handle,
        1.0,
        std::f32::consts::PI,
        bitras_core::scene::ImageFilter::Nearest,
    )]);
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 4 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(0, 0), [0, 255, 0, 255], "left shows the old right pixel");
    assert_eq!(at(3, 0), [255, 0, 0, 255], "right shows the old left pixel");
}

/// F-009: render a DrawTextRun with rich spans and return RGBA pixels.
fn render_rich_spans(
    spans: Vec<bitras_core::scene::TextSpan>,
    color: bitras_core::color::Color,
) -> Vec<u8> {
    let text: String = spans.iter().map(|s| s.text.as_str()).collect();
    let font = spans.first().map(|s| s.font.clone()).unwrap_or_default();
    let mut backend = SoftwareBackend::new(64, 32).expect("backend");
    backend.begin_frame();
    backend.execute(&[RenderCommand::DrawTextRun {
        text,
        rect: bitras_core::geometry::Rect::new(0.0, 0.0, 64.0, 32.0),
        font,
        font_size: 16.0,
        color,
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: TextDirection::Auto,
        line_height: None,
        wrapping: bitras_core::scene::TextWrap::None,
        letter_spacing: 0.0,
        ellipsize: bitras_core::scene::EllipsizeMode::Off,
        spans,
        fill_gradient: None,
        sdf: false,
        hinting: Default::default(),
        pattern_fill: Default::default(),
    }]);
    let (_w, _h, px) = backend.pixels();
    px.to_vec()
}

fn red_rows(px: &[u8]) -> Vec<usize> {
    (0..32)
        .filter(|&y| {
            (0..64).any(|x| {
                let i = (y * 64 + x) * 4;
                px[i] > 60 && px[i + 1] < 100 && px[i + 2] < 100
            })
        })
        .collect()
}

fn fd() -> bitras_core::resources::handle::FontDescriptor {
    bitras_core::resources::handle::FontDescriptor::new("sans-serif", 400, 0)
}

#[test]
fn text_span_underline_draws_below_glyph_ink() {
    let red = bitras_core::color::Color::rgba(1.0, 0.0, 0.0, 1.0);
    let plain = render_rich_spans(
        vec![bitras_core::scene::TextSpan {
            text: "AB".into(),
            font: fd(),
            ..Default::default()
        }],
        red,
    );
    let underlined = render_rich_spans(
        vec![bitras_core::scene::TextSpan {
            text: "AB".into(),
            font: fd(),
            underline: true,
            ..Default::default()
        }],
        red,
    );
    let plain_rows = red_rows(&plain);
    let underlined_rows = red_rows(&underlined);
    let added: Vec<usize> = underlined_rows
        .iter()
        .copied()
        .filter(|y| !plain_rows.contains(y))
        .collect();
    assert!(!added.is_empty(), "underline must add decoration rows");
    let max_ink = plain_rows.iter().max().copied().unwrap_or(0);
    assert!(
        added.iter().all(|y| *y > max_ink),
        "underline rows {added:?} must lie below the ink (max {max_ink})"
    );
}

#[test]
fn text_span_strikethrough_draws_inside_glyph_ink() {
    let red = bitras_core::color::Color::rgba(1.0, 0.0, 0.0, 1.0);
    let plain = render_rich_spans(
        vec![bitras_core::scene::TextSpan {
            text: "AB".into(),
            font: fd(),
            ..Default::default()
        }],
        red,
    );
    let struck = render_rich_spans(
        vec![bitras_core::scene::TextSpan {
            text: "AB".into(),
            font: fd(),
            strikethrough: true,
            ..Default::default()
        }],
        red,
    );
    let plain_rows = red_rows(&plain);
    // Strikethrough does NOT add new rows: it fills the gaps between
    // glyphs inside the existing ink band. Compare at the pixel level.
    let added: Vec<usize> = (0..struck.len() / 4)
        .filter(|&i| {
            struck[i * 4] > 60
                && struck[i * 4 + 1] < 100
                && struck[i * 4 + 2] < 100
                && plain[i * 4] <= 60
        })
        .collect();
    assert!(
        !added.is_empty(),
        "strikethrough must add decoration pixels"
    );
    let min_ink = plain_rows.iter().min().copied().unwrap_or(0);
    let max_ink = plain_rows.iter().max().copied().unwrap_or(31);
    assert!(
        added
            .iter()
            .map(|i| i / 64)
            .all(|y| y >= min_ink && y <= max_ink),
        "strikethrough pixels must lie inside the ink band {min_ink}..={max_ink}"
    );
}

#[test]
fn text_span_color_overrides_run_color() {
    let white = bitras_core::color::Color::rgba(1.0, 1.0, 1.0, 1.0);
    let red = bitras_core::color::Color::rgba(1.0, 0.0, 0.0, 1.0);
    let blue = bitras_core::color::Color::rgba(0.0, 0.0, 1.0, 1.0);
    let px = render_rich_spans(
        vec![
            bitras_core::scene::TextSpan {
                text: "A".into(),
                font: fd(),
                color: Some(red),
                ..Default::default()
            },
            bitras_core::scene::TextSpan {
                text: "B".into(),
                font: fd(),
                color: Some(blue),
                ..Default::default()
            },
        ],
        white,
    );
    let has_red = px.chunks(4).any(|p| p[0] > 200 && p[1] < 100 && p[2] < 100);
    let has_blue = px.chunks(4).any(|p| p[2] > 200 && p[0] < 100 && p[1] < 100);
    assert!(has_red, "first span must be tinted red");
    assert!(has_blue, "second span must be tinted blue");
}

#[test]
fn text_span_highlight_paints_background() {
    let red = bitras_core::color::Color::rgba(1.0, 0.0, 0.0, 1.0);
    let yellow = bitras_core::color::Color::rgba(1.0, 1.0, 0.0, 1.0);
    let px = render_rich_spans(
        vec![bitras_core::scene::TextSpan {
            text: "A A".into(),
            font: fd(),
            highlight: Some(yellow),
            ..Default::default()
        }],
        red,
    );
    let has_yellow = px.chunks(4).any(|p| p[0] > 200 && p[1] > 200 && p[2] < 100);
    assert!(has_yellow, "highlight must paint a yellow background");
}

/// F-012: border_radius emits a rounded clip path around the image draw,
/// and snap rounds the destination rect (batcher level).
#[test]
fn image_border_radius_emits_rounded_clip_and_snap_rounds_rect() {
    use bitras_core::render_graph::Batcher;
    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: bitras_core::geometry::Rect::new(0.3, 0.6, 10.2, 10.7),
        handle: bitras_core::resources::handle::ImageHandle::new(7),
        border_radius: [2.0; 4],
        snap: true,
        ..Default::default()
    }));
    let cmds = Batcher::new().batch(&scene);
    assert_eq!(cmds.len(), 3, "clip + draw + reset, got {cmds:?}");
    assert!(matches!(cmds[0], RenderCommand::SetClipPath { .. }));
    match &cmds[1] {
        RenderCommand::DrawImage { rect, .. } => {
            assert_eq!(
                *rect,
                bitras_core::geometry::Rect::new(0.0, 1.0, 10.0, 11.0)
            );
        }
        other => panic!("expected DrawImage, got {other:?}"),
    }
    assert!(matches!(cmds[2], RenderCommand::ResetClipPath));
}

/// F-012: a white image with a large radius loses its corners but keeps
/// its center (stencil/mask clip, end-to-end on software).
#[test]
fn image_border_radius_clips_corners() {
    let id = bitras_core::image_store::register_image(4, 4, vec![255u8; 4 * 4 * 4])
        .expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);
    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: bitras_core::geometry::Rect::new(0.0, 0.0, 8.0, 8.0),
        handle,
        border_radius: [4.0; 4],
        ..Default::default()
    }));
    let cmds = bitras_core::render_graph::Batcher::new().batch(&scene);
    let mut backend = SoftwareBackend::new(8, 8).expect("backend");
    backend.begin_frame();
    backend.execute(&cmds);
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 8 + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(0, 0), [0, 0, 0, 0], "rounded corner must be transparent");
    assert_eq!(at(4, 4), [255, 255, 255, 255], "center must stay white");
}

fn pixel_at(pixmap: &sk::Pixmap, x: u32, y: u32) -> (u8, u8, u8, u8) {
    let data = pixmap.data();
    let idx = (y * pixmap.width() + x) as usize * 4;
    (data[idx], data[idx + 1], data[idx + 2], data[idx + 3])
}

#[test]
fn test_create_backend() {
    let backend = SoftwareBackend::new(100, 100);
    assert!(backend.is_some());
    let backend = backend.unwrap();
    assert_eq!(backend.pixmap.width(), 100);
    assert_eq!(backend.pixmap.height(), 100);
}

#[test]
fn test_create_zero_size() {
    let backend = SoftwareBackend::new(0, 0);
    assert!(backend.is_none());
}

#[test]
fn test_copy_framebuffer_bgra_fuses_channel_swap() {
    let mut backend = SoftwareBackend::new(4, 2).expect("backend");
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 4.0, 2.0),
        Color::rgba(0.1, 0.4, 0.9, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);

    let mut rgba = vec![0u8; 4 * 2 * 4];
    let mut bgra = vec![0u8; 4 * 2 * 4];
    assert!(backend.copy_framebuffer(&mut rgba));
    assert!(backend.copy_framebuffer_bgra(&mut bgra));
    for (r, b) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bgra.as_chunks::<4>().0.iter())
    {
        assert_eq!([b[0], b[1], b[2], b[3]], [r[2], r[1], r[0], r[3]]);
    }

    // The trait contract degrades on a size mismatch instead of panicking.
    assert!(!backend.copy_framebuffer_bgra(&mut bgra[..8]));
}

#[test]
fn test_begin_frame_opaque_keeps_previous_pixels_until_covered() {
    let mut backend = SoftwareBackend::new(8, 8).expect("backend");
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 8.0, 8.0),
        Color::rgba(0.9, 0.1, 0.1, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);

    // Opaque begin must not clear: the caller promises full coverage.
    RenderBackend::begin_frame_opaque(&mut backend);
    let kept = pixel_at(&backend.pixmap, 0, 0);
    assert_eq!(kept.3, 255, "previous opaque frame must survive the begin");
    assert!(
        kept.0 > 200 && kept.2 < 60,
        "previous red frame must survive: {kept:?}"
    );

    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 8.0, 8.0),
        Color::rgba(0.1, 0.1, 0.9, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    let covered = pixel_at(&backend.pixmap, 0, 0);
    assert!(
        covered.2 > 200 && covered.0 < 60,
        "opaque fill must cover: {covered:?}"
    );
}

#[test]
fn test_empty_frame() {
    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    for y in 0..10 {
        for x in 0..10 {
            assert_eq!(pixel_at(pixmap, x, y), (0, 0, 0, 0));
        }
    }
}

#[test]
fn test_fill_rect_opaque() {
    let mut backend = SoftwareBackend::new(50, 50).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(10.0, 10.0, 20.0, 20.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    assert_eq!(pixel_at(pixmap, 20, 20), (255, 0, 0, 255));
    assert_eq!(pixel_at(pixmap, 5, 5), (0, 0, 0, 0));
    assert_eq!(pixel_at(pixmap, 45, 5), (0, 0, 0, 0));
}

#[test]
fn test_fill_rect_rounded() {
    let mut backend = SoftwareBackend::new(40, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect_rounded(
        Rect::new(5.0, 5.0, 30.0, 30.0),
        Color::rgba(0.0, 1.0, 0.0, 1.0),
        [5.0, 5.0, 5.0, 5.0],
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let (_, g, _, a) = pixel_at(pixmap, 20, 20);
    assert_eq!(g, 255);
    assert_eq!(a, 255);
    assert_eq!(pixel_at(pixmap, 5, 5), (0, 0, 0, 0));
}

#[test]
fn test_perspective_rect_renders_shrinking_trapezoid() {
    let mut backend = SoftwareBackend::new(64, 64).unwrap();
    let mut scene = Scene::new();
    scene.add(Node {
        // `w = 1 + 0.004*y`: the bottom edge recedes.
        transform: Some([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.004, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(0.0, 0.0, 64.0, 64.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            shadow: None,
        }),
    });
    let commands = render_graph::build(&scene);
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&commands);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let red_span = |y: u32| {
        (0..64)
            .filter(|&x| {
                let (r, _, _, a) = pixel_at(pixmap, x, y);
                a > 0 && r > 128
            })
            .count()
    };
    let near = red_span(2);
    let far = red_span(45);
    assert!(near >= 60, "the near edge spans the surface, got {near}");
    assert!(
        far + 8 <= near,
        "the far edge must shrink: near={near} far={far}"
    );
    assert_eq!(
        pixel_at(pixmap, 20, 60).3,
        0,
        "the surface below the projected edge stays empty"
    );
}

#[test]
fn test_fill_gradient_linear() {
    let mut backend = SoftwareBackend::new(100, 20).unwrap();
    let gradient = Gradient::Linear(LinearGradient {
        spread: bitras_core::color::GradientSpread::Pad,
        interp: bitras_core::color::InterpSpace::Srgb,
        start: (0.0, 0.0),
        end: (100.0, 0.0),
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
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_gradient(
        Rect::new(0.0, 0.0, 100.0, 20.0),
        gradient,
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let (r, _, b, a) = pixel_at(pixmap, 1, 10);
    assert!(
        r > b,
        "left edge should be redder than blue, r={} b={}",
        r,
        b
    );
    assert_eq!(a, 255);
    let (r, _, b, a) = pixel_at(pixmap, 98, 10);
    assert!(
        b > r,
        "right edge should be bluer than red, r={} b={}",
        r,
        b
    );
    assert_eq!(a, 255);
}

/// Scan the tainted-alpha pixels of the given opaque text layer and return
/// the ink bounding box `(min_x, min_y, max_x, max_y)` in pixels.
fn ink_bbox(pixmap: &sk::Pixmap) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = (pixmap.width(), pixmap.height());
    let data = pixmap.data();
    let mut min_x = w;
    let mut max_x = 0u32;
    let mut min_y = h;
    let mut max_y = 0u32;
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize * 4;
            if data[idx + 3] > 16 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if max_x == 0 && max_y == 0 && data[3] <= 16 {
        return None;
    }
    Some((min_x, min_y, max_x, max_y))
}

/// A vertically-center-aligned text run must have its *ink* bbox centered in
/// the layout rect, not merely its 1.2em line box. Before the ink-centering
/// fix the shallow glyph rode above the rect center by ~half the font-leading
/// gap (measured several px on Arabic-Indic digits and Latin digits alike).
#[test]
fn test_text_vertical_center_ink_is_centered() {
    let mut backend = SoftwareBackend::new(100, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::DrawTextRun {
        text: "1".into(),
        rect: Rect::new(0.0, 0.0, 100.0, 40.0),
        font: FontDescriptor::default(),
        font_size: 28.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: TextAlign::Center,
        vertical_align: VerticalAlign::Center,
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
    }]);
    RenderBackend::end_frame(&mut backend);
    let (_, min_y, _, max_y) = ink_bbox(backend.pixmap()).expect("glyph ink present");
    let ink_center = (min_y + max_y) as f32 / 2.0;
    let bias = ink_center - 20.0;
    eprintln!("ink_y[{min_y}..{max_y}] center={ink_center:.1} rect_center=20.0 bias={bias:+.2}px");
    assert!(
        bias.abs() <= 2.0,
        "ink center deviates {bias:+.2}px from rect center (must be <= 2px)"
    );
}

/// D3: a text node with `TextWrap::Word` must break at the node width.
/// Before the fix wrapping was dropped and the whole string stayed on one
/// line, so the ink bbox was only one glyph line tall.
#[test]
fn test_text_wrapping_produces_multiple_lines() {
    let mut backend = SoftwareBackend::new(120, 120).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::DrawTextRun {
        text: "alpha beta gamma delta".into(),
        rect: Rect::new(0.0, 0.0, 60.0, 120.0),
        font: FontDescriptor::default(),
        font_size: 16.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: TextDirection::Auto,
        line_height: None,
        wrapping: bitras_core::scene::TextWrap::Word,
        letter_spacing: 0.0,
        ellipsize: bitras_core::scene::EllipsizeMode::Off,
        spans: Vec::new(),
        fill_gradient: None,
        sdf: false,
        hinting: Default::default(),
        pattern_fill: Default::default(),
    }]);
    RenderBackend::end_frame(&mut backend);
    let (_, min_y, _, max_y) = ink_bbox(backend.pixmap()).expect("text ink present");
    let height = max_y - min_y + 1;
    assert!(
        height > 25,
        "wrapped text must span at least two lines, ink height was {height}px"
    );
}

/// D3: `line_height` must be applied to the shaped block; a 36px line pitch
/// leaves a visibly taller ink box than the 1.2em default.
#[test]
fn test_text_line_height_expands_wrapped_block() {
    let render = |line_height: Option<f32>| {
        let mut backend = SoftwareBackend::new(120, 160).unwrap();
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&[RenderCommand::DrawTextRun {
            text: "alpha beta gamma delta".into(),
            rect: Rect::new(0.0, 0.0, 60.0, 160.0),
            font: FontDescriptor::default(),
            font_size: 16.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::Auto,
            line_height,
            wrapping: bitras_core::scene::TextWrap::Word,
            letter_spacing: 0.0,
            ellipsize: bitras_core::scene::EllipsizeMode::Off,
            spans: Vec::new(),
            fill_gradient: None,
            sdf: false,
            hinting: Default::default(),
            pattern_fill: Default::default(),
        }]);
        RenderBackend::end_frame(&mut backend);
        let (_, min_y, _, max_y) = ink_bbox(backend.pixmap()).expect("text ink present");
        max_y - min_y + 1
    };
    let default_h = render(None);
    let tall_h = render(Some(36.0));
    assert!(
        tall_h >= default_h + 10,
        "36px line height should spread lines: default {default_h}px vs tall {tall_h}px"
    );
}

#[test]
fn test_stroke_rect() {
    let mut backend = SoftwareBackend::new(30, 30).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::stroke_rect(
        Rect::new(5.0, 5.0, 20.0, 20.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
        2.0,
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // Border on left edge (inset stroke starts at x=5 and covers x=5..7)
    let (_, _, b, a) = pixel_at(pixmap, 5, 10);
    assert!(
        b > 0,
        "stroke border should have blue at (5,10), got b={}",
        b
    );
    assert!(a > 0, "stroke border should have alpha, got a={}", a);
    // Interior should be transparent
    assert_eq!(pixel_at(pixmap, 15, 15), (0, 0, 0, 0));
}

#[test]
fn test_fill_and_stroke() {
    let mut backend = SoftwareBackend::new(40, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[
        RenderCommand::fill_rect(
            Rect::new(5.0, 5.0, 30.0, 30.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::stroke_rect(
            Rect::new(5.0, 5.0, 30.0, 30.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
            2.0,
        ),
    ]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // Center: red fill (no stroke overlap)
    let (r, _, _, a) = pixel_at(pixmap, 20, 20);
    assert_eq!(r, 255);
    assert_eq!(a, 255);
    // Border: blue stroke on left edge (away from corners)
    let (_, _, b, a) = pixel_at(pixmap, 5, 10);
    assert!(b > 0, "stroke border should have blue, got b={}", b);
    assert!(a > 0, "stroke border should have alpha, got a={}", a);
}

#[test]
fn test_negative_rect() {
    let mut backend = SoftwareBackend::new(20, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(-100.0, -100.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    for y in 0..20 {
        for x in 0..20 {
            assert_eq!(pixel_at(pixmap, x, y), (0, 0, 0, 0));
        }
    }
}

#[test]
fn test_partial_overlap() {
    let mut backend = SoftwareBackend::new(20, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(-5.0, 0.0, 10.0, 20.0),
        Color::rgba(0.0, 1.0, 0.0, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let (_, g, _, a) = pixel_at(pixmap, 0, 10);
    assert_eq!(g, 255);
    assert_eq!(a, 255);
    assert_eq!(pixel_at(pixmap, 15, 10), (0, 0, 0, 0));
}

#[test]
fn test_transparent_fill() {
    let mut backend = SoftwareBackend::new(20, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(5.0, 5.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 0.5),
    )]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let (r, _, _, a) = pixel_at(pixmap, 10, 10);
    assert!(a > 0, "alpha should be non-zero for 50% fill, got {}", a);
    assert!(a < 255, "alpha should be < 255 for 50% fill, got {}", a);
    assert!(
        (r as i16 - a as i16).abs() <= 2,
        "r={} should match a={} in premultiplied alpha",
        r,
        a
    );
}

#[test]
fn test_resize() {
    let mut backend = SoftwareBackend::new(50, 50).unwrap();
    assert_eq!(backend.pixmap.width(), 50);
    assert_eq!(backend.pixmap.height(), 50);
    RenderBackend::resize(&mut backend, 100, 200);
    assert_eq!(backend.pixmap.width(), 100);
    assert_eq!(backend.pixmap.height(), 200);
}

#[test]
fn test_resize_zero() {
    let mut backend = SoftwareBackend::new(50, 50).unwrap();
    RenderBackend::resize(&mut backend, 0, 0);
    assert_eq!(backend.pixmap.width(), 1);
    assert_eq!(backend.pixmap.height(), 1);
}

#[test]
fn test_profiling_is_opt_in() {
    let mut backend = SoftwareBackend::new(20, 20).unwrap();
    assert!(!backend.profiling(), "timings are off by default");
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::fill_rect(
            Rect::new(2.0, 2.0, 10.0, 10.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        )],
    );
    RenderBackend::end_frame(&mut backend);
    let off = backend.take_frame_timing();
    assert_eq!(off.rect_us, 0, "no clock reads without profiling");
    assert_eq!(off.glyph_count, 0);

    backend.set_profiling(true);
    assert!(backend.profiling());
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::fill_rect(
            Rect::new(2.0, 2.0, 10.0, 10.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        )],
    );
    RenderBackend::end_frame(&mut backend);
    let on = backend.take_frame_timing();
    assert!(on.rect_us > 0, "enabled profiling records the fill");
}

/// F-196: a finished layer must return to the pool and the next frame's
/// PushLayer must reuse that same allocation instead of allocating again.
#[test]
fn test_layer_surface_is_recycled_between_frames() {
    use bitras_core::scene::BlendMode;

    let cmds = vec![
        RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: Default::default(),
        },
        RenderCommand::fill_rect(
            Rect::new(4.0, 4.0, 8.0, 8.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ];
    let mut backend = SoftwareBackend::new(32, 32).unwrap();
    for frame in 0..2 {
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        assert_eq!(
            backend.layer_pool.len(),
            1,
            "frame {frame}: the finished layer returns to the pool"
        );
    }
    let ptr = backend.layer_pool[0].data().as_ptr();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    assert_eq!(
        backend.layer_pool[0].data().as_ptr(),
        ptr,
        "the next frame reuses the pooled layer buffer"
    );
}

#[test]
fn test_frame_timing_after_fill() {
    let mut backend = SoftwareBackend::new(30, 30).unwrap();
    backend.set_profiling(true);
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(5.0, 5.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    let timing = backend.take_frame_timing();
    assert!(timing.rect_us > 0, "rect_us should be > 0 after fill_rect");
    assert_eq!(timing.glyph_count, 0, "no glyphs rendered");
    assert_eq!(timing.border_us, 0, "no border rendered");
}

#[test]
fn test_frame_timing_after_stroke() {
    let mut backend = SoftwareBackend::new(30, 30).unwrap();
    backend.set_profiling(true);
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::stroke_rect(
        Rect::new(5.0, 5.0, 20.0, 20.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
        2.0,
    )]);
    RenderBackend::end_frame(&mut backend);
    let timing = backend.take_frame_timing();
    assert!(
        timing.border_us > 0,
        "border_us should be > 0 after stroke_rect"
    );
    assert_eq!(timing.glyph_count, 0);
}

#[test]
fn test_frame_timing_reset_per_frame() {
    let mut backend = SoftwareBackend::new(30, 30).unwrap();
    backend.set_profiling(true);
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(5.0, 5.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    let t1 = backend.take_frame_timing();
    assert!(t1.rect_us > 0);
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[]);
    RenderBackend::end_frame(&mut backend);
    let t2 = backend.take_frame_timing();
    assert_eq!(t2.rect_us, 0, "rect_us should reset to 0 in new frame");
    assert_eq!(t2.glyph_count, 0);
    assert_eq!(t2.border_us, 0);
}

#[test]
fn test_glyph_cache_persists_across_frames() {
    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    // Seed the L2 cache directly (as the insert path does after a blit).
    let entry = GlyphEntry {
        x: 1.0,
        y: 2.0,
        w: 3.0,
        h: 4.0,
        data: vec![0u8; 48],
    };
    backend.insert_glyph_cache(7, entry);
    let bytes = backend.glyph_cache_bytes;
    RenderBackend::begin_frame(&mut backend);
    assert_eq!(
        backend.glyph_cache.len(),
        1,
        "G9: L2 cache should survive begin_frame (no longer cleared per-frame)"
    );
    RenderBackend::end_frame(&mut backend);
    assert_eq!(backend.frame_timing.glyph_cache_bytes, bytes);
}

#[test]
fn test_glyph_cache_budget_lru_evicts_oldest() {
    // F-145: overflow evicts least-recently-used entries only
    // (no whole-map flush). Two half-budget entries cannot coexist.
    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    let entry = |bytes: usize| GlyphEntry {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
        data: vec![0u8; bytes],
    };
    let half = (MAX_GLYPH_CACHE_BYTES / 2) as usize;
    backend.insert_glyph_cache(1, entry(half));
    assert_eq!(backend.glyph_cache.len(), 1);
    backend.insert_glyph_cache(2, entry(half));
    assert_eq!(
        backend.glyph_cache.len(),
        1,
        "oldest evicted, not flushed-all semantics"
    );
    assert!(backend.glyph_cache.contains_key(&2));
    assert!(!backend.glyph_cache.contains_key(&1));
    assert_eq!(
        backend.glyph_cache_bytes,
        half as u64 + GLYPH_ENTRY_OVERHEAD
    );
    assert_eq!(backend.cache_evictions, 1);
}

#[test]
fn test_glyph_cache_replace_updates_bytes() {
    // R6: re-inserting the same key must not double-count (the drift class
    // fixed in R1's shape cache) -- otherwise the budget flushes early.
    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    backend.insert_glyph_cache(
        7,
        GlyphEntry {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            data: vec![0u8; 100],
        },
    );
    backend.insert_glyph_cache(
        7,
        GlyphEntry {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            data: vec![0u8; 200],
        },
    );
    assert_eq!(backend.glyph_cache.len(), 1);
    assert_eq!(backend.glyph_cache_bytes, 200 + GLYPH_ENTRY_OVERHEAD);
}

#[test]
fn test_shadow_cache_replace_updates_bytes() {
    // Same replace-accounting rule as the glyph cache (R6).
    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    let pm = sk::Pixmap::new(2, 2).unwrap();
    let one = pm.data().len() as u64 + GLYPH_ENTRY_OVERHEAD;
    backend.insert_shadow_cache(3, pm);
    assert_eq!(backend.shadow_cache_bytes, one);
    let pm2 = sk::Pixmap::new(2, 2).unwrap();
    backend.insert_shadow_cache(3, pm2);
    assert_eq!(backend.shadow_cache.len(), 1);
    assert_eq!(
        backend.shadow_cache_bytes, one,
        "re-insert must not double-count"
    );
}

#[test]
fn test_shape_cache_persists_across_frames() {
    let mut backend = SoftwareBackend::new(10, 10).unwrap();
    let key = 42u64;
    backend.shape_cache.insert(
        key,
        RawGlyph {
            w: 1,
            h: 1,
            left: 0,
            top: 0,
            content: cosmic_text::SwashContent::Mask,
            data: vec![0u8; 4],
        },
    );
    RenderBackend::begin_frame(&mut backend);
    assert!(
        backend.shape_cache.contains_key(&key),
        "L1 shape cache should survive begin_frame"
    );
    RenderBackend::end_frame(&mut backend);
}

#[test]
fn test_fill_gradient_radial() {
    let mut backend = SoftwareBackend::new(50, 50).unwrap();
    let gradient = Gradient::Radial(RadialGradient {
        spread: bitras_core::color::GradientSpread::Pad,
        interp: bitras_core::color::InterpSpace::Srgb,
        center: (25.0, 25.0),
        radius: 20.0,
        focal_radius: 0.0,
        focal_center: (25.0, 25.0),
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
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 50.0, 50.0),
        gradient,
        border_radius: [0.0; 4],
    }]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // Center (25,25) should be red (stop 0.0)
    let (r, _, b, a) = pixel_at(pixmap, 25, 25);
    assert!(r > b, "center should be redder than blue, r={} b={}", r, b);
    assert_eq!(a, 255, "center should be opaque");
    // Corner (2,2) -- outside radius but inside rect -- should still have color (clamped or extended)
    let (_, _, _, a) = pixel_at(pixmap, 2, 2);
    assert!(a > 0, "corner pixel should be non-transparent, got a={}", a);
}

#[test]
fn test_animated_background_renders_and_moves_on_screen() {
    use bitras_core::background::{self, Background, Frame, Look};

    let rect = Rect::new(0.0, 0.0, 64.0, 64.0);
    let look = Look::new([
        Color::rgba(0.02, 0.06, 0.15, 1.0),
        Color::rgba(0.20, 0.55, 0.75, 1.0),
    ]);
    for background in [
        Background::Aurora,
        Background::Shimmer,
        Background::Spotlight,
    ] {
        let render = |time: f32| -> Vec<u8> {
            let mut backend = SoftwareBackend::new(64, 64).expect("backend");
            let mut scene = Scene::new();
            for node in background::layers(background, rect, look, Frame::at(time)) {
                scene.add(node);
            }
            let commands = render_graph::build(&scene);
            RenderBackend::begin_frame(&mut backend);
            backend.execute(&commands);
            RenderBackend::end_frame(&mut backend);
            let mut out = vec![0u8; 64 * 64 * 4];
            assert!(backend.copy_framebuffer(&mut out));
            out
        };

        let start = render(0.0);
        let later = render(1.1);
        assert!(start != later, "{background:?} must move on screen");
        assert!(
            start.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
            "{background:?} opaque base must cover every pixel"
        );
    }
}

#[test]
fn test_shimmer_sheen_clips_at_both_edges() {
    use bitras_core::background::{self, Background, Frame, Look};

    let rect = Rect::new(0.0, 0.0, 64.0, 64.0);
    let base_look = Look::new([
        Color::rgba(0.02, 0.06, 0.15, 1.0),
        Color::rgba(0.20, 0.55, 0.75, 1.0),
    ]);
    let muted_look = Look {
        intensity: 0.0,
        ..base_look
    };
    let render = |look: Look, time: f32| -> Vec<u8> {
        let mut backend = SoftwareBackend::new(64, 64).expect("backend");
        let mut scene = Scene::new();
        for node in background::layers(Background::Shimmer, rect, look, Frame::at(time)) {
            scene.add(node);
        }
        let commands = render_graph::build(&scene);
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&commands);
        RenderBackend::end_frame(&mut backend);
        let mut out = vec![0u8; 64 * 64 * 4];
        assert!(backend.copy_framebuffer(&mut out));
        out
    };
    let rgb = |out: &[u8], x: usize, y: usize| -> [u8; 3] {
        let i = (y * 64 + x) * 4;
        [out[i], out[i + 1], out[i + 2]]
    };
    let diff_sum =
        |a: [u8; 3], b: [u8; 3]| -> i32 { (0..3).map(|k| a[k] as i32 - b[k] as i32).sum() };

    let plain = render(muted_look, 0.0);

    // t=0: the sheen's leading edge starts exactly at offset 0. It must
    // brighten the left edge and already be transparent past 0.16 * width.
    let left_sheen = render(base_look, 0.0);
    assert!(
        diff_sum(rgb(&left_sheen, 0, 32), rgb(&plain, 0, 32)) > 20,
        "left-edge sheen should brighten the clipped leading edge"
    );
    assert!(
        diff_sum(rgb(&left_sheen, 32, 32), rgb(&plain, 32, 32)).abs() <= 2,
        "far from the sheen band the base must be unchanged"
    );

    // Center near the right edge: the trailing tail is clipped at offset 1
    // with the ramp value evaluated at the edge instead of a duplicate stop.
    let right_sheen = render(base_look, 0.92 / 0.45);
    assert!(
        diff_sum(rgb(&right_sheen, 63, 32), rgb(&plain, 63, 32)) > 10,
        "right-edge sheen should brighten the clipped trailing edge"
    );
    assert!(
        diff_sum(rgb(&right_sheen, 0, 32), rgb(&plain, 0, 32)).abs() <= 2,
        "left edge must stay unchanged when the sheen is on the right"
    );
}

#[test]
fn test_fill_gradient_radial_golden_profile() {
    let mut backend = SoftwareBackend::new(64, 64).unwrap();
    let gradient = Gradient::Radial(RadialGradient {
        spread: bitras_core::color::GradientSpread::Pad,
        interp: bitras_core::color::InterpSpace::Srgb,
        center: (32.0, 32.0),
        radius: 20.0,
        focal_radius: 0.0,
        focal_center: (32.0, 32.0),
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
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 64.0, 64.0),
        gradient,
        border_radius: [0.0; 4],
    }]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let expected = |x: u32, y: u32| -> (u8, u8, u8) {
        let dx = (x as f32 + 0.5) - 32.0;
        let dy = (y as f32 + 0.5) - 32.0;
        let t = ((dx * dx + dy * dy).sqrt() / 20.0).clamp(0.0, 1.0);
        (
            (255.0 * (1.0 - t)).round() as u8,
            0,
            (255.0 * t).round() as u8,
        )
    };
    let close = |a: u8, b: u8| (a as i16 - b as i16).abs() <= 12;
    let mut prev_r = 256i16;
    let mut prev_b = -1i16;
    for x in [32u32, 37, 42, 47] {
        let (r, g, b, a) = pixel_at(pixmap, x, 32);
        let (er, _, eb) = expected(x, 32);
        assert_eq!(g, 0, "green must stay zero at x={}", x);
        assert_eq!(a, 255, "ramp pixels must be opaque at x={}", x);
        assert!(
            close(r, er) && close(b, eb),
            "ramp value drift at x={}: got ({},{}) want ({},{})",
            x,
            r,
            b,
            er,
            eb
        );
        assert!(
            (r as i16) < prev_r && (b as i16) > prev_b,
            "ramp must fall in red and rise in blue at x={}: r={} b={}",
            x,
            r,
            b
        );
        prev_r = r as i16;
        prev_b = b as i16;
    }
    let (r, g, b, a) = pixel_at(pixmap, 56, 32);
    assert_eq!(
        (g, a),
        (0, 255),
        "beyond-radius pixel must be opaque with no green"
    );
    assert!(
        r <= 12 && b >= 243,
        "beyond-radius pixel must clamp to blue stop: r={} b={}",
        r,
        b
    );
}

// WP-19: remaining tests split into submodules (pure move).
mod part1;
mod svg_a;
mod svg_b;
mod svg_c;

/// Lit glass at default optics over the same backdrop must reproduce
/// the legacy frosted panel closely (the GI path is additive), while
/// a zero-fluence grid must visibly dim the rim and a photometric
/// absorption tint must attenuate the backdrop channel-wise.
#[test]
fn test_software_lit_glass_matches_legacy_and_fluence_dims_rim() {
    let render = |cmd: RenderCommand| {
        let mut backend = SoftwareBackend::new(96, 64).unwrap();
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 96.0, 64.0),
                Color::rgba(0.10, 0.12, 0.14, 1.0),
            ),
            cmd,
        ];
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&cmds);
        RenderBackend::end_frame(&mut backend);
        let (w, _, px) = backend.pixels();
        // One pixel inside the top edge (panel y=16): the legacy rim
        // band lives here; the panel centre is rim-free in both paths.
        px[(17 * w as usize + 48) * 4 + 2] as i32
    };
    let legacy = render(RenderCommand::draw_glass(
        Rect::new(20.0, 16.0, 56.0, 32.0),
        0.0,
        Color::rgba(0.50, 0.65, 0.80, 0.35),
        [0.0; 4],
    ));
    let lit_default = render(RenderCommand::draw_lit_glass(
        Rect::new(20.0, 16.0, 56.0, 32.0),
        0.0,
        Color::rgba(0.50, 0.65, 0.80, 0.35),
        [0.0; 4],
        bitras_core::lighting::GlassOptics::default(),
        None,
    ));
    assert!(
        (lit_default - legacy).abs() <= 3,
        "default lit glass must match legacy closely (lit={lit_default} legacy={legacy})"
    );

    let dark_grid = bitras_core::lighting::FluenceGrid::uniform(4, 4, 0.0);
    let lit_dark = render(RenderCommand::draw_lit_glass(
        Rect::new(20.0, 16.0, 56.0, 32.0),
        0.0,
        Color::rgba(0.50, 0.65, 0.80, 0.35),
        [0.0; 4],
        bitras_core::lighting::GlassOptics::default(),
        Some(dark_grid),
    ));
    assert!(
        lit_dark < lit_default,
        "zero fluence must dim the rim (dark={lit_dark} default={lit_default})"
    );

    // Photometric absorption must attenuate the backdrop even where
    // the rim does not reach: strong red absorption darkens R only.
    let render_center = |cmd: RenderCommand| {
        let mut backend = SoftwareBackend::new(96, 64).unwrap();
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 96.0, 64.0),
                Color::rgba(0.80, 0.80, 0.80, 1.0),
            ),
            cmd,
        ];
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&cmds);
        RenderBackend::end_frame(&mut backend);
        let (w, _, px) = backend.pixels();
        let i = (32 * w as usize + 48) * 4;
        [px[i] as i32, px[i + 1] as i32, px[i + 2] as i32]
    };
    let absorbed = render_center(RenderCommand::draw_lit_glass(
        Rect::new(20.0, 16.0, 56.0, 32.0),
        0.0,
        Color::rgba(0.0, 0.0, 0.0, 0.0),
        [0.0; 4],
        bitras_core::lighting::GlassOptics {
            thickness_px: 20.0,
            absorption_rgb_per_px: [0.10, 0.0, 0.0],
            ..bitras_core::lighting::GlassOptics::default()
        },
        None,
    ));
    assert!(
        absorbed[0] < absorbed[2] - 20,
        "red absorption must darken R below B at panel centre, got {absorbed:?}"
    );
}

/// Full physical slab (opt-in): Beer-Lambert absorption at the centre,
/// shadow spill below the panel (offset direction), a GGX sphere-light
/// highlight, visible dispersion at the bevel, and painter order.
#[test]
fn test_software_physical_glass_absorption_shadow_ggx() {
    use bitras_core::lighting::{GlassLight, GlassOptics};
    let frame = |cmds: Vec<RenderCommand>| {
        let mut backend = SoftwareBackend::new(96, 64).unwrap();
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixels().2.to_vec()
    };
    let at = |px: &[u8], x: usize, y: usize| -> [i32; 4] {
        let i = (y * 96 + x) * 4;
        [
            px[i] as i32,
            px[i + 1] as i32,
            px[i + 2] as i32,
            px[i + 3] as i32,
        ]
    };
    let panel = Rect::new(24.0, 16.0, 48.0, 32.0);
    let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
    let bg = |c: Color| RenderCommand::fill_rect(Rect::new(0.0, 0.0, 96.0, 64.0), c);

    // Strong red absorption darkens R at the flat centre.
    let mut absorb_optics = GlassOptics::physical_default();
    absorb_optics.absorption_rgb_per_px = [0.02, 0.0, 0.0];
    let px = frame(vec![
        bg(Color::rgba(0.80, 0.80, 0.80, 1.0)),
        RenderCommand::draw_lit_glass(panel, 0.0, clear, [0.0; 4], absorb_optics, None),
    ]);
    let c = at(&px, 48, 32);
    assert!(
        c[0] + 30 < c[2],
        "physical red absorption must darken R at centre, got {c:?}"
    );

    // Shadow spills in the offset direction (+y) outside the panel.
    let px = frame(vec![
        bg(Color::rgba(0.50, 0.50, 0.50, 1.0)),
        RenderCommand::draw_lit_glass(
            panel,
            0.0,
            clear,
            [0.0; 4],
            GlassOptics::physical_default(),
            None,
        ),
    ]);
    let below = at(&px, 48, 56);
    let above = at(&px, 48, 8);
    assert!(
        below[0] + 10 < above[0],
        "shadow must spill below (+offset) more than above (below={below:?} above={above:?})"
    );

    // A sphere light above the panel adds a GGX highlight at the centre.
    let mut ggx_optics = GlassOptics::physical_default();
    ggx_optics.thickness_px = 10.0;
    ggx_optics.settings.env = 0.0;
    ggx_optics.settings.shadow = 0.0;
    ggx_optics.settings.caustic = 0.0;
    let light = [GlassLight {
        pos: [48.0, 32.0, 80.0, 12.0],
        color: [200.0, 200.0, 200.0, 0.0],
    }];
    let without = frame(vec![
        bg(Color::rgba(0.05, 0.05, 0.05, 1.0)),
        RenderCommand::draw_lit_glass_with_lights(
            panel,
            0.0,
            clear,
            [0.0; 4],
            ggx_optics,
            None,
            vec![],
        ),
    ]);
    let with = frame(vec![
        bg(Color::rgba(0.05, 0.05, 0.05, 1.0)),
        RenderCommand::draw_lit_glass_with_lights(
            panel,
            0.0,
            clear,
            [0.0; 4],
            ggx_optics,
            None,
            light.to_vec(),
        ),
    ]);
    let (wc, nc) = (at(&with, 48, 32), at(&without, 48, 32));
    assert!(
        wc[0] > nc[0] + 25,
        "GGX sphere light must brighten the centre (with={wc:?} without={nc:?})"
    );

    // Dispersion visibly fringes a striped backdrop at the bevel.
    let stripes = |disp: f32| {
        let mut cmds = vec![bg(Color::rgba(0.05, 0.05, 0.05, 1.0))];
        for sx in [16, 28, 40, 52, 64, 76] {
            cmds.push(RenderCommand::fill_rect(
                Rect::new(sx as f32, 0.0, 4.0, 64.0),
                Color::rgba(1.0, 1.0, 1.0, 1.0),
            ));
        }
        let mut o = GlassOptics::physical_default();
        o.dispersion = disp;
        o.settings.env = 0.0;
        o.settings.shadow = 0.0;
        o.settings.caustic = 0.0;
        cmds.push(RenderCommand::draw_lit_glass(
            panel, 0.0, clear, [0.0; 4], o, None,
        ));
        frame(cmds)
    };
    let (on, off) = (stripes(0.05), stripes(0.0));
    let mut max_diff = 0i32;
    for i in (0..on.len()).step_by(4) {
        max_diff = max_diff.max((on[i] as i32 - off[i] as i32).abs());
    }
    assert!(
        max_diff > 6,
        "visible dispersion must change bevel pixels (max diff {max_diff})"
    );

    // Geometry after physical glass stays on top.
    let px = frame(vec![
        bg(Color::rgba(0.05, 0.05, 0.05, 1.0)),
        RenderCommand::draw_lit_glass(
            panel,
            0.0,
            clear,
            [0.0; 4],
            GlassOptics::physical_default(),
            None,
        ),
        RenderCommand::fill_rect(
            Rect::new(40.0, 24.0, 16.0, 16.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
    ]);
    let c = at(&px, 48, 32);
    assert!(
        c[0] > 240 && c[1] < 15 && c[2] < 15,
        "geometry after physical glass must stay on top (got {c:?})"
    );
}

/// Physical-glass pyramid cache (hit on identical backdrop, miss on
/// change), physical glass inside a full-surface layer, and physical
/// glass after a surface resize (cache cleared, pyramids rebuilt).
#[test]
fn test_software_physical_cache_layer_resize() {
    use bitras_core::lighting::GlassOptics;
    use bitras_core::scene::BlendMode;
    let mut backend = SoftwareBackend::new(96, 64).unwrap();
    let panel = Rect::new(24.0, 16.0, 48.0, 32.0);
    let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
    let mut absorb = GlassOptics::physical_default();
    absorb.absorption_rgb_per_px = [0.02, 0.0, 0.0];
    let at = |px: &[u8], w: usize, x: usize, y: usize| -> [i32; 4] {
        let i = (y * w + x) * 4;
        [
            px[i] as i32,
            px[i + 1] as i32,
            px[i + 2] as i32,
            px[i + 3] as i32,
        ]
    };
    let run = |backend: &mut SoftwareBackend, cmds: &[RenderCommand]| -> Vec<u8> {
        RenderBackend::begin_frame(backend);
        backend.execute(cmds);
        RenderBackend::end_frame(backend);
        backend.pixels().2.to_vec()
    };
    let scene = |c: Color| {
        vec![
            RenderCommand::fill_rect(Rect::new(0.0, 0.0, 96.0, 64.0), c),
            RenderCommand::draw_lit_glass(panel, 0.0, clear, [0.0; 4], absorb, None),
        ]
    };
    let grey = Color::rgba(0.80, 0.80, 0.80, 1.0);
    let px1 = run(&mut backend, &scene(grey));
    assert_eq!(
        backend.phys_backdrop_hits, 0,
        "first frame builds the pyramid"
    );
    assert_eq!(backend.phys_backdrop_cache.len(), 1);
    let px2 = run(&mut backend, &scene(grey));
    assert_eq!(
        backend.phys_backdrop_hits, 1,
        "identical backdrop must hit the pyramid cache"
    );
    assert_eq!(px1, px2, "cache hit must reproduce identical pixels");
    let _ = run(&mut backend, &scene(Color::rgba(0.70, 0.70, 0.70, 1.0)));
    assert_eq!(backend.phys_backdrop_hits, 1, "changed backdrop must miss");
    assert_eq!(backend.phys_backdrop_cache.len(), 2);

    // Physical glass inside a full-surface layer.
    let layer_cmds = vec![
        RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: Default::default(),
        },
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 96.0, 64.0), grey),
        RenderCommand::draw_lit_glass(panel, 0.0, clear, [0.0; 4], absorb, None),
        RenderCommand::PopLayer,
    ];
    let px = run(&mut backend, &layer_cmds);
    let c = at(&px, 96, 48, 32);
    assert!(
        c[0] + 30 < c[2],
        "layered physical absorption must darken R at centre, got {c:?}"
    );
    let corner = at(&px, 96, 4, 4);
    assert!(
        (corner[0] - 204).abs() <= 8 && (corner[2] - 204).abs() <= 8,
        "layer corner must stay backdrop grey, got {corner:?}"
    );

    // Resize clears the cache; physical glass rebuilds at the new size.
    RenderBackend::resize(&mut backend, 128, 96);
    assert!(
        backend.phys_backdrop_cache.is_empty(),
        "resize must drop sized pyramids"
    );
    let px = run(
        &mut backend,
        &[
            RenderCommand::fill_rect(Rect::new(0.0, 0.0, 128.0, 96.0), grey),
            RenderCommand::draw_lit_glass(panel, 0.0, clear, [0.0; 4], absorb, None),
        ],
    );
    let c = at(&px, 128, 48, 32);
    assert!(
        c[0] + 30 < c[2],
        "post-resize physical absorption must darken R at centre, got {c:?}"
    );
    let corner = at(&px, 128, 120, 88);
    assert!(
        (corner[0] - 204).abs() <= 8 && (corner[2] - 204).abs() <= 8,
        "post-resize far corner must stay backdrop grey, got {corner:?}"
    );
}

/// F-124/F-150: named surfaces round-trip through Push/Pop/DrawSurface,
/// and a failed PushSurface is represented by a stack sentinel so its
/// PopSurface is consumed without disturbing an outer surface.
#[test]
fn push_pop_surface_roundtrip_and_failed_push_is_skipped() {
    let mut backend = SoftwareBackend::new(4, 4).expect("backend");
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::PushSurface { slot: 7 },
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 4.0, 4.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
        RenderCommand::PopSurface,
        RenderCommand::DrawSurface { slot: 7 },
    ]);
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (4, 4));
    assert_eq!(&px[0..4], &[0, 255, 0, 255], "surface blits to target");
    assert!(backend.surface_stack.is_empty());

    // Simulate an allocation failure at PushSurface: the failure sentinel
    // must make the matching PopSurface a no-op.
    backend.surface_stack.push(None);
    let before = backend.pixmap.data().to_vec();
    backend.pop_surface();
    assert!(backend.surface_stack.is_empty());
    assert_eq!(backend.pixmap.data(), before.as_slice());
}
