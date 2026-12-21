//! part2 split part 1 (WP-19 pure move).

use super::*;

#[test]
fn test_webgpu_draw_shadow_emits_verts() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[RenderCommand::draw_shadow(
        Rect::new(10.0, 10.0, 50.0, 50.0),
        bitras_core::scene::Shadow {
            color: Color::rgba(0.0, 0.0, 0.0, 0.5),
            blur_radius: 4.0,
            style: bitras_core::scene::MaskStyle::Normal,
            offset: (2.0, 2.0),
        },
    )]);
    assert!(
        !backend.vertices.is_empty(),
        "draw_shadow should emit vertices"
    );
}

#[test]
fn test_webgpu_flatten_path_empty() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let path = Path2D::new();
    let points = WebGpuBackend::flatten_path(&path);
    assert!(points.is_empty());
}

#[test]
fn test_webgpu_flatten_path_with_curves() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0);
    path.quad_to(50.0, 0.0, 50.0, 50.0);
    path.cubic_to(50.0, 80.0, 20.0, 100.0, 0.0, 100.0);
    path.close();
    let points = WebGpuBackend::flatten_path(&path);
    assert!(points.len() > 10, "curves should produce many points");
}

#[test]
fn test_webgpu_empty_path_no_verts() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let path = Path2D::new();
    let mut backend = WebGpuBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[RenderCommand::fill_path(
        path,
        Color::rgba(1.0, 0.0, 0.0, 1.0),
        bitras_core::scene::ClipRule::NonZero,
    )]);
    assert!(
        backend.vertices.is_empty(),
        "empty path should emit no vertices"
    );
}

/// Even-odd must cut the inner ring even when both rects wind the same
/// way; non-zero keeps it filled, and cuts it only when the inner ring is
/// wound backwards.
#[test]
fn test_webgpu_fill_path_honors_rule_and_holes() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    fn covered(vertices: &[f32], stride: usize, px: f32, py: f32) -> bool {
        for tri in vertices.chunks_exact(stride * 3) {
            let ax = tri[0];
            let ay = tri[1];
            let bx = tri[stride];
            let by = tri[stride + 1];
            let cx = tri[stride * 2];
            let cy = tri[stride * 2 + 1];
            let d1 = (px - bx) * (ay - by) - (ax - bx) * (py - by);
            let d2 = (px - cx) * (by - cy) - (bx - cx) * (py - cy);
            let d3 = (px - ax) * (cy - ay) - (cx - ax) * (py - ay);
            let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
            let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
            if !(neg && pos) {
                return true;
            }
        }
        false
    }

    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let mut ring = Path2D::new();
    ring.add_rect(Rect::new(16.0, 8.0, 64.0, 48.0));
    ring.add_rect(Rect::new(32.0, 20.0, 32.0, 24.0));

    let mut backend = WebGpuBackend::new(96, 64);
    backend.emit_fill_path_verts(&ring, &red, ClipRule::EvenOdd);
    assert!(covered(&backend.vertices, 8, 20.0, 32.0), "even-odd body");
    assert!(!covered(&backend.vertices, 8, 48.0, 32.0), "even-odd hole");

    backend.vertices.clear();
    backend.emit_fill_path_verts(&ring, &red, ClipRule::NonZero);
    assert!(
        covered(&backend.vertices, 8, 48.0, 32.0),
        "non-zero same winding fills"
    );

    let mut cut = Path2D::new();
    cut.add_rect(Rect::new(16.0, 8.0, 64.0, 48.0));
    cut.move_to(32.0, 20.0)
        .line_to(32.0, 44.0)
        .line_to(64.0, 44.0)
        .line_to(64.0, 20.0)
        .close();
    backend.vertices.clear();
    backend.emit_fill_path_verts(&cut, &red, ClipRule::NonZero);
    assert!(covered(&backend.vertices, 8, 20.0, 32.0), "non-zero body");
    assert!(
        !covered(&backend.vertices, 8, 48.0, 32.0),
        "non-zero opposite winding cuts"
    );
}

