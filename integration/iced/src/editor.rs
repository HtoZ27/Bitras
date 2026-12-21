use iced_core::text::editor::{self, Motion};
use iced_core::text::{LineHeight, Wrapping};
use iced_core::{Font, Pixels, Point, Size};
use std::cell::{Cell, RefCell};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::paragraph::{attrs_for, cm_font_system, measure_line};
use cosmic_text::Affinity;
use cosmic_text::Buffer;
use cosmic_text::FontSystem;
use cosmic_text::Metrics;
use cosmic_text::Shaping as CosmShaping;
use cosmic_text::Wrap as CosmWrap;
use unicode_segmentation::UnicodeSegmentation;

mod helpers;

use helpers::*;

pub struct BitrasEditor {
    pub(crate) text: String,
    pub(crate) font: Font,
    pub(crate) size: Pixels,
    pub(crate) bounds: Size,
    pub(crate) line_height: LineHeight,
    pub(crate) wrapping: Wrapping,
    pub(crate) cursor_line: usize,
    pub(crate) cursor_col: usize,
    /// Bidi-boundary side the caret is associated with (N-aff). Captured from
    /// `buf.hit` on click and threaded through cosmic `cursor_motion` on
    /// Up/Down (its `LayoutCursor` branch needs the incoming affinity to tell
    /// a real move from a stall); manual motions reset it to `Before`
    /// (= `Cursor::new` default = prior behavior). Caret *x* rendering stays
    /// index-only, exactly like the reference.
    pub(crate) cursor_affinity: Affinity,
    pub(crate) select_line: Option<usize>,
    pub(crate) select_col: Option<usize>,
    geom: RefCell<EditorGeometry>,
    wrap_buf: OnceLock<Mutex<Buffer>>,
    shaped_version: Cell<u64>,
    shaped_bounds: Cell<Option<Size>>,
    /// Process-wide font generation at last shape (M1). A live font insertion
    /// through the shared box forces a re-shape even when text/bounds match.
    shaped_gen: Cell<u64>,
    /// Bumped on text/font/size changes; geometry caches are invalidated.
    version: u64,
}

impl Default for BitrasEditor {
    fn default() -> Self {
        Self {
            version: 0,
            geom: RefCell::new(EditorGeometry::default()),
            wrap_buf: OnceLock::new(),
            shaped_version: Cell::new(0),
            shaped_bounds: Cell::new(None),
            shaped_gen: Cell::new(u64::MAX),
            text: String::new(),
            font: Font::DEFAULT,
            size: Pixels(16.0),
            bounds: Size::ZERO,
            line_height: LineHeight::default(),
            wrapping: Wrapping::Word,
            cursor_line: 0,
            cursor_col: 0,
            cursor_affinity: Affinity::Before,
            select_line: None,
            select_col: None,
        }
    }
}

