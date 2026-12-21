//! Shared cosmic-text FontSystem for the whole process (M1 box).
//!
//! Every consumer -- the software/opengl/vulkan backends and the iced
//! integration measurement path -- shapes and matches fonts against this one
//! `Mutex<FontSystem>`. That kills the four per-backend systems at once.
//!
//! The box carries a [`version`] generation. Any live font load (after the
//! box is initialized) rebuilds the inner `FontSystem` *in place* under the
//! same lock -- reusing the very same `fontdb::Database` object so every
//! existing face keeps its stable `fontdb::ID` (Buffers and swash caches are
//! untouched) -- then bumps the generation. Measurement/smash caches keyed on
//! the generation re-resolve lazily on mismatch; there is no per-reader hook.
//!
//! Coupling: this crate imports cosmic-text + fontdb only; nothing here
//! imports core or any backend (per M1 dependency gate).

pub mod colr;

mod load;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use cosmic_text::FontSystem;
use fontdb::Database;

pub use load::{FontBudget, FontLoadError};

/// Serializes font registration with box initialization. Without it a font
/// pushed after the queue was taken but before `CELL` is set would be
/// accepted and never loaded (and the reverse order double-loads).
static INIT_LOCK: Mutex<()> = Mutex::new(());

fn unlock<T>(e: std::sync::PoisonError<T>) -> T {
    eprintln!("[bitras/fonts] FontSystem lock poisoned by a panicked holder; recovering (state may be inconsistent)");
    e.into_inner()
}

/// BITRAS boot-timing instrumentation (measurement only; gated by an env var,
/// zero cost when `BITRAS_OSK_TIMING` is unset).
fn tmark(name: &str) {
    if std::env::var("BITRAS_OSK_TIMING").is_ok_and(|v| v == "1") {
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        eprintln!("[t] wall={wall} fonts:{name}");
    }
}

/// Generation of the font data. Raised by every live [`load_font_data`] that
/// actually added at least one face; stable between loads and across the
/// startup drain (epoch 0 at init).
static VERSION: AtomicU64 = AtomicU64::new(0);

/// The single shared FontSystem. `OnceLock` not `LazyLock` so each consumer
/// constructing a `Buffer` from it cannot force an early costly init from a
/// wrong crate; every consumer locks the SAME instance.
static CELL: OnceLock<Mutex<FontSystem>> = OnceLock::new();

/// Current font-data generation. Consumers holding generation-keyed caches
/// compare this and re-resolve when it changed.
pub fn version() -> u64 {
    VERSION.load(Ordering::Acquire)
}

/// The one shared font system for the process.
///
/// Initialization loads the system faces exactly once (persistent index via
/// `new_cached`), then every deferred font pushed before the first access, in
/// queue order.
///
/// D-016 originally preserved a second explicit `load_system_fonts()` scan so
/// the historical doubled face table (and its matching order) stayed intact.
/// Measured 2026-10-20: the duplicate did not preserve the *same* matching --
/// it only shifted the generic sans-serif resolution to an arbitrary face
/// (FreeSans instead of the system's fontconfig answer, Noto Sans) while
/// doubling faces, RAM and scan time. The constraint came from a glyph-
/// boundary tie in the editor hit test (a midpoint click is equidistant from
/// both columns); the test now clicks inside the cells. Single scan kept.
pub fn font_system() -> &'static Mutex<FontSystem> {
    let _init = INIT_LOCK.lock().unwrap_or_else(unlock);
    CELL.get_or_init(|| {
        tmark("box-init-enter");
        let mut fs = FontSystem::new_cached();
        tmark("box-scan-done");
        // Move (not clone) the queue: the bytes live on in fontdb from here,
        // and the ledger keeps fingerprints for dedup only.
        for data in load::take_deferred() {
            fs.db_mut().load_font_data(data);
        }
        tmark("box-ready");
        Mutex::new(fs)
    })
}

