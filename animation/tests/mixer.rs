//! End-user Mixer semantics (plan sec.19.1, implemented F-142):
//! normalized blend, weighted blend, additive deltas, paint
//! blending, morph blending, and construction-time errors.

use bitras_animation::{
    AnimValue, Animation, Color, Keyframe, MixError, MixMode, Mixer, NodeId, NodeKind, Path,
    PathCommand, Point, Property, Scene, SceneNode, Time, Track, ValidatedAnimation, Vec2,
};

fn group_anim(x0: f32, x1: f32, duration: f64) -> ValidatedAnimation {
    let node = SceneNode::new(NodeId(0), NodeKind::Group);
    let track = Track::new(
        NodeId(0),
        Property::Position,
        vec![
            Keyframe::new(Time::ZERO, AnimValue::Vec2(Vec2::new(x0, 0.0))),
            Keyframe::new(
                Time::from_seconds(duration),
                AnimValue::Vec2(Vec2::new(x1, 0.0)),
            ),
        ],
    );
    ValidatedAnimation::try_from(Animation {
        duration: Time::from_seconds(duration),
        frame_rate: 30.0,
        scene: Scene { nodes: vec![node] },
        tracks: vec![track],
    })
    .unwrap()
}

fn shape_anim(fill: Color, morph_to: Option<f32>) -> ValidatedAnimation {
    let square = |s: f32| {
        let p = |x: f32, y: f32| Point::new(x, y);
        Path::new(vec![
            PathCommand::MoveTo(p(0.0, 0.0)),
            PathCommand::LineTo(p(s, 0.0)),
            PathCommand::LineTo(p(s, s)),
            PathCommand::LineTo(p(0.0, s)),
            PathCommand::Close,
        ])
    };
    let node = SceneNode::new(
        NodeId(0),
        NodeKind::Shape {
            path: square(100.0),
            fill: Some(fill),
            stroke: None,
        },
    );
    let mut tracks = vec![Track::new(
        NodeId(0),
        Property::FillColor,
        vec![
            Keyframe::new(Time::ZERO, AnimValue::Color(fill)),
            Keyframe::new(Time::from_seconds(1.0), AnimValue::Color(color_swap(fill))),
        ],
    )];
    if let Some(to) = morph_to {
        tracks.push(Track::new(
            NodeId(0),
            Property::Path,
            vec![
                Keyframe::new(Time::ZERO, AnimValue::Path(square(100.0))),
                Keyframe::new(Time::from_seconds(1.0), AnimValue::Path(square(to))),
            ],
        ));
    }
    ValidatedAnimation::try_from(Animation {
        duration: Time::from_seconds(1.0),
        frame_rate: 30.0,
        scene: Scene { nodes: vec![node] },
        tracks,
    })
    .unwrap()
}

fn color_swap(c: Color) -> Color {
    Color::rgba(c.b, c.g, c.r, c.a)
}

#[test]
fn blend_equal_weights_midpoint() {
    let a = group_anim(0.0, 100.0, 1.0);
    let b = group_anim(0.0, 200.0, 1.0);
    let mut mixer = Mixer::blend(&[(&a, 1.0), (&b, 1.0)]).unwrap();
    let scene = mixer.evaluate(Time::from_seconds(0.5)).clone();
    // A=50, B=100 -> 75
    assert!(
        (scene.states[0].world.tx - 75.0).abs() < 0.01,
        "tx={}",
        scene.states[0].world.tx
    );
    assert_eq!(mixer.mode(), MixMode::Blend);
}

#[test]
fn blend_weights_are_normalized() {
    let a = group_anim(0.0, 100.0, 1.0);
    let b = group_anim(0.0, 200.0, 1.0);
    let mut m1 = Mixer::blend(&[(&a, 2.0), (&b, 1.0)]).unwrap();
    let x1 = m1.evaluate(Time::from_seconds(0.5)).states[0].world.tx;
    let mut m2 = Mixer::blend(&[(&a, 20.0), (&b, 10.0)]).unwrap();
    let x2 = m2.evaluate(Time::from_seconds(0.5)).states[0].world.tx;
    assert!(
        (x1 - x2).abs() < 0.01,
        "scaling all weights changes nothing: {x1} vs {x2}"
    );
    // (2*50 + 100)/3 = 66.67
    assert!((x1 - 66.6667).abs() < 0.05, "x={x1}");
}

#[test]
fn additive_delta_semantics() {
    let a = group_anim(0.0, 100.0, 1.0);
    let b = group_anim(0.0, 100.0, 1.0);
    let mut mixer = Mixer::additive(&[(&a, 1.0), (&b, 0.5)]).unwrap();
    let x = mixer.evaluate(Time::from_seconds(1.0)).states[0].world.tx;
    // base 0 + 1.0*100 + 0.5*100 = 150
    assert!((x - 150.0).abs() < 0.01, "x={x}");
    assert_eq!(mixer.mode(), MixMode::Additive);
}

