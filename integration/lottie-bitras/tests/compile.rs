//! Compiler fixtures: L0 transform+fill, L1 morph, L2 rejection,
//! easing fallback, invalid inputs. Plan sec.19.3.

use bitras_animation::{AnimValue, Color, Interpolation, NodeKind, PathCommand, Property, Time};
use bitras_animation_lottie::{compile_lottie, compile_lottie_with_options, CompileError};

const SQUARE10: &str = r#"{"v":[[0,0],[10,0],[10,10],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}"#;

fn shape_layer(path_k: &str, extra_transform_kf: &str) -> String {
    format!(
        r#"{{"v":"5.7.4","fr":30,"ip":0,"op":30,"w":200,"h":200,"layers":[{{"ind":1,"ty":4,"nm":"Sq","ks":{{"o":{{"a":0,"k":[100]}},"r":{{"a":0,"k":[0]}},"p":{extra_transform_kf},"a":{{"a":0,"k":[0,0]}},"s":{{"a":0,"k":[100,100]}}}},"shapes":[{{"ty":"gr","it":[{{"ty":"sh","ks":{{"a":0,"k":{path_k}}}}},{{"ty":"fl","c":{{"a":0,"k":[1,0,0,1]}},"o":{{"a":0,"k":[100]}}}},{{"ty":"tr","p":{{"a":0,"k":[50,50]}},"a":{{"a":0,"k":[5,5]}},"s":{{"a":0,"k":[100,100]}},"r":{{"a":0,"k":[0]}},"o":{{"a":0,"k":[100]}}}}]}}]}}]}}"#
    )
}

#[test]
fn l0_transform_bezier_and_solid_fill() {
    let pos_k = r#"{"a":1,"k":[{"i":{"x":[0.5],"y":[1]},"o":{"x":[0.5],"y":[0]},"t":0,"s":[0,0]},{"i":{"x":[0.5],"y":[1]},"t":30,"s":[90,0]}]}"#;
    let json = shape_layer(SQUARE10, pos_k);
    let out = compile_lottie(&json).expect("L0 compiles");
    assert!(
        out.report.unsupported.is_empty(),
        "report: {:?}",
        out.report
    );
    assert_eq!(out.validated.duration(), Time::from_seconds(1.0));

    let pos_track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Position)
        .expect("position track");
    assert_eq!(pos_track.keyframes.len(), 2);
    assert_eq!(
        pos_track.keyframes[0].interpolation,
        Interpolation::CubicBezier {
            out_x: 0.5,
            out_y: 0.0,
            in_x: 0.5,
            in_y: 1.0,
        }
    );

    // Solid fill reached the shape node.
    let fill = out
        .validated
        .scene()
        .nodes
        .iter()
        .find_map(|n| match &n.kind {
            NodeKind::Shape { fill, .. } => *fill,
            _ => None,
        });
    assert_eq!(fill, Some(Color::rgba(1.0, 0.0, 0.0, 1.0)));

    // Ease-in-out midpoint: layer group (node 0) at x=45.
    let mut ev = out.validated.evaluator();
    let scene = ev.evaluate(Time::from_seconds(0.5)).clone();
    assert!(
        (scene.states[0].world.tx - 45.0).abs() < 0.05,
        "tx={}",
        scene.states[0].world.tx
    );
}

#[test]
fn l1_same_topology_morph_evaluates() {
    let square20 = r#"{"v":[[0,0],[20,0],[20,20],[0,20]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}"#;
    let path_k = format!(r#"[{{"t":0,"s":[{SQUARE10}]}},{{"t":30,"s":[{square20}]}}]"#);
    let static_pos = r#"{"a":0,"k":[0,0]}"#;
    let json = shape_layer(&path_k, static_pos);
    let out = compile_lottie(&json).expect("L1 morph compiles");
    assert!(
        out.report.unsupported.is_empty(),
        "report: {:?}",
        out.report
    );

    let mut ev = out.validated.evaluator();
    let scene = ev.evaluate(Time::from_seconds(0.5)).clone();
    // Shape node id 2 carries the morph override.
    let range = scene.states[2].overrides.path.expect("morph override");
    let cmds = &scene.path_buffer[range.start as usize..(range.start + range.len) as usize];
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            PathCommand::CubicTo { end, .. } if end.x == 15.0 && end.y == 0.0
        )),
        "expected mid-morph cubic end (15,0), got {cmds:?}"
    );
}

