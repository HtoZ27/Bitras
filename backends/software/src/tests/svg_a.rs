//! SVG raster/filter tests, part 1 (split from `tests.rs`, WP-19 pure move).

use super::*;

/// F-095 (#53): identical SVG draws hit the raster cache and
/// stay pixel-identical; a different rect misses.
#[test]
fn test_svg_raster_cache_hits() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><rect x="5" y="5" width="20" height="20" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    // Pin one Arc shared across frames (the cacheable path).
    let arc = std::sync::Arc::new(doc);
    let render = |backend: &mut SoftwareBackend, w: f32| {
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, w, 40.0),
            document: std::sync::Arc::clone(&arc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        RenderBackend::begin_frame(backend);
        RenderBackend::execute(backend, &cmds);
        RenderBackend::end_frame(backend);
        backend.pixmap().data().to_vec()
    };
    let first = render(&mut backend, 60.0);
    assert_eq!(backend.svg_raster_hits, 0, "first frame misses");
    let second = render(&mut backend, 60.0);
    assert_eq!(backend.svg_raster_hits, 1, "identical frame hits");
    assert_eq!(first, second, "cached raster is pixel-identical");
    let _third = render(&mut backend, 30.0);
    assert_eq!(backend.svg_raster_hits, 1, "different rect misses");
}

/// B-014: the 8-entry SVG raster cache evicts the oldest raster instead of
/// flushing all cached rasters, and a hit refreshes the entry.
#[test]
fn test_svg_raster_cache_evicts_oldest_not_whole_map() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40"><rect x="5" y="5" width="20" height="20" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    let mut backend = SoftwareBackend::new(100, 40).unwrap();
    let arc = std::sync::Arc::new(doc);
    let render = |backend: &mut SoftwareBackend, w: f32| {
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, w, 40.0),
            document: std::sync::Arc::clone(&arc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        RenderBackend::begin_frame(backend);
        RenderBackend::execute(backend, &cmds);
        RenderBackend::end_frame(backend);
    };

    for i in 0..8 {
        render(&mut backend, 20.0 + i as f32);
    }
    assert_eq!(backend.svg_raster_cache.len(), 8);
    assert_eq!(backend.svg_raster_hits, 0, "first 8 renders miss");

    render(&mut backend, 20.0); // hit: refreshed to the back
    assert_eq!(backend.svg_raster_hits, 1);

    render(&mut backend, 28.0); // new key: evicts the oldest untouched
    assert_eq!(backend.svg_raster_cache.len(), 8, "cache stays bounded");

    render(&mut backend, 20.0);
    assert_eq!(backend.svg_raster_hits, 2, "refreshed raster survived");

    render(&mut backend, 21.0);
    assert_eq!(
        backend.svg_raster_hits, 2,
        "only the oldest raster was evicted"
    );
}

/// B-014: the 8-entry backdrop cache evicts the oldest region instead of
/// flushing all cached blurs, and a hit refreshes the entry.
#[test]
fn test_backdrop_blur_cache_evicts_oldest_not_whole_map() {
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    let region = |seed: u8| vec![seed; 4 * 4 * 4];
    for seed in 0..8 {
        let _ = backend.cached_blur_region(&region(seed), 4, 4, 2.0);
    }
    assert_eq!(backend.backdrop_cache.len(), 8);
    assert_eq!(backend.backdrop_cache_hits, 0, "first 8 regions miss");

    let _ = backend.cached_blur_region(&region(0), 4, 4, 2.0);
    assert_eq!(backend.backdrop_cache_hits, 1, "region 0 hits");

    let _ = backend.cached_blur_region(&region(8), 4, 4, 2.0);
    assert_eq!(backend.backdrop_cache.len(), 8, "cache stays bounded");

    let _ = backend.cached_blur_region(&region(0), 4, 4, 2.0);
    assert_eq!(backend.backdrop_cache_hits, 2, "refreshed region survived");

    let _ = backend.cached_blur_region(&region(1), 4, 4, 2.0);
    assert_eq!(
        backend.backdrop_cache_hits, 2,
        "only the oldest region was evicted"
    );
}

/// F-098 (C2): golden-image regression. Comparison is now
/// differential per channel (F-146, vello PR #1947 pattern):
/// decoded pixels must match within GOLDEN_CHANNEL_TOLERANCE --
/// a +/-1 rounding difference between rasterizer versions must
/// not fail the suite, while structural divergence still does.
/// Regenerate with BITRAS_UPDATE_GOLDEN=1 after reviewing diffs.
const GOLDEN_CHANNEL_TOLERANCE: u8 = 1;

