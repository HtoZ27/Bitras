//! tests split part 2 (WP-19 pure move).

use super::*;

/// F-074: feMerge composites offset copy under source (WG).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_merge_offset_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP svg_merge_offset_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="m"><feOffset dx="10" dy="0" result="o"/><feMerge><feMergeNode in="o"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#m)"/></svg>"##).unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = WebGpuBackend::new(60, 40);
    if pollster::block_on(backend.init()).is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (
            px[i] as i32,
            px[i + 1] as i32,
            px[i + 2] as i32,
            px[i + 3] as i32,
        )
    };
    let src = at(15, 20);
    assert!(src.0 > 200 && src.3 == 255, "source rect paints: {src:?}");
    let shifted = at(35, 20);
    assert!(
        shifted.0 > 200 && shifted.3 == 255,
        "offset copy paints: {shifted:?}"
    );
    assert_eq!(at(45, 20).3, 0, "beyond both copies stays clear");
}

/// F-076: feDiffuseLighting lights the flat rect center (WG).
#[test]
fn test_webgpu_svg_diffuse_lighting_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP svg_diffuse_lighting_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feDiffuseLighting surfaceScale="2" diffuseColor="#ffffff"><feDistantLight azimuth="0" elevation="90"/></feDiffuseLighting></filter></defs><rect x="20" y="10" width="20" height="20" fill="#ff0000" filter="url(#d)"/></svg>"##).unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = WebGpuBackend::new(60, 40);
    if pollster::block_on(backend.init()).is_err() {
        return;
    }
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (
            px[i] as i32,
            px[i + 1] as i32,
            px[i + 2] as i32,
            px[i + 3] as i32,
        )
    };
    let center = at(30, 20);
    assert!(
        center.0 > 200 && center.3 == 255,
        "flat center lit white: {center:?}"
    );
    assert_eq!(at(5, 5).3, 0, "outside stays clear");
}

/// F-066: chained blur+offset order (WG nested layers).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_filter_chain_order_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let doc = bitras_core::svg::SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feGaussianBlur stdDeviation="2"/><feOffset dx="6" dy="4"/></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#c)"/></svg>"##).unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_filter_chain_order_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }

    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (_w, _h, px) = backend.pixels();
    let at = |x: usize, y: usize| {
        let i = (y * 60 + x) * 4;
        (
            px[i] as i32,
            px[i + 1] as i32,
            px[i + 2] as i32,
            px[i + 3] as i32,
        )
    };
    let center = at(22, 18);
    let corner = at(11, 11);
    assert!(
        center.0 > 200,
        "shifted+blurred rect paints at +6/+4: {center:?}"
    );
    assert_eq!(
        corner.3, 0,
        "original corner vacated by chain offset: {corner:?}"
    );
}

/// F-060: turbulence varies; displacement shifts the boundary (WebGPU).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_turbulence_displacement_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP svg_turbulence_displacement_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |svg: &str| {
        let doc = bitras_core::svg::SvgDocument::parse(svg).unwrap();
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = WebGpuBackend::new(60, 40);
        if pollster::block_on(backend.init()).is_err() {
            return Vec::new();
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        backend.pixels().2
    };
    let px = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="t"><feTurbulence type="fractalNoise" baseFrequency="0.08" numOctaves="3" seed="11"/></filter></defs><rect x="10" y="10" width="40" height="20" fill="#ff0000" filter="url(#t)"/></svg>"##,
    );
    let (mut min_s, mut max_s) = (255i32, 0i32);
    for y in (12..28).step_by(4) {
        for x in (12..48).step_by(4) {
            let v = px[(y * 60 + x) * 4] as i32;
            min_s = min_s.min(v);
            max_s = max_s.max(v);
        }
    }
    let px = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feDisplacementMap scale="10" xChannelSelector="R" yChannelSelector="A"/></filter></defs><g filter="url(#d)"><rect x="0" y="0" width="30" height="40" fill="#ffffff"/><rect x="30" y="0" width="30" height="40" fill="#000000"/></g></svg>"##,
    );
    let white_side = px.get((20 * 60 + 34) * 4).copied().unwrap_or(0) as i32;
    let dark_side = px.get((20 * 60 + 26) * 4).copied().unwrap_or(0) as i32;
    assert!(
        max_s - min_s > 50,
        "turbulence must vary across the surface: min={min_s} max={max_s}"
    );
    assert!(
        white_side > 150,
        "black side samples white (shift -5px): {white_side}"
    );
    assert!(
        dark_side < 100,
        "white side samples black (shift +5px): {dark_side}"
    );
}