#[test]
fn lenient_morph_resamples_but_strict_default_rejects() {
    use bitras_animation_lottie::CompileOptions;
    let square20 = r#"{"v":[[0,0],[20,0],[20,20],[0,20]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}"#;
    let pentagon = r#"{"v":[[0,0],[20,0],[25,10],[10,20],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0],[0,0]],"c":true}"#;
    let path_k = format!(r#"[{{"t":0,"s":[{square20}]}},{{"t":30,"s":[{pentagon}]}}]"#);
    let json = shape_layer(&path_k, r#"{"a":0,"k":[0,0]}"#);
    // Default strict still rejects.
    assert!(matches!(
        compile_lottie(&json),
        Err(CompileError::UnsupportedMorph(_))
    ));
    // Lenient: compiles, resampled to the minimum vertex count (4).
    let out = compile_lottie_with_options(
        &json,
        CompileOptions {
            lenient_morph: true,
        },
    )
    .expect("lenient compiles");
    assert!(
        out.report
            .approximated
            .iter()
            .any(|m| m.contains("resampling")),
        "report: {:?}",
        out.report.approximated
    );
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Path)
        .expect("path track");
    assert_eq!(track.keyframes.len(), 2);
    for kf in &track.keyframes {
        if let AnimValue::Path(p) = &kf.value {
            // MoveTo + 3 LineTo (K=4 points) + Close.
            assert_eq!(p.commands.len(), 5, "resampled topology: {:?}", p.commands);
        } else {
            panic!("expected path keyframe");
        }
    }
    // Closedness change: strict default still rejects; lenient
    // normalizes to the first keyframe's closedness (D-43 remainder).
    let open = r#"{"v":[[0,0],[20,0],[20,20],[0,20]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":false}"#;
    let path_k2 = format!(r#"[{{"t":0,"s":[{square20}]}},{{"t":30,"s":[{open}]}}]"#);
    let json2 = shape_layer(&path_k2, r#"{"a":0,"k":[0,0]}"#);
    assert!(matches!(
        compile_lottie(&json2),
        Err(CompileError::UnsupportedMorph(_))
    ));
    let out2 = compile_lottie_with_options(
        &json2,
        CompileOptions {
            lenient_morph: true,
        },
    )
    .expect("lenient closedness normalization compiles");
    assert!(
        out2.report
            .approximated
            .iter()
            .any(|m| m.contains("resampling")),
        "report: {:?}",
        out2.report.approximated
    );
    let track2 = out2
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Path)
        .expect("path track");
    for kf in &track2.keyframes {
        if let AnimValue::Path(p) = &kf.value {
            // Normalized to closed (first keyframe): MoveTo + 3 LineTo + Close.
            assert_eq!(
                p.commands.len(),
                5,
                "closedness normalized: {:?}",
                p.commands
            );
        } else {
            panic!("expected path keyframe");
        }
    }
}

#[test]
fn l2_vertex_count_change_is_rejected_not_truncated() {
    let square20 = r#"{"v":[[0,0],[20,0],[20,20],[0,20]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}"#;
    let pentagon = r#"{"v":[[0,0],[20,0],[25,10],[10,20],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0],[0,0]],"c":true}"#;
    let path_k = format!(r#"[{{"t":0,"s":[{square20}]}},{{"t":30,"s":[{pentagon}]}}]"#);
    let json = shape_layer(&path_k, r#"{"a":0,"k":[0,0]}"#);
    match compile_lottie(&json) {
        Err(CompileError::UnsupportedMorph(what)) => {
            assert!(what.contains("Sq"), "morph error names the layer: {what}");
        }
        Err(e) => panic!("expected UnsupportedMorph, got {e}"),
        Ok(_) => panic!("expected UnsupportedMorph, got Ok"),
    }
}

#[test]
fn per_dimension_easing_falls_back_to_linear_with_report() {
    let pos_k = r#"{"a":1,"k":[{"o":{"x":[0.1,0.9],"y":[0,1]},"t":0,"s":[0,0]},{"i":{"x":[0.2,0.8],"y":[1,1]},"t":30,"s":[100,0]}]}"#;
    let json = shape_layer(SQUARE10, pos_k);
    let out = compile_lottie(&json).expect("compiles with fallback");
    assert!(
        out.report
            .approximated
            .iter()
            .any(|m| m.contains("per-dimension")),
        "report: {:?}",
        out.report.approximated
    );
    let pos_track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Position)
        .unwrap();
    assert_eq!(pos_track.keyframes[0].interpolation, Interpolation::Linear);
    assert_eq!(
        pos_track.keyframes[0].value,
        AnimValue::Vec2(bitras_animation::Vec2::ZERO)
    );
}

fn with_shape_item(item: &str) -> String {
    format!(
        r#"{{"fr":30,"ip":0,"op":30,"w":200,"h":200,"layers":[{{"ind":1,"ty":4,"nm":"L","ks":{{"p":{{"a":0,"k":[0,0]}}}},"shapes":[{{"ty":"gr","it":[{item},{{"ty":"fl","c":{{"a":0,"k":[0,1,0,1]}},"o":{{"a":0,"k":[100]}}}},{{"ty":"tr","p":{{"a":0,"k":[0,0]}}}}]}}]}}]}}"#
    )
}

#[test]
fn static_rect_and_ellipse_shapes_compile() {
    let rc = r#"{"ty":"rc","p":{"a":0,"k":[50,50]},"s":{"a":0,"k":[100,60]},"r":{"a":0,"k":[10]}}"#;
    let out = compile_lottie(&with_shape_item(rc)).expect("static rc compiles");
    let shape = out
        .validated
        .scene()
        .nodes
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Shape { .. }))
        .expect("shape node");
    match &shape.kind {
        NodeKind::Shape { path, .. } => {
            // MoveTo + 8 elevated segments + Close.
            assert_eq!(path.commands.len(), 10, "cmds: {:?}", path.commands);
            assert!(
                matches!(path.commands[0], PathCommand::MoveTo(p) if p.x == 10.0 && p.y == 20.0)
            );
            assert!(matches!(path.commands[9], PathCommand::Close));
        }
        _ => unreachable!(),
    }

    let el = r#"{"ty":"el","p":{"a":0,"k":[50,50]},"s":{"a":0,"k":[100,60]}}"#;
    let out = compile_lottie(&with_shape_item(el)).expect("static el compiles");
    let shape = out
        .validated
        .scene()
        .nodes
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Shape { .. }))
        .expect("shape node");
    match &shape.kind {
        NodeKind::Shape { path, .. } => {
            assert_eq!(path.commands.len(), 6, "cmds: {:?}", path.commands);
            assert!(
                matches!(&path.commands[1], PathCommand::CubicTo { end, .. } if end.x == 50.0 && end.y == 20.0)
            );
        }
        _ => unreachable!(),
    }
}

#[test]
fn animated_rect_ellipse_star_compile_as_path_tracks() {
    use bitras_animation::Property;
    let rc = r#"{"ty":"rc","p":{"a":0,"k":[50,50]},"s":{"a":1,"k":[{"t":0,"s":[100,60]},{"t":30,"s":[120,60]}]},"r":{"a":0,"k":[0]}}"#;
    let out = compile_lottie(&with_shape_item(rc)).expect("animated rc compiles");
    assert!(
        !out.report
            .unsupported
            .iter()
            .any(|m| m.contains("animated rc")),
        "report: {:?}",
        out.report.unsupported
    );
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Path)
        .expect("path track");
    assert_eq!(track.keyframes.len(), 2);

    let el = r#"{"ty":"el","p":{"a":0,"k":[50,50]},"s":{"a":1,"k":[{"t":0,"s":[100,60]},{"t":30,"s":[120,80]}]}}"#;
    let out = compile_lottie(&with_shape_item(el)).expect("animated el compiles");
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Path)
        .expect("path track");
    assert_eq!(track.keyframes.len(), 2);

    let sr = r#"{"ty":"sr","sy":1,"pt":{"a":0,"k":5},"p":{"a":0,"k":[50,50]},"or":{"a":1,"k":[{"t":0,"s":[50]},{"t":30,"s":[70]}]},"ir":{"a":0,"k":20},"r":{"a":0,"k":0}}"#;
    let out = compile_lottie(&with_shape_item(sr)).expect("animated sr compiles");
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Path)
        .expect("path track");
    assert_eq!(track.keyframes.len(), 2);
}

