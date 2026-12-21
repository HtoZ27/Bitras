//! SVG raster/filter tests, part 3 (split from `tests.rs`, WP-19 pure move).

use super::*;

#[test]
fn test_pixels_trait_method() {
    use bitras_core::backend::RenderBackend;

    let mut backend = SoftwareBackend::new(50, 50).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 50.0, 50.0),
            Color::rgba(0.5, 0.5, 0.5, 1.0),
        )],
    );
    RenderBackend::end_frame(&mut backend);

    // Test the trait method
    let (w, h, data) = RenderBackend::pixels(&backend);
    assert_eq!(w, 50);
    assert_eq!(h, 50);
    assert_eq!(data.len(), 50 * 50 * 4);
}

// ---------------------------------------------------------------------------
// Additional edge-case tests
// ---------------------------------------------------------------------------

#[test]
fn test_multiple_overlapping_fills() {
    // Red rect first, then green rect overlapping -- green should be on top
    let mut backend = SoftwareBackend::new(50, 50).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 30.0, 30.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::fill_rect(
            Rect::new(20.0, 20.0, 30.0, 30.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
    ]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // Overlap region (25,25) should be green
    let (r, g, _, a) = pixel_at(pixmap, 25, 25);
    assert_eq!(g, 255, "overlap should be green");
    assert_eq!(r, 0, "overlap should not have red");
    assert_eq!(a, 255);
    // Non-overlap red region (5,5)
    let (r, g, _, a) = pixel_at(pixmap, 5, 5);
    assert_eq!(r, 255, "should be red");
    assert_eq!(g, 0);
    assert_eq!(a, 255);
}

#[test]
fn test_fill_path_with_curves() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);

    // A path with quadratic and cubic curves
    let mut path = Path2D::new();
    path.move_to(10.0, 50.0);
    path.quad_to(50.0, 10.0, 90.0, 50.0);
    path.cubic_to(70.0, 90.0, 30.0, 90.0, 10.0, 50.0);
    path.close();

    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::fill_path(
            path,
            Color::rgba(0.0, 0.0, 1.0, 1.0),
            ClipRule::NonZero,
        )],
    );
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    // Center of the shape should be filled
    let idx = (50 * 100 + 50) * 4;
    assert!(
        pixels[idx + 2] > 200,
        "Blue channel should be high at center"
    );
    assert!(pixels[idx + 3] > 200, "Alpha should be high at center");
}

#[test]
fn test_shadow_with_offset_blurred() {
    // Shadow with blur + offset: the blurred shadow should produce visible output
    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::DrawShadow {
        rect: Rect::new(20.0, 20.0, 20.0, 20.0),
        shadow: Shadow {
            color: Color::rgba(0.0, 0.0, 0.0, 0.8),
            blur_radius: 5.0,
            style: bitras_core::scene::MaskStyle::Normal,
            offset: (0.0, 0.0),
        },
    }]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // Center of shadow rect should have visible alpha
    let (_, _, _, a) = pixel_at(pixmap, 30, 30);
    assert!(
        a > 0,
        "blurred shadow center should have alpha > 0, got {}",
        a
    );
    // Far away from shadow should be transparent
    let (_, _, _, a) = pixel_at(pixmap, 90, 90);
    assert_eq!(a, 0, "far from shadow should be transparent");
}

#[test]
fn test_draw_image_scales_to_destination_rect() {
    // Register a 2x2 image and draw it into a 10x10 destination at (3,3).
    // DrawImage.rect is a destination rectangle, not an anchor: the source
    // must be scaled to fill it (P0 image-scaling contract).
    let rgba: Vec<u8> = vec![
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
    ];
    let id = image_store::register_image(2, 2, rgba).expect("valid test image");
    let handle = ImageHandle(id);

    let mut backend = SoftwareBackend::new(20, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::draw_image(
        Rect::new(3.0, 3.0, 10.0, 10.0),
        handle,
        1.0,
    )]);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    // Destination spans x/y in [3,13); every corner must be painted.
    assert_eq!(
        pixel_at(pixmap, 2, 2).3,
        0,
        "left/top outside must stay transparent"
    );
    assert_eq!(
        pixel_at(pixmap, 13, 13).3,
        0,
        "right/bottom outside must stay transparent"
    );

    // Orientation survives the scale: red TL, green TR, blue BL, yellow BR.
    let (r, g, b, a) = pixel_at(pixmap, 4, 4);
    assert!(
        a > 0 && r > g && r > b,
        "top-left quadrant should be red-dominant, got {:?}",
        (r, g, b, a)
    );
    let (r, g, b, a) = pixel_at(pixmap, 11, 4);
    assert!(
        a > 0 && g > r && g > b,
        "top-right quadrant should be green-dominant, got {:?}",
        (r, g, b, a)
    );
    let (r, g, b, a) = pixel_at(pixmap, 4, 11);
    assert!(
        a > 0 && b > r && b > g,
        "bottom-left quadrant should be blue-dominant, got {:?}",
        (r, g, b, a)
    );
    let (r, g, b, a) = pixel_at(pixmap, 11, 11);
    assert!(
        a > 0 && r > 200 && g > 200,
        "bottom-right quadrant should be white/yellow, got {:?}",
        (r, g, b, a)
    );
}

