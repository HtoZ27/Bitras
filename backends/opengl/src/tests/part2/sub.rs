//! part2 split part 1 (WP-19 pure move).

use super::*;

/// F-020: radial `spread` reaches the fragment shader (`u_rg_spread`):
/// with Repeat, a point two radii out samples the ramp start again
/// instead of Pad's last stop.
#[test]
fn test_gl_fill_gradient_radial_repeat_tiles() {
    use bitras_core::color::{Gradient, GradientSpread, GradientStop, RadialGradient};

    with_headless_gl(96, 64, "gl_fill_gradient_radial_repeat", |backend| {
        let stops = vec![
            GradientStop {
                offset: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            },
            GradientStop {
                offset: 1.0,
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
            },
        ];
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 96.0, 64.0),
                Color::rgba(0.04, 0.04, 0.04, 1.0),
            ),
            RenderCommand::FillGradient {
                rect: Rect::new(0.0, 0.0, 96.0, 64.0),
                gradient: Gradient::Radial(RadialGradient {
                    center: (48.0, 32.0),
                    radius: 20.0,
                    focal_radius: 0.0,
                    focal_center: (48.0, 32.0),
                    spread: GradientSpread::Repeat,
                    interp: bitras_core::color::InterpSpace::Srgb,
                    stops,
                    dither: false,
                }),
                border_radius: [0.0; 4],
            },
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 96 + x) * 4;
            (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
        };
        // dist 40 = 2 radii -> t wraps to 0 -> red (Pad would be blue).
        let (r, _g, b) = at(88, 32);
        assert!(
            r > 180 && b < 80,
            "repeat must restart the ramp two radii out: ({r},{b})"
        );
        // dist 30 = 1.5 radii -> t wraps to 0.5 -> purple-ish.
        let (r, _g, b) = at(78, 32);
        assert!(
            r > 80 && b > 80,
            "repeat midpoint must blend both stops: ({r},{b})"
        );
    });
}

/// Radial gradients stayed exact through the fragment shader but ignored
/// `border_radius`: a rounded panel painted the full square. The shader
/// now runs over the tessellated rounded outline, so corners stay cut.
/// F-042: radial Decal is transparent beyond the radius (GL
/// shader mode 3) instead of padding the last stop.
#[test]
fn test_gl_fill_gradient_radial_decal() {
    use bitras_core::color::{Gradient, GradientSpread, GradientStop, RadialGradient};

    with_headless_gl(96, 64, "gl_fill_gradient_radial_decal", |backend| {
        let stops = vec![
            GradientStop {
                offset: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            },
            GradientStop {
                offset: 1.0,
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
            },
        ];
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 96.0, 64.0),
                Color::rgba(0.04, 0.04, 0.04, 1.0),
            ),
            RenderCommand::FillGradient {
                rect: Rect::new(0.0, 0.0, 96.0, 64.0),
                gradient: Gradient::Radial(RadialGradient {
                    spread: GradientSpread::Decal,
                    interp: bitras_core::color::InterpSpace::Srgb,
                    center: (48.0, 32.0),
                    radius: 20.0,
                    focal_radius: 0.0,
                    focal_center: (48.0, 32.0),
                    stops,
                    dither: false,
                }),
                border_radius: [0.0; 4],
            },
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 96 + x) * 4;
            (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
        };
        let (r, g, b) = at(48, 32);
        assert!(r > 200 && g < 80, "centre must be red: ({r},{g},{b})");
        let (r, g, b) = at(90, 32);
        assert!(
            r < 40 && g < 40 && b < 40,
            "beyond the radius Decal must show the background: ({r},{g},{b})"
        );
    });
}

