//! ram_baseline: headless R2 RAM baseline harness (bench, not shipped code).
//!
//! Renders a fixed keyboard-like scene (rounded key rects + Arabic/Latin
//! text runs) through `SoftwareBackend` for WARMUP + MEASURED frames,
//! sampling `/proc/self` VmRSS/VmHWM per frame. Stdout is a JSON array of
//! flat frame objects directly consumable by `tools/read-meta`.
//!
//! Env: BITRAS_BASELINE_FRAMES overrides total frames (min WARMUP+1) --
//! heaptrack runs use a small count. Linux-only RSS sampling; other
//! targets report rss_kb=0 with a stderr note.

use bitras_core::backend::RenderBackend;
use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::render_graph;
use bitras_core::scene::{
    Fill, Material, Node, NodeKind, RectNode, TextAlign, TextNode, VerticalAlign,
};
use bitras_software::SoftwareBackend;

const WARMUP: usize = 20;
const MEASURED: usize = 100;
const WIDTH: u32 = 900;
const HEIGHT: u32 = 320;

// Arabic key labels (shaping + ligature exercise) mixed with Latin/digits.
const LABELS: &[&str] = &[
    "ض",
    "ص",
    "ث",
    "ق",
    "ف",
    "غ",
    "ع",
    "ه",
    "خ",
    "ح",
    "ج",
    "د",
    "ش",
    "س",
    "ي",
    "ب",
    "ل",
    "ا",
    "ت",
    "ن",
    "م",
    "ك",
    "ط",
    "ئ",
    "ء",
    "ؤ",
    "ر",
    "ى",
    "ة",
    "و",
    "ز",
    "ظ",
    "ذ",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "0",
    "Q",
    "W",
    "E",
    "R",
    "T",
    "مسافة",
    "حذف",
    "إدخال",
    "شفت",
    "عربي",
    "ABC",
    "123",
];

fn keyboard_scene() -> bitras_core::scene::Scene {
    let mut scene = bitras_core::scene::Scene::new();
    let cols = 14usize;
    let kw = 58.0f32;
    let kh = 52.0f32;
    let gap = 5.0f32;
    let x0 = 8.0f32;
    let y0 = 8.0f32;
    for (i, label) in LABELS.iter().enumerate() {
        let r = i / cols;
        let c = i % cols;
        let x = x0 + c as f32 * (kw + gap);
        let y = y0 + r as f32 * (kh + gap);
        // Key cap: rounded rect with subtle fill + border.
        scene.nodes.push(Node {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Rect(RectNode {
                rect: Rect::new(x, y, kw, kh),
                border_radius: [6.0; 4],
                border_width: 1.0,
                border_color: Color::rgba(0.1, 0.1, 0.12, 1.0),
                material: Material::Solid,
                fill: Fill::Color(Color::rgba(0.16, 0.17, 0.20, 1.0)),
                shadow: None,
            }),
        });
        // Key label: centered text run (Arabic shaping path for most keys).
        scene.nodes.push(Node {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Text(TextNode {
                rect: Rect::new(x, y, kw, kh),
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
    scene
}

/// (rss_kb, hwm_kb) of this process. Linux-only; (0,0) elsewhere.
fn self_rss() -> (u64, u64) {
    #[cfg(target_os = "linux")]
    {
        let mut rss = 0u64;
        let mut hwm = 0u64;
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(v) = line.strip_prefix("VmRSS:") {
                    rss = v
                        .split_whitespace()
                        .next()
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0);
                } else if let Some(v) = line.strip_prefix("VmHWM:") {
                    hwm = v
                        .split_whitespace()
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
        eprintln!("[ram_baseline] non-Linux target: rss_kb=0");
        (0, 0)
    }
}

fn main() {
    let total: usize = std::env::var("BITRAS_BASELINE_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(WARMUP + MEASURED)
        .max(WARMUP + 1);
    let measured = total - WARMUP;

    let mut backend = SoftwareBackend::new(WIDTH, HEIGHT).expect("backend 900x320");
    let scene = keyboard_scene();
    let commands = render_graph::build(&scene);
    eprintln!(
        "[ram_baseline] nodes={} commands={} frames={total} (warmup {WARMUP})",
        scene.len(),
        commands.len()
    );

    // Warmup: populate FontSystem + shape cache, then discard timings.
    for _ in 0..WARMUP {
        backend.begin_frame();
        backend.execute(&commands);
        backend.end_frame();
        backend.take_frame_timing();
    }

    print!("[");
    for i in 0..measured {
        backend.begin_frame();
        backend.execute(&commands);
        backend.end_frame();
        let t = backend.take_frame_timing();
        let (rss, hwm) = self_rss();
        if i > 0 {
            print!(",");
        }
        print!(
            concat!(
                r#"{{"frame":{},"nodes":{},"commands":{},"raster_us":{},"cache_entries":{},"cache_hits":{},"cache_misses":"#,
                r#"{} ,"shape_cache_entries":{},"shape_cache_bytes":{},"swash_calls":{},"glyph_count":{},"rss_kb":{},"hwm_kb":{}}}"#
            ),
            WARMUP + i + 1,
            scene.len(),
            commands.len(),
            // raster_us isn't exposed by take_frame_timing (compositor measures
            // it around execute); report text_shape_us as the shaping proxy.
            t.text_shape_us + t.swash_us + t.blit_us,
            t.glyph_cache_entries,
            t.cache_hits,
            t.cache_misses,
            t.shape_cache_entries,
            t.shape_cache_bytes,
            t.swash_calls,
            t.glyph_count,
            rss,
            hwm,
        );
    }
    println!("]");
    let (_, hwm) = self_rss();
    eprintln!("[ram_baseline] done: {measured} frames, VmHWM={hwm} kB");
}