impl BitrasEditor {
    /// Editor with the given initial text (defaults otherwise).
    pub(crate) fn with_text(text: &str) -> Self {
        Self {
            text: text.to_string(),
            ..Self::default()
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn font(&self) -> Font {
        self.font
    }

    pub fn size(&self) -> Pixels {
        self.size
    }

    /// Convert (line, col) to a visual point. Column x is derived from real
    /// glyph advances (G2); on an RTL line the logical start sits at the right
    /// edge, mirroring `apply_motion`'s Left/Right semantics.
    /// Y is the *real* visual `line_y` from the editor's shaped cosmic buffer
    /// (G16 -- matches the paragraph layout, not `cursor_line as f32 * 1.2`).
    pub(crate) fn cursor_position(&self) -> Point {
        let x = self.line_visual_x(self.cursor_line, self.cursor_col);
        // Real visual-line y from the wrapped buffer (G16): fall back to the
        // logical index * line height only when the buffer cannot place us
        // (empty text, zero bounds, or a line the shaper skipped).
        let line_h = self.size.0 * 1.2;
        let byte = self.line_col_to_byte(self.cursor_line, self.cursor_col);
        let y = self
            .visual_runs()
            .into_iter()
            .find(|r| r.byte_start <= byte && byte <= r.byte_end)
            .map(|r| r.line_y)
            .unwrap_or(self.cursor_line as f32 * line_h);
        Point::new(x, y)
    }

    /// Persistent wrapped cosmic buffer for the full editor text (G16).
    ///
    /// Mirrors `paragraph::shaped()` byte-for-byte: same shared
    /// `cm_font_system()`, same `attrs_for` mapping, same wrap selected from
    /// [`self.wrapping`], sized to the editor bounds and shaped lazily. Only a
    /// `version` bump (text/font/size change) or a `bounds` change triggers a
    /// re-layout; steady-state queries are ~0 us (cosmic `needs_shape` short-circuit).
    fn shaped_wrap(&self) -> (MutexGuard<'static, FontSystem>, MutexGuard<'_, Buffer>) {
        let mut fs = cm_font_system().lock().unwrap_or_else(|e| e.into_inner());
        let mut buf = self
            .wrap_buf
            .get_or_init(|| {
                let mut b = Buffer::new(
                    &mut fs,
                    Metrics::new(self.size.0.max(1.0), self.size.0 * 1.2),
                );
                b.set_size(Some(self.bounds.width), Some(self.bounds.height));
                b.set_wrap(match self.wrapping {
                    Wrapping::Word => CosmWrap::Word,
                    Wrapping::Glyph => CosmWrap::Glyph,
                    Wrapping::WordOrGlyph => CosmWrap::WordOrGlyph,
                    Wrapping::None => CosmWrap::None,
                });
                b.set_text(
                    &self.text,
                    &attrs_for(self.font),
                    CosmShaping::Advanced,
                    None,
                );
                Mutex::new(b)
            })
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        if self.shaped_version.get() != self.version
            || self.shaped_bounds.get() != Some(self.bounds)
            || self.shaped_gen.get() != bitras_fonts::version()
        {
            buf.set_size(Some(self.bounds.width), Some(self.bounds.height));
            buf.set_text(
                &self.text,
                &attrs_for(self.font),
                CosmShaping::Advanced,
                None,
            );
            buf.shape_until_scroll(&mut fs, false);
            self.shaped_version.set(self.version);
            self.shaped_bounds.set(Some(self.bounds));
            self.shaped_gen.set(bitras_fonts::version());
        }
        (fs, buf)
    }

    /// Real visual lines (order top-to-bottom) of the editor text at the
    /// current version/bounds, from the shared cosmic buffer's `layout_runs`
    /// (G16). Each entry carries the actual baseline `line_y` and the byte
    /// range it covers, so cursor placement and Up/Down use true wrapped
    /// geometry instead of the `cursor_line as f32 * line_h` estimate.
    fn visual_runs(&self) -> Vec<VisualRun> {
        let (_fs, buf) = self.shaped_wrap();
        let mut runs = Vec::new();
        for run in buf.layout_runs() {
            // A visual line's byte coverage = first glyph start .. last glyph
            // end; empty wrapped stubs (no glyphs) contribute nothing to the
            // cursor mapping but do advance the layout's running y.
            let byte_start = run.glyphs.first().map(|g| g.start).unwrap_or(0);
            let byte_end = run.glyphs.last().map(|g| g.end).unwrap_or(byte_start);
            runs.push(VisualRun {
                line_y: run.line_y,
                byte_start,
                byte_end,
            });
        }
        runs
    }

    /// Move the cursor by one *visual* line (Up/Down, wrapped-aware), driving
    /// the shared wrapped cosmic buffer's `cursor_motion` (G16). This keeps the
    /// horizontal target (`cursor_x`) across wrapped fragments, exactly like
    /// the reference iced editor's `Action::Motion`, and maps the resulting
    /// cosmic position back onto our (line, grapheme-column) model.
    ///
    /// N-aff: `incoming` feeds cosmic's `LayoutCursor` identity check (without
    /// the true incoming affinity a boundary Up/Down can report "no move" and
    /// stall); the resulting cursor's affinity is stored for the next motion.
    fn move_visual_line(&mut self, motion: cosmic_text::Motion, incoming: Affinity) {
        let byte = self.line_col_to_byte(self.cursor_line, self.cursor_col);
        let (line, index) = byte_to_line_index(&self.text, byte);
        let cursor = cosmic_text::Cursor::new_with_affinity(line, index, incoming);
        let target = {
            let (mut fs, mut buf) = self.shaped_wrap();
            buf.cursor_motion(&mut fs, cursor, None, motion)
                .map(|(cursor, _)| cursor)
        };
        if let Some(target) = target {
            let max_line = self.line_count().saturating_sub(1);
            let line = target.line.min(max_line);
            let text = self.line_text(line);
            let max_col = self.line_grapheme_count(line);
            self.cursor_col = grapheme_byte_col(text, target.index).min(max_col);
            self.cursor_line = line;
            self.cursor_affinity = target.affinity;
        }
    }

    /// Ensure the geometry cache for `line` is measured at the current version.
    fn ensure_geometry(&self, line: usize) {
        let mut g = self.geom.borrow_mut();
        if g.version == self.version
            && g.measured_line == Some(line)
            && g.line_widths
                .get(line)
                .copied()
                .is_some_and(|w| !w.is_nan())
        {
            return;
        }
        let text = self.text.lines().nth(line).unwrap_or("").to_string();
        let (w, advances) = measure_line(&text, self.font, self.size.0);
        let line_count = self.text.lines().count().max(1);
        g.line_widths.resize(line_count, f32::NAN);
        // Prefixes are indexed by GRAPHEME cluster (G3) so a column aliases the
        // same cluster boundary; `measure_line` advances are per-scalar and get
        // summed inside each cluster.
        let mut prefixes = Vec::with_capacity(text.graphemes(true).count() + 1);
        prefixes.push(0.0);
        let mut scalar = 0usize;
        let mut acc = 0.0f32;
        for cluster in text.graphemes(true) {
            let advance: f32 = cluster
                .chars()
                .map(|_| advances.get(scalar).copied().unwrap_or(0.0))
                .sum();
            scalar += cluster.chars().count();
            acc += advance;
            prefixes.push(acc);
        }
        if w <= 0.0 && !text.is_empty() {
            // Fallback (missing/failed shaping): keep the historical estimate so
            // the editor stays usable; never produces visual x below real text.
            let char_w = self.size.0 * 0.6;
            let graphemes = text.graphemes(true).count();
            g.line_widths[line] = graphemes as f32 * char_w;
            for (i, p) in prefixes.iter_mut().enumerate().skip(1) {
                *p = i as f32 * char_w;
            }
        } else {
            g.line_widths[line] = w;
        }
        g.cur_prefixes = prefixes;
        g.measured_line = Some(line);
        g.version = self.version;
    }

    /// Measured width (px) of `line` at the current version (G2).
    pub(crate) fn line_visual_width(&self, line: usize) -> f32 {
        self.ensure_geometry(line);
        self.geom
            .borrow()
            .line_widths
            .get(line)
            .copied()
            .unwrap_or(0.0)
    }

    /// Visual x (editor-local) of the logical boundary at column `col` on
    /// `line`. LTR: prefix advance; RTL: mirrored from the right edge (matching
    /// the existing whole-line RTL movement model; bidi mixing stays the
    /// renderer's `TextDirection::Auto` domain).
    pub(crate) fn line_visual_x(&self, line: usize, col: usize) -> f32 {
        self.ensure_geometry(line);
        let g = self.geom.borrow();
        let prefix = g
            .cur_prefixes
            .get(col)
            .copied()
            .unwrap_or(g.cur_prefixes.last().copied().unwrap_or(0.0));
        let width = g.line_widths.get(line).copied().unwrap_or(0.0);
        if self.line_is_rtl(line) {
            (width - prefix).max(0.0)
        } else {
            prefix
        }
    }

    /// Widest measured line width (estimate fallback when shaping is empty).
    pub(crate) fn max_line_width(&self) -> f32 {
        let mut w = 0.0f32;
        for i in 0..self.line_count() {
            w = w.max(self.line_visual_width(i));
        }
        if w <= 0.0 {
            let char_w = self.size.0 * 0.6;
            w = self
                .text
                .lines()
                .map(|l| l.graphemes(true).count() as f32 * char_w)
                .fold(0.0f32, f32::max);
        }
        w
    }

    /// Drop cached measurements (called on font/size/line-height changes).
    pub(crate) fn invalidate_geometry(&mut self) {
        self.version += 1;
    }

    pub(crate) fn line_count(&self) -> usize {
        self.text.chars().filter(|&c| c == '\n').count() + 1
    }

    fn line_text(&self, line_idx: usize) -> &str {
        self.text.lines().nth(line_idx).unwrap_or("")
    }

    /// Number of grapheme clusters on `line` (G3): combining marks, ZWJ
    /// sequences and flags are single editing units for the cursor columns.
    pub(crate) fn line_grapheme_count(&self, line_idx: usize) -> usize {
        self.line_text(line_idx).graphemes(true).count()
    }

    /// Heuristic base direction: the first strong character decides. Arabic +
    /// other RTL scripts return true; Latin returns false; empty stays LTR.
    fn line_is_rtl(&self, line_idx: usize) -> bool {
        self.line_text(line_idx)
            .chars()
            .find(|c| c.is_alphabetic() || c.is_numeric() || ('\u{06F0}'..='\u{06F9}').contains(c))
            .map(|c| {
                ('\u{0590}'..='\u{08FF}').contains(&c)
                    || ('\u{FB1D}'..='\u{FDFF}').contains(&c)
                    || ('\u{FE70}'..='\u{FEFF}').contains(&c)
            })
            .unwrap_or(false)
    }

    fn move_prev(&mut self) {
        if self.cursor_col > 0 {
            self.cursor_col -= 1;
        } else if self.cursor_line > 0 {
            self.cursor_line -= 1;
            self.cursor_col = self.line_grapheme_count(self.cursor_line);
        }
    }

    fn move_next(&mut self) {
        let col_count = self.line_grapheme_count(self.cursor_line);
        if self.cursor_col < col_count {
            self.cursor_col += 1;
        } else if self.cursor_line < self.line_count().saturating_sub(1) {
            self.cursor_line += 1;
            self.cursor_col = 0;
        }
    }

    /// Jump to the start of the previous word (UAX #29 `unicode_word_indices`).
    fn word_prev(&mut self) {
        if self.cursor_col == 0 {
            if self.cursor_line > 0 {
                self.cursor_line -= 1;
                self.cursor_col = self.line_grapheme_count(self.cursor_line);
            }
            return;
        }
        let line = self.line_text(self.cursor_line);
        let cursor_byte = grapheme_col_byte(line, self.cursor_col);
        // The word starting strictly before the cursor is the target: a cursor
        // inside a word lands on its start, one past a word lands on the start
        // of the previous word (whitespace/punctuation is skipped).
        let target = line
            .unicode_word_indices()
            .rev()
            .find(|(start, _)| *start < cursor_byte)
            .map(|(start, _)| start);
        self.cursor_col = target.map(|b| grapheme_byte_col(line, b)).unwrap_or(0);
    }

    /// Jump to the end of the current word, or to the start of the next one
    /// (UAX #29). Wraps to the next line only past the end of the last one.
    fn word_next(&mut self) {
        let line = self.line_text(self.cursor_line);
        let cursor_byte = grapheme_col_byte(line, self.cursor_col);
        let col_count = self.line_grapheme_count(self.cursor_line);
        let mut target = None;
        for (start, word) in line.unicode_word_indices() {
            if cursor_byte >= start && cursor_byte < start + word.len() {
                // Inside (or at the start of) this word -> its end.
                target = Some(start + word.len());
                break;
            }
            if start > cursor_byte {
                // Between words (whitespace/punctuation) -> next word start.
                target = Some(start);
                break;
            }
        }
        match target {
            Some(byte) => self.cursor_col = grapheme_byte_col(line, byte).min(col_count),
            None => {
                if self.cursor_line < self.line_count().saturating_sub(1) {
                    self.cursor_line += 1;
                    self.cursor_col = 0;
                } else {
                    self.cursor_col = col_count;
                }
            }
        }
    }

    pub(crate) fn clear_selection(&mut self) {
        self.select_line = None;
        self.select_col = None;
    }

    pub(crate) fn apply_motion(&mut self, motion: Motion) {
        // N-aff: manual motions reset affinity (`Cursor::new` default = prior
        // behavior); Up/Down thread the stored value through `cursor_motion`
        // instead, so capture it before the reset.
        let incoming = self.cursor_affinity;
        self.cursor_affinity = Affinity::Before;
        match motion {
            Motion::Left => {
                // Logical motion: on an RTL line, visual left advances
                // towards the logical end of the text.
                if self.line_is_rtl(self.cursor_line) {
                    self.move_next();
                } else {
                    self.move_prev();
                }
            }
            Motion::Right => {
                if self.line_is_rtl(self.cursor_line) {
                    self.move_prev();
                } else {
                    self.move_next();
                }
            }
            Motion::Up => {
                self.move_visual_line(cosmic_text::Motion::Up, incoming);
            }
            Motion::Down => {
                self.move_visual_line(cosmic_text::Motion::Down, incoming);
            }
            Motion::Home => self.cursor_col = 0,
            Motion::End => self.cursor_col = self.line_grapheme_count(self.cursor_line),
            Motion::DocumentStart => {
                self.cursor_line = 0;
                self.cursor_col = 0;
            }
            Motion::DocumentEnd => {
                self.cursor_line = self.line_count().saturating_sub(1);
                self.cursor_col = self.line_grapheme_count(self.cursor_line);
            }
            Motion::WordLeft => {
                if self.line_is_rtl(self.cursor_line) {
                    self.word_next();
                } else {
                    self.word_prev();
                }
            }
            Motion::WordRight => {
                if self.line_is_rtl(self.cursor_line) {
                    self.word_prev();
                } else {
                    self.word_next();
                }
            }
            Motion::PageUp => {
                // Approximate: move up by visible lines (use 20 as default)
                let visible = (self.bounds.height / (self.size.0 * 1.2)).max(1.0) as usize;
                self.cursor_line = self.cursor_line.saturating_sub(visible);
                let max_col = self.line_grapheme_count(self.cursor_line);
                self.cursor_col = self.cursor_col.min(max_col);
            }
            Motion::PageDown => {
                let visible = (self.bounds.height / (self.size.0 * 1.2)).max(1.0) as usize;
                let max_line = self.line_count().saturating_sub(1);
                self.cursor_line = (self.cursor_line + visible).min(max_line);
                let max_col = self.line_grapheme_count(self.cursor_line);
                self.cursor_col = self.cursor_col.min(max_col);
            }
        }
    }

    pub(crate) fn apply_edit(&mut self, edit: editor::Edit) {
        // Delete selected text first if there's a selection. Backspace/Delete
        // are fully consumed by that deletion: falling through would remove
        // one extra grapheme after the selection (verified defect).
        if self.select_line.is_some() {
            self.delete_selection();
            if matches!(
                edit,
                editor::Edit::Backspace
                    | editor::Edit::BackspaceWord
                    | editor::Edit::BackspaceLine
                    | editor::Edit::Delete
                    | editor::Edit::DeleteWord
                    | editor::Edit::DeleteLine
            ) {
                return;
            }
        }

        match edit {
            editor::Edit::Insert(c) => {
                let byte_pos = self.line_col_to_byte(self.cursor_line, self.cursor_col);
                self.text.insert(byte_pos, c);
                self.cursor_col += 1;
            }
            editor::Edit::Backspace => {
                if self.cursor_col > 0 {
                    // Remove the grapheme cluster before the cursor (G3).
                    let byte_pos = self.line_col_to_byte(self.cursor_line, self.cursor_col);
                    let prev = self.line_col_to_byte(self.cursor_line, self.cursor_col - 1);
                    self.text.replace_range(prev..byte_pos, "");
                    self.cursor_col -= 1;
                } else if self.cursor_line > 0 {
                    let prev_line_len = self.line_grapheme_count(self.cursor_line - 1);
                    let byte_pos = self.line_col_to_byte(self.cursor_line, 0);
                    let prev_byte_pos = self.line_col_to_byte(self.cursor_line - 1, prev_line_len);
                    // Remove the newline between lines
                    self.text.replace_range(prev_byte_pos..byte_pos, "");
                    self.cursor_line -= 1;
                    self.cursor_col = prev_line_len;
                }
            }
            editor::Edit::BackspaceWord => {
                if self.cursor_col == 0 {
                    // At a line start, the previous word ends at the newline:
                    // join with the previous line like a plain Backspace.
                    self.apply_edit(editor::Edit::Backspace);
                } else {
                    let line_text = self.line_text(self.cursor_line).to_string();
                    let cursor_byte = grapheme_col_byte(&line_text, self.cursor_col);
                    let start_byte = line_text[..cursor_byte]
                        .unicode_word_indices()
                        .rev()
                        .map(|(start, _)| start)
                        .find(|&start| start < cursor_byte)
                        .unwrap_or(0);
                    let start_col = grapheme_byte_col(&line_text, start_byte);
                    let line_start = self.line_col_to_byte(self.cursor_line, 0);
                    self.text
                        .replace_range(line_start + start_byte..line_start + cursor_byte, "");
                    self.cursor_col = start_col;
                }
            }
            editor::Edit::BackspaceLine => {
                if self.cursor_col > 0 {
                    let line_start = self.line_col_to_byte(self.cursor_line, 0);
                    let cursor = self.line_col_to_byte(self.cursor_line, self.cursor_col);
                    self.text.replace_range(line_start..cursor, "");
                    self.cursor_col = 0;
                } else {
                    self.apply_edit(editor::Edit::Backspace);
                }
            }
            editor::Edit::Delete => {
                // Remove the grapheme cluster under/after the cursor (G3).
                let byte_pos = self.line_col_to_byte(self.cursor_line, self.cursor_col);
                if byte_pos < self.text.len() {
                    let next = self.line_col_to_byte(self.cursor_line, self.cursor_col + 1);
                    if next > byte_pos {
                        self.text.replace_range(byte_pos..next, "");
                    } else {
                        // End of a non-final line: remove the newline itself.
                        let newline = byte_pos + 1;
                        self.text.replace_range(byte_pos..newline, "");
                    }
                }
            }
            editor::Edit::DeleteWord => {
                let line_text = self.line_text(self.cursor_line).to_string();
                let cursor_byte = grapheme_col_byte(&line_text, self.cursor_col);
                let end_byte = line_text
                    .unicode_word_indices()
                    .map(|(start, word)| start + word.len())
                    .find(|&end| end > cursor_byte)
                    .unwrap_or(line_text.len());
                let line_start = self.line_col_to_byte(self.cursor_line, 0);
                if end_byte > cursor_byte {
                    self.text
                        .replace_range(line_start + cursor_byte..line_start + end_byte, "");
                } else if self.cursor_line + 1 < self.line_count() {
                    // At the end of a non-final line: join the next line.
                    let newline = line_start + cursor_byte;
                    self.text.replace_range(newline..newline + 1, "");
                }
            }
            editor::Edit::DeleteLine => {
                let line_text = self.line_text(self.cursor_line).to_string();
                let cursor_byte = grapheme_col_byte(&line_text, self.cursor_col);
                let line_start = self.line_col_to_byte(self.cursor_line, 0);
                if cursor_byte < line_text.len() {
                    self.text
                        .replace_range(line_start + cursor_byte..line_start + line_text.len(), "");
                } else if self.cursor_line + 1 < self.line_count() {
                    let newline = line_start + cursor_byte;
                    self.text.replace_range(newline..newline + 1, "");
                }
            }
            editor::Edit::Enter => {
                let byte_pos = self.line_col_to_byte(self.cursor_line, self.cursor_col);
                self.text.insert(byte_pos, '\n');
                self.cursor_line += 1;
                self.cursor_col = 0;
            }
            editor::Edit::Paste(ref s) => {
                let byte_pos = self.line_col_to_byte(self.cursor_line, self.cursor_col);
                self.text.insert_str(byte_pos, s);
                // Advance cursor by pasted content
                let lines: Vec<&str> = s.lines().collect();
                if lines.len() <= 1 {
                    self.cursor_col += s.graphemes(true).count();
                } else {
                    self.cursor_line += lines.len() - 1;
                    self.cursor_col = lines.last().map(|l| l.graphemes(true).count()).unwrap_or(0);
                }
            }
            editor::Edit::Indent => {
                let byte_pos = self.line_col_to_byte(self.cursor_line, self.cursor_col);
                self.text.insert_str(byte_pos, "    ");
                self.cursor_col += 4;
            }
            editor::Edit::Unindent => {
                // Remove up to 4 leading spaces from current line
                let line_text: String = self
                    .text
                    .lines()
                    .nth(self.cursor_line)
                    .unwrap_or("")
                    .to_string();
                let spaces = line_text.chars().take_while(|&c| c == ' ').count().min(4);
                if spaces > 0 {
                    let start = self.line_col_to_byte(self.cursor_line, 0);
                    let end = self.line_col_to_byte(self.cursor_line, spaces);
                    self.text.replace_range(start..end, "");
                    self.cursor_col = self.cursor_col.saturating_sub(spaces);
                }
            }
            editor::Edit::Undo | editor::Edit::Redo => {
                // The Bitras editor keeps no undo history yet (iced 0.14 had
                // no Undo/Redo actions); accepting the input as a no-op is
                // safer than corrupting text.
            }
        }
        // Text, font or size may have changed: invalidate the measured cache.
        // N-aff: mutation invalidates the captured visual side -> reset.
        self.cursor_affinity = Affinity::Before;
        self.version += 1;
    }

    pub(crate) fn delete_selection(&mut self) {
        let sel_line = self.select_line.unwrap_or(self.cursor_line);
        let sel_col = self.select_col.unwrap_or(self.cursor_col);

        let (start_line, start_col, end_line, end_col) =
            if (sel_line, sel_col) <= (self.cursor_line, self.cursor_col) {
                (sel_line, sel_col, self.cursor_line, self.cursor_col)
            } else {
                (self.cursor_line, self.cursor_col, sel_line, sel_col)
            };

        let start_byte = self.line_col_to_byte(start_line, start_col);
        let end_byte = self.line_col_to_byte(end_line, end_col);
        self.text.replace_range(start_byte..end_byte, "");
        self.cursor_line = start_line;
        self.cursor_col = start_col;
        self.cursor_affinity = Affinity::Before;
        self.clear_selection();
    }

    /// Text covered by the current selection anchor..cursor (G17), or `None`
    /// when there is no selection. Mirrors the reference `copy_selection`:
    /// same start/end ordering as [`delete_selection`], lines joined by the
    /// `\n` already stored in [`text`](Self::text).
    pub(crate) fn selected_text(&self) -> Option<String> {
        let sel_line = self.select_line?;
        let sel_col = self.select_col.unwrap_or(self.cursor_col);

        let (start_line, start_col, end_line, end_col) =
            if (sel_line, sel_col) <= (self.cursor_line, self.cursor_col) {
                (sel_line, sel_col, self.cursor_line, self.cursor_col)
            } else {
                (self.cursor_line, self.cursor_col, sel_line, sel_col)
            };

        let start_byte = self.line_col_to_byte(start_line, start_col);
        let end_byte = self.line_col_to_byte(end_line, end_col);
        Some(self.text[start_byte..end_byte].to_string())
    }

    /// Select the word under the cursor (G17), mirroring cosmic-text's
    /// `Selection::Word` rule byte-for-byte: the anchor moves to the largest
    /// UAX #29 word start strictly before the cursor (else line start), the
    /// cursor to the smallest word end strictly after it (else line end).
    pub(crate) fn select_word(&mut self) {
        let line = self.cursor_line;
        let (anchor_col, cursor_col) = {
            let text = self.line_text(line);
            let max_col = self.line_grapheme_count(line);
            let cursor_byte = grapheme_col_byte(text, self.cursor_col);
            let start_byte = text
                .unicode_word_indices()
                .rev()
                .map(|(start, _)| start)
                .find(|&start| start < cursor_byte)
                .unwrap_or(0);
            let end_byte = text
                .unicode_word_indices()
                .map(|(start, word)| start + word.len())
                .find(|&end| end > cursor_byte)
                .unwrap_or(text.len());
            (
                grapheme_byte_col(text, start_byte),
                grapheme_byte_col(text, end_byte).min(max_col),
            )
        };
        self.select_line = Some(line);
        self.select_col = Some(anchor_col);
        self.cursor_col = cursor_col;
        self.cursor_affinity = Affinity::Before;
    }

    /// Select the whole logical line under the cursor (G17), mirroring
    /// cosmic-text's `Selection::Line` for a collapsed cursor. Anchor at line
    /// start (same direction convention as `SelectAll` in the trait impl).
    pub(crate) fn select_line(&mut self) {
        let line = self.cursor_line;
        self.select_line = Some(line);
        self.select_col = Some(0);
        self.cursor_col = self.line_grapheme_count(line);
        self.cursor_affinity = Affinity::Before;
    }

    /// Map a (line, grapheme-column) to a byte offset inside [`BitrasEditor::text`].
    /// Columns count grapheme clusters (G3): combining marks / ZWJ sequences /
    /// flags form single editing units.
    pub(crate) fn line_col_to_byte(&self, line: usize, col: usize) -> usize {
        let mut offset = 0;
        for (i, l) in self.text.split('\n').enumerate() {
            if i == line {
                return offset + grapheme_col_byte(l, col);
            }
            offset += l.len() + 1; // +1 for '\n'
        }
        self.text.len()
    }

    pub(crate) fn move_to_point(&mut self, point: Point) {
        let line_h = self.size.0 * 1.2;
        self.cursor_line = (point.y / line_h).max(0.0) as usize;
        self.cursor_line = self.cursor_line.min(self.line_count().saturating_sub(1));
        let line = self.cursor_line;
        self.ensure_geometry(line);
        let max_col = self.line_grapheme_count(line);
        let width = self.line_visual_width(line);
        // RTL lines are measured left-to-right; the click x is mirrored so the
        // nearest-column search runs in the same logical order as the editor.
        let x = if self.line_is_rtl(line) {
            width - point.x
        } else {
            point.x
        };
        let x = x.max(0.0);
        let g = self.geom.borrow();
        let mut col = 0usize;
        let mut best = f32::INFINITY;
        for (i, p) in g.cur_prefixes.iter().enumerate().take(max_col + 1) {
            let d = (p - x).abs();
            if d < best {
                best = d;
                col = i;
            }
        }
        self.cursor_col = col.min(max_col);
        drop(g);
        // N-aff: capture the clicked visual side from the shared buffer's hit
        // (same origin frame as the mapping above). The (line, col) mapping is
        // untouched; only the affinity feeds the next Up/Down. On a miss (e.g.
        // empty text) the previous affinity is kept.
        let hit_affinity = {
            let (_fs, buf) = self.shaped_wrap();
            buf.hit(point.x, point.y).map(|hit| hit.affinity)
        };
        if let Some(affinity) = hit_affinity {
            self.cursor_affinity = affinity;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_core::text::editor::Editor;

    fn editor_with(text: &str) -> BitrasEditor {
        BitrasEditor {
            text: text.to_string(),
            ..Default::default()
        }
    }

    fn select_middle(e: &mut BitrasEditor) {
        // Anchor at col 3, cursor at col 7: selects "lo w" in "hello world".
        e.select_line = Some(0);
        e.select_col = Some(3);
        e.cursor_line = 0;
        e.cursor_col = 7;
    }

    #[test]
    fn backspace_with_selection_removes_only_the_selection() {
        let mut e = editor_with("hello world");
        select_middle(&mut e);
        e.apply_edit(editor::Edit::Backspace);
        // Old bug: selection deleted, then one more grapheme before the
        // cursor ('l') was removed too -> "heorld".
        assert_eq!(e.text, "helorld");
        assert_eq!((e.cursor_line, e.cursor_col), (0, 3));
        assert!(e.select_line.is_none());
    }

    #[test]
    fn delete_with_selection_removes_only_the_selection() {
        let mut e = editor_with("hello world");
        select_middle(&mut e);
        e.apply_edit(editor::Edit::Delete);
        // Old bug: the grapheme after the cursor ('o') was removed too.
        assert_eq!(e.text, "helorld");
        assert_eq!((e.cursor_line, e.cursor_col), (0, 3));
    }

    #[test]
    fn insert_with_selection_still_replaces_it() {
        let mut e = editor_with("hello world");
        select_middle(&mut e);
        e.apply_edit(editor::Edit::Insert('X'));
        assert_eq!(e.text, "helXorld");
        assert_eq!((e.cursor_line, e.cursor_col), (0, 4));
    }

    #[test]
    fn test_interleave_typing_and_clicks_never_panics() {
        use iced_core::Point;
        let mut e = editor_with("hello\nمرحبا\nworld");
        let ops = [
            (12.0, 4.0),
            (200.0, 4.0),
            (-30.0, 4.0),
            (5.0, 400.0),
            (5.0, -20.0),
            (3.0, 16.0),
            (60.0, 16.0),
            (8.0, 28.0),
        ];
        for round in 0..25 {
            for &(x, y) in &ops {
                e.move_to_point(Point::new(x + round as f32, y));
                e.apply_edit(editor::Edit::Insert('x'));
                e.apply_edit(editor::Edit::Backspace);
                e.apply_edit(editor::Edit::Delete);
                assert!(
                    e.cursor_line < e.line_count(),
                    "cursor line out of range after click ({x},{y})"
                );
                assert!(
                    e.cursor_col <= e.line_grapheme_count(e.cursor_line),
                    "cursor col out of range after click ({x},{y})"
                );
            }
            e.apply_edit(editor::Edit::Enter);
        }
        assert!(e.line_count() >= 1);
        assert!(e.cursor_line < e.line_count());
        assert!(e.cursor_col <= e.line_grapheme_count(e.cursor_line));
    }

    #[test]
    fn test_motion_home_end_left_right() {
        let mut e = editor_with("hello");
        e.apply_motion(Motion::End);
        assert_eq!(e.cursor_col, 5);
        e.apply_motion(Motion::Left);
        assert_eq!(e.cursor_col, 4);
        e.apply_motion(Motion::Home);
        assert_eq!(e.cursor_col, 0);
        e.apply_motion(Motion::Left);
        assert_eq!((e.cursor_line, e.cursor_col), (0, 0));
        e.apply_motion(Motion::Right);
        assert_eq!(e.cursor_col, 1);
    }

    #[test]
    fn test_motion_document_start_end() {
        let mut e = editor_with("ab\ncdef\nz");
        e.apply_motion(Motion::DocumentEnd);
        assert_eq!((e.cursor_line, e.cursor_col), (2, 1));
        e.apply_motion(Motion::DocumentStart);
        assert_eq!((e.cursor_line, e.cursor_col), (0, 0));
    }

    #[test]
    fn test_cursor_position_uses_real_advances() {
        // Four wide Latin glyphs at 16px must advance further than the old
        // 0.6em/char estimate (4 * 9.6 = 38.4) -- cursor sits at the real
        // shaped boundary, and col 0 is anchored at x = 0.
        let mut e = editor_with("WWWW");
        e.size = Pixels(16.0);
        e.apply_motion(Motion::End);
        let x_end = e.cursor_position().x;
        e.apply_motion(Motion::Home);
        assert_eq!(e.cursor_position().x, 0.0);
        assert!(
            x_end > 40.0,
            "cursor x should exceed the 0.6em estimate for wide glyphs, got {x_end}"
        );
        // Per-column boundaries are monotonic and non-degenerate.
        e.apply_motion(Motion::End);
        let w = e.line_visual_width(0);
        assert!(
            (x_end - w).abs() < 1.0,
            "cursor at end-of-line must touch the measured line width"
        );
    }

    #[test]
    fn test_move_to_point_hits_shaped_boundaries() {
        // Clicking the midpoint of each glyph cell must land on that column.
        let mut e = editor_with("abcdef");
        e.size = Pixels(16.0);
        for col in 0..6 {
            let a = e.line_visual_x(0, col);
            let b = e.line_visual_x(0, col + 1);
            // Nearest-prefix mapping: below the boundary midpoint the click
            // belongs to this column, above it to the next (clamped at the
            // line end). The exact midpoint is equidistant, so floating-point
            // noise -- not the mapping -- used to decide it (it flipped with the
            // face order in D-016); 25%/75% keeps both sides unambiguous.
            e.move_to_point(Point::new(a + (b - a) * 0.25, 2.0));
            assert_eq!(e.cursor_col, col, "25% click should hit col {col}");
            e.move_to_point(Point::new(a + (b - a) * 0.75, 2.0));
            assert_eq!(
                e.cursor_col,
                (col + 1).min(6),
                "75% click should hit the next column after {col}"
            );
        }
        // Far right of the line clamps to the last boundary (no overflow).
        e.move_to_point(Point::new(1e5, 2.0));
        assert_eq!(e.cursor_col, 6);
    }

    #[test]
    fn test_rtl_cursor_mirrors_right_edge() {
        // RTL line: logical start (col 0) sits at the right edge; advancing a
        // column moves left, in the same mirroring as apply_motion.
        let mut e = editor_with("مرحبا");
        e.size = Pixels(16.0);
        let w = e.line_visual_width(0);
        assert!(w > 0.0, "arabic line must measure a positive width");
        assert!(
            (e.line_visual_x(0, 0) - w).abs() < 1.0,
            "col 0 on RTL must sit at the right edge"
        );
        assert!(
            e.line_visual_x(0, 2) < e.line_visual_x(0, 0),
            "advancing a column on RTL moves the caret left"
        );
    }

    #[test]
    fn test_min_bounds_uses_real_width() {
        let e = editor_with("WWWW");
        let size = e.min_bounds();
        assert!(
            size.width > 4.0 * 16.0 * 0.6,
            "min_bounds must reflect real glyph advances, not the estimate"
        );
        assert_eq!(size.height, 16.0 * 1.2);
    }

    #[test]
    fn test_edit_invalidates_geometry_cache() {
        let mut e = editor_with("iiii");
        e.size = Pixels(16.0);
        e.apply_motion(Motion::End);
        let before = e.cursor_position().x;
        e.apply_motion(Motion::Home);
        e.apply_edit(editor::Edit::Insert('W')); // now "Wiii"
        e.apply_motion(Motion::End);
        let after = e.cursor_position().x;
        assert!(
            after > before + 2.0,
            "a wide glyph inserted mid-line must move the caret: before={before} after={after}"
        );
    }

    #[test]
    fn test_motion_rtl_line_mirrors_left_right() {
        // "مرحبا" is 5 Arabic chars laid out RTL: the logical start sits at the
        // visual right edge, so visual Left must advance the logical cursor
        // forward and visual Right must retreat it.
        let mut e = editor_with("مرحبا");
        assert_eq!(e.cursor_col, 0);
        e.apply_motion(Motion::Left);
        assert_eq!(
            e.cursor_col, 1,
            "visual Left on RTL should advance the logical cursor"
        );
        e.apply_motion(Motion::Left);
        assert_eq!(e.cursor_col, 2);
        e.apply_motion(Motion::Right);
        assert_eq!(
            e.cursor_col, 1,
            "visual Right on RTL should retreat the logical cursor"
        );
        // LTR lines keep their previous semantics.
        let mut l = editor_with("hello");
        l.apply_motion(Motion::Left);
        assert_eq!(l.cursor_col, 0, "visual Left at LTR start is a no-op");
        l.apply_motion(Motion::Right);
        assert_eq!(l.cursor_col, 1);
    }

    /// T1: RTL line detection + char-based (not byte-based) cursor limits.
    #[test]
    fn editor_rtl_cursor() {
        assert!(
            editor_with("مرحبا").line_is_rtl(0),
            "arabic line must detect RTL"
        );
        assert!(
            !editor_with("hello").line_is_rtl(0),
            "latin line must not detect RTL"
        );
        let mut e = editor_with("مرحبا");
        e.apply_motion(Motion::End);
        assert_eq!(
            e.cursor_col, 5,
            "End on arabic line = 5 chars, not 10 bytes"
        );
        e.apply_motion(Motion::Home);
        assert_eq!(e.cursor_col, 0);
    }

    /// G3: a base + combining mark is ONE grapheme cluster for editing.
    #[test]
    fn test_grapheme_cluster_motion_and_delete() {
        let mut e = editor_with("cafe\u{301}x");
        assert_eq!(e.line_grapheme_count(0), 5, "c a f e+´ x = 5 clusters");
        e.apply_motion(Motion::End);
        assert_eq!(e.cursor_col, 5);
        e.apply_motion(Motion::Left);
        assert_eq!(e.cursor_col, 4, "a single Left must skip the whole cluster");
        e.apply_edit(editor::Edit::Backspace);
        assert_eq!(
            e.text, "cafx",
            "backspace deletes the whole e+combining-mark"
        );
        let mut d = editor_with("cafe\u{301}x");
        d.apply_motion(Motion::End);
        d.apply_motion(Motion::Left);
        d.apply_edit(editor::Edit::Delete);
        assert_eq!(
            d.text, "cafe\u{301}",
            "delete after cursor removes one cluster"
        );
    }

    /// G3: a ZWJ family emoji is a single cluster despite 5 scalar values.
    #[test]
    fn test_zwj_sequence_is_one_cluster() {
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let mut e = editor_with(&format!("{family}x"));
        assert_eq!(e.line_grapheme_count(0), 2, "family + x = 2 clusters");
        e.apply_motion(Motion::End);
        assert_eq!(e.cursor_col, 2);
        e.apply_motion(Motion::Left);
        assert_eq!(e.cursor_col, 1, "Left jumps the whole ZWJ family");
        e.apply_edit(editor::Edit::Backspace);
        assert_eq!(e.text, "x");
    }

    /// G3: word motion follows UAX #29 (punct/space skipped, words on
    /// alphanumeric runs), not naive whitespace splitting.
    #[test]
    fn test_word_motion_uax29() {
        let mut e = editor_with("Hello, world! foo");
        let go = |e: &mut BitrasEditor, m: Motion| {
            e.apply_motion(m);
            (e.cursor_line, e.cursor_col)
        };
        assert_eq!(go(&mut e, Motion::WordRight), (0, 5), "first word end");
        assert_eq!(
            go(&mut e, Motion::WordRight),
            (0, 7),
            "skip comma+space to world"
        );
        assert_eq!(go(&mut e, Motion::WordRight), (0, 12), "world end");
        assert_eq!(
            go(&mut e, Motion::WordRight),
            (0, 14),
            "skip ! and space to foo"
        );
        assert_eq!(go(&mut e, Motion::End), (0, 17));
        assert_eq!(
            go(&mut e, Motion::WordLeft),
            (0, 14),
            "foo start (punct skipped)"
        );
        assert_eq!(go(&mut e, Motion::WordLeft), (0, 7), "world start");
        assert_eq!(go(&mut e, Motion::WordLeft), (0, 0), "hello start");
        assert_eq!(go(&mut e, Motion::WordLeft), (0, 0), "no-op at start");
    }

    /// G3: selection deletion spans full clusters (combining mark included).
    #[test]
    fn test_selection_delete_at_grapheme_boundaries() {
        let mut e = editor_with("cafe\u{301}x");
        e.cursor_col = 4;
        e.select_line = Some(0);
        e.select_col = Some(1); // covers clusters a f e+'
        e.delete_selection();
        assert_eq!(e.text, "cx");
        assert_eq!((e.cursor_line, e.cursor_col), (0, 1));
    }

    /// G3: wrapping to the previous line uses its grapheme count as limit.
    #[test]
    fn test_move_to_prev_line_end_graphemes() {
        let mut e = editor_with("a\ncafe\u{301}x");
        e.apply_motion(Motion::DocumentEnd);
        for _ in 0..6 {
            e.apply_motion(Motion::Left);
        }
        assert_eq!((e.cursor_line, e.cursor_col), (0, 1));
    }

    /// G16: cursor Y for a long logical line is its real wrapped visual
    /// baseline from the shared cosmic buffer, not `cursor_line * line_h`.
    #[test]
    fn test_cursor_y_tracks_wrapped_visual_line() {
        let mut e = editor_with("alpha beta gamma delta epsilon zeta");
        e.bounds = iced_core::Size::new(100.0, 400.0);
        e.size = Pixels(16.0);
        e.apply_motion(Motion::End);
        let line_h = 16.0 * 1.2;
        let y_end = e.cursor_position().y;
        assert!(
            y_end >= line_h - 1.0,
            "end of a wrapped paragraph must sit at least one real visual line \
             below the top (got y={y_end}, line_h={line_h})"
        );
        // Up walks real visual lines: Y decreases by one line height per step
        // and the cursor stays on the same logical line (a single wrapped
        // paragraph), exactly what `cursor_line * line_h` cannot express.
        e.apply_motion(Motion::Up);
        assert_eq!(
            e.cursor_line, 0,
            "Up inside wrapped text stays on the paragraph"
        );
        let y_up = e.cursor_position().y;
        assert!(
            (y_end - y_up - line_h).abs() < 2.0,
            "one Up must climb exactly one visual line: before={y_end} after={y_up}"
        );
        // Down descends back to the original visual line.
        e.apply_motion(Motion::Down);
        let y_down = e.cursor_position().y;
        assert!(
            (y_down - y_end).abs() < 2.0,
            "Down after Up must return to the same visual line: {y_down} vs {y_end}"
        );
    }

    /// G16: Up/Down cross real visual lines even when bounds are zero-sized
    /// (unwrapped fallback must keep the old logical motion semantics).
    #[test]
    fn test_vertical_motion_plain_logical_lines() {
        let mut e = editor_with("abc\ndef");
        e.apply_motion(Motion::Down);
        assert_eq!((e.cursor_line, e.cursor_col), (1, 0));
        e.apply_motion(Motion::End);
        assert_eq!(e.cursor_col, 3);
        e.apply_motion(Motion::Up);
        assert_eq!(
            (e.cursor_line, e.cursor_col),
            (0, 3),
            "Up preserves horizontal x, so right-edge col stays at col 3"
        );
        e.apply_motion(Motion::Up);
        assert_eq!(
            (e.cursor_line, e.cursor_col),
            (0, 3),
            "Up at top is a no-op"
        );
    }

    /// N-aff: a click captures the visual side from the shared buffer's hit --
    /// left half of an LTR glyph associates `After`, a click past the line end
    /// associates `Before` (cosmic `hit` rules, wired through, not recomputed).
    #[test]
    fn test_click_captures_hit_affinity() {
        let mut e = editor_with("hello");
        e.bounds = iced_core::Size::new(100.0, 400.0);
        e.size = Pixels(16.0);
        e.move_to_point(Point::new(1.0, 2.0)); // left half of 'h'
        assert_eq!(e.cursor_col, 0);
        assert_eq!(e.cursor_affinity, Affinity::After);
        e.move_to_point(Point::new(1e5, 2.0)); // past the line end
        assert_eq!(e.cursor_col, 5);
        assert_eq!(e.cursor_affinity, Affinity::Before);
    }

    /// N-aff: the stored affinity steers vertical motion at a bidi boundary.
    /// `layout_cursor` compares the full cursor (line, index, affinity), so
    /// the boundary byte 1 resolves to different layout slots per side: the
    /// visual glyph order is [a, ر, م] (RTL run reversed), hence `Before`
    /// (a's right edge, slot 0+1) preserves slot 1 -> col 1 below, while
    /// `After` (م's right edge, slot 2+1=3) overshoots "xyz" and falls back
    /// to the line end -> col 3. Feeding the default always would collapse
    /// both sides onto one column; the split proves the input is threaded.
    #[test]
    fn test_visual_motion_threads_boundary_affinity() {
        let mut e = editor_with("aمر\nxyz");
        e.bounds = iced_core::Size::new(400.0, 400.0);
        e.size = Pixels(16.0);
        e.cursor_line = 0;
        e.cursor_col = 1; // boundary byte 1: end of "a" = start of RTL run
        e.move_visual_line(cosmic_text::Motion::Down, Affinity::Before);
        assert_eq!((e.cursor_line, e.cursor_col), (1, 1));
        let mut f = editor_with("aمر\nxyz");
        f.bounds = iced_core::Size::new(400.0, 400.0);
        f.size = Pixels(16.0);
        f.cursor_line = 0;
        f.cursor_col = 1;
        f.move_visual_line(cosmic_text::Motion::Down, Affinity::After);
        assert_eq!((f.cursor_line, f.cursor_col), (1, 3));
    }

    /// G17: `copy` with no selection anchor is `None` (nothing to copy).
    #[test]
    fn test_copy_without_selection_is_none() {
        let e = editor_with("hello");
        assert_eq!(e.copy(), None);
    }

    /// G17: `copy` returns exactly the anchor..cursor text, single- and
    /// multi-line (lines joined by the stored `\n`, like the reference).
    #[test]
    fn test_copy_returns_selected_text() {
        let mut e = editor_with("abc\ndefg");
        // Forward selection on one line.
        e.select_line = Some(0);
        e.select_col = Some(1);
        e.cursor_line = 0;
        e.cursor_col = 3;
        assert_eq!(e.copy().as_deref(), Some("bc"));
        // Reversed anchor/cursor still yields start..end order.
        e.select_line = Some(1);
        e.select_col = Some(4);
        e.cursor_line = 1;
        e.cursor_col = 1;
        assert_eq!(e.copy().as_deref(), Some("efg"));
        // Multi-line selection spans the newline.
        e.select_line = Some(0);
        e.select_col = Some(2);
        e.cursor_line = 1;
        e.cursor_col = 2;
        assert_eq!(e.copy().as_deref(), Some("c\nde"));
    }

    /// G17: `SelectWord` follows the cosmic `Selection::Word` rule on UAX #29
    /// tokens: inside "world" selects exactly "world".
    #[test]
    fn test_select_word_inside_word() {
        let mut e = editor_with("Hello, world!");
        e.cursor_col = 8; // byte 8, inside "world" (7..12)
        e.select_word();
        assert_eq!((e.select_line, e.select_col), (Some(0), Some(7)));
        assert_eq!((e.cursor_line, e.cursor_col), (0, 12));
        assert_eq!(e.copy().as_deref(), Some("world"));
    }

    /// G17: `SelectWord` at line start selects the first word; at line end
    /// selects the last word (cosmic rule: clamp to line bounds). Note UAX #29
    /// keeps the trailing "!" attached ("world!" is one token), so End selects
    /// "world!" -- exactly what the reference rule yields on the same input.
    #[test]
    fn test_select_word_at_edges() {
        let mut e = editor_with("Hello, world!");
        e.cursor_col = 0;
        e.select_word();
        assert_eq!(e.copy().as_deref(), Some("Hello"));
        let mut f = editor_with("Hello, world!");
        f.apply_motion(Motion::End);
        f.select_word();
        assert_eq!(f.copy().as_deref(), Some("world!"));
    }

    /// G17: `SelectLine` grabs the whole logical line; `copy` then returns it.
    #[test]
    fn test_select_line_grabs_whole_line() {
        let mut e = editor_with("abc\ndefg");
        e.cursor_line = 1;
        e.cursor_col = 2;
        e.select_line();
        assert_eq!((e.select_line, e.select_col), (Some(1), Some(0)));
        assert_eq!((e.cursor_line, e.cursor_col), (1, 4));
        assert_eq!(e.copy().as_deref(), Some("defg"));
    }

    /// G2 anchor: proves `shaped_wrap()` resolves ONE shared `Buffer` through
    /// the `wrap_buf` OnceLock (same address across two sequential locks) --
    /// i.e. no per-call re-allocation. It does NOT assert render behaviour;
    /// shaping/draw correctness is covered by the RTL/motion suites.
    #[test]
    fn g2_shared_buffer_same_instance() {
        let ed = BitrasEditor::default();
        let p1 = {
            let (_fs, b) = ed.shaped_wrap();
            &*b as *const _ as usize
        };
        let p2 = {
            let (_fs, b) = ed.shaped_wrap();
            &*b as *const _ as usize
        };
        assert_eq!(p1, p2, "G2: both calls must share the same Buffer instance");
    }
}
