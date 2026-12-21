//! WP-21: cross-backend parity harness.
//!
//! Renders one reference scene through every compiled-in engine
//! (software, vello-cpu, OpenGL, Vulkan, WebGPU) and compares each
//! result against the software reference (or the first available leg)
//! plus absolute probe pixels that encode the invariants directly:
//!
//! * shadow painted at exactly one offset (WP-01 double-offset guard),
//! * miter join + square caps under a non-uniform transform (WP-04),
//! * `DrawSvg` clipped to its destination rect (WP-04 root clip),
//!   including a rotated instance,
//! * Arabic + Latin text ink presence,
//! * `resize()` growth painting in the new area (WP-05a),
//! * damage repaint matching a full redraw of the same commands.
//!
//! GPU legs skip loudly when no device/context is available, matching
//! the per-backend test convention (`BITRAS_STRICT_GPU_TESTS` makes a
//! skip fatal). Run the full five-engine sweep with:
//!
//! ```text
//! cargo test -p bitras-iced --test parity \
//!   --features vello-cpu,opengl,vulkan,webgpu,svg-color-rotation
//! ```

use bitras_core::backend::BackendSurface;
use bitras_core::color::Color;
use bitras_core::command::RenderCommand;
use bitras_core::geometry::{Path2D, Rect, StrokeCap, StrokeJoin};

const WHITE: Color = Color::rgba(1.0, 1.0, 1.0, 1.0);

#[cfg(any(feature = "opengl", feature = "vulkan", feature = "webgpu"))]
fn strict_gpu() -> bool {
    std::env::var_os("BITRAS_STRICT_GPU_TESTS").is_some()
}

/// Serialize parity tests within this process: several legs create
/// real GL/Vulkan/WebGPU contexts, and concurrent EGL contexts on
/// sibling test threads contend (the same reason the OpenGL crate's
/// own tests serialize on `EGL_TEST_LOCK`).
static PARITY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn parity_guard() -> std::sync::MutexGuard<'static, ()> {
    PARITY_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(any(feature = "opengl", feature = "vulkan", feature = "webgpu"))]
fn skip_leg(what: &str, why: &str) {
    eprintln!("SKIP parity {what}: {why}");
    if strict_gpu() {
        panic!("BITRAS_STRICT_GPU_TESTS: parity leg {what} did not run ({why})");
    }
}

/// One constructed backend plus, for OpenGL, the EGL host that must
/// outlive it and be made current before use.
struct Leg {
    name: &'static str,
    surface: Box<dyn BackendSurface>,
    #[cfg(feature = "opengl")]
    gl_host: Option<bitras_iced::EglGlHost>,
    size: (u32, u32),
}

impl Leg {
    fn prime(&mut self) {
        #[cfg(feature = "opengl")]
        if let Some(host) = self.gl_host.as_ref() {
            host.reassert_current();
        }
    }

    fn render(&mut self, cmds: &[RenderCommand]) -> Vec<u8> {
        self.prime();
        self.surface.begin_frame();
        self.surface.execute(cmds);
        self.surface.end_frame();
        self.surface.pixels().2
    }

    fn resize(&mut self, w: u32, h: u32) {
        self.surface.resize(w, h);
        self.size = (w, h);
    }
}