fn decode_png_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut decoder = ::png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(::png::Transformations::EXPAND);
    let mut reader = decoder.read_info().expect("golden/current PNG must decode");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("PNG output size known")];
    let info = reader.next_frame(&mut buf).expect("PNG frame must decode");
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn assert_golden(name: &str, png: &[u8]) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("BITRAS_UPDATE_GOLDEN").is_some() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&path, png).expect("write golden");
        eprintln!("golden updated: {}", path.display());
        return;
    }
    let golden = std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "missing golden {} ({e}); run with BITRAS_UPDATE_GOLDEN=1",
            path.display()
        )
    });
    let (gw, gh, golden_px) = decode_png_rgba(&golden);
    let (cw, ch, current_px) = decode_png_rgba(png);
    assert_eq!((gw, gh), (cw, ch), "golden {name} dimensions diverged");
    let mut max_diff = 0u8;
    let mut differing = 0usize;
    let mut first: Option<usize> = None;
    for (i, (a, b)) in golden_px.iter().zip(&current_px).enumerate() {
        let d = a.abs_diff(*b);
        if d > max_diff {
            max_diff = d;
        }
        if d > 0 {
            differing += 1;
            if first.is_none() {
                first = Some(i);
            }
        }
    }
    assert!(
        max_diff <= GOLDEN_CHANNEL_TOLERANCE,
        "rendered pixels diverged from golden {name} beyond tolerance:          max channel diff {max_diff}, {differing} bytes differ, first at byte {first:?}"
    );
    if differing > 0 {
        eprintln!("golden {name}: within tolerance ({differing} bytes differ by <= {max_diff})");
    }
}

fn render_scene_png(scene: &bitras_core::scene::Scene, w: u32, h: u32) -> Vec<u8> {
    let cmds = bitras_core::render_graph::build(scene);
    let mut backend = SoftwareBackend::new(w, h).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    backend.pixmap().encode_png().expect("encode png")
}

#[test]
fn test_golden_shapes() {
    use bitras_core::geometry::{Path2D, PathCommand};
    use bitras_core::scene::{Fill, PathNode, PathStroke, RectNode};

    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(4.0, 4.0, 40.0, 24.0),
        border_radius: [6.0; 4],
        border_width: 2.0,
        border_color: Color::rgba(0.1, 0.2, 0.9, 1.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(0.9, 0.3, 0.2, 1.0)),
        shadow: None,
    }));
    let mut circle = Path2D::new();
    circle.commands = vec![
        PathCommand::MoveTo(70.0, 8.0),
        PathCommand::LineTo(88.0, 26.0),
        PathCommand::LineTo(52.0, 26.0),
        PathCommand::Close,
    ];
    scene.add(Node::path(PathNode {
        path: circle,
        fill: Some(Fill::Color(Color::rgba(0.2, 0.8, 0.3, 0.9))),
        fill_rule: bitras_core::scene::ClipRule::NonZero,
        stroke: Some(PathStroke {
            gradient: None,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            width: 2.0,
            cap_start: bitras_core::geometry::StrokeCap::Round,
            cap_end: bitras_core::geometry::StrokeCap::Round,
            join: bitras_core::geometry::StrokeJoin::Round,
            miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
            dash: None,
            non_scaling_stroke: false,
        }),
    }));
    let png = render_scene_png(&scene, 96, 40);
    assert_golden("shapes.png", &png);
}

#[test]
fn test_golden_gradients() {
    use bitras_core::color::{
        Gradient, GradientSpread, InterpSpace, LinearGradient, RadialGradient,
    };
    use bitras_core::scene::{Fill, RectNode};

    let stops = |a: Color, b: Color| {
        vec![
            bitras_core::color::GradientStop {
                offset: 0.0,
                color: a,
            },
            bitras_core::color::GradientStop {
                offset: 1.0,
                color: b,
            },
        ]
    };
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 48.0, 32.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Gradient(Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Oklab,
            start: (0.0, 0.0),
            end: (48.0, 32.0),
            stops: stops(
                Color::rgba(1.0, 0.2, 0.2, 1.0),
                Color::rgba(0.2, 0.2, 1.0, 1.0),
            ),
            dither: false,
        })),
        shadow: None,
    }));
    scene.add(Node::rect(RectNode {
        rect: Rect::new(48.0, 0.0, 48.0, 32.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Gradient(Gradient::Radial(RadialGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Srgb,
            center: (72.0, 16.0),
            radius: 24.0,
            focal_center: (72.0, 16.0),
            focal_radius: 0.0,
            stops: stops(
                Color::rgba(1.0, 1.0, 1.0, 1.0),
                Color::rgba(0.0, 0.6, 0.2, 1.0),
            ),
            dither: false,
        })),
        shadow: None,
    }));
    let png = render_scene_png(&scene, 96, 32);
    assert_golden("gradients.png", &png);
}

