//! bitras runner for bench-compare.
//!
//! Renders a fixed keyboard-like scene through SoftwareBackend and reports
//! per-frame raster_us (wall-clock around begin/execute/end) plus all
//! timing/cache counters. Mirrors backends/software/examples/ram_baseline.rs
//! so the bitras number here is directly comparable to existing baselines.
//!
//! `full` adds the Arabic/Latin label text runs (the real OSK workload);
//! `geom` renders only the rect+border key caps (the parity scene used to
//! compare against vello_cpu, which draws no text in this harness).

use bitras_core::backend::{BackendSurface, RenderBackend};
use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::render_graph;
use bitras_core::scene::{
    Fill, Material, Node, NodeKind, RectNode, TextAlign, TextNode, VerticalAlign,
};
use bitras_software::SoftwareBackend;
use std::time::Instant;

use crate::scene;

pub const WIDTH: u32 = 900;
pub const HEIGHT: u32 = 320;

fn css_color(c: (u8, u8, u8, u8)) -> Color {
    Color::rgba(
        c.0 as f32 / 255.0,
        c.1 as f32 / 255.0,
        c.2 as f32 / 255.0,
        c.3 as f32 / 255.0,
    )
}

fn build_geom_scene() -> bitras_core::scene::Scene {
    let mut s = bitras_core::scene::Scene::new();
    for k in scene::keys() {
        s.nodes.push(Node {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Rect(RectNode {
                rect: Rect::new(k.x, k.y, k.w, k.h),
                border_radius: [k.radius; 4],
                border_width: 1.0,
                border_color: css_color(scene::BORDER),
                material: Material::Solid,
                fill: Fill::Color(css_color(scene::FILL)),
                shadow: None,
            }),
        });
    }
    s
}

fn build_full_scene() -> bitras_core::scene::Scene {
    let mut s = build_geom_scene();
    let keys = scene::keys();
    for (i, label) in scene::LABELS.iter().enumerate() {
        let k = &keys[i];
        s.nodes.push(Node {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Text(TextNode {
                rect: Rect::new(k.x, k.y, k.w, k.h),
                text: label.to_string(),
                font: Default::default(),
                font_size: 20.0,
                color: Color::rgba(0.92, 0.92, 0.94, 1.0),
                horizontal_align: TextAlign::Center,
                vertical_align: VerticalAlign::Center,
                direction: Default::default(),
                ..TextNode::default()
            }),
        });
    }
    s
}

fn self_rss() -> (u64, u64) {
    #[cfg(target_os = "linux")]
    {
        let mut rss = 0u64;
        let mut hwm = 0u64;
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(v) = line.strip_prefix("VmRSS:") {
                    rss = v.split_whitespace()
                        .next()
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0);
                } else if let Some(v) = line.strip_prefix("VmHWM:") {
                    hwm = v.split_whitespace()
                        .next()
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0);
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

/// Run the given scene and emit a JSON array of frame objects to stdout.
pub fn run(full: bool, frames: usize) {
    let mut backend = SoftwareBackend::new(WIDTH, HEIGHT).expect("SoftwareBackend");
    run_with(&mut backend, full, frames, "bitras");
}

/// WP-05b: same harness through the `bitras-vello-cpu` wrapper, so
/// its translate/native/fallback costs are measured end to end
/// (the raw `vello` modes bypass the wrapper entirely).
pub fn run_vello_cpu(full: bool, frames: usize) {
    let mut backend =
        bitras_vello_cpu::VelloCpuBackend::new(WIDTH, HEIGHT).expect("VelloCpuBackend");
    run_with(&mut backend, full, frames, "bitras-vello-cpu");
}

fn run_with<B: BackendSurface>(backend: &mut B, full: bool, frames: usize, label: &str) {
    let scene_obj = if full { build_full_scene() } else { build_geom_scene() };
    let commands = render_graph::build(&scene_obj);
    let nodes = scene_obj.len();
    let cmds = commands.len();
    eprintln!("[bench-compare {label}] nodes={nodes} cmds={cmds} full={full} frames={frames}");

    // Warmup (same pattern as ram_baseline) to populate caches.
    let warmup = frames.min(scene::WARMUP);
    let measured = frames - warmup;
    for _ in 0..warmup {
        backend.begin_frame();
        backend.execute(&commands);
        backend.end_frame();
        backend.take_frame_timing();
    }

    print!("[");
    for i in 0..measured {
        let t1 = Instant::now();
        backend.begin_frame();
        backend.execute(&commands);
        backend.end_frame();
        let raster_us = t1.elapsed().as_micros() as u64;
        let t = backend.take_frame_timing();
        let (rss, hwm) = self_rss();
        if i > 0 {
            print!(",");
        }
        print!(
            "{{\"frame\":{},\"nodes\":{},\"commands\":{},\"raster_us\":{},\"cache_entries\":{},\"cache_hits\":{},\"cache_misses\":{},\"shape_cache_entries\":{},\"shape_cache_bytes\":{},\"swash_calls\":{},\"glyph_count\":{},\"rect_us\":{},\"border_us\":{},\"text_shape_us\":{},\"swash_us\":{},\"blit_us\":{},\"atlas_drops\":{},\"cache_evictions\":{},\"shape_calls\":{},\"layout_calls\":{},\"rss_kb\":{},\"hwm_kb\":{}}}",
            warmup + i + 1,
            nodes,
            cmds,
            raster_us,
            t.glyph_cache_entries,
            t.cache_hits,
            t.cache_misses,
            t.shape_cache_entries,
            t.shape_cache_bytes,
            t.swash_calls,
            t.glyph_count,
            t.rect_us,
            t.border_us,
            t.text_shape_us,
            t.swash_us,
            t.blit_us,
            t.atlas_drops,
            t.cache_evictions,
            t.shape_calls,
            t.layout_calls,
            rss,
            hwm,
        );
    }
    println!("]");
}
