//! G1 atomic regression tests -- text-box fix (RC1), border-radius in GL
//! (RC2), FrameTiming (RC3) and interleaved z-order preservation.
//!
//! All need a real headless EGL pbuffer context; skipped loudly when EGL is
//! unavailable (same precedent as `test_gl_kawase_glass_roundtrip`).

use bitras_core::backend::{BackendSurface, RenderBackend};
use bitras_core::color::Color;
use bitras_core::command::RenderCommand;
use bitras_core::geometry::Rect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::{Shadow, TextAlign, TextDirection, VerticalAlign};
use bitras_opengl::OpenGLBackend;

const W: u32 = 200;
const H: u32 = 100;

/// Read a VISUAL (top-left origin, y-down) pixel. `pixels()` returns a
/// top-left-origin buffer, so rows map directly.
fn probe(px: &[u8], x: usize, y: usize) -> (u8, u8, u8, u8) {
    probe_w(px, W, x, y)
}

/// `probe` for surfaces that are not the default WxH (D-34 large regions).
fn probe_w(px: &[u8], w: u32, x: usize, y: usize) -> (u8, u8, u8, u8) {
    let i = (y * (w as usize) + x) * 4;
    (px[i], px[i + 1], px[i + 2], px[i + 3])
}

fn near(c: (u8, u8, u8, u8), t: (u8, u8, u8, u8), tol: i32) -> bool {
    (c.0 as i32 - t.0 as i32).abs() <= tol
        && (c.1 as i32 - t.1 as i32).abs() <= tol
        && (c.2 as i32 - t.2 as i32).abs() <= tol
}

/// Build the headless GL scene in a single test with inline EGL lifecycle
/// (mirrors `test_gl_kawase_glass_roundtrip`).
fn build_and_run<F: FnOnce(&mut OpenGLBackend)>(f: F) {
    build_and_run_sized(W, H, f);
}

/// Same headless scene at an explicit surface size (D-34 large regions).
fn build_and_run_sized<F: FnOnce(&mut OpenGLBackend)>(w: u32, h: u32, f: F) {
    use khronos_egl as egl;

    macro_rules! skip {
        ($msg:expr) => {{
            eprintln!("SKIP atomic_g1 GL test: {0}", $msg);
            if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
                panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
            }
            return;
        }};
    }

    let loaded = unsafe { egl::DynamicInstance::load() };
    let Ok(loaded) = loaded else {
        skip!("cannot load libEGL.so.1");
    };
    let Some(egl) = loaded.upcast::<egl::EGL1_4>() else {
        skip!("EGL 1.4 unavailable");
    };
    if egl.bind_api(egl::OPENGL_API).is_err() {
        skip!("eglBindAPI(OPENGL) failed");
    }
    let Some(display) = (unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }) else {
        skip!("eglGetDisplay failed");
    };
    if egl.initialize(display).is_err() {
        skip!("eglInitialize failed");
    }

    let cfg_attribs = [
        egl::SURFACE_TYPE,
        egl::PBUFFER_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::ALPHA_SIZE,
        8,
        egl::NONE,
    ];
    let count = egl
        .matching_config_count(display, &cfg_attribs)
        .unwrap_or(0);
    if count == 0 {
        let _ = egl.terminate(display);
        skip!("no EGL configs match RGBA8888/pbuffer/OpenGL");
    }
    let mut configs = Vec::with_capacity(count);
    if egl
        .choose_config(display, &cfg_attribs, &mut configs)
        .is_err()
        || configs.is_empty()
    {
        let _ = egl.terminate(display);
        skip!("eglChooseConfig failed");
    }
    let config = configs[0];

    let pb_attribs = [
        egl::WIDTH,
        w as egl::Int,
        egl::HEIGHT,
        h as egl::Int,
        egl::NONE,
    ];
    let Ok(surface) = egl.create_pbuffer_surface(display, config, &pb_attribs) else {
        let _ = egl.terminate(display);
        skip!("eglCreatePbufferSurface failed");
    };

    let ctx_attribs = [
        egl::CONTEXT_MAJOR_VERSION,
        3,
        egl::CONTEXT_MINOR_VERSION,
        3,
        egl::CONTEXT_OPENGL_PROFILE_MASK,
        egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
        egl::NONE,
    ];
    let Ok(ctx) = egl.create_context(display, config, None, &ctx_attribs) else {
        let _ = egl.destroy_surface(display, surface);
        let _ = egl.terminate(display);
        skip!("eglCreateContext failed");
    };

    if egl
        .make_current(display, Some(surface), Some(surface), Some(ctx))
        .is_err()
    {
        let _ = egl.destroy_context(display, ctx);
        let _ = egl.destroy_surface(display, surface);
        let _ = egl.terminate(display);
        skip!("eglMakeCurrent failed");
    }

    let gl = unsafe {
        glow::Context::from_loader_function(|s| {
            egl.get_proc_address(s)
                .map(|f| f as *const std::ffi::c_void)
                .unwrap_or(std::ptr::null())
        })
    };

    {
        // TS-1: drop the backend while the context is still current
        // (its Drop deletes GL objects; after eglTerminate that is UB).
        let mut backend = OpenGLBackend::new(gl, w, h).expect("opengl backend init");
        f(&mut backend);
    }

    let _ = egl.make_current(display, None, None, None);
    let _ = egl.destroy_context(display, ctx);
    let _ = egl.destroy_surface(display, surface);
    let _ = egl.terminate(display);
}

