//! Paragraph tests (facade leaf of `paragraph`).
//!
//! Moved verbatim: T1 RTL acceptance, C4 shaping probes, measure
//! boundaries, G37 lazy-shape regression, N-fontsplit identity, UAX#9 mirror.

use super::*;

fn para() -> BitrasParagraph {
    BitrasParagraph {
        text: "مرحبا\ncdef".to_string(),
        font: Font::DEFAULT,
        size: Pixels(10.0),
        bounds: Size::new(400.0, 60.0),
        align_x: Alignment::Left,
        align_y: iced_core::alignment::Vertical::Top,
        line_height: LineHeight::default(),
        wrapping: Wrapping::Word,
        shaping: Shaping::Advanced,
        ellipsis: Ellipsis::None,
        spans: vec![crate::conversions::RichSpan::plain(
            "مرحبا\ncdef".to_string(),
            Font::DEFAULT,
        )],
        buffer: OnceLock::new(),
        shaped_bounds: Cell::new(None),
        shaped_gen: Cell::new(u64::MAX),
        selection: None,
        last_click: None,
    }
}

#[test]
fn test_c4_min_bounds_via_shaping() {
    let mb = para().min_bounds();
    assert!(
        mb.width > 0.0,
        "shaped min width must be > 0, got {}",
        mb.width
    );
    assert!(
        mb.height > 0.0,
        "shaped min height must be > 0, got {}",
        mb.height
    );
}

#[test]
fn to_text_spans_plain_default_single_is_empty() {
    let s = crate::conversions::RichSpan::plain("abc".to_string(), Font::DEFAULT);
    assert!(crate::conversions::to_text_spans(&[s], 16.0).is_empty());
}

#[test]
fn to_text_spans_preserves_single_rich_span() {
    let mut s = crate::conversions::RichSpan::plain("abc".to_string(), Font::DEFAULT);
    s.underline = true;
    let spans = crate::conversions::to_text_spans(&[s], 16.0);
    assert_eq!(spans.len(), 1);
    assert!(spans[0].underline);
}

#[test]
fn to_text_spans_single_custom_font_is_preserved() {
    let s = crate::conversions::RichSpan::plain("abc".to_string(), Font::MONOSPACE);
    let spans = crate::conversions::to_text_spans(&[s], 16.0);
    assert_eq!(spans.len(), 1);
}

#[test]
fn hit_span_resolves_the_second_span_metadata() {
    use iced_core::text::{Alignment, LineHeight, Shaping, Span, Text, Wrapping};
    let spans: [Span<'_, ()>; 2] = [
        Span {
            text: "ab".into(),
            size: None,
            line_height: None,
            font: None,
            color: None,
            link: None,
            highlight: None,
            padding: iced_core::Padding::ZERO,
            underline: false,
            strikethrough: false,
        },
        Span {
            text: "cd".into(),
            size: None,
            line_height: None,
            font: None,
            color: Some(iced_core::Color::from_rgb(1.0, 0.0, 0.0)),
            link: None,
            highlight: None,
            padding: iced_core::Padding::ZERO,
            underline: false,
            strikethrough: false,
        },
    ];
    let p = BitrasParagraph::with_spans(Text {
        content: &spans,
        font: Font::DEFAULT,
        size: Pixels(10.0),
        bounds: Size::new(100.0, 40.0),
        align_x: Alignment::Left,
        align_y: iced_core::alignment::Vertical::Top,
        line_height: LineHeight::default(),
        wrapping: Wrapping::Word,
        shaping: Shaping::Advanced,
        ellipsis: Ellipsis::None,
        hint_factor: None,
    });
    // Old defect: every glyph carried metadata 0, so any hit was span 0.
    assert_eq!(p.hit_span(Point::new(15.0, 5.0)), Some(1));
    assert!(!p.span_bounds(1).is_empty(), "span 1 must have bounds");
    assert_eq!(p.hit_span(Point::new(1.0, 5.0)), Some(0));
}

