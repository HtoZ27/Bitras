//! Element/tree parsing tests (facade leaf of `svg`).
//!
//! Moved verbatim: shapes, groups, text, bounds, caps on untrusted input.

use std::collections::HashMap;

use super::paints::Inherited;
use super::parse::parse_elements;
use super::*;
use crate::geometry::PathCommand;

#[test]
fn test_svg_fit_to_rect_letterboxes_uniformly() {
    let doc = SvgDocument::parse(r#"<svg viewBox="0 0 100 100"></svg>"#).unwrap();
    let fit = doc
        .fit_to_rect(&crate::geometry::Rect::new(40.0, 20.0, 200.0, 100.0))
        .unwrap();
    assert_eq!((fit.scale_x, fit.scale_y), (1.0, 1.0));
    assert_eq!((fit.offset_x, fit.offset_y), (90.0, 20.0));
}

#[test]
fn test_svg_fit_to_rect_accounts_for_viewbox_origin() {
    let doc = SvgDocument::parse(r#"<svg viewBox="10 20 100 50"></svg>"#).unwrap();
    let fit = doc
        .fit_to_rect(&crate::geometry::Rect::new(0.0, 0.0, 200.0, 100.0))
        .unwrap();
    assert_eq!(
        (fit.scale_x, fit.scale_y, fit.offset_x, fit.offset_y),
        (2.0, 2.0, 0.0, 0.0)
    );
}

#[test]
fn test_svg_viewport_uses_intrinsic_size_without_viewbox() {
    let doc = SvgDocument::parse(r#"<svg width="200" height="100"></svg>"#).unwrap();
    assert_eq!(doc.viewport(), (0.0, 0.0, 200.0, 100.0));
    let fit = doc
        .fit_to_rect(&crate::geometry::Rect::new(10.0, 10.0, 200.0, 100.0))
        .unwrap();
    assert_eq!(
        (fit.scale_x, fit.scale_y, fit.offset_x, fit.offset_y),
        (1.0, 1.0, 10.0, 10.0)
    );
}

#[test]
fn test_svg_fit_to_rect_rejects_degenerate_rect() {
    let doc = SvgDocument::parse(r#"<svg viewBox="0 0 100 100"></svg>"#).unwrap();
    assert!(doc
        .fit_to_rect(&crate::geometry::Rect::new(0.0, 0.0, 0.0, 100.0))
        .is_none());
    assert!(doc
        .fit_to_rect(&crate::geometry::Rect::new(0.0, 0.0, f32::NAN, 100.0))
        .is_none());
}

#[test]
fn test_svg_preserve_aspect_ratio_parses_into_the_document() {
    let doc = SvgDocument::parse(r#"<svg viewBox="0 0 100 100" preserveAspectRatio="none"></svg>"#)
        .unwrap();
    assert_eq!(doc.preserve_aspect, PreserveAspectRatio::None);

    let doc = SvgDocument::parse(
        r#"<svg viewBox="0 0 100 100" preserveAspectRatio="xMaxYMin slice"></svg>"#,
    )
    .unwrap();
    assert_eq!(
        doc.preserve_aspect,
        PreserveAspectRatio::Slice(SvgAlign {
            x: SvgAlignX::Max,
            y: SvgAlignY::Min,
        })
    );
    let fit = doc
        .fit_to_rect(&crate::geometry::Rect::new(0.0, 0.0, 200.0, 100.0))
        .unwrap();
    assert_eq!((fit.scale_x, fit.scale_y), (2.0, 2.0));
    assert_eq!((fit.offset_x, fit.offset_y), (0.0, 0.0));

    let doc = SvgDocument::parse(r#"<svg viewBox="0 0 100 100"></svg>"#).unwrap();
    assert_eq!(doc.preserve_aspect, PreserveAspectRatio::default());
}

#[test]
fn test_svg_fill_rule_parses_and_inherits() {
    use crate::scene::ClipRule;

    let doc = SvgDocument::parse(
        r##"<svg>
            <g fill-rule="evenodd">
                <rect x="0" y="0" width="10" height="10" fill="#ff0000"/>
            </g>
            <rect x="0" y="0" width="10" height="10" fill="#ff0000" fill-rule="nonzero"/>
            <rect x="0" y="0" width="10" height="10" fill="#ff0000"/>
        </svg>"##,
    )
    .unwrap();
    match &doc.elements[0] {
        SvgElement::Group(group) => match &group.children[0] {
            SvgElement::Shape(shape) => assert_eq!(shape.fill_rule, ClipRule::EvenOdd),
            _ => panic!("expected shape inside group"),
        },
        _ => panic!("expected group"),
    }
    match &doc.elements[1] {
        SvgElement::Shape(shape) => assert_eq!(shape.fill_rule, ClipRule::NonZero),
        _ => panic!("expected shape"),
    }
    match &doc.elements[2] {
        SvgElement::Shape(shape) => assert_eq!(shape.fill_rule, ClipRule::NonZero),
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_svg_parse_empty() {
    let doc = SvgDocument::parse("<svg></svg>").unwrap();
    assert!(doc.elements.is_empty());
}

#[test]
fn test_svg_parse_rect() {
    let svg = r#"<svg viewBox="0 0 100 100"><rect x="10" y="20" width="50" height="30" fill="red"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.view_box, Some((0.0, 0.0, 100.0, 100.0)));
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            assert!(shape.fill.is_some());
            assert!(!shape.path.is_empty());
        }
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_svg_parse_circle() {
    let svg = r#"<svg><circle cx="50" cy="50" r="25" fill="blue"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
}

#[test]
fn test_svg_parse_path() {
    let svg = r#"<svg><path d="M 10 10 L 90 10 L 90 90 Z" fill="green"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            assert_eq!(shape.path.commands.len(), 4); // M, L, L, Z
        }
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_svg_parse_polygon() {
    let svg = r#"<svg><polygon points="50,5 90,90 10,90" fill="yellow"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
}

#[test]
fn test_svg_bounding_box() {
    let svg = r#"<svg><rect x="10" y="20" width="50" height="30"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    let bb = doc.bounding_box().unwrap();
    assert_eq!(bb.x, 10.0);
    assert_eq!(bb.y, 20.0);
    assert_eq!(bb.width, 50.0);
    assert_eq!(bb.height, 30.0);
}

#[test]
fn test_svg_recursive_group_parsing() {
    let svg = r##"<svg>
        <g opacity="0.8">
            <rect x="0" y="0" width="50" height="50" fill="red"/>
            <g>
                <circle cx="25" cy="25" r="10" fill="blue"/>
            </g>
        </g>
    </svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    // Should have one group element
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Group(g) => {
            // Group should have 2 children: rect + nested group
            assert_eq!(g.children.len(), 2);
            // First child is a shape (rect)
            assert!(matches!(&g.children[0], SvgElement::Shape(_)));
            // Second child is a nested group
            match &g.children[1] {
                SvgElement::Group(inner) => {
                    assert_eq!(inner.children.len(), 1);
                    assert!(matches!(&inner.children[0], SvgElement::Shape(_)));
                }
                _ => panic!("Expected nested group"),
            }
        }
        _ => panic!("Expected group element"),
    }
}

#[test]
fn test_svg_parse_ellipse() {
    let svg = r#"<svg><ellipse cx="50" cy="30" rx="40" ry="20" fill="blue"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            assert!(!shape.path.is_empty());
        }
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_svg_parse_line() {
    let svg =
        r#"<svg><line x1="10" y1="20" x2="80" y2="90" stroke="black" stroke-width="2"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            assert!(shape.fill.is_none(), "lines should have no fill by default");
            assert!(shape.stroke.is_some());
            assert_eq!(shape.stroke_width, 2.0);
        }
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_svg_parse_path_with_curves() {
    let svg = r#"<svg><path d="M 10 80 C 40 10, 65 10, 95 80 S 150 150, 180 80" fill="none" stroke="red"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
}

#[test]
fn test_svg_invalid_format() {
    let result = SvgDocument::parse("no tags here");
    assert!(result.is_err());
}

#[test]
fn test_svg_viewbox_and_dimensions() {
    let svg = r#"<svg width="200" height="100" viewBox="0 0 200 100"></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.width, Some(200.0));
    assert_eq!(doc.height, Some(100.0));
    assert_eq!(doc.view_box, Some((0.0, 0.0, 200.0, 100.0)));
}

#[test]
fn test_svg_polyline_not_closed() {
    let svg = r#"<svg><polyline points="10,10 50,50 90,10" stroke="blue" fill="none"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            // polyline should NOT have close command
            let last = shape.path.commands.last().unwrap();
            assert!(!matches!(last, PathCommand::Close));
        }
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_svg_empty_bounding_box() {
    let doc = SvgDocument::new();
    assert!(doc.bounding_box().is_none());
}

#[test]
fn test_svg_parse_rect_with_rx_ry() {
    let svg = r#"<svg><rect x="0" y="0" width="100" height="50" rx="10" ry="5" fill="red"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            // Rounded rect should have cubic curves
            assert!(shape.path.commands.len() > 5);
        }
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_svg_parse_group_with_opacity() {
    let svg =
        r#"<svg><g opacity="0.5"><rect x="0" y="0" width="10" height="10" fill="red"/></g></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Group(g) => {
            assert_eq!(g.opacity, Some(0.5));
            assert_eq!(g.children.len(), 1);
        }
        _ => panic!("expected group"),
    }
}

#[cfg(feature = "svg-text")]
#[test]
fn test_svg_parse_text_minimal() {
    let svg = r#"<svg width="100" height="100"><text x="10" y="20" font-size="14" fill="red" font-family="sans-serif">Hi &amp; bye</text></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Text(t) => {
            assert_eq!((t.x, t.y), (10.0, 20.0));
            assert_eq!(t.font_size, 14.0);
            assert_eq!(t.fill, Some(Color::rgba(1.0, 0.0, 0.0, 1.0)));
            assert_eq!(t.family.as_deref(), Some("sans-serif"));
            assert_eq!(t.content, "Hi & bye");
        }
        _ => panic!("expected text"),
    }
}

#[cfg(feature = "svg-text")]
#[test]
fn test_svg_cdata_text_keeps_entities_literal() {
    // D-3: CDATA is literal text. `<![CDATA[&amp; &lt;]]>` must keep the
    // entity spelling instead of being decoded to `&` and `<` by the
    // shared entity pass that runs over the assembled text buffer.
    let doc = SvgDocument::parse(r#"<svg><text><![CDATA[&amp; &lt;]]></text></svg>"#).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Text(t) => assert_eq!(t.content, "&amp; &lt;"),
        _ => panic!("expected text"),
    }
}

#[cfg(feature = "svg-text")]
#[test]
fn test_svg_text_defaults_and_rejections() {
    let doc = SvgDocument::parse(r#"<svg><text>Hello</text></svg>"#).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Text(t) => {
            assert_eq!((t.x, t.y, t.font_size), (0.0, 0.0, 16.0));
            assert_eq!(t.content, "Hello");
        }
        _ => panic!("expected text"),
    }
    let doc = SvgDocument::parse(r#"<svg><text font-size="0">Hi</text></svg>"#).unwrap();
    assert_eq!(doc.elements.len(), 1, "zero size inherits the 16px default");
    match &doc.elements[0] {
        SvgElement::Text(t) => {
            assert_eq!(t.font_size, 16.0);
            assert_eq!(t.content, "Hi");
        }
        _ => panic!("expected text"),
    }
    let doc = SvgDocument::parse(r#"<svg><text>Hi<tspan>there</tspan>!</text></svg>"#).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Text(t) => assert_eq!(t.content, "Hithere!"),
        _ => panic!("expected text"),
    }
}

#[cfg(feature = "svg-text")]
#[test]
fn test_svg_text_font_size_units_and_nested_tspan() {
    // B6#10: em/% are relative to the parent run, absolute units convert.
    for (size, expected) in [
        ("2em", 32.0),
        ("150%", 24.0),
        ("12pt", 16.0),
        ("2rem", 32.0),
        ("1vw", 16.0),
        ("-5", 16.0),
        ("0", 16.0),
    ] {
        let svg = format!(r#"<svg><text font-size="{size}">A</text></svg>"#);
        let doc = SvgDocument::parse(&svg).unwrap();
        match doc.elements.as_slice() {
            [SvgElement::Text(t)] => {
                assert_eq!(t.font_size, expected, "font-size={size}");
                assert_eq!(t.content, "A");
            }
            other => panic!("expected one text for font-size={size}, got {other:?}"),
        }
    }
    let doc = SvgDocument::parse(
        r#"<svg><text font-size="20">A<tspan font-size="2em" x="5">B<tspan font-size="150%" x="8">C</tspan></tspan></text></svg>"#,
    )
    .unwrap();
    let runs: Vec<(f32, f32, f32, &str)> = doc
        .elements
        .iter()
        .map(|el| match el {
            SvgElement::Text(t) => (t.x, t.y, t.font_size, t.content.as_str()),
            other => panic!("expected text, got {other:?}"),
        })
        .collect();
    assert_eq!(
        runs,
        vec![
            (0.0, 0.0, 20.0, "A"),
            (5.0, 0.0, 40.0, "B"),
            (8.0, 0.0, 60.0, "C"),
        ]
    );
    // A tspan without font-size inherits its parent's computed size.
    let doc =
        SvgDocument::parse(r#"<svg><text font-size="20">A<tspan x="5">B</tspan></text></svg>"#)
            .unwrap();
    match doc.elements.as_slice() {
        [SvgElement::Text(a), SvgElement::Text(b)] => {
            assert_eq!((a.font_size, a.content.as_str()), (20.0, "A"));
            assert_eq!((b.font_size, b.content.as_str()), (20.0, "B"));
        }
        other => panic!("expected two texts, got {other:?}"),
    }
}

#[cfg(feature = "svg-text")]
#[test]
fn test_svg_text_truncates_overlong() {
    // F-222 (eval D-16): an over-limit text run truncates; the
    // document survives (was a whole-parse failure under F-100).
    let long = "x".repeat(MAX_SVG_TEXT_LEN + 100);
    let svg = format!("<svg><text>{long}</text></svg>");
    let doc = SvgDocument::parse(&svg).expect("over-limit text truncates, doc survives");
    match &doc.elements[0] {
        SvgElement::Text(t) => {
            assert_eq!(t.content.chars().count(), MAX_SVG_TEXT_LEN);
        }
        other => panic!("expected text element, got {other:?}"),
    }
}

#[test]
fn test_inherited_group_alpha() {
    let nested = if cfg!(feature = "svg-group-opacity") {
        0.25
    } else {
        0.5
    };
    assert_eq!(SvgDocument::inherited_group_alpha(0.5, Some(0.5)), nested);
    assert_eq!(SvgDocument::inherited_group_alpha(0.5, None), 0.5);
}

#[test]
fn test_svg_rejects_infinity_group_opacity() {
    let svg = r#"<svg><g opacity="1e999"><rect x="0" y="0" width="10" height="10" fill="red"/></g></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Group(g) => {
            assert_eq!(g.opacity, None, "non-finite group opacity must be rejected");
            assert_eq!(g.children.len(), 1);
        }
        _ => panic!("expected group"),
    }
}

#[test]
fn test_svg_document_new() {
    let doc = SvgDocument::new();
    assert!(doc.elements.is_empty());
    assert_eq!(doc.width, None);
    assert_eq!(doc.height, None);
    assert_eq!(doc.view_box, None);
}

#[test]
fn test_svg_rejects_oversized_input() {
    let big = format!("<svg>{}</svg>", " ".repeat(MAX_SVG_BYTES));
    let err = SvgDocument::parse(&big).unwrap_err();
    assert!(matches!(err, SvgError::InvalidFormat(_)));
}

#[test]
fn test_svg_rejects_infinity_geometry() {
    // S-nan: `1e999` parses to +inf; shape must be dropped, never drawn
    // with a non-finite bounding box.
    let svg = r#"<svg><rect x="0" y="0" width="1e999" height="50" fill="red"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert!(
        doc.elements.is_empty(),
        "non-finite width must reject the rect"
    );
    // Path data with an overflowing exponential also yields no shape.
    let svg_path = r#"<svg><path d="M 0 0 L 1e999 1e999" fill="red"/></svg>"#;
    let doc2 = SvgDocument::parse(svg_path).unwrap();
    assert!(
        doc2.elements.is_empty(),
        "non-finite path coord must reject the path"
    );
    // Valid geometry after a rejected one still parses normally.
    let mixed =
        r#"<svg><circle cx="1e999" cy="0" r="5"/><rect x="0" y="0" width="10" height="10"/></svg>"#;
    let doc3 = SvgDocument::parse(mixed).unwrap();
    assert_eq!(
        doc3.elements.len(),
        1,
        "valid elements after rejected ones must survive"
    );
}

#[test]
fn test_svg_group_nesting_depth_bounded() {
    // F-222 (eval D-16): MAX_GROUP_DEPTH+16 nested <g> groups flatten
    // into their parents instead of failing the document; the rect
    // inside survives exactly once.
    let mut src = String::from("<svg>");
    for _ in 0..(MAX_GROUP_DEPTH + 16) {
        src.push_str("<g>");
    }
    src.push_str("<rect width=\"1\" height=\"1\"/>");
    for _ in 0..(MAX_GROUP_DEPTH + 16) {
        src.push_str("</g>");
    }
    src.push_str("</svg>");
    let doc = SvgDocument::parse(&src).expect("over-deep nesting flattens, doc survives");
    fn count_shapes(els: &[SvgElement]) -> usize {
        els.iter()
            .map(|e| match e {
                SvgElement::Shape(_) => 1,
                SvgElement::Group(g) => count_shapes(&g.children),
                _ => 0,
            })
            .sum()
    }
    assert_eq!(
        count_shapes(&doc.elements),
        1,
        "the rect survives flattening"
    );
}

#[test]
fn test_svg_element_count_bounded() {
    // A document with more shapes than the element cap must stop at the
    // cap. Call parse_elements directly: SvgDocument::parse applies the
    // byte cap first (MAX_SVG_BYTES < cap*bytes-per-rect), so the element
    // cap only triggers via this path.
    let mut src = String::from("<svg>");
    for _ in 0..(MAX_SVG_ELEMENTS + 50) {
        src.push_str("<rect x=\"0\" y=\"0\" width=\"1\" height=\"1\"/>");
    }
    src.push_str("</svg>");
    let mut elements = Vec::new();
    let mut count = 0usize;
    let mut use_budget = usize::MAX;
    let defs = HashMap::new();
    parse_elements(
        &src,
        &mut elements,
        &defs,
        0,
        &mut count,
        Inherited::root(),
        &HashMap::new(),
        &mut Vec::new(),
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
        &[],
        &HashMap::new(),
        &mut use_budget,
    )
    .expect("F-222: crossing the cap skips excess elements, parse succeeds");
    // F-222 (eval D-16): elements past the cap are skipped (warned
    // once), not a whole-parse failure.
    assert_eq!(elements.len(), MAX_SVG_ELEMENTS);
    assert_eq!(count, MAX_SVG_ELEMENTS + 50, "all elements are counted");
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_gradient_count_limit_errors() {
    // F-222 (eval D-16): excess gradients are skipped; parse survives.
    let mut src = String::from("<svg><defs>");
    for i in 0..(super::gradient::MAX_SVG_GRADIENTS + 1) {
        src.push_str(&format!(
            "<linearGradient id=\"g{i}\"><stop offset=\"0\" stop-color=\"#000\"/><stop offset=\"1\" stop-color=\"#fff\"/></linearGradient>"
        ));
    }
    src.push_str("</defs><rect width=\"1\" height=\"1\"/></svg>");
    let doc = SvgDocument::parse(&src).expect("cap exceeded: excess skipped, doc survives");
    assert_eq!(doc.elements.len(), 1, "the rect after the defs survives");
}

#[test]
fn test_svg_path_command_limit_errors() {
    // F-222 (eval D-16): a path over MAX_PATH_COMMANDS truncates at
    // the cap; the document survives.
    let d = format!("M 0 0{}", " L 1 1".repeat(MAX_PATH_COMMANDS + 1));
    let svg = format!("<svg><path d=\"{d}\"/></svg>");
    let doc = SvgDocument::parse(&svg).expect("over-limit path truncates, doc survives");
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            assert!(
                shape.path.commands.len() <= MAX_PATH_COMMANDS,
                "path truncated at cap, got {}",
                shape.path.commands.len()
            );
            assert!(
                shape.path.commands.len() > MAX_PATH_COMMANDS - 5,
                "prefix kept, got {}",
                shape.path.commands.len()
            );
        }
        other => panic!("expected shape element, got {other:?}"),
    }
}

#[test]
fn test_svg_use_def_limit_errors() {
    // F-222 (eval D-16): excess definitions are skipped; parse survives.
    let mut src = String::from("<svg><defs>");
    for i in 0..(super::parse::MAX_USE_DEFS + 1) {
        src.push_str(&format!("<rect id=\"r{i}\" width=\"1\" height=\"1\"/>"));
    }
    src.push_str("</defs></svg>");
    let doc = SvgDocument::parse(&src).expect("cap exceeded: excess skipped, doc survives");
    assert!(doc.elements.is_empty(), "defs never render directly");
}

#[test]
fn test_svg_group_with_multibyte_content_does_not_panic() {
    // Regression (found by libFuzzer via svg_parse): the group </g>
    // scanner stepped one *byte* at a time across actual text, landing
    // mid-UTF-8 on the multibyte char and panicking on the xml[scan..]
    // slice (nested groups + multiline attrs keep the group scanner
    // active while it crosses the multibyte text).
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
<g fill="#345" transform="translate(
2 0)"><g><rect width="8" height="4"/>يمرة</g></g>
</svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert!(!doc.elements.is_empty());
}