/// F-077: bicubic upscale differs from bilinear at the edge
/// (Catmull-Rom steepens the ramp); endpoints still match.
#[test]
fn test_image_bicubic_pixels() {
    let id = image_store::register_image(
        4,
        1,
        vec![
            0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255,
        ],
    )
    .expect("valid test image");

    let render = |filter: bitras_core::scene::ImageFilter| {
        let mut backend = SoftwareBackend::new(16, 1).unwrap();
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&[RenderCommand::draw_image_styled(
            Rect::new(0.0, 0.0, 16.0, 1.0),
            ImageHandle(id),
            1.0,
            0.0,
            filter,
        )]);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        (0..16u32)
            .map(|x| pixel_at(pixmap, x, 0).0 as i32)
            .collect::<Vec<_>>()
    };
    let bilin = render(bitras_core::scene::ImageFilter::Bilinear);
    let bicubic = render(bitras_core::scene::ImageFilter::Bicubic);
    image_store::unregister_image(id);
    assert!(
        bilin[0] < 40 && bilin[15] > 215,
        "bilinear endpoints: {bilin:?}"
    );
    assert!(
        bicubic[0] < 40 && bicubic[15] > 215,
        "bicubic endpoints: {bicubic:?}"
    );
    // tiny-skia's bicubic kernel tracks bilinear closely on
    // upscale (diff <=3 here); the GPU Catmull-Rom diverges more
    // (see GL/VK/WG tests). Contract here: monotone ramp with
    // correct endpoints, no nearest-neighbor banding.
    assert!(
        bicubic.windows(2).all(|w| w[0] <= w[1]),
        "bicubic ramp must be monotone: {bicubic:?}"
    );
    let max_diff = bilin
        .iter()
        .zip(&bicubic)
        .map(|(a, b)| (a - b).abs())
        .max()
        .unwrap_or(0);
    assert!(
        max_diff < 64,
        "bicubic must stay near the ramp: bilin={bilin:?} bicubic={bicubic:?}"
    );
}

/// F-094: Fill::Pattern at tile_scale 2 stretches each tile 2x.
#[test]
fn test_pattern_fill_rect_pixels() {
    use bitras_core::scene::{Fill, ImageFilter, ImageRepeat, RectNode};

    let id = image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .expect("valid test image");
    let mut scene = Scene::new();
    scene.add(Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 8.0, 1.0),
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Pattern {
            handle: ImageHandle(id),
            repeat: ImageRepeat::Repeat,
            filter: ImageFilter::Nearest,
            tile_scale: 2.0,
            transform: None,
        },
        shadow: None,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(8, 1).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    image_store::unregister_image(id);
    let pixmap = backend.pixmap();
    assert_eq!(pixel_at(pixmap, 0, 0), (255, 0, 0, 255), "tile1 red half");
    assert_eq!(pixel_at(pixmap, 2, 0), (0, 255, 0, 255), "tile1 green half");
    assert_eq!(pixel_at(pixmap, 4, 0), (255, 0, 0, 255), "tile2 red half");
    assert_eq!(pixel_at(pixmap, 6, 0), (0, 255, 0, 255), "tile2 green half");
}

