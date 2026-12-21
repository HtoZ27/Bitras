//! P6: render-pipeline measurement harness (gates all future perf opts).
//! Baseline only -- no optimization claims without numbers from here.
use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::render_graph::{build, Batcher, Optimizer};
use bitras_core::scene::{Fill, Material, Node, NodeKind, RectNode, SvgNode};
use bitras_core::svg::SvgDocument;
use criterion::{criterion_group, criterion_main, Criterion};

fn sample_scene(nodes: usize) -> bitras_core::scene::Scene {
    let mut scene = bitras_core::scene::Scene::new();
    for i in 0..nodes {
        let x = (i % 20) as f32 * 48.0;
        let y = (i / 20) as f32 * 28.0;
        scene.nodes.push(Node {
            transform: None,
            opacity: 1.0,
            clip: None,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Rect(RectNode {
                rect: Rect::new(x, y, 44.0, 24.0),
                border_radius: [4.0; 4],
                border_width: 1.0,
                border_color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                material: Material::Solid,
                fill: Fill::Color(Color::rgba(0.2, 0.4, 0.8, 1.0)),
                shadow: None,
            }),
        });
    }
    scene
}

fn bench_pipeline(c: &mut Criterion) {
    let scene = sample_scene(200);
    c.bench_function("optimize_200_nodes", |b| {
        b.iter_batched(
            Optimizer::new,
            |mut opt| opt.optimize(&scene),
            criterion::BatchSize::SmallInput,
        )
    });
    c.bench_function("build_200_nodes", |b| b.iter(|| build(&scene)));
    c.bench_function("batch_optimized_200", |b| {
        b.iter_batched(
            || {
                let mut opt = Optimizer::new();
                let optimized = opt.optimize(&scene);
                (Batcher::new(), optimized)
            },
            |(mut batcher, optimized)| batcher.batch(&optimized),
            criterion::BatchSize::SmallInput,
        )
    });
}

const SVG_SOURCE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><g opacity="0.9"><rect x="4" y="4" width="56" height="56" fill="red"/><circle cx="32" cy="32" r="20" fill="blue"/><path d="M 8 8 L 56 8 L 56 56 L 8 56 Z" fill="green"/></g></svg>"#;

fn bench_svg(c: &mut Criterion) {
    c.bench_function("parse_svg_document", |b| {
        b.iter(|| SvgDocument::parse(SVG_SOURCE).expect("bench svg parses"))
    });
    let document = SvgDocument::parse(SVG_SOURCE).expect("bench svg parses");
    let mut scene = bitras_core::scene::Scene::new();
    scene.nodes.push(Node {
        transform: None,
        opacity: 1.0,
        clip: None,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Svg(SvgNode {
            rect: Rect::new(0.0, 0.0, 64.0, 64.0),
            document: std::sync::Arc::new(document),
            color: None,
            rotation: 0.0,
        }),
    });
    c.bench_function("build_scene_with_svg", |b| b.iter(|| build(&scene)));

    #[cfg(feature = "svg-gradient")]
    {
        let gradient_src = r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect x="4" y="4" width="56" height="56" fill="url(#g)"/></svg>"#;
        c.bench_function("parse_svg_gradient_document", |b| {
            b.iter(|| SvgDocument::parse(gradient_src).expect("bench svg parses"))
        });
    }
}

fn bench_flatten(c: &mut Criterion) {
    // F-146 (#71): cubic/quadratic/conic-heavy path; compare with
    // and without the `simd` feature on the same machine.
    use bitras_core::geometry::{Path2D, PathCommand};
    let mut path = Path2D::new();
    path.commands.push(PathCommand::MoveTo(0.0, 0.0));
    for i in 0..500 {
        let x = (i % 50) as f32 * 10.0;
        let y = (i / 50) as f32 * 10.0;
        path.commands.push(PathCommand::CubicTo(
            x + 3.0,
            y + 8.0,
            x + 9.0,
            y - 4.0,
            x + 12.0,
            y + 2.0,
        ));
        path.commands
            .push(PathCommand::QuadTo(x + 6.0, y + 6.0, x + 12.0, y));
        path.commands.push(PathCommand::ConicTo(
            x + 4.0,
            y + 4.0,
            x + 8.0,
            y + 8.0,
            0.7,
        ));
    }
    c.bench_function("flatten_curves_1500", |b| {
        b.iter(|| bitras_core::tessellate::flatten_subpaths(&path))
    });
}

criterion_group!(benches, bench_pipeline, bench_svg, bench_flatten);
criterion_main!(benches);
