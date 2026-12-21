//! Frozen acceptance test (plan sec.16.8): an animated red square on a
//! static white field, rendered through the adapter and the
//! software backend. Asserts three pixels at the eased midpoint.

use bitras_animation::{
    AnimValue, Animation, Color, Interpolation, Keyframe, NodeId, NodeKind, Path, PathCommand,
    Point, Property, Scene, SceneNode, Time, Track, Transform, ValidatedAnimation, Vec2,
};
use bitras_animation_bitras::build_scene;
use bitras_core::backend::RenderBackend;
use bitras_core::render_graph::Batcher;
use bitras_software::SoftwareBackend;

fn rect_path(w: f32, h: f32) -> Path {
    let p = |x: f32, y: f32| Point::new(x, y);
    Path::new(vec![
        PathCommand::MoveTo(p(0.0, 0.0)),
        PathCommand::LineTo(p(w, 0.0)),
        PathCommand::LineTo(p(w, h)),
        PathCommand::LineTo(p(0.0, h)),
        PathCommand::Close,
    ])
}

#[test]
fn animated_red_square_pixel_acceptance() {
    let mut bg = SceneNode::new(
        NodeId(0),
        NodeKind::Shape {
            path: rect_path(800.0, 400.0),
            fill: Some(Color::rgba(1.0, 1.0, 1.0, 1.0)),
            stroke: None,
        },
    );
    bg.transform = Transform::default();
    let mut square = SceneNode::new(
        NodeId(1),
        NodeKind::Shape {
            path: rect_path(100.0, 100.0),
            fill: Some(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            stroke: None,
        },
    );
    square.transform.position = Vec2::new(0.0, 150.0);
    let track = Track::new(
        NodeId(1),
        Property::Position,
        vec![
            Keyframe::with_interpolation(
                Time::ZERO,
                AnimValue::Vec2(Vec2::new(0.0, 150.0)),
                Interpolation::ease_in_out(),
            ),
            Keyframe::new(
                Time::from_seconds(2.0),
                AnimValue::Vec2(Vec2::new(400.0, 150.0)),
            ),
        ],
    );
    let validated = ValidatedAnimation::try_from(Animation {
        duration: Time::from_seconds(2.0),
        frame_rate: 60.0,
        scene: Scene {
            nodes: vec![bg, square],
        },
        tracks: vec![track],
    })
    .unwrap();

    let mut evaluator = validated.evaluator();
    let evaluated = evaluator.evaluate(Time::from_seconds(1.0)).clone();
    let scene = build_scene(&validated, &evaluated, |_| None, |_| None);

    let commands = Batcher::new().batch(&scene);
    let mut backend = SoftwareBackend::new(800, 400).expect("software backend");
    backend.begin_frame();
    backend.execute(&commands);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let pixel = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(
        pixel(250, 200),
        [255, 0, 0, 255],
        "square center at midpoint"
    );
    assert_eq!(
        pixel(50, 200),
        [255, 255, 255, 255],
        "square not there yet at left"
    );
    assert_eq!(
        pixel(750, 200),
        [255, 255, 255, 255],
        "square not there at right"
    );
}

#[test]
fn morph_pixel_acceptance() {
    let mut bg = SceneNode::new(
        NodeId(0),
        NodeKind::Shape {
            path: rect_path(400.0, 300.0),
            fill: Some(Color::rgba(1.0, 1.0, 1.0, 1.0)),
            stroke: None,
        },
    );
    bg.transform = Transform::default();
    let mut square = SceneNode::new(
        NodeId(1),
        NodeKind::Shape {
            path: rect_path(100.0, 100.0),
            fill: Some(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            stroke: None,
        },
    );
    square.transform.position = Vec2::new(100.0, 100.0);
    let track = Track::new(
        NodeId(1),
        Property::Path,
        vec![
            Keyframe::new(Time::ZERO, AnimValue::Path(rect_path(100.0, 100.0))),
            Keyframe::new(
                Time::from_seconds(1.0),
                AnimValue::Path(rect_path(200.0, 200.0)),
            ),
        ],
    );
    let validated = ValidatedAnimation::try_from(Animation {
        duration: Time::from_seconds(1.0),
        frame_rate: 60.0,
        scene: Scene {
            nodes: vec![bg, square],
        },
        tracks: vec![track],
    })
    .unwrap();
    let mut evaluator = validated.evaluator();
    let evaluated = evaluator.evaluate(Time::from_seconds(0.5)).clone();
    let scene = build_scene(&validated, &evaluated, |_| None, |_| None);
    let commands = Batcher::new().batch(&scene);
    let mut backend = SoftwareBackend::new(400, 300).expect("software backend");
    backend.begin_frame();
    backend.execute(&commands);
    backend.end_frame();
    let (w, _h, px) = backend.pixels();
    let pixel = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    // Mid-morph the square spans [100,250]x[100,250].
    assert_eq!(pixel(225, 175), [255, 0, 0, 255], "inside morphed square");
    assert_eq!(
        pixel(275, 175),
        [255, 255, 255, 255],
        "outside morphed square"
    );
}
