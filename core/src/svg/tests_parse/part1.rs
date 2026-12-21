//! tests_parse split part 1 (WP-19 pure move).

use super::*;

#[test]
fn test_filter_component_transfer_gamma_and_discrete_alpha() {
    // F-040: gamma bends only its channel (missing funcs default to
    // identity); discrete alpha quantizes by floor(v * n).
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="g"><feComponentTransfer><feFuncR type="gamma" amplitude="1" exponent="2" offset="0"/></feComponentTransfer></filter><filter id="d"><feComponentTransfer><feFuncA type="discrete" tableValues="0 1"/></feComponentTransfer></filter></defs><rect x="0" y="0" width="10" height="10" fill="#808080" filter="url(#g)"/><rect x="20" y="0" width="10" height="10" fill="#ff000040" filter="url(#d)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(gamma_shape) = &doc.elements[0] else {
        panic!("expected the gamma rect");
    };
    let fill = gamma_shape.fill.expect("fill");
    // 128/255 ~= 0.502; squared ~= 0.252. Green/blue stay identity.
    assert!(
        (fill.r - 0.252).abs() < 0.01 && (fill.g - 0.502).abs() < 0.01,
        "gamma must bend red only, got {fill:?}"
    );
    let SvgElement::Shape(discrete_shape) = &doc.elements[1] else {
        panic!("expected the discrete rect");
    };
    let fill = discrete_shape.fill.expect("fill");
    // alpha 64/255 ~= 0.251 -> floor(0.251 * 2) = 0 -> tableValues[0] = 0.
    assert!(
        fill.a < 0.01,
        "discrete alpha must quantize to 0, got {fill:?}"
    );
    assert!(fill.r > 0.95, "red channel untouched, got {fill:?}");
}

#[test]
fn test_filter_component_transfer_table_and_chain_resolves() {
    // F-040+F-058: table interpolates its knots; a chained filter
    // (transfer + identity color matrix) now resolves and bakes in
    // order (red -> table -> 0 -> identity -> black).
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="t"><feComponentTransfer><feFuncR type="table" tableValues="1 0"/></feComponentTransfer></filter><filter id="chain"><feComponentTransfer><feFuncR type="table" tableValues="1 0"/></feComponentTransfer><feColorMatrix type="matrix" values="1 0 0 0 0, 0 1 0 0 0, 0 0 1 0 0, 0 0 0 1 0"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#t)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#chain)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(table_shape) = &doc.elements[0] else {
        panic!("expected the table rect");
    };
    let fill = table_shape.fill.expect("fill");
    assert!(fill.r < 0.05, "table 1->0 must map red to 0, got {fill:?}");
    let SvgElement::Shape(chain_shape) = &doc.elements[1] else {
        panic!("expected the chain rect");
    };
    let fill = chain_shape.fill.expect("fill");
    assert!(
        fill.r < 0.05,
        "chained transfer+identity must resolve to black, got {fill:?}"
    );
}

#[test]
fn test_vector_effect_non_scaling_stroke_flag() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><path d="M0 0 L10 0" stroke="#000" vector-effect="non-scaling-stroke"/><path d="M0 0 L10 0" stroke="#000"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(a) = &doc.elements[0] else {
        panic!("shape a")
    };
    let SvgElement::Shape(b) = &doc.elements[1] else {
        panic!("shape b")
    };
    assert!(a.non_scaling_stroke);
    assert!(!b.non_scaling_stroke);
}

#[test]
fn test_mix_blend_mode_parsed_on_group_and_shape() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><g mix-blend-mode="overlay"><rect x="0" y="0" width="10" height="10" mix-blend-mode="screen"/></g></svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[0] else {
        panic!("group")
    };
    assert_eq!(g.mix_blend, crate::scene::BlendMode::Overlay);
    let SvgElement::Shape(s) = &g.children[0] else {
        panic!("shape")
    };
    assert_eq!(s.mix_blend, crate::scene::BlendMode::Screen);
}

#[test]
fn test_mask_resolves_on_shape_with_obb_defaults() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><mask id="m"><rect width="10" height="10" fill="#fff"/></mask></defs><rect x="0" y="0" width="60" height="40" fill="#ff0000" mask="url(#m)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("shape")
    };
    let mask = shape.mask.as_ref().expect("resolved mask");
    assert!(
        mask.object_bounding_box,
        "maskUnits defaults to objectBoundingBox"
    );
    assert!(!mask.content_object_bounding_box);
    assert_eq!(
        (mask.x, mask.y, mask.width, mask.height),
        (-0.1, -0.1, 1.2, 1.2)
    );
    assert_eq!(mask.elements.len(), 1);
    assert!(!mask.alpha, "mask-type defaults to luminance");
}

#[test]
fn test_css_inline_style_overrides_presentation_attr() {
    // F-057: style="" wins over the fill presentation attribute.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><rect x="0" y="0" width="10" height="10" fill="#ff0000" style="fill:#0000ff"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("shape")
    };
    let fill = shape.fill.expect("fill");
    assert!(
        fill.b > 0.95 && fill.r < 0.05,
        "inline style must win: {fill:?}"
    );
}

#[test]
fn test_css_style_element_cascade_specificity() {
    // F-057: <style> rules apply by specificity (id > class > tag),
    // inline style beats rules, !important rules beat inline.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><style>rect { fill: #00ff00; } .c { fill: #0000ff; } #i { fill: #ffff00; } rect { stroke: #000000; }</style><rect id="i" class="c" x="0" y="0" width="10" height="10" fill="#ff0000"/><rect class="c" x="20" y="0" width="10" height="10" fill="#ff0000"/><rect x="40" y="0" width="10" height="10" fill="#ff0000" style="fill:#ff00ff"/></svg>"##,
    )
    .unwrap();
    let fills: Vec<_> = doc
        .elements
        .iter()
        .filter_map(|e| match e {
            SvgElement::Shape(s) => s.fill,
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 3);
    assert!(
        fills[0].r > 0.95 && fills[0].g > 0.95 && fills[0].b < 0.05,
        "#id rule (yellow) wins: {:?}",
        fills[0]
    );
    assert!(
        fills[1].b > 0.95 && fills[1].g < 0.05,
        ".class rule (blue) beats tag: {:?}",
        fills[1]
    );
    assert!(
        fills[2].r > 0.95 && fills[2].b > 0.95,
        "inline style (magenta) beats rules: {:?}",
        fills[2]
    );
}