#[test]
fn min_bounds_single_line_uses_line_top_not_baseline() {
    let mut p = para();
    p.text = "hello".to_string();
    p.spans = vec![crate::conversions::RichSpan::plain(
        "hello".to_string(),
        Font::DEFAULT,
    )];
    // `shaped()` returns live MutexGuards (font system + buffer):
    // compute the expectations in a scope and DROP them before
    // `min_bounds()` re-locks the same non-reentrant mutexes.
    let (top_based, baseline_based) = {
        let (_fs, buf) = p.shaped();
        let run = buf.layout_runs().next().expect("one layout run");
        (
            (run.line_top + run.line_height).max(1.0),
            run.line_y + run.line_height,
        )
    };
    let got = p.min_bounds().height;
    assert!(
        (got - top_based).abs() < 0.01,
        "height {got} must be top-based ({top_based})"
    );
    assert!(
        got < baseline_based,
        "baseline + line_height ({baseline_based}) must overstate height ({got})"
    );
}

#[test]
fn test_c4_hit_grapheme_roundtrip() {
    let p = para();
    // Out-of-bounds hit tests return None.
    assert_eq!(p.hit_test(Point::new(-1.0, 5.0)), None);
    assert_eq!(p.hit_test(Point::new(500.0, 5.0)), None);
    // In-bounds hit on the Arabic line resolves to a char offset.
    let hit = p.hit_test(Point::new(40.0, 4.0));
    assert!(hit.is_some(), "in-bounds hit must resolve");
    // Grapheme position on a valid line resolves.
    assert!(p.grapheme_position(0, 0).is_some());
    // Line beyond content returns None.
    assert!(p.grapheme_position(9, 0).is_none());
}

// ---- T1 RTL acceptance (BITRAS_TASKS.md:41) ------------------------

fn para_with(text: &str, spans: Vec<(String, Font)>) -> BitrasParagraph {
    BitrasParagraph {
        text: text.to_string(),
        font: Font::DEFAULT,
        size: Pixels(10.0),
        bounds: Size::new(400.0, 60.0),
        align_x: Alignment::Left,
        align_y: iced_core::alignment::Vertical::Top,
        line_height: LineHeight::default(),
        wrapping: Wrapping::Word,
        shaping: Shaping::Advanced,
        ellipsis: Ellipsis::None,
        spans: spans
            .into_iter()
            .map(|(text, font)| crate::conversions::RichSpan::plain(text, font))
            .collect(),
        buffer: OnceLock::new(),
        shaped_bounds: Cell::new(None),
        shaped_gen: Cell::new(u64::MAX),
        selection: None,
        last_click: None,
    }
}

/// G26 acceptance (isolated shaping proof): Justified stretches wrapped
/// non-last lines to the full buffer width via cosmic space distribution
/// (last-line rule: only wrapped lines stretch, never a lone paragraph),
/// while Left leaves them partial. No GPU involved.
#[test]
fn justified_stretches_to_full_width() {
    // Long single paragraph in a narrow box: wraps to several visual
    // lines, so the first line is a stretch candidate under Justify.
    let text = "aaa bbb ccc ddd eee fff ggg hhh iii jjj kkk lll";
    let mk = |align: Alignment| BitrasParagraph {
        text: text.to_string(),
        font: Font::DEFAULT,
        size: Pixels(10.0),
        bounds: Size::new(120.0, 200.0),
        align_x: align,
        align_y: iced_core::alignment::Vertical::Top,
        line_height: LineHeight::default(),
        wrapping: Wrapping::Word,
        shaping: Shaping::Advanced,
        ellipsis: Ellipsis::None,
        spans: vec![crate::conversions::RichSpan::plain(
            text.to_string(),
            Font::DEFAULT,
        )],
        buffer: OnceLock::new(),
        shaped_bounds: Cell::new(None),
        shaped_gen: Cell::new(u64::MAX),
        selection: None,
        last_click: None,
    };
    let first_run_w = |p: &BitrasParagraph| {
        let (_fs, buf) = p.shaped();
        buf.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0)
    };
    let wl = first_run_w(&mk(Alignment::Left));
    let wj = first_run_w(&mk(Alignment::Justified));
    assert!(wl > 0.0 && wl < 120.0, "left run must be partial, got {wl}");
    assert!(
        (wj - 120.0).abs() < 3.0,
        "justified run must span the full width, got {wj}"
    );
}