/// Register font bytes into the shared database.
///
/// Before the box is live, bytes are deferred and moved in at init. After the
/// box is live, they are inserted immediately by rebuilding the FontSystem in
/// place under the lock and bumping the generation.
///
/// A byte-identical registration is a no-op (`Ok(())`). Refused payloads are
/// returned as a [`FontLoadError`] (and logged, so an ignored result cannot
/// hide a dropped font). The default budget accepts a 20-26MB CJK face; see
/// [`FontBudget`] and [`set_font_budget`].
pub fn load_font_data(data: Vec<u8>) -> Result<(), FontLoadError> {
    let _init = INIT_LOCK.lock().unwrap_or_else(unlock);
    // Reject payloads that parse as no face at all (eval 2026-12-14
    // #9): garbage/empty bytes used to be accepted silently, leaving
    // shaping to fall back invisibly. Oversized payloads skip the
    // probe so the budget error keeps precedence in push_deferred.
    if data.len() <= load::budget().max_font_bytes {
        let mut probe = Database::new();
        probe.load_font_data(data.clone());
        if probe.is_empty() {
            return Err(FontLoadError::InvalidFontData { size: data.len() });
        }
    }
    let Some(accepted) = load::push_deferred(data)? else {
        return Ok(());
    };
    if let Some(cell) = CELL.get() {
        let mut guard = cell.lock().unwrap_or_else(unlock);
        rebuild_with_faces(&mut guard, accepted);
    }
    Ok(())
}

/// Replace the budget applied to future [`load_font_data`] calls. Fonts that
/// were already accepted stay loaded (no eviction).
pub fn set_font_budget(budget: FontBudget) {
    load::set_budget(budget);
}

/// The budget currently applied to [`load_font_data`].
pub fn font_budget() -> FontBudget {
    load::budget()
}

/// Replace the FontSystem behind a mutex deref with one whose db also
/// contains `data`, reusing the same `fontdb::Database` object so every
/// pre-existing face ID stays stable (existing Buffers / swash entries remain
/// valid). Raises the generation only when at least one face was added.
fn rebuild_with_faces(fs: &mut FontSystem, data: Vec<u8>) {
    // Take the old FontSystem out in place (no Arc swap): FontSystem has no
    // Clone/Default, so a throwaway empty system frees the slot, then the
    // real one moves back.
    let (locale, mut db) = std::mem::replace(
        fs,
        FontSystem::new_with_locale_and_db(String::new(), Database::new()),
    )
    .into_locale_and_db();

    let before = db.len();
    db.load_font_data(data);
    let grew = db.len() > before;

    *fs = FontSystem::new_with_locale_and_db(locale, db);
    if grew {
        VERSION.fetch_add(1, Ordering::AcqRel);
    }
}
/// Ellipsize (truncation) mode for single-line runs (F-056, audit
/// #6). Canonical definition lives in the leaf `bitras-types` crate
/// (shared with `bitras-core`); re-exported here at the historical
/// `bitras_fonts::EllipsizeMode` path so call sites pass core values
/// directly without a per-backend conversion.
pub use bitras_types::EllipsizeMode;

/// Outcome of a successful [`ellipsize_line`] truncation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EllipsizeOutcome {
    /// Horizontal shift applied to every kept glyph (alignment
    /// preservation for center/right-aligned lines).
    pub shift: f32,
    /// X just past the last kept glyph (post-shift); decorations
    /// clamp to this.
    pub end_x: f32,
}

/// Shape the `...` (U+2026) template glyph with `attrs` on a scratch
/// buffer (F-056). Returns None when the font has no glyph or
/// shaping yields nothing -- callers then skip truncation.
pub fn ellipsis_template(
    fs: &mut FontSystem,
    attrs: &cosmic_text::Attrs,
    font_size: f32,
    line_height: f32,
) -> Option<cosmic_text::LayoutGlyph> {
    let mut buf = cosmic_text::Buffer::new(
        fs,
        cosmic_text::Metrics::new(font_size.max(1.0), line_height.max(1.0)),
    );
    buf.set_text("\u{2026}", attrs, cosmic_text::Shaping::Advanced, None);
    buf.shape_until_scroll(fs, true);
    buf.layout_runs()
        .next()
        .and_then(|run| run.glyphs.first().cloned())
}