/// F-130 (#52): descendant/child combinators + compound selectors.
#[test]
fn test_css_combinators_descendant_child_compound() {
    use crate::color::Color;
    use crate::svg::SvgElement;
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><style>
            rect { fill: #111111; }
            g rect { fill: #222222; }
            g > rect { stroke: #333333; }
            #wrap > .hot { fill: #444444; }
            rect.hot { stroke-width: 7; }
        </style>
        <g id="wrap">
            <rect class="hot" x="0" y="0" width="10" height="10"/>
            <g><rect x="20" y="0" width="10" height="10"/></g>
        </g>
        <rect x="40" y="0" width="10" height="10"/>
        </svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[0] else {
        panic!("group")
    };
    let SvgElement::Shape(hot) = &g.children[0] else {
        panic!("hot rect")
    };
    // #wrap > .hot (300+200) beats g rect (100+100) beats rect (100).
    assert_eq!(
        hot.fill,
        Some(Color::rgba(
            0x44 as f32 / 255.0,
            0x44 as f32 / 255.0,
            0x44 as f32 / 255.0,
            1.0
        ))
    );
    // g > rect matches direct child; rect.hot compound sets width.
    assert!(hot.stroke.is_some(), "child combinator stroke applies");
    assert_eq!(hot.stroke_width, 7.0);
    let SvgElement::Group(inner) = &g.children[1] else {
        panic!("inner group")
    };
    let SvgElement::Shape(deep) = &inner.children[0] else {
        panic!("deep rect")
    };
    // Descendant `g rect` applies at depth 2; child `g > rect` also
    // applies (its parent is a g) -- stroke comes from `g > rect`.
    assert_eq!(
        deep.fill,
        Some(Color::rgba(
            0x22 as f32 / 255.0,
            0x22 as f32 / 255.0,
            0x22 as f32 / 255.0,
            1.0
        ))
    );
    assert!(deep.stroke.is_some(), "nested g is still a g parent");
    let SvgElement::Shape(outside) = &doc.elements[1] else {
        panic!("outside rect")
    };
    // Outside any g: only the bare `rect` rule applies.
    assert_eq!(
        outside.fill,
        Some(Color::rgba(
            0x11 as f32 / 255.0,
            0x11 as f32 / 255.0,
            0x11 as f32 / 255.0,
            1.0
        ))
    );
    assert!(
        outside.stroke.is_none(),
        "no g ancestor -> no child/descendant match"
    );
}

#[test]
fn test_css_specificity_id_beats_many_classes() {
    // Correct CSS packing: one id beats any number of classes
    // (the previous 300/200/100 weights got this backwards).
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><style>.a.b.c.d { fill: #0000ff; } #i { fill: #ff0000; }</style><rect id="i" class="a b c d" x="0" y="0" width="10" height="10"/></svg>"##,
    )
    .unwrap();
    let fills: Vec<_> = doc
        .elements
        .iter()
        .filter_map(|e| match e {
            SvgElement::Shape(s) => s.fill,
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 1);
    assert!(
        fills[0].r > 0.95 && fills[0].b < 0.05,
        "id rule wins: {:?}",
        fills[0]
    );
}

#[cfg(feature = "svg-selectors")]
#[test]
fn test_css_full_selectors_sibling_attr_pseudo() {
    use crate::color::Color;
    use crate::svg::SvgElement;
    // F-145: selectors-crate engine -- adjacent/general sibling
    // combinators, structural pseudo-classes, attribute selectors.
    // (Style element last so rects are children 1..3 of <svg>.)
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100">
        <rect id="a" data-k="1" x="0" y="0" width="10" height="10"/>
        <rect class="x" x="20" y="0" width="10" height="10"/>
        <rect x="40" y="0" width="10" height="10"/>
        <style>
          rect:first-child { fill: #ff0000; }
          rect + rect { fill: #0000ff; }
          rect:nth-child(3) { fill: #ffff00; }
          rect ~ rect { stroke: #00ff00; }
          [data-k="1"] { stroke-width: 9; }
          rect:not(.x) { stroke-dasharray: 3; }
        </style>
        </svg>"##,
    )
    .unwrap();
    let shapes: Vec<_> = doc
        .elements
        .iter()
        .filter_map(|e| match e {
            SvgElement::Shape(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(shapes.len(), 3);
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
    let yellow = Color::rgba(1.0, 1.0, 0.0, 1.0);
    assert_eq!(shapes[0].fill, Some(red), ":first-child");
    assert_eq!(shapes[1].fill, Some(blue), "adjacent sibling");
    assert_eq!(
        shapes[2].fill,
        Some(yellow),
        ":nth-child(3) beats + combinator"
    );
    assert!(shapes[0].stroke.is_none(), "general sibling excludes self");
    assert_eq!(shapes[1].stroke, Some(Color::rgba(0.0, 1.0, 0.0, 1.0)));
    assert_eq!(shapes[2].stroke, Some(Color::rgba(0.0, 1.0, 0.0, 1.0)));
    assert_eq!(shapes[0].stroke_width, 9.0, "attribute selector");
    assert!(shapes[0].dash.is_some(), ":not(.x) matches first");
    assert!(shapes[1].dash.is_none(), ":not(.x) excludes .x");
}

#[test]
fn test_css_important_beats_inline_and_group_inherits() {
    // F-057: !important rule beats inline normal declarations; a
    // group-level rule inherits into unfilled children via the
    // presentation-attribute chain.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><style>g { fill: #123456; } rect { fill: #ff0000 !important; }</style><g><rect x="0" y="0" width="10" height="10" style="fill:#00ff00"/></g></svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[0] else {
        panic!("group")
    };
    let SvgElement::Shape(shape) = &g.children[0] else {
        panic!("shape")
    };
    let fill = shape.fill.expect("fill");
    assert!(
        fill.r > 0.95,
        "!important tag rule must beat inline + inherited: {fill:?}"
    );
}

#[test]
fn test_mask_type_alpha_resolves() {
    // F-052: mask-type="alpha" resolves to an alpha mask.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><mask id="m" mask-type="alpha"><rect width="10" height="10" fill="#fff"/></mask></defs><rect x="0" y="0" width="60" height="40" fill="#ff0000" mask="url(#m)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("shape")
    };
    assert!(shape.mask.as_ref().expect("mask").alpha);
}

#[test]
fn test_filter_gaussian_blur_sigma_resolves() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="b"><feGaussianBlur stdDeviation="2"/></filter><filter id="chain"><feGaussianBlur stdDeviation="5"/><feColorMatrix type="matrix" values="1 0 0 0 0, 0 1 0 0 0, 0 0 1 0 0, 0 0 0 1 0"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#b)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#chain)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(a) = &doc.elements[0] else {
        panic!("shape a")
    };
    assert_eq!(a.blur, Some(2.0));
    let SvgElement::Shape(b) = &doc.elements[1] else {
        panic!("shape b")
    };
    assert_eq!(
        b.blur,
        Some(5.0),
        "chained blur resolves (F-058), identity matrix baked"
    );
}

#[test]
fn test_filter_convolve_resolves() {
    // F-055/F-237: kernel/order/divisor/bias/target resolve; the
    // cap is 7x7 (raised from 5x5 in F-237).
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="s"><feConvolveMatrix order="3" kernelMatrix="0 -1 0 -1 4 -1 0 -1 0" divisor="1" bias="0.1"/></filter><filter id="big"><feConvolveMatrix order="7" kernelMatrix="0 0 0 0 0 0 0 0 0 0 0 0 0 1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#s)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#big)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(a) = &doc.elements[0] else {
        panic!("shape a")
    };
    let c = a.convolve.expect("convolve resolves");
    assert_eq!(c.order, (3, 3));
    assert_eq!(c.kernel[4], 4.0);
    assert_eq!(c.kernel[1], -1.0);
    assert_eq!(c.divisor, 1.0);
    assert!((c.bias - 0.1).abs() < 1e-6);
    assert_eq!(c.target, (1, 1));
    assert!(!c.preserve_alpha);
    let SvgElement::Shape(b) = &doc.elements[1] else {
        panic!("shape b")
    };
    let big = b.convolve.expect("order 7 resolves (F-237 cap raise)");
    assert_eq!(big.order, (7, 7));
    assert_eq!(big.kernel[13], 1.0);
}

/// C-1: feConvolveMatrix targetX/targetY must be an integer kernel index;
/// out-of-range values reject the primitive instead of reaching backends.
#[test]
fn test_filter_convolve_target_bounds() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="ok"><feConvolveMatrix order="3" kernelMatrix="0 1 0 1 1 1 0 1 0" targetX="2" targetY="0"/></filter><filter id="high"><feConvolveMatrix order="3" kernelMatrix="1" targetX="3"/></filter><filter id="neg"><feConvolveMatrix order="3" kernelMatrix="1" targetY="-1"/></filter><filter id="frac"><feConvolveMatrix order="3" kernelMatrix="1" targetX="1.5"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#ok)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#high)"/><rect x="40" y="0" width="10" height="10" fill="#ff0000" filter="url(#neg)"/><rect x="60" y="0" width="10" height="10" fill="#ff0000" filter="url(#frac)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(ok) = &doc.elements[0] else {
        panic!("ok shape");
    };
    let c = ok.convolve.expect("in-range target resolves");
    assert_eq!(c.target, (2, 0));
    for (i, elem) in doc.elements.iter().enumerate().skip(1).take(3) {
        let SvgElement::Shape(shape) = elem else {
            panic!("shape {i}");
        };
        assert!(
            shape.convolve.is_none(),
            "invalid target must reject the filter (element {i})"
        );
    }
}

#[test]
fn test_filter_turbulence_and_displacement_resolve() {
    // F-060: feTurbulence params + feDisplacementMap channel defaults.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="t"><feTurbulence type="fractalNoise" baseFrequency="0.05 0.1" numOctaves="3" seed="7"/></filter><filter id="d"><feDisplacementMap scale="12" xChannelSelector="R"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#t)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#d)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(a) = &doc.elements[0] else {
        panic!("shape a")
    };
    let t = a.turbulence.expect("turbulence resolves");
    assert_eq!(t.base_frequency, (0.05, 0.1));
    assert_eq!(t.octaves, 3);
    assert_eq!(t.seed, 7);
    assert_eq!(t.turb_type, crate::scene::TurbType::FractalNoise);
    let SvgElement::Shape(b) = &doc.elements[1] else {
        panic!("shape b")
    };
    let d = b.displacement.expect("displacement resolves");
    assert_eq!(d.scale, 12.0);
    assert_eq!(d.x_channel, 0);
    assert_eq!(d.y_channel, 3, "yChannelSelector defaults to A");
}

#[test]
fn test_filter_chain_multi_layer_prims_resolve() {
    // F-066: two layer primitives (blur + offset) resolve as a chain.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="c"><feGaussianBlur stdDeviation="2"/><feOffset dx="3" dy="4"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#c)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("shape")
    };
    let chain = shape.filter_chain.as_ref().expect("chain resolves");
    assert_eq!(chain.nodes.len(), 2);
    use crate::scene::{FilterInput, FilterNode, FilterPrim};
    assert_eq!(
        chain.nodes[0],
        FilterNode {
            prim: FilterPrim::Blur(2.0),
            inputs: vec![FilterInput::Previous],
            subregion: None
        }
    );
    assert_eq!(
        chain.nodes[1],
        FilterNode {
            prim: FilterPrim::Offset(3.0, 4.0),
            inputs: vec![FilterInput::Previous],
            subregion: None
        }
    );
    assert_eq!(shape.blur, None, "chains bypass single fields");
}

/// F-074: feMerge / feComposite-over between the previous
/// result and SourceGraphic resolve as Merge chain prims.
#[test]
fn test_filter_merge_and_composite_over_resolve() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="m1"><feGaussianBlur stdDeviation="3" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter><filter id="m2"><feGaussianBlur stdDeviation="3" result="b"/><feMerge><feMergeNode in="SourceGraphic"/><feMergeNode in="b"/></feMerge></filter><filter id="m3"><feGaussianBlur stdDeviation="3" result="b"/><feComposite operator="over" in="SourceGraphic" in2="b"/></filter><filter id="m4"><feGaussianBlur stdDeviation="3" result="b"/><feComposite operator="in" in="b" in2="SourceGraphic"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#m1)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#m2)"/><rect x="40" y="0" width="10" height="10" fill="#ff0000" filter="url(#m3)"/><rect x="60" y="0" width="10" height="10" fill="#ff0000" filter="url(#m4)"/></svg>"##,
    )
    .unwrap();
    let shape = |i: usize| match &doc.elements[i] {
        SvgElement::Shape(s) => s,
        _ => panic!("shape {i}"),
    };
    use crate::scene::{FilterInput, FilterNode, FilterPrim};
    let c1 = shape(0).filter_chain.as_ref().expect("m1 resolves");
    assert_eq!(
        c1.nodes[1],
        FilterNode {
            prim: FilterPrim::Merge,
            inputs: vec![FilterInput::Named(0), FilterInput::SourceGraphic],
            subregion: None
        }
    );
    let c2 = shape(1).filter_chain.as_ref().expect("m2 resolves");
    assert_eq!(
        c2.nodes[1],
        FilterNode {
            prim: FilterPrim::Merge,
            inputs: vec![FilterInput::SourceGraphic, FilterInput::Named(0)],
            subregion: None
        }
    );
    let c3 = shape(2).filter_chain.as_ref().expect("m3 resolves");
    assert_eq!(
        c3.nodes[1],
        FilterNode {
            prim: FilterPrim::Merge,
            inputs: vec![FilterInput::Named(0), FilterInput::SourceGraphic],
            subregion: None
        }
    );
    let s4 = shape(3);
    // F-096 superseded the F-074 expectation: operator="in" now
    // resolves as ClipIn (prev clipped by the source alpha).
    let c4 = s4.filter_chain.as_ref().expect("in resolves since F-096");
    assert_eq!(
        c4.nodes[1],
        FilterNode {
            prim: FilterPrim::ClipIn,
            inputs: vec![FilterInput::Named(0), FilterInput::SourceGraphic],
            subregion: None
        }
    );
    assert_eq!(s4.blur, None);
}

