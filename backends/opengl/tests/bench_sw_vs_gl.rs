//! Phase 0 -- Atomic decision gate: software vs GL CPU/RSS comparison.
//!
//! Renders a realistic OSK keyboard layout (60+ keys with text labels) for
//! many frames, measuring per-frame wall time and RSS. The GL path requires
//! a headless EGL pbuffer; hardware GL is required and software rasterizers
//! (llvmpipe/softpipe/swrast/swiftshader) are rejected instead of deferred.
//!
//! Benchmark tests are #[ignore]d so cargo test health suites do not run
//! them; CI runs them in the separate hardware-GPU perf-gpu job via
//! scripts/ci-perf-gpu.sh (release, strict, surfaceless EGL). Thresholds and
//! report schema are documented in docs/perf-sw-vs-gl.md.
//!
//! Decision criterion (atomic):
//!   FAIL when GL regresses >20% CPU AND >30% RSS versus software; PASS if
//!   either budget is met (see docs/perf-sw-vs-gl.md).

#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use bitras_core::backend::RenderBackend;
use bitras_core::color::Color;
use bitras_core::command::RenderCommand;
use bitras_core::geometry::Rect;
use bitras_core::resources::handle::FontDescriptor;
use bitras_core::scene::TextAlign;
use bitras_opengl::OpenGLBackend;

#[path = "support/egl.rs"]
mod egl_support;

const W: u32 = 800;
const H: u32 = 320;
const FRAMES: usize = 120;
const CPU_LIMIT_PCT: f64 = 20.0;
const RSS_LIMIT_PCT: f64 = 30.0;
const RSS_FLOOR_KB: i64 = 1024;
const REPORT_SCHEMA: &str = "bitras-perf-sw-vs-gl/v1";

/// Benchmark measurements (especially process RSS) must not overlap between
/// the three tests in this binary.
static BENCH_LOCK: Mutex<()> = Mutex::new(());

fn bench_lock() -> MutexGuard<'static, ()> {
    BENCH_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

// -- Helpers ------------------------------------------------------------------

/// VmRSS in kilobytes.
fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            for line in s.lines() {
                if let Some(val) = line.strip_prefix("VmRSS:") {
                    return val.trim().strip_suffix(" kB").and_then(|v| v.parse().ok());
                }
            }
            None
        })
        .unwrap_or(0)
}

/// Generate a realistic OSK scene: 6 rows x 10 columns of keys with text labels.
fn osk_commands() -> Vec<RenderCommand> {
    let mut cmds = Vec::with_capacity(300);
    // Background
    cmds.push(RenderCommand::fill_rect(
        Rect::new(0.0, 0.0, W as f32, H as f32),
        Color::rgba(0.07, 0.07, 0.09, 1.0),
    ));

    let key_w = 68.0f32;
    let key_h = 40.0f32;
    let gap = 4.0f32;
    let pad_x = 12.0f32;
    let pad_y = 8.0f32;
    let row_labels = [
        "QWERTYUIOP",
        "ASDFGHJKL;",
        "ZXCVBNM,./",
        "1234567890",
        "EFGHIJKLMN",
        "OPQRSTUVWX",
    ];

    for (row_i, row) in row_labels.iter().enumerate() {
        let y = pad_y + row_i as f32 * (key_h + gap);
        for (col_i, ch) in row.chars().enumerate() {
            let x = pad_x + col_i as f32 * (key_w + gap);
            let cr = [6.0f32; 4];

            // Key face
            cmds.push(RenderCommand::FillRect {
                rect: Rect::new(x, y, key_w, key_h),
                color: Color::rgba(0.18, 0.18, 0.22, 1.0),
                border_radius: cr,
            });

            // Key stroke
            cmds.push(RenderCommand::StrokeRect {
                rect: Rect::new(x, y, key_w, key_h),
                color: Color::rgba(0.35, 0.35, 0.40, 1.0),
                width: 1.0,
                border_radius: cr,
            });

            // Key label
            let label = ch.to_string();
            let text_rect = Rect::new(x + 4.0, y + 6.0, key_w - 8.0, key_h - 12.0);
            cmds.push(RenderCommand::DrawTextRun {
                text: label,
                rect: text_rect,
                font: FontDescriptor::default(),
                font_size: 16.0,
                color: Color::rgba(0.90, 0.90, 0.92, 1.0),
                horizontal_align: TextAlign::Center,
                vertical_align: bitras_core::scene::VerticalAlign::Center,
                direction: bitras_core::scene::TextDirection::Ltr,
                line_height: None,
                wrapping: bitras_core::scene::TextWrap::None,
                letter_spacing: 0.0,
                ellipsize: bitras_core::scene::EllipsizeMode::Off,
                spans: Vec::new(),
                fill_gradient: None,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
            });
        }
    }

    cmds.push(RenderCommand::stroke_rect(
        Rect::new(0.0, 0.0, W as f32, H as f32),
        Color::rgba(0.4, 0.4, 0.45, 1.0),
        2.0,
    ));

    cmds
}

