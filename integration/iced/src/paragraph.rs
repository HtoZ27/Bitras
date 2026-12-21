use std::cell::Cell;
use std::sync::{Mutex, OnceLock};

use cosmic_text::{Affinity, Buffer, Cursor, FontSystem};
use iced_core::text::Paragraph as ParagraphTrait;
use iced_core::text::{
    Alignment, Difference, Ellipsis, Hit, LineHeight, Shaping, Span, Target, Text, Wrapping,
};
use iced_core::{Font, Pixels, Point, Rectangle, Size};

mod attrs;
mod shape;
#[cfg(test)]
mod tests;

pub(crate) use attrs::attrs_for;
pub use shape::{measure_line, measure_text};

/// Shared cosmic-text `FontSystem` for paragraph measurement -- the process-wide
/// box (M1). N-fontsplit holds unconditionally: measurement and EVERY backend
/// (software/opengl/vulkan) resolve fonts through the SAME `Mutex<FontSystem>`
/// instance (one DB, one loader, one shaper), so metrics cannot diverge between
/// paths. The old integration-owned second database is gone.
pub(crate) fn cm_font_system() -> &'static Mutex<FontSystem> {
    bitras_fonts::font_system()
}

pub struct BitrasParagraph {
    text: String,
    font: Font,
    size: Pixels,
    bounds: Size,
    align_x: Alignment,
    align_y: iced_core::alignment::Vertical,
    line_height: LineHeight,
    wrapping: Wrapping,
    shaping: Shaping,
    ellipsis: Ellipsis,
    spans: Vec<crate::conversions::RichSpan>,
    buffer: OnceLock<Mutex<Buffer>>,
    /// Bounds last applied to the cosmic buffer (G37).
    ///
    /// A [`BitrasParagraph`]'s shaping inputs -- text, font, size, line height,
    /// wrapping and spans -- are immutable after construction: `resize` only
    /// changes `bounds`. When `shaped_bounds` equals the current bounds there
    /// is nothing to relayout and `shape_until_scroll` short-circuits on the
    /// already-shaped buffer. Per-query `set_text`/`set_metrics` re-tagged the
    /// buffer dirty and forced a full re-shape (23.5 us @ 6c -> 60.2 ms @ 50kc,
    /// probe 2026-09-16); the dirty no-op is ~0 us/op.
    shaped_bounds: Cell<Option<Size>>,
    /// Process-wide font generation at last shape (M1). The shared box bumps
    /// its version when a face is added live; a changed version forces a
    /// re-shape even when `bounds` match, so late-loaded fonts (e.g. the
    /// on-screen-keyboard's Noto Naskh) take effect on already-built
    /// paragraphs.
    shaped_gen: Cell<u64>,
    /// iced 0.15 selection state. Regions are cached at selection time: the
    /// trait returns them by reference, so they cannot be recomputed lazily.
    selection: Option<ParagraphSelection>,
    /// Anchor point of the previous click (double-click word expansion), as
    /// in the reference paragraph implementation.
    last_click: Option<Point>,
}

struct ParagraphSelection {
    start: Cursor,
    end: Cursor,
    regions: Vec<Rectangle>,
}

/// Per-line highlight rectangles for a cosmic selection. Mirrors
/// `iced_graphics::text::regions` (the reference paragraph's source) because
/// the helper is private to `iced_graphics`.
fn selection_regions(buffer: &Buffer, start: Cursor, end: Cursor) -> Vec<Rectangle> {
    let mut regions = Vec::new();
    let scroll = buffer.scroll();

    for run in buffer.layout_runs() {
        let line_i = run.line_i;
        let line_w = run.line_w;
        let line_top = run.line_top;
        let line_height = run.line_height;
        let line_break = run.line_height / 2.0;

        if line_i >= start.line && line_i <= end.line {
            let mut highlights = run.highlight(start, end).peekable();

            if highlights.peek().is_none() && run.glyphs.is_empty() && end.line > line_i {
                regions.push(Rectangle {
                    x: 0.0,
                    y: line_top,
                    width: line_break,
                    height: line_height,
                });
            }

            while let Some((x, width)) = highlights.next() {
                let mut min = x;
                let mut max = x + width;

                // Extend the last rect to the line edge for multi-line
                // selections.
                if highlights.peek().is_none() && end.line > line_i {
                    if run.rtl {
                        min = 0.0;
                    } else {
                        max = line_w + line_break;
                    }
                }

                regions.push(Rectangle {
                    x: min - scroll.horizontal,
                    y: line_top,
                    width: (max - min).max(0.0),
                    height: line_height,
                });
            }
        }
    }

    regions
}

