// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// Copyright (c) 2026 bitras contributors
//
// This harness drives the vello_cpu 0.5.0 renderer through its public API
// (no library source is vendored or copied). vello_cpu, glifo, peniko and
// their re-exported kurbo are dual-licensed Apache-2.0 OR MIT -- copyright
// The vello contributors and The kurbo contributors. See
// THIRD_PARTY_NOTICES.md.

//! vello_cpu runner for bench-compare (F-099, adversarial review C3).
//!
//! Renders the parity scenes through vello_cpu 0.5 (sparse-strips):
//! `vello` is geometry only (fill + 1px stroke per key), the direct
//! counterpart of bitras `geom`; `vello-full` adds the Arabic/Latin
//! label text and counterparts bitras `full`.
//!
//! Differences from the pre-F-099 harness (vello_cpu 0.2.0, single
//! thread, no text):
//!   * **Multithreading** -- the `multithreading` feature is enabled and
//!     the context uses `RenderSettings::default()` worker count
//!     (available_parallelism - 1, capped at 8), matching the software
//!     backend's bounded row-chunk parallelism. Override with
//!     `BITRAS_VELLO_THREADS` (0 = single-threaded). The effective
//!     count is reported in every JSON frame (`threads`).
//!   * **Text** -- labels are shaped once up front with cosmic-text
//!     (the same pinned rev bitras-software shapes with) against one
//!     font file covering Arabic + Latin, then dispatched per frame
//!     via `glyph_run(...).font_size(20).fill_glyphs(..)`. Shaping is
//!     therefore *precomputed* for vello_cpu while bitras pays a
//!     cache lookup per frame after warmup; both rasterize outlines
//!     per frame. This asymmetry is intentional and documented here
//!     rather than hidden.
//!
//! Key API facts (vello_cpu 0.5.0):
//!   * `RenderContext::new_with(w, h, RenderSettings)`; `level` is
//!     SIMD-detected in `Default`, `num_threads` needs the feature.
//!   * `fill_path` / `stroke_path` / `set_paint` / `set_stroke` as before.
//!   * `glyph_run(&mut Resources, &FontData)` (feature `text`, default
//!     on) returns a builder; `.fill_glyphs(..)` returns a `Result`.
//!   * `render_with(&mut Pixmap, &mut Resources, RasterizerSettings)`.
//!   * `flush()` is *required* before rendering in multithreaded mode.
//!
//! The per-frame cost is split into `record_us` (fill/stroke/glyph
//! dispatch) and `raster_us` (flush + rasterize). `frame_us` is the
//! engine total.

use std::sync::Arc;
use std::time::Instant;

use cosmic_text::{
    Attrs, Buffer, FontSystem, Metrics, Shaping, Wrap,
};
use vello_cpu::peniko::{Blob, FontData};
use vello_cpu::{color, kurbo, Glyph, Pixmap, RasterizerSettings, RenderContext, RenderMode, RenderSettings, Resources};

use crate::scene;

const W: u16 = 900;
const H: u16 = 320;

/// Label size in px -- must match `bitras::build_full_scene` (20.0).
const FONT_SIZE: f32 = 20.0;
/// Label paint (0.92, 0.92, 0.94) -- must match `bitras::build_full_scene`.
const TEXT_RGB: (u8, u8, u8) = (235, 235, 240);

fn self_rss() -> (u64, u64) {
    #[cfg(target_os = "linux")]
    {
        let mut rss = 0u64;
        let mut hwm = 0u64;
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(v) = line.strip_prefix("VmRSS:") {
                    rss = v.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
                } else if let Some(v) = line.strip_prefix("VmHWM:") {
                    hwm = v.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
                }
            }
        }
        (rss, hwm)
    }
    #[cfg(not(target_os = "linux"))]
    {
        (0, 0)
    }
}

/// Build one rounded-rect BezPath per key cap (called once, reused per frame).
fn build_key_paths() -> Vec<kurbo::BezPath> {
    use kurbo::Shape;
    scene::keys()
        .iter()
        .map(|k| {
            let rrect = kurbo::RoundedRect::new(
                k.x as f64,
                k.y as f64,
                (k.x + k.w) as f64,
                (k.y + k.h) as f64,
                k.radius as f64,
            );
            rrect.to_path(0.1)
        })
        .collect()
}

/// Build a solid paint color from (r,g,b,a) 0..255.
fn solid(r: u8, g: u8, b: u8, a: u8) -> color::AlphaColor<color::Srgb> {
    color::AlphaColor::from_rgba8(r, g, b, a)
}

