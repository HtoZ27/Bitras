//! Ignored performance probe for the compiled-tracks decision
//! (plan sec.19.5): measures random-seek `evaluate(t)` cost on a
//! 32-node animation with dense (240-frame) tracks.
//! Run: `cargo test -p bitras-animation --release --test perf_evaluate -- --ignored --nocapture`

use bitras_animation::{
    AnimValue, Animation, Keyframe, NodeId, NodeKind, Property, Scene, SceneNode, Time, Track,
    ValidatedAnimation, Vec2,
};
use std::time::Instant;

#[test]
#[ignore = "performance probe; run explicitly in release mode"]
fn evaluate_random_seek_cost() {
    let nodes: Vec<SceneNode> = (0..32)
        .map(|i| SceneNode::new(NodeId(i), NodeKind::Group))
        .collect();
    let mut tracks = Vec::new();
    for n in 0..32_u32 {
        let frames: Vec<Keyframe> = (0..240)
            .map(|f| {
                let t = f as f64 / 60.0;
                Keyframe::new(
                    Time::from_seconds(t),
                    AnimValue::Vec2(Vec2::new(
                        ((f * 7 + n * 13) % 200) as f32,
                        ((f * 3 + n * 29) % 150) as f32,
                    )),
                )
            })
            .collect();
        tracks.push(Track::new(NodeId(n), Property::Position, frames));
    }
    let validated = ValidatedAnimation::try_from(Animation {
        duration: Time::from_seconds(4.0),
        frame_rate: 60.0,
        scene: Scene { nodes },
        tracks,
    })
    .unwrap();
    let mut evaluator = validated.evaluator();

    // Deterministic pseudo-random seek times (LCG).
    let mut state: u64 = 0x853c_49e6_748f_ea9b;
    let mut next_t = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) as f64 / (1u64 << 31) as f64) * 4.0
    };

    let iterations = 20_000;
    let start = Instant::now();
    let mut sink = 0.0f32;
    for _ in 0..iterations {
        let scene = evaluator.evaluate(Time::from_seconds(next_t()));
        sink += scene.states[17].world.tx;
    }
    let elapsed = start.elapsed();
    let per = elapsed.as_nanos() as f64 / iterations as f64;
    println!("evaluate: {iterations} random seeks in {elapsed:?} = {per:.0} ns/op (32 nodes x 240-frame tracks), sink={sink}");
}
