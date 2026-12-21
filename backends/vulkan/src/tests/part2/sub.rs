//! part2 split part 1 (WP-19 pure move).

use super::*;

/// Regression: the mask is rasterized with its subpixel phase baked in,
/// so the quad must start at the integer pen returned by `CacheKey` plus
/// the mask's own bearing. The old code used `abs_x + bearing`, applying
/// the fraction a second time.
#[test]
fn test_vulkan_text_quad_uses_integer_pen_and_own_bearing() {
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = VulkanBackend::new(96, 48);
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

/// Pixel-level proof: moving the pen by 0.75px must move the ink by
/// ~0.75px. Adding the fractional pen on top of the mask that already
/// baked it in would move it ~1.5px.
#[test]
fn test_vulkan_text_subpixel_shift_is_not_doubled_in_pixels() {
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = VulkanBackend::new(96, 48);
    if let Err(e) = backend.init() {
        eprintln!("SKIP subpixel_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }

    fn ink_centroid_x(backend: &mut VulkanBackend, x: f32) -> f64 {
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
    eprintln!("[proof] Vulkan subpixel ink shift = {delta:.3}px (expected ~0.75)");
    assert!(
        (0.35..1.15).contains(&delta),
        "0.75px pen move must move ink by ~0.75px, got {delta:.3}px"
    );
}

/// End-to-end: render two text lines + a filled keycap on a dark
/// background, write a PNG screenshot to /tmp. Produces visual
/// evidence that text (not placeholder rects) is drawn by the
/// Vulkan pipeline on the live GPU.
#[test]
fn test_vulkan_text_screenshot_png() {
    let mut backend = VulkanBackend::new(480, 120);
    if let Err(e) = backend.init() {
        eprintln!("SKIP text_screenshot_png: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }

    backend.begin_frame();
    backend.execute(&[
        // Dark background
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 480.0, 120.0),
            Color::rgba(0.08, 0.08, 0.12, 1.0),
        ),
        // Rounded keycap behind text
        RenderCommand::fill_rect(
            Rect::new(16.0, 10.0, 200.0, 44.0),
            Color::rgba(0.22, 0.22, 0.28, 1.0),
        ),
    ]);

    // White label on keycap
    backend.execute(&[RenderCommand::DrawTextRun {
        text: "Hello Vulkan 1234567890".to_string(),
        rect: Rect::new(16.0, 10.0, 200.0, 44.0),
        font: bitras_core::resources::handle::FontDescriptor {
            family: "sans-serif".to_string(),
            weight: 400,
            style: 0,
            features: Vec::new(),
            variations: Vec::new(),
            stretch: 5,
        },
        font_size: 28.0,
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
    }]);

    // Yellow monospace text at bottom
    backend.execute(&[RenderCommand::DrawTextRun {
        text: "bitras vulkan G11b".to_string(),
        rect: Rect::new(16.0, 70.0, 440.0, 36.0),
        font: bitras_core::resources::handle::FontDescriptor {
            family: "monospace".to_string(),
            weight: 700,
            style: 0,
            features: Vec::new(),
            variations: Vec::new(),
            stretch: 5,
        },
        font_size: 22.0,
        color: Color::rgba(1.0, 0.9, 0.3, 1.0),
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
    }]);

    let text_verts = backend.text.text_vertices.len();
    let color_verts = backend.vertices.len();
    let atlas_w = backend.text.atlas.w;
    let atlas_h = backend.text.atlas.h;
    let atlas_nonzero = backend.text.atlas.data.iter().filter(|&&b| b != 0).count();
    let atlas_dirty = backend.text.atlas.dirty.len();

    backend.end_frame();

    let (w, h, pixels) = backend.pixels();
    let non_zero = pixels.iter().filter(|&&b| b != 0).count();
    let total = w as usize * h as usize * 4;

    // Sample key pixel regions: top-left bg, keycap center.
    let sample = |x: usize, y: usize| -> [u8; 4] {
        let idx = (y * w as usize + x) * 4;
        [
            pixels[idx],
            pixels[idx + 1],
            pixels[idx + 2],
            pixels[idx + 3],
        ]
    };
    let bg_px = sample(240, 5);
    let keycap_px = sample(116, 32);
    // Region scans: count pixels that differ from the dark background in
    // the keycap band (y=10..54) and the yellow text band (y=70..106).
    let diff_count = |x0: usize, x1: usize, y0: usize, y1: usize| -> usize {
        (y0..y1)
            .map(|y| {
                (x0..x1)
                    .filter(|&x| {
                        let p = sample(x, y);
                        p[0].abs_diff(bg_px[0]) as u32
                            + p[1].abs_diff(bg_px[1]) as u32
                            + p[2].abs_diff(bg_px[2]) as u32
                            > 8
                    })
                    .count()
            })
            .sum()
    };
    let keycap_nondiff = diff_count(16, 216, 10, 54);
    let yellowtext_nondiff = diff_count(16, 456, 70, 106);

    eprintln!("[diag] color_verts={color_verts} text_verts={text_verts}");
    eprintln!(
        "[diag] atlas={atlas_w}x{atlas_h} nonzero={atlas_nonzero} dirty_regions={atlas_dirty}"
    );
    eprintln!("[diag] bg_px={bg_px:?} keycap_px={keycap_px:?}");
    eprintln!("[diag] frame {w}x{h} nonzero={non_zero}/{total}");
    eprintln!("[diag] nondiff px: keycap={keycap_nondiff} yellowtext={yellowtext_nondiff}");
    let bg_expected = Color::rgba(0.08, 0.08, 0.12, 1.0).to_rgba8();
    assert_eq!(
        (bg_px[0], bg_px[1], bg_px[2], bg_px[3]),
        bg_expected,
        "background must be the dark base color"
    );
    assert_ne!(
        keycap_px, bg_px,
        "keycap fill must be visible over background"
    );
    assert!(
        keycap_nondiff > 500,
        "keycap region must be substantially filled ({keycap_nondiff})"
    );
    assert!(
        yellowtext_nondiff > 50,
        "yellow text must render real glyphs ({yellowtext_nondiff})"
    );

    let path = std::path::Path::new("/tmp/bitras-vulkan-text.png");
    let file = std::fs::File::create(path).expect("create png");
    let writer = &mut std::io::BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut stream = encoder.write_header().unwrap();
    stream.write_image_data(&pixels).unwrap();
    eprintln!("[vulkan text screenshot] {w}x{h} -> {path:?}  ({non_zero} non-zero bytes)");
}

#[test]
fn test_vulkan_backend_surface_trait() {
    // G12 mirror: VulkanBackend must be usable purely through the
    // BackendSurface trait (the iced compositor holds Box<dyn BackendSurface>).
    let mut concrete = VulkanBackend::new(64, 48);
    if let Err(e) = concrete.init() {
        eprintln!("SKIP test_vulkan_backend_surface_trait: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut boxed: Box<dyn BackendSurface> = Box::new(concrete);
    boxed.load_font_data(&[0u8; 0]); // no-op font load must not panic
    assert_eq!(boxed.name(), "BITRAS Render (Vulkan)");
    boxed.begin_frame();
    boxed.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 32.0, 32.0),
        Color::rgba(0.1, 0.2, 0.3, 1.0),
    )]);
    boxed.end_frame();

    let mut rgba = vec![0u8; 64 * 48 * 4];
    assert!(boxed.copy_framebuffer(&mut rgba), "frame copy must succeed");
    assert!(
        rgba.iter().any(|&b| b != 0),
        "copied frame must be non-zero"
    );

    // PNG encode path (encode_frame_png) must yield a valid header.
    let png = boxed.encode_frame_png().expect("png encode must succeed");
    assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G'], "PNG magic");

    // Offscreen surface at a different size must init a fresh pipe.
    let offscreen = boxed
        .new_offscreen(20, 20)
        .expect("offscreen vulkan surface");
    assert_eq!(offscreen.surface_size(), (20, 20));

    let _timing = boxed.take_frame_timing();
}

/// Even-odd must cut the inner ring even when both rects wind the same
/// way; non-zero keeps it filled, and cuts it only when the inner ring is
/// wound backwards.
#[test]
fn test_vulkan_fill_path_honors_rule_and_holes() {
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

    let mut backend = VulkanBackend::new(96, 64);
    backend.emit_fill_path_verts(&ring, &red, ClipRule::EvenOdd);
    assert!(covered(&backend.vertices, 9, 20.0, 32.0), "even-odd body");
    assert!(!covered(&backend.vertices, 9, 48.0, 32.0), "even-odd hole");

    backend.vertices.clear();
    backend.emit_fill_path_verts(&ring, &red, ClipRule::NonZero);
    assert!(
        covered(&backend.vertices, 9, 48.0, 32.0),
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
    assert!(covered(&backend.vertices, 9, 20.0, 32.0), "non-zero body");
    assert!(
        !covered(&backend.vertices, 9, 48.0, 32.0),
        "non-zero opposite winding cuts"
    );
}

/// DrawImage used to emit a solid white rect. A registered red image must
/// sample as red, scale into the destination rect, and leave everything
/// outside it fully transparent.
#[test]
fn test_vulkan_draw_image_samples_red_and_leaves_transparency() {
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = VulkanBackend::new(24, 24);
    if let Err(e) = backend.init() {
        eprintln!("SKIP draw_image_samples_red: Vulkan init failed ({e})");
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
fn test_vulkan_draw_image_quadrant_orientation() {
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = VulkanBackend::new(32, 32);
    if let Err(e) = backend.init() {
        eprintln!("SKIP draw_image_quadrant_orientation: Vulkan init failed ({e})");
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
fn test_vulkan_draw_image_opacity_and_missing_handle() {
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = VulkanBackend::new(24, 24);
    if let Err(e) = backend.init() {
        eprintln!("SKIP draw_image_opacity_and_missing: Vulkan init failed ({e})");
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
fn test_vulkan_draw_image_painter_order() {
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = VulkanBackend::new(24, 24);
    if let Err(e) = backend.init() {
        eprintln!("SKIP draw_image_painter_order: Vulkan init failed ({e})");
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
fn test_vulkan_draw_image_respects_clip() {
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let mut backend = VulkanBackend::new(24, 24);
    if let Err(e) = backend.init() {
        eprintln!("SKIP draw_image_respects_clip: Vulkan init failed ({e})");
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

/// Text used to be a final overlay: a later opaque image could never
/// cover it because the end-of-frame text pass ran after every event.
#[test]
fn test_vulkan_text_obeys_painter_order_with_later_image() {
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::{FontDescriptor, ImageHandle};
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = VulkanBackend::new(120, 60);
    if let Err(e) = backend.init() {
        eprintln!("SKIP text_painter_order: Vulkan init failed ({e})");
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
fn test_vulkan_deep_clip_continues_frame() {
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP deep_clip_continues: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut cmds = vec![RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )];
    // 17 nested rects, each inset by one pixel. The old 8-level cap
    // dropped the 9th..17th, so a pixel inside the first eight but
    // outside the seventeenth would have been painted green.
    for i in 0..17 {
        let inset = i as f32;
        cmds.push(RenderCommand::set_clip_path(
            rect_path(inset, inset, 60.0 - 2.0 * inset, 40.0 - 2.0 * inset),
            bitras_core::scene::ClipRule::NonZero,
        ));
    }
    cmds.push(RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 60.0, 40.0),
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
    let excluded = at(30, 12);
    assert!(
        excluded.0 > 180 && excluded.1 < 80,
        "the 17th clip must exclude y=12 (old cap stopped at 8): {excluded:?}"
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
fn test_vulkan_text_uses_clip_at_record_time() {
    use bitras_core::resources::handle::FontDescriptor;
    use bitras_core::scene::{TextAlign, TextDirection, VerticalAlign};

    let mut backend = VulkanBackend::new(160, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP text_clip_at_record: Vulkan init failed ({e})");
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
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let id = register_image(2, 2, [255u8, 0, 0, 255].repeat(4)).expect("valid test image");
    let mut backend = VulkanBackend::new(120, 120);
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
    for v in backend.image_vertices.as_chunks::<9>().0.iter() {
        min_x = min_x.min(v[0]);
        max_x = max_x.max(v[0]);
        min_y = min_y.min(v[1]);
        max_y = max_y.max(v[1]);
    }
    unregister_image(id);
    let verts: Vec<_> = backend.image_vertices.as_chunks::<9>().0.iter().collect();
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

/// F-226 (eval D-12): PushTransform with a projective row warps
/// the recorded image quad (corners divided by w): the edge
/// nearer the viewer (smaller w) spans wider than the far edge.
#[test]
fn test_push_perspective_warps_image_quad() {
    use bitras_core::image_store::{register_image, unregister_image};
    use bitras_core::resources::handle::ImageHandle;

    let id = register_image(2, 2, [255u8, 0, 0, 255].repeat(4)).expect("valid test image");
    let mut backend = VulkanBackend::new(120, 120);
    backend.begin_frame();
    // w = 0.02*y + 0.4: top edge (y=25, w=0.9) magnifies, bottom
    // edge (y=35, w=1.1) shrinks -- a perspective trapezoid.
    let m = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.02, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.4,
    ];
    backend.execute(&[
        RenderCommand::push_transform(m),
        RenderCommand::draw_image(Rect::new(30.0, 25.0, 40.0, 10.0), ImageHandle(id), 1.0),
        RenderCommand::pop_transform(),
    ]);
    unregister_image(id);
    let verts: Vec<_> = backend.image_vertices.as_chunks::<9>().0.iter().collect();
    let xs_at = |y_lo: f32, y_hi: f32| -> f32 {
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        for v in &verts {
            if v[1] >= y_lo && v[1] <= y_hi {
                lo = lo.min(v[0]);
                hi = hi.max(v[0]);
            }
        }
        hi - lo
    };
    let top_w = xs_at(20.0, 29.0);
    let bot_w = xs_at(30.0, 40.0);
    assert!(
        top_w > bot_w * 1.1,
        "perspective near edge must span wider ({top_w}) than far edge ({bot_w})"
    );
}
