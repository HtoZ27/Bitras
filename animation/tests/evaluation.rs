//! End-to-end sampling, validation, and clamping through the
//! public API.

use bitras_animation::{
    AnimValue, Animation, Color, Interpolation, Keyframe, NodeId, NodeKind, Property, Scene,
    SceneNode, Time, Track, Transform, ValidatedAnimation, ValidationError, Vec2,
};

fn group(id: u32) -> SceneNode {
    SceneNode::new(NodeId(id), NodeKind::Group)
}

fn anim(nodes: Vec<SceneNode>, tracks: Vec<Track>, duration: f64) -> Animation {
    Animation {
        duration: Time::from_seconds(duration),
        frame_rate: 30.0,
        scene: Scene { nodes },
        tracks,
    }
}

fn number_track(node: u32, property: Property, keys: &[(f64, f32)]) -> Track {
    Track::new(
        NodeId(node),
        property,
        keys.iter()
            .map(|(t, v)| Keyframe::new(Time::from_seconds(*t), AnimValue::Number(*v)))
            .collect(),
    )
}

#[test]
fn hold_bezier_and_linear_sampling() {
    let hold = number_track(0, Property::Opacity, &[(0.0, 1.0), (1.0, 0.0)]);
    let hold = Track {
        keyframes: hold
            .keyframes
            .into_iter()
            .enumerate()
            .map(|(i, mut kf)| {
                if i == 0 {
                    kf.interpolation = Interpolation::Hold;
                }
                kf
            })
            .collect(),
        ..hold
    };
    assert_eq!(
        hold.sample(Time::from_seconds(0.999)),
        Some(AnimValue::Number(1.0))
    );
    assert_eq!(
        hold.sample(Time::from_seconds(1.0)),
        Some(AnimValue::Number(0.0))
    );

    let bezier = Track::new(
        NodeId(0),
        Property::Position,
        vec![
            Keyframe::with_interpolation(
                Time::ZERO,
                AnimValue::Vec2(Vec2::new(0.0, 0.0)),
                Interpolation::ease_in_out(),
            ),
            Keyframe::new(
                Time::from_seconds(2.0),
                AnimValue::Vec2(Vec2::new(400.0, 0.0)),
            ),
        ],
    );
    // Symmetric easing: midpoint of time is midpoint of travel
    // (within f32 handle quantization, ~1e-5 relative here).
    match bezier.sample(Time::from_seconds(1.0)) {
        Some(AnimValue::Vec2(v)) => assert!((v.x - 200.0).abs() < 0.01, "x={}", v.x),
        other => panic!("expected Vec2 midpoint, got {other:?}"),
    }
}

#[test]
fn validation_rejects_structural_and_domain_errors() {
    let base = || anim(vec![group(0)], vec![], 2.0);
    let err = |a: Animation| ValidatedAnimation::try_from(a).unwrap_err();

    let mut a = base();
    a.duration = Time(f64::NAN);
    assert_eq!(err(a), ValidationError::NonFiniteDuration);

    let a = anim(
        vec![group(0)],
        vec![number_track(
            0,
            Property::Opacity,
            &[(0.0, 0.0), (0.0, 1.0)],
        )],
        2.0,
    );
    assert_eq!(
        err(a),
        ValidationError::NonIncreasingKeyframeTimes(NodeId(0))
    );

    let a = anim(
        vec![group(0)],
        vec![number_track(0, Property::Opacity, &[(3.0, 0.0)])],
        2.0,
    );
    assert_eq!(err(a), ValidationError::KeyframeOutsideDuration(NodeId(0)));

    let mut bad_ease = number_track(0, Property::Rotation, &[(0.0, 0.0), (1.0, 1.0)]);
    bad_ease.keyframes[0].interpolation = Interpolation::CubicBezier {
        out_x: 2.0,
        out_y: 0.0,
        in_x: 0.5,
        in_y: 1.0,
    };
    assert_eq!(
        err(anim(vec![group(0)], vec![bad_ease], 2.0)),
        ValidationError::InvalidEasingHandles(NodeId(0))
    );

    let a = anim(
        vec![group(0)],
        vec![number_track(9, Property::Opacity, &[(0.0, 0.0)])],
        2.0,
    );
    assert_eq!(err(a), ValidationError::UnknownNode(NodeId(9)));

    let a = anim(
        vec![group(0)],
        vec![Track::new(NodeId(0), Property::Opacity, vec![])],
        2.0,
    );
    assert_eq!(err(a), ValidationError::EmptyTrack(NodeId(0)));

    let mismatch = Track::new(
        NodeId(0),
        Property::Opacity,
        vec![Keyframe::new(Time::ZERO, AnimValue::Vec2(Vec2::ZERO))],
    );
    assert_eq!(
        err(anim(vec![group(0)], vec![mismatch], 2.0)),
        ValidationError::ValueTypeMismatch(NodeId(0))
    );
}