#[test]
fn scalar_static_and_3d_values_from_real_exports() {
    // Bare scalar rotation/opacity ("k": 90) and 3-component
    // position keyframes, as emitted by common exporters.
    let json = r#"{"fr":30,"ip":0,"op":30,"w":200,"h":200,"layers":[{"ind":1,"ty":4,"nm":"L","ks":{"r":{"a":0,"k":90},"o":{"a":0,"k":50},"p":{"a":1,"k":[{"t":0,"s":[0,0,7]},{"t":30,"s":[90,0,7]}]}},"shapes":[{"ty":"gr","it":[{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[10,0],[10,10],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}},{"ty":"tr","p":{"a":0,"k":[0,0]}}]}]}]}"#;
    let out = compile_lottie(json).expect("scalar/3d forms compile");
    let layer = &out.validated.scene().nodes[0];
    assert!((layer.transform.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert_eq!(layer.opacity, 0.5);
    assert!(
        out.report
            .approximated
            .iter()
            .any(|m| m.contains("3D values projected")),
        "report: {:?}",
        out.report.approximated
    );
}

#[test]
fn gradient_fill_linear_and_radial_compile() {
    use bitras_animation::{AnimValue, Gradient, Property};
    let gf = r#"{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[100,0],[100,100],[0,100]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}},{"ty":"gf","o":{"a":0,"k":[100]},"g":{"p":2,"k":{"a":0,"k":[0,1,0,0,1,0,0,1]}},"s":{"a":0,"k":[0,0]},"e":{"a":0,"k":[100,0]},"t":1}"#;
    let out = compile_lottie(&with_shape_item(gf)).expect("linear gradient compiles");
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::FillGradient)
        .expect("gradient track");
    assert_eq!(
        track.keyframes.len(),
        1,
        "static gradient is a constant track"
    );
    match &track.keyframes[0].value {
        AnimValue::Gradient(Gradient::Linear { start, end, stops }) => {
            assert_eq!((start.x, start.y, end.x, end.y), (0.0, 0.0, 100.0, 0.0));
            assert_eq!(stops.len(), 2);
            assert_eq!(stops[0].color, Color::rgba(1.0, 0.0, 0.0, 1.0));
            assert_eq!(stops[1].color, Color::rgba(0.0, 0.0, 1.0, 1.0));
        }
        other => panic!("expected linear gradient, got {other:?}"),
    }
    assert!(
        out.report
            .approximated
            .iter()
            .any(|m| m.contains("gradient wins")),
        "report: {:?}",
        out.report.approximated
    );

    let gf_radial = r#"{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[100,0],[100,100],[0,100]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}},{"ty":"gf","o":{"a":0,"k":[100]},"g":{"p":2,"k":{"a":0,"k":[0,1,1,1,1,0,0,0]}},"s":{"a":0,"k":[50,50]},"e":{"a":0,"k":[100,50]},"t":2}"#;
    let out = compile_lottie(&with_shape_item(gf_radial)).expect("radial gradient compiles");
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::FillGradient)
        .unwrap();
    match &track.keyframes[0].value {
        AnimValue::Gradient(Gradient::Radial { center, radius, .. }) => {
            assert_eq!((center.x, center.y, *radius), (50.0, 50.0, 50.0));
        }
        other => panic!("expected radial gradient, got {other:?}"),
    }
}

#[test]
fn gradient_over_32_stops_is_not_capped() {
    // D-11: Lottie gradients are no longer rejected or truncated above 32
    // stops; a 40-stop `gf` compiles with every authored stop intact.
    use bitras_animation::{AnimValue, Gradient, Property};
    let mut k = Vec::new();
    for i in 0..40 {
        let t = i as f32 / 39.0;
        k.extend_from_slice(&[format!("{t}"), "1".into(), "0".into(), "0".into()]);
    }
    let gf = format!(
        r#"{{"ty":"sh","ks":{{"a":0,"k":{{"v":[[0,0],[100,0],[100,100],[0,100]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}}}}},{{"ty":"gf","o":{{"a":0,"k":[100]}},"g":{{"p":40,"k":{{"a":0,"k":[{}]}}}},"s":{{"a":0,"k":[0,0]}},"e":{{"a":0,"k":[100,0]}},"t":1}}"#,
        k.join(",")
    );
    let out = compile_lottie(&with_shape_item(&gf)).expect("40-stop gradient compiles");
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::FillGradient)
        .expect("gradient track");
    match &track.keyframes[0].value {
        AnimValue::Gradient(Gradient::Linear { stops, .. }) => {
            assert_eq!(stops.len(), 40);
            assert_eq!(stops[39].color, Color::rgba(1.0, 0.0, 0.0, 1.0));
        }
        other => panic!("expected linear gradient, got {other:?}"),
    }
}

#[test]
fn gradient_stroke_compiles_to_stroke_gradient() {
    // F-232 (eval D-43/D-17): `gs` is supported end-to-end -- the
    // shape's StrokeStyle carries the gradient (synthesized stroke
    // when no solid `st` item exists) and a StrokeGradient track
    // drives it; nothing is reported unsupported.
    let sh = r#"{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[10,0],[10,10],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}}"#;
    let gs = r#"{"ty":"gs","o":{"a":0,"k":[100]},"g":{"p":2,"k":{"a":0,"k":[0,1,0,0,1,0,0,1]}},"s":{"a":0,"k":[0,0]},"e":{"a":0,"k":[10,0]},"t":1,"w":{"a":0,"k":[2]}}"#;
    let out =
        compile_lottie(&with_shape_item(&format!("{sh},{gs}"))).expect("gradient stroke compiles");
    assert!(
        !out.report
            .unsupported
            .iter()
            .any(|m| m.contains("gradient stroke")),
        "report: {:?}",
        out.report.unsupported
    );
    // Synthesized stroke: width from `gs.w`, gradient attached.
    let stroke = out
        .validated
        .scene()
        .nodes
        .iter()
        .find_map(|n| match &n.kind {
            NodeKind::Shape { stroke, .. } => stroke.clone(),
            _ => None,
        })
        .expect("shape node with stroke");
    assert_eq!(stroke.width, 2.0);
    let grad = stroke.gradient.expect("stroke gradient style");
    assert_eq!(grad.stops().len(), 2);
    assert_eq!(grad.stops()[0].color, Color::rgba(1.0, 0.0, 0.0, 1.0));
    // A StrokeGradient track exists and evaluates into overrides.
    assert!(
        out.validated
            .tracks()
            .iter()
            .any(|t| t.property == Property::StrokeGradient),
        "StrokeGradient track missing"
    );
    let mut ev = out.validated.evaluator();
    let scene = ev.evaluate(Time::from_seconds(0.0)).clone();
    let node_id = out
        .validated
        .scene()
        .nodes
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Shape { .. }))
        .map(|n| n.id.0 as usize)
        .expect("shape node id");
    assert!(
        scene.states[node_id]
            .overrides
            .stroke_gradient
            .as_ref()
            .is_some_and(|g| g.stops().len() == 2),
        "evaluated stroke gradient overrides missing"
    );
}