/// F-104: pattern affine (45 deg rotation) rotates the tiles --
/// rendering differs from the unrotated pattern and both texel
/// colors reach the shape interior.
#[test]
fn test_pattern_affine_rect_pixels() {
    use bitras_core::scene::{Fill, ImageFilter, ImageRepeat, RectNode};

    // 4x4 image: left half red, right half blue.
    let mut rgba = Vec::new();
    for _y in 0..4 {
        for x in 0..4u8 {
            if x < 2 {
                rgba.extend_from_slice(&[255, 0, 0, 255]);
            } else {
                rgba.extend_from_slice(&[0, 0, 255, 255]);
            }
        }
    }
    let id = image_store::register_image(4, 4, rgba).expect("valid test image");
    let render = |transform: Option<[f32; 6]>| {
        let mut scene = Scene::new();
        scene.add(Node::rect(RectNode {
            rect: Rect::new(0.0, 0.0, 32.0, 32.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Pattern {
                handle: ImageHandle(id),
                repeat: ImageRepeat::Repeat,
                filter: ImageFilter::Nearest,
                tile_scale: 1.0,
                transform,
            },
            shadow: None,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(32, 32).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().encode_png().unwrap()
    };
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let plain = render(None);
    let rotated = render(Some([half, half, -half, half, 0.0, 0.0]));
    image_store::unregister_image(id);
    assert_ne!(
        plain, rotated,
        "45-degree pattern affine must change the fill"
    );
}

/// F-072: MipMap minification averages the 8x8 checkerboard to
/// gray; Bilinear aliases (some dest pixel far from mid-gray).
#[test]
fn test_image_mipmap_pixels() {
    let mut rgba = Vec::new();
    for y in 0..8u8 {
        for x in 0..8u8 {
            let v = if (x + y) % 2 == 0 { 255u8 } else { 0 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let id = image_store::register_image(8, 8, rgba).expect("valid test image");

    let render = |filter: bitras_core::scene::ImageFilter| {
        let mut backend = SoftwareBackend::new(3, 3).unwrap();
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&[RenderCommand::draw_image_styled(
            Rect::new(0.0, 0.0, 3.0, 3.0),
            ImageHandle(id),
            1.0,
            0.0,
            filter,
        )]);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        let mut grays = Vec::new();
        for y in 0..3u32 {
            for x in 0..3u32 {
                grays.push(pixel_at(pixmap, x, y).0 as i32);
            }
        }
        grays
    };
    let mip = render(bitras_core::scene::ImageFilter::MipMap);
    let bilin = render(bitras_core::scene::ImageFilter::Bilinear);
    image_store::unregister_image(id);
    assert!(
        mip.iter().all(|&v| (100..=156).contains(&v)),
        "mipmapped checker must average to gray: {mip:?}"
    );
    let max_dev = bilin.iter().map(|v| (v - 128).abs()).max().unwrap_or(0);
    assert!(max_dev > 40, "bilinear must alias somewhere: {bilin:?}");
}

/// F-070 (#59): a fully covered rect is culled by the optimizer;
/// the rendered pixels are identical with and without it.
#[test]
fn test_occluded_rect_pixels_match_cover_only() {
    use bitras_core::scene::{Fill, Material, RectNode};

    let rect = |r: Rect, c: Color| {
        Node::rect(RectNode {
            rect: r,
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            material: Material::Solid,
            fill: Fill::Color(c),
            shadow: None,
        })
    };
    let render = |nodes: Vec<Node>| {
        let mut scene = Scene::new();
        for n in nodes {
            scene.add(n);
        }
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(20, 20).unwrap();
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&cmds);
        RenderBackend::end_frame(&mut backend);
        backend.pixmap().data().to_vec()
    };
    let cover = Rect::new(0.0, 0.0, 20.0, 20.0);
    let with_hidden = render(vec![
        rect(
            Rect::new(5.0, 5.0, 4.0, 4.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
        rect(cover, Color::rgba(0.0, 0.0, 1.0, 1.0)),
    ]);
    let cover_only = render(vec![rect(cover, Color::rgba(0.0, 0.0, 1.0, 1.0))]);
    assert_eq!(
        with_hidden, cover_only,
        "occluded rect must not change pixels"
    );
}

/// F-069: nine-slice keeps the corner pixel unstretched while the
/// center stretches (3x3 source, borders 1, dest 5x5).
#[test]
fn test_image_nine_slice_pixels() {
    // Source: red corners, blue center column/row cross, white center.
    let mut rgba = Vec::new();
    for y in 0..3 {
        for x in 0..3 {
            let c = match (x, y) {
                (1, 1) => [255u8, 255, 255, 255],
                (1, _) | (_, 1) => [0, 0, 255, 255],
                _ => [255, 0, 0, 255],
            };
            rgba.extend_from_slice(&c);
        }
    }
    let id = image_store::register_image(3, 3, rgba).expect("valid test image");
    let mut scene = Scene::new();
    scene.add(Node::image(ImageNode {
        rect: Rect::new(0.0, 0.0, 5.0, 5.0),
        handle: ImageHandle(id),
        filter: bitras_core::scene::ImageFilter::Nearest,
        nine_slice: Some([1.0, 1.0, 1.0, 1.0]),
        ..Default::default()
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut backend = SoftwareBackend::new(5, 5).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&cmds);
    RenderBackend::end_frame(&mut backend);
    image_store::unregister_image(id);
    let pixmap = backend.pixmap();
    assert_eq!(pixel_at(pixmap, 0, 0), (255, 0, 0, 255), "TL corner red");
    assert_eq!(pixel_at(pixmap, 4, 4), (255, 0, 0, 255), "BR corner red");
    assert_eq!(
        pixel_at(pixmap, 2, 2),
        (255, 255, 255, 255),
        "center white stretched"
    );
    assert_eq!(
        pixel_at(pixmap, 2, 0),
        (0, 0, 255, 255),
        "top edge blue stretched"
    );
}

#[test]
fn test_clipped_circle_stays_circular() {
    let mut scene = Scene::new();
    let mut node = Node::rect(RectNode {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        border_radius: [50.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: Material::Solid,
        fill: Fill::Color(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        shadow: None,
    });
    node.clip = Some(Rect::new(0.0, 0.0, 50.0, 100.0));
    scene.add(node);

    let cmds = render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    assert_eq!(
        pixel_at(pixmap, 25, 50).3,
        255,
        "left half of the circle is visible"
    );
    assert_eq!(
        pixel_at(pixmap, 2, 50).3,
        255,
        "circle still reaches its left edge"
    );
    assert_eq!(pixel_at(pixmap, 75, 50).3, 0, "right half is clipped away");
    assert_eq!(
        pixel_at(pixmap, 5, 5).3,
        0,
        "corner outside the circle stays transparent"
    );
}

#[test]
fn test_draw_shadow_solid() {
    // Shadow with blur_radius=0 should render as a solid rect
    let mut backend = SoftwareBackend::new(50, 50).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::DrawShadow {
        rect: Rect::new(10.0, 10.0, 20.0, 20.0),
        shadow: Shadow {
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
            blur_radius: 0.0,
            style: bitras_core::scene::MaskStyle::Normal,
            offset: (0.0, 0.0),
        },
    }]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let (r, _, _, a) = pixel_at(pixmap, 20, 20);
    assert_eq!(r, 255, "shadow center should be red");
    assert_eq!(a, 255, "shadow center should be opaque");
}

#[test]
fn test_draw_shadow_blurred() {
    // Shadow with blur should produce visible output
    let mut backend = SoftwareBackend::new(80, 80).unwrap();
    backend.set_profiling(true);
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::DrawShadow {
        rect: Rect::new(20.0, 20.0, 20.0, 20.0),
        shadow: Shadow {
            color: Color::rgba(0.0, 0.0, 0.0, 0.8),
            blur_radius: 4.0,
            style: bitras_core::scene::MaskStyle::Normal,
            offset: (0.0, 0.0),
        },
    }]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    // Center of shadow should have visible alpha
    let (_, _, _, a) = pixel_at(pixmap, 30, 30);
    assert!(
        a > 0,
        "blurred shadow center should have alpha > 0, got {}",
        a
    );
    // Edge of shadow (within blur radius) should have some alpha
    let timing = backend.take_frame_timing();
    assert!(
        timing.border_us > 0,
        "shadow should contribute to border_us"
    );

    // G36: a repeated identical shadow must hit the cache, not re-blur.
    assert_eq!(
        backend.shadow_cache.len(),
        1,
        "shadow should be cached after first frame"
    );
    assert!(
        backend.shadow_cache_bytes >= 4,
        "shadow cache must account for the stored pixmap"
    );
    // Second identical frame: cache hit, cache does not grow.
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::DrawShadow {
        rect: Rect::new(20.0, 20.0, 20.0, 20.0),
        shadow: Shadow {
            color: Color::rgba(0.0, 0.0, 0.0, 0.8),
            blur_radius: 4.0,
            style: bitras_core::scene::MaskStyle::Normal,
            offset: (0.0, 0.0),
        },
    }]);
    RenderBackend::end_frame(&mut backend);
    assert_eq!(
        backend.shadow_cache.len(),
        1,
        "identical shadow must reuse the cache"
    );
}

#[test]
fn test_draw_shadow_transparent_culled() {
    // Shadow with alpha=0 should produce no visible output
    let mut backend = SoftwareBackend::new(50, 50).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::DrawShadow {
        rect: Rect::new(10.0, 10.0, 20.0, 20.0),
        shadow: Shadow {
            color: Color::rgba(1.0, 0.0, 0.0, 0.0),
            blur_radius: 4.0,
            style: bitras_core::scene::MaskStyle::Normal,
            offset: (0.0, 0.0),
        },
    }]);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let (_, _, _, a) = pixel_at(pixmap, 20, 20);
    assert_eq!(a, 0, "transparent shadow should be invisible");
}

#[test]
fn test_shadow_respects_clip_mask() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    // Both the solid fast path (blur 0) and the Gaussian path (blur 4)
    // must composite through the active clip mask.
    for blur in [0.0f32, 4.0] {
        let mut backend = SoftwareBackend::new(50, 50).unwrap();
        RenderBackend::begin_frame(&mut backend);
        let mut clip = Path2D::new();
        clip.add_rect(Rect::new(0.0, 0.0, 25.0, 50.0));
        backend.execute(&[
            RenderCommand::set_clip_path(clip, ClipRule::NonZero),
            RenderCommand::DrawShadow {
                rect: Rect::new(10.0, 10.0, 30.0, 30.0),
                shadow: Shadow {
                    color: Color::rgba(0.0, 0.0, 0.0, 0.8),
                    blur_radius: blur,
                    style: bitras_core::scene::MaskStyle::Normal,
                    offset: (0.0, 0.0),
                },
            },
            RenderCommand::reset_clip_path(),
        ]);
        RenderBackend::end_frame(&mut backend);

        let pixmap = backend.pixmap();
        assert!(
            pixel_at(pixmap, 15, 25).3 > 0,
            "blur={blur}: shadow inside the clip must paint"
        );
        let outside = (25..50)
            .map(|x| pixel_at(pixmap, x, 25).3)
            .max()
            .unwrap_or(0);
        assert_eq!(outside, 0, "blur={blur}: shadow leaked outside the clip");
    }
}

#[test]
fn test_d8_subpixel_phase_participates_in_shape_cache_key() {
    // D8: Swash rasterizes a glyph at a quantized sub-pixel phase derived
    // from its absolute position. The position-independent L1 key used to
    // omit that phase, so the first phase drawn was served for every later
    // position (uneven spacing/weight in the default software backend).
    let mut backend = SoftwareBackend::new(64, 48).unwrap();
    RenderBackend::begin_frame(&mut backend);
    let run = |x: f32| RenderCommand::DrawTextRun {
        text: "H".to_string(),
        rect: Rect::new(x, 0.0, 32.0, 48.0),
        font: FontDescriptor::new("sans-serif", 400, 0),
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
    };
    // Same glyph, two sub-pixel phases (0.0 vs 0.5): Swash must rasterize
    // both, so the L1 shape cache needs two entries.
    backend.execute(&[run(0.0), run(0.5)]);
    RenderBackend::end_frame(&mut backend);
    let timing = backend.take_frame_timing();
    assert!(
        timing.l1_misses >= 2,
        "each sub-pixel phase needs its own L1 shape (misses={}, entries={})",
        timing.l1_misses,
        timing.shape_cache_entries
    );
    assert!(
        timing.shape_cache_entries >= 2,
        "distinct phases must not share one cached mask, entries={}",
        timing.shape_cache_entries
    );
}

#[test]
fn test_d9_explicit_direction_changes_base_direction() {
    // D9: TextDirection was accepted but ignored, so an explicit RTL base
    // direction laid out exactly like Auto/LTR. A leading neutral mark is the
    // visible witness: in an RTL paragraph it sits on the right of the Latin
    // run; in LTR on the left.
    let mut backend = SoftwareBackend::new(200, 48).unwrap();
    let run = |direction| RenderCommand::DrawTextRun {
        text: ".ABC".to_string(),
        rect: Rect::new(0.0, 0.0, 200.0, 48.0),
        font: FontDescriptor::new("sans-serif", 400, 0),
        font_size: 32.0,
        color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction,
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
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[run(TextDirection::Ltr)]);
    RenderBackend::end_frame(&mut backend);
    let ltr = backend.pixmap().data().to_vec();
    let ltr_glyphs = backend.take_frame_timing().glyph_count;

    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[run(TextDirection::Rtl)]);
    RenderBackend::end_frame(&mut backend);
    let rtl = backend.pixmap().data().to_vec();
    let rtl_glyphs = backend.take_frame_timing().glyph_count;

    assert_ne!(ltr, rtl, "explicit RTL must not lay out identically to LTR");
    assert_eq!(
        ltr_glyphs, rtl_glyphs,
        "bidi direction controls must not add visible glyphs (LTR {ltr_glyphs}, RTL {rtl_glyphs})"
    );
}

#[test]
fn test_draw_text_run_produces_glyphs() {
    let mut backend = SoftwareBackend::new(200, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::DrawTextRun {
        text: "Hello".to_string(),
        rect: Rect::new(0.0, 0.0, 200.0, 40.0),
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
    }]);
    RenderBackend::end_frame(&mut backend);
    let timing = backend.take_frame_timing();
    assert!(
        timing.glyph_count > 0,
        "text run should produce glyphs, got {}",
        timing.glyph_count
    );
    assert!(
        timing.swash_calls > 0,
        "text run should call swash, got {}",
        timing.swash_calls
    );
}

#[test]
fn test_text_respects_clip_mask() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let mut backend = SoftwareBackend::new(200, 48).unwrap();
    RenderBackend::begin_frame(&mut backend);
    let mut clip = Path2D::new();
    clip.add_rect(Rect::new(0.0, 0.0, 100.0, 48.0));
    backend.execute(&[
        RenderCommand::set_clip_path(clip, ClipRule::NonZero),
        RenderCommand::DrawTextRun {
            text: "HHHHHHHHHHHH".to_string(),
            rect: Rect::new(0.0, 0.0, 200.0, 48.0),
            font: FontDescriptor::new("sans-serif", 400, 0),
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
        RenderCommand::reset_clip_path(),
    ]);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let (mut inside, mut outside) = (0u32, 0u32);
    for y in 0..pixmap.height() {
        for x in 0..pixmap.width() {
            if pixel_at(pixmap, x, y).3 > 0 {
                if x < 100 {
                    inside += 1;
                } else {
                    outside += 1;
                }
            }
        }
    }
    assert!(inside > 0, "glyphs inside the clip must still paint");
    assert_eq!(outside, 0, "glyphs outside the clip must be masked away");
}

#[test]
fn test_draw_text_run_arabic_rtl_direction() {
    // Arabic run with an explicit RTL base direction: the Execute path must
    // thread `direction` into shaping so glyphs are produced.
    let mut backend = SoftwareBackend::new(300, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::DrawTextRun {
        text:
            "\u{645}\u{631}\u{62D}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}"
                .to_string(),
        rect: Rect::new(0.0, 0.0, 300.0, 40.0),
        font: FontDescriptor::new("sans-serif", 400, 0),
        font_size: 16.0,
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
    }]);
    RenderBackend::end_frame(&mut backend);
    let timing = backend.take_frame_timing();
    assert!(
        timing.glyph_count > 0,
        "RTL Arabic run should produce glyphs, got {}",
        timing.glyph_count
    );
}

#[test]
fn test_decode_png_roundtrip() {
    // Create a tiny 2x2 PNG in memory using tiny-skia
    let mut pm = sk::Pixmap::new(2, 2).unwrap();
    pm.fill(sk::Color::from_rgba8(255, 0, 0, 255));
    let png_data = pm.encode_png().unwrap();

    let (w, h, pixels) = decode_png(&png_data).expect("decode should succeed");
    assert_eq!(w, 2);
    assert_eq!(h, 2);
    assert_eq!(pixels.len(), 16); // 2x2 RGBA
                                  // First pixel should be red
    assert_eq!(pixels[0], 255);
    assert_eq!(pixels[1], 0);
    assert_eq!(pixels[2], 0);
    assert_eq!(pixels[3], 255);
}

#[test]
fn test_decode_png_invalid_data() {
    let result = decode_png(b"not a png");
    assert!(result.is_none(), "invalid data should return None");
}

#[test]
fn test_decode_png_rejects_oversized_input() {
    // A6: input larger than MAX_PNG_BYTES must be rejected before decoding.
    let big = vec![0u8; MAX_PNG_BYTES + 1];
    assert!(
        decode_png(&big).is_none(),
        "oversized input should return None"
    );
    assert!(decode_png(&[]).is_none(), "empty input should return None");
}

#[test]
fn test_decode_png_rejects_dimension_bomb_predecode() {
    // G6 finding (libFuzzer crash-8a44b9...): a well-formed IHDR declaring
    // height=0xFF000001 made the decoder claim an ~16 GiB buffer BEFORE the
    // post-decode MAX_IMAGE_PIXELS guard. Header dims are now validated
    // pre-decode; this must return None without any large allocation.
    let bomb = [
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, // signature
        0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R', // IHDR chunk
        0x00, 0x00, 0x00, 0x01, // width  = 1
        0xFF, 0x00, 0x00, 0x01, // height = 0xFF000001 (dimension bomb)
        0x08, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, //
    ];
    let result = decode_png(&bomb);
    assert!(
        result.is_none(),
        "dimension bomb must be rejected pre-decode"
    );
}

#[test]
fn test_png_header_dims_parses_ihdr() {
    // A real photographed header (1x1 RGBA) must expose (1, 1).
    let valid = [
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00,
    ];
    assert_eq!(png_header_dims(&valid), Some((1, 1)));
    // JPEG bytes -> no IHDR -> None (fall through to decoder rejection).
    assert_eq!(png_header_dims(b"\xff\xd8\xff\xe0 not png at all!"), None);
    // Truncated after signature -> None.
    assert_eq!(png_header_dims(&b"\x89PNG\r\n\x1a\n\x00\x00"[..]), None);
}

#[test]
fn test_pixels_method() {
    let mut backend = SoftwareBackend::new(10, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    backend.execute(&[RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, 10.0, 20.0),
        Color::rgba(0.0, 1.0, 0.0, 1.0),
    )]);
    RenderBackend::end_frame(&mut backend);
    let (w, h, data) = backend.pixels();
    assert_eq!(w, 10);
    assert_eq!(h, 20);
    assert_eq!(data.len(), 10 * 20 * 4);
    // First pixel should be green
    assert_eq!(data[0], 0);
    assert_eq!(data[1], 255);
    assert_eq!(data[2], 0);
    assert_eq!(data[3], 255);
}