#[test]
fn deep_hierarchy_is_rejected() {
    let mut nodes = Vec::new();
    for i in 0..1100u32 {
        let mut n = group(i);
        if i > 0 {
            n.parent = Some(NodeId(i - 1));
        }
        nodes.push(n);
    }
    let result = ValidatedAnimation::try_from(anim(nodes, vec![], 1.0));
    assert!(matches!(result, Err(ValidationError::HierarchyTooDeep(_))));
}

#[test]
fn premultiplied_color_track_and_width_clamp() {
    let shape = SceneNode::new(
        NodeId(0),
        NodeKind::Shape {
            path: bitras_animation::Path::new(vec![]),
            fill: Some(Color::rgba(1.0, 0.0, 0.0, 0.0)),
            stroke: None,
        },
    );
    let fill = Track::new(
        NodeId(0),
        Property::FillColor,
        vec![
            Keyframe::new(
                Time::ZERO,
                AnimValue::Color(Color::rgba(1.0, 0.0, 0.0, 0.0)),
            ),
            Keyframe::new(
                Time::from_seconds(1.0),
                AnimValue::Color(Color::rgba(0.0, 0.0, 1.0, 1.0)),
            ),
        ],
    );
    // Overshooting width easing dips below zero early; the
    // evaluator clamps the sampled width to >= 0.
    let width = Track::new(
        NodeId(0),
        Property::StrokeWidth,
        vec![
            Keyframe::with_interpolation(
                Time::ZERO,
                AnimValue::Number(1.0),
                Interpolation::CubicBezier {
                    out_x: 0.3,
                    out_y: -1.5,
                    in_x: 0.7,
                    in_y: 0.0,
                },
            ),
            Keyframe::new(Time::from_seconds(1.0), AnimValue::Number(2.0)),
        ],
    );
    let validated =
        ValidatedAnimation::try_from(anim(vec![shape], vec![fill, width], 1.0)).unwrap();
    let mut ev = validated.evaluator();
    let mid = ev.evaluate(Time::from_seconds(0.5)).clone();
    assert_eq!(
        mid.states[0].overrides.fill,
        Some(Color::rgba(0.0, 0.0, 1.0, 0.5)),
        "premultiplied midpoint"
    );
    for t in [0.1, 0.25, 0.5, 0.75] {
        let s = ev.evaluate(Time::from_seconds(t));
        assert!(s.states[0].overrides.stroke_width.unwrap() >= 0.0, "t={t}");
    }
}

#[test]
fn player_drives_evaluator_to_same_bits_as_seek() {
    let track = Track::new(
        NodeId(0),
        Property::Rotation,
        vec![
            Keyframe::new(Time::ZERO, AnimValue::Number(0.0)),
            Keyframe::new(Time::from_seconds(2.0), AnimValue::Number(3.0)),
        ],
    );
    let validated = ValidatedAnimation::try_from(anim(vec![group(0)], vec![track], 2.0)).unwrap();
    let mut ev = validated.evaluator();
    let mut player = bitras_animation::AnimationPlayer::new();
    player.play(Time::from_seconds(2.0));
    player.advance(0.75, Time::from_seconds(2.0));
    let via_player = ev.evaluate(player.time()).states[0].world.to_matrix4();
    let via_seek = ev.evaluate(Time::from_seconds(0.75)).states[0]
        .world
        .to_matrix4();
    assert_eq!(via_player.map(f32::to_bits), via_seek.map(f32::to_bits));
    let _ = Transform::default();
}