/// DrawImage used to emit a solid white rect. A registered red image must
/// sample as red, scale into the destination rect, and leave everything
/// outside it fully transparent.
#[test]
fn test_webgpu_draw_image_samples_red_and_leaves_transparency() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = WebGpuBackend::new(24, 24);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP draw_image_samples_red: WebGPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id = register_image(2, 2, [255u8, 0, 0, 255].repeat(4)).expect("valid test image");
    backend.begin_frame();
    backend.execute(&[RenderCommand::draw_image(
        Rect::new(4.0, 4.0, 12.0, 12.0),
        ImageHandle(id),
        1.0,
    )]);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    let (r, g, b, a) = at(10, 10);
    assert!(
        r > 200 && g < 60 && b < 60 && a > 200,
        "image centre must be red: ({r},{g},{b},{a})"
    );
    assert_eq!(at(2, 2).3, 0, "outside top-left must stay transparent");
    assert_eq!(
        at(20, 20).3,
        0,
        "outside bottom-right must stay transparent"
    );
    unregister_image(id);
}

/// The quad must map texture space onto the destination rect with the
/// top-left texel at the top-left corner (no vertical flip, no stretch of
/// only one quadrant).
#[test]
fn test_webgpu_draw_image_quadrant_orientation() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = WebGpuBackend::new(32, 32);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP draw_image_quadrant_orientation: WebGPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16 {
        for x in 0..16 {
            let px = match (x < 8, y < 8) {
                (true, true) => [255, 0, 0, 255],     // TL red
                (false, true) => [0, 255, 0, 255],    // TR green
                (true, false) => [0, 0, 255, 255],    // BL blue
                (false, false) => [255, 255, 0, 255], // BR yellow
            };
            rgba.extend_from_slice(&px);
        }
    }
    let id = register_image(16, 16, rgba).expect("valid test image");
    backend.begin_frame();
    backend.execute(&[RenderCommand::draw_image(
        Rect::new(0.0, 0.0, 32.0, 32.0),
        ImageHandle(id),
        1.0,
    )]);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (
            px[i] as i32,
            px[i + 1] as i32,
            px[i + 2] as i32,
            px[i + 3] as i32,
        )
    };
    let near = |got: (i32, i32, i32, i32), want: (i32, i32, i32, i32)| {
        (0..4).all(|c| {
            let g = match c {
                0 => got.0,
                1 => got.1,
                2 => got.2,
                _ => got.3,
            };
            let wv = match c {
                0 => want.0,
                1 => want.1,
                2 => want.2,
                _ => want.3,
            };
            (g - wv).abs() <= 8
        })
    };
    assert!(
        near(at(8, 8), (255, 0, 0, 255)),
        "TL must be red: {:?}",
        at(8, 8)
    );
    assert!(
        near(at(24, 8), (0, 255, 0, 255)),
        "TR must be green: {:?}",
        at(24, 8)
    );
    assert!(
        near(at(8, 24), (0, 0, 255, 255)),
        "BL must be blue: {:?}",
        at(8, 24)
    );
    assert!(
        near(at(24, 24), (255, 255, 0, 255)),
        "BR must be yellow: {:?}",
        at(24, 24)
    );
    unregister_image(id);
}

/// Opacity is premultiplied and a missing handle draws nothing. The old
/// placeholder failed both: opacity was ignored and misses were white.
#[test]
fn test_webgpu_draw_image_opacity_and_missing_handle() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = WebGpuBackend::new(24, 24);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP draw_image_opacity_and_missing: WebGPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id = register_image(2, 2, [255u8, 0, 0, 255].repeat(4)).expect("valid test image");
    backend.begin_frame();
    backend.execute(&[RenderCommand::draw_image(
        Rect::new(0.0, 0.0, 12.0, 12.0),
        ImageHandle(id),
        0.5,
    )]);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    let (r, _g, _b, a) = at(6, 6);
    assert!(
        (100..=155).contains(&a),
        "50% image alpha must be ~128: {a}"
    );
    assert!(
        (r as i32 - a as i32).abs() <= 4,
        "premultiplied red must track alpha: r={r} a={a}"
    );

    backend.begin_frame();
    backend.execute(&[RenderCommand::draw_image(
        Rect::new(0.0, 0.0, 24.0, 24.0),
        ImageHandle(u64::MAX),
        1.0,
    )]);
    backend.end_frame();
    let (_, _, px) = backend.pixels();
    assert!(
        px.as_chunks::<4>().0.iter().all(|p| p[3] == 0),
        "a missing image handle must draw nothing, not a white rect"
    );
    unregister_image(id);
}