/// F-234 (eval D-43 subset): additive static masks attach to the
/// layer root as `mask_path`; subtractive modes stay reported.
#[test]
fn additive_static_mask_attaches_to_layer_root() {
    // F-234 (eval D-43 subset): additive static masks attach to the
    // layer root as `mask_path`; subtractive modes stay reported.
    let masked_layer = |mode: &str| -> String {
        let square = serde_json::json!({
            "v": [[0, 0], [10, 0], [10, 10], [0, 10]],
            "i": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "o": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "c": true
        });
        let doc = serde_json::json!({
            "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
            "layers": [{
                "ind": 1, "ty": 4, "nm": "L",
                "ks": {
                    "o": {"a": 0, "k": [100]}, "r": {"a": 0, "k": [0]},
                    "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
                    "s": {"a": 0, "k": [100, 100]}
                },
                "masksProperties": [{
                    "inv": false, "mode": mode,
                    "pt": {"a": 0, "k": square},
                    "o": {"a": 0, "k": [100]},
                    "f": {"a": 0, "k": [0, 0]}
                }],
                "shapes": [{
                    "ty": "gr",
                    "it": [
                        {"ty": "sh", "ks": {"a": 0, "k": square}},
                        {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}
                    ]
                }]
            }]
        });
        doc.to_string()
    };
    let out = compile_lottie(&masked_layer("a")).expect("additive mask compiles");
    assert!(
        !out.report.unsupported.iter().any(|m| m.contains("mask")),
        "report: {:?}",
        out.report.unsupported
    );
    let root = &out.validated.scene().nodes[0];
    let mask = root
        .mask_path
        .as_ref()
        .expect("mask attached to layer root");
    assert!(!mask.commands.is_empty(), "mask path has geometry");

    // F-260: a lone subtractive mask compiles to the composition
    // rect minus the mask contour (complement), no longer reported.
    let out = compile_lottie(&masked_layer("s")).expect("subtractive mask compiles");
    assert!(
        !out.report.unsupported.iter().any(|m| m.contains("mask")),
        "report: {:?}",
        out.report.unsupported
    );
    let root = &out.validated.scene().nodes[0];
    let mask = root.mask_path.as_ref().expect("subtractive mask attached");
    assert!(
        mask.commands.len() > 6,
        "complement rect + hole contour, got {} commands",
        mask.commands.len()
    );
}

#[test]
fn skew_and_axis_compile_to_transform() {
    // Static sk=45/sa=90 on the layer transform land in the base
    // Transform; no unsupported entries for them.
    let json = r#"{"fr":30,"ip":0,"op":30,"w":200,"h":200,"layers":[{"ind":1,"ty":4,"nm":"L","ks":{"sk":{"a":0,"k":45},"sa":{"a":0,"k":90},"p":{"a":0,"k":[0,0]}},"shapes":[{"ty":"gr","it":[{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[10,0],[10,10],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}},{"ty":"tr","p":{"a":0,"k":[0,0]}}]}]}]}"#;
    let out = compile_lottie(json).expect("skew compiles");
    assert!(
        out.report.unsupported.is_empty(),
        "report: {:?}",
        out.report.unsupported
    );
    let layer = &out.validated.scene().nodes[0];
    assert!(
        (layer.transform.skew - std::f32::consts::FRAC_PI_4).abs() < 1e-6,
        "skew={}",
        layer.transform.skew
    );
    assert!((layer.transform.skew_axis - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
}

#[test]
fn static_star_shape_compiles() {
    let sr = r#"{"ty":"sr","sy":1,"pt":{"a":0,"k":5},"p":{"a":0,"k":[50,50]},"or":{"a":0,"k":50},"ir":{"a":0,"k":20},"r":{"a":0,"k":0}}"#;
    let out = compile_lottie(&with_shape_item(sr)).expect("static star compiles");
    let shape = out
        .validated
        .scene()
        .nodes
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Shape { .. }))
        .expect("shape node");
    match &shape.kind {
        NodeKind::Shape { path, .. } => {
            // MoveTo + 10 elevated segments + Close; first point top (50,0).
            assert_eq!(path.commands.len(), 12, "cmds: {:?}", path.commands);
            assert!(
                matches!(path.commands[0], PathCommand::MoveTo(p) if p.x == 50.0 && p.y == 0.0)
            );
        }
        _ => unreachable!(),
    }
}

const SQUARE_SH: &str = r#"{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[100,0],[100,100],[0,100]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}}"#;

#[test]
fn trim_window_static_and_animated() {
    use bitras_animation::{PathCommand, Property};
    // Static window 25%..75% of the square perimeter.
    let tm = r#"{"ty":"tm","s":{"a":0,"k":[25]},"e":{"a":0,"k":[75]},"o":{"a":0,"k":[0]},"m":1}"#;
    let item = format!("{SQUARE_SH},{tm}");
    let out = compile_lottie(&with_shape_item(&item)).expect("trim compiles");
    assert!(
        out.report
            .approximated
            .iter()
            .any(|m| m.contains("parallel")),
        "report: {:?}",
        out.report.approximated
    );
    let mut ev = out.validated.evaluator();
    let scene = ev.evaluate(Time::ZERO).clone();
    // Shape node is index 2 (layer group, tr group, shape).
    let range = scene.states[2]
        .overrides
        .path
        .expect("trimmed path override");
    let cmds = &scene.path_buffer[range.start as usize..(range.start + range.len) as usize];
    // 25% of the 400-unit perimeter is the (100,0) corner; the
    // window then runs down the right edge to (0,100) at 75%.
    assert!(
        matches!(cmds[0], PathCommand::MoveTo(p) if p.x == 100.0 && p.y == 0.0),
        "start at 25%: {:?}",
        cmds[0]
    );
    assert!(
        cmds.iter()
            .any(|c| matches!(c, PathCommand::LineTo(p) if p.x > 97.0 && p.y > 97.0)),
        "near corner present: {:?}",
        cmds[38]
    );
    let _ = Property::Path;

    // Animated trim opening 0% -> 100%.
    let tm2 = r#"{"ty":"tm","s":{"a":0,"k":[0]},"e":{"a":1,"k":[{"t":0,"s":[0]},{"t":30,"s":[100]}]},"o":{"a":0,"k":[0]}}"#;
    let item2 = format!("{SQUARE_SH},{tm2}");
    let out2 = compile_lottie(&with_shape_item(&item2)).expect("animated trim compiles");
    let mut ev2 = out2.validated.evaluator();
    let mid = ev2.evaluate(Time::from_seconds(0.5)).clone();
    let range = mid.states[2]
        .overrides
        .path
        .expect("animated trim override");
    let cmds = &mid.path_buffer[range.start as usize..(range.start + range.len) as usize];
    // Half the perimeter from (0,0): top edge + right edge => (100,100).
    assert!(
        matches!(cmds[cmds.len() - 1], PathCommand::LineTo(p) if p.x == 100.0 && p.y == 100.0),
        "window end at mid: {:?}",
        cmds.last()
    );
}