#[test]
fn test_draw_image_respects_clip_path() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    // 20x20 opaque red image drawn across the full surface while the clip
    // path covers only the left half. The right half must stay transparent.
    let rgba: Vec<u8> = [255u8, 0, 0, 255].repeat(20 * 20);
    let id = image_store::register_image(20, 20, rgba).expect("valid test image");

    let mut backend = SoftwareBackend::new(20, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);

    let mut clip = Path2D::new();
    clip.move_to(0.0, 0.0);
    clip.line_to(10.0, 0.0);
    clip.line_to(10.0, 20.0);
    clip.line_to(0.0, 20.0);
    clip.close();

    backend.execute(&[
        RenderCommand::set_clip_path(clip, ClipRule::NonZero),
        RenderCommand::draw_image(Rect::new(0.0, 0.0, 20.0, 20.0), ImageHandle(id), 1.0),
        RenderCommand::reset_clip_path(),
    ]);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    assert_eq!(
        pixel_at(pixmap, 5, 10).3,
        255,
        "inside clip must be painted"
    );
    assert_eq!(
        pixel_at(pixmap, 15, 10).3,
        0,
        "outside clip must stay transparent"
    );
}

#[test]
fn test_draw_image_half_opacity_blends() {
    let rgba: Vec<u8> = vec![255, 0, 0, 255];
    let id = image_store::register_image(1, 1, rgba).expect("valid test image");
    let handle = ImageHandle(id);

    let mut backend = SoftwareBackend::new(4, 4).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::draw_image(
        Rect::new(0.0, 0.0, 1.0, 1.0),
        handle,
        0.5,
    )]);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let (r, g, b, a) = pixel_at(pixmap, 0, 0);
    assert!(a > 0 && a < 255, "half opacity must blend, got alpha {a}");
    assert_eq!((r, g, b), (a, 0, 0));
}

#[test]
fn test_reset_clip_path_allows_full_drawing() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);

    let mut clip = Path2D::new();
    clip.move_to(40.0, 40.0);
    clip.line_to(60.0, 40.0);
    clip.line_to(60.0, 60.0);
    clip.line_to(40.0, 60.0);
    clip.close();

    let cmds = vec![
        RenderCommand::set_clip_path(clip, ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
        // After reset, drawing should work everywhere
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
    ];
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    // (5,5) was in the second fill_rect after reset -- should be green
    let idx = (5 * 100 + 5) * 4;
    assert!(
        pixels[idx + 1] > 200,
        "After reset, (5,5) should be green, got g={}",
        pixels[idx + 1]
    );
}

#[test]
fn test_empty_path_fill() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    // Filling an empty path should not crash and should produce no visible output
    let mut backend = SoftwareBackend::new(50, 50).unwrap();
    RenderBackend::begin_frame(&mut backend);

    let path = Path2D::new(); // no commands
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::fill_path(
            path,
            Color::rgba(1.0, 0.0, 0.0, 1.0),
            ClipRule::NonZero,
        )],
    );
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    // All pixels should be transparent
    for y in (0..50).step_by(10) {
        for x in (0..50).step_by(10) {
            let idx = (y * 50 + x) * 4;
            assert_eq!(
                pixels[idx + 3],
                0,
                "empty path should produce no pixels at ({},{})",
                x,
                y
            );
        }
    }
}

#[test]
fn test_stroke_path_with_curves() {
    use bitras_core::geometry::Path2D;

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);

    let mut path = Path2D::new();
    path.move_to(10.0, 80.0);
    path.quad_to(50.0, 10.0, 90.0, 80.0);

    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::stroke_path(
            path,
            Color::rgba(1.0, 1.0, 0.0, 1.0),
            2.0,
        )],
    );
    RenderBackend::end_frame(&mut backend);

    let (_, _, pixels) = RenderBackend::pixels(&backend);
    // The curve apex area should have some colored pixels
    let idx = (45 * 100 + 50) * 4;
    let has_color = pixels[idx] > 0 || pixels[idx + 1] > 0 || pixels[idx + 2] > 0;
    assert!(
        has_color,
        "curved stroke should have visible pixels near apex"
    );
}

