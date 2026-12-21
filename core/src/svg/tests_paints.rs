//! Paint/inheritance acceptance tests (facade leaf of `svg`).
//!
//! Moved verbatim: color parsing, currentColor, caps/joins, inheritance,
//! gradients. Helpers read the facade's private shape fields (child access).

use super::paints::{parse_color, parse_length};
#[cfg(feature = "svg-text")]
use super::paints::{parse_font_size, sanitize_font_size};
use super::*;

fn shape_fill(doc: &SvgDocument, i: usize) -> Option<Color> {
    match &doc.elements[i] {
        SvgElement::Shape(s) => s.fill,
        _ => panic!("expected shape at {i}"),
    }
}

#[test]
fn test_currentcolor_root_inheritance() {
    let svg = r##"<svg color="#ff0000"><rect x="0" y="0" width="10" height="10" fill="currentColor"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(shape_fill(&doc, 0), Some(Color::rgba(1.0, 0.0, 0.0, 1.0)));
}

#[test]
fn test_currentcolor_group_override_and_default() {
    let svg = concat!(
        r##"<svg><g color="#00ff00"><rect x="0" y="0" width="1" height="1" fill="currentColor"/></g>"##,
        r##"<rect x="0" y="0" width="1" height="1" fill="currentColor"/></svg>"##,
    );
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 2);
    let green = match &doc.elements[0] {
        SvgElement::Group(g) => match &g.children[0] {
            SvgElement::Shape(s) => s.fill,
            _ => panic!("expected shape in group"),
        },
        _ => panic!("expected group"),
    };
    assert_eq!(green, Some(Color::rgba(0.0, 1.0, 0.0, 1.0)));
    // No color anywhere: initial value is opaque black.
    assert_eq!(shape_fill(&doc, 1), Some(Color::rgba(0.0, 0.0, 0.0, 1.0)));
}

#[test]
fn test_currentcolor_stroke_and_case() {
    let svg = r##"<svg color="#0000ff"><rect x="0" y="0" width="1" height="1" fill="none" stroke="CURRENTCOLOR"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    match &doc.elements[0] {
        SvgElement::Shape(s) => {
            assert_eq!(s.stroke, Some(Color::rgba(0.0, 0.0, 1.0, 1.0)));
        }
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_currentcolor_element_own_color_wins() {
    let svg = r##"<svg color="#ff0000"><rect x="0" y="0" width="1" height="1" color="#00ff00" fill="currentColor"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(shape_fill(&doc, 0), Some(Color::rgba(0.0, 1.0, 0.0, 1.0)));
}

fn shape_stroke(doc: &SvgDocument, i: usize) -> (SvgLineCap, SvgLineJoin) {
    match &doc.elements[i] {
        SvgElement::Shape(s) => (s.line_cap, s.line_join),
        _ => panic!("expected shape at {i}"),
    }
}

#[test]
fn test_linecap_linejoin_parsed() {
    let svg = r##"<svg><path d="M 0 0 L 10 0" fill="none" stroke="#000" stroke-linecap="round" stroke-linejoin="bevel"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(
        shape_stroke(&doc, 0),
        (SvgLineCap::Round, SvgLineJoin::Bevel)
    );
}

fn shape_miter_limit(doc: &SvgDocument, i: usize) -> f32 {
    match &doc.elements[i] {
        SvgElement::Shape(s) => s.miter_limit,
        _ => panic!("expected shape at {i}"),
    }
}

#[test]
fn test_stroke_miterlimit_parsed_inherited_and_validated() {
    let svg = concat!(
        r##"<svg><g stroke-miterlimit="10">"##,
        r##"<path d="M 0 0 L 10 0" fill="none" stroke="#000"/></g>"##,
        // Below 1 is invalid per SVG and inherits the default (4).
        r##"<path d="M 0 0 L 10 0" fill="none" stroke="#000" stroke-miterlimit="0.5"/>"##,
        r##"<path d="M 0 0 L 10 0" fill="none" stroke="#000" stroke-miterlimit="7"/></svg>"##,
    );
    let doc = SvgDocument::parse(svg).unwrap();
    let group = match &doc.elements[0] {
        SvgElement::Group(g) => match &g.children[0] {
            SvgElement::Shape(s) => s.miter_limit,
            _ => panic!("expected shape in group"),
        },
        _ => panic!("expected group"),
    };
    assert_eq!(group, 10.0);
    assert_eq!(shape_miter_limit(&doc, 1), 4.0);
    assert_eq!(shape_miter_limit(&doc, 2), 7.0);
}