#[test]
fn paint_and_morph_blend() {
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
    let a = shape_anim(red, Some(200.0));
    let b = shape_anim(blue, Some(300.0));
    let mut mixer = Mixer::blend(&[(&a, 1.0), (&b, 1.0)]).unwrap();
    let scene = mixer.evaluate(Time::from_seconds(0.5)).clone();
    // Fill: A red->blue(red swapped is blue... A goes red->blue), B blue->red;
    // midpoint both are purple-ish (0.5,0,0.5) premultiplied.
    let fill = scene.states[0].overrides.fill.expect("mixed fill");
    assert!(
        (fill.r - 0.5).abs() < 0.02 && (fill.b - 0.5).abs() < 0.02,
        "fill={fill:?}"
    );
    // Morph: A mid-corner 150, B mid-corner 200 -> blended 175.
    let range = scene.states[0].overrides.path.expect("mixed path");
    let cmds = &scene.path_buffer[range.start as usize..(range.start + range.len) as usize];
    assert!(
        cmds.iter()
            .any(|c| matches!(c, PathCommand::LineTo(p) if p.x == 175.0 && p.y == 0.0)),
        "expected blended corner (175,0): {cmds:?}"
    );
}

#[test]
fn construction_errors_are_explicit() {
    let a = group_anim(0.0, 100.0, 1.0);
    assert_eq!(Mixer::blend(&[]).err(), Some(MixError::Empty));
    assert_eq!(
        Mixer::blend(&[(&a, -1.0)]).err(),
        Some(MixError::InvalidWeight)
    );
    assert_eq!(
        Mixer::blend(&[(&a, f32::NAN)]).err(),
        Some(MixError::InvalidWeight)
    );
    assert_eq!(
        Mixer::blend(&[(&a, 0.0)]).err(),
        Some(MixError::ZeroTotalWeight)
    );

    // Scene mismatch: different node count.
    let two_nodes = ValidatedAnimation::try_from(Animation {
        duration: Time::from_seconds(1.0),
        frame_rate: 30.0,
        scene: Scene {
            nodes: vec![
                SceneNode::new(NodeId(0), NodeKind::Group),
                SceneNode::new(NodeId(1), NodeKind::Group),
            ],
        },
        tracks: vec![],
    })
    .unwrap();
    assert!(matches!(
        Mixer::blend(&[(&a, 1.0), (&two_nodes, 1.0)]),
        Err(MixError::SceneMismatch(_))
    ));

    // Path topology mismatch across sources (triangle vs square morph).
    let tri = {
        let p = |x: f32, y: f32| Point::new(x, y);
        let node = SceneNode::new(
            NodeId(0),
            NodeKind::Shape {
                path: Path::new(vec![
                    PathCommand::MoveTo(p(0.0, 0.0)),
                    PathCommand::LineTo(p(10.0, 0.0)),
                    PathCommand::LineTo(p(5.0, 10.0)),
                    PathCommand::Close,
                ]),
                fill: Some(Color::rgba(1.0, 0.0, 0.0, 1.0)),
                stroke: None,
            },
        );
        ValidatedAnimation::try_from(Animation {
            duration: Time::from_seconds(1.0),
            frame_rate: 30.0,
            scene: Scene { nodes: vec![node] },
            tracks: vec![],
        })
        .unwrap()
    };
    let sq = shape_anim(Color::rgba(1.0, 0.0, 0.0, 1.0), Some(200.0));
    assert_eq!(
        Mixer::blend(&[(&sq, 1.0), (&tri, 1.0)]).err(),
        Some(MixError::PathTopologyMismatch(NodeId(0)))
    );
}

#[test]
fn mixed_evaluation_is_deterministic() {
    let a = group_anim(0.0, 100.0, 2.0);
    let b = group_anim(50.0, -50.0, 2.0);
    let mut mixer = Mixer::blend(&[(&a, 1.0), (&b, 2.0)]).unwrap();
    let first = mixer.evaluate(Time::from_seconds(1.0)).states.clone();
    let _ = mixer.evaluate(Time::from_seconds(0.3));
    let _ = mixer.evaluate(Time::from_seconds(1.9));
    let again = mixer.evaluate(Time::from_seconds(1.0)).states.clone();
    assert_eq!(
        first[0].world.to_matrix4().map(f32::to_bits),
        again[0].world.to_matrix4().map(f32::to_bits)
    );
}