/// F-041: a 12-stop radial gradient retains stops past the old
/// 8-stop cap -- beyond the radius the Pad color must be the red
/// 12th stop, not the gray stop-7 (GL uniform-array path).
#[test]
fn test_gl_fill_gradient_radial_twelve_stops() {
    use bitras_core::color::{Gradient, GradientStop, RadialGradient};

    with_headless_gl(96, 64, "gl_fill_gradient_radial_12stops", |backend| {
        let stops: Vec<GradientStop> = (0..12)
            .map(|i| {
                let v = i as f32 / 11.0;
                GradientStop {
                    offset: v,
                    color: if i == 11 {
                        Color::rgba(1.0, 0.0, 0.0, 1.0)
                    } else {
                        Color::rgba(v, v, v, 1.0)
                    },
                }
            })
            .collect();
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 96.0, 64.0),
                Color::rgba(0.04, 0.04, 0.04, 1.0),
            ),
            RenderCommand::FillGradient {
                rect: Rect::new(0.0, 0.0, 96.0, 64.0),
                gradient: Gradient::Radial(RadialGradient {
                    spread: bitras_core::color::GradientSpread::Pad,
                    interp: bitras_core::color::InterpSpace::Srgb,
                    center: (48.0, 32.0),
                    radius: 20.0,
                    focal_radius: 0.0,
                    focal_center: (48.0, 32.0),
                    stops,
                    dither: false,
                }),
                border_radius: [0.0; 4],
            },
        ];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let i = (32 * 96 + 90) * 4;
        assert!(
            px[i] > 200 && px[i + 1] < 80 && px[i + 2] < 80,
            "12th stop (red) must pad beyond the radius: ({},{},{})",
            px[i],
            px[i + 1],
            px[i + 2]
        );
    });
}

/// D-11: radial gradients wider than the 32-stop shader uniforms take
/// the shared mesh path (no truncation), so stops past 32 still paint.
#[test]
fn test_gl_fill_gradient_radial_over_32_stops_uses_mesh() {
    use bitras_core::color::{Gradient, GradientStop, RadialGradient};

    with_headless_gl(96, 64, "gl_fill_gradient_radial_over_32", |backend| {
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
        let cmds = vec![RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 96.0, 64.0),
            gradient: Gradient::Radial(RadialGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                center: (48.0, 32.0),
                radius: 20.0,
                focal_radius: 0.0,
                focal_center: (48.0, 32.0),
                stops,
                dither: false,
            }),
            border_radius: [0.0; 4],
        }];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let i = (32 * 96 + 66) * 4;
        assert!(
            px[i] > 200 && px[i + 1] < 80 && px[i + 2] < 80,
            "stops past 32 must render red at t=0.9: ({},{},{})",
            px[i],
            px[i + 1],
            px[i + 2]
        );
    });
}

#[test]
fn test_gl_fill_gradient_radial_stops_and_radius() {
    use bitras_core::color::{Gradient, GradientStop, RadialGradient};

    with_headless_gl(
        96,
        64,
        "gl_fill_gradient_radial_stops_and_radius",
        |backend| {
            let stops = vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                },
                GradientStop {
                    offset: 0.5,
                    color: Color::rgba(0.0, 1.0, 0.0, 1.0),
                },
                GradientStop {
                    offset: 1.0,
                    color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                },
            ];
            let cmds = vec![
                RenderCommand::fill_rect(
                    Rect::new(0.0, 0.0, 96.0, 64.0),
                    Color::rgba(0.04, 0.04, 0.04, 1.0),
                ),
                RenderCommand::FillGradient {
                    rect: Rect::new(0.0, 0.0, 96.0, 64.0),
                    gradient: Gradient::Radial(RadialGradient {
                        spread: bitras_core::color::GradientSpread::Pad,
                        interp: bitras_core::color::InterpSpace::Srgb,
                        center: (48.0, 32.0),
                        radius: 20.0,
                        focal_radius: 0.0,
                        focal_center: (48.0, 32.0),
                        stops,
                        dither: false,
                    }),
                    border_radius: [16.0; 4],
                },
            ];
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            let px = backend.pixels();
            let w = 96usize;
            let at = |x: usize, y: usize| {
                let i = (y * w + x) * 4;
                (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
            };

            let (r, g, b) = at(48, 32);
            assert!(
                r > 200 && g < 60 && b < 60,
                "centre must be red: ({r},{g},{b})"
            );
            let (r, g, b) = at(58, 32);
            assert!(
                g > 180 && r < 80 && b < 60,
                "half-radius must be green: ({r},{g},{b})"
            );
            let (r, g, b) = at(90, 32);
            assert!(
                b > 200 && r < 60,
                "beyond radius must be Pad blue: ({r},{g},{b})"
            );
            let (r, g, b) = at(1, 1);
            assert!(
                r < 40 && g < 40 && b < 40,
                "rounded corner must stay background: ({r},{g},{b})"
            );
        },
    );
}