fn shape_dash(doc: &SvgDocument, i: usize) -> Option<(Vec<f32>, f32)> {
    match &doc.elements[i] {
        SvgElement::Shape(s) => s.dash.as_ref().map(|d| (d.segments().to_vec(), d.offset())),
        _ => panic!("expected shape at {i}"),
    }
}

#[test]
fn test_stroke_dasharray_and_offset_parsed() {
    let svg = r##"<svg><path d="M 0 0 L 10 0" fill="none" stroke="#000"
        stroke-dasharray="4, 2" stroke-dashoffset="1"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(shape_dash(&doc, 0), Some((vec![4.0, 2.0], 1.0)));
}

#[test]
fn test_stroke_dasharray_odd_count_and_units() {
    let svg = r##"<svg><path d="M 0 0 L 10 0" fill="none" stroke="#000"
        stroke-dasharray="3 1px 2"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    // Odd counts repeat once (SVG2); `px` units are plain user units here.
    assert_eq!(
        shape_dash(&doc, 0),
        Some((vec![3.0, 1.0, 2.0, 3.0, 1.0, 2.0], 0.0))
    );
}

#[test]
fn test_stroke_dasharray_inherits_and_none_resets() {
    let svg = concat!(
        r##"<svg><g stroke-dasharray="5 5" stroke-dashoffset="2">"##,
        r##"<rect x="0" y="0" width="1" height="1" fill="none" stroke="#000"/>"##,
        r##"<rect x="0" y="0" width="1" height="1" fill="none" stroke="#000" stroke-dasharray="none"/>"##,
        r##"</g></svg>"##,
    );
    let doc = SvgDocument::parse(svg).unwrap();
    let SvgElement::Group(group) = &doc.elements[0] else {
        panic!("expected group");
    };
    let inherited = match &group.children[0] {
        SvgElement::Shape(s) => s.dash.as_ref().expect("group dash inherits"),
        _ => panic!("expected shape"),
    };
    assert_eq!(inherited.segments(), &[5.0, 5.0]);
    assert_eq!(inherited.offset(), 2.0);
    let reset = match &group.children[1] {
        SvgElement::Shape(s) => &s.dash,
        _ => panic!("expected shape"),
    };
    assert!(reset.is_none(), "explicit `none` resets to solid");
}

#[test]
fn test_stroke_dasharray_invalid_inherits_and_percent_resolves() {
    // F-132 (spec): percentages resolve against the normalized
    // viewBox diagonal; F-149: this test previously expected the
    // pre-F-132 rejection behavior and failed on the clean tree.
    // viewBox 100x100 -> diagonal 100 -> 10% = 10 (odd count
    // duplicated by DashPattern to [10, 10]).
    let svg = concat!(
        r##"<svg viewBox="0 0 100 100"><g stroke-dasharray="4 2">"##,
        r##"<rect x="0" y="0" width="1" height="1" fill="none" stroke="#000" stroke-dasharray="2 -1"/>"##,
        r##"<rect x="0" y="0" width="1" height="1" fill="none" stroke="#000" stroke-dasharray="10%"/>"##,
        r##"</g></svg>"##,
    );
    let doc = SvgDocument::parse(svg).unwrap();
    let SvgElement::Group(group) = &doc.elements[0] else {
        panic!("expected group");
    };
    let mut children = group.children.iter();
    let SvgElement::Shape(first) = children.next().expect("first rect") else {
        panic!("expected shape");
    };
    assert_eq!(
        first.dash.as_ref().expect("invalid inherits").segments(),
        &[4.0, 2.0],
        "negative segment rejects the declaration; parent dash inherits"
    );
    let SvgElement::Shape(second) = children.next().expect("second rect") else {
        panic!("expected shape");
    };
    assert_eq!(
        second.dash.as_ref().expect("percent resolves").segments(),
        &[10.0, 10.0],
        "10% of diagonal 100 = 10, odd count duplicated"
    );
}

#[test]
fn test_linecap_linejoin_defaults_and_invalid() {
    let svg = r##"<svg><path d="M 0 0 L 10 0" fill="none" stroke="#000"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(
        shape_stroke(&doc, 0),
        (SvgLineCap::Butt, SvgLineJoin::Miter)
    );
    let svg = r##"<svg><path d="M 0 0 L 10 0" fill="none" stroke="#000" stroke-linecap="ROUND" stroke-linejoin="squiggle"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(
        shape_stroke(&doc, 0),
        (SvgLineCap::Round, SvgLineJoin::Miter)
    );
}

fn shape_full(doc: &SvgDocument, i: usize) -> (Option<Color>, Option<Color>, f32, f32) {
    match &doc.elements[i] {
        SvgElement::Shape(s) => (s.fill, s.stroke, s.fill_opacity, s.stroke_width),
        _ => panic!("expected shape at {i}"),
    }
}

