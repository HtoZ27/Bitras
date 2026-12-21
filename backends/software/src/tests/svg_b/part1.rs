//! svg_b split part 1 (WP-19 pure move).

use super::*;

/// F-058: chained filter (invert matrix + blur) bakes the invert
/// and blurs through the layer -- halo outside the rect is cyan.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_filter_chain_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feColorMatrix type="matrix" values="-1 0 0 0 1, 0 -1 0 0 1, 0 0 -1 0 1, 0 0 0 1 0"/><feGaussianBlur stdDeviation="2"/></filter></defs><rect x="20" y="10" width="20" height="20" fill="#ff0000" filter="url(#c)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let center = pixel_at(pixmap, 30, 20);
    assert!(
        center.0 < 100 && center.1 > 150 && center.2 > 150,
        "inverted+blurred center must be cyan: {center:?}"
    );
    let halo = pixel_at(pixmap, 40, 20);
    assert!(
        halo.1 > 20 && halo.3 > 10,
        "blur halo must bleed cyan past the rect edge: {halo:?}"
    );
}

/// F-055: feConvolveMatrix sharpen kernel undershoots/overshoots
/// at the dark/light boundary (software loop).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_convolve_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feConvolveMatrix order="3" kernelMatrix="0 -1 0 -1 4 -1 0 -1 0" divisor="1"/></filter></defs><g filter="url(#c)"><rect x="0" y="0" width="30" height="40" fill="#404040"/><rect x="30" y="0" width="30" height="40" fill="#c0c0c0"/></g></svg>"##).unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let left_edge = pixel_at(pixmap, 29, 20).0 as i32;
    let right_edge = pixel_at(pixmap, 30, 20).0 as i32;
    let far_dark = pixel_at(pixmap, 10, 20).0 as i32;
    let far_light = pixel_at(pixmap, 50, 20).0 as i32;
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

/// F-237 (eval D-20): a 7x7 box-blur kernel resolves and blurs
/// across the dark/light boundary over a 7px-wide ramp.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_convolve_7x7_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let ones = vec!["1"; 49].join(" ");
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feConvolveMatrix order="7" kernelMatrix="{ones}" divisor="49"/></filter></defs><g filter="url(#c)"><rect x="0" y="0" width="30" height="40" fill="#404040"/><rect x="30" y="0" width="30" height="40" fill="#c0c0c0"/></g></svg>"##
    );
    let doc = SvgDocument::parse(&svg).unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 40.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let far_dark = pixel_at(pixmap, 10, 20).0 as i32;
    let near_dark = pixel_at(pixmap, 29, 20).0 as i32;
    let near_light = pixel_at(pixmap, 32, 20).0 as i32;
    let far_light = pixel_at(pixmap, 50, 20).0 as i32;
    assert_eq!(far_dark, 0x40, "far dark untouched by 7-wide blur");
    assert_eq!(far_light, 0xC0, "far light untouched by 7-wide blur");
    assert!(
        near_dark > far_dark && near_dark < near_light && near_light < far_light,
        "7x7 ramp must interpolate: dark {far_dark} < near {near_dark} < {near_light} < light {far_light}"
    );
}

/// F-057: inline `style` and `<style>` class rules paint over the
/// presentation `fill` attribute.
#[test]
fn test_svg_css_style_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><style>.b { fill: #0000ff; }</style><rect x="0" y="0" width="30" height="20" fill="#ff0000" style="fill:#00ff00"/><rect class="b" x="30" y="0" width="30" height="20" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 60.0, 20.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(60, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let left = pixel_at(pixmap, 15, 10);
    assert!(
        left.1 > 200 && left.0 < 80,
        "inline style green must paint: {left:?}"
    );
    let right = pixel_at(pixmap, 45, 10);
    assert!(
        right.2 > 200 && right.0 < 80,
        "class rule blue must paint: {right:?}"
    );
}