fn collect_legs(w: u32, h: u32) -> Vec<Leg> {
    let mut legs = Vec::new();
    #[cfg(feature = "software")]
    if let Some(backend) = bitras_software::SoftwareBackend::new(w, h) {
        legs.push(Leg {
            name: "software",
            surface: Box::new(backend),
            #[cfg(feature = "opengl")]
            gl_host: None,
            size: (w, h),
        });
    }
    #[cfg(feature = "vello-cpu")]
    if let Some(backend) = bitras_vello_cpu::VelloCpuBackend::new(w, h) {
        legs.push(Leg {
            name: "vello-cpu",
            surface: Box::new(backend),
            #[cfg(feature = "opengl")]
            gl_host: None,
            size: (w, h),
        });
    }
    #[cfg(feature = "opengl")]
    match bitras_iced::create_gl_backend(w, h, None, None, false) {
        Ok((surface, host)) => legs.push(Leg {
            name: "opengl",
            surface,
            gl_host: Some(host),
            size: (w, h),
        }),
        Err(e) => skip_leg("opengl", &e),
    }
    #[cfg(feature = "vulkan")]
    {
        let mut backend = bitras_vulkan::VulkanBackend::new(w, h);
        match backend.init() {
            Ok(()) => legs.push(Leg {
                name: "vulkan",
                surface: Box::new(backend),
                #[cfg(feature = "opengl")]
                gl_host: None,
                size: (w, h),
            }),
            Err(e) => skip_leg("vulkan", &format!("init failed: {e}")),
        }
    }
    #[cfg(feature = "webgpu")]
    {
        let mut backend = bitras_webgpu::WebGpuBackend::new(w, h);
        match pollster::block_on(backend.init()) {
            Ok(()) => legs.push(Leg {
                name: "webgpu",
                surface: Box::new(backend),
                #[cfg(feature = "opengl")]
                gl_host: None,
                size: (w, h),
            }),
            Err(e) => skip_leg("webgpu", &format!("init failed: {e}")),
        }
    }
    legs
}