/// F-076: feDiffuse/feSpecularLighting resolve as Lighting prims
/// (lone prims ride filter_chain; defaults per spec).
#[test]
fn test_filter_lighting_resolves() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="d"><feDiffuseLighting surfaceScale="2" diffuseColor="#ffffff"><feDistantLight azimuth="45" elevation="60"/></feDiffuseLighting></filter><filter id="s"><feSpecularLighting specularConstant="0.5" specularExponent="12"><fePointLight x="10" y="20" z="30"/></feSpecularLighting></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#d)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#s)"/></svg>"##,
    )
    .unwrap();
    let shape = |i: usize| match &doc.elements[i] {
        SvgElement::Shape(s) => s,
        _ => panic!("shape {i}"),
    };
    let c1 = shape(0).filter_chain.as_ref().expect("diffuse resolves");
    assert_eq!(c1.nodes.len(), 1);
    match &c1.nodes[0].prim {
        crate::scene::FilterPrim::Lighting(l) => {
            assert!(!l.specular);
            assert_eq!(l.surface_scale, 2.0);
            assert_eq!(l.constant, 1.0);
            assert_eq!(l.color, crate::color::Color::rgba(1.0, 1.0, 1.0, 1.0));
            assert_eq!(
                l.light,
                crate::scene::LightSource::Distant {
                    azimuth: 45.0,
                    elevation: 60.0
                }
            );
        }
        other => panic!("expected Lighting, got {other:?}"),
    }
    let c2 = shape(1).filter_chain.as_ref().expect("specular resolves");
    match &c2.nodes[0].prim {
        crate::scene::FilterPrim::Lighting(l) => {
            assert!(l.specular);
            assert_eq!(l.constant, 0.5);
            assert_eq!(l.exponent, 12.0);
            assert_eq!(
                l.color,
                crate::color::Color::rgba(1.0, 1.0, 1.0, 1.0),
                "specularColor defaults white"
            );
            assert_eq!(
                l.light,
                crate::scene::LightSource::Point {
                    x: 10.0,
                    y: 20.0,
                    z: 30.0
                }
            );
        }
        other => panic!("expected Lighting, got {other:?}"),
    }
}