#[test]
fn test_multiple_text_draws() {
    let mut backend = SoftwareBackend::new(300, 80).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[
        RenderCommand::DrawTextRun {
            text: "Hello".to_string(),
            rect: Rect::new(0.0, 0.0, 150.0, 40.0),
            font: FontDescriptor::new("sans-serif", 400, 0),
            font_size: 16.0,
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
        RenderCommand::DrawTextRun {
            text: "World".to_string(),
            rect: Rect::new(0.0, 40.0, 150.0, 40.0),
            font: FontDescriptor::new("sans-serif", 400, 0),
            font_size: 16.0,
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
    RenderBackend::end_frame(&mut backend);
    let timing = backend.take_frame_timing();
    assert!(
        timing.glyph_count > 5,
        "two text draws should produce > 5 glyphs, got {}",
        timing.glyph_count
    );
}

#[test]
fn test_sg2_dropped_image_counter() {
    // S-G2: unknown image handles must be counted, not silently skipped.
    let mut backend = SoftwareBackend::new(64, 64).expect("backend");
    backend.begin_frame();
    backend.execute(&[RenderCommand::DrawImage {
        rect: Rect::new(0.0, 0.0, 8.0, 8.0),
        handle: ImageHandle(u64::MAX - 7),
        opacity: 1.0,
        rotation: 0.0,
        filter: bitras_core::scene::ImageFilter::Bilinear,
        uv_rect: [0.0, 0.0, 1.0, 1.0],
    }]);
    RenderBackend::end_frame(&mut backend);
    let timing = backend.take_frame_timing();
    assert_eq!(timing.dropped_images, 1, "unknown handle must be counted");
    assert_eq!(timing.glyph_misses, 0, "no text involved");
}

#[test]
fn test_frame_determinism_no_accumulation() {
    // A2 Phase 4 seed + blur-bug probe: rendering the same commands N times
    // on one backend must yield byte-identical pixels (no cross-frame state).
    let mut backend = SoftwareBackend::new(64, 64).expect("backend");
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 64.0, 64.0),
            Color::rgba(0.18, 0.18, 0.22, 1.0),
        ),
        RenderCommand::fill_rect_rounded(
            Rect::new(8.0, 8.0, 48.0, 48.0),
            Color::rgba(0.3, 0.2, 0.5, 1.0),
            [8.0; 4],
        ),
        RenderCommand::DrawTextRun {
            text: "Hover ض".to_string(),
            rect: Rect::new(10.0, 10.0, 44.0, 20.0),
            font: FontDescriptor::new("sans-serif", 400, 0),
            font_size: 14.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
            horizontal_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            direction: TextDirection::Rtl,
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
    ];
    let mut first: Vec<u8> = Vec::new();
    for frame in 0..5 {
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&cmds);
        RenderBackend::end_frame(&mut backend);
        let (_, _, px) = backend.pixels();
        if frame == 0 {
            first = px.to_vec();
        } else {
            assert_eq!(
                px,
                first.as_slice(),
                "frame {frame} differs: cross-frame accumulation"
            );
        }
    }
}

/// P1.5 generic-consumer proof: the Mask-Tile fast path must fire for *any*
/// scene of repeated solid rounded-rect widgets -- not just the OSK key shape.
///
/// Builds a generic launcher-like 4x3 grid of 12 identical 60x32 buttons
/// (radius 8, 1px border) through the exact consumer path an iced app uses
/// (`Scene` -> `render_graph::build` -> `RenderBackend::execute`) and asserts:
/// 1. the whole grid shares exactly ONE fill tile + ONE border tile (scan
///    conversion once per distinct geometry+color, not per button),
/// 2. the tile bytes stay within the 256 KiB RAM gate,
/// 3. every button interior is the same solid fill, and a gap between
///    buttons stays transparent (positions are correct).
#[test]
fn generic_consumer_reuses_rounded_rect_tiles() {
    let mut scene = Scene::new();
    let fill_color = Color::rgba(0.1, 0.2, 0.3, 1.0);
    let border_color = Color::rgba(0.5, 0.6, 0.7, 1.0);
    for row in 0..3 {
        for col in 0..4 {
            let x = 4.0 + col as f32 * 70.0;
            let y = 4.0 + row as f32 * 40.0;
            scene.add(Node::rect(RectNode {
                rect: Rect::new(x, y, 60.0, 32.0),
                border_radius: [8.0; 4],
                border_width: 1.0,
                border_color,
                material: Material::Solid,
                fill: Fill::Color(fill_color),
                shadow: None,
            }));
        }
    }

    let cmds = render_graph::build(&scene);
    let (w, h) = (280u32, 140u32);
    let mut backend = SoftwareBackend::new(w, h).unwrap();
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();

    // 12 buttons with a shared (w,h,radii): one fill tile + one border tile.
    assert_eq!(
        backend.mask_tiles.len(),
        2,
        "generic grid must reuse exactly the fill+border tiles"
    );
    assert!(
        backend.mask_tile_bytes > 0 && backend.mask_tile_bytes <= crate::MAX_MASK_TILE_BYTES,
        "tile bytes within the RAM gate"
    );

    let data = backend.pixmap.data();
    let at = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    };
    let centers = [
        (34u32, 20u32), // row 0, col 0
        (104, 20),      // row 0, col 1
        (34, 60),       // row 1, col 0
        (244, 100),     // row 2, col 3
    ];
    let first = at(centers[0].0, centers[0].1);
    assert_eq!(first[3], 255, "button interior must be opaque");
    for &(cx, cy) in centers.iter() {
        assert_eq!(
            at(cx, cy),
            first,
            "every button shares the identical blitted fill"
        );
    }
    // Horizontal gap x in (64,74) at a row-0 y: nothing drawn there.
    assert_eq!(
        at(69, 20),
        [0, 0, 0, 0],
        "gap between buttons stays transparent"
    );
}