#[test]
fn test_use_clones_defs_shape_with_xy_offset() {
    // F-021: <defs> content does not render directly; <use> clones it
    // under translate(x, y).
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><rect id="r" x="0" y="0" width="10" height="10" fill="#ff0000"/></defs><use href="#r" x="20" y="30"/></svg>"##,
    )
    .unwrap();
    assert_eq!(doc.elements.len(), 1, "only the use clone renders");
    match &doc.elements[0] {
        SvgElement::Group(g) => {
            assert_eq!(
                g.transform,
                Some(SvgTransform::translate(20.0, 30.0)),
                "use placement is translate(x, y)"
            );
            assert_eq!(g.children.len(), 1);
            assert!(matches!(g.children[0], SvgElement::Shape(_)));
        }
        other => panic!("expected the use group, got {other:?}"),
    }
}

#[test]
fn test_defs_content_alone_renders_nothing() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><rect x="0" y="0" width="10" height="10"/></defs></svg>"##,
    )
    .unwrap();
    assert!(doc.elements.is_empty(), "defs shapes must not paint");
}

#[test]
fn test_use_symbol_viewbox_fits_use_size() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10"/></symbol></defs><use href="#s" width="20" height="20"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[0] else {
        panic!("expected the use group");
    };
    let tf = g.transform.expect("symbol fit transform");
    // Meet fit of a 10x10 viewBox into 20x20: uniform scale 2.
    assert_eq!(tf.apply(5.0, 5.0), (10.0, 10.0));
    assert_eq!(g.children.len(), 1);
}