/// F-096: feComposite in/atop/arithmetic resolve; unknown ops don't.
#[test]
fn test_filter_composite_operators_resolve() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="c1"><feGaussianBlur stdDeviation="3" result="b"/><feComposite operator="in" in="b" in2="SourceGraphic"/></filter><filter id="c2"><feGaussianBlur stdDeviation="3" result="b"/><feComposite operator="atop" in="SourceGraphic" in2="b"/></filter><filter id="c3"><feGaussianBlur stdDeviation="3" result="b"/><feComposite operator="arithmetic" k1="0.5" k2="1" in="b" in2="SourceGraphic"/></filter><filter id="c4"><feGaussianBlur stdDeviation="3" result="b"/><feComposite operator="bogus" in="b" in2="SourceGraphic"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#c1)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#c2)"/><rect x="40" y="0" width="10" height="10" fill="#ff0000" filter="url(#c3)"/><rect x="60" y="0" width="10" height="10" fill="#ff0000" filter="url(#c4)"/></svg>"##,
    )
    .unwrap();
    let shape = |i: usize| match &doc.elements[i] {
        SvgElement::Shape(s) => s,
        _ => panic!("shape {i}"),
    };
    use crate::scene::{FilterInput, FilterNode, FilterPrim};
    let c1 = shape(0).filter_chain.as_ref().expect("in resolves");
    assert_eq!(
        c1.nodes[1],
        FilterNode {
            prim: FilterPrim::ClipIn,
            inputs: vec![FilterInput::Named(0), FilterInput::SourceGraphic],
            subregion: None
        }
    );
    let c2 = shape(1).filter_chain.as_ref().expect("atop resolves");
    assert_eq!(
        c2.nodes[1],
        FilterNode {
            prim: FilterPrim::Composite {
                blend: crate::scene::BlendMode::SrcAtop
            },
            inputs: vec![FilterInput::SourceGraphic, FilterInput::Named(0)],
            subregion: None,
        }
    );
    let c3 = shape(2).filter_chain.as_ref().expect("arithmetic resolves");
    assert_eq!(
        c3.nodes[1],
        FilterNode {
            prim: FilterPrim::Composite {
                blend: crate::scene::BlendMode::Arithmetic {
                    k1: 0.5,
                    k2: 1.0,
                    k3: 0.0,
                    k4: 0.0
                },
            },
            inputs: vec![FilterInput::Named(0), FilterInput::SourceGraphic],
            subregion: None,
        }
    );
    let s4 = shape(3);
    assert!(s4.filter_chain.is_none(), "bogus operator stays unresolved");
    assert_eq!(s4.blur, None);
}