/// T3: digits inside Arabic text must keep displaying left-to-right
/// (1,2,3,4) even though the paragraph base is RTL. Unicode bidi treats
/// Western digits as an LTR embedded run inside the RTL line; the shape
/// output must reflect that (visual `x` ascending with the digit value).
/// No manual glyph reversal is allowed -- cosmic-text already orders runs.
#[test]
fn test_arabic_digits_stay_ltr_inside_rtl() {
    use cosmic_text::{Attrs, Family, Metrics, Shaping, Style};

    let mut backend = SoftwareBackend::new(400, 64).unwrap();

    backend.buffer.set_metrics(Metrics::new(24.0, 28.8));
    let attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(cosmic_text::Weight(400))
        .style(Style::Normal);

    backend
        .buffer
        .set_text("الرقم 1234 في سطر واحد", &attrs, Shaping::Advanced, None);
    let mut shared = crate::shared_font_system()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    backend.buffer.shape_until_scroll(&mut shared, true);
    drop(shared);

    let runs: Vec<cosmic_text::LayoutRun> = backend.buffer.layout_runs().collect();

    // Fontless hosts (headless CI/docker without fontconfig) can't shape -- skip
    // loudly like the headless-GL tests, don't fail the suite.
    if runs.is_empty() || runs.iter().all(|r| r.glyphs.is_empty()) {
        eprintln!("SKIP arabic_digits_stay_ltr_inside_rtl: no fonts on this host");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }

    // 1) The paragraph must shape as RTL (Arabic base direction).
    assert!(
        runs.iter().any(|r| r.rtl),
        "an Arabic paragraph must produce RTL runs"
    );

    // 2) Digit glyphs must be positioned left-to-right by value: x('1') <
    //    x('2') < x('3') < x('4'), i.e. LTR even inside the RTL line.
    let mut digit_x: std::collections::HashMap<char, Vec<f32>> = std::collections::HashMap::new();
    for run in &runs {
        for g in run.glyphs {
            let cluster = &run.text[g.start..g.end];
            let mut chars = cluster.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                continue;
            };
            if c.is_ascii_digit() {
                digit_x.entry(c).or_default().push(g.x);
            }
        }
    }

    for d in ['1', '2', '3', '4'] {
        assert!(
            digit_x.contains_key(&d),
            "digit '{d}' must shape inside the Arabic line (fonts installed?)"
        );
    }
    let xs: Vec<f32> = ['1', '2', '3', '4']
        .into_iter()
        .map(|d| {
            digit_x[&d]
                .iter()
                .cloned()
                .fold(f32::NEG_INFINITY, f32::max)
        })
        .collect();
    assert!(
        xs[0] < xs[1] && xs[1] < xs[2] && xs[2] < xs[3],
        "digits must read 1,2,3,4 left-to-right, got x={xs:?}"
    );
}

/// G13: verified Arabic fallback on an isolated FontSystem -- not via
/// SoftwareBackend's preloaded data -- proves `glyph_id != 0` (a real shaped
/// glyph, not tofu) for the documented `Noto Naskh Arabic` fallback path
/// (integration/iced/src/font.rs:8) when the host exposes Arabic faces.
#[test]
fn test_arabic_fallback_real_glyphs_isolated_font_system() {
    use cosmic_text::{Attrs, Family, Metrics, Shaping, Style};

    // Build a fresh standalone font system (isolated from the backend queue).
    let mut font_system = cosmic_text::FontSystem::new();
    let mut buffer = cosmic_text::Buffer::new(&mut font_system, Metrics::new(24.0, 28.8));
    let attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(cosmic_text::Weight(400))
        .style(Style::Normal);
    buffer.set_text("العربية", &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut font_system, true);

    let runs: Vec<cosmic_text::LayoutRun> = buffer.layout_runs().collect();

    // No Arabic-capable font on this host (headless CI): shape output cannot be
    // validated -- skip loudly like the sibling bidi tests do.
    if runs.is_empty() || runs.iter().all(|r| r.glyphs.is_empty()) {
        eprintln!("SKIP arabic_fallback_real_glyphs: no fonts on this host");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }

    let mut shaped_any = false;
    for run in &runs {
        for glyph in run.glyphs {
            shaped_any = true;
            assert!(
                glyph.glyph_id != 0,
                "Arabic fallback must yield a shaped glyph (not tofu), got glyph_id=0"
            );
        }
    }
    assert!(shaped_any, "Arabic run should produce glyphs");
}