#[test]
fn test_use_cycle_is_cut() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><g id="a"><use href="#a"/></g></defs><use href="#a"/></svg>"##,
    )
    .unwrap();
    assert_eq!(doc.elements.len(), 1, "the outer use expands once");
    let SvgElement::Group(outer) = &doc.elements[0] else {
        panic!("expected the outer use group");
    };
    let SvgElement::Group(inner) = &outer.children[0] else {
        panic!("expected the cloned group");
    };
    assert!(
        inner.children.is_empty(),
        "the cyclic inner use must be cut, got {:?}",
        inner.children
    );
}

#[test]
fn test_use_nested_through_group_and_xlink() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 200 100" xmlns:xlink="http://www.w3.org/1999/xlink"><defs><rect id="r" width="5" height="5"/><g id="pair"><use href="#r"/><use xlink:href="#r" x="10"/></g></defs><use href="#pair" x="100"/></svg>"##,
    )
    .unwrap();
    assert_eq!(doc.elements.len(), 1);
    let SvgElement::Group(outer) = &doc.elements[0] else {
        panic!("expected the outer use group");
    };
    assert_eq!(outer.transform, Some(SvgTransform::translate(100.0, 0.0)));
    let SvgElement::Group(pair) = &outer.children[0] else {
        panic!("expected the cloned pair group");
    };
    assert_eq!(pair.children.len(), 2, "both nested uses expand");
}