/// D-09: `PathStroke::miter_limit` reaches the GPU tessellator. The same
/// 20-degree spike as the software pixel test: limit 4 bevels it, limit 10
/// keeps a wedge that reaches ~23px past the vertex.
#[test]
fn atomic_stroke_miter_limit_changes_the_join() {
    use bitras_core::geometry::{Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    let spike = || {
        let mut path = Path2D::new();
        let out = 160f32.to_radians();
        path.move_to(80.0, 50.0)
            .line_to(100.0, 50.0)
            .line_to(100.0 + 20.0 * out.cos(), 50.0 + 20.0 * out.sin());
        path
    };
    let render = |limit: f32| {
        let mut out: Option<Vec<u8>> = None;
        build_and_run(|backend| {
            let cmds = vec![RenderCommand::stroke_path_styled(
                spike(),
                PathStroke {
                    gradient: None,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                    width: 8.0,
                    cap_start: StrokeCap::Butt,
                    cap_end: StrokeCap::Butt,
                    join: StrokeJoin::Miter,
                    miter_limit: limit,
                    dash: None,
                    non_scaling_stroke: false,
                },
            )];
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            out = Some(backend.pixels().to_vec());
        });
        out
    };
    let Some(beveled) = render(4.0) else { return };
    let Some(mitered) = render(10.0) else { return };
    // Count red pixels in the wedge box rather than probing the geometric
    // edge: the top row sits exactly on y=46 and single-pixel coverage can
    // vary with the driver's rasterization rule.
    let red_count = |px: &[u8]| {
        (104..118)
            .flat_map(|x| (46..49).map(move |y| (x, y)))
            .filter(|&(x, y)| probe(px, x, y).0 > 200)
            .count()
    };
    assert!(
        red_count(&mitered) > 10,
        "limit 10 keeps the spike wedge, red px {}",
        red_count(&mitered)
    );
    assert_eq!(red_count(&beveled), 0, "limit 4 bevels the spike");
    let red = |px: &[u8], x: usize, y: usize| probe(px, x, y).0 > 200;
    assert!(red(&beveled, 90, 50) && red(&mitered, 90, 50));
}

/// D7: DrawImage must sample its registered texture and blend premultiplied
/// pixels with ONE. The old path bound the image texture and then `flush()`
/// rebound the white fill texture, so every image drew as a white quad; the
/// straight-alpha blend factors also darkened premultiplied edges.
#[test]
fn atomic_draw_image_samples_texture_premultiplied() {
    build_and_run(|backend| {
        use bitras_core::resources::handle::ImageHandle;
        let id = bitras_core::image_store::register_image(2, 2, [128u8, 0, 0, 128].repeat(4))
            .expect("valid test image");
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::draw_image(Rect::new(50.0, 20.0, 40.0, 40.0), ImageHandle(id), 1.0),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let c = probe(&px, 70, 40);
        assert!(
            c.0.abs_diff(128) <= 8,
            "premultiplied red should blend to ~128 over black, got {c:?}"
        );
        assert!(
            c.1 <= 8 && c.2 <= 8,
            "image texture channels leaked into the quad: {c:?}"
        );
        assert_eq!(
            probe(&px, 10, 10),
            (0, 0, 0, 255),
            "background outside the image rect must stay black"
        );
        bitras_core::image_store::unregister_image(id);
    });
}

/// D12: group transforms must move SVG geometry before the viewBox fit.
/// Without it the red square painted at the origin and the translated
/// position stayed black.
#[test]
fn atomic_svg_group_transform_moves_pixels() {
    build_and_run(|backend| {
        let doc = bitras_core::svg::SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
                <g transform="translate(60 60)">
                    <rect x="0" y="0" width="20" height="20" fill="#ff0000"/>
                </g>
            </svg>"##,
        )
        .unwrap();
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::draw_svg(Rect::new(0.0, 0.0, 100.0, 100.0), doc, 0.0),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let painted = probe(&px, 70, 70);
        assert!(
            painted.0 > 200 && painted.1 < 40 && painted.2 < 40,
            "translated rect must paint red at (70,70), got {painted:?}"
        );
        assert_eq!(
            probe(&px, 10, 10),
            (0, 0, 0, 255),
            "origin must stay black after the group translate"
        );
    });
}