/// F-118: displacement by an independent turbulence map on
/// WebGPU (filter kind 13) wobbles the white/black boundary.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_displacement_turbulence_map_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP svg_displacement_turbulence_map_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |svg: &str| {
        let doc = bitras_core::svg::SvgDocument::parse(svg).unwrap();
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = WebGpuBackend::new(60, 40);
        if pollster::block_on(backend.init()).is_err() {
            return Vec::new();
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        backend.pixels().2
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
            if plain.get(i) != disp.get(i) {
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

/// F-062: Oklab midpoint differs from sRGB midpoint (WG mesh).
#[test]
fn test_webgpu_gradient_oklab_midpoint_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, InterpSpace, LinearGradient};

    let mut probe = WebGpuBackend::new(100, 20);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP gradient_oklab_midpoint_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |interp: InterpSpace| {
        let stops = vec![
            bitras_core::color::GradientStop {
                offset: 0.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            },
            bitras_core::color::GradientStop {
                offset: 1.0,
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
            },
        ];
        let cmds = vec![RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 100.0, 20.0),
            gradient: Gradient::Linear(LinearGradient {
                spread: bitras_core::color::GradientSpread::Pad,
                interp,
                start: (0.0, 0.0),
                end: (100.0, 0.0),
                stops,
                dither: false,
            }),
            border_radius: [0.0; 4],
        }];
        let mut backend = WebGpuBackend::new(100, 20);
        if pollster::block_on(backend.init()).is_err() {
            return (0, 0, 0);
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        let i = (10 * 100 + 50) * 4;
        (px[i] as i32, px[i + 1] as i32, px[i + 2] as i32)
    };
    let srgb = render(InterpSpace::Srgb);
    let oklab = render(InterpSpace::Oklab);
    assert!(
        oklab.1 > srgb.1 + 20,
        "oklab midpoint must be grayer: srgb={srgb:?} oklab={oklab:?}"
    );
}

/// F-061: focal radial skew (core mesh sampling).
#[test]
fn test_webgpu_fill_gradient_focal_radial_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, RadialGradient};

    let mut backend = WebGpuBackend::new(100, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP fill_gradient_focal_radial_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let stops = vec![
        bitras_core::color::GradientStop {
            offset: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        },
        bitras_core::color::GradientStop {
            offset: 1.0,
            color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        },
    ];
    let cmds = vec![RenderCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 100.0, 20.0),
        gradient: Gradient::Radial(RadialGradient {
            spread: bitras_core::color::GradientSpread::Pad,
            interp: bitras_core::color::InterpSpace::Srgb,
            center: (50.0, 10.0),
            radius: 40.0,
            focal_radius: 16.0,
            focal_center: (72.0, 10.0),
            stops,
            dither: false,
        }),
        border_radius: [0.0; 4],
    }];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (100, 20));
    let right_b = px[(10 * 100 + 68) * 4 + 2] as i32;
    let left_b = px[(10 * 100 + 32) * 4 + 2] as i32;
    assert!(
        right_b + 30 < left_b,
        "focal shifted right: right side keeps start color (b={right_b} < l={left_b})"
    );
}