/// F-062: Oklab midpoint differs from the sRGB midpoint (grayer,
/// higher green) for red->blue.
#[test]
fn test_gradient_oklab_midpoint_pixels() {
    use bitras_core::color::{Gradient, InterpSpace, LinearGradient};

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
        let mut backend = SoftwareBackend::new(100, 20).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        pixel_at(backend.pixmap(), 50, 10)
    };
    let srgb = render(InterpSpace::Srgb);
    let oklab = render(InterpSpace::Oklab);
    assert!(
        (srgb.0 as i32 - 128).abs() <= 6 && (srgb.2 as i32 - 128).abs() <= 6,
        "srgb midpoint ~ (128,0,128): {srgb:?}"
    );
    assert!(
        oklab.1 > srgb.1 + 20,
        "oklab midpoint must be grayer (higher green): srgb={srgb:?} oklab={oklab:?}"
    );
}

/// F-068: ordered dither splits a smooth gray ramp between
/// neighbor levels inside a flat-ish band (analytical path).
#[test]
fn test_gradient_dither_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, LinearGradient};

    let stops = vec![
        bitras_core::color::GradientStop {
            offset: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        },
        bitras_core::color::GradientStop {
            offset: 1.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        },
    ];
    // Non-sRGB interp forces the analytical (dithered) route.
    let cmds = vec![RenderCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 256.0, 16.0),
        gradient: Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Oklab,
            start: (0.0, 0.0),
            end: (256.0, 0.0),
            stops,
            dither: false,
        }),
        border_radius: [0.0; 4],
    }];
    let mut backend = SoftwareBackend::new(256, 16).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    // In a narrow x window the ramp is nearly flat; dithering
    // must produce (nearly) two adjacent levels, not one flat step.
    let pixmap = backend.pixmap();
    let mut levels = std::collections::BTreeSet::new();
    for y in 0..16u32 {
        let (r, _, _, _) = pixel_at(pixmap, 128, y);
        levels.insert(r);
    }
    assert!(
        levels.len() >= 2,
        "dithered ramp must split levels in a flat window: {levels:?}"
    );
    let spread = levels
        .iter()
        .max()
        .unwrap()
        .saturating_sub(*levels.iter().next().unwrap());
    assert!(spread <= 2, "neighbor levels only: {levels:?}");
}

/// F-109: `dither: true` on an sRGB gradient forces the analytical
/// dithered route (tiny-skia path would band flat).
#[test]
fn test_gradient_dither_flag_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, LinearGradient};

    let stops = vec![
        bitras_core::color::GradientStop {
            offset: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        },
        bitras_core::color::GradientStop {
            offset: 1.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        },
    ];
    let cmds = vec![RenderCommand::FillGradient {
        rect: Rect::new(0.0, 0.0, 256.0, 16.0),
        gradient: Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (256.0, 0.0),
            stops,
            dither: true,
        }),
        border_radius: [0.0; 4],
    }];
    let mut backend = SoftwareBackend::new(256, 16).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let mut levels = std::collections::BTreeSet::new();
    for y in 0..16u32 {
        let (r, _, _, _) = pixel_at(pixmap, 64, y);
        levels.insert(r);
    }
    assert!(
        levels.len() >= 2,
        "dither flag must split the sRGB ramp mid-window: {levels:?}"
    );
}

/// F-059: premultiplied gradient interpolation -- midpoint of
/// red(a=1) -> blue(a=0) is half-alpha red (stored premul
/// (128,0,0,128)), not straight-interp purple (64,0,64,128).
#[test]
fn test_gradient_premultiplied_midpoint_pixels() {
    use bitras_core::color::{Gradient, LinearGradient};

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
            spread: bitras_core::color::GradientSpread::Pad,
            interp: bitras_core::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops,
            dither: false,
        }),
        border_radius: [0.0; 4],
    }];
    let mut backend = SoftwareBackend::new(100, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let px = pixel_at(backend.pixmap(), 50, 10);
    assert!(
        px.0 > 100 && px.2 < 40 && px.3 > 100,
        "premul midpoint must be half-alpha red: {px:?}"
    );
}