#[test]
fn test_use_missing_and_external_href_render_nothing() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><use href="#nope"/><use href="other.svg#x"/></svg>"##,
    )
    .unwrap();
    assert!(doc.elements.is_empty());
}

#[test]
fn test_use_inheritance_reaches_clone() {
    // Presentation attributes on <use> inherit into the shadow tree when
    // the referenced element does not set them itself.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><rect id="r" width="10" height="10"/></defs><use href="#r" fill="#00ff00"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[0] else {
        panic!("expected the use group");
    };
    let SvgElement::Shape(shape) = &g.children[0] else {
        panic!("expected the cloned rect");
    };
    let fill = shape.fill.expect("inherited fill");
    assert!(
        fill.g > 0.9 && fill.r < 0.1,
        "clone must inherit the use fill, got {fill:?}"
    );
}

#[test]
fn test_clip_path_resolves_on_shape() {
    // F-022: clip-path="url(#c)" resolves to the clipPath's union path.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><clipPath id="c"><rect x="0" y="0" width="30" height="100"/></clipPath></defs><rect x="0" y="0" width="100" height="100" fill="#ff0000" clip-path="url(#c)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("expected the rect shape");
    };
    let clip = shape.clip.as_ref().expect("resolved clip");
    assert!(!clip.object_bounding_box);
    let bb = clip.path.bounding_box().expect("clip geometry");
    assert_eq!((bb.x, bb.y, bb.width, bb.height), (0.0, 0.0, 30.0, 100.0));
}