fn px(buf: &[u8], w: u32, x: usize, y: usize) -> [u8; 4] {
    let i = (y * w as usize + x) * 4;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

/// Render `cmds` on every available leg; each entry is
/// `(engine, width, height, rgba)`.
fn render_all(w: u32, h: u32, cmds: &[RenderCommand]) -> Vec<(&'static str, u32, u32, Vec<u8>)> {
    collect_legs(w, h)
        .into_iter()
        .map(|mut leg| {
            let name = leg.name;
            let buf = leg.render(cmds);
            (name, w, h, buf)
        })
        .collect()
}

/// Assert `got` approximates the reference `want` channel-wise.
/// Prints measured stats so tolerance adjustments stay evidence-based.
fn assert_close(
    scene: &str,
    engine: &str,
    got: &[u8],
    want: &[u8],
    width: u32,
    max_delta: i32,
    mean_delta: f64,
) {
    assert_eq!(got.len(), want.len(), "{scene}/{engine}: buffer size");
    let mut max = 0i32;
    let mut sum = 0u64;
    // Locating the worst disagreement keeps tolerance debates
    // evidence-based (miter spike vs. whole-region shift, ...).
    let (mut dx0, mut dy0) = (i32::MAX, i32::MAX);
    let (mut dx1, mut dy1) = (0i32, 0i32);
    let mut bad_px = 0usize;
    let width = width.max(1) as usize;
    for (i, (g, w)) in got.iter().zip(want.iter()).enumerate() {
        let d = (*g as i32 - *w as i32).abs();
        max = max.max(d);
        sum += d as u64;
        if d > 128 && i % 4 == 0 {
            bad_px += 1;
            let (x, y) = ((i / 4 % width) as i32, (i / 4 / width) as i32);
            dx0 = dx0.min(x);
            dy0 = dy0.min(y);
            dx1 = dx1.max(x);
            dy1 = dy1.max(y);
        }
    }
    let mean = sum as f64 / got.len().max(1) as f64;
    eprintln!(
        "parity {scene}/{engine}: max_delta={max} mean_delta={mean:.3} bad_px={bad_px} bad_bbox=({dx0},{dy0})-({dx1},{dy1})"
    );
    assert!(
        max <= max_delta,
        "{scene}/{engine}: max channel delta {max} exceeds {max_delta}"
    );
    assert!(
        mean <= mean_delta,
        "{scene}/{engine}: mean channel delta {mean:.3} exceeds {mean_delta}"
    );
}

/// Percentile variant for text: rasterizer hinting legitimately
/// flips isolated edge pixels between engines, so the contract is
/// "almost every channel close, mean close" rather than a hard max.
#[allow(clippy::too_many_arguments)]
fn assert_close_pct(
    scene: &str,
    engine: &str,
    got: &[u8],
    want: &[u8],
    channel_delta: i32,
    bad_fraction: f64,
    mean_delta: f64,
) {
    assert_eq!(got.len(), want.len(), "{scene}/{engine}: buffer size");
    let mut bad = 0usize;
    let mut sum = 0u64;
    for (g, w) in got.iter().zip(want.iter()) {
        let d = (*g as i32 - *w as i32).abs();
        if d > channel_delta {
            bad += 1;
        }
        sum += d as u64;
    }
    let frac = bad as f64 / got.len().max(1) as f64;
    let mean = sum as f64 / got.len().max(1) as f64;
    eprintln!("parity {scene}/{engine}: bad_frac={frac:.5} mean_delta={mean:.3}");
    assert!(
        frac <= bad_fraction,
        "{scene}/{engine}: {frac:.5} of channels exceed {channel_delta} (allowed {bad_fraction})"
    );
    assert!(
        mean <= mean_delta,
        "{scene}/{engine}: mean channel delta {mean:.3} exceeds {mean_delta}"
    );
}

fn reference_index(results: &[(&'static str, u32, u32, Vec<u8>)]) -> usize {
    results
        .iter()
        .position(|(name, ..)| *name == "software")
        .unwrap_or(0)
}

fn rect_node(rect: Rect, fill: Color) -> bitras_core::scene::Node {
    bitras_core::scene::Node::rect(bitras_core::scene::RectNode {
        rect,
        border_radius: [0.0; 4],
        border_width: 0.0,
        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
        material: bitras_core::scene::Material::Solid,
        fill: bitras_core::scene::Fill::Color(fill),
        shadow: None,
    })
}

#[test]
fn parity_shadow_offset_once() {
    let _guard = parity_guard();
    use bitras_core::scene::{MaskStyle, Shadow};
    // Scene-built on purpose: the batcher applies `shadow.offset`
    // to the rect, so a second application in any backend (WP-01)
    // shows up as ink in the double-offset band.
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(rect_node(Rect::new(0.0, 0.0, 160.0, 120.0), WHITE));
    let mut fg = match rect_node(
        Rect::new(28.0, 30.0, 52.0, 38.0),
        Color::rgba(0.9, 0.08, 0.08, 1.0),
    ) {
        bitras_core::scene::Node {
            kind: bitras_core::scene::NodeKind::Rect(ref mut r),
            ..
        } => {
            r.shadow = Some(Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.55),
                offset: (14.0, 10.0),
                blur_radius: 3.0,
                style: MaskStyle::Normal,
            });
            bitras_core::scene::Node::rect(r.clone())
        }
        _ => unreachable!(),
    };
    let _ = &mut fg;
    scene.add(fg);
    let cmds = bitras_core::render_graph::build(&scene);

    let results = render_all(160, 120, &cmds);
    assert!(!results.is_empty(), "at least one backend leg must run");
    let reference = reference_index(&results);
    for (i, (name, w, _, buf)) in results.iter().enumerate() {
        let inside = px(buf, *w, 54, 49);
        assert!(
            inside[0] > 180 && inside[1] < 90 && inside[2] < 90,
            "shadow/{name}: fill center must be red, got {inside:?}"
        );
        // Inside the once-shifted shadow rect (42..94, 40..78),
        // outside the fill (x > 80): mid gray.
        let band = px(buf, *w, 88, 58);
        assert!(
            band[0] < 200 && band[0] > 40 && (band[0] as i32 - band[1] as i32).abs() < 25,
            "shadow/{name}: shadow band must be gray, got {band:?}"
        );
        // Inside a twice-shifted rect (56..108) but outside the true
        // shadow: must stay white. This is the WP-01 regression probe.
        let dbl = px(buf, *w, 104, 58);
        assert!(
            dbl[0] > 205 && dbl[1] > 205 && dbl[2] > 205,
            "shadow/{name}: double-offset band must stay white, got {dbl:?}"
        );
        if i != reference {
            assert_close("shadow", name, buf, &results[reference].3, *w, 48, 12.0);
        }
    }
}

#[test]
fn parity_stroke_miter_nonuniform() {
    let _guard = parity_guard();
    let mut path = Path2D::new();
    path.move_to(0.0, 0.0);
    path.line_to(58.0, 42.0);
    path.line_to(4.0, 54.0);
    let cmds = vec![
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 160.0, 120.0), WHITE),
        // Column-major scale(1.5, 0.75) + translate(10, 20).
        RenderCommand::push_transform([
            1.5, 0.0, 0.0, 0.0, //
            0.0, 0.75, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            10.0, 20.0, 0.0, 1.0,
        ]),
        RenderCommand::stroke_path_styled(
            path,
            bitras_core::scene::PathStroke {
                gradient: None,
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                width: 7.0,
                cap_start: StrokeCap::Square,
                cap_end: StrokeCap::Square,
                join: StrokeJoin::Miter,
                miter_limit: 10.0,
                dash: None,
                non_scaling_stroke: false,
            },
        ),
        RenderCommand::pop_transform(),
    ];
    let results = render_all(160, 120, &cmds);
    assert!(!results.is_empty(), "at least one backend leg must run");
    let reference = reference_index(&results);
    for (i, (name, w, _, buf)) in results.iter().enumerate() {
        // Device-space miter vertex: (10 + 58*1.5, 20 + 42*0.75).
        let tip = px(buf, *w, 97, 52);
        assert!(
            tip[0] < 130,
            "stroke/{name}: miter vertex must be inked, got {tip:?}"
        );
        if i != reference {
            // Edge-AA rasterizer differences at the stroke
            // outline are legitimate (measured GL vs software:
            // max 128 at isolated edge pixels, mean 0.915);
            // bound their fraction and the mean instead of max.
            assert_close_pct("stroke", name, buf, &results[reference].3, 64, 0.02, 16.0);
        }
    }
}

