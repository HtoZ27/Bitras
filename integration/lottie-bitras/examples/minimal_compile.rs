//! Minimal end-to-end example: compile a small Lottie composition
//! (one shape layer, keyframed position, solid fill) into validated
//! `bitras-animation` IR and evaluate its midpoint.
//!
//! Run: `cargo run -p bitras-animation-lottie --example minimal_compile`

use bitras_animation::Time;
use bitras_animation_lottie::compile_lottie;

/// One shape layer (10x10 square) whose position keyframes linearly
/// from x=0 to x=90 over 30 frames at 30 fps (1 second).
const JSON: &str = r##"{
  "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
  "layers": [{
    "ind": 1, "ty": 4, "nm": "Sq",
    "ks": {
      "o": {"a": 0, "k": [100]},
      "r": {"a": 0, "k": [0]},
      "p": {"a": 1, "k": [{"t": 0, "s": [0, 0]}, {"t": 30, "s": [90, 0]}]},
      "a": {"a": 0, "k": [0, 0]},
      "s": {"a": 0, "k": [100, 100]}
    },
    "shapes": [{"ty": "gr", "it": [
      {"ty": "sh", "ks": {"a": 0, "k": {
        "v": [[0, 0], [10, 0], [10, 10], [0, 10]],
        "i": [[0, 0], [0, 0], [0, 0], [0, 0]],
        "o": [[0, 0], [0, 0], [0, 0], [0, 0]],
        "c": true}}},
      {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
      {"ty": "tr", "p": {"a": 0, "k": [50, 50]}, "a": {"a": 0, "k": [5, 5]},
       "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]}, "o": {"a": 0, "k": [100]}}
    ]}]
  }]
}"##;

fn main() {
    let out = compile_lottie(JSON).expect("embedded fixture compiles");

    println!("duration_seconds={}", out.validated.duration().seconds());
    println!(
        "nodes={} tracks={}",
        out.validated.scene().nodes.len(),
        out.validated.tracks().len()
    );
    println!(
        "report: converted={} approximated={} unsupported={}",
        out.report.converted.len(),
        out.report.approximated.len(),
        out.report.unsupported.len()
    );
    for m in &out.report.approximated {
        println!("  approximated: {m}");
    }
    for m in &out.report.unsupported {
        println!("  unsupported: {m}");
    }

    let mut evaluator = out.validated.evaluator();
    let scene = evaluator.evaluate(Time::from_seconds(0.5));
    println!("midpoint_layer_tx={}", scene.states[0].world.tx);
}
