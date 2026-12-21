//! tests split part 1 (WP-19 pure move).

use super::*;

/// The stencil counter is 8 bits, not 8 levels: a 17-deep stream must
/// record all 17 pushes instead of silently dropping the 9th..17th.
#[test]
fn test_vulkan_deep_clip_records_beyond_eight() {
    let mut backend = VulkanBackend::new(96, 64);
    let mut cmds = Vec::new();
    for i in 0..17 {
        let inset = i as f32;
        cmds.push(RenderCommand::set_clip_path(
            rect_path(inset, inset, 96.0 - 2.0 * inset, 64.0 - 2.0 * inset),
            ClipRule::NonZero,
        ));
    }
    cmds.push(RenderCommand::reset_clip_path());
    backend.begin_frame();
    backend.execute(&cmds);
    assert_eq!(
        backend.clip_ops.len(),
        34,
        "17 pushes + 17 reset pops (the old 8-level cap stopped at 8 + 8)"
    );
    assert!(
        backend.clip_ops[..17].iter().all(|op| op.push),
        "all 17 pushes are recorded"
    );
    assert_eq!(backend.clip_depth, 0, "reset unwinds every level");
}

#[test]
fn test_vulkan_clip_path_masks_pixels() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP clip_path_masks_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::set_clip_path(rect_path(0.0, 0.0, 48.0, 64.0), ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ]);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };
    let (r, g, b) = at(10, 32);
    assert!(
        r > 180 && g < 80 && b < 80,
        "inside clip must be red: ({r},{g},{b})"
    );
    let (r, g, b) = at(80, 32);
    assert!(
        r < 80 && g < 80 && b < 80,
        "outside clip must stay black: ({r},{g},{b})"
    );
}