/// Locate one font file covering the Arabic + Latin label set.
/// `BITRAS_BENCH_FONT` wins; otherwise well-known system paths.
fn find_font_file() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("BITRAS_BENCH_FONT") {
        let p = std::path::PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
        panic!("BITRAS_BENCH_FONT={} is not a file", p.display());
    }
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/Library/Fonts/DejaVuSans.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
    ];
    CANDIDATES
        .iter()
        .map(std::path::PathBuf::from)
        .find(|p| p.is_file())
}

/// Shape every label once with cosmic-text against the single chosen
/// font, producing absolute-positioned glyphs per label (scene coords,
/// baseline origin -- the convention `Glyph` expects).
fn shape_labels(font_path: &std::path::Path) -> (FontData, Vec<Vec<Glyph>>) {
    let bytes = std::fs::read(font_path)
        .unwrap_or_else(|e| panic!("read font {}: {e}", font_path.display()));
    let font = FontData::new(Blob::new(Arc::new(bytes)), 0);

    let mut font_system = FontSystem::new_with_fonts([cosmic_text::fontdb::Source::File(
        font_path.to_path_buf(),
    )]);
    let family = font_system
        .db()
        .faces()
        .next()
        .and_then(|f| f.families.first().map(|(name, _)| name.clone()))
        .unwrap_or_else(|| panic!("font {} exposes no faces", font_path.display()));

    let keys = scene::keys();
    let mut buffer = Buffer::new(&mut font_system, Metrics::new(FONT_SIZE, FONT_SIZE * 1.2));
    let mut out: Vec<Vec<Glyph>> = Vec::with_capacity(scene::LABELS.len());
    for (i, label) in scene::LABELS.iter().enumerate() {
        let k = &keys[i];
        buffer.set_size(Some(scene::KW), Some(scene::KH));
        buffer.set_wrap(Wrap::None);
        let attrs = Attrs::new().family(cosmic_text::Family::Name(&family));
        buffer.set_text(
            label,
            &attrs,
            Shaping::Advanced,
            Some(cosmic_text::Align::Center),
        );
        buffer.shape_until_scroll(&mut font_system, false);

        // OpenType baseline roughly centered in the cap (bitras centers
        // by measured ink; for a perf harness this is close enough and
        // identical for every label).
        let baseline = k.y + scene::KH * 0.5 + FONT_SIZE * 0.35;
        let mut glyphs = Vec::new();
        for run in buffer.layout_runs() {
            for g in run.glyphs {
                glyphs.push(Glyph {
                    id: u32::from(g.glyph_id),
                    x: k.x + g.x + g.x_offset * g.font_size,
                    y: baseline + g.y - g.y_offset * g.font_size,
                });
            }
        }
        assert!(
            !glyphs.is_empty(),
            "label {label:?} shaped to zero glyphs (font lacks coverage?)"
        );
        out.push(glyphs);
    }
    (font, out)
}

/// Record one frame (geometry always; text when `full`).
fn record_frame(
    ctx: &mut RenderContext,
    resources: &mut Resources,
    key_paths: &[kurbo::BezPath],
    text: Option<(&FontData, &[Vec<Glyph>])>,
) {
    ctx.reset();
    for path in key_paths {
        ctx.set_paint(solid(scene::FILL.0, scene::FILL.1, scene::FILL.2, scene::FILL.3));
        ctx.fill_path(path);
        ctx.set_paint(solid(
            scene::BORDER.0,
            scene::BORDER.1,
            scene::BORDER.2,
            scene::BORDER.3,
        ));
        ctx.set_stroke(kurbo::Stroke::new(1.0));
        ctx.stroke_path(path);
    }
    if let Some((font, labels)) = text {
        ctx.set_paint(solid(TEXT_RGB.0, TEXT_RGB.1, TEXT_RGB.2, 255));
        for glyphs in labels {
            ctx.glyph_run(resources, font)
                .font_size(FONT_SIZE)
                .fill_glyphs(glyphs.iter().copied())
                .expect("vello_cpu glyph_run fill failed");
        }
    }
    ctx.flush();
}