/// The image is a command in the stream: later opaque geometry must cover
/// it, and earlier geometry must stay underneath it.
#[test]
fn test_webgpu_draw_image_painter_order() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = WebGpuBackend::new(24, 24);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP draw_image_painter_order: WebGPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id = register_image(2, 2, [255u8, 0, 0, 255].repeat(4)).expect("valid test image");
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 24.0, 24.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
        RenderCommand::draw_image(Rect::new(0.0, 0.0, 24.0, 24.0), ImageHandle(id), 1.0),
        RenderCommand::fill_rect(
            Rect::new(12.0, 0.0, 12.0, 24.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
    ]);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    let (r, g, b, _) = at(6, 12);
    assert!(
        r > 200 && g < 60 && b < 60,
        "image must cover the blue fill: ({r},{g},{b})"
    );
    let (r, g, b, _) = at(18, 12);
    assert!(
        g > 200 && r < 60 && b < 60,
        "later fill must cover the image: ({r},{g},{b})"
    );
    unregister_image(id);
}

/// A clip set before the image must cut it exactly like vector geometry.
#[test]
fn test_webgpu_draw_image_respects_clip() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = WebGpuBackend::new(24, 24);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP draw_image_respects_clip: WebGPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id = register_image(24, 24, [255u8, 0, 0, 255].repeat(24 * 24)).expect("valid test image");
    let mut clip = Path2D::new();
    clip.add_rect(Rect::new(0.0, 0.0, 12.0, 24.0));
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::set_clip_path(clip, ClipRule::NonZero),
        RenderCommand::draw_image(Rect::new(0.0, 0.0, 24.0, 24.0), ImageHandle(id), 1.0),
        RenderCommand::reset_clip_path(),
    ]);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    let inside = at(6, 12);
    assert!(
        inside.0 > 200 && inside.3 > 200,
        "inside the clip must sample the image: {inside:?}"
    );
    assert_eq!(at(18, 12).3, 0, "outside the clip must stay transparent");
    unregister_image(id);
}

/// DrawTextRun used to emit a solid rect. Real glyphs must ink a
/// substantial minority of the run box while leaving most of it
/// background-coloured; a placeholder rect inks the whole box.
#[test]
fn test_webgpu_draw_text_run_renders_glyphs_not_a_solid_rect() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = WebGpuBackend::new(240, 96);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP draw_text_run_renders_glyphs: WebGPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let bg = Color::rgba(0.08, 0.08, 0.12, 1.0);
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 240.0, 96.0), bg),
        RenderCommand::DrawTextRun {
            text: "Hello WebGPU".to_string(),
            rect: Rect::new(0.0, 0.0, 240.0, 96.0),
            font: FontDescriptor {
                family: "sans-serif".to_string(),
                weight: 400,
                style: 0,
                features: Vec::new(),
                variations: Vec::new(),
                stretch: 5,
            },
            font_size: 32.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: TextAlign::Center,
            vertical_align: VerticalAlign::Center,
            direction: TextDirection::Ltr,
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
    ]);
    backend.end_frame();

    let (w, h, px) = backend.pixels();
    let bg8 = bg.to_rgba8();
    let bg_rgb = (bg8.0 as i32, bg8.1 as i32, bg8.2 as i32);
    let mut ink = 0usize;
    let mut clear = 0usize;
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = (y * w as usize + x) * 4;
            let dr = (px[i] as i32 - bg_rgb.0).abs();
            let dg = (px[i + 1] as i32 - bg_rgb.1).abs();
            let db = (px[i + 2] as i32 - bg_rgb.2).abs();
            if dr + dg + db > 8 {
                ink += 1;
            } else {
                clear += 1;
            }
        }
    }
    let total = w as usize * h as usize;
    assert!(ink > 100, "text must ink real glyph pixels, got {ink}");
    assert!(
        clear > total * 6 / 10,
        "glyph text must leave most of the run box clear (clear={clear}/{total})"
    );
}