/// D18: SVG strokes must honour `stroke-linecap`; the old per-segment quad
/// emitter always stopped at the endpoint (butt).
#[test]
fn atomic_svg_round_cap_extends_past_endpoint() {
    build_and_run(|backend| {
        let round = bitras_core::svg::SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
                <line x1="30" y1="30" x2="70" y2="30" stroke="#ff0000"
                      stroke-width="10" stroke-linecap="round" fill="none"/>
            </svg>"##,
        )
        .unwrap();
        let butt = bitras_core::svg::SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
                <line x1="30" y1="70" x2="70" y2="70" stroke="#0000ff"
                      stroke-width="10" stroke-linecap="butt" fill="none"/>
            </svg>"##,
        )
        .unwrap();
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, W as f32, H as f32),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::draw_svg(Rect::new(0.0, 0.0, W as f32, H as f32), round, 0.0),
            RenderCommand::draw_svg(Rect::new(0.0, 0.0, W as f32, H as f32), butt, 0.0),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let cap = probe(&px, 73, 30);
        assert!(
            cap.0 > 200 && cap.1 < 60 && cap.2 < 60,
            "round cap must extend to x=73, got {cap:?}"
        );
        let end = probe(&px, 73, 70);
        assert!(
            end.0 < 40 && end.1 < 40 && end.2 < 40,
            "butt cap must stop at x=70, got {end:?}"
        );
        let body = probe(&px, 50, 70);
        assert!(body.2 > 200, "butt line body must still paint: {body:?}");
    });
}

/// D18: `fill-rule="evenodd"` must reach the stencil fill so the inner
/// same-winding contour becomes a hole.
#[test]
fn atomic_svg_evenodd_cuts_hole() {
    build_and_run(|backend| {
        let doc = bitras_core::svg::SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
                <path d="M10 10 H190 V90 H10 Z M60 30 H140 V70 H60 Z"
                      fill="#ff0000" fill-rule="evenodd"/>
            </svg>"##,
        )
        .unwrap();
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, W as f32, H as f32),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::draw_svg(Rect::new(0.0, 0.0, W as f32, H as f32), doc, 0.0),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let hole = probe(&px, 100, 50);
        assert!(
            hole.0 < 40 && hole.1 < 40 && hole.2 < 40,
            "evenodd hole must stay black, got {hole:?}"
        );
        let ring = probe(&px, 30, 50);
        assert!(
            ring.0 > 200 && ring.1 < 60 && ring.2 < 60,
            "outer ring must paint red, got {ring:?}"
        );
    });
}

