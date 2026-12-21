//! World-transform composition through the public evaluator.

use bitras_animation::{
    AnimValue, Animation, Keyframe, NodeId, NodeKind, Property, Scene, SceneNode, Time, Track,
    Transform, ValidatedAnimation, Vec2,
};
use std::f32::consts::FRAC_PI_2;

fn validated(nodes: Vec<SceneNode>, tracks: Vec<Track>) -> ValidatedAnimation {
    ValidatedAnimation::try_from(Animation {
        duration: Time::from_seconds(2.0),
        frame_rate: 60.0,
        scene: Scene { nodes },
        tracks,
    })
    .unwrap()
}

#[test]
fn anchor_rotation_scale_compose_through_hierarchy() {
    // Parent: T(100,0) * R(90 deg). Child: pos(10,0), anchor(5,0),
    // scale(2,1), rotation 90 deg -- child local maps origin to
    // (10,-10) (see math unit test); world then applies the parent:
    // (10,-10) ->R(90 deg) (10,10) ->T(100,0) (110,10).
    let mut parent = SceneNode::new(NodeId(0), NodeKind::Group);
    parent.transform = Transform {
        position: Vec2::new(100.0, 0.0),
        anchor: Vec2::ZERO,
        scale: Vec2::ONE,
        rotation: FRAC_PI_2,
        ..Transform::default()
    };
    let mut child = SceneNode::new(NodeId(1), NodeKind::Group).with_parent(NodeId(0));
    child.transform = Transform {
        position: Vec2::new(10.0, 0.0),
        anchor: Vec2::new(5.0, 0.0),
        scale: Vec2::new(2.0, 1.0),
        rotation: FRAC_PI_2,
        ..Transform::default()
    };
    let anim = validated(vec![parent, child], vec![]);
    let mut ev = anim.evaluator();
    let s = ev.evaluate(Time::ZERO);
    let (x, y) = s.states[1].world.apply(0.0, 0.0);
    assert!((x - 110.0).abs() < 1e-4, "x={x}");
    assert!((y - 10.0).abs() < 1e-4, "y={y}");
}

#[test]
fn animated_position_replaces_rather_than_accumulates() {
    let mut node = SceneNode::new(NodeId(0), NodeKind::Group);
    node.transform.position = Vec2::new(5.0, 5.0);
    let track = Track::new(
        NodeId(0),
        Property::Position,
        vec![
            Keyframe::new(Time::ZERO, AnimValue::Vec2(Vec2::new(50.0, 50.0))),
            Keyframe::new(
                Time::from_seconds(2.0),
                AnimValue::Vec2(Vec2::new(10.0, 10.0)),
            ),
        ],
    );
    let anim = validated(vec![node], vec![track]);
    let mut ev = anim.evaluator();
    let at_start = ev.evaluate(Time::ZERO);
    assert_eq!(at_start.states[0].world.apply(0.0, 0.0), (50.0, 50.0));
    let at_end = ev.evaluate(Time::from_seconds(2.0));
    assert_eq!(at_end.states[0].world.apply(0.0, 0.0), (10.0, 10.0));
}

#[test]
fn partial_track_keeps_other_base_components() {
    // Only Rotation is animated; base Position/Scale must survive.
    let mut node = SceneNode::new(NodeId(0), NodeKind::Group);
    node.transform.position = Vec2::new(7.0, 3.0);
    node.transform.scale = Vec2::new(2.0, 2.0);
    let track = Track::new(
        NodeId(0),
        Property::Rotation,
        vec![
            Keyframe::new(Time::ZERO, AnimValue::Number(0.0)),
            Keyframe::new(Time::from_seconds(2.0), AnimValue::Number(FRAC_PI_2)),
        ],
    );
    let anim = validated(vec![node], vec![track]);
    let mut ev = anim.evaluator();
    let quarter = ev.evaluate(Time::from_seconds(1.0));
    // Origin maps through T(pos)*R(45 deg)*S(2) to the position itself.
    let (x, y) = quarter.states[0].world.apply(0.0, 0.0);
    assert!(
        (x - 7.0).abs() < 1e-5 && (y - 3.0).abs() < 1e-5,
        "({x},{y})"
    );
    // A scaled local point feels both scale and mid-rotation.
    let (x, y) = quarter.states[0].world.apply(1.0, 0.0);
    let d = ((x - 7.0).powi(2) + (y - 3.0).powi(2)).sqrt();
    assert!((d - 2.0).abs() < 1e-4, "dist={d}");
}

#[test]
fn skew_matrix_matches_lottie_convention() {
    // skew 45deg about x axis (sa=0): ShearX(-tan45) = x - y.
    let mut node = SceneNode::new(NodeId(0), NodeKind::Group);
    node.transform.skew = FRAC_PI_2 / 2.0; // 45 degrees in radians (pi/4)
    let anim = validated(vec![node], vec![]);
    let mut ev = anim.evaluator();
    let s = ev.evaluate(Time::ZERO);
    let (x, y) = s.states[0].world.apply(0.0, 10.0);
    assert!(
        (x + 10.0).abs() < 1e-3 && (y - 10.0).abs() < 1e-3,
        "({x},{y})"
    );
}

#[test]
fn skew_axis_rotates_shear_direction() {
    // skew 45deg about y axis (sa=90deg): y shears instead:
    // point (10,0) -> (10,10) under R(-90).Shx(-1).R(90).
    let mut node = SceneNode::new(NodeId(0), NodeKind::Group);
    node.transform.skew = FRAC_PI_2 / 2.0;
    node.transform.skew_axis = FRAC_PI_2;
    let anim = validated(vec![node], vec![]);
    let mut ev = anim.evaluator();
    let s = ev.evaluate(Time::ZERO);
    let (x, y) = s.states[0].world.apply(10.0, 0.0);
    assert!(
        (x - 10.0).abs() < 1e-3 && (y - 10.0).abs() < 1e-3,
        "({x},{y})"
    );
}

#[test]
fn skew_track_animates() {
    let node = SceneNode::new(NodeId(0), NodeKind::Group);
    let track = Track::new(
        NodeId(0),
        Property::Skew,
        vec![
            Keyframe::new(Time::ZERO, AnimValue::Number(0.0)),
            Keyframe::new(Time::from_seconds(2.0), AnimValue::Number(FRAC_PI_2 / 2.0)),
        ],
    );
    let anim = validated(vec![node], vec![track]);
    let mut ev = anim.evaluator();
    let s = ev.evaluate(Time::from_seconds(2.0));
    let (x, y) = s.states[0].world.apply(0.0, 10.0);
    assert!(
        (x + 10.0).abs() < 1e-3 && (y - 10.0).abs() < 1e-3,
        "({x},{y})"
    );
}