#[test]
fn parity_svg_viewport_clip_and_rotation() {
    let _guard = parity_guard();
    let doc = bitras_core::svg::SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><rect x="2" y="2" width="10" height="10" fill="#0000ff"/><rect x="25" y="12" width="70" height="16" fill="#ff0000"/></svg>"##,
    )
    .expect("reference svg parses");
    let doc = std::sync::Arc::new(doc);
    let cmds = vec![
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 200.0, 120.0), WHITE),
        RenderCommand::draw_svg(Rect::new(16.0, 16.0, 40.0, 40.0), doc.clone(), 0.0),
        RenderCommand::draw_svg(Rect::new(96.0, 16.0, 40.0, 40.0), doc, 0.5),
    ];
    let results = render_all(200, 120, &cmds);
    assert!(!results.is_empty(), "at least one backend leg must run");
    let reference = reference_index(&results);
    for (i, (name, w, _, buf)) in results.iter().enumerate() {
        let blue = px(buf, *w, 23, 23);
        assert!(
            blue[2] > 150 && blue[0] < 120,
            "svg/{name}: in-rect blue box must paint, got {blue:?}"
        );
        let red_in = px(buf, *w, 48, 32);
        assert!(
            red_in[0] > 170 && red_in[1] < 120,
            "svg/{name}: in-rect red strip must paint, got {red_in:?}"
        );
        // The red element overflows the 40-wide viewBox to local
        // x=95 (device x=70). The destination rect ends at x=56:
        // root clip must keep the overflow strip off the surface.
        let red_out = px(buf, *w, 70, 32);
        assert!(
            red_out[0] > 205 && red_out[1] > 205,
            "svg/{name}: overflow past the destination rect must be clipped, got {red_out:?}"
        );
        // Rotated instance: local overflow point (75, 20) lands at
        // device ~(164, 62), outside the rotated rect's bbox.
        let rot_out = px(buf, *w, 164, 62);
        assert!(
            rot_out[0] > 205 && rot_out[1] > 205,
            "svg/{name}: rotated overflow must be clipped, got {rot_out:?}"
        );
        if i != reference {
            // The rotated clip edge itself AA-differs by engine
            // (measured GL vs software: a single boundary pixel
            // at delta 159, mean 0.126); bound fraction + mean.
            assert_close_pct("svg", name, buf, &results[reference].3, 64, 0.001, 16.0);
        }
    }
}