/// Truncate one laid-out line's glyphs to `max_width` with an
/// ellipsis (F-056). `glyphs` are the visual-order glyphs of a
/// single line; on truncation the vec is rebuilt as
/// kept-prefix + ellipsis template clone (+ kept-suffix) with the
/// ellipsis inheriting the adjacent glyph's byte range/metadata.
/// `preserve_end` keeps the line's original end anchored (center/
/// right alignment). Returns None when the line already fits.
pub fn ellipsize_line(
    glyphs: &mut Vec<cosmic_text::LayoutGlyph>,
    mode: EllipsizeMode,
    max_width: f32,
    template: &cosmic_text::LayoutGlyph,
    preserve_end: bool,
) -> Option<EllipsizeOutcome> {
    if mode == EllipsizeMode::Off || glyphs.is_empty() || !max_width.is_finite() {
        return None;
    }
    let start_x = glyphs.first().map(|g| g.x).unwrap_or(0.0);
    let orig_end = glyphs.last().map(|g| g.x + g.w).unwrap_or(start_x);
    let line_w = orig_end - start_x;
    if line_w <= max_width {
        return None;
    }
    let ell_w = template.w.max(0.0);
    let avail = (max_width - ell_w).max(0.0);
    let mk_ellipsis = |neighbor: &cosmic_text::LayoutGlyph, x: f32| {
        let mut e = template.clone();
        e.x = x;
        e.start = neighbor.start;
        e.end = neighbor.end;
        e.metadata = neighbor.metadata;
        e
    };
    let width_of = |gs: &[cosmic_text::LayoutGlyph]| gs.iter().map(|g| g.w).sum::<f32>();

    let mut out: Vec<cosmic_text::LayoutGlyph> = Vec::new();
    match mode {
        EllipsizeMode::End => {
            let mut acc = 0.0f32;
            let mut k = 0usize;
            while k < glyphs.len() && acc + glyphs[k].w <= avail {
                acc += glyphs[k].w;
                k += 1;
            }
            out.extend_from_slice(&glyphs[..k]);
            let neighbor = out.last().unwrap_or(&glyphs[0]);
            out.push(mk_ellipsis(neighbor, start_x + acc));
        }
        EllipsizeMode::Start => {
            let mut acc = 0.0f32;
            let mut k = glyphs.len();
            while k > 0 && acc + glyphs[k - 1].w <= avail {
                acc += glyphs[k - 1].w;
                k -= 1;
            }
            if k == glyphs.len() {
                // Even the last glyph alone exceeds the available
                // width (or avail == 0): emit just the ellipsis.
                // Indexing glyphs[k] here panicked (F-146 audit).
                out.push(mk_ellipsis(&glyphs[0], start_x));
            } else {
                let first_kept_x = glyphs[k].x;
                out.push(mk_ellipsis(&glyphs[k], start_x));
                out.extend_from_slice(&glyphs[k..]);
                let shift = start_x + ell_w - first_kept_x;
                for g in out.iter_mut().skip(1) {
                    g.x += shift;
                }
            }
        }
        EllipsizeMode::Middle => {
            // Glyph advances are fractional, so a strict half split can
            // leave a glyph just over the midpoint out and drop an entire
            // end (e.g. DejaVu Sans 24px: "H" is 18.05px against an 18.00px
            // half). Share a sub-pixel rounding slack across both ends so
            // each side keeps ink when the line has to be cut.
            const MIDDLE_ROUNDING_SLACK: f32 = 0.5;
            let budget = avail + MIDDLE_ROUNDING_SLACK;
            let half = budget * 0.5;
            let mut acc = 0.0f32;
            let mut k1 = 0usize;
            while k1 < glyphs.len() && acc + glyphs[k1].w <= half {
                acc += glyphs[k1].w;
                k1 += 1;
            }
            let prefix_w = acc;
            let suffix_budget = budget - prefix_w;
            let mut acc2 = 0.0f32;
            let mut k2 = glyphs.len();
            // Keep at least one glyph replaced by the ellipsis (k2 > k1 + 1
            // leaves index k1 dropped); k2 == k1 would duplicate prefix and
            // suffix glyphs around the ellipsis.
            while k2 > k1 + 1 && acc2 + glyphs[k2 - 1].w <= suffix_budget {
                acc2 += glyphs[k2 - 1].w;
                k2 -= 1;
            }
            out.extend_from_slice(&glyphs[..k1]);
            let neighbor = out.last().unwrap_or(&glyphs[0]);
            out.push(mk_ellipsis(neighbor, start_x + prefix_w));
            if k2 < glyphs.len() {
                let shift = start_x + prefix_w + ell_w - glyphs[k2].x;
                let base = out.len();
                out.extend_from_slice(&glyphs[k2..]);
                for g in out.iter_mut().skip(base) {
                    g.x += shift;
                }
            }
        }
        EllipsizeMode::Off => return None,
    }
    let trunc_w = width_of(&out);
    let shift = if preserve_end {
        orig_end.min(start_x + max_width) - (start_x + trunc_w)
    } else {
        0.0
    };
    if shift != 0.0 {
        for g in out.iter_mut() {
            g.x += shift;
        }
    }
    *glyphs = out;
    Some(EllipsizeOutcome {
        shift,
        end_x: start_x + trunc_w + shift,
    })
}

/// F-128 (#68): glyph image with COLRv1 substitution (see `colr`).
pub use colr::glyph_image;