/// F-106: the classic drop-shadow recipe resolves as a named
/// graph (blur of SourceAlpha, flood, composite-in, merge).
#[test]
fn test_filter_named_graph_drop_shadow_resolves() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="ds"><feGaussianBlur in="SourceAlpha" stdDeviation="3" result="b"/><feFlood flood-color="black" result="f"/><feComposite in="b" in2="f" operator="in" result="c"/><feMerge><feMergeNode in="c"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><rect x="20" y="20" width="20" height="20" fill="#ff0000" filter="url(#ds)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(s) = &doc.elements[0] else {
        panic!("shape")
    };
    let chain = s.filter_chain.as_ref().expect("named graph resolves");
    use crate::scene::{FilterInput, FilterPrim};
    assert_eq!(chain.nodes.len(), 4);
    assert!(matches!(chain.nodes[0].prim, FilterPrim::Blur(_)));
    assert_eq!(chain.nodes[0].inputs, vec![FilterInput::SourceAlpha]);
    assert!(matches!(chain.nodes[1].prim, FilterPrim::Flood { .. }));
    assert!(chain.nodes[1].inputs.is_empty());
    assert!(matches!(chain.nodes[2].prim, FilterPrim::ClipIn));
    assert_eq!(
        chain.nodes[2].inputs,
        vec![FilterInput::Named(0), FilterInput::Named(1)]
    );
    assert!(matches!(chain.nodes[3].prim, FilterPrim::Merge));
    assert_eq!(
        chain.nodes[3].inputs,
        vec![FilterInput::Named(2), FilterInput::SourceGraphic]
    );
}

#[test]
fn test_filter_morphology_resolves() {
    // F-054: feMorphology operator/radius resolve onto the shape.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="d"><feMorphology operator="dilate" radius="2 3"/></filter><filter id="e"><feMorphology radius="4"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#d)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#e)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(a) = &doc.elements[0] else {
        panic!("shape a")
    };
    let m = a.morphology.expect("dilate resolves");
    assert_eq!(m.op, crate::scene::MorphOp::Dilate);
    assert_eq!(m.radius, [2.0, 3.0]);
    let SvgElement::Shape(b) = &doc.elements[1] else {
        panic!("shape b")
    };
    let m = b.morphology.expect("erode resolves");
    assert_eq!(m.op, crate::scene::MorphOp::Erode);
    assert_eq!(m.radius, [4.0, 4.0], "single radius duplicates to ry");
}

#[test]
fn test_filter_flood_and_offset_resolve() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="fl"><feFlood flood-color="#00ff00" flood-opacity="0.5"/></filter><filter id="of"><feOffset dx="7" dy="-3"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#fl)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#of)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(a) = &doc.elements[0] else {
        panic!("shape a")
    };
    let flood = a.flood.as_ref().expect("resolved flood");
    assert!(flood.color.g > 0.95 && flood.color.r < 0.05);
    assert!(
        (flood.color.a - 0.5).abs() < 0.01,
        "flood-opacity folded: {}",
        flood.color.a
    );
    assert!(flood.object_bounding_box);
    assert_eq!(
        (flood.x, flood.y, flood.width, flood.height),
        (-0.1, -0.1, 1.2, 1.2)
    );
    let SvgElement::Shape(b) = &doc.elements[1] else {
        panic!("shape b")
    };
    assert_eq!(b.filter_offset, Some((7.0, -3.0)));
    assert!(b.flood.is_none());
}

/// F-116: `<filter>` effects region + primitive subregions resolve
/// onto the graph; absent region attrs leave the region `None`.
#[test]
fn test_filter_region_and_subregion_resolve() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 200 80"><defs><filter id="r" x="0" y="0" width="0.5" height="1"><feGaussianBlur stdDeviation="2" x="0" y="0" width="0.25" height="1"/><feOffset dx="3" dy="4"/></filter><filter id="u" filterUnits="userSpaceOnUse" x="5" y="6" width="30" height="40"><feGaussianBlur stdDeviation="2"/><feOffset dx="1" dy="1"/></filter><filter id="p" filterUnits="userSpaceOnUse" primitiveUnits="objectBoundingBox" x="10%" y="20%" width="50%" height="25%"><feGaussianBlur stdDeviation="2" x="25%" y="0" width="50%" height="1"/><feOffset dx="1" dy="1"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#r)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#u)"/><rect x="40" y="0" width="10" height="10" fill="#ff0000" filter="url(#p)"/></svg>"##,
    )
    .unwrap();
    let shape = |i: usize| match &doc.elements[i] {
        SvgElement::Shape(s) => s,
        _ => panic!("shape {i}"),
    };
    let g = shape(0)
        .filter_chain
        .as_ref()
        .expect("region graph resolves");
    assert_eq!(
        g.region,
        Some(crate::scene::FilterRegion {
            x: 0.0,
            y: 0.0,
            width: 0.5,
            height: 1.0,
            object_bounding_box: true,
        })
    );
    // B6#16: primitiveUnits defaults to userSpaceOnUse, independent
    // of filterUnits (which defaults to objectBoundingBox).
    assert!(!g.primitive_units_object_bounding_box);
    assert_eq!(g.nodes[0].subregion, Some([0.0, 0.0, 0.25, 1.0]));
    assert_eq!(g.nodes[1].subregion, None);
    let g2 = shape(1)
        .filter_chain
        .as_ref()
        .expect("userSpace graph resolves");
    assert!(!g2.primitive_units_object_bounding_box);
    let region = g2.region.expect("userSpace region present");
    assert!(!region.object_bounding_box);
    assert_eq!(
        (region.x, region.y, region.width, region.height),
        (5.0, 6.0, 30.0, 40.0)
    );
    // B6#16: userSpaceOnUse percentages resolve against the viewport
    // (200x80); primitiveUnits=objectBoundingBox makes subregions
    // bbox fractions.
    let g3 = shape(2)
        .filter_chain
        .as_ref()
        .expect("primitiveUnits graph resolves");
    assert!(g3.primitive_units_object_bounding_box);
    let region = g3.region.expect("percent region present");
    assert!(!region.object_bounding_box);
    assert_eq!(
        (region.x, region.y, region.width, region.height),
        (20.0, 16.0, 100.0, 20.0)
    );
    assert_eq!(g3.nodes[0].subregion, Some([0.25, 0.0, 0.5, 1.0]));
}