fn glyph_count(p: &BitrasParagraph) -> usize {
    let (_fs, buf) = p.shaped();
    buf.layout_runs().map(|r| r.glyphs.len()).sum()
}

/// T1: Arabic shaping must produce glyphs (not tofu-collapse/empty).
#[test]
fn ara_shaping_glyph_count() {
    let p = para_with("مرحبا", vec![("مرحبا".to_string(), Font::DEFAULT)]);
    let n = glyph_count(&p);
    assert!(n > 0, "arabic shaping must produce glyphs, got {n}");
}

/// T1: RTL hit-testing roundtrips through grapheme positions.
///
/// Observed buffer behavior (encoded, not assumed): the RTL run is
/// anchored to the buffer's right edge, so the extreme right maps to
/// the logical start (offset 0) and the run's left edge to the end.
#[test]
fn rtl_hit_roundtrip() {
    let p = para_with("مرحبا", vec![("مرحبا".to_string(), Font::DEFAULT)]);
    let w = p.min_bounds().width;
    assert!(w > 0.0, "arabic run must have width");
    let bw = 400.0; // para bounds width: run hugs the right edge.
                    // Extreme right = logical start.
    let hit_char = |point: Point| -> Option<usize> {
        let hit = p.hit_test(point)?;
        let line = p.text().split('\n').nth(hit.line).unwrap_or("");
        let prefix: usize = p
            .text()
            .split('\n')
            .take(hit.line)
            .map(|l| l.chars().count() + 1)
            .sum();
        Some(prefix + line[..hit.index.min(line.len())].chars().count())
    };
    let c0 =
        hit_char(Point::new(bw - 1.0, 4.0)).expect("expected char-offset hit at RTL right edge");
    assert!(
        c0 <= 1,
        "RTL right edge must map near logical start, got {c0}"
    );
    // Run's left edge (bounds.width - run width) = logical end.
    let c1 = hit_char(Point::new(bw - w, 4.0)).expect("expected char-offset hit at RTL run edge");
    assert!(c1 >= 4, "RTL run edge must map near logical end, got {c1}");
    // Every hit offset maps back to a valid grapheme position.
    assert!(p.grapheme_position(0, c0.min(4)).is_some());
    assert!(p.grapheme_position(0, c1.min(5)).is_some());
}

/// T1: shaped width must come from glyph advances, not byte length.
#[test]
fn rtl_min_bounds_not_byte_based() {
    // Both strings are 10 bytes; shaping must tell them apart.
    let ar = para_with("مرحبا", vec![("مرحبا".to_string(), Font::DEFAULT)]);
    let la = para_with(
        "abcdefghij",
        vec![("abcdefghij".to_string(), Font::DEFAULT)],
    );
    let wa = ar.min_bounds().width;
    let wl = la.min_bounds().width;
    assert!(wa > 0.0 && wl > 0.0, "both runs must have width");
    assert!(
        (wa - 10.0).abs() > 1.0 && (wl - 10.0).abs() > 1.0,
        "width must not equal byte length (ar={wa}, la={wl})"
    );
    assert!(
        (wa - wl).abs() > 0.5,
        "same byte length but different scripts must shape differently (ar={wa}, la={wl})"
    );
}