/// F-055: feConvolveMatrix sharpen pixels (WebGPU blit taps).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_convolve_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP svg_convolve_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let doc = bitras_core::svg::SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feConvolveMatrix order="3" kernelMatrix="0 -1 0 -1 4 -1 0 -1 0" divisor="1"/></filter></defs><g filter="url(#c)"><rect x="0" y="0" width="30" height="40" fill="#404040"/><rect x="30" y="0" width="30" height="40" fill="#c0c0c0"/></g></svg>"##).unwrap();
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 40));
    let red_at = |x: usize, y: usize| px[(y * 60 + x) * 4] as i32;
    let left_edge = red_at(29, 20);
    let right_edge = red_at(30, 20);
    let far_dark = red_at(10, 20);
    let far_light = red_at(50, 20);
    assert!(
        left_edge < 30,
        "sharpened dark edge must undershoot to ~0, got {left_edge}"
    );
    assert!(
        (100..=165).contains(&right_edge),
        "sharpened light edge must land mid-gray ~128, got {right_edge}"
    );
    assert_eq!(far_dark, 0, "uniform dark: zero-DC kernel nulls it");
    assert_eq!(far_light, 0, "uniform light: zero-DC kernel nulls it");
}

/// F-059: premultiplied midpoint (core mesh sampling).
#[test]
fn test_webgpu_gradient_premultiplied_midpoint_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::color::{Gradient, GradientSpread, LinearGradient};

    let mut backend = WebGpuBackend::new(100, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP gradient_premultiplied_midpoint_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let stops = vec![
        bitras_core::color::GradientStop {
            offset: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        },
        bitras_core::color::GradientStop {
            offset: 1.0,
            color: Color::rgba(0.0, 0.0, 1.0, 0.0),
        },
    ];
    let cmds = vec![RenderCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 100.0, 20.0),
        gradient: Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: bitras_core::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops,
            dither: false,
        }),
        border_radius: [0.0; 4],
    }];
    backend.begin_frame();
    backend.execute(&cmds);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (100, 20));
    let i = (10 * 100 + 50) * 4;
    assert!(
        px[i] > 100 && px[i + 2] < 40 && px[i + 3] > 100,
        "premul midpoint must be half-alpha red: ({},{},{},{})",
        px[i],
        px[i + 1],
        px[i + 2],
        px[i + 3]
    );
}

/// F-054: feMorphology dilate/erode pixels (WebGPU blit taps).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_webgpu_svg_morphology_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP svg_morphology_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |svg: &str| {
        let doc = bitras_core::svg::SvgDocument::parse(svg).unwrap();
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::svg(bitras_core::scene::SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = WebGpuBackend::new(60, 40);
        if pollster::block_on(backend.init()).is_err() {
            return (0, 0, 0);
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        let alpha_at = |x: usize, y: usize| px[(y * 60 + x) * 4 + 3];
        (alpha_at(18, 20), alpha_at(22, 20), alpha_at(30, 20))
    };
    let (outside, inside, center) = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feMorphology operator="dilate" radius="3"/></filter></defs><rect x="20" y="15" width="20" height="10" fill="#ff0000" filter="url(#d)"/></svg>"##,
    );
    assert_eq!(outside, 255, "dilate grows 3px past the rect edge");
    assert_eq!(inside, 255);
    assert_eq!(center, 255);
    let (outside, inside, center) = render(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="e"><feMorphology operator="erode" radius="3"/></filter></defs><rect x="20" y="15" width="20" height="10" fill="#ff0000" filter="url(#e)"/></svg>"##,
    );
    assert_eq!(outside, 0, "erode leaves outside clear");
    assert_eq!(inside, 0, "erode eats 3px inside the edge");
    assert_eq!(center, 255, "erode keeps the core");
}