#[cfg(feature = "serde")]
#[test]
fn serde_fixture_round_trips_and_evaluates() {
    let text = include_str!("fixtures/basic.json");
    let raw: Animation = serde_json::from_str(text).unwrap();
    let validated = ValidatedAnimation::try_from(raw.clone()).unwrap();
    assert_eq!(validated.scene().len(), 3);
    assert_eq!(validated.tracks().len(), 3);
    let mut ev = validated.evaluator();
    let mid = ev.evaluate(Time::from_seconds(1.0));
    // ease_in_out midpoint of 0 -> 400.
    let tx = mid.states[1].world.tx;
    assert!((tx - 200.0).abs() < 0.01, "tx={tx}");
    // Serializing the raw animation and reparsing is lossless.
    let encoded = serde_json::to_string(&raw).unwrap();
    let reparsed: Animation = serde_json::from_str(&encoded).unwrap();
    assert_eq!(raw, reparsed);
}

fn shape_node(id: u32) -> SceneNode {
    SceneNode::new(
        NodeId(id),
        NodeKind::Shape {
            path: bitras_animation::Path::new(vec![]),
            fill: None,
            stroke: None,
        },
    )
}

fn square_cmds(s: f32) -> Vec<bitras_animation::PathCommand> {
    use bitras_animation::{PathCommand, Point};
    let p = |x: f32, y: f32| Point::new(x, y);
    vec![
        PathCommand::MoveTo(p(0.0, 0.0)),
        PathCommand::LineTo(p(s, 0.0)),
        PathCommand::LineTo(p(s, s)),
        PathCommand::LineTo(p(0.0, s)),
        PathCommand::Close,
    ]
}

#[test]
fn morph_evaluates_into_path_buffer() {
    use bitras_animation::PathCommand;
    let track = Track::new(
        NodeId(0),
        Property::Path,
        vec![
            Keyframe::new(
                Time::ZERO,
                AnimValue::Path(bitras_animation::Path::new(square_cmds(100.0))),
            ),
            Keyframe::new(
                Time::from_seconds(1.0),
                AnimValue::Path(bitras_animation::Path::new(square_cmds(200.0))),
            ),
        ],
    );
    let validated =
        ValidatedAnimation::try_from(anim(vec![shape_node(0)], vec![track], 1.0)).unwrap();
    let mut ev = validated.evaluator();
    let mid = ev.evaluate(Time::from_seconds(0.5)).clone();
    let range = mid.states[0].overrides.path.expect("morph override");
    assert_eq!((range.start, range.len), (0, 5));
    let cmds = &mid.path_buffer[range.start as usize..(range.start + range.len) as usize];
    assert!(matches!(cmds[2], PathCommand::LineTo(p) if p.x == 150.0 && p.y == 150.0));
    // Hold ends: after the last keyframe the end geometry sticks.
    let end = ev.evaluate(Time::from_seconds(5.0)).clone();
    let r = end.states[0].overrides.path.unwrap();
    let cmds = &end.path_buffer[r.start as usize..(r.start + r.len) as usize];
    assert!(matches!(cmds[2], PathCommand::LineTo(p) if p.x == 200.0 && p.y == 200.0));
}

#[test]
fn gradient_track_midpoint_and_validation() {
    use bitras_animation::{Gradient, GradientStop};
    let grad = |c1: Color, c2: Color| {
        AnimValue::Gradient(Gradient::Linear {
            start: Vec2::ZERO,
            end: Vec2::new(100.0, 0.0),
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: c1,
                },
                GradientStop {
                    offset: 1.0,
                    color: c2,
                },
            ],
        })
    };
    let track = Track::new(
        NodeId(0),
        Property::FillGradient,
        vec![
            Keyframe::new(
                Time::ZERO,
                grad(
                    Color::rgba(1.0, 0.0, 0.0, 0.0),
                    Color::rgba(1.0, 0.0, 0.0, 0.0),
                ),
            ),
            Keyframe::new(
                Time::from_seconds(1.0),
                grad(
                    Color::rgba(0.0, 0.0, 1.0, 1.0),
                    Color::rgba(0.0, 0.0, 1.0, 1.0),
                ),
            ),
        ],
    );
    let validated =
        ValidatedAnimation::try_from(anim(vec![shape_node(0)], vec![track], 1.0)).unwrap();
    let mut ev = validated.evaluator();
    let mid = ev.evaluate(Time::from_seconds(0.5)).clone();
    let g = mid.states[0]
        .overrides
        .fill_gradient
        .as_ref()
        .expect("gradient override")
        .clone();
    match g {
        Gradient::Linear { stops, .. } => {
            assert_eq!(stops[0].color, Color::rgba(0.0, 0.0, 1.0, 0.5));
        }
        _ => panic!("expected linear gradient"),
    }

    // Mismatched stop counts between keyframes: topology error.
    let short = AnimValue::Gradient(Gradient::Linear {
        start: Vec2::ZERO,
        end: Vec2::ONE,
        stops: vec![GradientStop {
            offset: 0.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        }],
    });
    let bad = Track::new(
        NodeId(0),
        Property::FillGradient,
        vec![
            Keyframe::new(
                Time::ZERO,
                grad(
                    Color::rgba(1.0, 0.0, 0.0, 1.0),
                    Color::rgba(1.0, 0.0, 0.0, 1.0),
                ),
            ),
            Keyframe::new(Time::from_seconds(1.0), short),
        ],
    );
    assert_eq!(
        ValidatedAnimation::try_from(anim(vec![shape_node(0)], vec![bad], 1.0)),
        Err(ValidationError::TopologyIncompatible(NodeId(0)))
    );
}