/// Sweep gradients were the missing portable gradient kind: tiny-skia,
/// vello and peniko all support conic ramps. The shared sweep mesh must
/// place the start at +X, run clockwise through the quadrants, pad outside
/// the arc, and keep hard seams hard on the GPU path.
#[test]
fn test_gl_fill_gradient_sweep_angles_and_seam() {
    use bitras_core::color::{Gradient, GradientStop, SweepGradient};

    with_headless_gl(
        96,
        64,
        "gl_fill_gradient_sweep_angles_and_seam",
        |backend| {
            let stops = vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                },
                GradientStop {
                    offset: 0.25,
                    color: Color::rgba(0.0, 1.0, 0.0, 1.0),
                },
                GradientStop {
                    offset: 0.5,
                    color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                },
                GradientStop {
                    offset: 0.75,
                    color: Color::rgba(1.0, 1.0, 1.0, 1.0),
                },
            ];
            let cmds = vec![
                RenderCommand::fill_rect(
                    Rect::new(0.0, 0.0, 96.0, 64.0),
                    Color::rgba(0.04, 0.04, 0.04, 1.0),
                ),
                RenderCommand::FillGradient {
                    rect: Rect::new(0.0, 0.0, 96.0, 64.0),
                    gradient: Gradient::Sweep(SweepGradient {
                        center: (48.0, 32.0),
                        start_angle: 0.0,
                        end_angle: std::f32::consts::TAU,
                        interp: bitras_core::color::InterpSpace::Srgb,
                        stops,
                        dither: false,
                    }),
                    border_radius: [16.0; 4],
                },
            ];
            backend.begin_frame();
            backend.execute(&cmds);
            backend.end_frame();
            let px = backend.pixels();
            let at = |x: usize, y: usize| {
                let i = (y * 96 + x) * 4;
                (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
            };

            // +X seam, sampled just above (end of the turn) and just below
            // (start of the turn): the two sides must be the last and first
            // stops, not a smeared ramp across the seam.
            let (r, g, b) = at(80, 28);
            assert!(
                r > 200 && g > 200 && b > 200,
                "above seam pads to white: ({r},{g},{b})"
            );
            let (r, g, b) = at(80, 36);
            assert!(
                r > 200 && g < 60 && b < 40,
                "below seam starts red: ({r},{g},{b})"
            );
            // Clockwise quadrants in a Y-down frame: +Y, -X, -Y.
            let (r, g, b) = at(48, 56);
            assert!(
                g > 200 && r < 60 && b < 60,
                "quarter turn is green: ({r},{g},{b})"
            );
            let (r, g, b) = at(16, 32);
            assert!(
                b > 200 && r < 60 && g < 60,
                "half turn is blue: ({r},{g},{b})"
            );
            let (r, g, b) = at(48, 8);
            assert!(
                r > 200 && g > 200 && b > 200,
                "three-quarter turn is white: ({r},{g},{b})"
            );
            let (r, g, b) = at(2, 2);
            assert!(
                r < 40 && g < 40 && b < 40,
                "rounded corner stays background: ({r},{g},{b})"
            );
        },
    );
}