/// Benchmark a backend: run FRAMES frames, return (total_elapsed, timing_sum).
fn bench<B: RenderBackend>(
    backend: &mut B,
    cmds: &[RenderCommand],
) -> (std::time::Duration, Vec<BenchmarkRow>) {
    let mut rows = Vec::new();

    let total_start = Instant::now();
    for _ in 0..FRAMES {
        backend.begin_frame();
        let t0 = Instant::now();
        backend.execute(cmds);
        let t_exec = t0.elapsed();
        backend.end_frame();
        rows.push(BenchmarkRow { exec: t_exec });
    }
    (total_start.elapsed(), rows)
}

#[derive(Clone)]
struct BenchmarkRow {
    exec: std::time::Duration,
}

fn is_software_renderer(renderer: &str) -> bool {
    let lower = renderer.to_ascii_lowercase();
    lower.contains("llvmpipe")
        || lower.contains("softpipe")
        || lower.contains("swrast")
        || lower.contains("swiftshader")
        || lower.contains("software")
}

fn cpu_diff_pct(sw_avg_us: f64, gl_avg_us: f64) -> f64 {
    if gl_avg_us < sw_avg_us {
        (sw_avg_us - gl_avg_us) / sw_avg_us * 100.0
    } else {
        -((gl_avg_us - sw_avg_us) / sw_avg_us * 100.0)
    }
}

fn rss_diff_pct(sw_delta_rss: i64, gl_delta_rss: i64) -> f64 {
    if gl_delta_rss < sw_delta_rss {
        (sw_delta_rss - gl_delta_rss) as f64 / sw_delta_rss.max(1) as f64 * 100.0
    } else {
        -(gl_delta_rss - sw_delta_rss) as f64 / sw_delta_rss.max(1) as f64 * 100.0
    }
}

fn gate_passes(sw_avg_us: f64, gl_avg_us: f64, sw_delta_rss: i64, gl_delta_rss: i64) -> bool {
    let cpu_ok = gl_avg_us <= sw_avg_us * (1.0 + CPU_LIMIT_PCT / 100.0);
    let rss_budget =
        sw_delta_rss + (sw_delta_rss.max(RSS_FLOOR_KB) as f64 * RSS_LIMIT_PCT / 100.0) as i64;
    let rss_ok = gl_delta_rss <= rss_budget;
    cpu_ok || rss_ok
}

fn json_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

fn json_frames(rows: &[BenchmarkRow]) -> String {
    let mut out = String::from("[");
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&row.exec.as_micros().to_string());
    }
    out.push(']');
    out
}

fn report_path() -> PathBuf {
    std::env::var_os("BITRAS_PERF_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/perf-sw-vs-gl.json")
        })
}

struct Phase0Report<'a> {
    renderer: &'a str,
    sw_avg_us: u128,
    gl_avg_us: u128,
    sw_delta_rss: i64,
    gl_delta_rss: i64,
    cpu_diff_pct: f64,
    rss_diff_pct: f64,
    software_renderer: bool,
    gate: &'a str,
    reason: Option<&'a str>,
    sw_frames: &'a [BenchmarkRow],
    gl_frames: &'a [BenchmarkRow],
}