/// F-051: text outline stamps paint past the main glyph on WebGPU.
#[test]
fn test_webgpu_text_outline_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(160, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP text_outline_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |outline| {
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::text(
            bitras_core::scene::TextNode {
                rect: Rect::new(10.0, 0.0, 150.0, 40.0),
                text: "H".into(),
                font: Default::default(),
                font_size: 24.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                horizontal_align: bitras_core::scene::TextAlign::Left,
                vertical_align: bitras_core::scene::VerticalAlign::Top,
                direction: bitras_core::scene::TextDirection::Auto,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: 0.0,
                ellipsize: bitras_core::scene::EllipsizeMode::Off,
                embolden: false,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                shadow: None,
                outline,
                spans: Vec::new(),
            },
        ));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = WebGpuBackend::new(160, 40);
        if pollster::block_on(backend.init()).is_err() {
            return (i32::MAX, false);
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        let mut min_red_x = i32::MAX;
        for y in 0..40usize {
            for x in 0..160usize {
                let i = (y * 160 + x) * 4;
                if px[i] > 150 && px[i + 1] < 110 && px[i + 2] < 110 {
                    min_red_x = min_red_x.min(x as i32);
                }
            }
        }
        let mut blue_left = false;
        for y in 0..40usize {
            for x in 0..160usize {
                let i = (y * 160 + x) * 4;
                if px[i + 2] > 150 && px[i] < 110 && px[i + 1] < 110 && (x as i32) < min_red_x {
                    blue_left = true;
                }
            }
        }
        (min_red_x, blue_left)
    };
    let (min_plain, blue_plain) = render(None);
    assert!(min_plain < 150, "plain H must paint");
    assert!(!blue_plain, "no outline: no blue past the glyph");
    let (min_outlined, blue_left) = render(Some(bitras_core::scene::TextOutline {
        color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        width: 3.0,
    }));
    assert_eq!(min_outlined, min_plain, "main run unchanged by outline");
    assert!(
        blue_left,
        "outline stamps must paint blue past the main glyph"
    );
}

/// F-045: sharp text shadow paints a dark offset copy on WebGPU.
#[test]
fn test_webgpu_text_shadow_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(160, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP text_shadow_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |shadow| {
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::text(
            bitras_core::scene::TextNode {
                rect: Rect::new(0.0, 0.0, 160.0, 40.0),
                text: "H".into(),
                font: Default::default(),
                font_size: 24.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                horizontal_align: bitras_core::scene::TextAlign::Left,
                vertical_align: bitras_core::scene::VerticalAlign::Top,
                direction: bitras_core::scene::TextDirection::Auto,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: 0.0,
                shadow,
                outline: None,
                ellipsize: bitras_core::scene::EllipsizeMode::Off,
                embolden: false,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                spans: Vec::new(),
            },
        ));
        let cmds = bitras_core::render_graph::build(&scene);

        let mut backend = WebGpuBackend::new(160, 40);
        if pollster::block_on(backend.init()).is_err() {
            return (-1, false);
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        let mut plain_right = -1i32;
        for y in 0..40usize {
            for x in 0..160usize {
                let i = (y * 160 + x) * 4;
                if px[i] > 150 && px[i + 1] < 110 && px[i + 2] < 110 {
                    plain_right = plain_right.max(x as i32);
                }
            }
        }
        let mut shadow_beyond = false;
        for y in 0..40usize {
            for x in 0..160usize {
                let i = (y * 160 + x) * 4;
                if px[i + 3] > 200
                    && px[i] < 60
                    && px[i + 1] < 60
                    && px[i + 2] < 60
                    && (x as i32) > plain_right + 2
                {
                    shadow_beyond = true;
                }
            }
        }
        (plain_right, shadow_beyond)
    };
    let (plain_right, plain_shadow) = render(None);
    assert!(plain_right > 5, "plain H must paint");
    assert!(
        !plain_shadow,
        "no shadow configured: nothing dark past the glyph"
    );
    let (shadow_right, shadow_beyond) = render(Some(bitras_core::scene::TextShadow {
        color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        offset: (14.0, 0.0),
    }));
    assert_eq!(shadow_right, plain_right, "main run unchanged by shadow");
    assert!(
        shadow_beyond,
        "shadow copy must paint dark past the main glyph"
    );
}