/// Regression: the glyph cache used to key only (font, glyph, size), so
/// a bold run reused the regular mask and two subpixel phases shared one
/// atlas entry. Drawing the same glyph at two weights and two phases must
/// produce three distinct entries.
#[test]
fn test_webgpu_text_cache_separates_weight_and_subpixel() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = WebGpuBackend::new(96, 48);
    let draw = |backend: &mut WebGpuBackend, weight: u16, x: f32| {
        backend.execute(&[RenderCommand::DrawTextRun {
            text: "H".to_string(),
            rect: Rect::new(x, 0.0, 96.0, 48.0),
            font: FontDescriptor {
                family: "sans-serif".to_string(),
                weight,
                style: 0,
                features: Vec::new(),
                variations: Vec::new(),
                stretch: 5,
            },
            font_size: 32.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::Ltr,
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
    };

    backend.begin_frame();
    draw(&mut backend, 400, 10.0);
    draw(&mut backend, 700, 10.0);
    draw(&mut backend, 400, 10.75);

    assert_eq!(
        backend.text.glyph_cache.len(),
        3,
        "weight and subpixel phase must each own an atlas entry"
    );
    let keys: Vec<_> = backend.text.glyph_cache.keys().copied().collect();
    assert!(
        keys.iter()
            .any(|k| k.font_weight == cosmic_text::Weight(700)),
        "bold key missing: {keys:?}"
    );
    assert!(
        keys.iter()
            .any(|k| k.font_weight == cosmic_text::Weight(400)
                && k.x_bin == cosmic_text::SubpixelBin::Three),
        "fractional key missing: {keys:?}"
    );
}

/// Pixel-level proof for the same contract: moving the pen by 0.75px
/// must move the ink by ~0.75px. If the fractional pen is added on top
/// of the mask that already baked it in, the ink moves ~1.5px.
#[test]
fn test_webgpu_text_subpixel_shift_is_not_doubled_in_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = WebGpuBackend::new(96, 48);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP subpixel_pixels: WebGPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }

    fn ink_centroid_x(backend: &mut WebGpuBackend, x: f32) -> f64 {
        backend.begin_frame();
        backend.execute(&[
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 96.0, 48.0),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::DrawTextRun {
                text: "H".to_string(),
                rect: Rect::new(x, 0.0, 96.0, 48.0),
                font: FontDescriptor {
                    family: "sans-serif".to_string(),
                    weight: 400,
                    style: 0,
                    features: Vec::new(),
                    variations: Vec::new(),
                    stretch: 5,
                },
                font_size: 32.0,
                color: Color::rgba(1.0, 1.0, 1.0, 1.0),
                horizontal_align: TextAlign::Left,
                vertical_align: VerticalAlign::Top,
                direction: TextDirection::Ltr,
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
        ]);
        backend.end_frame();
        let (w, h, px) = backend.pixels();
        let mut sum = 0.0f64;
        let mut weight = 0.0f64;
        for y in 0..h as usize {
            for x in 0..w as usize {
                let i = (y * w as usize + x) * 4;
                let lum = (px[i] as f64 + px[i + 1] as f64 + px[i + 2] as f64) / 3.0;
                if lum > 32.0 {
                    sum += x as f64 * lum;
                    weight += lum;
                }
            }
        }
        assert!(weight > 0.0, "the run must ink pixels");
        sum / weight
    }

    let base = ink_centroid_x(&mut backend, 10.0);
    let shifted = ink_centroid_x(&mut backend, 10.75);
    let delta = shifted - base;
    eprintln!("[proof] WebGPU subpixel ink shift = {delta:.3}px (expected ~0.75)");
    assert!(
        (0.35..1.15).contains(&delta),
        "0.75px pen move must move ink by ~0.75px, got {delta:.3}px"
    );
}

