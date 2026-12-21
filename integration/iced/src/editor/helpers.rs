//! Editor cursor/geometry helpers (split from
//! `editor.rs`, WP-19 pure move).

use super::*;

/// Byte offset (relative to a line's own string) of the `col`-th grapheme
/// cluster boundary (G3 -- columns are grapheme indices, not scalar counts).
pub(super) fn grapheme_col_byte(line: &str, col: usize) -> usize {
    line.grapheme_indices(true)
        .nth(col)
        .map(|(b, _)| b)
        .unwrap_or(line.len())
}

/// Grapheme column (G3) of the boundary at relative byte `byte`.
pub(super) fn grapheme_byte_col(line: &str, byte: usize) -> usize {
    line.grapheme_indices(true)
        .filter(|(b, _)| *b < byte)
        .count()
}

/// Split an absolute text byte offset into (buffer line, byte-within-line),
/// the pair cosmic-text cursors address. Lines follow `'\n'`.
pub(super) fn byte_to_line_index(text: &str, byte: usize) -> (usize, usize) {
    let mut offset = 0;
    for (i, l) in text.split('\n').enumerate() {
        if byte <= offset + l.len() {
            return (i, byte - offset);
        }
        offset += l.len() + 1; // +1 for '\n'
    }
    (text.matches('\n').count(), 0)
}

/// Shaping-backed geometry cache (G2).
///
/// Kept behind `RefCell` so `&self` trait accessors (`EditorTrait::selection`,
/// `min_bounds`) can lazily measure without changing the trait signature. The
/// editor measure re-enters cosmic-text through the same shared font system the
/// renderer uses, so cursor/selection/hit-test geometry matches the laid-out
/// glyphs instead of the `size * 0.6` estimate.
#[derive(Default)]
pub(super) struct EditorGeometry {
    /// Measured width per line (`f32::NAN` = not measured at this version).
    pub(super) line_widths: Vec<f32>,
    /// Per-grapheme cumulative advances of the last-ensured line
    /// (`len == graphemes + 1`; `[0,0.0,...]` -> x of each column boundary).
    pub(super) cur_prefixes: Vec<f32>,
    /// Line that `cur_prefixes` belongs to.
    pub(super) measured_line: Option<usize>,
    /// Editor `version` the cache was measured at (stale after edit).
    pub(super) version: u64,
}

/// One visual line of the shaped editor buffer (G16): its real baseline
/// `line_y` from the cosmic layout and the text bytes the line covers.
#[derive(Clone, Copy, Debug)]
pub(super) struct VisualRun {
    pub(super) line_y: f32,
    pub(super) byte_start: usize,
    pub(super) byte_end: usize,
}