impl Phase0Report<'_> {
    fn write(&self) {
        let path = report_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .unwrap_or_else(|e| panic!("create report dir {}: {e}", parent.display()));
        }
        let commit = std::env::var("GITHUB_SHA")
            .or_else(|_| std::env::var("BITRAS_COMMIT"))
            .unwrap_or_default();
        let runner = std::env::var("RUNNER_NAME").unwrap_or_default();
        let reason = self.reason.map(json_escape).unwrap_or_default();
        let json = format!(
            concat!(
                "{{\n",
                "  \"schema\": \"{}\",\n",
                "  \"commit\": \"{}\",\n",
                "  \"runner\": \"{}\",\n",
                "  \"renderer\": \"{}\",\n",
                "  \"width\": {},\n",
                "  \"height\": {},\n",
                "  \"frames\": {},\n",
                "  \"sw_avg_us\": {},\n",
                "  \"gl_avg_us\": {},\n",
                "  \"sw_fps\": {:.2},\n",
                "  \"gl_fps\": {:.2},\n",
                "  \"sw_rss_delta_kb\": {},\n",
                "  \"gl_rss_delta_kb\": {},\n",
                "  \"cpu_diff_pct\": {:.3},\n",
                "  \"rss_diff_pct\": {:.3},\n",
                "  \"cpu_limit_pct\": {:.1},\n",
                "  \"rss_limit_pct\": {:.1},\n",
                "  \"rss_base_floor_kb\": {},\n",
                "  \"software_renderer\": {},\n",
                "  \"gate\": \"{}\",\n",
                "  \"reason\": \"{}\",\n",
                "  \"sw_frame_us\": {},\n",
                "  \"gl_frame_us\": {}\n",
                "}}\n"
            ),
            REPORT_SCHEMA,
            json_escape(&commit),
            json_escape(&runner),
            json_escape(self.renderer),
            W,
            H,
            FRAMES,
            self.sw_avg_us,
            self.gl_avg_us,
            1_000_000.0 / self.sw_avg_us as f64,
            1_000_000.0 / self.gl_avg_us as f64,
            self.sw_delta_rss,
            self.gl_delta_rss,
            self.cpu_diff_pct,
            self.rss_diff_pct,
            CPU_LIMIT_PCT,
            RSS_LIMIT_PCT,
            RSS_FLOOR_KB,
            self.software_renderer,
            self.gate,
            reason,
            json_frames(self.sw_frames),
            json_frames(self.gl_frames),
        );
        fs::write(&path, json).unwrap_or_else(|e| panic!("write report {}: {e}", path.display()));
    }
}

// -- Tests --------------------------------------------------------------------

/// Software-only baseline probe (ignored perf benchmark, no EGL required).
#[test]
#[ignore = "perf benchmark: run via scripts/ci-perf-gpu.sh on a hardware GL runner"]
fn bench_software_baseline() {
    let _guard = bench_lock();
    let mut sw = bitras_software::SoftwareBackend::new(W, H)
        .expect("SoftwareBackend::new failed — zero dimensions?");

    let cmds = osk_commands();
    let rss_before = rss_kb();
    let (elapsed, _) = bench(&mut sw, &cmds);
    let rss_after = rss_kb();

    let avg_us = elapsed.as_micros() / FRAMES as u128;
    println!("=== PHASE 0: Software Backend ===");
    println!("  Total {FRAMES} frames : {:.2?}", elapsed);
    println!(
        "  Per-frame avg  : {avg_us} µs ({:.2} ms)",
        avg_us as f64 / 1000.0
    );
    println!("  Per-frame avg  : {:.1} FPS", 1_000_000.0 / avg_us as f64);
    println!("  RSS before     : {rss_before} kB");
    println!("  RSS after      : {rss_after} kB");
    println!(
        "  RSS delta      : {} kB",
        rss_after as i64 - rss_before as i64
    );
    let ft = sw.take_frame_timing();
    println!("  Glyph count    : {}", ft.glyph_count);
    println!("  Swash calls    : {}", ft.swash_calls);
    println!("  Cache misses   : {}", ft.cache_misses);
}

/// GL headless benchmark probe (ignored perf benchmark; run on hardware GL).
#[test]
#[ignore = "perf benchmark: run via scripts/ci-perf-gpu.sh on a hardware GL runner"]
fn bench_gl_headless() {
    let _guard = bench_lock();

    egl_support::with_headless_gl(
        W,
        H,
        "bench_gl_headless",
        |gl, w, h| OpenGLBackend::new(gl, w, h).expect("opengl backend init"),
        |gl_backend| {
            let cmds = osk_commands();
            let rss_before = rss_kb();
            let (elapsed, _) = bench(gl_backend, &cmds);
            let rss_after = rss_kb();

            let avg_us = elapsed.as_micros() / FRAMES as u128;
            println!("=== PHASE 0: OpenGL Backend (GL 3.3 EGL pbuffer) ===");
            println!("  Total {FRAMES} frames : {:.2?}", elapsed);
            println!(
                "  Per-frame avg  : {avg_us} µs ({:.2} ms)",
                avg_us as f64 / 1000.0
            );
            println!("  Per-frame avg  : {:.1} FPS", 1_000_000.0 / avg_us as f64);
            println!("  RSS before     : {rss_before} kB");
            println!("  RSS after      : {rss_after} kB");
            println!(
                "  RSS delta      : {} kB",
                rss_after as i64 - rss_before as i64
            );
        },
    );
}