/// رد 1 repro: root paint flows to bare paths (the icon case).
#[test]
fn test_inherit_fill_none_stroke_width_from_root() {
    let svg = r##"<svg viewBox="0 0 24 24" fill="none" stroke="#3B82F5" stroke-width="1.5"><path d="M6 8h6M6 16h6"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    let (fill, stroke, _, width) = shape_full(&doc, 0);
    assert_eq!(fill, None, "root none must stay none (no black fill)");
    assert_eq!(
        stroke,
        Some(Color::rgba(
            0x3B as f32 / 255.0,
            0x82 as f32 / 255.0,
            0xF5 as f32 / 255.0,
            1.0
        )),
        "root stroke must reach the bare path"
    );
    assert_eq!(width, 1.5, "root stroke-width must reach the bare path");
}

/// F-219 (eval D-19): percentage stroke-width resolves against the
/// normalized viewBox diagonal; negative/non-finite reject to inherit.
#[test]
fn test_stroke_width_percent_of_normalized_diagonal() {
    // viewBox 30x40: normalized diagonal = sqrt((30^2 + 40^2) / 2) = sqrt1250 ~ 35.355.
    let svg = r##"<svg viewBox="0 0 30 40"><rect x="0" y="0" width="5" height="5" fill="none" stroke="#000" stroke-width="10%"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    let (_, _, _, width) = shape_full(&doc, 0);
    assert!((width - 3.5355).abs() < 0.001, "10% of √1250, got {width}");

    // Negative rejects and inherits the initial 1.0.
    let svg = r##"<svg viewBox="0 0 30 40"><rect x="0" y="0" width="5" height="5" fill="none" stroke="#000" stroke-width="-4"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    let (_, _, _, width) = shape_full(&doc, 0);
    assert_eq!(width, 1.0, "negative stroke-width must inherit");

    // Without a viewBox, percentages resolve against the default
    // 100x100 viewport (base 100, same rule as stroke-dasharray).
    let svg = r##"<svg><rect x="0" y="0" width="5" height="5" fill="none" stroke="#000" stroke-width="10%"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    let (_, _, _, width) = shape_full(&doc, 0);
    assert_eq!(width, 10.0, "10% of the default-viewport diagonal (100)");
}

#[test]
fn test_inherit_fill_color_and_none_is_inheritable() {
    // Root red fill reaches a bare child (black default must NOT win).
    let svg = r##"<svg><g fill="#ff0000"><rect x="0" y="0" width="1" height="1"/></g></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    let red = match &doc.elements[0] {
        SvgElement::Group(g) => match &g.children[0] {
            SvgElement::Shape(s) => s.fill,
            _ => panic!("expected shape in group"),
        },
        _ => panic!("expected group"),
    };
    assert_eq!(red, Some(Color::rgba(1.0, 0.0, 0.0, 1.0)));
    // Root none stays none down the tree (nothing to fill).
    let svg = r##"<svg fill="none"><rect x="0" y="0" width="1" height="1"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(shape_full(&doc, 0).0, None);
    // Own fill still wins over inheritance.
    let svg =
        r##"<svg fill="#ff0000"><rect x="0" y="0" width="1" height="1" fill="#0000ff"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(shape_full(&doc, 0).0, Some(Color::rgba(0.0, 0.0, 1.0, 1.0)));
}

#[test]
fn test_inherit_opacity_and_stroke_width() {
    let svg = r##"<svg fill-opacity="0.5" stroke-width="2.5"><rect x="0" y="0" width="1" height="1" fill="#fff" stroke="#000"/></svg>"##;
    let doc = SvgDocument::parse(svg).unwrap();
    let (_, _, fo, sw) = shape_full(&doc, 0);
    assert_eq!((fo, sw), (0.5, 2.5));
}

#[test]
fn test_svg_color_parsing() {
    assert!(parse_color("red").is_some());
    assert!(parse_color("#ff0000").is_some());
    assert!(parse_color("#f00").is_some());
    assert!(parse_color("rgb(255, 0, 0)").is_some());
    assert!(parse_color("none").is_none());
}

#[test]
fn test_svg_hex_color_8_digit() {
    let c = parse_color("#ff000080").unwrap();
    assert!((c.r - 1.0).abs() < 0.01);
    assert!((c.a - 0.502).abs() < 0.01);
}

#[test]
fn test_svg_color_named_gray() {
    let c = parse_color("gray").unwrap();
    assert!((c.r - 0.5).abs() < 0.01);
    assert!((c.g - 0.5).abs() < 0.01);
    let c2 = parse_color("grey").unwrap();
    assert_eq!(c2, c);
}