#[test]
fn masks_are_reported_not_silently_ignored() {
    let json = r#"{"fr":30,"ip":0,"op":30,"w":200,"h":200,"layers":[{"ind":1,"ty":4,"nm":"L","masksProperties":[{}],"ks":{"p":{"a":0,"k":[0,0]}},"shapes":[{"ty":"gr","it":[{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[10,0],[10,10],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}},{"ty":"tr","p":{"a":0,"k":[0,0]}}]}]}]}"#;
    let out = compile_lottie(json).expect("compiles with masks reported");
    assert!(
        out.report
            .unsupported
            .iter()
            .any(|m| m.contains("masks unsupported")),
        "report: {:?}",
        out.report.unsupported
    );
}

#[test]
fn time_remap_bakes_instead_of_reporting() {
    let json = r#"{"fr":30,"ip":0,"op":30,"w":100,"h":100,"layers":[{"ind":1,"ty":4,"nm":"L","tm":{"a":0,"k":[0]},"ks":{"p":{"a":0,"k":[0,0]}},"shapes":[{"ty":"gr","it":[{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[10,0],[10,10],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}},{"ty":"tr","p":{"a":0,"k":[0,0]}}]}]}]}"#;
    // F-261: static tm bakes at the remapped source time; with no
    // animated tracks in the layer there is nothing to resample, so
    // the compile is clean (no unsupported entry).
    let out = compile_lottie(json).expect("compiles with time remap baked");
    assert!(
        out.report
            .unsupported
            .iter()
            .all(|m| !m.contains("time remapping")),
        "report: {:?}",
        out.report.unsupported
    );
}

#[test]
fn text_and_image_layers_compile() {
    use bitras_animation::{AssetId, FontRef};
    let text_json = r#"{"fr":30,"ip":0,"op":30,"w":200,"h":100,"layers":[{"ind":1,"ty":5,"nm":"T","ks":{"p":{"a":0,"k":[10,10]}},"t":{"d":{"k":[{"s":{"t":"Hello","f":"Arial","s":24,"fc":[1,0,0,1]},"t":0}]}}}]}"#;
    let out = compile_lottie(text_json).expect("text compiles");
    let node = &out.validated.scene().nodes[0];
    match &node.kind {
        NodeKind::Text {
            content,
            font_size,
            color,
            font,
            ..
        } => {
            assert_eq!(content, "Hello");
            assert_eq!(*font_size, 24.0);
            assert_eq!(*color, Color::rgba(1.0, 0.0, 0.0, 1.0));
            assert_eq!(
                font,
                &Some(FontRef {
                    family: "Arial".into(),
                    weight: 400,
                    style: 0
                })
            );
        }
        other => panic!("expected text node, got {other:?}"),
    }

    let img_json = r#"{"fr":30,"ip":0,"op":30,"w":200,"h":100,"assets":[{"id":"7","w":50,"h":40,"p":"img.png"}],"layers":[{"ind":1,"ty":2,"nm":"I","refId":"7","ks":{"p":{"a":0,"k":[5,5]}}}]}"#;
    let out = compile_lottie(img_json).expect("image compiles");
    let node = &out.validated.scene().nodes[0];
    match &node.kind {
        NodeKind::Image { asset_id, rect } => {
            assert_eq!(*asset_id, AssetId(7));
            assert_eq!((rect.width, rect.height), (50.0, 40.0));
        }
        other => panic!("expected image node, got {other:?}"),
    }
}

#[test]
fn precomp_layers_compile_with_time_offset() {
    let json = r##"{
      "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 100,
      "assets": [{"id": "comp1", "ip": 0, "op": 30, "layers": [
        {"ind": 11, "ty": 4, "nm": "Inner", "ks": {"p": {"a": 1, "k": [{"t": 0, "s": [0, 0]}, {"t": 30, "s": [90, 0]}]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[10,0],[10,10],[0,10]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]}
      ]}],
      "layers": [
        {"ind": 1, "ty": 0, "nm": "Pre", "refId": "comp1", "st": 30, "ks": {"p": {"a": 0, "k": [0, 0]}}}
      ]}"##;
    let out = compile_lottie(json).expect("precomp compiles");
    assert_eq!(out.validated.duration(), Time::from_seconds(2.0));
    // Nodes: 0=precomp group, 1=inner layer group, 2=shape group, 3=shape.
    let mut ev = out.validated.evaluator();
    let at_start = ev.evaluate(Time::from_seconds(1.0)).clone();
    assert!(
        (at_start.states[1].world.tx - 0.0).abs() < 0.01,
        "inner starts at offset time: {}",
        at_start.states[1].world.tx
    );
    let mid = ev.evaluate(Time::from_seconds(1.5)).clone();
    assert!(
        (mid.states[1].world.tx - 45.0).abs() < 0.05,
        "inner mid tx={}",
        mid.states[1].world.tx
    );
}

#[test]
fn precomp_cycle_is_reported_not_infinite() {
    let json = r#"{"fr":30,"ip":0,"op":30,"w":100,"h":100,"assets":[{"id":"c1","ip":0,"op":30,"layers":[{"ind":9,"ty":0,"nm":"Self","refId":"c1","ks":{"p":{"a":0,"k":[0,0]}}}]}],"layers":[{"ind":1,"ty":0,"nm":"Top","refId":"c1","ks":{"p":{"a":0,"k":[0,0]}}}]}"#;
    let out = compile_lottie(json).expect("cycle compiles with report");
    assert!(
        out.report.unsupported.iter().any(|m| m.contains("cycle")),
        "report: {:?}",
        out.report.unsupported
    );
}

#[test]
fn solid_color_layer_compiles() {
    let json = r#"{"fr":30,"ip":0,"op":30,"w":200,"h":100,"layers":[{"ind":1,"ty":1,"nm":"BG","sc":[0,0,1,1],"sw":200,"sh":100,"ks":{"p":{"a":0,"k":[0,0]}}}]}"#;
    let out = compile_lottie(json).expect("solid compiles");
    let node = &out.validated.scene().nodes[0];
    match &node.kind {
        NodeKind::Shape { fill, path, .. } => {
            assert_eq!(*fill, Some(Color::rgba(0.0, 0.0, 1.0, 1.0)));
            assert_eq!(path.commands.len(), 5);
        }
        other => panic!("expected shape node, got {other:?}"),
    }
}

#[test]
fn sr_roundness_is_reported() {
    let sr = r#"{"ty":"sr","sy":1,"pt":{"a":0,"k":5},"p":{"a":0,"k":[50,50]},"or":{"a":0,"k":50},"ir":{"a":0,"k":20},"os":{"a":0,"k":25},"r":{"a":0,"k":0}}"#;
    let out = compile_lottie(&with_shape_item(sr)).expect("star compiles");
    assert!(
        out.report
            .approximated
            .iter()
            .any(|m| m.contains("roundness")),
        "report: {:?}",
        out.report.approximated
    );

    let json = r#"{"fr":30,"ip":0,"op":30,"w":200,"h":100,"layers":[{"ind":1,"ty":4,"nm":"L","ip":10,"op":20,"ks":{"p":{"a":0,"k":[0,0]}},"shapes":[{"ty":"gr","it":[{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[10,0],[10,10],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}},{"ty":"tr","p":{"a":0,"k":[0,0]}}]}]}]}"#;
    // F-259: the visibility window now compiles to a Visible track
    // (covered in depth by visibility_window_becomes_visible_track);
    // it must no longer be reported unsupported.
    let out = compile_lottie(json).expect("compiles with visibility window");
    assert!(
        out.report
            .unsupported
            .iter()
            .all(|m| !m.contains("visibility window")),
        "report: {:?}",
        out.report.unsupported
    );
}