/// G14: Arabic-Indic digits (U+0661..U+0663, "١٢٣") inside an RTL Arabic line
/// must keep displaying left-to-right, exactly like their Western counterparts
/// -- bidi class AN is embedded LTR inside the RTL paragraph. A reversed digit
/// row means an Arabic keypad overlay would misorder its labels.
#[test]
fn test_arabic_indic_digits_stay_ltr_inside_rtl() {
    use cosmic_text::{Attrs, Family, Metrics, Shaping, Style};

    let mut backend = SoftwareBackend::new(400, 64).unwrap();

    backend.buffer.set_metrics(Metrics::new(24.0, 28.8));
    let attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(cosmic_text::Weight(400))
        .style(Style::Normal);

    // "مرحبا ١٢٣ عالم" -- U+0661 U+0662 U+0663 inside Arabic RTL text.
    backend.buffer.set_text(
        "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627} \u{0661}\u{0662}\u{0663} \u{0639}\u{0627}\u{0644}\u{0645}",
        &attrs,
        Shaping::Advanced,
        None,
    );
    let mut shared = crate::shared_font_system()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    backend.buffer.shape_until_scroll(&mut shared, true);
    drop(shared);

    let runs: Vec<cosmic_text::LayoutRun> = backend.buffer.layout_runs().collect();

    // Fontless hosts can't shape the Indic digits -- skip loudly.
    if runs.is_empty() || runs.iter().all(|r| r.glyphs.is_empty()) {
        eprintln!("SKIP arabic_indic_digits_stay_ltr_inside_rtl: no fonts on this host");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }

    assert!(
        runs.iter().any(|r| r.rtl),
        "an Arabic paragraph must produce RTL runs",
    );

    // Arabic-Indic digit glyph x-positions must ascend ١ -> ٢ -> ٣.
    let mut digit_x: std::collections::HashMap<char, Vec<f32>> = std::collections::HashMap::new();
    for run in &runs {
        for g in run.glyphs {
            let cluster = &run.text[g.start..g.end];
            let mut chars = cluster.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                continue;
            };
            if matches!(c, '\u{0661}'..='\u{0663}') {
                digit_x.entry(c).or_default().push(g.x);
            }
        }
    }

    for d in ['\u{0661}', '\u{0662}', '\u{0663}'] {
        assert!(
            digit_x.contains_key(&d),
            "Arabic-Indic digit '{}' must shape inside the Arabic line (fonts installed?)",
            d.escape_unicode(),
        );
    }
    let xs: Vec<f32> = ['\u{0661}', '\u{0662}', '\u{0663}']
        .into_iter()
        .map(|d| {
            digit_x[&d]
                .iter()
                .cloned()
                .fold(f32::NEG_INFINITY, f32::max)
        })
        .collect();
    assert!(
        xs[0] < xs[1] && xs[1] < xs[2],
        "Arabic-Indic digits must read ١,٢,٣ left-to-right, got x={xs:?}",
    );
}

/// Green min-max range on a horizontal row window of the software surface.
/// The software backend runs the same Kawase schedule as the GPU backends:
/// under the glass the stripe amplitude must be crushed versus the sharp
/// outside-glass spots. (Adjacent-difference contrast is inflated by the
/// mask/fresnel antialias edge, so we use real amplitude spread instead --
/// matching the fixed GL/Vulkan/WebGPU metric.)
fn row_range(px: &[u8], w: usize, y: usize, x0: usize, x1: usize) -> f32 {
    let (mut lo, mut hi) = (u8::MAX, 0u8);
    for x in x0..x1 {
        let g = px[(y * w + x) * 4 + 1];
        lo = lo.min(g);
        hi = hi.max(g);
    }
    (hi.saturating_sub(lo)) as f32
}

/// Software (CPU) glass + transparency roundtrip through `execute()`, the
/// analogue of the GPU `gl/vulkan/webgpu_kawase_glass_roundtrip` tests.
///
/// 1. A dark backdrop with a sharp vertical dark->white edge is painted, then a
///    translucent glass panel is dispatched via `DrawGlass`. Under the panel
///    the crisp white edge must be softened by the CPU Kawase blur while the
///    edge outside the glass stays sharp -- and the panel center must be
///    blue-tinted -- proving glass is really rendered, not just modelled.
/// 2. Transparency is preserved: both (a) the glass is a localized overlay
///    (a stripe-free corner it neither covers nor blurs keeps alpha 0) and
///    (b) the bare edge just outside the glass keeps full contrast (no bleed).
#[test]
fn test_software_glass_and_transparency_roundtrip() {
    let w = 96u32;
    let h = 64u32;
    let mut backend = SoftwareBackend::new(w, h).unwrap();

    // Backdrop: full surface dark, plus two independent vertical white bars:
    // bar A (x=6..12) sits entirely OUTSIDE the glass; bar B (x=40..52) sits
    // entirely UNDER the glass. Each bar yields a sharp dark->white edge that
    // we measure: A's edge stays crisp, B's edge must be softened by Kawase.
    let mut cmds = vec![RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, w as f32, h as f32),
        Color::rgba(0.04, 0.04, 0.04, 1.0),
    )];
    cmds.push(RenderCommand::fill_rect(
        Rect::new(6.0, 0.0, 6.0, h as f32),
        Color::rgba(1.0, 1.0, 1.0, 1.0),
    ));
    cmds.push(RenderCommand::fill_rect(
        Rect::new(40.0, 0.0, 12.0, h as f32),
        Color::rgba(1.0, 1.0, 1.0, 1.0),
    ));
    cmds.push(RenderCommand::draw_glass(
        Rect::new(20.0, 4.0, 60.0, 56.0),
        16.0,
        Color::rgba(0.70, 0.85, 0.90, 0.35),
        [8.0; 4],
    ));

    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);

    let (pw, ph, px) = backend.pixels();
    assert_eq!((pw, ph), (w, h));
    assert_eq!(px.len(), (w * h * 4) as usize);

    let ch = |x: u32, y: u32, c: usize| px[(y * w + x) as usize * 4 + c];

    // (b) Outside the glass: bar A's left edge (at x=6) keeps a sharp swing.
    let outside = row_range(px, w as usize, 32, 5, 9);
    assert!(
        outside > 100.0,
        "edge outside glass must be high-contrast: outside={outside}"
    );

    // Inside the glass centre: bar B's left edge (at x=40) must be softened by
    // the CPU Kawase blur.
    let inside = row_range(px, w as usize, 32, 38, 45);
    assert!(
        inside * 2.0 < outside,
        "software Kawase must soften the edge under the glass (inside={inside:.2} vs outside={outside:.2})"
    );

    // Blue tint at the glass center (over the white backdrop).
    let ci = (32 * w + 48) * 4;
    assert!(
        px[ci as usize + 2] > px[ci as usize] + 4,
        "glass center must be blue-tinted (b={} r={})",
        px[ci as usize + 2],
        px[ci as usize]
    );

    // (a) Transparency preserved: the top-left corner (x,y = 2,2) -- outside the
    // glass and away from the white half -- keeps the dark backdrop untouched,
    // and the frame has no full-surface filter spill.
    let (_, _, _, a) = (ch(2, 2, 0), ch(2, 2, 1), ch(2, 2, 2), ch(2, 2, 3));
    assert!(
        ch(2, 2, 3) >= 250,
        "backdrop corner must be opaque backdrop, got alpha {a}"
    );
    let (r, g, b, _) = (ch(2, 2, 0), ch(2, 2, 1), ch(2, 2, 2), ch(2, 2, 3));
    assert!(
        r < 30 && g < 30 && b < 30,
        "corner must stay dark backdrop, got ({r},{g},{b})"
    );
}