/// F-118/F-124: `feDisplacementMap` with a turbulence `in2`
/// resolves with `Displacement.map = Turbulence(..)`; a blurred
/// distinct map resolves as a rendered-surface input (slot
/// assigned by the split, sampled at rasterization).
#[test]
fn test_filter_displacement_turbulence_map_resolves() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="good"><feTurbulence type="fractalNoise" baseFrequency="0.08" numOctaves="3" seed="11" result="t"/><feDisplacementMap in="SourceGraphic" in2="t" scale="20" xChannelSelector="R" yChannelSelector="G"/></filter><filter id="bad"><feGaussianBlur stdDeviation="3" result="b"/><feDisplacementMap in="SourceGraphic" in2="b" scale="20"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#good)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#bad)"/></svg>"##,
    )
    .unwrap();
    let shape = |i: usize| match &doc.elements[i] {
        SvgElement::Shape(s) => s,
        _ => panic!("shape {i}"),
    };
    let chain = shape(0)
        .filter_chain
        .as_ref()
        .expect("turbulence map resolves");
    assert_eq!(chain.nodes.len(), 2);
    match &chain.nodes[1].prim {
        crate::scene::FilterPrim::Displacement(d) => {
            assert_eq!(d.scale, 20.0);
            assert_eq!((d.x_channel, d.y_channel), (0, 1));
            match d.map {
                Some(crate::scene::DisplacementMap::Turbulence(t)) => {
                    assert_eq!(t.seed, 11);
                    assert_eq!(t.octaves, 3);
                }
                other => panic!("expected turbulence map, got {other:?}"),
            }
        }
        other => panic!("expected Displacement, got {other:?}"),
    }
    assert_eq!(
        chain.nodes[1].inputs,
        vec![crate::scene::FilterInput::SourceGraphic]
    );
    // F-124: blurred distinct map -> graph with [in, in2] inputs.
    let bad = shape(1)
        .filter_chain
        .as_ref()
        .expect("surface map resolves");
    assert_eq!(bad.nodes.len(), 2);
    match &bad.nodes[1].prim {
        crate::scene::FilterPrim::Displacement(d) => {
            assert_eq!(d.map, None, "surface slot is assigned by the split");
        }
        other => panic!("expected Displacement, got {other:?}"),
    }
    assert_eq!(
        bad.nodes[1].inputs,
        vec![
            crate::scene::FilterInput::SourceGraphic,
            crate::scene::FilterInput::Named(0),
        ]
    );
    assert_eq!(shape(1).displacement, None);
}

/// F-132 (#52): percentage dasharray lengths resolve against
/// the normalized viewBox diagonal (100x100 -> base 100).
#[test]
fn test_dasharray_percent_lengths() {
    use crate::svg::SvgElement;
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><rect x="0" y="0" width="10" height="10" stroke="#000000" stroke-dasharray="10% 5%"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(s) = &doc.elements[0] else {
        panic!("shape")
    };
    let dash = s.dash.as_ref().expect("percent dash resolves");
    assert_eq!(dash.segments(), &[10.0, 5.0]);
}

#[test]
fn test_path_smooth_arc_and_implicit_repetition() {
    use crate::geometry::PathCommand;
    use crate::svg::SvgElement;
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 200 200"><path d="M0 0 L10 0 20 0 20 10 C30 10 40 20 50 20 S70 30 80 20 Q90 10 100 20 T120 20 A10 10 0 0 1 140 20 Z" fill="red"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("shape")
    };
    let cmds = &shape.path.commands;
    // MoveTo + 3 implicit-capable L + C + S + Q + T + Arc(2 cubics) + Close
    assert!(
        matches!(cmds[0], PathCommand::MoveTo(0.0, 0.0)),
        "{:?}",
        cmds[0]
    );
    assert!(
        matches!(cmds[3], PathCommand::LineTo(20.0, 10.0)),
        "implicit L repetition: {:?}",
        cmds[3]
    );
    // S reflects previous cubic's second control (40,20) across (50,20) -> (60,20).
    let s_idx = cmds
        .iter()
        .position(|c| matches!(c, PathCommand::CubicTo(..)))
        .unwrap()
        + 1;
    match cmds[s_idx] {
        PathCommand::CubicTo(c1x, c1y, _, _, x, y) => {
            assert_eq!((c1x, c1y), (60.0, 20.0), "S reflection");
            assert_eq!((x, y), (80.0, 20.0));
        }
        other => panic!("expected S cubic, got {other:?}"),
    }
    // Arc endpoint lands exactly and bulges above the chord (sweep=1
    // from (120,20) to (140,20) passes through top (130,10)).
    let arc_cubics: Vec<_> = cmds
        .iter()
        .filter(|c| matches!(c, PathCommand::CubicTo(..)))
        .collect();
    assert_eq!(arc_cubics.len(), 4, "C + S + 2 arc cubics: {cmds:?}");
    assert!(matches!(
        cmds[cmds.len() - 2],
        PathCommand::CubicTo(_, _, _, _, 140.0, 20.0)
    ));
    assert!(matches!(cmds.last(), Some(PathCommand::Close)));
}

#[test]
fn test_path_unknown_command_drops_path() {
    // F-146 audit: unknown letters used to be skipped silently,
    // misinterpreting the remaining numbers. Now the whole path
    // is dropped (lenient-invalid), never partially misread.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><path d="M0 0 X10 10 L20 20" fill="red"/><rect x="0" y="0" width="5" height="5"/></svg>"##,
    )
    .unwrap();
    assert_eq!(
        doc.elements.len(),
        1,
        "path dropped, rect remains: {:?}",
        doc.elements.len()
    );
}

#[test]
fn test_named_colors_and_hex_alpha_and_rgb_percent() {
    use crate::color::Color;
    use crate::svg::SvgElement;
    let one = |svg: &str| -> Option<Color> {
        let doc = SvgDocument::parse(svg).unwrap();
        doc.elements.iter().find_map(|e| match e {
            SvgElement::Shape(s) => s.fill,
            _ => None,
        })
    };
    let wrap = |fill: &str| {
        format!(
            r##"<svg viewBox="0 0 10 10"><rect x="0" y="0" width="10" height="10" fill="{fill}"/></svg>"##
        )
    };
    assert_eq!(
        one(&wrap("orange")),
        Some(Color::rgba(1.0, 165.0 / 255.0, 0.0, 1.0))
    );
    assert_eq!(
        one(&wrap("rebeccapurple")),
        Some(Color::rgba(102.0 / 255.0, 51.0 / 255.0, 153.0 / 255.0, 1.0))
    );
    assert_eq!(
        one(&wrap("#f008")),
        Some(Color::rgba(1.0, 0.0, 0.0, 136.0 / 255.0))
    );
    assert_eq!(
        one(&wrap("rgb(100%, 0%, 50%)")),
        Some(Color::rgba(1.0, 0.0, 0.5, 1.0))
    );
    assert_eq!(
        one(&wrap("RED")),
        Some(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        "case-insensitive"
    );
}

#[test]
fn test_xml_numeric_entities_in_text_and_attrs() {
    // F-150 audit: &#65; / &#x42; survived literally before.
    #[cfg(feature = "svg-text")]
    {
        let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><text x="0" y="10">A&#65;&#x42;&amp;&lt;</text><rect id="x&#65;y" x="0" y="0" width="10" height="10"/></svg>"##,
    )
    .unwrap();
        let texts: Vec<_> = doc
            .elements
            .iter()
            .filter_map(|e| match e {
                SvgElement::Text(t) => Some(t),
                SvgElement::Group(g) => g.children.iter().find_map(|c| match c {
                    SvgElement::Text(t) => Some(t),
                    _ => None,
                }),
                _ => None,
            })
            .collect();
        assert!(!texts.is_empty(), "text element present");
        assert_eq!(texts[0].content, "AAB&<");
    }
}