/// F-056: ellipsize truncates into the rect width (WebGPU).
#[test]
fn test_webgpu_text_ellipsize_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP text_ellipsize_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |mode| {
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::text(
            bitras_core::scene::TextNode {
                rect: Rect::new(0.0, 0.0, 60.0, 40.0),
                text: "HHHHHHHHHH".into(),
                font: Default::default(),
                font_size: 24.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                horizontal_align: bitras_core::scene::TextAlign::Left,
                vertical_align: bitras_core::scene::VerticalAlign::Top,
                direction: bitras_core::scene::TextDirection::Auto,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: 0.0,
                shadow: None,
                outline: None,
                ellipsize: mode,
                embolden: false,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                spans: Vec::new(),
            },
        ));
        let cmds = bitras_core::render_graph::build(&scene);

        let mut backend = WebGpuBackend::new(60, 40);
        if pollster::block_on(backend.init()).is_err() {
            return (0, 60, -1, false, false);
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        let (mut count, mut min_x, mut max_x) = (0u32, 60i32, -1i32);
        let (mut left_third, mut right_third) = (false, false);
        for y in 0..40usize {
            for x in 0..60usize {
                let i = (y * 60 + x) * 4;
                if px[i] > 150 && px[i + 1] < 110 && px[i + 2] < 110 {
                    count += 1;
                    min_x = min_x.min(x as i32);
                    max_x = max_x.max(x as i32);
                    left_third |= x < 20;
                    right_third |= x >= 40;
                }
            }
        }
        (count, min_x, max_x, left_third, right_third)
    };
    use bitras_core::scene::EllipsizeMode as M;
    let (plain_count, _, _, _, _) = render(M::Off);
    let (end_count, _, end_max, _, _) = render(M::End);
    let (mid_count, _, mid_max, left3, right3) = render(M::Middle);
    let (start_count, start_min, start_max, _, _) = render(M::Start);
    assert!(
        end_max <= 59,
        "End ellipsize must fit the rect: max_x={end_max}"
    );
    assert!(
        end_count < plain_count,
        "End ellipsize must truncate ink: plain={plain_count} end={end_count}"
    );
    assert!(mid_max <= 59, "Middle ellipsize must fit: max_x={mid_max}");
    assert!(left3 && right3, "Middle keeps both ends' ink");
    assert!(
        mid_count < plain_count,
        "Middle truncates: {mid_count} < {plain_count}"
    );
    assert!(
        start_max <= 59,
        "Start ellipsize must fit: max_x={start_max}"
    );
    assert!(
        start_min >= 0 && start_count < plain_count,
        "Start truncates"
    );
}

/// F-044: letter-spacing pushes the second glyph right on WebGPU.
#[test]
fn test_webgpu_text_letter_spacing_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    let mut probe = WebGpuBackend::new(160, 40);
    if let Err(e) = pollster::block_on(probe.init()) {
        eprintln!("SKIP text_letter_spacing_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let render = |spacing: f32| {
        let mut scene = bitras_core::scene::Scene::new();
        scene.add(bitras_core::scene::Node::text(
            bitras_core::scene::TextNode {
                rect: Rect::new(0.0, 0.0, 160.0, 40.0),
                text: "HH".into(),
                font: Default::default(),
                font_size: 24.0,
                color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                horizontal_align: bitras_core::scene::TextAlign::Left,
                vertical_align: bitras_core::scene::VerticalAlign::Top,
                direction: bitras_core::scene::TextDirection::Auto,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: spacing,
                ellipsize: bitras_core::scene::EllipsizeMode::Off,
                embolden: false,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                shadow: None,
                outline: None,
                spans: Vec::new(),
            },
        ));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = WebGpuBackend::new(160, 40);
        if pollster::block_on(backend.init()).is_err() {
            return -1;
        }
        backend.begin_frame();
        backend.execute(&cmds);
        backend.end_frame();
        let (_, _, px) = backend.pixels();
        let mut best = -1i32;
        for x in 0..160usize {
            let i = (20 * 160 + x) * 4;
            if px[i] > 150 && px[i + 1] < 110 && px[i + 2] < 110 {
                best = x as i32;
            }
        }
        best
    };
    let plain = render(0.0);
    let spaced = render(30.0);
    assert!(plain > 10, "plain HH must paint, max red x={plain}");
    assert!(
        spaced > plain + 20,
        "letter-spacing 30px must push the second H right: plain={plain} spaced={spaced}"
    );
}