#[test]
fn test_svg_color_transparent() {
    let c = parse_color("transparent").unwrap();
    assert_eq!(c.a, 0.0);
}

#[test]
fn test_svg_color_rgba_functional() {
    let c = parse_color("rgba(255, 128, 0, 0.5)").unwrap();
    assert!((c.r - 1.0).abs() < 0.01);
    assert!((c.g - 0.502).abs() < 0.01);
    assert!((c.b - 0.0).abs() < 0.01);
    assert!((c.a - 0.5).abs() < 0.01);
}

#[test]
fn test_svg_color_invalid_hex() {
    assert!(parse_color("#xyz").is_none());
    assert!(parse_color("#12345").is_none()); // 5-digit hex not supported

    // Non-ASCII input must not slice inside a UTF-8 codepoint. Each
    // case's byte length matches one of the hex arms (3/4/6/8).
    assert!(parse_color("#éa").is_none());
    assert!(parse_color("#éab").is_none());
    assert!(parse_color("#éabcd").is_none());
    assert!(parse_color("#éabcdef").is_none());
}

#[test]
fn test_svg_non_ascii_hex_fill_does_not_panic() {
    let svg = r##"<svg viewBox="0 0 10 10"><rect x="0" y="0" width="10" height="10" fill="#éab"/></svg>"##;
    let doc = SvgDocument::parse(svg).expect("malformed color must not fail the document");
    assert_eq!(doc.elements.len(), 1);
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_gradient_linear_forward_ref() {
    let svg = r#"<svg width="100" height="100"><rect x="0" y="0" width="100" height="100" fill="url(#g)"/><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    assert_eq!(doc.elements.len(), 1);
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            assert_eq!(shape.fill, None);
            let g = shape
                .fill_gradient
                .clone()
                .expect("forward ref must resolve");
            match g {
                Gradient::Linear(l) => {
                    assert_eq!(l.stops.len(), 2);
                    assert_eq!((l.start, l.end), ((0.0, 0.0), (1.0, 0.0)));
                }
                _ => panic!("expected linear"),
            }
        }
        _ => panic!("expected shape"),
    }
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_gradient_caps_and_rejections() {
    let many: String = (0..12)
        .map(|i| format!(r#"<stop offset="{}" stop-color="red"/>"#, i as f32 / 11.0))
        .collect();
    let svg = format!(
        r#"<svg><defs><linearGradient id="g">{many}</linearGradient></defs><rect x="0" y="0" width="10" height="10" fill="url(#g)"/></svg>"#
    );
    let doc = SvgDocument::parse(&svg).unwrap();
    match &doc.elements[0] {
        SvgElement::Shape(shape) => match &shape.fill_gradient {
            // F-041: cap raised to 16, so all 12 stops are retained.
            Some(Gradient::Linear(l)) => assert_eq!(l.stops.len(), 12),
            _ => panic!("expected capped linear"),
        },
        _ => panic!("expected shape"),
    }

    let many: String = (0..40)
        .map(|i| format!(r#"<stop offset="{}" stop-color="red"/>"#, i as f32 / 39.0))
        .collect();
    let svg = format!(
        r#"<svg><defs><linearGradient id="g"><stop offset="0" stop-color="blue"/>{many}</linearGradient></defs><rect x="0" y="0" width="10" height="10" fill="url(#g)"/></svg>"#
    );
    let doc = SvgDocument::parse(&svg).unwrap();
    match &doc.elements[0] {
        SvgElement::Shape(shape) => match &shape.fill_gradient {
            // D-11: open stop list; all 41 authored stops survive (the old
            // fixed 32-slot storage resampled/truncated the tail).
            Some(Gradient::Linear(l)) => {
                assert_eq!(l.stops.len(), 41);
                assert_eq!(l.stops[0].color, Color::rgba(0.0, 0.0, 1.0, 1.0));
                assert!((l.stops[40].offset - 1.0).abs() < 1e-6);
            }
            _ => panic!("expected linear gradient with all stops"),
        },
        _ => panic!("expected shape"),
    }

    let doc = SvgDocument::parse(
        r#"<svg><rect x="0" y="0" width="10" height="10" fill="url(#missing)"/></svg>"#,
    )
    .unwrap();
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            assert_eq!(shape.fill, None);
            assert_eq!(shape.fill_gradient, None);
        }
        _ => panic!("expected shape"),
    }

    let doc = SvgDocument::parse(
        r#"<svg><defs><linearGradient id="g" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect x="0" y="0" width="10" height="10" fill="url(#g)"/></svg>"#,
    )
    .unwrap();
    match &doc.elements[0] {
        SvgElement::Shape(shape) => assert_eq!(shape.fill_gradient, None),
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_svg_url_without_gradient_flag_stays_black() {
    let doc = SvgDocument::parse(
        r#"<svg><rect x="0" y="0" width="10" height="10" fill="url(#g)"/></svg>"#,
    )
    .unwrap();
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            if cfg!(feature = "svg-gradient") {
                assert_eq!(shape.fill, None);
            } else {
                assert_eq!(
                    shape.fill,
                    Some(Color::rgba(0.0, 0.0, 0.0, 1.0)),
                    "flag off preserves the legacy black fallback"
                );
            }
        }
        _ => panic!("expected shape"),
    }
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_gradient_ignores_commented_defs() {
    let svg = r#"<svg><defs><!-- <linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient> --></defs><rect x="0" y="0" width="10" height="10" fill="url(#g)"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    match &doc.elements[0] {
        SvgElement::Shape(shape) => {
            assert_eq!(shape.fill, None);
            assert_eq!(shape.fill_gradient, None);
        }
        _ => panic!("expected shape"),
    }
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_svg_gradient_ignores_commented_stops() {
    let svg = r#"<svg><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><!-- <stop offset="0.5" stop-color="green"/> --><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect x="0" y="0" width="10" height="10" fill="url(#g)"/></svg>"#;
    let doc = SvgDocument::parse(svg).unwrap();
    match &doc.elements[0] {
        SvgElement::Shape(shape) => match &shape.fill_gradient {
            Some(Gradient::Linear(l)) => {
                assert_eq!(l.stops.len(), 2);
                assert_eq!(l.stops[0].color, Color::rgba(1.0, 0.0, 0.0, 1.0));
                assert_eq!(l.stops[1].color, Color::rgba(0.0, 0.0, 1.0, 1.0));
            }
            _ => panic!("expected linear with 2 real stops"),
        },
        _ => panic!("expected shape"),
    }
}

#[test]
fn test_parse_length_with_units() {
    assert_eq!(parse_length("100px"), Some(100.0));
    assert_eq!(parse_length("50.5"), Some(50.5));
    assert_eq!(parse_length("10em"), Some(10.0));
}

#[test]
fn test_parse_length_absolute_units() {
    // F-146 audit: units were stripped (210mm became 210px).
    let mm = parse_length("25.4mm").expect("mm parses");
    assert!((mm - 96.0).abs() < 0.01, "25.4mm = 96px, got {mm}");
    assert_eq!(parse_length("1in"), Some(96.0));
    assert_eq!(parse_length("72pt"), Some(96.0));
    assert_eq!(parse_length("6pc"), Some(96.0));
    assert_eq!(parse_length("10zz"), None, "unknown unit rejected");
    // Relative/percent keep legacy numeric behavior.
    assert_eq!(parse_length("10em"), Some(10.0));
    assert_eq!(parse_length("50%"), Some(50.0));
}

#[cfg(feature = "svg-text")]
#[test]
fn test_parse_font_size_relative_and_absolute() {
    // B6#10: em/% scale the parent, rem the root 16px, ex/ch ~0.5em,
    // absolute units convert at 96dpi, viewport units are rejected.
    assert_eq!(parse_font_size("2em", 20.0), Some(40.0));
    assert_eq!(parse_font_size("150%", 20.0), Some(30.0));
    assert_eq!(parse_font_size("2rem", 20.0), Some(32.0));
    assert_eq!(parse_font_size("2ex", 20.0), Some(20.0));
    assert_eq!(parse_font_size("12pt", 20.0), Some(16.0));
    assert_eq!(parse_font_size("10px", 20.0), Some(10.0));
    assert_eq!(
        parse_font_size("2em", 0.0),
        Some(32.0),
        "bad parent falls back to 16"
    );
    assert_eq!(parse_font_size("2em", f32::NAN), Some(32.0));
    assert_eq!(parse_font_size("10vw", 16.0), None);
    assert_eq!(parse_font_size("10vh", 16.0), None);
    assert_eq!(parse_font_size("10vmin", 16.0), None);
    assert_eq!(parse_font_size("10vmax", 16.0), None);
    assert_eq!(parse_font_size("0", 16.0), None);
    assert_eq!(parse_font_size("-5", 16.0), None);
    assert_eq!(parse_font_size("nope", 16.0), None);
    assert_eq!(parse_font_size("1e999", 16.0), None);
    assert_eq!(sanitize_font_size(-1.0), 16.0);
    assert_eq!(sanitize_font_size(18.0), 18.0);
}