/// Glass over a transparent frame keeps the tint's alpha: `tint.a +
/// backdrop.a * (1 - tint.a)`. A GPU composite that returned bare SDF
/// coverage made a 50% tint opaque; this pins the shared contract.
#[test]
fn test_software_glass_transparent_backdrop_alpha() {
    let mut backend = SoftwareBackend::new(96, 64).unwrap();
    let cmds = vec![RenderCommand::draw_glass(
        Rect::new(20.0, 16.0, 56.0, 32.0),
        0.0,
        Color::rgba(0.50, 0.25, 0.10, 0.5),
        [0.0; 4],
    )];
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    let (w, _, px) = backend.pixels();
    let a = px[(32 * w as usize + 48) * 4 + 3];
    assert!(
        (100..=155).contains(&a),
        "half-transparent glass over a transparent frame must stay half-transparent, got a={a}"
    );
}

/// `Material::Glass` promises a fresnel border. The rim is a soft 3px bevel
/// inside the edge (Raven `1 + d/bevel`), so the first fully-covered inside
/// pixel is lit on every backend.
#[test]
fn test_software_glass_fresnel_edge() {
    let mut backend = SoftwareBackend::new(96, 64).unwrap();
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::draw_glass(
            Rect::new(20.0, 16.0, 56.0, 32.0),
            0.0,
            Color::rgba(0.90, 0.90, 0.90, 0.5),
            [16.0; 4],
        ),
    ];
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    let (w, _, px) = backend.pixels();
    let w = w as usize;
    let red = |x: usize, y: usize| px[(y * w + x) * 4] as i32;
    let edge = red(48, 17);
    let interior = red(48, 32);
    assert!(
        edge > interior + 15,
        "fresnel rim must lift the straight edge (edge={edge} interior={interior})"
    );
}

/// Rounded glass must cover its whole panel. The software SDF omitted the
/// `- radius` term, shrinking the mask by the corner radius: the top edge was
/// untouched and the centre only half-covered whenever the radius reached
/// half the shorter side.
#[test]
fn test_software_glass_rounded_mask_covers_panel() {
    let mut backend = SoftwareBackend::new(96, 64).unwrap();
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::draw_glass(
            Rect::new(20.0, 16.0, 56.0, 32.0),
            0.0,
            Color::rgba(0.90, 0.90, 0.90, 0.5),
            [16.0; 4],
        ),
    ];
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    let (w, _, px) = backend.pixels();
    let w = w as usize;
    let red = |x: usize, y: usize| px[(y * w + x) * 4] as i32;
    assert!(
        red(48, 17) > 80,
        "one pixel inside the top edge must be glass"
    );
    assert!(red(48, 32) > 80, "the centre must be fully covered");
    assert!(
        red(21, 17) < 40,
        "outside the rounded corner stays backdrop"
    );
}

