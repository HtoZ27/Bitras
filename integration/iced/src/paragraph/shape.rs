//! Shaping core for paragraphs (facade leaf of `paragraph`).
//!
//! Owns the lazy-shape engine (`shaped`), the degenerate-path fallback, and
//! the free measurement probes. Reads the process-wide font box and the
//! attribute mapping; owns no shared state of its own.

use std::sync::{Mutex, MutexGuard};

use cosmic_text::{
    Align as CosmAlign, Attrs, Buffer, FontSystem, Metrics, Shaping as CosmShaping, Wrap,
};
use iced_core::text::{Alignment as IcedAlign, Shaping, Wrapping};
use iced_core::{Font, Size};

use super::{attrs_for, cm_font_system, BitrasParagraph};

/// Map paragraph alignment into cosmic shaping: only Justified changes the
/// shaped output (space distribution); other aligns keep the legacy `None`
/// (cosmic default + block-level offsetting), pixel-identical to before.
fn cosmic_align(a: IcedAlign) -> Option<CosmAlign> {
    match a {
        IcedAlign::Justified => Some(CosmAlign::Justified),
        _ => None,
    }
}

impl BitrasParagraph {
    fn line_height_px(&self) -> f32 {
        match self.line_height {
            iced_core::text::LineHeight::Absolute(px) => f32::from(px),
            iced_core::text::LineHeight::Relative(scale) => self.size.0 * scale,
        }
    }

    #[cfg(test)]
    pub(super) fn line_byte_offset(&self, line: usize) -> usize {
        let mut off = 0;
        for (i, l) in self.text.split('\n').enumerate() {
            if i == line {
                return off;
            }
            off += l.len() + 1;
        }
        self.text.len()
    }