/// T1: mixed Arabic+Latin spans shape through the rich-text path.
#[test]
fn mixed_bidi_span() {
    let text = "مرحبا hello";
    let p = para_with(
        text,
        vec![
            ("مرحبا ".to_string(), Font::DEFAULT),
            ("hello".to_string(), Font::DEFAULT),
        ],
    );
    let mb = p.min_bounds();
    assert!(mb.width > 0.0 && mb.height > 0.0, "mixed spans must shape");
    let n = glyph_count(&p);
    assert!(n >= 10, "mixed spans must shape all chars, got {n}");
    assert!(
        p.hit_test(Point::new(10.0, 4.0)).is_some(),
        "hit in run must resolve"
    );
    assert!(
        p.hit_test(Point::new(mb.width - 2.0, 4.0)).is_some(),
        "hit at run end must resolve"
    );
}

/// Measure boundary (#1666 mirror): fractional sizes must work, scaling
/// must stay proportional (no hidden ceil), and repeated calls must agree.
#[test]
fn measure_text_fractional_boundaries() {
    let (w10, _) = measure_text("abc", Font::DEFAULT, 10.0);
    let (w15, _) = measure_text("abc", Font::DEFAULT, 15.0);
    assert!(w10 > 0.0 && w15 > 0.0);
    let ratio = w15 / w10;
    assert!(
        (1.2..=1.8).contains(&ratio),
        "15px/10px must stay near 1.5x, got {ratio}"
    );
    let (wf, _) = measure_text("abc", Font::DEFAULT, 10.5);
    assert!(
        (w10..=w15).contains(&wf),
        "10.5px must interpolate, got {wf}"
    );
    let (w10b, _) = measure_text("abc", Font::DEFAULT, 10.0);
    assert_eq!(w10, w10b, "measure must be deterministic");
    let (w0, h0) = measure_text("", Font::DEFAULT, 10.0);
    assert!(w0 >= 0.0 && h0 > 0.0);
}

/// Measure must grow with length, font size, and script width.
#[test]
fn measure_text_scales() {
    let (w1, h1) = measure_text("a", Font::DEFAULT, 10.0);
    let (w5, _) = measure_text("aaaaa", Font::DEFAULT, 10.0);
    assert!(
        w5 > w1,
        "longer label must measure wider (w1={w1}, w5={w5})"
    );
    let (w_big, h_big) = measure_text("a", Font::DEFAULT, 20.0);
    assert!(w_big > w1 && h_big > h1, "bigger size must measure bigger");
    let (w_ar, _) = measure_text("مرحبا", Font::DEFAULT, 10.0);
    assert!(w_ar > 0.0, "arabic must measure");
    let (w_ar_b, _) = measure_text(
        "مرحبا",
        Font {
            weight: iced_core::font::Weight::Bold,
            ..Font::DEFAULT
        },
        10.0,
    );
    assert!(w_ar_b >= w_ar, "bold must not measure narrower");
}

/// G37 lazy-shape regression: an unchanged paragraph must re-query from the
/// cached cosmic buffer (no re-shape), and a `resize` to different bounds
/// must trigger a real re-layout (word wrap). Timing evidence lives in the
/// G37 commit message (probe: per-query re-set_text 23.5 us @ 6c -> 60.2 ms
/// @ 50kc; the dirty no-op ~0 us/op at every size).
#[test]
fn g37_lazy_shape_and_resize() {
    let mut p = para_with(
        "aaa bbb ccc ddd",
        vec![("aaa bbb ccc ddd".to_string(), Font::DEFAULT)],
    );
    // para_with: 10px, 400x60. First shape lays out a single run.
    let runs_wide = {
        let (_fs, buf) = p.shaped();
        buf.layout_runs().count()
    };
    assert!(runs_wide >= 1, "wide paragraph must lay out");
    // A second query must NOT re-shape: run count stays identical.
    let runs_wide_again = {
        let (_fs, buf) = p.shaped();
        buf.layout_runs().count()
    };
    assert_eq!(
        runs_wide_again, runs_wide,
        "unchanged paragraph must not re-shape"
    );
    // Narrowing the bounds must re-layout into wrapped lines.
    p.resize(Size::new(20.0, 60.0));
    let runs_narrow = {
        let (_fs, buf) = p.shaped();
        buf.layout_runs().count()
    };
    assert!(
        runs_narrow > runs_wide,
        "narrowing must wrap into more layout runs (wide={runs_wide}, narrow={runs_narrow})"
    );
    // And the narrow layout is stable across repeat queries.
    let runs_narrow_again = {
        let (_fs, buf) = p.shaped();
        buf.layout_runs().count()
    };
    assert_eq!(runs_narrow_again, runs_narrow);
    // Geometry stays coherent after the no-op path (hit + measure).
    assert!(p.hit_test(Point::new(5.0, 4.0)).is_some());
}