#[test]
fn test_clip_path_object_bounding_box_flag() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><clipPath id="c" clipPathUnits="objectBoundingBox"><rect x="0" y="0" width="0.5" height="1"/></clipPath></defs><g clip-path="url(#c)"><rect x="0" y="0" width="10" height="10"/></g></svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[0] else {
        panic!("expected the group");
    };
    let clip = g.clip.as_ref().expect("resolved group clip");
    assert!(clip.object_bounding_box);
}

#[test]
fn test_clip_path_unknown_id_is_none() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><rect x="0" y="0" width="10" height="10" clip-path="url(#nope)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("expected the rect shape");
    };
    assert!(shape.clip.is_none());
}

#[test]
fn test_image_data_uri_parsed_encoded() {
    // F-023: base64 data URI decodes to container bytes at parse time.
    // 1x1 transparent PNG.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><image href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII=" x="10" y="20" width="30" height="40"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Image(img) = &doc.elements[0] else {
        panic!("expected the image element");
    };
    assert_eq!(
        (img.rect.x, img.rect.y, img.rect.width, img.rect.height),
        (10.0, 20.0, 30.0, 40.0)
    );
    match &img.source {
        SvgImageSource::Encoded { mime, bytes } => {
            assert_eq!(mime, "image/png");
            assert!(
                bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "base64 must decode to the PNG magic, got {:?}",
                &bytes[..bytes.len().min(8)]
            );
        }
        other => panic!("expected encoded source, got {other:?}"),
    }
}