    /// Shape the paragraph against cosmic-text and return the locked font
    /// system + buffer so callers can run hit/layout queries.
    ///
    /// **G37 lazy-shape** -- `BitrasParagraph` is immutable after construction:
    /// only `resize` mutates `bounds`; text/font/size/wrap/spans never change
    /// once stored. On first call, the buffer is created and fully shaped. On
    /// subsequent calls, a matching `shaped_bounds` (`Some(self.bounds)`)
    /// means nothing is dirty: `shape_until_scroll` short-circuits in ~0 us/op
    /// (cosmic-text checks its internal `needs_shape` flag). Only a `resize`
    /// that actually changes bounds triggers a layout pass (set_size + shape).
    /// Old path (set_text+set_metrics+set_size+set_wrap on every query) cost
    /// 23.5 us @ 6c -> 60.2 ms @ 50k chars; the new no-op is probe-confirmed.
    pub(super) fn shaped(&self) -> (MutexGuard<'static, FontSystem>, MutexGuard<'_, Buffer>) {
        let mut fs = cm_font_system().lock().unwrap_or_else(|e| e.into_inner());
        let mut buf = self
            .buffer
            .get_or_init(|| {
                let mut b = Buffer::new(
                    &mut fs,
                    Metrics::new(self.size.0.max(1.0), self.line_height_px()),
                );
                b.set_size(Some(self.bounds.width), Some(self.bounds.height));
                b.set_wrap(match self.wrapping {
                    Wrapping::Word => Wrap::Word,
                    Wrapping::Glyph => Wrap::Glyph,
                    Wrapping::WordOrGlyph => Wrap::WordOrGlyph,
                    Wrapping::None => Wrap::None,
                });
                let shaping = match self.shaping {
                    Shaping::Advanced | Shaping::Auto => CosmShaping::Advanced,
                    Shaping::Basic => CosmShaping::Advanced,
                };
                let default_attrs = attrs_for(self.font);
                // F-009: rich path for multiple spans OR a single span with
                // any override (font/size/color/line-height/decorations);
                // only a single plain default-font span keeps `set_text`.
                let rich = self.spans.len() > 1
                    || self
                        .spans
                        .iter()
                        .any(|s| s.has_custom_props() || s.font != self.font);
                if self.spans.iter().any(|s| !s.text.is_empty()) && rich {
                    let items: Vec<(&str, Attrs<'_>)> = self
                        .spans
                        .iter()
                        .enumerate()
                        .map(|(i, s)| {
                            (
                                s.text.as_str(),
                                super::attrs::attrs_for_span(
                                    s,
                                    i,
                                    self.size.0,
                                    self.line_height_px(),
                                ),
                            )
                        })
                        .collect();
                    b.set_rich_text(items, &default_attrs, shaping, cosmic_align(self.align_x));
                } else {
                    b.set_text(
                        &self.text,
                        &default_attrs,
                        shaping,
                        cosmic_align(self.align_x),
                    );
                }
                Mutex::new(b)
            })
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        if self.shaped_bounds.get() != Some(self.bounds)
            || self.shaped_gen.get() != bitras_fonts::version()
        {
            buf.set_size(Some(self.bounds.width), Some(self.bounds.height));
            buf.shape_until_scroll(&mut fs, false);
            self.shaped_bounds.set(Some(self.bounds));
            self.shaped_gen.set(bitras_fonts::version());
        }
        (fs, buf)
    }

    /// Fallback estimate used ONLY when shaping produced no layout runs (or
    /// all-zero extents) -- i.e. there is no shaped geometry to measure.
    ///
    /// G32 (accepted, explicit last-resort): `char_w = size * 0.6` is a
    /// heuristic monospace estimate. It cannot be improved from shaping at
    /// this point (zero glyphs => nothing to measure), it is never used for a
    /// paragraph that actually produced runs, and a label fitted against it
    /// can only overflow a keycap when the font has no glyphs at all (tofu
    /// state). Kept deliberately as the degenerate-path sizing.
    pub(super) fn fallback_mut_bounds(&self) -> Size {
        let char_w = self.size.0 * 0.6;
        let line_count = self.text.lines().count().max(1);
        let max_len = self.text.lines().map(|l| l.len()).fold(0usize, usize::max);
        Size::new(
            max_len as f32 * char_w,
            line_count as f32 * self.line_height_px(),
        )
    }
}

/// Shape `text` and return its natural (unwrapped) size in pixels.
///
/// Width is the widest run's advance (`line_w`), height is the line-box
/// height (`1.2 x size` per line) -- larger than the ink box on both axes, so
/// a label fitted against this width can never overflow its keycap. Uses the
/// same shared font system and `Attrs` mapping as [`BitrasParagraph`], so the
/// measured values match what the renderer lays out for the same font/size.
pub fn measure_text(text: &str, font: Font, size: f32) -> (f32, f32) {
    let mut fs = cm_font_system().lock().unwrap_or_else(|e| e.into_inner());
    let mut buf = Buffer::new(&mut fs, Metrics::new(size.max(1.0), size * 1.2));
    buf.set_size(None, None);
    buf.set_wrap(Wrap::None);
    buf.set_text(text, &attrs_for(font), CosmShaping::Advanced, None);
    buf.shape_until_scroll(&mut fs, true);
    let w = buf.layout_runs().map(|r| r.line_w).fold(0.0f32, f32::max);
    let h = buf
        .layout_runs()
        .map(|r| r.line_y + r.line_height)
        .fold(0.0f32, f32::max)
        .max(size * 1.2);
    (w, h)
}

/// Shape `text` once and return its natural width plus per-scalar horizontal
/// advances in logical order (G2: editor geometry).
///
/// Width is the widest run's `line_w` (same glyph advances as [`measure_text`])
/// and `advances[i]` is the x-advance of scalar `i`, so the prefix sum gives the
/// x offset of any cursor/column boundary. A shaping cluster's advance is split
/// evenly across the scalars it covers (a combining mark inside a cluster keeps
/// the position monotonic). Zero-width glyphs and unshed characters contribute
/// `0.0`. Uses the same shared font system and `Attrs` mapping as the renderer,
/// so measured geometry matches what the backends lay out for the same font/size.
pub fn measure_line(text: &str, font: Font, size: f32) -> (f32, Vec<f32>) {
    let mut fs = cm_font_system().lock().unwrap_or_else(|e| e.into_inner());
    let mut buf = Buffer::new(&mut fs, Metrics::new(size.max(1.0), size * 1.2));
    buf.set_size(None, None);
    buf.set_wrap(Wrap::None);
    buf.set_text(text, &attrs_for(font), CosmShaping::Advanced, None);
    buf.shape_until_scroll(&mut fs, true);
    let width = buf.layout_runs().map(|r| r.line_w).fold(0.0f32, f32::max);
    let mut advances = vec![0.0f32; text.chars().count()];
    for run in buf.layout_runs() {
        for g in run.glyphs {
            if g.end <= g.start {
                continue;
            }
            let ci = text[..g.start].chars().count();
            let cie = text[..g.end].chars().count();
            let span = cie - ci;
            if span == 0 {
                continue;
            }
            let per = g.w / span as f32;
            for a in advances.iter_mut().take(cie).skip(ci) {
                *a += per;
            }
        }
    }
    (width, advances)
}