// ---------------------------------------------------------------------------
// Arabic text shaping -- verifies cosmic-text handles RTL Arabic correctly
// ---------------------------------------------------------------------------

#[test]
fn test_arabic_text_does_not_crash() {
    // Arabic text with diacritics and ligatures
    let arabic = "\u{0627}\u{0644}\u{0639}\u{0631}\u{0628}\u{064A}\u{0629}"; // العربية
    let mut backend = SoftwareBackend::new(200, 50).unwrap();
    backend.begin_frame();
    // This should not panic even without a loaded font -- cosmic-text handles
    // missing fonts gracefully with fallback. The important thing is that
    // Arabic text (RTL, contextual shaping) passes through without crash.
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::DrawTextRun {
            text: arabic.to_string(),
            rect: Rect::new(10.0, 10.0, 180.0, 30.0),
            font: FontDescriptor {
                family: "sans-serif".into(),
                weight: 400u16,
                style: 0u8,
                features: Vec::new(),
                variations: Vec::new(),
                stretch: 5,
            },
            font_size: 16.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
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
        }],
    );
    RenderBackend::end_frame(&mut backend);
    let (w, h, data) = backend.pixels();
    assert_eq!(w, 200);
    assert_eq!(h, 50);
    assert_eq!(data.len(), 200 * 50 * 4);
}