#[test]
fn test_image_non_data_and_bad_base64_skipped() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><image href="https://example.com/x.png" width="10" height="10"/><image href="data:image/png;base64,!!!" width="10" height="10"/><image href="data:image/png,raw" width="10" height="10"/></svg>"##,
    )
    .unwrap();
    assert!(
        doc.elements.is_empty(),
        "external, malformed-base64 and non-base64 images paint nothing"
    );
}

#[test]
fn test_resolve_images_replaces_encoded_only_on_success() {
    let mut doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><image href="data:image/png;base64,AAAA" width="10" height="10"/><g><image href="data:image/png;base64,AAAA" width="10" height="10"/></g></svg>"##,
    )
    .unwrap();
    let handle = crate::resources::handle::ImageHandle::new(77);
    doc.resolve_images(|mime, bytes| {
        assert_eq!(mime, "image/png");
        assert_eq!(bytes.len(), 3);
        Some(handle)
    });
    let SvgElement::Image(top) = &doc.elements[0] else {
        panic!("expected top image");
    };
    assert_eq!(top.source, SvgImageSource::Decoded(handle));
    let SvgElement::Group(g) = &doc.elements[1] else {
        panic!("expected group");
    };
    let SvgElement::Image(nested) = &g.children[0] else {
        panic!("expected nested image");
    };
    assert_eq!(nested.source, SvgImageSource::Decoded(handle));

    // A failing decoder leaves the source encoded.
    let mut doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><image href="data:image/png;base64,AAAA" width="10" height="10"/></svg>"##,
    )
    .unwrap();
    doc.resolve_images(|_, _| None);
    let SvgElement::Image(img) = &doc.elements[0] else {
        panic!("expected image");
    };
    assert!(matches!(img.source, SvgImageSource::Encoded { .. }));
}

#[test]
fn test_marker_end_aligns_ref_point_on_vertex() {
    // F-024: marker-end instance maps its ref point onto the path end
    // vertex, rotated along the incoming direction (+x here).
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><marker id="m" markerWidth="10" markerHeight="10" refX="5" refY="5" orient="auto"><rect x="0" y="0" width="10" height="10" fill="#ff0000"/></marker></defs><path d="M10 50 L90 50" stroke="#000000" fill="none" marker-end="url(#m)"/></svg>"##,
    )
    .unwrap();
    assert_eq!(doc.elements.len(), 2, "shape + one marker instance");
    let SvgElement::Group(g) = &doc.elements[1] else {
        panic!("expected the marker group");
    };
    let tf = g.transform.expect("instance transform");
    assert_eq!(
        tf.apply(5.0, 5.0),
        (90.0, 50.0),
        "ref point lands on the end vertex"
    );
    assert_eq!(g.children.len(), 1);
}

#[test]
fn test_marker_start_mid_end_on_polyline() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><marker id="m" markerWidth="4" markerHeight="4" refX="2" refY="2"><circle cx="2" cy="2" r="2"/></marker></defs><polyline points="0,0 50,0 50,50" fill="none" stroke="#000" marker-start="url(#m)" marker-mid="url(#m)" marker-end="url(#m)"/></svg>"##,
    )
    .unwrap();
    // shape + start + mid + end
    assert_eq!(doc.elements.len(), 4);
    let tf = |i: usize| match &doc.elements[i] {
        SvgElement::Group(g) => g.transform.expect("instance transform"),
        other => panic!("expected marker group at {i}, got {other:?}"),
    };
    assert_eq!(tf(1).apply(2.0, 2.0), (0.0, 0.0), "start at first point");
    assert_eq!(tf(2).apply(2.0, 2.0), (50.0, 0.0), "mid at the corner");
    assert_eq!(tf(3).apply(2.0, 2.0), (50.0, 50.0), "end at last point");
}