/// Cross-backend glass parity (G5 م.ز.3): a `[16,16,0,0]` panel must cut
/// round top corners and keep square bottom ones. Vulkan/WebGPU pin this
/// through their vec4 SDF; software used a single max radius and rounded all
/// four corners. Samples sit outside the AA edge; 2x2 majority tolerates one
/// stray, exactly like the GPU tests.
#[test]
fn test_software_mixed_radii_corners() {
    let mut backend = SoftwareBackend::new(96, 64).unwrap();
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.04, 0.04, 0.04, 1.0),
        ),
        RenderCommand::draw_glass(
            Rect::new(20.0, 4.0, 60.0, 56.0),
            16.0,
            Color::rgba(0.70, 0.85, 0.90, 0.35),
            [16.0, 16.0, 0.0, 0.0],
        ),
    ];
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);

    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (96, 64));
    let w = w as usize;
    let tinted = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        px[i + 2] > px[i] + 4
    };
    let count = |pts: [(usize, usize); 4]| pts.iter().filter(|&&(x, y)| tinted(x, y)).count();
    // Round top: arc triangles stay backdrop.
    assert!(
        count([(21, 5), (22, 5), (21, 6), (22, 6)]) <= 1,
        "round TL must cut"
    );
    assert!(
        count([(76, 5), (77, 5), (76, 6), (77, 6)]) <= 1,
        "round TR must cut"
    );
    // Square bottom: same triangles keep the glass tint.
    assert!(
        count([(22, 57), (23, 57), (22, 56), (23, 56)]) >= 3,
        "square BL must keep glass"
    );
    assert!(
        count([(76, 57), (77, 57), (76, 56), (77, 56)]) >= 3,
        "square BR must keep glass"
    );
}

// G12: SoftwareBackend must be usable purely through the BackendSurface trait so
// the iced compositor can hold a Box<dyn BackendSurface> instead of the concrete
// software type (OpenGL/WebGPU/Vulkan land behind the same surface later).
#[test]
fn test_backend_surface_trait_object() {
    use bitras_core::backend::BackendSurface;

    let mut backend = SoftwareBackend::new(40, 30).expect("backend");
    backend.set_profiling(true);
    let mut surface: Box<dyn BackendSurface> = Box::new(backend) as Box<dyn BackendSurface>;

    surface.resize(40, 30);
    assert_eq!(surface.surface_size(), (40, 30));
    assert_eq!(surface.name(), "BITRAS Render (Software)");

    surface.begin_frame();
    surface.execute(&[RenderCommand::fill_rect(
        Rect::new(5.0, 5.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    )]);
    surface.end_frame();

    // framebuffer read-back decouples presentation from the software Pixmap.
    let mut rgba = vec![0u8; 40 * 30 * 4];
    assert!(surface.copy_framebuffer(&mut rgba));
    let px = |x: u32, y: u32, c: usize| rgba[(y * 40 + x) as usize * 4 + c];
    assert_eq!(
        (px(10, 10, 0), px(10, 10, 1), px(10, 10, 2), px(10, 10, 3)),
        (255, 0, 0, 255)
    );
    assert_eq!(
        (px(0, 0, 0), px(0, 0, 3)),
        (0, 0),
        "backdrop stays transparent"
    );

    // Wrong-size destination degrades rather than panics or overruns.
    assert!(!surface.copy_framebuffer(&mut [0u8; 3]));

    // Screenshot path: PNG encoding lives behind the surface too.
    let png = surface.encode_frame_png().expect("png encode");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

    // Offscreen sibling (screenshot render path uses new_offscreen).
    let offscreen = surface.new_offscreen(8, 8).expect("offscreen");
    assert_eq!(offscreen.surface_size(), (8, 8));

    // Timing flows through the trait object with meaningful raster stats.
    let timing = surface.take_frame_timing();
    assert!(timing.rect_us > 0, "fill rect must be timed");
    assert!(timing.glyph_count == 0);
}

#[test]
fn test_warm_raster_within_800us() {
    if cfg!(debug_assertions) {
        eprintln!("SKIP test_warm_raster_within_800us: perf gate is release-only");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    const W: f32 = 800.0;
    const H: f32 = 320.0;
    const WARMUP: usize = 10;
    const SAMPLES: usize = 20;
    const GATE_US: u128 = 800;

    let mut cmds = Vec::with_capacity(200);
    cmds.push(RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, W, H),
        Color::rgba(0.07, 0.07, 0.09, 1.0),
    ));
    let rows = [
        "QWERTYUIOP",
        "ASDFGHJKL;",
        "ZXCVBNM,./",
        "1234567890",
        "EFGHIJKLMN",
        "OPQRSTUVWX",
    ];
    for (row_i, row) in rows.iter().enumerate() {
        let y = 8.0 + row_i as f32 * 44.0;
        for (col_i, ch) in row.chars().enumerate() {
            let x = 12.0 + col_i as f32 * 72.0;
            cmds.push(RenderCommand::fill_rect(
                Rect::new(x, y, 68.0, 40.0),
                Color::rgba(0.18, 0.18, 0.22, 1.0),
            ));
            cmds.push(RenderCommand::DrawTextRun {
                text: ch.to_string(),
                rect: Rect::new(x + 4.0, y + 6.0, 60.0, 28.0),
                font: FontDescriptor::default(),
                font_size: 16.0,
                color: Color::rgba(0.90, 0.90, 0.92, 1.0),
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
            });
        }
    }

    let mut backend = SoftwareBackend::new(800, 320).expect("backend");
    for _ in 0..WARMUP {
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&cmds);
        RenderBackend::end_frame(&mut backend);
    }
    let timing = backend.take_frame_timing();
    assert_eq!(timing.swash_calls, 0, "warmup must settle swash_calls to 0");

    let mut best = u128::MAX;
    for _ in 0..SAMPLES {
        RenderBackend::begin_frame(&mut backend);
        let t0 = std::time::Instant::now();
        backend.execute(&cmds);
        best = best.min(t0.elapsed().as_micros());
        RenderBackend::end_frame(&mut backend);
    }
    assert!(
        best <= GATE_US,
        "warm raster best-of-{SAMPLES} = {best}µs exceeds {GATE_US}µs gate (800x320, 60 labeled keys)"
    );
}