/// A sweep under a rotated node must rotate with it. The sweeps seam is
/// moved by the paint transform (not by passing `end_angle > TAU`), which
/// is exactly the reference contract; the transformed mesh must honour it.
#[test]
fn test_gl_transformed_sweep_moves_the_seam() {
    use bitras_core::color::{Gradient, GradientStop, SweepGradient};

    with_headless_gl(96, 64, "gl_transformed_sweep_moves_the_seam", |backend| {
        let stops = vec![
            GradientStop {
                offset: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            },
            GradientStop {
                offset: 1.0,
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
            },
        ];
        // +90 degrees around (48,32), column-major.
        let transform = [
            0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 80.0, -16.0, 0.0, 1.0,
        ];
        let cmds = vec![RenderCommand::FillGradientTransformed {
            rect: Rect::new(0.0, 0.0, 96.0, 64.0),
            gradient: Gradient::Sweep(SweepGradient {
                center: (48.0, 32.0),
                start_angle: 0.0,
                end_angle: std::f32::consts::TAU,
                interp: bitras_core::color::InterpSpace::Srgb,
                stops,
                dither: false,
            }),
            border_radius: [0.0; 4],
            transform,
        }];
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let px = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 96 + x) * 4;
            (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
        };

        // Local +X now points down: just left of that ray is the start
        // (red), just right of it is the end of the turn (blue).
        let (r, g, b) = at(44, 56);
        assert!(
            r > 200 && b < 60,
            "start side of the rotated seam is red: ({r},{g},{b})"
        );
        let (r, g, b) = at(52, 56);
        assert!(
            b > 200 && r < 60,
            "end side of the rotated seam is blue: ({r},{g},{b})"
        );
        // Screen right is local -Y (t = 0.75): mostly blue.
        let (r, g, b) = at(76, 32);
        assert!(
            b > 180 && r < 80,
            "rotated quarter is mostly blue: ({r},{g},{b})"
        );
    });
}