#[test]
fn test_marker_auto_start_reverse_flips_start() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><marker id="m" markerWidth="10" markerHeight="10" refX="0" refY="0" orient="auto-start-reverse"><rect x="0" y="-5" width="10" height="10"/></marker></defs><path d="M50 50 L90 50" stroke="#000" fill="none" marker-start="url(#m)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[1] else {
        panic!("expected the marker group");
    };
    let tf = g.transform.expect("instance transform");
    // Content point (10, 0) (the marker tip) must point BACK along -x
    // from the start vertex (50, 50) -> lands at x=40 (reversed), where
    // plain auto would land at x=60.
    assert_eq!(tf.apply(10.0, 0.0), (40.0, 50.0));
}

#[test]
fn test_marker_stroke_width_units_scale_viewport() {
    // markerUnits defaults to strokeWidth: markerWidth 3 at stroke-width
    // 4 => a 12-unit viewport; content x=3 lands 12 units past the ref.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 200 100"><defs><marker id="m" markerWidth="3" markerHeight="3" refX="0" refY="0" orient="0"><rect x="0" y="0" width="3" height="3"/></marker></defs><path d="M10 50 L90 50" stroke="#000" stroke-width="4" fill="none" marker-end="url(#m)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[1] else {
        panic!("expected the marker group");
    };
    let tf = g.transform.expect("instance transform");
    assert_eq!(
        tf.apply(3.0, 0.0),
        (102.0, 50.0),
        "strokeWidth units scale the viewport by the stroke width"
    );

    // userSpaceOnUse: no stroke scaling.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 200 100"><defs><marker id="m" markerWidth="3" markerHeight="3" refX="0" refY="0" orient="0" markerUnits="userSpaceOnUse"><rect x="0" y="0" width="3" height="3"/></marker></defs><path d="M10 50 L90 50" stroke="#000" stroke-width="4" fill="none" marker-end="url(#m)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Group(g) = &doc.elements[1] else {
        panic!("expected the marker group");
    };
    let tf = g.transform.expect("instance transform");
    assert_eq!(tf.apply(3.0, 0.0), (93.0, 50.0));
}

#[test]
fn test_marker_definition_alone_renders_nothing() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><marker id="m"><rect width="10" height="10"/></marker></defs><rect x="0" y="0" width="10" height="10"/></svg>"##,
    )
    .unwrap();
    assert_eq!(doc.elements.len(), 1, "only the plain rect renders");
    assert!(matches!(doc.elements[0], SvgElement::Shape(_)));
}

#[test]
fn test_pattern_fill_resolves_on_shape() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><pattern id="p" width="20" height="20"><rect width="10" height="10" fill="#ff0000"/></pattern></defs><rect x="0" y="0" width="60" height="40" fill="url(#p)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("expected the rect shape");
    };
    let pat = shape.fill_pattern.as_ref().expect("resolved pattern fill");
    assert_eq!((pat.width, pat.height), (20.0, 20.0));
    // B6#7: patternUnits defaults to objectBoundingBox per spec.
    assert!(pat.object_bounding_box && !pat.content_object_bounding_box);
    assert_eq!(pat.elements.len(), 1);
    assert!(shape.fill.is_none(), "pattern replaces the solid fill");
    assert!(shape.fill_gradient.is_none());
}

#[test]
fn test_pattern_obb_flags_parse() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><pattern id="p" width="0.25" height="0.5" patternUnits="objectBoundingBox" patternContentUnits="objectBoundingBox"><rect width="0.1" height="0.1"/></pattern></defs><rect x="0" y="0" width="60" height="40" fill="url(#p)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("expected the rect shape");
    };
    let pat = shape.fill_pattern.as_ref().expect("resolved pattern fill");
    assert!(pat.object_bounding_box && pat.content_object_bounding_box);
    assert_eq!((pat.width, pat.height), (0.25, 0.5));
}

#[cfg(feature = "svg-text")]
#[test]
fn test_text_tspan_absolute_lines() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><text x="10" y="15" fill="#ff0000"><tspan x="10" y="15">one</tspan><tspan x="10" y="35">two</tspan></text></svg>"##,
    )
    .unwrap();
    assert_eq!(doc.elements.len(), 2, "one run per absolute tspan");
    let runs: Vec<&SvgText> = doc
        .elements
        .iter()
        .map(|e| match e {
            SvgElement::Text(t) => t,
            other => panic!("expected text run, got {other:?}"),
        })
        .collect();
    assert_eq!(
        (runs[0].x, runs[0].y, runs[0].content.as_str()),
        (10.0, 15.0, "one")
    );
    assert_eq!(
        (runs[1].x, runs[1].y, runs[1].content.as_str()),
        (10.0, 35.0, "two")
    );
}

