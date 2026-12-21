//! Diagnostic driver for the Lottie compiler spike:
//! `cargo run -p bitras-animation-lottie --example lottie_report -- <file.json>`
//! Prints node/track counts and the full diagnostic report.

use bitras_animation_lottie::compile_lottie;
use std::process::exit;

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        eprintln!("usage: lottie_report <file.json>");
        exit(2);
    });
    let json = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        eprintln!("cannot read {path}: {e}");
        exit(2);
    });
    match compile_lottie(&json) {
        Ok(out) => {
            println!(
                "OK nodes={} tracks={} duration={:?}",
                out.validated.scene().nodes.len(),
                out.validated.tracks().len(),
                out.validated.duration()
            );
            println!("-- converted ({})", out.report.converted.len());
            for m in &out.report.converted {
                println!("  {m}");
            }
            println!("-- approximated ({})", out.report.approximated.len());
            for m in &out.report.approximated {
                println!("  {m}");
            }
            println!("-- unsupported ({})", out.report.unsupported.len());
            for m in &out.report.unsupported {
                println!("  {m}");
            }
        }
        Err(e) => {
            println!("ERROR {e}");
            exit(1);
        }
    }
}