#[test]
fn expression_only_properties_are_skipped_with_report() {
    // Position is expression-driven without baked keyframes:
    // compilation succeeds, base position kept, gap reported.
    let json = r#"{"fr":30,"ip":0,"op":30,"w":200,"h":100,"layers":[{"ind":1,"ty":4,"nm":"L","ks":{"p":{"x":"effectPoint(1,2)"}},"shapes":[{"ty":"gr","it":[{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[10,0],[10,10],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}},{"ty":"tr","p":{"a":0,"k":[3,4]}}]}]}]}"#;
    let out = compile_lottie(json).expect("expression-only position does not fail compile");
    assert!(
        out.report
            .unsupported
            .iter()
            .any(|m| m.contains("expression-driven")),
        "report: {:?}",
        out.report.unsupported
    );
    assert_eq!(
        out.validated.scene().nodes[0].transform.position,
        bitras_animation::Vec2::ZERO
    );
    // Group transform still applied.
    assert_eq!(
        out.validated.scene().nodes[1].transform.position,
        bitras_animation::Vec2::new(3.0, 4.0)
    );
}

#[test]
fn malformed_shapes_never_panic() {
    for input in [
        "[]",
        "42",
        "\"x\"",
        "{}",
        r#"{"fr":30,"ip":0,"op":30,"layers":[42]}"#,
        r#"{"fr":30,"ip":0,"op":30,"layers":[{"ty":4}]}"#,
    ] {
        let _ = compile_lottie(input); // Ok or Err, never panic
    }
}

#[test]
fn invalid_inputs_are_explicit_errors() {
    assert!(matches!(
        compile_lottie("{"),
        Err(CompileError::InvalidJson(_))
    ));
    assert!(matches!(
        compile_lottie(r#"{"fr":30,"ip":0,"op":30,"layers":[]}"#),
        Err(CompileError::NoLayers)
    ));
    assert!(matches!(
        compile_lottie(r#"{"layers":[]}"#),
        Err(CompileError::InvalidNumber("fr"))
    ));
}

#[test]
fn visibility_window_becomes_visible_track() {
    // F-259 (eval D-43): ip/op differing from the composition window
    // compile to a hold-stepped Visible track on the layer root.
    let json = shape_layer(SQUARE10, r#"{"a":0,"k":[0,0]}"#)
        .replace("\"nm\":\"Sq\"", "\"nm\":\"Sq\",\"ip\":10,\"op\":20");
    let out = compile_lottie(&json).expect("windowed layer compiles");
    assert!(
        out.report
            .unsupported
            .iter()
            .all(|u| !u.contains("visibility window")),
        "report: {:?}",
        out.report
    );
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Visible)
        .expect("Visible track");
    assert_eq!(track.keyframes.len(), 3);
    let mut ev = out.validated.evaluator();
    let mut at =
        |t: f64| ev.evaluate(Time::from_seconds(t)).clone().states[track.node.0 as usize].visible;
    assert!(!at(0.1), "before ip=10f hidden");
    assert!(at(0.5), "inside window visible");
    assert!(!at(0.9), "after op=20f hidden");
}

/// F-260 (eval D-43): subtractive-after-additive unions as a
/// reversed-winding hole; inverted additive masks become the
/// composition rect minus the mask contour; intersect masks stay
/// reported.
#[test]
fn subtractive_and_inverted_masks_compile() {
    use bitras_animation::PathCommand;
    let square = |x0: f64| {
        serde_json::json!({
            "v": [[x0, 0], [x0 + 10.0, 0], [x0 + 10.0, 10], [x0, 10]],
            "i": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "o": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "c": true
        })
    };
    let mask = |mode: &str, inv: bool, sq: serde_json::Value| {
        serde_json::json!({
            "inv": inv, "mode": mode,
            "pt": {"a": 0, "k": sq},
            "o": {"a": 0, "k": [100]},
            "f": {"a": 0, "k": [0, 0]}
        })
    };
    let doc_with = |masks: serde_json::Value| -> String {
        serde_json::json!({
            "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
            "layers": [{
                "ind": 1, "ty": 4, "nm": "L",
                "ks": {
                    "o": {"a": 0, "k": [100]}, "r": {"a": 0, "k": [0]},
                    "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
                    "s": {"a": 0, "k": [100, 100]}
                },
                "masksProperties": masks,
                "shapes": [{
                    "ty": "gr",
                    "it": [
                        {"ty": "sh", "ks": {"a": 0, "k": square(0.0)}},
                        {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}
                    ]
                }]
            }]
        })
        .to_string()
    };

    // Additive then subtractive: two contours in one NonZero path.
    let out = compile_lottie(&doc_with(serde_json::json!([
        mask("a", false, square(0.0)),
        mask("s", false, square(5.0)),
    ])))
    .expect("add+subtract compiles");
    assert!(
        !out.report.unsupported.iter().any(|m| m.contains("mask")),
        "report: {:?}",
        out.report.unsupported
    );
    let mp = out.validated.scene().nodes[0]
        .mask_path
        .as_ref()
        .expect("combined mask attached");
    assert_eq!(mp.commands.len(), 12, "two elevated square contours");

    // Inverted additive alone: composition rect first, hole second.
    let out = compile_lottie(&doc_with(serde_json::json!([mask("a", true, square(0.0))])))
        .expect("inverted mask compiles");
    assert!(
        !out.report.unsupported.iter().any(|m| m.contains("mask")),
        "report: {:?}",
        out.report.unsupported
    );
    let mp = out.validated.scene().nodes[0]
        .mask_path
        .as_ref()
        .expect("inverted mask attached");
    assert!(matches!(mp.commands[0], PathCommand::MoveTo(p) if p.x == 0.0 && p.y == 0.0));
    assert!(matches!(mp.commands[1], PathCommand::LineTo(p) if p.x == 200.0 && p.y == 0.0));

    // F-275: a lone intersect compiles to one clip level (no base path).
    let out = compile_lottie(&doc_with(serde_json::json!([mask(
        "i",
        false,
        square(0.0)
    )])))
    .expect("intersect mask compiles");
    assert!(
        !out.report
            .unsupported
            .iter()
            .any(|m| m.contains("intersect")),
        "report: {:?}",
        out.report.unsupported
    );
    let root = &out.validated.scene().nodes[0];
    assert!(root.mask_path.is_none());
    assert_eq!(root.mask_clips.len(), 1);

    // Additive then intersect: base path plus one level.
    let out = compile_lottie(&doc_with(serde_json::json!([
        mask("a", false, square(0.0)),
        mask("i", false, square(5.0)),
    ])))
    .expect("add+intersect compiles");
    let root = &out.validated.scene().nodes[0];
    assert!(root.mask_path.is_some());
    assert_eq!(root.mask_clips.len(), 1);

    // Ops after an intersect revoke the whole mask stack.
    let out = compile_lottie(&doc_with(serde_json::json!([
        mask("i", false, square(0.0)),
        mask("a", false, square(5.0)),
    ])))
    .expect("combo reported, compiles");
    assert!(
        out.report
            .unsupported
            .iter()
            .any(|m| m.contains("after intersect")),
        "report: {:?}",
        out.report.unsupported
    );
    let root = &out.validated.scene().nodes[0];
    assert!(root.mask_path.is_none() && root.mask_clips.is_empty());
}

/// F-261 (eval D-43): time-remapped layers bake their tracks at
/// composition-frame steps; a 2x slow-down (tm 0 -> 0.5s over the
/// 1 s composition) lands halfway through the source move at t=1.
#[test]
fn time_remapped_layer_bakes_warped_tracks() {
    let pos_k = r#"{"a":1,"k":[{"t":0,"s":[0,0]},{"t":30,"s":[90,0]}]}"#;
    let tm_k = r#"{"a":1,"k":[{"t":0,"s":[0]},{"t":30,"s":[0.5]}]}"#;
    let json = shape_layer(SQUARE10, pos_k)
        .replace("\"nm\":\"Sq\"", &format!("\"nm\":\"Sq\",\"tm\":{tm_k}"));
    let out = compile_lottie(&json).expect("time-remapped layer compiles");
    assert!(
        out.report
            .unsupported
            .iter()
            .all(|u| !u.contains("time remapping")),
        "report: {:?}",
        out.report.unsupported
    );
    assert!(
        out.report
            .approximated
            .iter()
            .any(|m| m.contains("time remapping")),
        "report: {:?}",
        out.report.approximated
    );
    let pos = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Position)
        .expect("position track");
    assert!(pos.keyframes.len() > 2, "baked frame-step keyframes");
    let node = pos.node.0 as usize;
    let mut ev = out.validated.evaluator();
    let at = |t: f64, ev: &mut bitras_animation::Evaluator| {
        ev.evaluate(Time::from_seconds(t)).clone().states[node]
            .world
            .tx
    };
    assert!(
        (at(1.0, &mut ev) - 45.0).abs() < 0.5,
        "end still at source 0.5s"
    );

    // Static tm freezes the layer at the remapped source time.
    let json = shape_layer(SQUARE10, pos_k).replace(
        "\"nm\":\"Sq\"",
        "\"nm\":\"Sq\",\"tm\":{\"a\":0,\"k\":[0.5]}",
    );
    let out = compile_lottie(&json).expect("static remap compiles");
    let pos = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Position)
        .expect("position track");
    assert_eq!(pos.keyframes.len(), 1, "static remap collapses to one key");
    let mut ev = out.validated.evaluator();
    let tx = ev.evaluate(Time::from_seconds(0.9)).clone().states[pos.node.0 as usize]
        .world
        .tx;
    assert!((tx - 45.0).abs() < 0.05, "frozen at source 0.5s, tx={tx}");
}

