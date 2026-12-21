//! Pixel acceptance for the Lottie compiler (plan sec.19.3):
//! Lottie JSON -> compiled IR -> animation-bitras adapter ->
//! software backend. A white field with a red square morphing
//! 100x100 -> 200x200 over 1 s; at t=0.5 s the square spans
//! [100,250]x[100,250]. Layers are listed top-first in the JSON
//! (square first), which also exercises paint-order reversal.

use bitras_animation::Time;
use bitras_animation_bitras::build_scene;
use bitras_animation_lottie::compile_lottie;
use bitras_core::backend::RenderBackend;
use bitras_core::render_graph::Batcher;
use bitras_software::SoftwareBackend;

const JSON: &str = r##"{
  "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 400, "h": 300,
  "layers": [
    {
      "ind": 2, "ty": 4, "nm": "Square",
      "ks": {
        "p": {"a": 0, "k": [100, 100]},
        "a": {"a": 0, "k": [0, 0]},
        "s": {"a": 0, "k": [100, 100]},
        "r": {"a": 0, "k": [0]},
        "o": {"a": 0, "k": [100]}
      },
      "shapes": [
        {"ty": "gr", "it": [
          {"ty": "sh", "ks": {"a": 1, "k": [
            {"t": 0, "s": [{"v": [[0,0],[100,0],[100,100],[0,100]],
                            "i": [[0,0],[0,0],[0,0],[0,0]],
                            "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}]},
            {"t": 30, "s": [{"v": [[0,0],[200,0],[200,200],[0,200]],
                             "i": [[0,0],[0,0],[0,0],[0,0]],
                             "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}]}
          ]}},
          {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
          {"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
           "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]}, "o": {"a": 0, "k": [100]}}
        ]}
      ]
    },
    {
      "ind": 1, "ty": 4, "nm": "Field",
      "ks": {
        "p": {"a": 0, "k": [0, 0]},
        "a": {"a": 0, "k": [0, 0]},
        "s": {"a": 0, "k": [100, 100]},
        "r": {"a": 0, "k": [0]},
        "o": {"a": 0, "k": [100]}
      },
      "shapes": [
        {"ty": "gr", "it": [
          {"ty": "sh", "ks": {"a": 0, "k": {
            "v": [[0,0],[400,0],[400,300],[0,300]],
            "i": [[0,0],[0,0],[0,0],[0,0]],
            "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
          {"ty": "fl", "c": {"a": 0, "k": [1, 1, 1, 1]}, "o": {"a": 0, "k": [100]}},
          {"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
           "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]}, "o": {"a": 0, "k": [100]}}
        ]}
      ]
    }
  ]
}"##;

#[test]
fn lottie_morph_pixel_acceptance() {
    let out = compile_lottie(JSON).expect("fixture compiles");
    assert!(
        out.report.unsupported.is_empty(),
        "report: {:?}",
        out.report
    );
    assert_eq!(out.validated.duration(), Time::from_seconds(1.0));

    let mut evaluator = out.validated.evaluator();
    let evaluated = evaluator.evaluate(Time::from_seconds(0.5)).clone();
    let scene = build_scene(&out.validated, &evaluated, |_| None, |_| None);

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
    assert_eq!(pixel(225, 175), [255, 0, 0, 255], "inside mid-morph square");
    assert_eq!(
        pixel(275, 175),
        [255, 255, 255, 255],
        "outside mid-morph square"
    );
    assert_eq!(pixel(50, 50), [255, 255, 255, 255], "white field corner");
}

fn render_at(json: &str, w: u32, h: u32, t: f64) -> (u32, Vec<u8>) {
    let out = compile_lottie(json).expect("fixture compiles");
    let mut evaluator = out.validated.evaluator();
    let evaluated = evaluator.evaluate(Time::from_seconds(t)).clone();
    let scene = build_scene(&out.validated, &evaluated, |_| None, |_| None);
    let commands = Batcher::new().batch(&scene);
    let mut backend = SoftwareBackend::new(w, h).expect("software backend");
    backend.begin_frame();
    backend.execute(&commands);
    backend.end_frame();
    let (width, _height, px) = backend.pixels();
    (width, px.to_vec())
}

fn px_at(px: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

#[test]
fn lottie_transform_easing_pixel_acceptance() {
    // Red 100x100 square easing [0,150] -> [400,150] over 2 s on a
    // white 800x400 field (layers top-first in the JSON).
    let json = r##"{
      "fr": 30, "ip": 0, "op": 60, "w": 800, "h": 400,
      "layers": [
        {"ind": 2, "ty": 4, "nm": "Sq", "ks": {
          "p": {"a": 1, "k": [
            {"i": {"x": [0.5], "y": [1]}, "o": {"x": [0.5], "y": [0]}, "t": 0, "s": [0, 150]},
            {"i": {"x": [0.5], "y": [1]}, "t": 60, "s": [400, 150]}]},
          "a": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [100, 100]},
          "r": {"a": 0, "k": 0}, "o": {"a": 0, "k": 100}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[100,0],[100,100],[0,100]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]},
        {"ind": 1, "ty": 4, "nm": "Field", "ks": {"p": {"a": 0, "k": [0, 0]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[800,0],[800,400],[0,400]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "fl", "c": {"a": 0, "k": [1, 1, 1, 1]}, "o": {"a": 0, "k": [100]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]}
      ]}"##;
    let (w, px) = render_at(json, 800, 400, 1.0);
    // Ease-in-out midpoint: square spans x in [200,300].
    assert_eq!(
        px_at(&px, w, 250, 200),
        [255, 0, 0, 255],
        "square center at midpoint"
    );
    assert_eq!(px_at(&px, w, 50, 200), [255, 255, 255, 255], "not at left");
    assert_eq!(
        px_at(&px, w, 750, 200),
        [255, 255, 255, 255],
        "not at right"
    );
}

#[test]
fn lottie_gradient_fill_pixel_acceptance() {
    // Red -> blue linear gradient across a 200x100 rect.
    let json = r##"{
      "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 100,
      "layers": [
        {"ind": 1, "ty": 4, "nm": "Grad", "ks": {"p": {"a": 0, "k": [0, 0]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[200,0],[200,100],[0,100]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "gf", "o": {"a": 0, "k": [100]},
            "g": {"p": 2, "k": {"a": 0, "k": [0, 1, 0, 0, 1, 0, 0, 1]}},
            "s": {"a": 0, "k": [0, 0]}, "e": {"a": 0, "k": [200, 0]}, "t": 1},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]}
      ]}"##;
    let (w, px) = render_at(json, 200, 100, 0.0);
    let near = |c: u8, target: i32| (i32::from(c) - target).abs() <= 3;
    let mid = px_at(&px, w, 100, 50);
    assert!(
        near(mid[0], 128) && near(mid[1], 0) && near(mid[2], 128),
        "midpoint purple, got {mid:?}"
    );
    let left = px_at(&px, w, 5, 50);
    assert!(left[0] > 240 && left[2] < 20, "left near red, got {left:?}");
    let right = px_at(&px, w, 195, 50);
    assert!(
        right[2] > 240 && right[0] < 20,
        "right near blue, got {right:?}"
    );
}

#[test]
fn lottie_radial_gradient_pixel_acceptance() {
    // White center fading to black at radius 50 (t=2 radial).
    let json = r##"{
      "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 100,
      "layers": [
        {"ind": 1, "ty": 4, "nm": "Rad", "ks": {"p": {"a": 0, "k": [0, 0]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[200,0],[200,100],[0,100]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "gf", "o": {"a": 0, "k": [100]},
            "g": {"p": 2, "k": {"a": 0, "k": [0, 1, 1, 1, 1, 0, 0, 0]}},
            "s": {"a": 0, "k": [100, 50]}, "e": {"a": 0, "k": [150, 50]}, "t": 2},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]}
      ]}"##;
    let (w, px) = render_at(json, 200, 100, 0.0);
    let center = px_at(&px, w, 100, 50);
    assert!(
        center[0] > 248 && center[1] > 248 && center[2] > 248,
        "center near-white, got {center:?}"
    );
    assert_eq!(
        px_at(&px, w, 10, 50),
        [0, 0, 0, 255],
        "far from center clamped black"
    );
    let mid = px_at(&px, w, 125, 50);
    assert!(
        mid[0] > 110 && mid[0] < 145,
        "halfway gray expected, got {mid:?}"
    );
}

#[test]
fn lottie_stroke_width_track_pixel_acceptance() {
    // Red outline (no fill) whose width animates 2 -> 40 over 1 s.
    // Square perimeter at x=100; at t=0 only a 1px half-band is
    // painted, at t=1 the band reaches 20px inside.
    let json = r##"{
      "fr": 30, "ip": 0, "op": 30, "w": 400, "h": 300,
      "layers": [
        {"ind": 2, "ty": 4, "nm": "Outline", "ks": {"p": {"a": 0, "k": [100, 100]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[200,0],[200,200],[0,200]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "st", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]},
            "w": {"a": 1, "k": [{"t": 0, "s": [2]}, {"t": 30, "s": [40]}]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]},
        {"ind": 1, "ty": 4, "nm": "Field", "ks": {"p": {"a": 0, "k": [0, 0]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[400,0],[400,300],[0,300]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "fl", "c": {"a": 0, "k": [1, 1, 1, 1]}, "o": {"a": 0, "k": [100]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]}
      ]}"##;
    let (w, px0) = render_at(json, 400, 300, 0.0);
    assert_eq!(
        px_at(&px0, w, 110, 200),
        [255, 255, 255, 255],
        "10px inside edge: unpainted at width 2"
    );
    let (w, px1) = render_at(json, 400, 300, 1.0);
    assert_eq!(
        px_at(&px1, w, 110, 200),
        [255, 0, 0, 255],
        "10px inside edge: painted at width 40"
    );
    assert_eq!(
        px_at(&px1, w, 200, 200),
        [255, 255, 255, 255],
        "center stays unfilled"
    );
}

#[test]
fn lottie_parenting_pixel_acceptance() {
    // Child layer parented to a moving layer: the child's pixels
    // follow the parent's animated position.
    let json = r##"{
      "fr": 30, "ip": 0, "op": 30, "w": 600, "h": 300,
      "layers": [
        {"ind": 3, "ty": 4, "nm": "Child", "parent": 2, "ks": {"p": {"a": 0, "k": [100, 150]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[100,0],[100,100],[0,100]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]},
        {"ind": 2, "ty": 4, "nm": "Mover", "ks": {"p": {"a": 1, "k": [{"t": 0, "s": [0, 0]}, {"t": 30, "s": [300, 0]}]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[10,0],[10,10],[0,10]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "fl", "c": {"a": 0, "k": [0, 0, 1, 1]}, "o": {"a": 0, "k": [100]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]},
        {"ind": 1, "ty": 4, "nm": "Field", "ks": {"p": {"a": 0, "k": [0, 0]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[600,0],[600,300],[0,300]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "fl", "c": {"a": 0, "k": [1, 1, 1, 1]}, "o": {"a": 0, "k": [100]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]}
      ]}"##;
    let (w, px0) = render_at(json, 600, 300, 0.0);
    assert_eq!(
        px_at(&px0, w, 150, 200),
        [255, 0, 0, 255],
        "child at start position"
    );
    let (w, px1) = render_at(json, 600, 300, 1.0);
    assert_eq!(
        px_at(&px1, w, 450, 200),
        [255, 0, 0, 255],
        "child followed parent +300"
    );
    assert_eq!(
        px_at(&px1, w, 150, 200),
        [255, 255, 255, 255],
        "child left the start position"
    );
}

#[test]
fn lottie_trim_path_pixel_acceptance() {
    // Stroked square outline drawing on via trim end 0% -> 100%.
    // At t=0.5 the top and right edges are painted, bottom is not.
    let json = r##"{
      "fr": 30, "ip": 0, "op": 30, "w": 400, "h": 300,
      "layers": [
        {"ind": 2, "ty": 4, "nm": "Draw", "ks": {"p": {"a": 0, "k": [0, 0]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[50,50],[250,50],[250,250],[50,250]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "st", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}, "w": {"a": 0, "k": [6]}},
           {"ty": "tm", "s": {"a": 0, "k": [0]}, "e": {"a": 1, "k": [{"t": 0, "s": [0]}, {"t": 30, "s": [100]}]}, "o": {"a": 0, "k": [0]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]},
        {"ind": 1, "ty": 4, "nm": "Field", "ks": {"p": {"a": 0, "k": [0, 0]}},
         "shapes": [{"ty": "gr", "it": [
           {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[400,0],[400,300],[0,300]], "i": [[0,0],[0,0],[0,0],[0,0]], "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
           {"ty": "fl", "c": {"a": 0, "k": [1, 1, 1, 1]}, "o": {"a": 0, "k": [100]}},
           {"ty": "tr", "p": {"a": 0, "k": [0, 0]}}]}]}
      ]}"##;
    let (w, px) = render_at(json, 400, 300, 0.5);
    assert_eq!(
        px_at(&px, w, 150, 50),
        [255, 0, 0, 255],
        "top edge already drawn"
    );
    assert_eq!(
        px_at(&px, w, 250, 150),
        [255, 0, 0, 255],
        "right edge already drawn"
    );
    assert_eq!(
        px_at(&px, w, 150, 250),
        [255, 255, 255, 255],
        "bottom edge not yet drawn"
    );
}

#[test]
fn subtractive_mask_pixel_acceptance() {
    // F-260 (eval D-43): red square [0,100]x[0,100] with a
    // subtractive mask over its right half; the left half paints,
    // the right half is cut out (transparent over the clear).
    let json = r##"{
      "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
      "layers": [{
        "ind": 1, "ty": 4, "nm": "Sq",
        "ks": {
          "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
          "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]},
          "o": {"a": 0, "k": [100]}
        },
        "masksProperties": [{
          "inv": false, "mode": "s",
          "pt": {"a": 0, "k": {"v": [[50,0],[100,0],[100,100],[50,100]],
                               "i": [[0,0],[0,0],[0,0],[0,0]],
                               "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}},
          "o": {"a": 0, "k": [100]}, "f": {"a": 0, "k": [0, 0]}
        }],
        "shapes": [
          {"ty": "gr", "it": [
            {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[100,0],[100,100],[0,100]],
                                              "i": [[0,0],[0,0],[0,0],[0,0]],
                                              "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
            {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
            {"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
             "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]}, "o": {"a": 0, "k": [100]}}
          ]}
        ]
      }]
    }"##;
    let (w, px) = render_at(json, 200, 200, 0.0);
    assert_eq!(px_at(&px, w, 25, 50), [255, 0, 0, 255], "kept left half");
    assert_eq!(px_at(&px, w, 75, 50), [0, 0, 0, 0], "subtracted right half");
    assert_eq!(px_at(&px, w, 150, 50), [0, 0, 0, 0], "outside square");
}

#[test]
fn animated_additive_mask_pixel_acceptance() {
    // F-262 (eval D-43): red square [0,100]x[0,100] masked by an
    // additive mask morphing from the left half to the right half;
    // at t=0 only the left half paints, at t=1 only the right.
    let mask_k = r#"[{"t":0,"s":[{"v":[[0,0],[50,0],[50,100],[0,100]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}]},{"t":30,"s":[{"v":[[50,0],[100,0],[100,100],[50,100]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}]}]"#;
    let json = format!(
        r##"{{
      "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
      "layers": [{{
        "ind": 1, "ty": 4, "nm": "Sq",
        "ks": {{
          "p": {{"a": 0, "k": [0, 0]}}, "a": {{"a": 0, "k": [0, 0]}},
          "s": {{"a": 0, "k": [100, 100]}}, "r": {{"a": 0, "k": [0]}},
          "o": {{"a": 0, "k": [100]}}
        }},
        "masksProperties": [{{
          "inv": false, "mode": "a",
          "pt": {{"a": 1, "k": {mask_k}}},
          "o": {{"a": 0, "k": [100]}}, "f": {{"a": 0, "k": [0, 0]}}
        }}],
        "shapes": [
          {{"ty": "gr", "it": [
            {{"ty": "sh", "ks": {{"a": 0, "k": {{"v": [[0,0],[100,0],[100,100],[0,100]],
                                              "i": [[0,0],[0,0],[0,0],[0,0]],
                                              "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}}}}},
            {{"ty": "fl", "c": {{"a": 0, "k": [1, 0, 0, 1]}}, "o": {{"a": 0, "k": [100]}}}},
            {{"ty": "tr", "p": {{"a": 0, "k": [0, 0]}}, "a": {{"a": 0, "k": [0, 0]}},
             "s": {{"a": 0, "k": [100, 100]}}, "r": {{"a": 0, "k": [0]}}, "o": {{"a": 0, "k": [100]}}}}
          ]}}
        ]
      }}]
    }}"##
    );
    let (w, px) = render_at(&json, 200, 200, 0.0);
    assert_eq!(
        px_at(&px, w, 25, 50),
        [255, 0, 0, 255],
        "t=0: left half masked in"
    );
    assert_eq!(
        px_at(&px, w, 75, 50),
        [0, 0, 0, 0],
        "t=0: right half masked out"
    );
    let (w, px) = render_at(&json, 200, 200, 1.0);
    assert_eq!(
        px_at(&px, w, 25, 50),
        [0, 0, 0, 0],
        "t=1: left half masked out"
    );
    assert_eq!(
        px_at(&px, w, 75, 50),
        [255, 0, 0, 255],
        "t=1: right half masked in"
    );
}

#[test]
fn animated_subtractive_mask_pixel_acceptance() {
    // F-263 (eval D-43): animated subtractive mask morphing
    // left-half -> right-half over the red square: the complement
    // paints the opposite half at each end.
    let mask_k = r#"[{"t":0,"s":[{"v":[[0,0],[50,0],[50,100],[0,100]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}]},{"t":30,"s":[{"v":[[50,0],[100,0],[100,100],[50,100]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}]}]"#;
    let json = format!(
        r##"{{
      "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
      "layers": [{{
        "ind": 1, "ty": 4, "nm": "Sq",
        "ks": {{
          "p": {{"a": 0, "k": [0, 0]}}, "a": {{"a": 0, "k": [0, 0]}},
          "s": {{"a": 0, "k": [100, 100]}}, "r": {{"a": 0, "k": [0]}},
          "o": {{"a": 0, "k": [100]}}
        }},
        "masksProperties": [{{
          "inv": false, "mode": "s",
          "pt": {{"a": 1, "k": {mask_k}}},
          "o": {{"a": 0, "k": [100]}}, "f": {{"a": 0, "k": [0, 0]}}
        }}],
        "shapes": [
          {{"ty": "gr", "it": [
            {{"ty": "sh", "ks": {{"a": 0, "k": {{"v": [[0,0],[100,0],[100,100],[0,100]],
                                              "i": [[0,0],[0,0],[0,0],[0,0]],
                                              "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}}}}},
            {{"ty": "fl", "c": {{"a": 0, "k": [1, 0, 0, 1]}}, "o": {{"a": 0, "k": [100]}}}},
            {{"ty": "tr", "p": {{"a": 0, "k": [0, 0]}}, "a": {{"a": 0, "k": [0, 0]}},
             "s": {{"a": 0, "k": [100, 100]}}, "r": {{"a": 0, "k": [0]}}, "o": {{"a": 0, "k": [100]}}}}
          ]}}
        ]
      }}]
    }}"##
    );
    let (w, px) = render_at(&json, 200, 200, 0.0);
    assert_eq!(
        px_at(&px, w, 25, 50),
        [0, 0, 0, 0],
        "t=0: left half subtracted"
    );
    assert_eq!(
        px_at(&px, w, 75, 50),
        [255, 0, 0, 255],
        "t=0: right half kept"
    );
    let (w, px) = render_at(&json, 200, 200, 1.0);
    assert_eq!(
        px_at(&px, w, 25, 50),
        [255, 0, 0, 255],
        "t=1: left half kept"
    );
    assert_eq!(
        px_at(&px, w, 75, 50),
        [0, 0, 0, 0],
        "t=1: right half subtracted"
    );
}

#[test]
fn gaussian_blur_effect_pixel_acceptance() {
    // F-266 (eval D-43): red square [100,200]x[100,200] with a
    // static Gaussian Blur effect (Blurriness 10) on the layer:
    // center stays opaque red, the edge bleeds alpha outside, and
    // far pixels stay clear.
    let json = serde_json::json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 300, "h": 300,
        "layers": [{
            "ind": 1, "ty": 4, "nm": "Sq",
            "ef": [{
                "ty": 29, "nm": "Gaussian Blur", "mn": "ADBE Gaussian Blur 2",
                "ix": 1, "en": 1,
                "ef": [
                    {"ty": 0, "nm": "Blurriness", "v": {"a": 0, "k": [10]}},
                    {"ty": 7, "nm": "Blur Dimensions", "v": {"a": 0, "k": 0}},
                    {"ty": 7, "nm": "Repeat Edge Pixels", "v": {"a": 0, "k": 0}},
                ]
            }],
            "ks": {
                "p": {"a": 0, "k": [100, 100]},
                "a": {"a": 0, "k": [0, 0]},
                "s": {"a": 0, "k": [100, 100]},
                "r": {"a": 0, "k": [0]},
                "o": {"a": 0, "k": [100]}
            },
            "shapes": [{
                "ty": "gr", "it": [
                    {"ty": "sh", "ks": {"a": 0, "k": {
                        "v": [[0,0],[100,0],[100,100],[0,100]],
                        "i": [[0,0],[0,0],[0,0],[0,0]],
                        "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
                    {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
                    {"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
                     "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]}, "o": {"a": 0, "k": [100]}}
                ]
            }]
        }]
    })
    .to_string();
    let (w, px) = render_at(&json, 300, 300, 0.0);
    assert_eq!(px_at(&px, w, 150, 150), [255, 0, 0, 255], "center opaque");
    let edge = px_at(&px, w, 97, 150);
    assert!(
        edge[3] > 20 && edge[3] < 240,
        "edge bleeds partial alpha, got {edge:?}"
    );
    assert_eq!(px_at(&px, w, 50, 150), [0, 0, 0, 0], "far pixel clear");
}

#[test]
fn intersect_mask_pixel_acceptance() {
    // F-275 (eval D-43): red square [0,100]x[0,100] with an additive
    // full mask followed by an intersect mask over the right half:
    // only the right half paints.
    let sq = |x0: u32, x1: u32| {
        serde_json::json!({
            "v": [[x0, 0], [x1, 0], [x1, 100], [x0, 100]],
            "i": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "o": [[0, 0], [0, 0], [0, 0], [0, 0]],
            "c": true
        })
    };
    let mask = |mode: &str, k: serde_json::Value| {
        serde_json::json!({
            "inv": false, "mode": mode,
            "pt": {"a": 0, "k": k},
            "o": {"a": 0, "k": [100]},
            "f": {"a": 0, "k": [0, 0]}
        })
    };
    let json = serde_json::json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
        "layers": [{
            "ind": 1, "ty": 4, "nm": "Sq",
            "ks": {
                "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
                "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]},
                "o": {"a": 0, "k": [100]}
            },
            "masksProperties": [mask("a", sq(0, 100)), mask("i", sq(50, 100))],
            "shapes": [{
                "ty": "gr", "it": [
                    {"ty": "sh", "ks": {"a": 0, "k": sq(0, 100)}},
                    {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
                    {"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
                     "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]}, "o": {"a": 0, "k": [100]}}
                ]
            }]
        }]
    })
    .to_string();
    let (w, px) = render_at(&json, 200, 200, 0.0);
    assert_eq!(
        px_at(&px, w, 25, 50),
        [0, 0, 0, 0],
        "left half intersected away"
    );
    assert_eq!(px_at(&px, w, 75, 50), [255, 0, 0, 255], "right half kept");
}

#[test]
fn lone_difference_mask_pixel_acceptance() {
    // F-276 (eval D-43): a lone difference mask over the right half
    // of the red square paints only that half (empty XOR mask).
    let json = serde_json::json!({
        "v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": 200, "h": 200,
        "layers": [{
            "ind": 1, "ty": 4, "nm": "Sq",
            "ks": {
                "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
                "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]},
                "o": {"a": 0, "k": [100]}
            },
            "masksProperties": [{
                "inv": false, "mode": "d",
                "pt": {"a": 0, "k": {"v": [[50,0],[100,0],[100,100],[50,100]],
                                     "i": [[0,0],[0,0],[0,0],[0,0]],
                                     "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}},
                "o": {"a": 0, "k": [100]}, "f": {"a": 0, "k": [0, 0]}
            }],
            "shapes": [{
                "ty": "gr", "it": [
                    {"ty": "sh", "ks": {"a": 0, "k": {"v": [[0,0],[100,0],[100,100],[0,100]],
                                                      "i": [[0,0],[0,0],[0,0],[0,0]],
                                                      "o": [[0,0],[0,0],[0,0],[0,0]], "c": true}}},
                    {"ty": "fl", "c": {"a": 0, "k": [1, 0, 0, 1]}, "o": {"a": 0, "k": [100]}},
                    {"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]},
                     "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": [0]}, "o": {"a": 0, "k": [100]}}
                ]
            }]
        }]
    })
    .to_string();
    let (w, px) = render_at(&json, 200, 200, 0.0);
    assert_eq!(
        px_at(&px, w, 25, 50),
        [0, 0, 0, 0],
        "left half outside difference"
    );
    assert_eq!(px_at(&px, w, 75, 50), [255, 0, 0, 255], "right half kept");
}
