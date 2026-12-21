//! End-user Mixer pixel acceptance: two animations of the same
//! structure (white field + red square) blended 1:1 through
//! `Mixer` -> adapter -> software backend.

use bitras_animation::{
    AnimValue, Animation, Color, Keyframe, Mixer, NodeId, NodeKind, Path, PathCommand, Point,
    Property, Scene, SceneNode, Time, Track, ValidatedAnimation, Vec2,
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

fn anim(x0: f32, x1: f32) -> ValidatedAnimation {
    let field = SceneNode::new(
        NodeId(0),
        NodeKind::Shape {
            path: rect_path(400.0, 300.0),
            fill: Some(Color::rgba(1.0, 1.0, 1.0, 1.0)),
            stroke: None,
        },
    );
    let square = SceneNode::new(
        NodeId(1),
        NodeKind::Shape {
            path: rect_path(100.0, 100.0),
            fill: Some(Color::rgba(1.0, 0.0, 0.0, 1.0)),
            stroke: None,
        },
    );
    let track = Track::new(
        NodeId(1),
        Property::Position,
        vec![
            Keyframe::new(Time::ZERO, AnimValue::Vec2(Vec2::new(x0, 100.0))),
            Keyframe::new(
                Time::from_seconds(1.0),
                AnimValue::Vec2(Vec2::new(x1, 100.0)),
            ),
        ],
    );
    ValidatedAnimation::try_from(Animation {
        duration: Time::from_seconds(1.0),
        frame_rate: 60.0,
        scene: Scene {
            nodes: vec![field, square],
        },
        tracks: vec![track],
    })
    .unwrap()
}

#[test]
fn mixed_animation_pixel_acceptance() {
    let a = anim(0.0, 100.0);
    let b = anim(200.0, 300.0);
    let mut mixer = Mixer::blend(&[(&a, 1.0), (&b, 1.0)]).unwrap();
    let evaluated = mixer.evaluate(Time::from_seconds(1.0)).clone();
    let scene = build_scene(mixer.validated(), &evaluated, |_| None, |_| None);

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
    // Blended end position x=200 (mean of 100 and 300): square spans [200,300].
    assert_eq!(pixel(250, 150), [255, 0, 0, 255], "inside blended square");
    assert_eq!(
        pixel(50, 150),
        [255, 255, 255, 255],
        "left of blended square"
    );
    assert_eq!(
        pixel(350, 150),
        [255, 255, 255, 255],
        "right of blended square"
    );
}