/// F-262 (eval D-43): animated additive masks compile to a
/// `MaskPath` track on the layer root (no static mask_path);
/// animated subtractive masks stay reported.
#[test]
fn animated_additive_mask_compiles_to_track() {
    let sq = |x0: f64| {
        serde_json::json!({
            "v": [[x0, 0], [x0 + 10.0, 0], [x0 + 10.0, 10], [x0, 10]],
            "i": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "o": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "c": true
        })
    };
    let doc_with = |mode: &str, animated: bool| -> String {
        let pt = if animated {
            serde_json::json!({"a": 1, "k": [
                {"t": 0, "s": [sq(0.0)]},
                {"t": 30, "s": [sq(10.0)]},
            ]})
        } else {
            serde_json::json!({"a": 0, "k": sq(0.0)})
        };
        serde_json::json!({
            "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
            "layers": [{
                "ind": 1, "ty": 4, "nm": "L",
                "ks": {
                    "o": {"a": 0, "k": [100]}, "r": {"a": 0, "k": [0]},
                    "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
                    "s": {"a": 0, "k": [100, 100]}
                },
                "masksProperties": [{
                    "inv": false, "mode": mode,
                    "pt": pt,
                    "o": {"a": 0, "k": [100]},
                    "f": {"a": 0, "k": [0, 0]}
                }],
                "shapes": [{
                    "ty": "gr",
                    "it": [
                        {"ty": "sh", "ks": {"a": 0, "k": sq(0.0)}},
                        {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}
                    ]
                }]
            }]
        })
        .to_string()
    };

    let out = compile_lottie(&doc_with("a", true)).expect("animated additive mask compiles");
    assert!(
        !out.report.unsupported.iter().any(|m| m.contains("mask")),
        "report: {:?}",
        out.report.unsupported
    );
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::MaskPath)
        .expect("MaskPath track");
    assert_eq!(track.keyframes.len(), 2);
    assert!(
        out.validated.scene().nodes[0].mask_path.is_none(),
        "animated masks live on the track, not the static field"
    );

    // F-263: animated subtractive alone compiles to the complement
    // (composition rect + reversed contour) per keyframe.
    let out = compile_lottie(&doc_with("s", true)).expect("animated subtractive compiles");
    assert!(
        !out.report.unsupported.iter().any(|m| m.contains("mask")),
        "report: {:?}",
        out.report.unsupported
    );
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::MaskPath)
        .expect("MaskPath track");
    let AnimValue::Path(mp) = &track.keyframes[0].value else {
        panic!("path keyframe expected");
    };
    assert!(
        matches!(mp.commands[1], PathCommand::LineTo(p) if p.x == 200.0 && p.y == 0.0),
        "complement rect must lead, got {:?}",
        mp.commands.get(1)
    );

    // Animated inverted additive: same complement shape.
    let json = doc_with("a", true).replace("\"inv\":false", "\"inv\":true");
    let out = compile_lottie(&json).expect("animated inverted compiles");
    assert!(out
        .validated
        .tracks()
        .iter()
        .any(|t| t.property == Property::MaskPath));

    // Animated intersect stays reported with no track.
    let out = compile_lottie(&doc_with("i", true)).expect("animated intersect reported");
    assert!(
        out.report
            .unsupported
            .iter()
            .any(|m| m.contains("intersect")),
        "report: {:?}",
        out.report.unsupported
    );
    assert!(out
        .validated
        .tracks()
        .iter()
        .all(|t| t.property != Property::MaskPath));
}

