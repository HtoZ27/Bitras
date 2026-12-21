use std::sync::Arc;

use iced_core::text::editor::{self, Action, Cursor, Editor as EditorTrait, Line, Selection};
use iced_core::text::highlighter;
use iced_core::text::{Alignment, LineHeight, Parser, Position, Wrapping};
use iced_core::{Font, Pixels, Size};
use unicode_segmentation::UnicodeSegmentation;

use super::BitrasEditor;

/// Convert a grapheme column into the iced `Position` contract: `index` is a
/// byte index inside the line, not a grapheme count.
fn position_of(editor: &BitrasEditor, line: usize, col: usize) -> Position {
    let line = line.min(editor.line_count().saturating_sub(1));
    let base = editor.line_col_to_byte(line, 0);
    let byte = editor.line_col_to_byte(line, col);
    Position {
        line,
        index: byte - base,
    }
}

/// Convert an iced `Position` (byte index inside the line) back into the
/// editor's grapheme column.
fn column_of(editor: &BitrasEditor, position: Position) -> usize {
    let line = position.line.min(editor.line_count().saturating_sub(1));
    let line_text = editor.text.split('\n').nth(line).unwrap_or("");
    let index = position.index.min(line_text.len());
    line_text[..line_text.floor_char_boundary(index)]
        .graphemes(true)
        .count()
}

impl EditorTrait for BitrasEditor {
    fn with_text(text: &str) -> Self {
        BitrasEditor::with_text(text)
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn cursor(&self) -> Cursor {
        Cursor {
            position: position_of(self, self.cursor_line, self.cursor_col),
            selection: self
                .select_line
                .map(|line| position_of(self, line, self.select_col.unwrap_or(0))),
        }
    }

    fn selection(&self) -> Option<Selection> {
        if self.select_line.is_some() {
            // The renderer paints the selection from the editor's own
            // line/column model; the trait rectangle list stays empty.
            Some(Selection::Range(Arc::from(Vec::new())))
        } else {
            Some(Selection::Caret(self.cursor_position()))
        }
    }

    fn copy(&self) -> Option<String> {
        self.selected_text()
    }

    fn line(&self, index: usize) -> Option<Line<'_>> {
        self.text.lines().nth(index).map(|l| Line {
            text: std::borrow::Cow::Borrowed(l),
            ..Default::default()
        })
    }

    fn line_count(&self) -> usize {
        if self.text.is_empty() {
            0
        } else {
            self.text.lines().count().max(1)
        }
    }

    fn perform(&mut self, action: editor::Action) {
        match action {
            Action::Edit(edit) => self.apply_edit(edit),
            Action::Move(motion) => {
                self.clear_selection();
                self.apply_motion(motion);
            }
            Action::Select(motion) => {
                if self.select_line.is_none() {
                    self.select_line = Some(self.cursor_line);
                    self.select_col = Some(self.cursor_col);
                }
                self.apply_motion(motion);
            }
            Action::Click(point, kind) => {
                self.move_to_point(point);
                self.clear_selection();
                match kind {
                    iced_core::mouse::click::Kind::Single => {}
                    iced_core::mouse::click::Kind::Double => self.select_word(),
                    iced_core::mouse::click::Kind::Triple => self.select_line(),
                }
            }
            Action::Drag(point) => {
                if self.select_line.is_none() {
                    self.select_line = Some(self.cursor_line);
                    self.select_col = Some(self.cursor_col);
                }
                self.move_to_point(point);
            }
            Action::SelectWord => self.select_word(),
            Action::SelectLine => self.select_line(),
            Action::SelectAll => {
                self.select_line = Some(0);
                self.select_col = Some(0);
                let last = self.line_count().saturating_sub(1);
                self.cursor_line = last;
                self.cursor_col = self.line_grapheme_count(last);
                self.cursor_affinity = cosmic_text::Affinity::Before;
            }
            Action::Scroll { .. } => {}
        }
    }

    fn move_to(&mut self, cursor: Cursor) {
        self.cursor_line = cursor.position.line;
        self.cursor_col = column_of(self, cursor.position);
        // N-aff: iced cursors carry no affinity -> reset to default.
        self.cursor_affinity = cosmic_text::Affinity::Before;
        self.select_line = cursor.selection.map(|s| s.line);
        self.select_col = cursor.selection.map(|s| column_of(self, s));
    }

    fn bounds(&self) -> Size {
        self.bounds
    }

    fn min_bounds(&self) -> Size {
        // G2: derive the natural size from real shaped glyph advances (the same
        // cosmic-text path as the renderer), not the `size * 0.6` estimate.
        let line_count = self.line_count().max(1);
        let line_height = self.size.0 * 1.2;
        Size::new(self.max_line_width(), line_count as f32 * line_height)
    }

    fn hint_factor(&self) -> Option<f32> {
        // The Bitras text stack renders in logical units and does not perform
        // metrics hinting; iced treats `None` as hinting disabled.
        None
    }

    fn update(
        &mut self,
        new_bounds: Size,
        new_font: Font,
        new_size: Pixels,
        new_line_height: LineHeight,
        new_wrapping: Wrapping,
        _new_alignment: Alignment,
        _new_hint_factor: Option<f32>,
        _new_parser: &mut impl Parser,
    ) {
        self.bounds = new_bounds;
        self.font = new_font;
        self.size = new_size;
        self.line_height = new_line_height;
        self.wrapping = new_wrapping;
        self.invalidate_geometry();
    }

    fn overwrite(&mut self, new_text: &str) {
        self.text = new_text.to_string();
        self.clear_selection();
        let last_line = self.line_count().saturating_sub(1);
        self.cursor_line = self.cursor_line.min(last_line);
        self.cursor_col = self
            .cursor_col
            .min(self.line_grapheme_count(self.cursor_line));
        self.cursor_affinity = cosmic_text::Affinity::Before;
        self.invalidate_geometry();
    }

    fn highlight<P: Parser>(
        &mut self,
        _font: Font,
        _parser: &mut P,
        _highlight: impl Fn(P::Output) -> highlighter::Style,
    ) {
        // G17 decision (explicit, not an omission): intentionally a no-op. The
        // renderer draws editor text as one single-color `TextNode`
        // (`fill_editor`) and consumes no per-span formats, so caching a
        // highlighted-lines table here would be dead RAM with zero visible
        // effect. Revisit when the render path grows per-span editor text.
    }

    fn font(&self) -> Font {
        self.font
    }

    fn text_size(&self) -> Pixels {
        self.size
    }

    fn line_height(&self) -> LineHeight {
        self.line_height
    }
}