/// D11: a static text run must be shaped once, then reused in later
/// frames (GPU backends used to re-shape every run every frame).
#[test]
fn test_webgpu_static_text_reuses_shaped_layout() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = WebGpuBackend::new(96, 48);
    let draw = |backend: &mut WebGpuBackend| {
        backend.execute(&[RenderCommand::DrawTextRun {
            text: "Static label".to_string(),
            rect: Rect::new(0.0, 0.0, 96.0, 48.0),
            font: FontDescriptor {
                family: "sans-serif".to_string(),
                weight: 400,
                style: 0,
                features: Vec::new(),
                variations: Vec::new(),
                stretch: 5,
            },
            font_size: 20.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::Ltr,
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
    };

    backend.begin_frame();
    draw(&mut backend);
    assert_eq!(backend.text.layout_cache_misses, 1, "first run must shape");
    assert_eq!(backend.text.layout_cache_hits, 0);
    assert_eq!(backend.text.layout_cache.entries.len(), 1);
    assert!(
        !backend.text.text_vertices.is_empty(),
        "shaped run must emit glyph quads"
    );

    backend.begin_frame();
    draw(&mut backend);
    assert_eq!(
        backend.text.layout_cache_hits, 1,
        "second identical frame must reuse the shaped layout"
    );
    assert_eq!(backend.text.layout_cache_misses, 0);
    assert!(
        !backend.text.text_vertices.is_empty(),
        "cached layout must still emit glyph quads"
    );
}

/// Regression: the mask is rasterized with its subpixel phase baked in,
/// so the quad must start at the integer pen returned by `CacheKey` plus
/// the mask's own bearing. The old code used `abs_x + bearing`, applying
/// the fraction a second time.
#[test]
fn test_webgpu_text_quad_uses_integer_pen_and_own_bearing() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = WebGpuBackend::new(96, 48);
    backend.begin_frame();
    backend.execute(&[RenderCommand::DrawTextRun {
        text: "H".to_string(),
        rect: Rect::new(10.75, 0.0, 96.0, 48.0),
        font: FontDescriptor {
            family: "sans-serif".to_string(),
            weight: 400,
            style: 0,
            features: Vec::new(),
            variations: Vec::new(),
            stretch: 5,
        },
        font_size: 32.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: TextDirection::Ltr,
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

    let entry = *backend.text.glyph_cache.values().next().unwrap();
    let quad_x = backend.text.text_vertices[0];
    assert!(
        (quad_x - (10.0 + entry.left as f32)).abs() < 0.01,
        "quad must start at integer pen + bearing: quad={quad_x}, entry={entry:?}"
    );
    assert!(
        (quad_x - (10.75 + entry.left as f32)).abs() > 0.5,
        "fractional pen must not be added on top of the baked mask phase"
    );
}

/// Text used to be a final overlay: a later opaque image could never
/// cover it because the end-of-frame text pass ran after every event.
#[test]
fn test_webgpu_text_obeys_painter_order_with_later_image() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::{FontDescriptor, ImageHandle};
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = WebGpuBackend::new(120, 60);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP text_painter_order: WebGPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id =
        register_image(120, 60, [0u8, 0, 255, 255].repeat(120 * 60)).expect("valid test image");
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::DrawTextRun {
            text: "COVERED".to_string(),
            rect: Rect::new(0.0, 0.0, 120.0, 60.0),
            font: FontDescriptor {
                family: "sans-serif".to_string(),
                weight: 400,
                style: 0,
                features: Vec::new(),
                variations: Vec::new(),
                stretch: 5,
            },
            font_size: 36.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: TextAlign::Center,
            vertical_align: VerticalAlign::Center,
            direction: TextDirection::Ltr,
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
        RenderCommand::draw_image(Rect::new(0.0, 0.0, 120.0, 60.0), ImageHandle(id), 1.0),
    ]);
    backend.end_frame();

    let (w, h, px) = backend.pixels();
    let mut leaked = 0usize;
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = (y * w as usize + x) * 4;
            let (r, g, b, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
            if a < 200 || r > 40 || g > 40 || b < 200 {
                leaked += 1;
            }
        }
    }
    assert_eq!(
        leaked, 0,
        "later opaque image must cover the text; {leaked} pixels leaked"
    );
    unregister_image(id);
}

/// F-134 (F-01): 9 nested clips ignore the 9th but the frame
/// continues (draws after the deep clip and after reset land).
#[test]
fn test_webgpu_deep_clip_continues_frame() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP deep_clip_continues: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut cmds = vec![RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )];
    for _ in 0..9 {
        cmds.push(RenderCommand::set_clip_path(
            rect_path(0.0, 0.0, 60.0, 40.0),
            bitras_core::scene::ClipRule::NonZero,
        ));
    }
    cmds.push(RenderCommand::fill_rect(
        Rect::new(25.0, 15.0, 10.0, 10.0),
        Color::rgba(0.0, 1.0, 0.0, 1.0),
    ));
    cmds.push(RenderCommand::ResetClipPath);
    cmds.push(RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 5.0, 5.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
    ));
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };
    let c = at(30, 20);
    assert!(
        c.1 > 180 && c.0 < 80,
        "green after deep clip must land: {c:?}"
    );
    let corner = at(2, 2);
    assert!(
        corner.2 > 180 && corner.0 < 80,
        "blue after reset must land: {corner:?}"
    );
}