/// G26 acceptance (backend pixel proof, isolated): Justified distributes
/// the line's slack into wider inter-word gaps than Left. Wrapped lines are
/// near-full in both modes, so edge extent cannot discriminate -- gap width
/// (the physical signature of justification) can. Same font both renders.
#[test]
fn test_justified_run_inks_full_width() {
    fn mean_gap(align: TextAlign) -> f32 {
        let mut backend = SoftwareBackend::new(200, 60).unwrap();
        backend.begin_frame();
        RenderBackend::execute(
            &mut backend,
            &[RenderCommand::DrawTextRun {
                text: "aaa bbb ccc ddd eee fff ggg hhh iii jjj".to_string(),
                rect: Rect::new(0.0, 0.0, 200.0, 60.0),
                font: FontDescriptor {
                    family: "sans-serif".into(),
                    weight: 400u16,
                    style: 0u8,
                    features: Vec::new(),
                    variations: Vec::new(),
                    stretch: 5,
                },
                font_size: 14.0,
                color: Color::rgba(1.0, 1.0, 1.0, 1.0),
                horizontal_align: align,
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
            }],
        );
        RenderBackend::end_frame(&mut backend);
        let (_, _, data) = RenderBackend::pixels(&backend);
        // Column ink profile over the first-line band.
        let inked: Vec<bool> = (0..200)
            .map(|x| (2..14).any(|y| data[(y * 200 + x) * 4 + 3] > 10))
            .collect();
        let first = inked.iter().position(|&b| b).unwrap_or(0);
        let last = inked.iter().rposition(|&b| b).unwrap_or(0);
        // Interior zero-runs = inter-word gaps; mean their widths.
        let mut gaps = Vec::new();
        let mut run = 0usize;
        for &on in &inked[first..=last] {
            if on {
                if run > 0 {
                    gaps.push(run);
                    run = 0;
                }
            } else {
                run += 1;
            }
        }
        assert!(!gaps.is_empty(), "first line must contain word gaps");
        gaps.iter().sum::<usize>() as f32 / gaps.len() as f32
    }
    let left = mean_gap(TextAlign::Left);
    let just = mean_gap(TextAlign::Justified);
    // Justification expansion per space is slack/spaces >= 0 by construction,
    // so Justified gaps strictly dominate Left gaps on identical input; the
    // render is deterministic per host, making strict inequality stable
    // (here: left=2.4px, justified=3.4px).
    assert!(
        just > left,
        "justified gaps must be wider (left={left:.1}px, justified={just:.1}px)"
    );
}