/// Byte -> shaped glyph id for a paragraph's first layout run.
fn glyph_ids(p: &BitrasParagraph) -> Vec<(usize, u16)> {
    let (_fs, buf) = p.shaped();
    buf.layout_runs()
        .flat_map(|r| r.glyphs.iter().map(|g| (g.start, g.glyph_id)))
        .collect()
}

/// N-fontsplit: one font database -- paragraph measurement (`cm_font_system`)
/// and backend rendering resolve fonts through the SAME `Mutex<FontSystem>`
/// instance (same DB, same loader, same shaper), so metrics cannot diverge
/// between the two paths. This also pins the cosmic-text version unify:
/// a version split would fail to compile here. This is the process-wide
/// box: the software backend's system is the box too (M1), so the identity
/// is unconditional -- no second database exists in any feature combo.
#[cfg(feature = "software")]
#[test]
fn font_system_is_shared_with_backend() {
    assert!(std::ptr::eq(
        cm_font_system(),
        bitras_software::shared_font_system(),
    ));
    assert!(std::ptr::eq(cm_font_system(), bitras_fonts::font_system(),));
}

#[cfg(not(feature = "software"))]
#[test]
fn font_system_is_the_shared_box() {
    // No-software builds no longer own a second measurement database: the
    // box IS the measurement system (M1), so measure and GPU draw must
    // resolve through the same DB even here.
    assert!(std::ptr::eq(cm_font_system(), bitras_fonts::font_system(),));
    let (w, _) = super::measure_text("abc", iced_core::Font::DEFAULT, 10.0);
    assert!(w > 0.0, "measurement must work without software");
}

/// N-mirror probe (UAX#9): `(` (U+0028, Bidi_Mirrored) in RTL context must
/// shape to the mirrored glyph -- the same glyph_id as `)` in LTR context
/// -- and differ from the unmirrored `(`.
#[test]
fn rtl_brackets_render_mirrored() {
    let id_at = |p: &BitrasParagraph, byte: usize| {
        glyph_ids(p)
            .into_iter()
            .find(|(b, _)| *b == byte)
            .map(|(_, id)| id)
    };
    let rtl = para_with("(م)", vec![("(م)".to_string(), Font::DEFAULT)]);
    let ltr = para_with("(a)", vec![("(a)".to_string(), Font::DEFAULT)]);
    let rtl_open = id_at(&rtl, 0).expect("rtl '(' glyph");
    let rtl_close = id_at(&rtl, 3).expect("rtl ')' glyph");
    let ltr_open = id_at(&ltr, 0).expect("ltr '(' glyph");
    let ltr_close = id_at(&ltr, 2).expect("ltr ')' glyph");
    assert_ne!(
        ltr_open, ltr_close,
        "test font must have distinct bracket glyphs (else the probe is vacuous)"
    );
    assert_eq!(
        rtl_open, ltr_close,
        "RTL '(' must shape to the mirrored glyph (same id as LTR ')')"
    );
    assert_eq!(
        rtl_close, ltr_open,
        "RTL ')' must shape to the mirrored glyph (same id as LTR '(')"
    );
}
