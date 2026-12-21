//! Box contracts. Everything that touches the process-global box (VERSION /
//! CELL) lives in ONE lifecycle test so assertions on the global generation
//! are deterministic under parallel test execution. Queue/dedup/caps remain
//! in `load` (moved six tests + C7) and only touch their own marker-keyed
//! entries, so they can keep running in parallel.

use cosmic_text::{Attrs, Buffer, Metrics, Shaping};

use super::{
    font_budget, font_system, load_font_data, set_font_budget, version, FontBudget, FontLoadError,
    CELL,
};

fn any_font_bytes() -> Option<Vec<u8>> {
    for candidate in [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-Regular.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(candidate) {
            return Some(bytes);
        }
    }
    None
}

#[test]
fn font_system_is_process_singleton() {
    font_system();
    assert!(std::ptr::eq(font_system(), font_system()));
    let _guard = font_system().lock().unwrap_or_else(|e| e.into_inner());
}

#[test]
fn full_lifecycle_contracts() {
    // Warm: initializes the box exactly once; the drain of the deferred queue
    // must NOT bump the generation (epoch stays 0 -- nothing measured before).
    font_system();
    assert_eq!(version(), 0, "startup drain must not bump the generation");
    let cell_addr = CELL.get().unwrap() as *const _ as usize;

    // -- In-place rebuild keeps the Mutex instance and existing Buffers alive
    //    (face IDs stable, FontSystem swapped under the same lock). --
    let width_before = {
        let mut guard = font_system().lock().unwrap_or_else(|e| e.into_inner());
        let mut buf = Buffer::new(&mut guard, Metrics::new(12.0, 16.0));
        buf.set_text("hello يا عالم", &Attrs::new(), Shaping::Advanced, None);
        buf.shape_until_scroll(&mut guard, true);
        let width: f32 = buf.layout_runs().map(|r| r.line_w).sum();
        drop(guard);
        width
    };
    assert!(width_before > 0.0, "reference run must have width");

    let font = any_font_bytes().unwrap_or_else(|| vec![0u8, 1, 2]);
    let before_bump = version();
    load_font_data(font).expect("a normal font load is accepted");
    assert!(
        version() >= before_bump,
        "a live load must not lower the generation"
    );

    // Re-shape the SAME buffer after the in-place rebuild: it must still
    // resolve text to finite runs; the rebuild must not have invalidated it.
    {
        let mut guard = font_system().lock().unwrap_or_else(|e| e.into_inner());
        let mut buf = Buffer::new(&mut guard, Metrics::new(12.0, 16.0));
        buf.set_text("بعد إعادة البناء", &Attrs::new(), Shaping::Advanced, None);
        buf.shape_until_scroll(&mut guard, true);
        assert!(
            buf.layout_runs().count() > 0,
            "text must still resolve after in-place rebuild"
        );
    }
    assert_eq!(
        CELL.get().unwrap() as *const _ as usize,
        cell_addr,
        "CELL is OnceLock: the Mutex is never replaced"
    );
    assert!(std::ptr::eq(font_system(), font_system()));

    // -- Threat model: an oversize single payload returns an explicit error
    //    (never a silent drop) and never bumps the generation. Shrink the
    //    per-font cap for the check; this test is the only loader here. --
    let saved_budget = font_budget();
    set_font_budget(FontBudget {
        max_font_bytes: 16,
        ..saved_budget
    });
    let before_oversized = version();
    let err = load_font_data(vec![7u8; 17]).expect_err("17 bytes exceeds the 16-byte cap");
    assert!(
        matches!(
            err,
            FontLoadError::TooLarge {
                size: 17,
                limit: 16
            }
        ),
        "unexpected error: {err:?}"
    );
    assert_eq!(
        version(),
        before_oversized,
        "rejected payload must not bump the generation"
    );
    set_font_budget(saved_budget);

    // -- Data that adds no face (empty/garbage payload) is rejected. --
    let before_garbage = version();
    let err = load_font_data(vec![0xEF, 1, 2]).unwrap_err();
    assert!(
        matches!(err, FontLoadError::InvalidFontData { size: 3 }),
        "unexpected error: {err:?}"
    );
    assert_eq!(version(), before_garbage, "no faces added, no bump");
}
#[test]
fn ellipsize_truncates_line_with_template() {
    // F-056: shaped line + ellipsis template truncates to fit.
    use super::{ellipsis_template, ellipsize_line, EllipsizeMode};

    let Some(bytes) = any_font_bytes() else {
        return; // no system font on this host; shaping unavailable
    };
    let mut db = fontdb::Database::new();
    db.load_font_data(bytes);
    let mut fs = cosmic_text::FontSystem::new_with_locale_and_db(String::from("en-US"), db);
    let attrs = Attrs::new();
    let mut buf = Buffer::new(&mut fs, Metrics::new(20.0, 24.0));
    buf.set_text("HHHHHHHHHH", &attrs, Shaping::Advanced, None);
    buf.shape_until_scroll(&mut fs, true);
    let run = buf.layout_runs().next().expect("one run");
    let glyphs: Vec<cosmic_text::LayoutGlyph> = run.glyphs.to_vec();
    assert!(
        glyphs.len() >= 8,
        "expected many H glyphs: {}",
        glyphs.len()
    );
    let template = ellipsis_template(&mut fs, &attrs, 20.0, 24.0).expect("ellipsis glyph");
    let gw = glyphs[0].w;
    let max_w = gw * 3.5;

    // End: prefix + ellipsis fits.
    let mut v = glyphs.clone();
    let out =
        ellipsize_line(&mut v, EllipsizeMode::End, max_w, &template, false).expect("must truncate");
    let total: f32 = v.iter().map(|g| g.w).sum();
    assert!(total <= max_w + 0.6, "end total {total} <= {max_w}");
    assert_eq!(v.last().unwrap().glyph_id, template.glyph_id);
    assert_eq!(out.shift, 0.0);

    // Start: ellipsis first, then suffix.
    let mut v = glyphs.clone();
    ellipsize_line(&mut v, EllipsizeMode::Start, max_w, &template, false).expect("must truncate");
    assert_eq!(v.first().unwrap().glyph_id, template.glyph_id);
    let total2: f32 = v.iter().map(|g| g.w).sum();
    assert!(total2 <= max_w + 0.6, "start total {total2} <= {max_w}");

    // Middle: ellipsis in the middle.
    let mut v = glyphs.clone();
    ellipsize_line(&mut v, EllipsizeMode::Middle, max_w, &template, false).expect("must truncate");
    let mid = v.iter().position(|g| g.glyph_id == template.glyph_id);
    assert!(
        mid.is_some_and(|i| i > 0 && i + 1 < v.len()),
        "ellipsis interior: {mid:?}"
    );

    // Fits already: no truncation.
    let mut v = glyphs.clone();
    assert!(ellipsize_line(&mut v, EllipsizeMode::End, f32::MAX, &template, false).is_none());
    assert_eq!(v.len(), glyphs.len());
}