/// Atomic gate: run both backends on hardware GL and write the verdict.
///
/// Ignored perf gate: CI runs it in the hardware perf-gpu job via
/// scripts/ci-perf-gpu.sh; strict mode fails on missing or software GL.
#[test]
#[ignore = "perf gate: run via scripts/ci-perf-gpu.sh on a hardware GL runner"]
fn phase0_atomic_gate_decision() {
    use glow::HasContext as _;

    let _guard = bench_lock();
    let cmds = osk_commands();

    // --- Software baseline (always runs) ---
    let mut sw = bitras_software::SoftwareBackend::new(W, H).expect("SoftwareBackend::new failed");
    let rss_before_sw = rss_kb();
    let (sw_elapsed, sw_rows) = bench(&mut sw, &cmds);
    let rss_after_sw = rss_kb();
    let sw_avg_us = sw_elapsed.as_micros() / FRAMES as u128;
    let sw_ft = sw.take_frame_timing();

    // --- GL attempt (shared EGL lifecycle, serialized and display-cached) ---
    // (avg_us, rss_before, rss_after, renderer, rows) recorded by the callback.
    let mut gl_measurement: Option<(u128, u64, u64, String, Vec<BenchmarkRow>)> = None;
    egl_support::with_headless_gl(
        W,
        H,
        "phase0_atomic_gate_decision",
        |gl, w, h| {
            let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
            (
                OpenGLBackend::new(gl, w, h).expect("opengl backend init"),
                renderer,
            )
        },
        |(gl_backend, renderer)| {
            let rss_before_gl = rss_kb();
            let (gl_elapsed, gl_rows) = bench(gl_backend, &cmds);
            let rss_after_gl = rss_kb();
            gl_measurement = Some((
                gl_elapsed.as_micros() / FRAMES as u128,
                rss_before_gl,
                rss_after_gl,
                renderer.clone(),
                gl_rows,
            ));
        },
    );
    let Some((gl_avg_us, rss_before_gl, rss_after_gl, renderer, gl_rows)) = gl_measurement else {
        println!("=== PHASE 0 ATOMIC GATE ===");
        println!("Hardware GL unavailable -- no gate verdict (non-strict SKIP).");
        println!("  SW avg  : {sw_avg_us} us/frame");
        println!("  GL      : N/A (no hardware EGL)");
        println!("  DECISION: SKIP -- software-only baseline recorded.");
        return;
    };

    let sw_avg_f64 = sw_avg_us as f64;
    let gl_avg_f64 = gl_avg_us as f64;
    let sw_delta_rss = rss_after_sw as i64 - rss_before_sw as i64;
    let gl_delta_rss = rss_after_gl as i64 - rss_before_gl as i64;
    let cpu_diff = cpu_diff_pct(sw_avg_f64, gl_avg_f64);
    let rss_diff = rss_diff_pct(sw_delta_rss, gl_delta_rss);
    let software_renderer = is_software_renderer(&renderer);
    let strict = std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some();

    if software_renderer {
        Phase0Report {
            renderer: &renderer,
            sw_avg_us,
            gl_avg_us,
            sw_delta_rss,
            gl_delta_rss,
            cpu_diff_pct: cpu_diff,
            rss_diff_pct: rss_diff,
            software_renderer: true,
            gate: if strict { "fail" } else { "skip" },
            reason: Some("software renderer is not hardware GL"),
            sw_frames: &sw_rows,
            gl_frames: &gl_rows,
        }
        .write();
        if strict {
            panic!(
                "BITRAS_STRICT_GPU_TESTS: hardware GL required, got software renderer ({renderer})"
            );
        }
        eprintln!(
            "SKIP phase0_atomic_gate_decision: software renderer ({renderer}) is not hardware GL"
        );
        println!("=== PHASE 0 ATOMIC GATE ===");
        println!("  SW avg  : {sw_avg_us} us/frame");
        println!("  GL avg  : {gl_avg_us} us/frame");
        println!("  Renderer: {renderer}");
        println!("  DECISION: SKIP -- software renderer is not hardware GL");
        return;
    }

    let gate_ok = gate_passes(sw_avg_f64, gl_avg_f64, sw_delta_rss, gl_delta_rss);
    Phase0Report {
        renderer: &renderer,
        sw_avg_us,
        gl_avg_us,
        sw_delta_rss,
        gl_delta_rss,
        cpu_diff_pct: cpu_diff,
        rss_diff_pct: rss_diff,
        software_renderer: false,
        gate: if gate_ok { "pass" } else { "fail" },
        reason: None,
        sw_frames: &sw_rows,
        gl_frames: &gl_rows,
    }
    .write();

    println!("╔════════════════════════════════════════════════════════════════╗");
    println!("║              PHASE 0 — ATOMIC DECISION GATE                  ║");
    println!("║          Software vs OpenGL  ({FRAMES} frames × {W}×{H})           ║");
    println!("╠════════════════════════════════════════════════════════════════╣");
    println!("║ Metric            │  Software  │  OpenGL   │  Delta           ║");
    println!("╠════════════════════════════════════════════════════════════════╣");
    println!("║ Per-frame avg     │  {sw_avg_us:>8}µs │  {gl_avg_us:>8}µs │  CPU Δ {cpu_diff:>+.1}%       ║");
    println!(
        "║ FPS               │  {:>8.1}  │  {:>8.1}  │                   ║",
        1_000_000.0 / sw_avg_f64,
        1_000_000.0 / gl_avg_f64
    );
    println!(
        "║ RSS Δ (kB)        │  {:>8}  │  {:>8}  │  RSS Δ {rss_diff:>+.1}%       ║",
        sw_delta_rss, gl_delta_rss
    );
    println!(
        "║ Glyph count       │  {:>8}  │     N/A   │                   ║",
        sw_ft.glyph_count
    );
    println!("╠════════════════════════════════════════════════════════════════╣");

    if gate_ok {
        println!("║ GATE: PASS  — GL has ≤20% CPU regression or ≤30% RSS bloat  ║");
        println!("║ DECISION: Continue GL as production (M1–M4 proceed).         ║");
    } else {
        println!("║ GATE: FAIL  — GL regresses >20% CPU AND >30% RSS            ║");
        println!("║ DECISION: Mark GL experimental; software remains production  ║");
        println!("║           default. M1–M4 optional for GPU-accelerated tests  ║");
    }
    println!("╚════════════════════════════════════════════════════════════════╝");

    println!(
        "\n[phase0-report] sw_avg_us={sw_avg_us} gl_avg_us={gl_avg_us} sw_rss={sw_delta_rss}kB gl_rss={gl_delta_rss}kB cpu_diff={cpu_diff:.1}% rss_diff={rss_diff:.1}% renderer={renderer} gate={}",
        if gate_ok { "PASS" } else { "FAIL" }
    );
    if !gate_ok {
        // TS-2: a failed gate must fail the test, not just print.
        panic!(
            "phase0 gate FAIL: GL regresses >20% CPU and >30% RSS (sw_avg_us={sw_avg_us}, gl_avg_us={gl_avg_us}, sw_rss_delta_kb={sw_delta_rss}, gl_rss_delta_kb={gl_delta_rss}, renderer={renderer})"
        );
    }
}