impl BitrasParagraph {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// D3/F-009: rich spans in source order (full iced `Span` properties;
    /// empty spans fall back to the paragraph's single font).
    pub(crate) fn spans(&self) -> &[crate::conversions::RichSpan] {
        &self.spans
    }
}

impl Default for BitrasParagraph {
    fn default() -> Self {
        Self {
            text: String::new(),
            font: Font::DEFAULT,
            size: Pixels(16.0),
            bounds: Size::ZERO,
            align_x: Alignment::Left,
            align_y: iced_core::alignment::Vertical::Top,
            line_height: LineHeight::default(),
            wrapping: Wrapping::Word,
            shaping: Shaping::Advanced,
            ellipsis: Ellipsis::None,
            spans: Vec::new(),
            buffer: OnceLock::new(),
            shaped_bounds: Cell::new(None),
            shaped_gen: Cell::new(u64::MAX),
            selection: None,
            last_click: None,
        }
    }
}

impl ParagraphTrait for BitrasParagraph {
    fn with_text(text: Text<&str>) -> Self {
        Self {
            text: text.content.to_string(),
            font: text.font,
            size: text.size,
            bounds: text.bounds,
            align_x: text.align_x,
            align_y: text.align_y,
            line_height: text.line_height,
            wrapping: text.wrapping,
            shaping: text.shaping,
            ellipsis: text.ellipsis,
            spans: vec![crate::conversions::RichSpan::plain(
                text.content.to_string(),
                text.font,
            )],
            buffer: OnceLock::new(),
            shaped_bounds: Cell::new(None),
            shaped_gen: Cell::new(u64::MAX),
            selection: None,
            last_click: None,
        }
    }