/// A clip active when the run is issued must cut its glyphs even when the
/// clip is reset before the frame ends. The old final text pass used the
/// final depth (0 after reset), so text escaped its clip.
#[test]
fn test_webgpu_text_uses_clip_at_record_time() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = WebGpuBackend::new(160, 64);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP text_clip_at_record: WebGPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut clip = Path2D::new();
    clip.add_rect(Rect::new(0.0, 0.0, 80.0, 64.0));
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 160.0, 64.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::set_clip_path(clip, ClipRule::NonZero),
        RenderCommand::DrawTextRun {
            text: "WWWWWWWWWWWW".to_string(),
            rect: Rect::new(0.0, 0.0, 160.0, 64.0),
            font: FontDescriptor {
                family: "sans-serif".to_string(),
                weight: 400,
                style: 0,
                features: Vec::new(),
                variations: Vec::new(),
                stretch: 5,
            },
            font_size: 28.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Center,
            direction: TextDirection::Ltr,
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
        RenderCommand::reset_clip_path(),
    ]);
    backend.end_frame();

    let (w, h, px) = backend.pixels();
    let (mut left, mut right) = (0usize, 0usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = (y * w as usize + x) * 4;
            if px[i] > 100 || px[i + 1] > 100 || px[i + 2] > 100 {
                if x < 80 {
                    left += 1;
                } else {
                    right += 1;
                }
            }
        }
    }
    assert!(left > 50, "clipped text must ink the left half, got {left}");
    assert_eq!(
        right, 0,
        "text must not escape its clip after reset, got {right} right-half pixels"
    );
}
/// D5: PushTransform must rotate the recorded image quad corners.
#[test]
fn test_push_transform_rotates_image_quad() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let id = register_image(2, 2, [255u8, 0, 0, 255].repeat(4)).expect("valid test image");
    let mut backend = WebGpuBackend::new(120, 120);
    backend.begin_frame();
    // 90 deg about (50, 30): +x -> +y.
    let m = [
        0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 80.0, -20.0, 0.0, 1.0,
    ];
    backend.execute(&[
        RenderCommand::push_transform(m),
        RenderCommand::draw_image(Rect::new(30.0, 25.0, 40.0, 10.0), ImageHandle(id), 1.0),
        RenderCommand::pop_transform(),
    ]);
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    for v in backend.image_vertices.as_chunks::<8>().0.iter() {
        min_x = min_x.min(v[0]);
        max_x = max_x.max(v[0]);
        min_y = min_y.min(v[1]);
        max_y = max_y.max(v[1]);
    }
    unregister_image(id);
    let verts: Vec<_> = backend.image_vertices.as_chunks::<8>().0.iter().collect();
    // 90 deg maps the TL->TR edge from horizontal to vertical. A
    // diagonal-only AABB would keep it horizontal.
    assert!(
        (verts[0][0] - verts[1][0]).abs() < 1e-4,
        "rotated TL->TR edge must be vertical: {:?} -> {:?}",
        &verts[0][..2],
        &verts[1][..2]
    );
    assert!(
        max_y - min_y > (max_x - min_x) * 2.0,
        "rotated 40x10 quad must be tall, got {}x{}",
        max_x - min_x,
        max_y - min_y
    );
}