pub fn run(full: bool, frames: usize) {
    let settings = RasterizerSettings {
        render_mode: RenderMode::OptimizeSpeed,
        ..Default::default()
    };

    let mut render_settings = RenderSettings::default();
    if let Ok(n) = std::env::var("BITRAS_VELLO_THREADS") {
        render_settings.num_threads = n.parse().expect("BITRAS_VELLO_THREADS must be a number");
    }

    let text: Option<(FontData, Vec<Vec<Glyph>>)> = if full {
        let path = find_font_file().unwrap_or_else(|| {
            panic!(
                "no Arabic+Latin covering font found; set BITRAS_BENCH_FONT to a font file \
                 (e.g. DejaVuSans.ttf)"
            )
        });
        Some(shape_labels(&path))
    } else {
        None
    };

    let mut ctx = RenderContext::new_with(W, H, render_settings);
    let threads = ctx.render_settings().num_threads;
    let mut resources = Resources::new();
    let mut pixmap = Pixmap::new(W, H);

    let key_paths = build_key_paths();
    let keys = scene::keys();
    let nodes = keys.len();
    let glyph_count: usize = text
        .as_ref()
        .map(|(_, l)| l.iter().map(Vec::len).sum())
        .unwrap_or(0);
    let cmds = nodes * 2 + text.as_ref().map_or(0, |_| scene::LABELS.len());

    eprintln!(
        "[bench-compare vello] nodes={nodes} cmds={cmds} glyphs={glyph_count} frames={frames} threads={threads} full={full}"
    );

    let warmup = frames.min(scene::WARMUP);
    let measured = frames - warmup;

    // Warmup -- mirror bitras path so caches/allocations settle.
    for _ in 0..warmup {
        record_frame(
            &mut ctx,
            &mut resources,
            &key_paths,
            text.as_ref().map(|(f, l)| (f, l.as_slice())),
        );
        ctx.render_with(&mut pixmap, &mut resources, settings);
    }

    print!("[");
    for i in 0..measured {
        // Record phase (fill/stroke/glyph dispatch).
        let t_rec = Instant::now();
        record_frame(
            &mut ctx,
            &mut resources,
            &key_paths,
            text.as_ref().map(|(f, l)| (f, l.as_slice())),
        );
        let record_us = t_rec.elapsed().as_micros() as u64;

        // Raster phase: resolve recorded scene into the pixmap.
        let t_rast = Instant::now();
        ctx.render_with(&mut pixmap, &mut resources, settings);
        let raster_us = t_rast.elapsed().as_micros() as u64;

        let frame_us = record_us + raster_us;
        let (rss, hwm) = self_rss();

        if i > 0 {
            print!(",");
        }
        print!(
            "{{\"frame\":{},\"nodes\":{},\"commands\":{},\"glyph_count\":{},\"threads\":{},\"text\":{},\"raster_us\":{},\"record_us\":{},\"frame_us\":{},\"rss_kb\":{},\"hwm_kb\":{}}}",
            warmup + i + 1,
            nodes,
            cmds,
            glyph_count,
            threads,
            u8::from(full),
            raster_us,
            record_us,
            frame_us,
            rss,
            hwm,
        );
    }
    println!("]");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shaped labels must actually rasterize: painted text-color
    /// pixels appear inside key caps, and shaping produced real glyph
    /// IDs (not only .notdef boxes).
    #[test]
    fn vello_full_rasterizes_text() {
        let Some(path) = find_font_file() else {
            panic!("no font found; set BITRAS_BENCH_FONT (see find_font_file)");
        };
        let (font, labels) = shape_labels(&path);
        let distinct: std::collections::HashSet<u32> =
            labels.iter().flat_map(|l| l.iter().map(|g| g.id)).collect();
        assert!(
            distinct.len() > 1 && !distinct.contains(&0),
            "shaping looks like .notdef-only: {distinct:?}"
        );

        let settings = RasterizerSettings::default();
        let mut ctx = RenderContext::new_with(W, H, RenderSettings::default());
        let mut resources = Resources::new();
        let mut pixmap = Pixmap::new(W, H);
        record_frame(
            &mut ctx,
            &mut resources,
            &build_key_paths(),
            Some((&font, &labels)),
        );
        ctx.render_with(&mut pixmap, &mut resources, settings);

        // Text paint is (235,235,240); count near-text pixels across the
        // whole surface. Fill is dark (41,43,51) so this isolates text.
        let text_px = pixmap
            .data()
            .iter()
            .filter(|p| p.r > 180 && p.g > 180 && p.b > 180)
            .count();
        assert!(text_px > 500, "expected rasterized label ink, got {text_px}px");
    }

    /// Multithreading setting is honored (0 threads = single-threaded
    /// dispatcher) and flush-before-render works (no panic).
    #[test]
    fn vello_multithreaded_render_roundtrip() {
        let settings = RasterizerSettings::default();
        let mut ctx = RenderContext::new_with(
            W,
            H,
            RenderSettings {
                num_threads: 2,
                ..Default::default()
            },
        );
        assert_eq!(ctx.render_settings().num_threads, 2);
        let mut resources = Resources::new();
        let mut pixmap = Pixmap::new(W, H);
        record_frame(&mut ctx, &mut resources, &build_key_paths(), None);
        ctx.render_with(&mut pixmap, &mut resources, settings);
        let painted = pixmap.data().iter().filter(|p| p.a > 0).count();
        assert!(painted > 10_000, "geometry did not rasterize: {painted}px");
    }
}