#[cfg(feature = "svg-text")]
#[test]
fn test_text_tspan_dy_and_fill_override() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><text x="10" y="15" fill="#ff0000">base<tspan dy="20" fill="#00ff00">shifted</tspan></text></svg>"##,
    )
    .unwrap();
    assert_eq!(doc.elements.len(), 2);
    let runs: Vec<&SvgText> = doc
        .elements
        .iter()
        .map(|e| match e {
            SvgElement::Text(t) => t,
            other => panic!("expected text run, got {other:?}"),
        })
        .collect();
    assert_eq!(runs[0].content, "base");
    assert_eq!((runs[1].y, runs[1].content.as_str()), (35.0, "shifted"));
    let fill2 = runs[1].fill.expect("tspan fill");
    assert!(
        fill2.g > 0.9 && fill2.r < 0.1,
        "tspan fill overrides: {fill2:?}"
    );
    let fill1 = runs[0].fill.expect("base fill");
    assert!(fill1.r > 0.9 && fill1.g < 0.1, "base fill kept: {fill1:?}");
}

#[cfg(feature = "svg-text")]
#[test]
fn test_text_tspan_dx_flows_into_run() {
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><text x="10" y="15">ab<tspan dx="5">cd</tspan>ef</text></svg>"##,
    )
    .unwrap();
    assert_eq!(doc.elements.len(), 1, "dx-only tspans stay in the run");
    let SvgElement::Text(t) = &doc.elements[0] else {
        panic!("expected text run");
    };
    assert_eq!(t.content, "abcdef");
}

#[test]
fn test_filter_color_matrix_inverts_fill() {
    // F-027: lone feColorMatrix inverts the shape fill at parse time.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="inv"><feColorMatrix type="matrix" values="-1 0 0 0 1, 0 -1 0 0 1, 0 0 -1 0 1, 0 0 0 1 0"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#inv)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("expected the rect shape");
    };
    let fill = shape.fill.expect("fill");
    assert!(
        fill.r < 0.05 && fill.g > 0.95 && fill.b > 0.95 && fill.a > 0.95,
        "red inverted must be cyan, got {fill:?}"
    );
}

#[test]
fn test_filter_color_matrix_transforms_gradient_stops() {
    #[cfg(feature = "svg-gradient")]
    {
        let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="inv"><feColorMatrix type="matrix" values="-1 0 0 0 1, 0 -1 0 0 1, 0 0 -1 0 1, 0 0 0 1 0"/></filter><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#ffffff"/></linearGradient></defs><rect x="0" y="0" width="10" height="10" fill="url(#g)" filter="url(#inv)"/></svg>"##,
    )
    .unwrap();
        let SvgElement::Shape(shape) = &doc.elements[0] else {
            panic!("expected the rect shape");
        };
        let grad = shape.fill_gradient.as_ref().expect("gradient fill");
        let stops = grad.stops();
        assert!(
            stops[0].color.r < 0.05 && stops[0].color.g > 0.95,
            "red stop inverted"
        );
        assert!(
            stops[1].color.r < 0.05 && stops[1].color.g < 0.05,
            "white stop inverted to black"
        );
    }
}

#[test]
fn test_filter_with_other_primitives_ignored() {
    // F-058: the invert+blur chain now resolves (baked invert +
    // blur field); a lone blur leaves the fill red (blur is a
    // layer effect, not a paint change).
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="blur"><feGaussianBlur stdDeviation="3"/></filter><filter id="chain"><feColorMatrix type="matrix" values="-1 0 0 0 1, 0 -1 0 0 1, 0 0 -1 0 1, 0 0 0 1 0"/><feGaussianBlur stdDeviation="3"/></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#blur)"/><rect x="20" y="0" width="10" height="10" fill="#ff0000" filter="url(#chain)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(blur_shape) = &doc.elements[0] else {
        panic!("shape a")
    };
    let fill = blur_shape.fill.expect("fill");
    assert!(
        fill.r > 0.95 && fill.g < 0.05,
        "blur alone leaves fill red: {fill:?}"
    );
    assert_eq!(blur_shape.blur, Some(3.0));
    let SvgElement::Shape(chain_shape) = &doc.elements[1] else {
        panic!("shape b")
    };
    let fill = chain_shape.fill.expect("fill");
    assert!(
        fill.r < 0.05 && fill.g > 0.95 && fill.b > 0.95,
        "chained invert must bake cyan: {fill:?}"
    );
    assert_eq!(chain_shape.blur, Some(3.0), "chained blur rides the layer");
}

#[test]
fn test_filter_component_transfer_linear_inverts() {
    // F-040: lone feComponentTransfer with linear funcs inverts channels.
    let doc = SvgDocument::parse(
        r##"<svg viewBox="0 0 100 100"><defs><filter id="inv"><feComponentTransfer><feFuncR type="linear" slope="-1" intercept="1"/><feFuncG type="linear" slope="-1" intercept="1"/><feFuncB type="linear" slope="-1" intercept="1"/></feComponentTransfer></filter></defs><rect x="0" y="0" width="10" height="10" fill="#ff0000" filter="url(#inv)"/></svg>"##,
    )
    .unwrap();
    let SvgElement::Shape(shape) = &doc.elements[0] else {
        panic!("expected the rect shape");
    };
    let fill = shape.fill.expect("fill");
    assert!(
        fill.r < 0.05 && fill.g > 0.95 && fill.b > 0.95 && fill.a > 0.95,
        "red linear-inverted must be cyan, got {fill:?}"
    );
}

// WP-19: remaining tests split into submodules (pure move).
mod part1;
