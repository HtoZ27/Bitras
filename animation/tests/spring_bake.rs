//! Spring baking cross-checked against the closed-form analytic
//! solution (computed here with std exp/sin/cos, which the crate
//! itself never uses). Plan section 19.2.

use bitras_animation::{
    Animation, NodeId, NodeKind, Property, Scene, SceneNode, SpringBake, SpringParams, Time,
    ValidatedAnimation, Vec2,
};

/// Analytic underdamped step response, zero initial velocity:
/// x(t) = to + (from-to) * e^(-zeta*w*t)
///        * (cos(wd*t) + zeta/sqrt(1-zeta^2) * sin(wd*t))
fn analytic(from: f64, to: f64, stiffness: f64, damping: f64, mass: f64, t: f64) -> f64 {
    let w = (stiffness / mass).sqrt();
    let zeta = damping / (2.0 * (stiffness * mass).sqrt());
    let wd = w * (1.0 - zeta * zeta).sqrt();
    let env = (-zeta * w * t).exp();
    to + (from - to) * env * ((wd * t).cos() + (zeta / (1.0 - zeta * zeta).sqrt()) * (wd * t).sin())
}

#[test]
fn baked_track_tracks_analytic_solution() {
    let (k, c, m) = (25.0_f64, 3.0_f64, 1.0_f64); // zeta = 0.3, underdamped
    let duration = 5.0;
    let epsilon = 0.002_f32;
    let track = SpringBake::new(
        NodeId(0),
        Property::Position,
        Time::ZERO,
        duration,
        SpringParams::new(k, c, m),
        epsilon,
    )
    .vec2(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.4))
    .unwrap();

    // Adaptive bake must be far sparser than the 480 Hz dense grid
    // (2400 samples for 5 s).
    assert!(
        track.keyframes.len() < 400,
        "bake too dense: {}",
        track.keyframes.len()
    );

    let anim = Animation {
        duration: Time::from_seconds(duration),
        frame_rate: 60.0,
        scene: Scene {
            nodes: vec![SceneNode::new(NodeId(0), NodeKind::Group)],
        },
        tracks: vec![track],
    };
    let validated = ValidatedAnimation::try_from(anim).unwrap();
    let mut evaluator = validated.evaluator();
    let mut max_err = 0.0_f64;
    for i in 0..=100 {
        let t = duration * f64::from(i) / 100.0;
        let scene = evaluator.evaluate(Time::from_seconds(t)).clone();
        // Root group: world translation == animated position.
        let (x, y) = (scene.states[0].world.tx, scene.states[0].world.ty);
        let ex = analytic(0.0, 1.0, k, c, m, t);
        let ey = analytic(0.0, 0.4, k, c, m, t);
        max_err = max_err.max((f64::from(x) - ex).abs());
        max_err = max_err.max((f64::from(y) - ey).abs());
    }
    assert!(
        max_err < 0.01,
        "baked curve deviates from analytic by {max_err} (epsilon={epsilon})"
    );
}