/// F-047: split caps -- square start extends, butt end flush (WebGPU).
#[test]
fn test_webgpu_stroke_path_split_caps_pixels() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::geometry::{Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    let mut backend = WebGpuBackend::new(60, 40);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP stroke_path_split_caps_pixels: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut path = Path2D::new();
    path.move_to(10.0, 20.5);
    path.line_to(50.0, 20.5);
    backend.begin_frame();
    backend.execute(&[RenderCommand::stroke_path_styled(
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
    )]);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 40));
    let red_at = |x: usize| px[(20 * 60 + x) * 4] > 200;
    assert!(red_at(9), "square start cap extends to x=8..10");
    assert!(red_at(30), "middle paints");
    assert!(!red_at(52), "butt end cap stops at x=50");
}

/// F-043: stroke width 0 is a 1px hairline on WebGPU (shared
/// stroke_triangles), matching tiny-skia/software.
#[test]
fn test_webgpu_stroke_path_hairline_width_zero() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::geometry::{Path2D, StrokeCap, StrokeJoin};
    use bitras_core::scene::PathStroke;

    let mut backend = WebGpuBackend::new(60, 20);
    if let Err(e) = pollster::block_on(backend.init()) {
        eprintln!("SKIP stroke_path_hairline_width_zero: GPU init failed ({e})");
        if std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some() {
            panic!("BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run");
        }
        return;
    }
    let mut path = Path2D::new();
    path.move_to(2.0, 10.5);
    path.line_to(58.0, 10.5);
    backend.begin_frame();
    backend.execute(&[RenderCommand::stroke_path_styled(
        path,
        PathStroke {
            gradient: None,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            width: 0.0,
            cap_start: StrokeCap::Butt,
            cap_end: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
            dash: None,
            non_scaling_stroke: false,
        },
    )]);
    backend.end_frame();
    let (w, h, px) = backend.pixels();
    assert_eq!((w, h), (60, 20));
    let i = (10 * 60 + 20) * 4;
    assert!(
        px[i] > 150 && px[i + 3] == 255,
        "hairline must paint 1px red: ({},{},{},{})",
        px[i],
        px[i + 1],
        px[i + 2],
        px[i + 3]
    );
    let j = (15 * 60 + 20) * 4;
    assert_eq!(px[j + 3], 0, "away from the hairline stays clear");
}

#[test]
fn test_webgpu_stroke_path_dash_emits_runs() {
    let _gpu_test_lock = crate::tests::gpu_test_lock();
    use bitras_core::geometry::DashPattern;
    use bitras_core::scene::PathStroke;

    let mut path = Path2D::new();
    path.move_to(10.0, 50.0);
    path.line_to(90.0, 50.0);

    let mut backend = WebGpuBackend::new(100, 100);
    backend.begin_frame();
    backend.execute(&[RenderCommand::stroke_path_styled(
        path,
        PathStroke {
            gradient: None,
            color: Color::rgba(0.0, 0.0, 1.0, 1.0),
            width: 3.0,
            cap_start: Default::default(),
            cap_end: Default::default(),
            join: Default::default(),
            miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
            dash: DashPattern::new(&[10.0, 10.0], 0.0),
            non_scaling_stroke: false,
        },
    )]);
    // 80 px line, on 10 / off 10 => 4 butt-capped runs. Each run is one
    // quad = 6 vertices; WebGPU vertices are 8 floats.
    assert_eq!(
        backend.vertices.len(),
        4 * 6 * 8,
        "dashed stroke must emit one quad per dash"
    );
}

// WP-19: remaining tests split into submodules (pure move).
mod sub;