/// F-264 (eval D-43): time remaps on layers inside a precomposition
/// bake with the scope offset (st=30 = 1.0 s): inner slow-mo
/// 0 -> 0.5 s lands at source x=45 at comp t=2.0.
#[test]
fn time_remap_inside_precomp_bakes_with_scope_offset() {
    let json = r##"{
      "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 100,
      "assets": [{"id": "comp1", "ip": 0, "op": 30, "layers": [
        {"ind": 11, "ty": 4, "nm": "Inner",
         "tm": {"a": 1, "k": [{"t": 0, "s": [0]}, {"t": 30, "s": [0.5]}]},
         "ks": {"p": {"a": 1, "k": [{"t": 0, "s": [0, 0]}, {"t": 30, "s": [90, 0]}]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[10,0],[10,10],[0,10]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]}
      ]}],
      "layers": [
        {"ind": 1, "ty": 0, "nm": "Pre", "refId": "comp1", "st": 30, "ks": {"p": {"a": 0, "k": [0, 0]}}}
      ]}"##;
    let out = compile_lottie(json).expect("precomp tm compiles");
    assert!(
        out.report
            .unsupported
            .iter()
            .all(|m| !m.contains("time remapping")),
        "report: {:?}",
        out.report.unsupported
    );
    assert!(
        out.report
            .approximated
            .iter()
            .any(|m| m.contains("time remapping")),
        "report: {:?}",
        out.report.approximated
    );
    // Nodes: 0=precomp group, 1=inner layer group, 2=shape group, 3=shape.
    let mut ev = out.validated.evaluator();
    let at_start = ev.evaluate(Time::from_seconds(1.0)).clone();
    assert!(
        (at_start.states[1].world.tx - 0.0).abs() < 0.01,
        "inner starts at x=0: {}",
        at_start.states[1].world.tx
    );
    let at_end = ev.evaluate(Time::from_seconds(2.0)).clone();
    assert!(
        (at_end.states[1].world.tx - 45.0).abs() < 0.5,
        "slow-mo ends halfway (x=45): {}",
        at_end.states[1].world.tx
    );
}

/// F-266 (eval D-43): Gaussian Blur effects compile to the layer
/// root's base blur (static) or a `Blur` track (keyframed);
/// directional blur stays reported.
#[test]
fn gaussian_blur_effect_compiles() {
    let ef = |blurriness: &str, bd: u32| -> String {
        format!(
            r#""ef":[{{"ty":29,"nm":"Gaussian Blur","mn":"ADBE Gaussian Blur 2","ix":1,"en":1,"ef":[{{"ty":0,"nm":"Blurriness","v":{blurriness}}},{{"ty":7,"nm":"Blur Dimensions","v":{{"a":0,"k":{bd}}}}},{{"ty":7,"nm":"Repeat Edge Pixels","v":{{"a":0,"k":0}}}}]}}]"#
        )
    };
    let doc_with = |ef_json: &str| -> String {
        shape_layer(SQUARE10, r#"{"a":0,"k":[0,0]}"#)
            .replace("\"nm\":\"Sq\",", &format!("\"nm\":\"Sq\",{ef_json},"))
    };

    // Static blurriness lands on the root's base blur.
    let out =
        compile_lottie(&doc_with(&ef(r#"{"a":0,"k":[10]}"#, 0))).expect("static blur compiles");
    assert!(
        !out.report.unsupported.iter().any(|m| m.contains("effect")),
        "report: {:?}",
        out.report.unsupported
    );
    assert_eq!(out.validated.scene().nodes[0].blur, 10.0);

    // Keyframed blurriness becomes a Blur track.
    let kf = r#"{"a":1,"k":[{"t":0,"s":[0]},{"t":30,"s":[20]}]}"#;
    let out = compile_lottie(&doc_with(&ef(kf, 0))).expect("keyframed blur compiles");
    let track = out
        .validated
        .tracks()
        .iter()
        .find(|t| t.property == Property::Blur)
        .expect("Blur track");
    assert_eq!(track.keyframes.len(), 2);

    // Directional blur (bd=1) stays reported, effect skipped.
    let out = compile_lottie(&doc_with(&ef(r#"{"a":0,"k":[10]}"#, 1)))
        .expect("directional blur reported, compiles");
    assert!(
        out.report
            .unsupported
            .iter()
            .any(|m| m.contains("directional")),
        "report: {:?}",
        out.report.unsupported
    );
    assert_eq!(out.validated.scene().nodes[0].blur, 0.0);
}

/// F-276 (eval D-43): a lone difference mask behaves as additive
/// (or its complement when inverted); combined with other masks
/// it stays reported.
#[test]
fn lone_difference_mask_compiles_like_additive() {
    let sq = |x0: f64| {
        serde_json::json!({
            "v": [[x0, 0], [x0 + 10.0, 0], [x0 + 10.0, 10], [x0, 10]],
            "i": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "o": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "c": true
        })
    };
    let mask = |mode: &str, inv: bool, sq: serde_json::Value| {
        serde_json::json!({
            "inv": inv, "mode": mode,
            "pt": {"a": 0, "k": sq},
            "o": {"a": 0, "k": [100]},
            "f": {"a": 0, "k": [0, 0]}
        })
    };
    let doc_with = |masks: serde_json::Value| -> String {
        serde_json::json!({
            "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
            "layers": [{
                "ind": 1, "ty": 4, "nm": "L",
                "ks": {
                    "o": {"a": 0, "k": [100]}, "r": {"a": 0, "k": [0]},
                    "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
                    "s": {"a": 0, "k": [100, 100]}
                },
                "masksProperties": masks,
                "shapes": [{
                    "ty": "gr",
                    "it": [
                        {"ty": "sh", "ks": {"a": 0, "k": sq(0.0)}},
                        {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}
                    ]
                }]
            }]
        })
        .to_string()
    };

    let out = compile_lottie(&doc_with(serde_json::json!([mask("d", false, sq(0.0))])))
        .expect("lone difference compiles");
    assert!(
        !out.report.unsupported.iter().any(|m| m.contains("mask")),
        "report: {:?}",
        out.report.unsupported
    );
    assert!(out.validated.scene().nodes[0].mask_path.is_some());

    let out = compile_lottie(&doc_with(serde_json::json!([
        mask("a", false, sq(0.0)),
        mask("d", false, sq(5.0)),
    ])))
    .expect("combined difference reported, compiles");
    assert!(
        out.report
            .unsupported
            .iter()
            .any(|m| m.contains("difference masks combined")),
        "report: {:?}",
        out.report.unsupported
    );
}