    fn with_spans<Link>(text: Text<&[Span<'_, Link>]>) -> Self {
        let mut spans: Vec<crate::conversions::RichSpan> = text
            .content
            .iter()
            .map(|s| {
                let mut span = crate::conversions::RichSpan::plain(
                    s.text.to_string(),
                    s.font.unwrap_or(text.font),
                );
                // F-009: forward the full iced Span property set (was:
                // text + font only, everything else silently dropped).
                span.size = s.size;
                span.line_height = s.line_height;
                span.color = s.color;
                span.highlight = s.highlight.and_then(|h| match h.background {
                    iced_core::Background::Color(c) => Some(c),
                    // Gradient highlight backgrounds are not supported.
                    _ => None,
                });
                span.underline = s.underline;
                span.strikethrough = s.strikethrough;
                span
            })
            .collect();
        if spans.is_empty() {
            spans.push(crate::conversions::RichSpan::plain(
                String::new(),
                text.font,
            ));
        }
        let content: String = text.content.iter().flat_map(|s| s.text.chars()).collect();
        Self {
            text: content,
            font: text.font,
            size: text.size,
            bounds: text.bounds,
            align_x: text.align_x,
            align_y: text.align_y,
            line_height: text.line_height,
            wrapping: text.wrapping,
            shaping: text.shaping,
            ellipsis: text.ellipsis,
            spans,
            buffer: OnceLock::new(),
            shaped_bounds: Cell::new(None),
            shaped_gen: Cell::new(u64::MAX),
            selection: None,
            last_click: None,
        }
    }

    fn resize(&mut self, new_bounds: Size) {
        self.bounds = new_bounds;

        // Selection regions are cached in screen space; re-shape at the new
        // bounds and refresh them (reference recomputes on resize too).
        if let Some(selection) = &self.selection {
            let (start, end) = (selection.start, selection.end);
            let regions = {
                let (_fs, buf) = self.shaped();
                selection_regions(&buf, start, end)
            };
            if let Some(selection) = self.selection.as_mut() {
                selection.regions = regions;
            }
        }
    }

    fn compare(&self, text: Text<()>) -> Difference {
        if text.font != self.font
            || text.size != self.size
            || text.align_x != self.align_x
            || text.align_y != self.align_y
            || text.line_height != self.line_height
            || text.wrapping != self.wrapping
            || text.shaping != self.shaping
            || text.ellipsis != self.ellipsis
        {
            Difference::Shape
        } else if text.bounds != self.bounds {
            Difference::Bounds
        } else {
            Difference::None
        }
    }

    fn size(&self) -> Pixels {
        self.size
    }

    fn hint_factor(&self) -> Option<f32> {
        // The Bitras text stack renders in logical units and does not perform
        // metrics hinting; iced treats `None` as hinting disabled.
        None
    }

    fn font(&self) -> Font {
        self.font
    }

    fn line_height(&self) -> LineHeight {
        self.line_height
    }

    fn align_x(&self) -> Alignment {
        self.align_x
    }

    fn align_y(&self) -> iced_core::alignment::Vertical {
        self.align_y
    }

    fn wrapping(&self) -> Wrapping {
        self.wrapping
    }

    fn ellipsis(&self) -> Ellipsis {
        self.ellipsis
    }

    fn shaping(&self) -> Shaping {
        self.shaping
    }

    fn bounds(&self) -> Size {
        self.bounds
    }

    fn min_bounds(&self) -> Size {
        let (_fs, buf) = self.shaped();
        let mut w = 0.0f32;
        let mut h = 0.0f32;
        let mut any = false;
        for run in buf.layout_runs() {
            any = true;
            if run.line_w > w {
                w = run.line_w;
            }
            // `line_y` is the baseline offset in cosmic-text, not the line
            // top (cosmic-text buffer.rs). Height must be top-based:
            // baseline + line_height overstates it by the ascent.
            if run.line_top + run.line_height > h {
                h = run.line_top + run.line_height;
            }
        }
        if !any || (w <= 0.0 && h <= 0.0) {
            return self.fallback_mut_bounds();
        }
        Size::new(w, h.max(1.0))
    }

    fn hit_test(&self, point: Point) -> Option<Hit> {
        if point.x < 0.0
            || point.y < 0.0
            || point.x > self.bounds.width
            || point.y > self.bounds.height
        {
            return None;
        }
        let (_fs, buf) = self.shaped();
        let cursor = buf.hit(point.x, point.y)?;
        // iced 0.15: `Hit.index` is the byte index inside the line.
        Some(Hit {
            line: cursor.line,
            index: cursor.index,
        })
    }

    fn hit_span(&self, point: Point) -> Option<usize> {
        if point.x < 0.0
            || point.y < 0.0
            || point.x > self.bounds.width
            || point.y > self.bounds.height
        {
            return None;
        }
        let (_fs, buf) = self.shaped();
        let cursor = buf.hit(point.x, point.y)?;
        let index = cursor.index.min(self.text.len());
        // G15: iced 0.14 labels are *rich* paragraphs -- glyphs carry their
        // span index in `metadata`, so a hit test resolves to the exact span
        // (not `Some(0)` for every in-bounds point as the old stub did).
        for run in buf.layout_runs() {
            for glyph in run.glyphs {
                if glyph.start <= index && index < glyph.end {
                    return Some(glyph.metadata);
                }
            }
        }
        None
    }

    fn span_bounds(&self, index: usize) -> Vec<Rectangle> {
        let (_fs, buf) = self.shaped();
        let mut bounds = Vec::new();
        let mut current_bounds: Option<Rectangle> = None;

        let glyphs = buf.layout_runs().flat_map(|run| {
            let line_top = run.line_top;
            let line_height = run.line_height;
            run.glyphs
                .iter()
                .map(move |glyph| (line_top, line_height, glyph))
        });

        for (line_top, line_height, glyph) in glyphs {
            if glyph.metadata != index {
                continue;
            }
            let y = line_top + glyph.y;
            let new_bounds = || Rectangle {
                x: glyph.x,
                y,
                width: glyph.w,
                height: line_height,
            };

            match current_bounds.as_mut() {
                None => current_bounds = Some(new_bounds()),
                Some(cb) if y != cb.y => {
                    bounds.push(*cb);
                    *cb = new_bounds();
                }
                Some(cb) => cb.width += glyph.w,
            }
        }

        if let Some(cb) = current_bounds {
            bounds.push(cb);
        }
        bounds
    }

    /// Selects the text between the given positions, expanding around the
    /// anchor according to `target` (character/word/line).
    fn select(&mut self, start: Point, end: Point, target: Target) {
        use cosmic_text::Edit as _;

        let is_click = start == end;

        if is_click {
            self.last_click = Some(start);
        }

        let anchor = self.last_click.unwrap_or(start);

        let computed = {
            let (mut fs, mut buf) = self.shaped();
            let mut editor = cosmic_text::Editor::new(cosmic_text::BufferRef::Borrowed(&mut buf));

            editor.action(
                &mut fs,
                match target {
                    Target::Character => cosmic_text::Action::Click {
                        x: anchor.x as i32,
                        y: anchor.y as i32,
                    },
                    Target::Word => cosmic_text::Action::DoubleClick {
                        x: anchor.x as i32,
                        y: anchor.y as i32,
                    },
                    Target::Line => cosmic_text::Action::TripleClick {
                        x: anchor.x as i32,
                        y: anchor.y as i32,
                    },
                },
            );

            editor.action(
                &mut fs,
                cosmic_text::Action::Drag {
                    x: end.x as i32,
                    y: end.y as i32,
                },
            );

            let bounds = editor.selection_bounds();
            drop(editor);

            bounds.map(|(start, end)| {
                let regions = selection_regions(&buf, start, end);
                ParagraphSelection {
                    start,
                    end,
                    regions,
                }
            })
        };

        self.selection = computed;
    }

    fn select_all(&mut self) {
        let computed = {
            let (_fs, buf) = self.shaped();

            let start = Cursor {
                line: 0,
                index: 0,
                affinity: Affinity::Before,
            };
            let end = Cursor {
                line: buf.lines.len().saturating_sub(1),
                index: buf
                    .lines
                    .last()
                    .map(|line| line.text().len())
                    .unwrap_or_default(),
                affinity: Affinity::After,
            };

            ParagraphSelection {
                regions: selection_regions(&buf, start, end),
                start,
                end,
            }
        };

        self.selection = Some(computed);
    }

    fn deselect(&mut self) {
        self.selection = None;
    }

    fn selection(&self) -> &[Rectangle] {
        self.selection
            .as_ref()
            .map(|selection| selection.regions.as_slice())
            .unwrap_or_default()
    }

    fn copy(&mut self) -> Option<String> {
        use cosmic_text::Edit as _;

        let selection = self.selection.as_ref()?;
        let (start, end) = (selection.start, selection.end);

        let (_fs, mut buf) = self.shaped();
        let mut editor = cosmic_text::Editor::new(cosmic_text::BufferRef::Borrowed(&mut buf));
        editor.set_selection(cosmic_text::Selection::Normal(start));
        editor.set_cursor(end);
        editor.copy_selection()
    }
}

impl BitrasParagraph {
    /// Returns the caret position for a grapheme column of a line. iced 0.14
    /// exposed this through the `Paragraph` trait; 0.15 does not, but the
    /// editor geometry tests still roundtrip hit offsets through it.
    #[cfg(test)]
    fn grapheme_position(&self, line: usize, index: usize) -> Option<Point> {
        let line_text = self.text.split('\n').nth(line)?;
        let byte_in_line = line_text
            .char_indices()
            .nth(index)
            .map(|(b, _)| b)
            .unwrap_or(line_text.len());
        let byte = self.line_byte_offset(line) + byte_in_line;
        let (_fs, buf) = self.shaped();
        let (x, y) = buf.cursor_position(&Cursor {
            line,
            index: byte,
            affinity: Affinity::default(),
        })?;
        Some(Point::new(x, y))
    }
}
