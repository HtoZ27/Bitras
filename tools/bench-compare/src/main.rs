//! bench-compare: headless perf harness comparing bitras software
//! backend against vello_cpu (the renderer iced 0.15 uses).
//!
//! Isolated crate (NOT in workspace.members) so adding vello_cpu as a
//! dev-only dependency cannot pollute production dependency resolution.
//!
//! Usage:
//!   cargo run --release --manifest-path tools/bench-compare/Cargo.toml -- geom
//!   cargo run --release --manifest-path tools/bench-compare/Cargo.toml -- full
//!   cargo run --release --manifest-path tools/bench-compare/Cargo.toml -- vello
//!   cargo run --release --manifest-path tools/bench-compare/Cargo.toml -- vello-full
//!
//! `geom`/`vello` are the geometry parity pair; `full`/`vello-full`
//! add the Arabic/Latin labels. Each prints a JSON array of flat
//! frame objects for tools/read-meta.

mod bitras;
mod scene;
mod vello;

use std::env;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mode = args.first().map(|s| s.as_str()).unwrap_or("geom");

    let frames: usize = env::var("BITRAS_BASELINE_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(scene::WARMUP + scene::MEASURED)
        .max(scene::WARMUP + 1);

    match mode {
        "geom" => bitras::run(false, frames),
        "full" => bitras::run(true, frames),
        "vello" => vello::run(false, frames),
        "vello-full" => vello::run(true, frames),
        "vello-cpu" => bitras::run_vello_cpu(false, frames),
        "vello-cpu-full" => bitras::run_vello_cpu(true, frames),
        other => {
            eprintln!("[bench-compare] unknown mode: {other} (geom|full|vello|vello-full|vello-cpu|vello-cpu-full)");
            std::process::exit(2);
        }
    }
}