#[test]
fn software_renderer_names_are_rejected() {
    assert!(is_software_renderer("llvmpipe (LLVM 20.1.2, 256 bits)"));
    assert!(is_software_renderer("Mesa softpipe"));
    assert!(is_software_renderer("SWRAST"));
    assert!(is_software_renderer("Google SwiftShader"));
    assert!(is_software_renderer("software rasterizer"));
    assert!(!is_software_renderer("NVIDIA GeForce GT 1030/PCIe/SSE2"));
    assert!(!is_software_renderer("AMD Radeon RX 6800"));
}

#[test]
fn phase0_gate_fails_only_when_cpu_and_rss_regress() {
    // Either budget passing is enough (atomic OR policy).
    assert!(gate_passes(1000.0, 1200.0, 1000, 2000));
    assert!(gate_passes(1000.0, 1500.0, 1000, 1300));
    // RSS budget floor: max(sw_delta, 1024 kB) * 30% = 307 kB when sw_delta is small.
    assert!(gate_passes(1000.0, 1500.0, 100, 407));
    assert!(!gate_passes(1000.0, 1500.0, 100, 408));
    assert!(gate_passes(1000.0, 1500.0, 1000, 1307));
    assert!(!gate_passes(1000.0, 1500.0, 1000, 1308));
    assert!(
        !gate_passes(1000.0, 1201.0, 2000, 2601),
        ">20% CPU and >30% RSS regression must fail the gate"
    );
}