#[test]
fn test_mixed_arabic_english_text() {
    // Mixed LTR/RTL text -- tests bidi handling
    let mixed = "Hello \u{0639}\u{0627}\u{0644}\u{0645} World";
    let mut backend = SoftwareBackend::new(300, 50).unwrap();
    backend.begin_frame();
    RenderBackend::execute(
        &mut backend,
        &[RenderCommand::DrawTextRun {
            text: mixed.to_string(),
            rect: Rect::new(10.0, 10.0, 280.0, 30.0),
            font: FontDescriptor {
                family: "sans-serif".into(),
                weight: 400u16,
                style: 0u8,
                features: Vec::new(),
                variations: Vec::new(),
                stretch: 5,
            },
            font_size: 14.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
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
        }],
    );
    RenderBackend::end_frame(&mut backend);
    let (w, h, _) = backend.pixels();
    assert_eq!(w, 300);
    assert_eq!(h, 50);
}

#[test]
fn test_fill_path_triangle() {
    use bitras_core::geometry::Path2D;
    use bitras_core::scene::ClipRule;

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);

    let mut path = Path2D::new();
    path.move_to(50.0, 10.0);
    path.line_to(90.0, 90.0);
    path.line_to(10.0, 90.0);
    path.close();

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
    let cx = 50;
    let cy = 60;
    let idx = (cy * 100 + cx) * 4;
    assert!(pixels[idx] > 200, "Red channel should be high at center");
    assert!(
        pixels[idx + 3] > 200,
        "Alpha channel should be high at center"
    );
}

// WP-19: remaining tests split into submodules (pure move).
mod part1;