#[test]
fn gradient_over_32_stops_validates_and_evaluates() {
    // D-11: the animation value keeps an open stop list; a 40-stop ramp
    // must validate and evaluate without the old 32-stop rejection.
    use bitras_animation::{Gradient, GradientStop};
    let stops: Vec<GradientStop> = (0..40)
        .map(|i| GradientStop {
            offset: i as f32 / 39.0,
            color: Color::rgba(i as f32 / 39.0, 0.0, 0.0, 1.0),
        })
        .collect();
    let track = Track::new(
        NodeId(0),
        Property::FillGradient,
        vec![Keyframe::new(
            Time::ZERO,
            AnimValue::Gradient(Gradient::Linear {
                start: Vec2::ZERO,
                end: Vec2::new(100.0, 0.0),
                stops,
            }),
        )],
    );
    let validated =
        ValidatedAnimation::try_from(anim(vec![shape_node(0)], vec![track], 1.0)).unwrap();
    let mut ev = validated.evaluator();
    let frame = ev.evaluate(Time::from_seconds(0.5)).clone();
    let g = frame.states[0]
        .overrides
        .fill_gradient
        .as_ref()
        .expect("gradient override");
    match g {
        Gradient::Linear { stops, .. } => {
            assert_eq!(stops.len(), 40);
            assert!((stops[39].offset - 1.0).abs() < 1e-6);
            assert_eq!(stops[39].color, Color::rgba(1.0, 0.0, 0.0, 1.0));
        }
        _ => panic!("expected linear gradient"),
    }
}

#[test]
fn clip_track_override_and_group_rejections() {
    let track = Track::new(
        NodeId(0),
        Property::ClipRect,
        vec![
            Keyframe::new(
                Time::ZERO,
                AnimValue::Rect(bitras_animation::Rect::new(0.0, 0.0, 100.0, 100.0)),
            ),
            Keyframe::new(
                Time::from_seconds(1.0),
                AnimValue::Rect(bitras_animation::Rect::new(10.0, 10.0, 50.0, 50.0)),
            ),
        ],
    );
    let validated =
        ValidatedAnimation::try_from(anim(vec![shape_node(0)], vec![track], 1.0)).unwrap();
    let mut ev = validated.evaluator();
    let mid = ev.evaluate(Time::from_seconds(0.5)).clone();
    assert_eq!(
        mid.states[0].overrides.clip,
        Some(bitras_animation::Rect::new(5.0, 5.0, 75.0, 75.0))
    );

    // ClipRect on a Group is a kind-matrix rejection.
    let group_track = Track::new(
        NodeId(0),
        Property::ClipRect,
        vec![Keyframe::new(
            Time::ZERO,
            AnimValue::Rect(bitras_animation::Rect::new(0.0, 0.0, 10.0, 10.0)),
        )],
    );
    assert_eq!(
        ValidatedAnimation::try_from(anim(vec![group(0)], vec![group_track], 1.0)),
        Err(ValidationError::PropertyNotOnKind(NodeId(0)))
    );

    // A base clip on a group is rejected at scene validation.
    let mut g = group(0);
    g.clip = Some(bitras_animation::Rect::new(0.0, 0.0, 10.0, 10.0));
    assert_eq!(
        ValidatedAnimation::try_from(anim(vec![g], vec![], 1.0)),
        Err(ValidationError::InvalidGroupClip(NodeId(0)))
    );
}