#[test]
fn test_scene_image_partial_clip_crops_without_squashing() {
    use bitras_core::scene::{ImageNode, Node, NodeKind};

    // 20x20: left half red, right half blue.
    let mut rgba = vec![0u8; 20 * 20 * 4];
    for y in 0..20 {
        for x in 0..20 {
            let i = (y * 20 + x) * 4;
            if x < 10 {
                rgba[i] = 255;
            } else {
                rgba[i + 2] = 255;
            }
            rgba[i + 3] = 255;
        }
    }
    let id = image_store::register_image(20, 20, rgba).expect("valid test image");

    let mut scene = Scene::new();
    scene.add(Node {
        transform: None,
        opacity: 1.0,
        // Keep the left half only.
        clip: Some(Rect::new(0.0, 0.0, 20.0, 40.0)),
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Image(ImageNode {
            rect: Rect::new(0.0, 0.0, 40.0, 40.0),
            handle: ImageHandle(id),
            ..Default::default()
        }),
    });
    let cmds = render_graph::Batcher::new().batch(&scene);

    let mut backend = SoftwareBackend::new(40, 40).expect("backend");
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let (_, _, px) = RenderBackend::pixels(&backend);
    let idx = (20 * 40 + 15) * 4;
    assert!(
        px[idx] > 200 && px[idx + 2] < 60,
        "a partial clip must crop the image at its original scale, not squash both halves into 20px: {:?}",
        &px[idx..idx + 4]
    );
    // Outside the clip stays transparent.
    let outside = (20 * 40 + 30) * 4;
    assert_eq!(
        px[outside + 3],
        0,
        "pixels right of the clip must stay clear"
    );
}

#[test]
fn test_text_layout_cache_is_reused_and_position_independent() {
    let run = |x: f32| RenderCommand::DrawTextRun {
        text: "Hello".to_string(),
        rect: Rect::new(x, 0.0, 160.0, 40.0),
        font: FontDescriptor::new("sans-serif", 400, 0),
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
    };

    let mut warm = SoftwareBackend::new(200, 40).unwrap();
    RenderBackend::begin_frame(&mut warm);
    warm.execute(&[run(0.0)]);
    RenderBackend::end_frame(&mut warm);
    assert_eq!(
        warm.layout_cache.entries.len(),
        1,
        "first run must populate the layout cache"
    );
    let first = warm.pixels().2.to_vec();

    // Same text at a new position: position is not part of the layout key,
    // so the shaped layout must be reused rather than reshaped.
    RenderBackend::begin_frame(&mut warm);
    warm.execute(&[run(40.0)]);
    RenderBackend::end_frame(&mut warm);
    assert_eq!(
        warm.layout_cache.entries.len(),
        1,
        "a moved run must reuse the same layout entry"
    );
    let warm_second = warm.pixels().2.to_vec();
    assert_ne!(first, warm_second, "the moved run must paint elsewhere");

    // A cold backend shaping the same run at the same position must produce
    // byte-identical pixels: a cache hit may not alter the layout.
    let mut cold = SoftwareBackend::new(200, 40).unwrap();
    RenderBackend::begin_frame(&mut cold);
    cold.execute(&[run(40.0)]);
    RenderBackend::end_frame(&mut cold);
    assert_eq!(
        warm_second.as_slice(),
        cold.pixels().2,
        "cached layout must render identically to a cold shape"
    );
}

#[test]
fn test_text_layout_cache_keys_justified_width() {
    // A parallel `load_font_data` would bump the global font
    // generation and invalidate this backend's layout cache
    // between the two executes below (entries 2 -> 1).
    let _guard = FONT_MUTATION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run = |w: f32| RenderCommand::DrawTextRun {
        text: "alpha beta gamma".to_string(),
        rect: Rect::new(0.0, 0.0, w, 60.0),
        font: FontDescriptor::new("sans-serif", 400, 0),
        font_size: 16.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: TextAlign::Justified,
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
    };

    let mut backend = SoftwareBackend::new(200, 60).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[run(100.0)]);
    RenderBackend::end_frame(&mut backend);
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[run(160.0)]);
    RenderBackend::end_frame(&mut backend);
    assert_eq!(
        backend.layout_cache.entries.len(),
        2,
        "Justified shaping depends on the box width; each width is a distinct layout"
    );
}

// WP-19: remaining tests split into submodules (pure move).
mod part1;