#[test]
fn test_xml_nbsp_entity_decodes() {
    // D-15 remainder: &nbsp; survived literally before.
    #[cfg(feature = "svg-text")]
    {
        let doc = SvgDocument::parse(
            r##"<svg viewBox="0 0 100 100"><text x="0" y="10">a&nbsp;b&#160;c</text></svg>"##,
        )
        .unwrap();
        let content = doc.elements.iter().find_map(|e| match e {
            SvgElement::Text(t) => Some(t.content.clone()),
            _ => None,
        });
        assert_eq!(content.as_deref(), Some("a\u{00A0}b\u{00A0}c"));
    }
}

#[test]
fn test_cdata_text_content_preserved() {
    // CDATA was unsupported: the section was consumed as a bogus
    // tag and its text lost (probe: elements=1, texts=[]).
    #[cfg(feature = "svg-text")]
    {
        let doc = SvgDocument::parse(
            r##"<svg viewBox="0 0 100 100"><text x="0" y="10"><![CDATA[a<b & c>d]]></text><rect x="0" y="0" width="10" height="10"/></svg>"##,
        )
        .unwrap();
        assert_eq!(doc.elements.len(), 2, "text + rect kept");
        let content = doc.elements.iter().find_map(|e| match e {
            SvgElement::Text(t) => Some(t.content.clone()),
            _ => None,
        });
        assert_eq!(content.as_deref(), Some("a<b & c>d"));
        // Unterminated CDATA: graceful stop, no panic/hang.
        let doc = SvgDocument::parse(
            r##"<svg viewBox="0 0 100 100"><text x="0" y="10"><![CDATA[never closed</text></svg>"##,
        )
        .unwrap();
        assert!(doc.elements.is_empty());
    }
}