#[test]
fn visible_base_and_track_accumulate_down_hierarchy() {
    // Base-invisible parent hides its child.
    let mut parent = group(0);
    parent.visible = false;
    let child = group(1).with_parent(NodeId(0));
    let validated =
        ValidatedAnimation::try_from(anim(vec![parent, child], vec![], 1.0)).expect("valid");
    let mut ev = validated.evaluator();
    let st = ev.evaluate(Time::from_seconds(0.5)).clone();
    assert!(
        !st.states[0].visible && !st.states[1].visible,
        "invisible parent hides child"
    );

    // Hold-stepped Visible track on the parent drives the subtree.
    let parent = group(0);
    let child = group(1).with_parent(NodeId(0));
    let kf = |t: f64, v: f32| Keyframe {
        time: Time::from_seconds(t),
        value: AnimValue::Number(v),
        interpolation: Interpolation::Hold,
    };
    let track = Track::new(
        NodeId(0),
        Property::Visible,
        vec![kf(0.0, 0.0), kf(0.5, 1.0)],
    );
    let validated =
        ValidatedAnimation::try_from(anim(vec![parent, child], vec![track], 1.0)).expect("valid");
    let mut ev = validated.evaluator();
    let st = ev.evaluate(Time::from_seconds(0.25)).clone();
    assert!(!st.states[1].visible, "before window: child hidden");
    let st = ev.evaluate(Time::from_seconds(0.75)).clone();
    assert!(
        st.states[0].visible && st.states[1].visible,
        "inside window: subtree visible"
    );
}

#[test]
fn mask_path_track_samples_into_overrides() {
    use bitras_animation::{Path, PathCommand, Point};
    let square = |x0: f32| {
        Path::new(vec![
            PathCommand::MoveTo(Point::new(x0, 0.0)),
            PathCommand::LineTo(Point::new(x0 + 10.0, 0.0)),
            PathCommand::LineTo(Point::new(x0 + 10.0, 10.0)),
            PathCommand::LineTo(Point::new(x0, 10.0)),
            PathCommand::Close,
        ])
    };
    let track = Track::new(
        NodeId(0),
        Property::MaskPath,
        vec![
            Keyframe::new(Time::from_seconds(0.0), AnimValue::Path(square(0.0))),
            Keyframe::new(Time::from_seconds(1.0), AnimValue::Path(square(10.0))),
        ],
    );
    let validated =
        ValidatedAnimation::try_from(anim(vec![group(0)], vec![track], 1.0)).expect("valid");
    let mut ev = validated.evaluator();
    let st = ev.evaluate(Time::from_seconds(0.5)).clone();
    let range = st.states[0]
        .overrides
        .mask
        .expect("mask sampled into overrides");
    let cmds = &st.path_buffer[range.start as usize..(range.start + range.len) as usize];
    match cmds.first() {
        Some(PathCommand::MoveTo(p)) => {
            assert!((p.x - 5.0).abs() < 1e-4, "mid-morph mask origin x={}", p.x)
        }
        other => panic!("expected MoveTo mask start, got {other:?}"),
    }
}

#[test]
fn blur_track_sets_own_blur_without_accumulation() {
    let mut parent = group(0);
    parent.blur = 3.0;
    let mut child = group(1).with_parent(NodeId(0));
    child.blur = 2.0;
    let track = Track::new(
        NodeId(0),
        Property::Blur,
        vec![
            Keyframe::new(Time::from_seconds(0.0), AnimValue::Number(4.0)),
            Keyframe::new(Time::from_seconds(1.0), AnimValue::Number(8.0)),
        ],
    );
    let validated =
        ValidatedAnimation::try_from(anim(vec![parent, child], vec![track], 1.0)).expect("valid");
    let mut ev = validated.evaluator();
    let st = ev.evaluate(Time::from_seconds(0.5)).clone();
    assert!((st.states[0].blur - 6.0).abs() < 1e-4, "track mid = 6");
    assert!(
        (st.states[1].blur - 2.0).abs() < 1e-4,
        "child keeps own base blur (no accumulation), got {}",
        st.states[1].blur
    );
}