/// F-061: focal radial -- right side (near focal center) stays
/// redder than the left at equal distance from the end center.
#[test]
fn test_gradient_focal_radial_pixels() {
    use bitras_core::color::{Gradient, RadialGradient};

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
    let mut backend = SoftwareBackend::new(100, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let right_b = pixel_at(pixmap, 68, 10).2 as i32;
    let left_b = pixel_at(pixmap, 32, 10).2 as i32;
    assert!(
        right_b + 30 < left_b,
        "focal shifted right: right side keeps start color (b={right_b} < l={left_b})"
    );
}

/// F-054: feMorphology dilate grows the rect by the radius;
/// erode shrinks it (software neighborhood loop).
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_morphology_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let render = |svg: &str| {
        let doc = SvgDocument::parse(svg).unwrap();
        let mut scene = Scene::new();
        scene.add(Node::svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 60.0, 40.0),
            document: std::sync::Arc::new(doc),
            color: None,
            rotation: 0.0,
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        let alpha_at = |x: u32, y: u32| pixel_at(pixmap, x, y).3;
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

/// F-056: ellipsize End truncates overflow into the rect width;
/// Middle keeps ink in both outer thirds.
#[test]
fn test_text_ellipsize_pixels() {
    use bitras_core::scene::{EllipsizeMode, Node, Scene, TextNode};

    let render = |mode: EllipsizeMode| {
        let mut scene = Scene::new();
        scene.add(Node::text(TextNode {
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
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(60, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        let (mut count, mut min_x, mut max_x) = (0u32, 60i32, -1i32);
        let (mut left_third, mut right_third) = (false, false);
        for y in 0..40u32 {
            for x in 0..60u32 {
                let (r, g, b, _a) = pixel_at(pixmap, x, y);
                if r > 150 && g < 110 && b < 110 {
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
    let (plain_count, _min, _plain_max, _, _) = render(EllipsizeMode::Off);
    let (end_count, _min, end_max, _, _) = render(EllipsizeMode::End);
    assert!(
        end_max <= 59,
        "End ellipsize must fit the rect: max_x={end_max}"
    );
    assert!(
        end_count < plain_count,
        "End ellipsize must truncate ink: plain={plain_count} end={end_count}"
    );
    let (mid_count, _min, mid_max, left3, right3) = render(EllipsizeMode::Middle);
    assert!(mid_max <= 59, "Middle ellipsize must fit: max_x={mid_max}");
    assert!(left3 && right3, "Middle keeps both ends' ink");
    assert!(
        mid_count < plain_count,
        "Middle truncates: {mid_count} < {plain_count}"
    );
    let (start_count, start_min, start_max, _, _) = render(EllipsizeMode::Start);
    assert!(
        start_max <= 59,
        "Start ellipsize must fit: max_x={start_max}"
    );
    assert!(
        start_min >= 0 && start_count < plain_count,
        "Start truncates"
    );
}

/// F-051: text outline stamps paint the outline color past the
/// main glyph's left edge.
#[test]
fn test_text_outline_pixels() {
    use bitras_core::scene::{Node, Scene, TextNode, TextOutline};

    let render = |outline: Option<TextOutline>| {
        let mut scene = Scene::new();
        scene.add(Node::text(TextNode {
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
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(160, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        let mut min_red_x = i32::MAX;
        for y in 0..40u32 {
            for x in 0..160u32 {
                let (r, g, b, _a) = pixel_at(pixmap, x, y);
                if r > 150 && g < 110 && b < 110 {
                    min_red_x = min_red_x.min(x as i32);
                }
            }
        }
        let mut blue_left = false;
        for y in 0..40u32 {
            for x in 0..160u32 {
                let (r, g, b, _a) = pixel_at(pixmap, x, y);
                if b > 150 && r < 110 && g < 110 && (x as i32) < min_red_x {
                    blue_left = true;
                }
            }
        }
        (min_red_x, blue_left)
    };
    let (min_plain, blue_plain) = render(None);
    assert!(min_plain < 150, "plain H must paint");
    assert!(!blue_plain, "no outline: no blue past the glyph");
    let (min_outlined, blue_left) = render(Some(TextOutline {
        color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        width: 3.0,
    }));
    assert_eq!(min_outlined, min_plain, "main run unchanged by outline");
    assert!(
        blue_left,
        "outline stamps must paint blue past the main glyph"
    );
}

/// F-071: emboldened text paints strictly more ink than plain
/// (four subpixel stamps under the main run).
#[test]
fn test_text_embolden_pixels() {
    use bitras_core::scene::{Node, Scene, TextNode};

    let render = |embolden: bool| {
        let mut scene = Scene::new();
        scene.add(Node::text(TextNode {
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
            embolden,
            gradient_fill: None,
            sdf: false,
            hinting: Default::default(),
            pattern_fill: Default::default(),
            shadow: None,
            outline: None,
            spans: Vec::new(),
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(160, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        let mut ink = 0usize;
        let mut red_sum = 0u64;
        for y in 0..40u32 {
            for x in 0..160u32 {
                let (r, g, b, _a) = pixel_at(pixmap, x, y);
                if r > 150 && g < 110 && b < 110 {
                    ink += 1;
                }
                if g < 110 && b < 110 {
                    red_sum += r as u64;
                }
            }
        }
        (ink, red_sum)
    };
    let (plain_ink, plain_sum) = render(false);
    let (bold_ink, bold_sum) = render(true);
    assert!(plain_ink > 0, "plain H must paint");
    assert!(
        bold_ink > plain_ink,
        "embolden must add ink: {bold_ink} vs {plain_ink}"
    );
    assert!(
        bold_sum > plain_sum,
        "embolden must deepen coverage: {bold_sum} vs {plain_sum}"
    );
}

/// F-102 (#9 remainder): hinting policies reach the shaper/rasterizer --
/// Off (unhinted swash outlines) and Metrics (integral advance snapping)
/// both change the rendered pixels vs the Default policy.
#[test]
fn test_text_hinting_policies_pixels() {
    use bitras_core::scene::{Node, Scene, TextHinting, TextNode};

    let render =
        |text: &str, hinting: TextHinting, font: bitras_core::resources::handle::FontDescriptor| {
            let mut scene = Scene::new();
            scene.add(Node::text(TextNode {
                rect: Rect::new(0.0, 0.0, 280.0, 40.0),
                text: text.into(),
                font,
                font_size: 14.0,
                color: Color::rgba(1.0, 1.0, 1.0, 1.0),
                horizontal_align: bitras_core::scene::TextAlign::Left,
                vertical_align: bitras_core::scene::VerticalAlign::Top,
                direction: bitras_core::scene::TextDirection::Auto,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: 0.0,
                ellipsize: bitras_core::scene::EllipsizeMode::Off,
                embolden: false,
                hinting,
                pattern_fill: Default::default(),
                gradient_fill: None,
                sdf: false,
                shadow: None,
                outline: None,
                spans: Vec::new(),
            }));
            let cmds = bitras_core::render_graph::build(&scene);
            let mut backend = SoftwareBackend::new(280, 40).unwrap();
            RenderBackend::begin_frame(&mut backend);
            RenderBackend::execute(&mut backend, &cmds);
            RenderBackend::end_frame(&mut backend);
            backend.pixmap().encode_png().unwrap()
        };
    let fd = bitras_core::resources::handle::FontDescriptor::default();

    let default = render("Hinting fi", TextHinting::Default, fd.clone());
    let off = render("Hinting fi", TextHinting::Off, fd.clone());
    assert_ne!(
        default, off,
        "DISABLE_HINTING must change rasterized outlines"
    );

    let metrics = render("iiiiiiiiii", TextHinting::Metrics, fd.clone());
    let plain = render("iiiiiiiiii", TextHinting::Default, fd);
    assert_ne!(metrics, plain, "metrics hinting must snap advances");

    // Font features reach shaping: disabling the standard ligature
    // changes the "fi" rendering vs the font default.
    use bitras_core::resources::handle::FontFeature;
    let liga_off = bitras_core::resources::handle::FontDescriptor::default()
        .with_features(vec![FontFeature::try_disable("liga").expect("4-byte tag")]);
    let with_liga = render(
        "fi",
        TextHinting::Default,
        bitras_core::resources::handle::FontDescriptor::default(),
    );
    let without = render("fi", TextHinting::Default, liga_off);
    assert_ne!(with_liga, without, "liga=0 must change shaping");
}

/// F-073: gradient fill tints glyphs along the ramp (left ink
/// red-dominant, right ink blue-dominant).
#[test]
fn test_text_gradient_fill_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, InterpSpace, LinearGradient};
    use bitras_core::scene::{Node, Scene, TextNode};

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
    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 0.0, 150.0, 40.0),
        text: "HHHH".into(),
        font: Default::default(),
        font_size: 24.0,
        color: Color::rgba(0.0, 1.0, 0.0, 1.0),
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
        gradient_fill: Some(Gradient::Linear(LinearGradient {
            spread: GradientSpread::Pad,
            interp: InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (70.0, 0.0),
            stops,
            dither: false,
        })),
        shadow: None,
        outline: None,
        spans: Vec::new(),
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(160, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();

    // Strongest ink pixel in the left third vs the right third.
    let strongest = |x0: u32, x1: u32| {
        let mut best = (0u32, (0u8, 0u8, 0u8));
        for y in 0..40u32 {
            for x in x0..x1 {
                let (r, g, b, _a) = pixel_at(pixmap, x, y);
                let s = r as u32 + g as u32 + b as u32;
                if s > best.0 {
                    best = (s, (r, g, b));
                }
            }
        }
        best.1
    };
    let (lr, lg, lb) = strongest(10, 30);
    let (rr, rg, rb) = strongest(55, 80);
    assert!(lr > 150 && lb < 110, "left ink must be red: {lr},{lg},{lb}");
    assert!(
        rb > 150 && rr < 110,
        "right ink must be blue: {rr},{rg},{rb}"
    );
}

/// F-103: pattern fill tints glyphs by image texel at their centers
/// (left red texel, next tile blue texel; solid green never leaks).
#[test]
fn test_text_pattern_fill_pixels() {
    use bitras_core::scene::{Fill, ImageFilter, ImageRepeat, Node, Scene, TextNode};

    // 2x1 image: texel 0 red, texel 1 blue; tile_scale 40 repeats it
    // every 80px in rect-local space.
    let id = bitras_core::image_store::register_image(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255])
        .expect("valid test image");
    let handle = bitras_core::resources::handle::ImageHandle(id);

    let mut scene = Scene::new();
    scene.add(Node::text(TextNode {
        rect: Rect::new(10.0, 0.0, 150.0, 40.0),
        text: "HHHH".into(),
        font: Default::default(),
        font_size: 24.0,
        color: Color::rgba(0.0, 1.0, 0.0, 1.0),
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
        gradient_fill: None,
        pattern_fill: Some(Fill::Pattern {
            handle,
            repeat: ImageRepeat::Repeat,
            filter: ImageFilter::Bilinear,
            tile_scale: 40.0,
            transform: None,
        }),
        shadow: None,
        outline: None,
        spans: Vec::new(),
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(160, 40).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();

    let strongest = |x0: u32, x1: u32| {
        let mut best = (0u32, (0u8, 0u8, 0u8));
        for y in 0..40u32 {
            for x in x0..x1 {
                let (r, g, b, _a) = pixel_at(pixmap, x, y);
                let s = r as u32 + g as u32 + b as u32;
                if s > best.0 {
                    best = (s, (r, g, b));
                }
            }
        }
        best.1
    };
    let (lr, lg, lb) = strongest(10, 30);
    let (rr, rg, rb) = strongest(45, 75);
    assert!(
        lr > 150 && lb < 110 && lg < 110,
        "left ink must be red: {lr},{lg},{lb}"
    );
    assert!(
        rb > 150 && rr < 110 && rg < 110,
        "mid ink must be blue: {rr},{rg},{rb}"
    );
}

/// F-045: sharp text shadow paints a dark offset copy under the
/// glyphs (visible past the main run's right edge).
#[test]
fn test_text_shadow_pixels() {
    use bitras_core::scene::{Node, Scene, TextNode, TextShadow};

    let render = |shadow: Option<TextShadow>| {
        let mut scene = Scene::new();
        scene.add(Node::text(TextNode {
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
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(160, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let pixmap = backend.pixmap();
        let mut plain_right = -1i32;
        let mut shadow_beyond = false;
        for y in 0..40u32 {
            for x in 0..160u32 {
                let (r, g, b, _a) = pixel_at(pixmap, x, y);
                if r > 150 && g < 110 && b < 110 {
                    plain_right = plain_right.max(x as i32);
                }
            }
        }
        for y in 0..40u32 {
            for x in 0..160u32 {
                let (r, g, b, a) = pixel_at(pixmap, x, y);
                if a > 200 && r < 60 && g < 60 && b < 60 && (x as i32) > plain_right + 2 {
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
    let (shadow_right, shadow_beyond) = render(Some(TextShadow {
        color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        offset: (14.0, 0.0),
    }));
    assert_eq!(shadow_right, plain_right, "main run unchanged by shadow");
    assert!(
        shadow_beyond,
        "shadow copy must paint dark past the main glyph"
    );
}

/// F-044: letter-spacing pushes the second glyph right (scene
/// TextNode -> batcher -> DrawTextRun -> shaping attrs).
#[test]
fn test_text_letter_spacing_pixels() {
    use bitras_core::scene::{Node, Scene, TextNode};

    let render = |spacing: f32| {
        let mut scene = Scene::new();
        scene.add(Node::text(TextNode {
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
        }));
        let cmds = bitras_core::render_graph::build(&scene);
        let mut backend = SoftwareBackend::new(160, 40).unwrap();
        RenderBackend::begin_frame(&mut backend);
        RenderBackend::execute(&mut backend, &cmds);
        RenderBackend::end_frame(&mut backend);
        let mut best = -1i32;
        for x in 0..160u32 {
            let (r, g, b, _a) = pixel_at(backend.pixmap(), x, 20);
            if r > 150 && g < 110 && b < 110 {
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

/// F-042: Decal linear gradient paints only inside the domain
/// strip; outside it stays transparent (tiny-skia has no Decal, so
/// this exercises the analytical-sampler route).
#[test]
fn test_gradient_linear_decal_pixels() {
    use bitras_core::color::{Gradient, GradientSpread, LinearGradient};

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
            spread: GradientSpread::Decal,
            interp: bitras_core::color::InterpSpace::Srgb,
            start: (25.0, 0.0),
            end: (75.0, 0.0),
            stops,
            dither: false,
        }),
        border_radius: [0.0; 4],
    }];
    let mut backend = SoftwareBackend::new(100, 20).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let pixmap = backend.pixmap();
    let left = pixel_at(pixmap, 10, 10);
    assert_eq!(
        left.3, 0,
        "outside the decal domain must stay clear: {left:?}"
    );
    let mid = pixel_at(pixmap, 50, 10);
    assert!(
        mid.0 > 80 && mid.2 > 80,
        "domain midpoint must blend red/blue, got {mid:?}"
    );
    let right = pixel_at(pixmap, 90, 10);
    assert_eq!(
        right.3, 0,
        "outside the decal domain must stay clear: {right:?}"
    );
}

/// D-31: the analytical gradient sampler recycles one surface-sized
/// coverage mask. A fresh `Mask::new` zeroed the whole surface per draw
/// (megabytes on 4K for a small panel); the scratch clears only the
/// previous path's footprint.
#[test]
fn test_gradient_scratch_mask_is_reused() {
    use bitras_core::color::{Gradient, GradientSpread, LinearGradient};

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
        rect: Rect::new(8.0, 8.0, 16.0, 16.0),
        gradient: Gradient::Linear(LinearGradient {
            spread: GradientSpread::Decal,
            interp: bitras_core::color::InterpSpace::Srgb,
            start: (8.0, 8.0),
            end: (24.0, 8.0),
            stops,
            dither: false,
        }),
        border_radius: [6.0; 4],
    }];
    let mut backend = SoftwareBackend::new(64, 64).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let (mask, dirty) = backend
        .gradient_scratch
        .as_ref()
        .expect("the analytical branch stores its coverage mask");
    let ptr = mask.data().as_ptr();
    assert!(
        dirty.left() <= 8 && dirty.right() >= 24 && dirty.top() <= 8 && dirty.bottom() >= 24,
        "the dirty rect covers the drawn footprint: {dirty:?}"
    );
    assert!(
        dirty.width() < 64 && dirty.height() < 64,
        "the whole surface is not tracked as dirty: {dirty:?}"
    );
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let (mask, _) = backend.gradient_scratch.as_ref().unwrap();
    assert_eq!(
        mask.data().as_ptr(),
        ptr,
        "the next analytical gradient reuses the buffer instead of Mask::new"
    );
}

/// F-041: a 12-stop SVG linear gradient retains stops past the old
/// 8-stop cap -- the right edge must reach the red last stop, not the
/// gray stop-7 the old cap clamped to.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_gradient_twelve_stops_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="10" viewBox="0 0 100 10"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#000000"/><stop offset="0.091" stop-color="#171717"/><stop offset="0.182" stop-color="#2e2e2e"/><stop offset="0.273" stop-color="#464646"/><stop offset="0.364" stop-color="#5d5d5d"/><stop offset="0.455" stop-color="#747474"/><stop offset="0.545" stop-color="#8b8b8b"/><stop offset="0.636" stop-color="#a2a2a2"/><stop offset="0.727" stop-color="#b9b9b9"/><stop offset="0.818" stop-color="#d1d1d1"/><stop offset="0.909" stop-color="#e8e8e8"/><stop offset="1" stop-color="#ff0000"/></linearGradient></defs><rect x="0" y="0" width="100" height="10" fill="url(#g)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 100.0, 10.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let mut backend = SoftwareBackend::new(100, 10).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);
    let right = pixel_at(backend.pixmap(), 99, 5);
    assert!(
        right.0 > 200 && right.1 < 80 && right.2 < 80,
        "12th stop (red) must paint the right edge, got {right:?}"
    );
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_linear_gradient_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="10" viewBox="0 0 100 10"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><rect x="0" y="0" width="100" height="10" fill="url(#g)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 100.0, 10.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut backend = SoftwareBackend::new(100, 10).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let left = pixel_at(pixmap, 5, 5);
    let right = pixel_at(pixmap, 94, 5);
    assert!(
        left.0 > 200 && left.2 < 55,
        "left must be red, got {left:?}"
    );
    assert!(
        right.2 > 200 && right.0 < 55,
        "right must be blue, got {right:?}"
    );
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_radial_gradient_pixels() {
    use bitras_core::scene::{Node, Scene, SvgNode};
    use bitras_core::svg::SvgDocument;

    let doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100"><defs><radialGradient id="g" cx="0.5" cy="0.5" r="0.5"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#000000"/></radialGradient></defs><rect x="0" y="0" width="100" height="100" fill="url(#g)"/></svg>"##,
    )
    .unwrap();
    let mut scene = Scene::new();
    scene.add(Node::svg(SvgNode {
        rect: Rect::new(0.0, 0.0, 100.0, 100.0),
        document: std::sync::Arc::new(doc),
        color: None,
        rotation: 0.0,
    }));
    let cmds = bitras_core::render_graph::build(&scene);

    let mut backend = SoftwareBackend::new(100, 100).unwrap();
    RenderBackend::begin_frame(&mut backend);
    RenderBackend::execute(&mut backend, &cmds);
    RenderBackend::end_frame(&mut backend);

    let pixmap = backend.pixmap();
    let center = pixel_at(pixmap, 50, 50);
    let corner = pixel_at(pixmap, 2, 2);
    let lum = |p: (u8, u8, u8, u8)| (p.0 as u16 + p.1 as u16 + p.2 as u16) / 3;
    assert!(
        lum(center) > lum(corner) + 40,
        "center must be brighter, got {center:?} vs {corner:?}"
    );
}

#[test]
fn test_shadow_blur_change_forces_redraw() {
    use bitras_core::scene::Shadow;

    fn shadowed_pixels(blur: f32) -> usize {
        let mut backend = SoftwareBackend::new(30, 30).unwrap();
        RenderBackend::begin_frame(&mut backend);
        backend.execute(&[RenderCommand::draw_shadow(
            Rect::new(5.0, 5.0, 10.0, 10.0),
            Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                offset: (0.0, 0.0),
                blur_radius: blur,
                style: bitras_core::scene::MaskStyle::Normal,
            },
        )]);
        RenderBackend::end_frame(&mut backend);
        let (_, _, pixels) = backend.pixels();
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count()
    }

    let sharp = shadowed_pixels(0.0);
    let blurred = shadowed_pixels(8.0);
    assert_eq!(sharp, 100, "sharp shadow covers exactly its rect");
    assert!(
        blurred > sharp,
        "blur must spread beyond the rect (sharp={sharp}, blurred={blurred})"
    );
}