/// Glass must honour an active stencil clip. The blur passes render into
/// a stencil-less FBO, but the final composite targets the main FBO and
/// must run with `STENCIL_TEST` re-enabled; otherwise a clipped panel
/// paints outside its clip (same leak class as text/shadow).
///
/// The same context also covers clip-rule handling and SVG fitting.
#[test]
fn test_gl_glass_clips_and_svg_fit() {
    use khronos_egl as egl;

    let _egl_guard = EGL_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    const W: u32 = 96;
    const H: u32 = 64;

    macro_rules! skip {
        ($msg:expr) => {{
            eprintln!("SKIP gl_glass_respects_clip: {0}", $msg);
            if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
                panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
            }
            return;
        }};
    }

    // SAFETY: khronos-egl dynamic loading dlopens the system libEGL; a load failure returns Err (handled by the caller's skip path) and no function pointer is called before a successful load.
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
    // SAFETY: DEFAULT_DISPLAY is an opaque native-display token; eglGetDisplay dereferences no Rust pointer.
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
        W as egl::Int,
        egl::HEIGHT,
        H as egl::Int,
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
        skip!("eglCreateContext (GL 3.3 core) failed");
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

    // SAFETY: symbols resolve via eglGetProcAddress on the context made current above; glow tolerates null pointers for missing entry points.
    let gl = unsafe {
        glow::Context::from_loader_function(|s| {
            egl.get_proc_address(s)
                .map(|f| f as *const std::ffi::c_void)
                .unwrap_or(std::ptr::null())
        })
    };
    let mut backend = OpenGLBackend::new(gl, W, H).expect("opengl backend init");
    backend.begin_frame();
    let mut cmds = vec![RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, W as f32, H as f32),
        Color::rgba(0.04, 0.04, 0.04, 1.0),
    )];
    // Clip to the left half; the panel extends past the clip edge.
    let mut clip = bitras_core::geometry::Path2D::new();
    clip.add_rect(Rect::new(0.0, 0.0, 48.0, H as f32));
    cmds.push(RenderCommand::set_clip_path(
        clip,
        bitras_core::scene::ClipRule::NonZero,
    ));
    cmds.push(RenderCommand::draw_glass(
        Rect::new(20.0, 4.0, 60.0, 56.0),
        8.0,
        Color::rgba(0.70, 0.85, 0.90, 0.35),
        [0.0; 4],
    ));
    cmds.push(RenderCommand::reset_clip_path());
    backend.execute(&cmds);
    backend.end_frame();
    let px = backend.pixels();

    // Frame 2: two nested clips must intersect, not replace. The first
    // keeps x < 48; the second keeps y < 32; only that quadrant paints.
    backend.begin_frame();
    let mut left = bitras_core::geometry::Path2D::new();
    left.add_rect(Rect::new(0.0, 0.0, 48.0, H as f32));
    let mut top = bitras_core::geometry::Path2D::new();
    top.add_rect(Rect::new(0.0, 0.0, W as f32, 32.0));
    backend.execute(&[RenderCommand::set_clip_path(
        left,
        bitras_core::scene::ClipRule::NonZero,
    )]);
    backend.execute(&[RenderCommand::set_clip_path(
        top,
        bitras_core::scene::ClipRule::NonZero,
    )]);
    backend.execute(&[
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, W as f32, H as f32),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ]);
    backend.end_frame();
    let nested = backend.pixels();

    // Frame 4: an even-odd ring clip. The inner contour must be excluded
    // even though it has the same orientation as the outer one.
    backend.begin_frame();
    let mut ring = bitras_core::geometry::Path2D::new();
    ring.add_rect(Rect::new(16.0, 8.0, 64.0, 48.0));
    ring.add_rect(Rect::new(32.0, 20.0, 32.0, 24.0));
    backend.execute(&[
        RenderCommand::set_clip_path(ring, bitras_core::scene::ClipRule::EvenOdd),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, W as f32, H as f32),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ]);
    backend.end_frame();
    let even_odd = backend.pixels();

    // Frame 5: a 1:1 SVG viewBox fitted into the 3:2 surface. The default
    // preserveAspectRatio="xMidYMid meet" must letterbox (64px wide,
    // centered at x=16), not stretch the 20x20 shape to 19.2px wide.
    backend.begin_frame();
    let svg = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect x="0" y="0" width="20" height="20" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    backend.execute(&[RenderCommand::draw_svg(
        Rect::new(0.0, 0.0, W as f32, H as f32),
        svg,
        0.0,
    )]);
    backend.end_frame();
    let svg_fit = backend.pixels();

    // Frame 6: even-odd path fill. Both rects are wound the same way, so
    // only the rule (not the winding) can exclude the centre.
    backend.begin_frame();
    let mut eo_fill = bitras_core::geometry::Path2D::new();
    eo_fill.add_rect(Rect::new(16.0, 8.0, 64.0, 48.0));
    eo_fill.add_rect(Rect::new(32.0, 20.0, 32.0, 24.0));
    backend.execute(&[RenderCommand::fill_path(
        eo_fill,
        Color::rgba(1.0, 0.0, 0.0, 1.0),
        bitras_core::scene::ClipRule::EvenOdd,
    )]);
    backend.end_frame();
    let eo_fill_px = backend.pixels();

    // Frame 7: non-zero path fill with the same orientation. Winding is
    // two inside the inner rect, so the centre stays filled.
    backend.begin_frame();
    let mut nz_same = bitras_core::geometry::Path2D::new();
    nz_same.add_rect(Rect::new(16.0, 8.0, 64.0, 48.0));
    nz_same.add_rect(Rect::new(32.0, 20.0, 32.0, 24.0));
    backend.execute(&[RenderCommand::fill_path(
        nz_same,
        Color::rgba(1.0, 0.0, 0.0, 1.0),
        bitras_core::scene::ClipRule::NonZero,
    )]);
    backend.end_frame();
    let nz_same_px = backend.pixels();

    // Frame 8: non-zero path fill with the inner rect wound backwards.
    // Winding is zero inside, so the centre is a hole.
    backend.begin_frame();
    let mut nz_opp = bitras_core::geometry::Path2D::new();
    nz_opp.add_rect(Rect::new(16.0, 8.0, 64.0, 48.0));
    nz_opp
        .move_to(32.0, 20.0)
        .line_to(32.0, 44.0)
        .line_to(64.0, 44.0)
        .line_to(64.0, 20.0)
        .close();
    backend.execute(&[RenderCommand::fill_path(
        nz_opp,
        Color::rgba(1.0, 0.0, 0.0, 1.0),
        bitras_core::scene::ClipRule::NonZero,
    )]);
    backend.end_frame();
    let nz_opp_px = backend.pixels();

    let _ = egl.make_current(display, None, None, None);
    let _ = egl.destroy_context(display, ctx);
    let _ = egl.destroy_surface(display, surface);
    let _ = egl.terminate(display);

    let ch = |x: usize, y: usize, c: usize| px[(y * (W as usize) + x) * 4 + c];
    // Inside the clip the glass must visibly tint the dark backdrop.
    let inside = (32 * (W as usize) + 30) * 4;
    assert!(
        px[inside + 2] > 30,
        "glass inside the clip must tint (b={})",
        px[inside + 2]
    );
    // Outside the clip (panel still covers x=70) the backdrop must stay
    // untouched: the composite may not leak past the stencil mask.
    let outside = (32 * (W as usize) + 70) * 4;
    assert!(
        px[outside] < 30 && px[outside + 2] < 30,
        "glass painted outside its clip: rgb=({}, {}, {})",
        px[outside],
        px[outside + 1],
        px[outside + 2]
    );
    let _ = ch;

    let nch = |x: usize, y: usize, c: usize| nested[(y * (W as usize) + x) * 4 + c];
    assert_eq!(
        (
            nch(20, 20, 0),
            nch(20, 20, 1),
            nch(20, 20, 2),
            nch(20, 20, 3)
        ),
        (255, 255, 255, 255),
        "top-left quadrant must paint"
    );
    assert_eq!(
        nch(70, 20, 3),
        0,
        "right of the outer clip must stay clear (clips must intersect)"
    );
    assert_eq!(nch(20, 50, 3), 0, "below the inner clip must stay clear");

    let ech = |x: usize, y: usize, c: usize| even_odd[(y * (W as usize) + x) * 4 + c];
    assert_eq!(
        ech(48, 32, 3),
        0,
        "even-odd clip must exclude the inner ring"
    );
    assert_eq!(
        (
            ech(20, 32, 0),
            ech(20, 32, 1),
            ech(20, 32, 2),
            ech(20, 32, 3)
        ),
        (255, 255, 255, 255),
        "even-odd clip must keep the ring body"
    );

    let sch = |x: usize, y: usize, c: usize| svg_fit[(y * (W as usize) + x) * 4 + c];
    assert!(
        sch(20, 6, 0) > 200 && sch(20, 6, 1) < 50 && sch(20, 6, 3) > 200,
        "SVG shape must land at the centered offset: rgb=({}, {}, {})",
        sch(20, 6, 0),
        sch(20, 6, 1),
        sch(20, 6, 2)
    );
    assert_eq!(
        sch(5, 6, 3),
        0,
        "left letterbox must stay clear (SVG must not stretch)"
    );

    let eof = |x: usize, y: usize, c: usize| eo_fill_px[(y * (W as usize) + x) * 4 + c];
    assert_eq!(
        (
            eof(20, 32, 0),
            eof(20, 32, 1),
            eof(20, 32, 2),
            eof(20, 32, 3)
        ),
        (255, 0, 0, 255),
        "even-odd fill must paint the ring body"
    );
    assert_eq!(
        eof(48, 32, 3),
        0,
        "even-odd fill must exclude the inner ring"
    );

    let nzs = |x: usize, y: usize, c: usize| nz_same_px[(y * (W as usize) + x) * 4 + c];
    assert_eq!(
        (nzs(48, 32, 0), nzs(48, 32, 3)),
        (255, 255),
        "non-zero fill with equal winding must keep the centre filled"
    );

    let nzo = |x: usize, y: usize, c: usize| nz_opp_px[(y * (W as usize) + x) * 4 + c];
    assert_eq!(
        nzo(20, 32, 3),
        255,
        "non-zero fill must paint the ring body"
    );
    assert_eq!(
        nzo(48, 32, 3),
        0,
        "non-zero fill with opposite winding must exclude the centre"
    );
}