#[test]
fn parity_text_arabic_latin() {
    let _guard = parity_guard();
    use bitras_core::scene::{
        EllipsizeMode, TextAlign, TextDirection, TextNode, TextWrap, VerticalAlign,
    };
    let mut scene = bitras_core::scene::Scene::new();
    scene.add(rect_node(Rect::new(0.0, 0.0, 200.0, 120.0), WHITE));
    scene.add(bitras_core::scene::Node::text(TextNode {
        rect: Rect::new(8.0, 30.0, 184.0, 50.0),
        text: "مرحبا Abg".into(),
        font: Default::default(),
        font_size: 30.0,
        color: Color::rgba(0.0, 0.0, 0.0, 1.0),
        horizontal_align: TextAlign::Left,
        vertical_align: VerticalAlign::Top,
        direction: TextDirection::Auto,
        line_height: None,
        wrapping: TextWrap::None,
        letter_spacing: 0.0,
        ellipsize: EllipsizeMode::Off,
        embolden: false,
        gradient_fill: None,
        sdf: false,
        hinting: Default::default(),
        pattern_fill: Default::default(),
        shadow: None,
        outline: None,
        spans: Vec::new(),
    }));
    let cmds = bitras_core::render_graph::build(&scene);
    let results = render_all(200, 120, &cmds);
    assert!(!results.is_empty(), "at least one backend leg must run");
    let reference = reference_index(&results);
    for (i, (name, _, _, buf)) in results.iter().enumerate() {
        let ink = buf
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] < 100 && p[3] > 200)
            .count();
        assert!(
            ink > 80,
            "text/{name}: Arabic/Latin run must ink >80 px, got {ink}"
        );
        if i != reference {
            // Measured on this workspace (vello-cpu vs software):
            // bad_frac=0.0175, mean=3.03 -- the Arabic shaping
            // stacks (textlayout vs direct cosmic Buffer) place
            // glyphs slightly differently; ink presence above plus
            // these bounds are the text-axis contract.
            assert_close_pct("text", name, buf, &results[reference].3, 64, 0.03, 18.0);
        }
    }
}

#[test]
fn parity_resize_paints_in_new_area() {
    let _guard = parity_guard();
    let dot = vec![
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 80.0, 60.0), WHITE),
        RenderCommand::fill_rect(
            Rect::new(60.0, 40.0, 10.0, 10.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
    ];
    let grown = vec![
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 160.0, 120.0), WHITE),
        RenderCommand::fill_rect(
            Rect::new(140.0, 100.0, 12.0, 12.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
    ];
    let mut legs = collect_legs(80, 60);
    assert!(!legs.is_empty(), "at least one backend leg must run");
    for leg in legs.iter_mut() {
        let name = leg.name;
        let _ = leg.render(&dot);
        leg.resize(160, 120);
        let buf = leg.render(&grown);
        let corner = px(&buf, 160, 146, 106);
        assert!(
            corner[2] > 150 && corner[0] < 120,
            "resize/{name}: paint in the grown area must land, got {corner:?}"
        );
    }
}

#[test]
fn parity_damage_matches_full_redraw() {
    let _guard = parity_guard();
    let frame1 = vec![
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 160.0, 120.0), WHITE),
        RenderCommand::fill_rect(
            Rect::new(20.0, 20.0, 34.0, 24.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        ),
    ];
    let frame2 = vec![
        RenderCommand::fill_rect(Rect::new(0.0, 0.0, 160.0, 120.0), WHITE),
        RenderCommand::fill_rect(
            Rect::new(20.0, 20.0, 34.0, 24.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        ),
    ];
    let damage = [Rect::new(14.0, 14.0, 46.0, 36.0)];
    for mut leg in collect_legs(160, 120) {
        let name = leg.name;
        // Full redraw reference on a fresh leg of the same engine is
        // the renderer's own pixels() after a plain frame; the
        // damage leg replays frame1 then a damage frame of frame2.
        // The reference goes through `begin_frame_opaque` (WP-22) so
        // the skip-clear path is parity-checked on every engine.
        leg.prime();
        leg.surface.begin_frame_opaque();
        leg.surface.execute(&frame2);
        leg.surface.end_frame();
        let full = leg.surface.pixels().2;
        let _ = leg.render(&frame1);
        leg.prime();
        leg.surface.begin_frame_damage(&damage);
        leg.surface.execute(&frame2);
        leg.surface.end_frame();
        let damaged = leg.surface.pixels().2;
        let center = px(&damaged, 160, 30, 30);
        assert!(
            center[2] > 150 && center[0] < 120,
            "damage/{name}: damaged region must repaint blue, got {center:?}"
        );
        assert_close("damage", name, &damaged, &full, 160, 32, 4.0);
    }
}