#[test]
fn test_vulkan_nested_clip_intersects_and_reset_clears_all() {
    let mut backend = VulkanBackend::new(96, 64);
    if let Err(e) = backend.init() {
        eprintln!("SKIP nested_clip_intersects: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    backend.begin_frame();
    backend.execute(&[
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::set_clip_path(rect_path(0.0, 0.0, 48.0, 64.0), ClipRule::NonZero),
        RenderCommand::set_clip_path(rect_path(0.0, 0.0, 96.0, 32.0), ClipRule::NonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 96.0, 64.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        // One reset returns to the full surface, matching GL/software.
        RenderCommand::reset_clip_path(),
        RenderCommand::fill_rect(
            Rect::new(48.0, 32.0, 48.0, 32.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
    ]);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };
    let (r, g, b) = at(10, 10);
    assert!(
        r > 180 && b < 80,
        "inside both clips must be red: ({r},{g},{b})"
    );
    let (r, g, b) = at(10, 50);
    assert!(
        r < 80 && b < 80,
        "outside the nested clip must stay black: ({r},{g},{b})"
    );
    let (r, g, b) = at(80, 10);
    assert!(
        r < 80 && b < 80,
        "outside the outer clip must stay black: ({r},{g},{b})"
    );
    let (r, g, b) = at(80, 50);
    assert!(
        b > 180 && r < 80,
        "reset must restore the full surface: ({r},{g},{b})"
    );
}

/// A gradient on a rotated node must follow the rotation instead of
/// being replaced by its screen-space AABB with an unrotated ramp.
#[test]
fn test_vulkan_transformed_gradient_follows_rotation() {
    use bitras_core::color::{Gradient, GradientStop, LinearGradient};
    use bitras_core::scene::{Fill, Material, Node, NodeKind, RectNode, Scene};

    let mut backend = VulkanBackend::new(80, 80);
    if let Err(e) = backend.init() {
        eprintln!("SKIP transformed_gradient_follows_rotation: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let (s, c) = (45.0f32).to_radians().sin_cos();
    let (cx, cy) = (40.0f32, 40.0f32);
    let rotate: [f32; 16] = [
        c,
        s,
        0.0,
        0.0,
        -s,
        c,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        cx - c * cx + s * cy,
        cy - s * cx - c * cy,
        0.0,
        1.0,
    ];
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
    let mut scene = Scene::new();
    scene.add(Node {
        transform: Some(rotate),
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Rect(RectNode {
            rect: Rect::new(20.0, 20.0, 40.0, 40.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Gradient(Gradient::Linear(LinearGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp: bitras_core::color::InterpSpace::Srgb,
                start: (20.0, 40.0),
                end: (60.0, 40.0),
                stops,
                dither: false,
            })),
            shadow: None,
        }),
    });
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, _, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    assert_eq!(
        at(14, 14).3,
        0,
        "the rotated gradient must not fill its AABB corner"
    );
    assert!(at(40, 14).3 > 200, "the diamond's top vertex must paint");
    for (x, y) in [(55, 30), (25, 50)] {
        let (r, g, b, a) = at(x, y);
        assert!(
            a > 200 && r > 70 && b > 70 && g < 40,
            "the ramp must stay perpendicular to the rotated axis at ({x},{y}), got ({r},{g},{b},{a})"
        );
    }
}

/// `StrokeRect` used to emit a filled rect (`draw_type` is ignored by the
/// color shader), so a bordered node covered its own interior. A 2px
/// border must leave the centre clear and colour only the ring.
#[test]
fn test_vulkan_stroke_rect_is_a_border_not_a_fill() {
    let mut backend = VulkanBackend::new(40, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP stroke_rect_is_a_border_not_a_fill: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    backend.begin_frame();
    backend.execute(&[RenderCommand::stroke_rect(
        Rect::new(8.0, 8.0, 24.0, 24.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
        2.0,
    )]);
    backend.end_frame();
    let (w, _, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    let (r, g, b, a) = at(8, 20);
    assert!(
        b > 200 && a > 200,
        "left border must be blue, got ({r},{g},{b},{a})"
    );
    let (r, g, b, a) = at(20, 20);
    assert_eq!(
        (r, g, b, a),
        (0, 0, 0, 0),
        "a 2px border must leave the interior empty"
    );
}

/// The rounded variant must follow the arc: the corner outside the ring
/// stays clear while the straight edge and the centre behave as above.
#[test]
fn test_vulkan_stroke_rect_rounded_is_a_ring() {
    let mut backend = VulkanBackend::new(40, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP stroke_rect_rounded_is_a_ring: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    backend.begin_frame();
    backend.execute(&[RenderCommand::stroke_rect_rounded(
        Rect::new(8.0, 8.0, 24.0, 24.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
        2.0,
        [8.0; 4],
    )]);
    backend.end_frame();
    let (w, _, px) = backend.pixels();
    let w = w as usize;
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    let (_, _, b, a) = at(20, 8);
    assert!(b > 200 && a > 200, "top border must be blue, got ({b},{a})");
    let (_, _, _, ca) = at(20, 20);
    assert_eq!(ca, 0, "rounded border must leave the interior empty");
    let (_, _, _, corner) = at(8, 8);
    assert_eq!(corner, 0, "pixel outside the rounded corner stays clear");
}

#[test]
fn test_vulkan_stroke_path_emits_verts() {
    let mut path = Path2D::new();
    path.move_to(10.0, 50.0);
    path.line_to(90.0, 50.0);

    let mut backend = VulkanBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[RenderCommand::stroke_path(
        path,
        Color::rgba(0.0, 0.0, 1.0, 1.0),
        3.0,
    )]);
    assert!(
        !backend.vertices.is_empty(),
        "stroke_path should emit quad vertices"
    );
}

/// F-053: node opacity group isolation (Vulkan) -- see software twin.
/// F-120: four-deep isolated layer nesting composites with
/// per-level opacity (depth cap raised 3 -> 4 on VK, 6 on WG:
/// with the old cap the innermost layer drew unisolated and
/// the center pixel was far whiter).
#[test]
fn test_vulkan_layer_depth4_pixels() {
    use bitras_core::scene::BlendMode;
    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP layer_depth4_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let layer = |opacity: f32| RenderCommand::PushLayer {
        rect: None,
        opacity,
        blend: BlendMode::SourceOver,
        blur: 0.0,
        offset: [0.0, 0.0],
        morphology: None,
        convolve: None,
        turbulence: None,
        displacement: None,
        lighting: None,
        mask_style: Default::default(),
    };
    let full = Rect::new(0.0, 0.0, 60.0, 40.0);
    let cmds = vec![
        RenderCommand::fill_rect(full, Color::rgba(1.0, 1.0, 0.0, 1.0)),
        layer(0.5),
        RenderCommand::fill_rect(full, Color::rgba(1.0, 0.0, 0.0, 1.0)),
        layer(0.5),
        RenderCommand::fill_rect(full, Color::rgba(0.0, 1.0, 0.0, 1.0)),
        layer(0.5),
        RenderCommand::fill_rect(full, Color::rgba(0.0, 0.0, 1.0, 1.0)),
        layer(0.5),
        RenderCommand::fill_rect(full, Color::rgba(1.0, 1.0, 1.0, 1.0)),
        RenderCommand::PopLayer,
        RenderCommand::PopLayer,
        RenderCommand::PopLayer,
        RenderCommand::PopLayer,
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_, _, px) = backend.pixels();
    let i = (20 * 60 + 30) * 4;
    let (r, g, b) = (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32);
    // Innermost-first: white@.5/blue, then @.5/green, @.5/red,
    // @.5/yellow -> (0.8125, 0.6875, 0.125) = (207, 175, 32).
    assert!((r - 207).abs() <= 12, "r={r} (want ~207)");
    assert!((g - 175).abs() <= 12, "g={g} (want ~175)");
    assert!((b - 32).abs() <= 12, "b={b} (want ~32)");
}

#[test]
fn test_vulkan_node_opacity_group_isolation_pixels() {
    use bitras_core::scene::{Fill, Material, Node, RectNode, Scene};

    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP node_opacity_group_isolation_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(1.0, 1.0, 1.0, 1.0)),
        shadow: None,
    }));
    let mut node = Node::rect(RectNode {
        rect: Rect::new(10.0, 10.0, 40.0, 20.0),
        border_radius: [0.0; 4],
        border_width: 6.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        shadow: None,
    });
    node.opacity = 0.5;
    scene.add(node);
    let cmds = bitras_core::render_graph::build(&scene);

    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 40));
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };
    let ov = at(13, 13);
    assert!(ov.1 > 100, "isolated overlap must be mid-gray: {ov:?}");
    let center = at(30, 20);
    assert!(
        center.0 > 200 && center.1 > 100 && center.1 < 170,
        "fill-only area is 50% red over white: {center:?}"
    );
}

/// F-065: clip Difference (VK stencil counter with frame cover).
#[test]
fn test_vulkan_clip_op_difference_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::{ClipCombine, ClipRule};

    let mut backend = VulkanBackend::new(60, 40);
    if let Err(e) = backend.init() {
        eprintln!("SKIP clip_op_difference_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut clip_a = Path2D::new();
    clip_a.add_rect(bitras_core::geometry::Rect::new(0.0, 0.0, 40.0, 40.0));
    let mut clip_b = Path2D::new();
    clip_b.add_rect(bitras_core::geometry::Rect::new(20.0, 0.0, 40.0, 40.0));
    let cmds = vec![
        RenderCommand::clip_op(clip_a.clone(), ClipRule::NonZero, ClipCombine::Intersect),
        RenderCommand::clip_op(clip_b.clone(), ClipRule::NonZero, ClipCombine::Difference),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 60.0, 40.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_, _, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (px[i] as i32, px[i + 3] as i32)
    };
    assert!(at(10, 20).0 > 200, "A minus B keeps left: {:?}", at(10, 20));
    assert_eq!(at(30, 20).1, 0, "overlap cleared: {:?}", at(30, 20));
    assert_eq!(at(50, 20).1, 0, "outside A clear: {:?}", at(50, 20));
}

/// F-063: inverse fill/clip paint the complement (VK frame cover).
#[test]
fn test_vulkan_inverse_fill_rules_pixels() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let mut probe = VulkanBackend::new(60, 40);
    if let Err(e) = probe.init() {
        eprintln!("SKIP inverse_fill_rules_pixels: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |cmds: Vec<RenderCommand>| {
        let mut backend = VulkanBackend::new(60, 40);
        if backend.init().is_err() {
            return Vec::new();
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        backend.pixels().2
    };
    let mut rect = Path2D::new();
    rect.move_to(15.0, 10.0)
        .line_to(45.0, 10.0)
        .line_to(45.0, 30.0)
        .line_to(15.0, 30.0)
        .close();
    let px = render(vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 60.0, 40.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::fill_path(
            rect.clone(),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
            ClipRule::InverseEvenOdd,
        ),
    ]);
    let at = |buf: &[u8], x: usize, y: usize| -> (i32, i32, i32, i32) {
        let i = (y * 60 + x) * 4;
        (
            buf.get(i).copied().unwrap_or(0) as i32,
            buf.get(i + 1).copied().unwrap_or(0) as i32,
            buf.get(i + 2).copied().unwrap_or(0) as i32,
            buf.get(i + 3).copied().unwrap_or(0) as i32,
        )
    };
    assert!(
        at(&px, 30, 20).0 < 80,
        "inside inverse fill stays backdrop: {:?}",
        at(&px, 30, 20)
    );
    assert!(
        at(&px, 5, 5).0 > 200,
        "outside inverse fill paints red: {:?}",
        at(&px, 5, 5)
    );

    let px = render(vec![
        RenderCommand::set_clip_path(rect.clone(), ClipRule::InverseNonZero),
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 60.0, 40.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
        RenderCommand::reset_clip_path(),
    ]);
    assert_eq!(
        at(&px, 30, 20).3,
        0,
        "inside inverse clip stays clear: {:?}",
        at(&px, 30, 20)
    );
    assert!(
        at(&px, 5, 5).1 > 200,
        "outside inverse clip paints green: {:?}",
        at(&px, 5, 5)
    );
}

/// F-075: Fill::Image tiles through a rect fill (VK).
#[test]
fn test_vulkan_rect_image_fill_pixels() {
    use bitras_core::scene::{Fill, ImageFilter, ImageRepeat, Node, RectNode, Scene};

    let mut probe = VulkanBackend::new(4, 1);
    if let Err(e) = probe.init() {
        eprintln!("SKIP rect_image_fill: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id = bitras_core::image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 4.0, 1.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: bitras_core::scene::Material::Solid,
        fill: Fill::Image {
            handle: bitras_core::resources::handle::ImageHandle(id),
            repeat: ImageRepeat::Repeat,
            filter: ImageFilter::Nearest,
        },
        shadow: None,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = VulkanBackend::new(4, 1);
    if backend.init().is_err() {
        bitras_core::image_store::unregister_image(id);
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    bitras_core::image_store::unregister_image(id);
    let (_, _, px) = backend.pixels();
    let at = |x: usize| (px[x * 4], px[x * 4 + 1], px[x * 4 + 2], px[x * 4 + 3]);
    assert_eq!(at(0), (255, 0, 0, 255), "tile1 red");
    assert_eq!(at(3), (0, 255, 0, 255), "tile2 green");
}

/// F-078: arithmetic blend adds layer over backdrop (VK).
#[test]
fn test_vulkan_arithmetic_blend_pixels() {
    use bitras_core::scene::BlendMode;

    let mut probe = VulkanBackend::new(20, 10);
    if let Err(e) = probe.init() {
        eprintln!("SKIP arithmetic_blend: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
        RenderCommand::PushLayer {
            rect: None,
            opacity: 1.0,
            blend: BlendMode::Arithmetic {
                k1: 0.0,
                k2: 1.0,
                k3: 1.0,
                k4: 0.0,
            },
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
            Rect::new(5.0, 0.0, 10.0, 10.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ];
    let mut backend = VulkanBackend::new(20, 10);
    if backend.init().is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    assert_eq!(at(7, 5), (255, 0, 255, 255), "overlap adds to magenta");
    assert_eq!(at(2, 5), (0, 0, 255, 255), "backdrop-only preserved");
    assert_eq!(at(12, 5), (255, 0, 0, 255), "layer-only paints");
}

/// D-31 (F-253): a leaf-plain layer with `rect` renders into a
/// content-sized target at its surface origin (verts rewritten
/// into target texel coords), clips at the target edge,
/// composites back, and restores surface dims for what follows.
#[test]
fn test_vulkan_sized_layer_pixels() {
    use bitras_core::scene::{BlendMode, MaskStyle};

    let mut probe = VulkanBackend::new(40, 30);
    if let Err(e) = probe.init() {
        eprintln!("SKIP sized_layer: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::PushLayer {
            rect: Some(Rect::new(10.0, 8.0, 20.0, 12.0)),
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
        },
        RenderCommand::fill_rect(
            Rect::new(12.0, 10.0, 8.0, 6.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        // Extends past the layer's right edge (x=30): the sized
        // target must clip it there.
        RenderCommand::fill_rect(
            Rect::new(24.0, 14.0, 8.0, 6.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
        // After the pop, draws target the restored surface again.
        RenderCommand::fill_rect(
            Rect::new(2.0, 2.0, 4.0, 4.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
    ];
    let mut backend = VulkanBackend::new(40, 30);
    if backend.init().is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 40 + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    assert_eq!(at(14, 12), (255, 0, 0, 255), "inside the sized layer");
    assert_eq!(at(6, 14), (0, 0, 0, 0), "left of the layer stays clear");
    assert_eq!(at(28, 16), (0, 255, 0, 255), "green inside the layer edge");
    assert_eq!(at(31, 16), (0, 0, 0, 0), "green clipped at the sized edge");
    assert_eq!(at(3, 3), (0, 0, 255, 255), "post-pop draw restored");
}

/// F-269 (eval D-31): plain layers nest while sized -- an outer
/// sized layer (blue field) contains an inner sized layer
/// (red core); both composite at their surface origins via
/// innermost vertex rewrites.
#[test]
fn test_vulkan_nested_sized_layer_pixels() {
    use bitras_core::scene::{BlendMode, MaskStyle};

    let mut probe = VulkanBackend::new(40, 30);
    if let Err(e) = probe.init() {
        eprintln!("SKIP nested_sized_layer: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let plain = |rect: Option<Rect>| RenderCommand::PushLayer {
        rect,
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
    };
    let cmds = vec![
        plain(Some(Rect::new(10.0, 8.0, 20.0, 12.0))),
        RenderCommand::fill_rect(
            Rect::new(10.0, 8.0, 20.0, 12.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
        plain(Some(Rect::new(14.0, 10.0, 8.0, 6.0))),
        RenderCommand::fill_rect(
            Rect::new(16.0, 12.0, 4.0, 4.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::PopLayer,
        RenderCommand::PopLayer,
        RenderCommand::fill_rect(
            Rect::new(2.0, 2.0, 4.0, 4.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
        ),
    ];
    let mut backend = VulkanBackend::new(40, 30);
    if backend.init().is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 40 + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    assert_eq!(at(17, 13), (255, 0, 0, 255), "inner red core");
    assert_eq!(at(11, 9), (0, 0, 255, 255), "outer field only");
    assert_eq!(
        at(21, 11),
        (0, 0, 255, 255),
        "inner bounds, transparent over blue"
    );
    assert_eq!(at(31, 16), (0, 0, 0, 0), "outside outer layer");
    assert_eq!(at(3, 3), (0, 255, 0, 255), "post-pop draw restored");
}

/// F-271 (eval D-31): separable (Multiply) and arithmetic (add)
/// blends as sized candidates inside a sized ancestor.
#[test]
fn test_vulkan_sep_arith_inside_sized_layer_pixels() {
    use bitras_core::scene::{BlendMode, MaskStyle};

    let mut probe = VulkanBackend::new(44, 32);
    if let Err(e) = probe.init() {
        eprintln!("SKIP sep_arith_inside_sized: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let layer = |rect: Option<Rect>, blend: BlendMode| RenderCommand::PushLayer {
        rect,
        opacity: 1.0,
        blend,
        blur: 0.0,
        offset: [0.0, 0.0],
        morphology: None,
        convolve: None,
        turbulence: None,
        displacement: None,
        lighting: None,
        mask_style: MaskStyle::Normal,
    };
    let mut backend = VulkanBackend::new(44, 32);
    if backend.init().is_err() {
        return;
    }
    let blue_field = RenderCommand::fill_rect(
        Rect::new(8.0, 6.0, 28.0, 20.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
    );
    let red_core = RenderCommand::fill_rect(
        Rect::new(14.0, 11.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    );
    let run = |backend: &mut VulkanBackend, cmds: Vec<RenderCommand>| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_w, _h, px) = backend.pixels();
        assert_eq!(px_at(&px, 9, 7), (0, 0, 255, 255), "outer field far corner");
        assert_eq!(px_at(&px, 37, 25), (0, 0, 0, 0), "outside outer layer");
        px
    };
    fn px_at(px: &[u8], x: usize, y: usize) -> (u8, u8, u8, u8) {
        let i = (y * 44 + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    }

    // Frame 1: Multiply inside sized outer -> black core.
    let px = run(
        &mut backend,
        vec![
            layer(Some(Rect::new(8.0, 6.0, 28.0, 20.0)), BlendMode::SourceOver),
            blue_field.clone(),
            layer(Some(Rect::new(12.0, 9.0, 14.0, 14.0)), BlendMode::Multiply),
            red_core.clone(),
            RenderCommand::PopLayer,
            RenderCommand::PopLayer,
        ],
    );
    assert_eq!(
        px_at(&px, 19, 16),
        (0, 0, 0, 255),
        "multiply blue x red = black"
    );

    // Frame 2: Arithmetic add inside sized outer -> magenta.
    let px = run(
        &mut backend,
        vec![
            layer(Some(Rect::new(8.0, 6.0, 28.0, 20.0)), BlendMode::SourceOver),
            blue_field,
            layer(
                Some(Rect::new(12.0, 9.0, 14.0, 14.0)),
                BlendMode::Arithmetic {
                    k1: 0.0,
                    k2: 1.0,
                    k3: 1.0,
                    k4: 0.0,
                },
            ),
            red_core,
            RenderCommand::PopLayer,
            RenderCommand::PopLayer,
        ],
    );
    let c = px_at(&px, 19, 16);
    assert!(
        c.0 > 200 && c.2 > 200,
        "arithmetic add blue+red = magenta: {c:?}"
    );
}

/// F-272 (eval D-31): a surface-displacement layer sized to its
/// rect samples the full-surface map texel-aligned (region copy
/// into a sized scratch), shifting the content boundary by the
/// map-driven offset.
#[test]
fn test_vulkan_displacement_surface_inside_sized_layer_pixels() {
    use bitras_core::scene::{BlendMode, Displacement, DisplacementMap, MaskStyle};

    let mut probe = VulkanBackend::new(44, 32);
    if let Err(e) = probe.init() {
        eprintln!("SKIP displacement_surface_inside_sized: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let cmds = vec![
        RenderCommand::PushSurface { slot: 0 },
        RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 22.0, 32.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        ),
        RenderCommand::PopSurface,
        RenderCommand::PushLayer {
            rect: Some(Rect::new(10.0, 10.0, 20.0, 12.0)),
            opacity: 1.0,
            blend: BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: Some(Displacement {
                scale: 10.0,
                x_channel: 0,
                y_channel: 1,
                map: Some(DisplacementMap::Surface(0)),
            }),
            lighting: None,
            mask_style: MaskStyle::Normal,
        },
        RenderCommand::fill_rect(
            Rect::new(10.0, 10.0, 10.0, 12.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        RenderCommand::fill_rect(
            Rect::new(20.0, 10.0, 10.0, 12.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
        RenderCommand::PopLayer,
    ];
    let mut backend = VulkanBackend::new(44, 32);
    if backend.init().is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 44 + x) * 4;
        (px[i], px[i + 1], px[i + 2], px[i + 3])
    };
    // Map is white (R=255) for surface x<22: displacement +5px.
    assert_eq!(
        at(17, 16),
        (0, 0, 255, 255),
        "displaced sample lands in blue half"
    );
    assert_eq!(at(12, 16), (255, 0, 0, 255), "left edge stays red");
    assert_eq!(at(9, 16), (0, 0, 0, 0), "outside layer clear");
    assert_eq!(at(35, 16), (0, 0, 0, 0), "right of layer clear");
}

/// F-270 (eval D-31): filtered layers inside sized ancestors --
/// a blur candidate sized to its rect, and a fallback blur
/// layer inheriting the outer sized extent -- both blur with
/// sized scratches and layer-local texel math.
#[test]
fn test_vulkan_filtered_inside_sized_layer_pixels() {
    use bitras_core::scene::{BlendMode, MaskStyle};

    let mut probe = VulkanBackend::new(44, 32);
    if let Err(e) = probe.init() {
        eprintln!("SKIP filtered_inside_sized: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let layer = |rect: Option<Rect>, blur: f32| RenderCommand::PushLayer {
        rect,
        opacity: 1.0,
        blend: BlendMode::SourceOver,
        blur,
        offset: [0.0, 0.0],
        morphology: None,
        convolve: None,
        turbulence: None,
        displacement: None,
        lighting: None,
        mask_style: MaskStyle::Normal,
    };
    let mut backend = VulkanBackend::new(44, 32);
    if backend.init().is_err() {
        return;
    }
    let blue_field = RenderCommand::fill_rect(
        Rect::new(8.0, 6.0, 28.0, 20.0),
        Color::rgba(0.0, 0.0, 1.0, 1.0),
    );
    let red_core = RenderCommand::fill_rect(
        Rect::new(14.0, 11.0, 10.0, 10.0),
        Color::rgba(1.0, 0.0, 0.0, 1.0),
    );
    let run = |backend: &mut VulkanBackend, cmds: Vec<RenderCommand>| {
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_w, _h, px) = backend.pixels();
        let at = |x: usize, y: usize| {
            let i = (y * 44 + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        assert_eq!(at(19, 16), (255, 0, 0, 255), "red core center");
        let edge = at(13, 16);
        assert!(edge.0 > 20, "blur bleed left of red edge: {edge:?}");
        assert_eq!(at(9, 7), (0, 0, 255, 255), "outer field far corner");
        assert_eq!(at(37, 25), (0, 0, 0, 0), "outside outer layer");
    };

    // Frame 1: the blur layer itself is sized to its rect.
    run(
        &mut backend,
        vec![
            layer(Some(Rect::new(8.0, 6.0, 28.0, 20.0)), 0.0),
            blue_field.clone(),
            layer(Some(Rect::new(12.0, 9.0, 14.0, 14.0)), 2.0),
            red_core.clone(),
            RenderCommand::PopLayer,
            RenderCommand::PopLayer,
        ],
    );
    // Frame 2: fallback blur layer inheriting the sized extent.
    run(
        &mut backend,
        vec![
            layer(Some(Rect::new(8.0, 6.0, 28.0, 20.0)), 0.0),
            blue_field,
            layer(None, 2.0),
            red_core,
            RenderCommand::PopLayer,
            RenderCommand::PopLayer,
        ],
    );
}

/// F-077: bicubic upscale diverges from bilinear at the edge (VK).
#[test]
fn test_vulkan_image_bicubic_pixels() {
    let mut probe = VulkanBackend::new(16, 1);
    if let Err(e) = probe.init() {
        eprintln!("SKIP image_bicubic: Vulkan init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let id = bitras_core::image_store::register_image(
        4,
        1,
        vec![
            0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255,
        ],
    )
    .expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);
    let render = |filter| {
        let cmds = vec![RenderCommand::draw_image_styled(
            Rect::new(0.0, 0.0, 16.0, 1.0),
            handle,
            1.0,
            0.0,
            filter,
        )];
        let mut backend = VulkanBackend::new(16, 1);
        if backend.init().is_err() {
            return Vec::new();
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        (0..16).map(|i| px[i * 4] as i32).collect::<Vec<_>>()
    };
    let bilin = render(bitras_core::scene::ImageFilter::Bilinear);
    let bicubic = render(bitras_core::scene::ImageFilter::Bicubic);
    bitras_core::image_store::unregister_image(id);
    assert!(
        bilin[0] < 40 && bilin[15] > 215,
        "bilinear endpoints: {bilin:?}"
    );
    assert!(
        bicubic[0] < 40 && bicubic[15] > 215,
        "bicubic endpoints: {bicubic:?}"
    );
    let max_diff = bilin
        .iter()
        .zip(&bicubic)
        .map(|(a, b)| (a - b).abs())
        .max()
        .unwrap_or(0);
    assert!(
        max_diff > 6,
        "bicubic must diverge: bilin={bilin:?} bicubic={bicubic:?}"
    );
}

// WP-19: remaining tests split into submodules (pure move).
mod sub;