#[test]
fn test_quoted_gt_inside_attribute_value_keeps_element() {
    // D-15 remainder: a naive find('>') truncated the tag at the
    // quoted '>', dropping the element (elements=[] probe) when the
    // quoted '>' preceded the geometry attributes.
    for svg in [
        r##"<svg viewBox="0 0 100 100"><rect data-x="a>b" x="1" y="2" width="10" height="20" fill="#ff0000"/></svg>"##,
        r##"<svg viewBox="0 0 100 100"><rect data-x='a>b' x="1" y="2" width="10" height="20" fill="#ff0000"/></svg>"##,
        r##"<svg viewBox="0 0 100 100"><rect x="1" y="2" width="10" height="20" data-x="a>b" fill="#ff0000"/></svg>"##,
        r##"<svg viewBox="0 0 100 100"><rect data-x='a>b' x="1" y="2" width="10" height="20" fill="#ff0000"/></svg>"##,
        r##"<svg viewBox="0 0 100 100"><rect x="1" y="2" width="10" height="20" data-x="a>b" fill="#ff0000"/></svg>"##,
    ] {
        let doc = SvgDocument::parse(svg).unwrap();
        assert_eq!(doc.elements.len(), 1, "element kept for {svg}");
        match &doc.elements[0] {
            SvgElement::Shape(shape) => {
                let bb = shape.path.bounding_box().expect("rect bounds");
                assert_eq!(
                    (bb.width, bb.height),
                    (10.0, 20.0),
                    "attrs intact for {svg}"
                );
            }
            other => panic!("expected shape, got {other:?}"),
        }
    }
    // Unterminated quote: no panic/hang -- the tag scan finds no
    // closing '>' outside the quote and stops, dropping the tag.
    let doc = SvgDocument::parse(r##"<svg viewBox="0 0 100 100"><rect x="1" y="2" width="10" height="20" data-x="oops/></svg>"##).unwrap();
    assert_eq!(doc.elements.len(), 0);
}

#[test]
fn test_use_expansion_budget_bounds_amplification() {
    // Audit: nested <use> amplified a ~0.5KB source into ~8.7k
    // elements (branching 3, depth 7). Deeper nesting must fail
    // on the instantiation budget, not expand without bound.
    let mut defs = String::from(r##"<g id="l0"><rect x="0" y="0" width="5" height="5"/></g>"##);
    for d in 1..=12 {
        defs.push_str(&format!(r##"<g id="l{d}">"##));
        for _ in 0..3 {
            defs.push_str(&format!(r##"<use href="#l{}"/>"##, d - 1));
        }
        defs.push_str("</g>");
    }
    let svg =
        format!(r##"<svg viewBox="0 0 100 100"><defs>{defs}</defs><use href="#l12"/></svg>"##);
    // F-222 (eval D-16): instantiations past the budget are skipped;
    // the document survives with a bounded expansion.
    let doc = SvgDocument::parse(&svg).expect("over-budget expansion truncates, doc survives");
    assert!(!doc.elements.is_empty());
}

#[test]
fn test_gradient_over_32_stops_are_kept_without_resampling() {
    // D-11: gradients hold an open stop list, so all 40 authored stops
    // survive (no fixed-32 truncation and no resampling).
    #[cfg(feature = "svg-gradient")]
    {
        let mut stops = String::new();
        for i in 0..40 {
            let color = if i == 39 { "#0000ff" } else { "#ff0000" };
            stops.push_str(&format!(
                r##"<stop offset="{}" stop-color="{}"/>"##,
                i as f32 / 39.0,
                color
            ));
        }
        let svg = format!(
            r##"<svg viewBox="0 0 100 100"><defs><linearGradient id="g">{stops}</linearGradient></defs><rect x="0" y="0" width="10" height="10" fill="url(#g)"/></svg>"##
        );
        let doc = SvgDocument::parse(&svg).unwrap();
        let shape = doc.elements.iter().find_map(|e| match e {
            SvgElement::Shape(s) => Some(s),
            _ => None,
        });
        let shape = shape.expect("rect shape");
        let grad = shape.fill_gradient.as_ref().expect("gradient fill");
        let stops = grad.stops();
        assert_eq!(stops.len(), 40);
        assert_eq!(stops[0].offset, 0.0);
        assert_eq!(stops[38].offset, 38.0 / 39.0);
        assert!((stops[39].offset - 1.0).abs() < 1e-6);
        assert_eq!(
            stops[39].color,
            Color::rgba(0.0, 0.0, 1.0, 1.0),
            "last stop preserved"
        );
    }
}

#[test]
fn test_gradient_stroke_is_preserved_not_none() {
    // D-17 remainder: stroke="url(#g)" used to resolve to
    // stroke: None (no paint server was ever consulted for strokes).
    #[cfg(feature = "svg-gradient")]
    {
        let doc = SvgDocument::parse(
            r##"<svg viewBox="0 0 100 100"><defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><rect x="0" y="0" width="10" height="10" fill="none" stroke="url(#g)" stroke-width="4"/></svg>"##,
        )
        .unwrap();
        let shape = doc.elements.iter().find_map(|e| match e {
            SvgElement::Shape(s) => Some(s),
            _ => None,
        });
        let shape = shape.expect("rect shape");
        assert!(shape.stroke_gradient.is_some(), "gradient stroke preserved");
        // Solid-only painters fall back to the first stop.
        assert_eq!(shape.stroke, Some(Color::rgba(1.0, 0.0, 0.0, 1.0)));
        assert_eq!(shape.stroke_width, 4.0);
        // Missing paint server: explicit fallback paint wins.
        let doc = SvgDocument::parse(
            r##"<svg viewBox="0 0 100 100"><rect x="0" y="0" width="10" height="10" fill="none" stroke="url(#missing) #00ff00" stroke-width="2"/></svg>"##,
        )
        .unwrap();
        let shape = doc.elements.iter().find_map(|e| match e {
            SvgElement::Shape(s) => Some(s),
            _ => None,
        });
        let shape = shape.expect("rect shape");
        assert!(shape.stroke_gradient.is_none());
        assert_eq!(shape.stroke, Some(Color::rgba(0.0, 1.0, 0.0, 1.0)));
    }
}

#[test]
fn garbage_and_truncated_documents_fail_loudly() {
    // Eval 2026-12-14 #4: corrupt/truncated input used to parse as
    // Ok(empty), indistinguishable from a valid empty document.
    for src in [
        "not xml at all <<<",
        "d=\"M,,,\"",
        "<rect width=\"1\"/>",
        "<svg><rect x=\"1\"",
        "<svg>",
    ] {
        assert!(SvgDocument::parse(src).is_err(), "expected Err for {src:?}");
    }
    assert!(SvgDocument::parse("<svg viewBox=\"0 0 10 10\"></svg>").is_ok());
    assert!(SvgDocument::parse("<svg viewBox=\"0 0 10 10\"/>").is_ok());
    assert!(SvgDocument::parse(
        "<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"
    )
    .is_ok());
}

#[test]
fn test_batch3_svg_paint_and_text_guards() {
    // B5#17/R-040: rgb()/rgba() components clamp into range.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><rect x="0" y="0" width="10" height="10" fill="rgb(300, -5, 50%)"/><rect x="20" y="0" width="10" height="10" fill="rgba(255, 0, 0, 2.5)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(a) = &doc.elements[0] else {
        panic!("shape a")
    };
    assert_eq!(a.fill, Some(Color::rgba(1.0, 0.0, 0.5, 1.0)), "rgb clamped");
    let SvgElement::Shape(b) = &doc.elements[1] else {
        panic!("shape b")
    };
    assert_eq!(
        b.fill,
        Some(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        "alpha clamped"
    );
    // B5#16: base64 data after a terminal padding quad is rejected.
    assert!(crate::svg::paints::decode_base64("QQ==QQ==").is_none());
    assert!(crate::svg::paints::decode_base64("QQ==").is_some());
    // R-040: exponent lengths parse (with and without units).
    assert_eq!(crate::svg::paints::parse_length("1e2"), Some(100.0));
    assert_eq!(crate::svg::paints::parse_length("1e2px"), Some(100.0));
    assert_eq!(crate::svg::paints::parse_length("2E-1in"), Some(19.2));
    // B5#8: invalid linecap inherits instead of resetting to butt.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><g stroke-linecap="round"><path d="M0 0L10 10" stroke="#000000" stroke-linecap="bogus" fill="none"/></g></svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[0] else {
        panic!("group")
    };
    let SvgElement::Shape(sh) = &g.children[0] else {
        panic!("shape")
    };
    assert_eq!(sh.line_cap, crate::geometry::StrokeCap::Round);
    // R-037: font-weight/text-anchor captured at parse (svg-text only).
    #[cfg(feature = "svg-text")]
    {
        let doc = SvgDocument::parse(
            r##"<svg viewBox="0 0 100 100"><text x="10" y="20" font-size="16" font-weight="bold" text-anchor="middle">Hi</text></svg>"##,
        )
        .unwrap();
        let SvgElement::Text(t) = &doc.elements[0] else {
            panic!("text")
        };
        assert_eq!(t.font_weight, 700);
        assert_eq!(t.text_anchor, crate::svg::SvgTextAnchor::Middle);
    }
    // R-040: gamma with exponent<0 at v=0 must not yield NaN.
    let f = crate::svg::paints::TransferFn::Gamma {
        amplitude: 0.0,
        exponent: -1.0,
        offset: 0.0,
    };
    assert_eq!(f.eval(0.0), 0.0);
    assert!(f.eval(f32::NAN).is_finite());
}

#[test]
fn test_stroke_pattern_resolves() {
    // B6#13: stroke="url(#pat)" resolves into stroke_pattern.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><pattern id="p" width="20" height="20" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="#ff0000"/></pattern></defs><path d="M0 0L50 50" stroke="url(#p)" stroke-width="6" fill="none"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("expected shape");
    };
    assert!(shape.stroke_pattern.is_some(), "stroke pattern resolved");
    assert!(shape.fill_pattern.is_none());
}