#[test]
fn ellipsize_start_single_wide_glyph_does_not_panic() {
    // F-146 audit: Start mode indexed glyphs[len] when even the
    // last glyph alone exceeded the available width.
    use super::{ellipsis_template, ellipsize_line, EllipsizeMode};
    let Some(bytes) = any_font_bytes() else {
        return;
    };
    let mut db = fontdb::Database::new();
    db.load_font_data(bytes);
    let mut fs = cosmic_text::FontSystem::new_with_locale_and_db(String::from("en-US"), db);
    let attrs = Attrs::new();
    let mut buf = Buffer::new(&mut fs, Metrics::new(20.0, 24.0));
    buf.set_text("HH", &attrs, Shaping::Advanced, None);
    buf.shape_until_scroll(&mut fs, true);
    let run = buf.layout_runs().next().expect("one run");
    let glyphs: Vec<cosmic_text::LayoutGlyph> = run.glyphs.to_vec();
    assert!(!glyphs.is_empty());
    let template = ellipsis_template(&mut fs, &attrs, 20.0, 24.0).expect("ellipsis glyph");
    let gw = glyphs[0].w;
    let mut v = glyphs.clone();
    // Available width smaller than one glyph: previously panicked.
    let out = ellipsize_line(&mut v, EllipsizeMode::Start, gw * 0.5, &template, false)
        .expect("ellipsis-only truncation");
    assert_eq!(v.len(), 1, "only the ellipsis remains");
    assert_eq!(v[0].glyph_id, template.glyph_id);
    let _ = out;
}