/// D18: `preserveAspectRatio="none"` stretches the viewBox instead of
/// letterboxing it under the default `xMidYMid meet`.
#[test]
fn atomic_svg_preserve_aspect_none_stretches() {
    build_and_run(|backend| {
        let doc = bitras_core::svg::SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"
                      preserveAspectRatio="none">
                <rect x="0" y="0" width="200" height="100" fill="#ff0000"/>
            </svg>"##,
        )
        .unwrap();
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, W as f32, H as f32),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            ),
            // 200x40 destination: meet would scale by 0.4 and leave the
            // sides clear; none stretches x by 1 and y by 0.4.
            RenderCommand::draw_svg(Rect::new(0.0, 0.0, 200.0, 40.0), doc, 0.0),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let stretched = probe(&px, 30, 20);
        assert!(
            stretched.0 > 200 && stretched.1 < 60 && stretched.2 < 60,
            "none must stretch to the full width, got {stretched:?}"
        );
        let below = probe(&px, 30, 60);
        assert!(
            below.0 < 40,
            "nothing paints below the destination: {below:?}"
        );
    });
}

/// RC1 regression: TWO CONSECUTIVE IDENTICAL FRAMES must produce byte-identical
/// pixels. The old box bug made frame-2 glyphs render as solid color boxes
/// (atlas flush skipped -> quads drawn with the 1x1 white texture).
#[test]
fn atomic_two_identical_frames_text_stable() {
    build_and_run(|backend| {
        // Scene: dark bg + rounded blue key + white stroke + "BITRAS" text.
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(0.08, 0.08, 0.08, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::FillRect {
                rect: Rect::new(10.0, 10.0, 90.0, 50.0),
                color: Color::rgba(0.31, 0.24, 0.78, 1.0),
                border_radius: [8.0; 4],
            },
            RenderCommand::StrokeRect {
                rect: Rect::new(10.0, 10.0, 90.0, 50.0),
                color: Color::rgba(0.78, 0.78, 0.78, 1.0),
                width: 2.0,
                border_radius: [8.0; 4],
            },
            RenderCommand::DrawTextRun {
                text: "BITRAS".to_string(),
                rect: Rect::new(10.0, 10.0, 90.0, 50.0),
                font: FontDescriptor::default(),
                font_size: 22.0,
                color: Color::rgba(0.92, 0.92, 0.92, 1.0),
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
        ];

        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let f1 = backend.pixels();
        let ft1 = backend.take_frame_timing();

        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let f2 = backend.pixels();
        let ft2 = backend.take_frame_timing();

        // D11: a static label must not re-shape every frame in a GPU backend.
        assert!(
            ft2.layout_cache_hits > 0,
            "second identical frame must reuse the shaped layout (hits={}, misses={})",
            ft2.layout_cache_hits,
            ft2.layout_cache_misses
        );

        // 1. Frame 2 identical to frame 1 (the box bug made them differ wildly).
        assert!(
            f1 == f2,
            "frame2 must equal frame1 — glyph cache must not degrade"
        );

        // 2. Text present: at least one near-white pixel inside the key
        //    (actual glyph strokes, not boxes).
        let mut text_pixels = 0;
        for y in 20..50 {
            for x in 20..90 {
                let c = probe(&f2, x, y);
                if c.0 > 180 && c.1 > 180 && c.2 > 180 {
                    text_pixels += 1;
                }
            }
        }
        assert!(
            text_pixels > 20,
            "expected visible glyph strokes, got {text_pixels} near-white px (box bug?)"
        );

        // 3. Not a solid box: gaps between glyphs must show the key blue.
        let mut key_pixels = 0;
        for y in 20..50 {
            for x in 20..90 {
                let c = probe(&f2, x, y);
                if near(c, (79, 61, 199, 255), 40) {
                    key_pixels += 1;
                }
            }
        }
        assert!(
            key_pixels > 20,
            "expected gaps showing key color, got {key_pixels}"
        );

        // 4. RC2: rounded corner -- (12,12) is inside the square but outside
        //    the r=8 corner disc (center (18,18): dist ~ 8.49) -> background.
        let corner = probe(&f2, 12, 12);
        assert!(
            !near(corner, (79, 61, 199, 255), 30),
            "rounded corner not honored: (12,12) = {corner:?} should be background"
        );

        // 5. Center of the key (well inside radius) is key blue or text -- not bg.
        //    The exact center can land on an anti-aliased glyph edge (a blend
        //    brighter than the key, darker than the strokes), so accept any
        //    pixel brighter than the key: the background is darker than both.
        let key = (79, 61, 199, 255);
        let luma = |c: (u8, u8, u8, u8)| {
            0.2126 * f32::from(c.0) + 0.7152 * f32::from(c.1) + 0.0722 * f32::from(c.2)
        };
        let center = probe(&f2, 50, 32);
        assert!(
            near(center, key, 40) || luma(center) > luma(key) + 10.0,
            "key center neither key blue nor brighter text: {center:?}"
        );

        // 6. RC3: FrameTiming must not be all zeros, and per-glyph cache reuse
        //    must hold across frames (frame 1 = misses, frame 2 = hits).
        assert!(
            ft1.rect_us > 0 && ft1.text_shape_us > 0 && ft1.border_us > 0,
            "FrameTiming must be real — rect={} text={} border={}",
            ft1.rect_us,
            ft1.text_shape_us,
            ft1.border_us,
        );
        assert!(ft1.glyph_count > 0, "glyph_count must be > 0");
        assert!(
            ft1.glyph_cache_entries > 0,
            "glyph cache should retain entries"
        );
        assert!(ft1.cache_misses > 0, "first frame must rasterize glyphs");
        assert_eq!(ft1.cache_hits, 0, "no glyphs cached before frame 1");
        assert!(ft2.cache_hits > 0, "second frame must reuse glyph cache");
        assert!(ft1.swash_calls > 0, "first frame must shape text");
    });
}

/// Interleaved z-order: fill -> text -> fill -> glass. A later fill painted OVER
/// text must cover it; text must not be drawn last over everything.
#[test]
fn atomic_interleaved_zorder_and_glass() {
    build_and_run(|backend| {
        let cmds = vec![
            // A: big red backdrop.
            RenderCommand::FillRect {
                rect: Rect::new(10.0, 10.0, 180.0, 80.0),
                color: Color::rgba(0.78, 0.16, 0.16, 1.0),
                border_radius: [0.0; 4],
            },
            // B: white text overlapping the backdrop.
            RenderCommand::DrawTextRun {
                text: "ABC".to_string(),
                rect: Rect::new(15.0, 15.0, 80.0, 30.0),
                font: FontDescriptor::default(),
                font_size: 24.0,
                color: Color::rgba(0.94, 0.94, 0.94, 1.0),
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
            // C: blue patch painted over the text's lower area.
            RenderCommand::FillRect {
                rect: Rect::new(30.0, 30.0, 60.0, 20.0),
                color: Color::rgba(0.16, 0.16, 0.78, 1.0),
                border_radius: [0.0; 4],
            },
            // Glass: focus area away from A/B/C.
            RenderCommand::DrawGlass {
                rect: Rect::new(120.0, 20.0, 60.0, 50.0),
                blur_radius: 8.0,
                tint: Color::rgba(0.70, 0.85, 0.90, 0.35),
                border_radius: [6.0; 4],
            },
        ];

        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();

        // C was drawn after the text -> its center must be C-blue, not white.
        let c_center = probe(&px, 60, 40);
        assert!(
            near(c_center, (41, 41, 199, 255), 40),
            "fill-after-text must cover text: got {c_center:?}, expected C-blue"
        );

        // A is visible just inside the backdrop, outside C and text.
        let a_spot = probe(&px, 150, 15);
        assert!(
            near(a_spot, (199, 41, 41, 255), 40),
            "backdrop visible: {a_spot:?}"
        );

        // Glass region must render something non-black (blur pipeline ran).
        let g_spot = probe(&px, 150, 45);
        assert!(
            g_spot.0 > 20 || g_spot.1 > 20 || g_spot.2 > 20,
            "glass must not be empty black: {g_spot:?}"
        );
    });
}

/// D-35: a glass panel inside an isolated layer must composite into the
/// layer, not the main framebuffer. The layer paints green; an opaque blue
/// tint panel must replace that green inside its rect. When the composite
/// targeted the main FBO, the layer's green painted over it and the panel
/// vanished.
#[test]
fn atomic_glass_inside_layer_composites_into_layer() {
    build_and_run(|backend| {
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::PushLayer {
                rect: None,
                opacity: 1.0,
                blend: bitras_core::scene::BlendMode::SourceOver,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: Default::default(),
            },
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(0.0, 1.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::DrawGlass {
                rect: Rect::new(120.0, 20.0, 60.0, 50.0),
                blur_radius: 0.0,
                tint: Color::rgba(0.0, 0.0, 1.0, 1.0),
                border_radius: [6.0; 4],
            },
            RenderCommand::PopLayer,
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let center = probe(&px, 150, 45);
        assert!(
            center.2 > 200 && center.1 < 60,
            "nested glass must composite into the layer (blue), got {center:?}"
        );
        let outside = probe(&px, 20, 45);
        assert!(
            outside.1 > 200 && outside.0 < 60,
            "the layer's green must stay outside the panel: {outside:?}"
        );
    });
}

/// D-35: inside a layer, the glass backdrop is the layer's content, not the
/// main framebuffer. Red is the main surface and green fills the layer, so
/// a pure blur (no tint) must stay green; sampling `fbo_tex` used to pull
/// the red below the layer.
#[test]
fn atomic_glass_inside_layer_samples_parent_backdrop() {
    build_and_run(|backend| {
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::PushLayer {
                rect: None,
                opacity: 1.0,
                blend: bitras_core::scene::BlendMode::SourceOver,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: Default::default(),
            },
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(0.0, 1.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::DrawGlass {
                rect: Rect::new(120.0, 20.0, 60.0, 50.0),
                blur_radius: 4.0,
                tint: Color::rgba(0.0, 0.0, 0.0, 0.0),
                border_radius: [6.0; 4],
            },
            RenderCommand::PopLayer,
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let center = probe(&px, 150, 45);
        assert!(
            center.1 > 200 && center.0 < 60,
            "nested glass must blur the layer backdrop (green), got {center:?}"
        );
    });
}

/// Porter-Duff "source-over" regression: translucent draws (shadows and
/// alpha<1 fills) over an OPAQUE backdrop must leave the framebuffer alpha at
/// 255. A non-separate blend function squares alpha (`src_a*src_a + dst_a*
/// (1-src_a)`), eroding the panel with every shadow -- the bug that left the
/// live OSK buttons translucent. The translucent fill must also blend with
/// the backdrop instead of writing its raw source color.
#[test]
fn atomic_opaque_backdrop_survives_shadows_and_translucent_fills() {
    build_and_run(|backend| {
        let cmds = vec![
            // Opaque backdrop.
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(0.08, 0.08, 0.08, 1.0),
                border_radius: [0.0; 4],
            },
            // Full-screen shadow over the backdrop.
            RenderCommand::DrawShadow {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                shadow: Shadow {
                    color: Color::rgba(0.0, 0.0, 0.0, 0.4),
                    offset: (0.0, 0.0),
                    blur_radius: 8.0,
                    style: bitras_core::scene::MaskStyle::Normal,
                },
            },
            // Translucent purple fill (a=0.25) over shadowed backdrop.
            RenderCommand::FillRect {
                rect: Rect::new(20.0, 20.0, 160.0, 60.0),
                color: Color::rgba(0.545, 0.361, 0.965, 0.25),
                border_radius: [0.0; 4],
            },
        ];

        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();

        // 1. Interior of the translucent fill: alpha must stay opaque (255)
        //    on top of the opaque backdrop. Old behavior: ~207.
        let fill = probe(&px, 100, 50);
        assert!(
            fill.3 >= 254,
            "translucent fill over opaque backdrop must keep alpha 255, got {:?}",
            fill
        );

        // 2. The fill must be the BLENDED color (purple*0.25 + shadowed bg*0.75)
        //    ~ (44, 32, 71), not the raw unblended purple (139, 92, 246).
        assert!(
            near(fill, (44, 32, 71, 255), 12),
            "fill must blend over backdrop, got {:?}",
            fill
        );

        // 3. Pure shadow composite (below the purple fill): alpha still 255,
        //    and the color dimmed to ~0.6x of the backdrop (12, 12, 12).
        let shadow_only = probe(&px, 10, 85);
        assert!(
            shadow_only.3 >= 254,
            "shadow over opaque backdrop must keep alpha 255, got {:?}",
            shadow_only
        );
        assert!(
            near(shadow_only, (12, 12, 12, 255), 6),
            "shadowed backdrop should dim to ~(12,12,12), got {:?}",
            shadow_only
        );
    });
}

/// D-35: a masked arithmetic layer must apply the arithmetic kernel to
/// the mask-scaled source. Red backdrop, green layer, luminance mask on
/// the left half, `k2 = k3 = 1`: the left pixel is green+red (yellow) and
/// the right stays red. The old masked-arithmetic fallback used the
/// generic SourceOver composite, so the left pixel stayed green.
#[test]
fn atomic_masked_arithmetic_applies_kernel() {
    build_and_run(|backend| {
        let layer = bitras_core::scene::BlendMode::Arithmetic {
            k1: 0.0,
            k2: 1.0,
            k3: 1.0,
            k4: 0.0,
        };
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::PushLayer {
                rect: None,
                opacity: 1.0,
                blend: layer,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: Default::default(),
            },
            RenderCommand::PushMask { alpha: false },
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32 / 2.0, H as f32),
                color: Color::rgba(1.0, 1.0, 1.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::PopMask,
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(0.0, 1.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::PopLayer,
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let masked = probe(&px, 50, 50);
        assert!(
            masked.0 > 230 && masked.1 > 230 && masked.2 < 30,
            "masked arithmetic must add green over red (yellow), got {masked:?}"
        );
        let unmasked = probe(&px, 150, 50);
        assert!(
            unmasked.0 > 230 && unmasked.1 < 30 && unmasked.2 < 30,
            "the cleared mask half must keep the red backdrop, got {unmasked:?}"
        );
    });
}

/// D-35/F-096: arithmetic inside a nested layer must composite into the
/// parent layer, not the main framebuffer. Red is the surface and blue
/// fills the outer layer; the inner arithmetic layer replaces the blue
/// with green (`k3 = 0`), so the final pixel is green. Writing to the
/// main FBO instead left blue in the outer layer, which painted over it.
#[test]
fn atomic_nested_arithmetic_composites_into_layer() {
    build_and_run(|backend| {
        let arith = bitras_core::scene::BlendMode::Arithmetic {
            k1: 0.0,
            k2: 1.0,
            k3: 0.0,
            k4: 0.0,
        };
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::PushLayer {
                rect: None,
                opacity: 1.0,
                blend: bitras_core::scene::BlendMode::SourceOver,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: Default::default(),
            },
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::PushLayer {
                rect: None,
                opacity: 1.0,
                blend: arith,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: Default::default(),
            },
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(0.0, 1.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::PopLayer,
            RenderCommand::PopLayer,
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let center = probe(&px, 100, 50);
        assert!(
            center.1 > 230 && center.0 < 30 && center.2 < 30,
            "nested arithmetic must composite into the parent layer (green), got {center:?}"
        );
    });
}

/// F-096/F-204: a blurred drop shadow inside an isolated layer must be
/// part of that layer's content. With layer opacity 0 the shadow must
/// disappear; the old path composited the blur straight onto the main
/// framebuffer and left a black blob on top of the red surface.
#[test]
fn atomic_shadow_inside_layer_respects_layer_opacity() {
    build_and_run(|backend| {
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, W as f32, H as f32),
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::PushLayer {
                rect: None,
                opacity: 0.0,
                blend: bitras_core::scene::BlendMode::SourceOver,
                blur: 0.0,
                offset: [0.0, 0.0],
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                lighting: None,
                mask_style: Default::default(),
            },
            RenderCommand::draw_shadow(
                Rect::new(70.0, 30.0, 60.0, 40.0),
                Shadow {
                    color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                    offset: (0.0, 0.0),
                    blur_radius: 8.0,
                    style: bitras_core::scene::MaskStyle::Normal,
                },
            ),
            RenderCommand::PopLayer,
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let center = probe(&px, 100, 50);
        assert!(
            center.0 > 230 && center.1 < 30 && center.2 < 30,
            "a zero-opacity layer must hide its shadow (red), got {center:?}"
        );
    });
}

/// D-34: a glass panel wider than the blur texture budget must still blur
/// its backdrop (downscaled) instead of painting a flat tint.
#[test]
fn atomic_large_glass_blurs_downscaled_backdrop() {
    const LW: u32 = 4200;
    const LH: u32 = 200;
    build_and_run_sized(LW, LH, |backend| {
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, 2100.0, LH as f32),
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::FillRect {
                rect: Rect::new(2100.0, 0.0, 2100.0, LH as f32),
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::DrawGlass {
                rect: Rect::new(0.0, 50.0, LW as f32, 100.0),
                blur_radius: 16.0,
                tint: Color::rgba(1.0, 1.0, 1.0, 0.0),
                border_radius: [0.0; 4],
            },
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let edge = probe_w(&px, LW, 2100, 100);
        assert!(
            edge.0 > 40 && edge.2 > 40,
            "large glass must blur across the red/blue edge, got {edge:?}"
        );
        let left = probe_w(&px, LW, 300, 100);
        assert!(
            left.0 > 200 && left.2 < 60,
            "backdrop far from the edge should stay red, got {left:?}"
        );
    });
}

/// D-34: a shadow wider than the blur texture budget must still blur rather
/// than collapsing into a hard rect with a fabricated alpha.
#[test]
fn atomic_large_shadow_blurs_instead_of_hard_rect() {
    const LW: u32 = 4200;
    const LH: u32 = 200;
    build_and_run_sized(LW, LH, |backend| {
        let cmds = vec![
            RenderCommand::FillRect {
                rect: Rect::new(0.0, 0.0, LW as f32, LH as f32),
                color: Color::rgba(1.0, 1.0, 1.0, 1.0),
                border_radius: [0.0; 4],
            },
            RenderCommand::draw_shadow(
                Rect::new(0.0, 80.0, LW as f32, 40.0),
                Shadow {
                    color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                    offset: (0.0, 0.0),
                    blur_radius: 16.0,
                    style: bitras_core::scene::MaskStyle::Normal,
                },
            ),
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        // 10px above the rect: the old hard-rect fallback left pure white.
        let above = probe_w(&px, LW, 2100, 70);
        assert!(
            above.0 < 240,
            "large shadow must bleed above the rect, got {above:?}"
        );
        // Centre of the rect: a real blur is nearly opaque; the old
        // fabricated alpha was 1/(1+16*0.15) ~ 0.29.
        let center = probe_w(&px, LW, 2100, 100);
        assert!(
            center.0 < 100,
            "large shadow must keep its opacity, got {center:?}"
        );
    });
}
