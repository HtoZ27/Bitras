<div align="center">
  <img src="docs/assets/bitras-social.jpg" alt="Bitras logo" width="800">

  # Bitras

  **A backend-agnostic 2D render engine for Rust -- deterministic CPU pixels, real GPU compositors, and a first-class iced 0.15-dev renderer.**

  <a href="https://github.com/HtoZ27/Bitras/actions/workflows/ci.yml"><img src="https://github.com/HtoZ27/Bitras/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--only-blue.svg" alt="License: GPL-3.0-only"></a>
  <a href="docs/iced-0.15-guide.md"><img src="https://img.shields.io/badge/rust-1.93%2B-orange.svg" alt="Rust 1.93+"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20%28X11%2FWayland%29-lightgrey.svg" alt="Platform: Linux (X11/Wayland)">
  <a href="docs/README.md"><img src="https://img.shields.io/badge/docs-map-blueviolet.svg" alt="Documentation map"></a>

  [Quick start](#quick-start) &middot; [Showcase](#showcase) &middot; [Concepts](#concepts) &middot; [Architecture](#architecture) &middot; [Tools](#tools) &middot; [Roadmap](#roadmap) &middot; [Documentation](#documentation) &middot; [Security](#security) &middot; [License](#license)
</div>

<p align="center">
  <a href="docs/assets/examples/showcase.png">
    <img src="docs/assets/examples/showcase.png" alt="Bitras showcase: animated backgrounds, SVG document, charts, vector paths, physical glass, 2.5D projection panels, and color and gradient swatches" width="820">
  </a>
</p>

<p align="center">
  <sub>The <code>showcase</code> example: one scene graph built from live Bitras modules (animated backgrounds, SVG, charts, paths, physical glass, 2.5D projection, color and gradient swatches, Latin and Arabic text), rendered on the software backend. Every example screenshot in this README is a deterministic software render -- frames are verified byte-identical, the same mechanism as the pixel gates.</sub>
</p>

Bitras turns a backend-agnostic scene graph into a deterministic render
command stream, then executes that stream on five CPU and GPU backends:
software, OpenGL, Vulkan, WebGPU, and an optional `vello-cpu` hybrid.
The `bitras-iced` integration plugs the engine into iced 0.15-dev as
`BitrasRenderer` and `BitrasCompositor`, replacing iced's built-in
renderer without changing ordinary widget code.

> **Status:** pre-1.0 and under active development. The workspace is not
> published to crates.io; consume it as a path or vendored checkout.

## Why Bitras

- **One pipeline, five backends.** The same scene graph and command stream
  drive the CPU rasterizer and every GPU compositor, with declared
  per-backend limits instead of silent pixel differences.
- **Deterministic software rendering by default.** `bitras-software` uses
  `tiny-skia`, `cosmic-text`, and `swash` with no GPU or display
  requirement, making CI and headless rendering byte-identical.
- **Modern 2D effects.** Rounded rectangles, paths, gradient fills and
  strokes, open-ended gradient ramps, drop shadows, backdrop-blur glass,
  layers, opacity, clip paths, masks, and projective transforms.
- **2.5D projection, 3D through 2D primitives.** `Node.transform` carries
  4x4 matrices for `z = 0` planes. A projective row projects rect and path
  geometry clipped at the horizon; GPU backends warp text, images, and SVG
  through `PushTransform`. Bitras is not a depth-tested 3D engine -- the
  `candle-3d` example computes a 3D camera, vertices, and lighting in
  example code and renders them through Bitras paths and gradients.
- **Text, SVG, animation, and Lottie.** Shaping and rasterization through
  `cosmic-text` 0.19 and `swash` (including Arabic/RTL and font variations),
  a bounded SVG parser with gradients, text, masks, clip paths, patterns,
  markers, and filters, a deterministic keyframe IR, and an offline Lottie
  compiler with strict/lenient morph handling and structured diagnostics.
- **First-class iced integration.** `BitrasRenderer` and
  `BitrasCompositor` drop into iced 0.15-dev as a renderer without changing
  ordinary widget code. The integration is a pure scene builder; only the
  compositor owns a backend.
- **Linux desktop building blocks.** Native X11/EWMH window policy, Wayland
  layer-shell dock lifecycle, tray configuration, and a desktop
  notifications client.
- **Deterministic validation.** Workspace tests, `-D warnings` clippy, a
  feature matrix, a cross-backend parity harness, pixel and performance
  gates, and fixed memory and panic budgets.

## Quick start

### Requirements

- Rust **1.93+** for `bitras-iced` and iced 0.15-dev. Crates that do not
  depend on `bitras-iced` keep `rust-version = "1.90"`, verified in CI.
- Linux build dependencies for the font stack:

  ```sh
  sudo apt-get install -y libfontconfig-dev libfreetype6-dev
  ```

- An X11 or Wayland display for windowed runs. The software backend needs no
  GPU; CI uses `xvfb` for headless smoke runs.

### Build and run

```sh
git clone https://github.com/HtoZ27/Bitras.git
cd Bitras

# iced integration with each GPU compositor
cargo build -p bitras-iced
cargo build -p bitras-iced --features opengl
cargo build -p bitras-iced --features vulkan
cargo build -p bitras-iced --features webgpu

# Full iced application (or headless smoke run)
cargo run -p bitras-iced --example iced_app
cargo run -p bitras-iced --example iced_app -- --smoke

# Deterministic workspace examples
cargo run -p showcase -- --screenshot showcase.png --frames 3
cargo run -p candle-3d -- --screenshot candle-3d.png --frames 3
```

The default feature set enables the software backend and the SVG paint
features (`svg-text`, `svg-gradient`, `svg-group-opacity`).
`svg-color-rotation` and `svg-gzip` are opt-in. Building with
`--no-default-features` requires an explicit backend feature.

### Build options

The backend is a compile-time feature choice on `bitras-iced`:

| Feature | Effect |
|---|---|
| `software` (default) | CPU compositor (`tiny-skia`); zero system dependencies beyond the font stack. |
| `vello-cpu` | Optional hybrid CPU backend; auto-selected over `software` when compiled in and no GPU backend wins. |
| `opengl`, `vulkan`, `webgpu` | Compile the matching GPU compositor. Off by default; requesting one at runtime without compiling it in fails cleanly (see [Backend selection](#backend-selection)). |
| `layer-shell`, `tray` | Enable the Wayland layer-shell and tray integration crates. |
| `svg-text`, `svg-gradient`, `svg-group-opacity` (default on) | SVG text, gradient, and group-opacity rendering. |
| `svg-color-rotation`, `svg-gzip` | Opt-in SVG features. |

Building with `--no-default-features` and no backend feature at all is a
`compile_error!`. Two lower-level crates expose their own opt-ins:
`bitras-core` keeps its default build dependency-free (`svg-selectors` and
`simd` are opt-in), and `bitras-animation` gates its `serde` support behind
the `serde` feature. The full feature matrix is compiled by
`scripts/ci-feature-gate.sh` in CI.

### Packages

No Bitras crate is published to crates.io (`publish = false` on every
workspace crate): the engine, backend, and integration crates are at version
0.3.5, while the examples and helper crates are at 0.1.0.
Consume the workspace by path or as a vendored checkout, with the
cosmic-text patch described under
[Consuming from another workspace](#consuming-from-another-workspace).
The [Workspace](#workspace) table lists every crate and its role.

### Minimal iced application

```rust
use iced::widget::{column, text, Widget};
use iced::{Task, Theme};

use bitras_iced::BitrasRenderer;

fn main() -> iced::Result {
    iced::application(App::default, App::update, App::view)
        .title("my-app")
        .theme(Theme::Dark)
        .run()
}

#[derive(Default)]
struct App;

#[derive(Debug, Clone)]
enum Message {}

impl App {
    fn update(&mut self, _message: Message) -> Task<Message> {
        Task::none()
    }

    fn view(&self) -> impl Widget<Message, Theme, BitrasRenderer> + '_ {
        column![text("Rendered by Bitras").size(24)].padding(32)
    }
}
```

`BitrasRenderer` is the only Bitras-specific type. It implements
`compositor::Default`, so `iced::application(...).run()` creates
`BitrasCompositor` automatically. The complete application example lives at
`integration/iced/examples/iced_app.rs` and adds buttons, a progress bar, a
text input, and a theme toggle.

## Showcase

The example screenshots below are deterministic renders from `bitras-software`
using the workspace examples. Each caption gives a command that reproduces the
image; `--frames` verifies the rendered frames are byte-identical.

<table>
<tr>
<td align="center" valign="top"><img src="docs/assets/examples/candle-3d.png" alt="3D candle still life with wax drips, bronze saucer, matches, and a background candle" width="440"><br><b>3D candle still life</b><br><sub><code>cargo run -p candle-3d -- --screenshot out.png --frames 3</code></sub></td>
<td align="center" valign="top"><img src="docs/assets/examples/depth-25d.png" alt="2.5D stage with tilted panels and a perspective floor grid" width="440"><br><b>2.5D projective stage</b><br><sub><code>cargo run -p depth-25d -- --screenshot out.png --frames 3</code></sub></td>
</tr>
<tr>
<td align="center" valign="top"><img src="docs/assets/examples/backgrounds.png" alt="Aurora, Shimmer, and Spotlight animated background panels" width="440"><br><b>Animated backgrounds</b><br><sub><code>cargo run -p backgrounds -- --screenshot out.png --time 1.1 --frames 3</code></sub></td>
<td align="center" valign="top"><img src="docs/assets/examples/charts.png" alt="Line chart, bar chart, and sparkline cards" width="440"><br><b>Charts</b><br><sub><code>cargo run -p charts -- --screenshot out.png --frames 3</code></sub></td>
</tr>
</table>

<table>
<tr>
<td align="center" valign="top"><img src="docs/assets/examples/glass-fr.png" alt="Glass widget example, French layout" width="160"><br><b>Glass widget (FR)</b><br><sub><code>cargo run -p widget-glass -- --screenshot out.png --layout fr-afnor</code></sub></td>
<td align="center" valign="top"><img src="docs/assets/examples/glass-ar.png" alt="Glass widget example, Arabic RTL layout" width="160"><br><b>Glass widget (AR, RTL)</b><br><sub><code>cargo run -p widget-glass -- --screenshot out.png --layout ara</code></sub></td>
<td align="center" valign="top"><img src="docs/assets/examples/dashboard-fr.png" alt="Tabbed dashboard example, French tab" width="410"><br><b>Tabbed dashboard (FR)</b><br><sub><code>cargo run -p dashboard-tab -- --screenshot out.png --layout fr-afnor</code></sub></td>
<td align="center" valign="top"><img src="docs/assets/examples/dashboard-ar.png" alt="Tabbed dashboard example, Arabic tab" width="410"><br><b>Tabbed dashboard (AR)</b><br><sub><code>cargo run -p dashboard-tab -- --screenshot out.png --layout ara</code></sub></td>
</tr>
</table>

<p align="center">
  <img src="a2/host/rgb/fr_idle.png" alt="Live X11 capture of an on-screen keyboard rendered with Bitras" width="555">
  <br><b>Live keyboard capture (X11)</b>
</p>

### 2.5D and 3D

Bitras is a 2D renderer with projective 2.5D transforms, not a general
depth-buffered 3D engine. Nodes live on the `z = 0` plane. A `Node.transform`
matrix with a projective row divides by `w`: rect and path geometry is
projected and clipped at the horizon, while text, images, and SVG warp through
`PushTransform` on the GPU backends and through the affine part on the
software backend. On the software backend, gradient fills sample local paint
space through the inverse homography.

The `candle-3d` example therefore computes its 3D camera, vertices, normals,
and per-point lighting in example code, then renders the result through Bitras
`Path2D` fills and gradients; its planar tabletop and tray use Bitras
projective `Node.transform` homographies. The `depth-25d` example shows the
projective plane path directly.

The full iced application is `integration/iced/examples/iced_app.rs`
(`cargo run -p bitras-iced --example iced_app`).

## Concepts

- **Scene graph.** A `Scene` is a flat list of `Node`s -- rectangles, paths,
  text, images, and SVG documents -- living on the `z = 0` plane. A
  `Node.transform` can carry a full 4x4 matrix for planar projection.
- **Command stream.** Backends never consume the scene directly. The core
  pipeline (`Optimizer` -> `Batcher` -> `CommandEncoder`) lowers it to a
  `RenderCommand[]` stream that every backend executes; see
  [Architecture](#architecture).
- **Backend boundary.** `bitras-core` owns the scene, geometry, color, and
  the `RenderBackend` trait, with no GPU or windowing types. Each backend
  declares its own limits (clip/layer nesting, blur regions) instead of
  diverging silently.
- **2.5D, not 3D.** A projective transform row divides by `w` and clips at
  the horizon. Bitras has no depth buffer; the `candle-3d` example computes
  its camera, vertices, and lighting in example code -- see
  [2.5D and 3D](#25d-and-3d).
- **Determinism.** The software backend renders byte-identical frames with
  no GPU or display; example screenshots verify this with `--frames`, and
  the pixel gates compare against committed references.
- **Rust-only API.** Bitras ships Rust crates only -- there are no FFI or
  other-language bindings. Non-Rust applications embed a Rust host that
  links the crates directly.

## Architecture

```text
Scene { nodes }
  -> Optimizer
  -> Batcher
  -> CommandEncoder
  -> RenderCommand[]
  -> RenderBackend
       |- Software (tiny-skia)      default, CPU
       |- OpenGL 3.3 (glow)         EGL pbuffer or window
       |- Vulkan (ash)              WSI present or copy path
       |- WebGPU (wgpu)             direct surface present or copy path
       `- vello-cpu (optional)      sparse strips + software fallback
```

`bitras-core` owns the scene graph, geometry, color, image store, SVG parser,
and the `RenderBackend` boundary, with no GPU or windowing types. The iced
integration is a pure scene builder; only the compositor owns a backend.
Each backend shares the single process-wide font box in `bitras-fonts`.

### Backends

| Backend | Crate | Notes |
|---|---|---|
| Software (default) | `bitras-software` | CPU rasterizer with `tiny-skia`; glyph and shape caches, Kawase blur, shadows, SVG. No depth cap on clips or layers. |
| OpenGL 3.3 | `bitras-opengl` | `glow` + runtime EGL loading; window or headless pbuffer. Exact path clipping at any depth and dynamic layer pools. |
| Vulkan | `bitras-vulkan` | `ash`; WSI present path with same-frame copy fallback. Up to 255 nested clips and 16 nested layers. |
| WebGPU | `bitras-webgpu` | `wgpu` + WGSL; direct window-surface present with softbuffer fallback. Same clip/layer limits as Vulkan. |
| vello-cpu | `bitras-vello-cpu` | Optional hybrid: `vello_cpu` sparse-strip raster for simple frames, per-frame `bitras-software` fallback for complex content. |

### Shared backend behavior

- **Blend modes:** Porter-Duff modes are exact everywhere. OpenGL
  separable/arithmetic blends composite through a destination-copy pass,
  including masked layers.
- **Clip and layer nesting:** software is unlimited; OpenGL path clips are
  exact at any depth; Vulkan and WebGPU support up to 255 nested clip paths
  and isolate up to 16 nested layers, warning once when deeper nesting is
  ignored.
- **Large OpenGL blur regions:** glass panels and shadows whose padded region
  exceeds 4096 px blur a downscaled copy and upsample it while preserving the
  screen-space blur radius and alpha.
- **Custom shaders:** `DrawCustomShader` (WGSL) runs on OpenGL, Vulkan, and
  WebGPU. The software backend skips it with a one-time warning.
- **Images:** PNG/APNG, JPEG (with EXIF orientation), GIF, BMP, WebP, TIFF,
  QOI, and ICO decode in the iced integration for every backend. AVIF is
  reported as unsupported. Limits default to 48 MP and 64 MiB per image,
  overridable with `BITRAS_MAX_IMAGE_PIXELS` / `BITRAS_MAX_IMAGE_BYTES`; the
  image store has a 256 MiB budget.
- **Failure reporting:** `BitrasRenderer::try_screenshot` and
  `BitrasCompositor::try_screenshot` return typed errors;
  `bitras_iced::take_image_failures()` exposes dropped images with handle,
  source, and reason.

## iced integration

### Consuming from another workspace

Bitras is consumed by path or vendor, with one cosmic-text patch so the
process has a single `FontSystem`:

```toml
[dependencies]
bitras-iced = { path = "../Bitras/integration/iced" }

[patch."https://github.com/hecrj/cosmic-text.git"]
cosmic-text = { path = "../Bitras/third_party/cosmic-text" }
```

The full manifest, the matching iced git pin, and backend feature choices
are in [`docs/iced-0.15-guide.md`](docs/iced-0.15-guide.md). The setup
contract for the vendored font fork is in
[`docs/cosmic-text-unification.md`](docs/cosmic-text-unification.md).

### Backend selection

The compositor resolves its backend in this order:

1. An explicit backend passed to `BitrasCompositor::with_backend`.
2. `BITRAS_BACKEND` (`software`, `opengl`, `vulkan`, `webgpu`, `vello-cpu`,
   `auto`). Unknown names fail loudly.
3. Auto: on a display server it picks the first compiled GPU backend
   (OpenGL, then Vulkan, then WebGPU), falling back to the CPU backend
   (`vello-cpu` when compiled in, otherwise `software`) with a logged reason.
   Without a display server it uses the CPU backend.

`auto`, empty, and unset all mean automatic selection. An explicit GPU
request fails cleanly if that backend was not compiled in. The chosen backend
is printed once at startup:

```text
[bitras] backend: BITRAS Render (Software) (auto: true)
```

### Direct use (no iced)

The same command stream renders headlessly without any windowing crate.
Build a scene, lower it with `render_graph::build`, and execute it on a
backend:

```rust
use bitras_core::backend::RenderBackend;
use bitras_core::color::Color;
use bitras_core::geometry::Rect;
use bitras_core::scene::{Fill, Material, Node, RectNode, Scene};
use bitras_software::SoftwareBackend;

let mut scene = Scene::new();
scene.add(Node::rect(RectNode {
    rect: Rect::new(16.0, 16.0, 128.0, 64.0),
    border_radius: [8.0; 4],
    border_width: 0.0,
    border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
    material: Material::Solid,
    fill: Fill::Color(Color::rgba(0.2, 0.6, 1.0, 1.0)),
    shadow: None,
}));

let commands = bitras_core::render_graph::build(&scene);
let mut backend = SoftwareBackend::new(160, 96).expect("surface size");
backend.begin_frame();
backend.execute(&commands);
backend.end_frame();
let (_, _, rgba) = backend.pixels();
```

`backend.pixels()` returns the RGBA buffer. The workspace examples under
`examples/` are complete, runnable versions of this pattern.

## Lottie imports

`bitras-animation-lottie` is an **offline** compiler from Lottie JSON to
`bitras-animation` IR. It never runs in the per-frame path. Support tiers are
also documented in `integration/lottie-bitras/src/lib.rs`:

| Tier | Supported |
|---|---|
| **L0** | Shape layers with parenting; position, anchor, rotation, scale, and opacity (static or keyframed); hold and temporal-Bezier keyframes (per-dimension tangents linearize with a report entry); solid fill and stroke. |
| **L1** | Static and same-topology morphing paths; linear/radial gradient fills; rect/ellipse/star shapes synthesized as paths; trim paths on a static base path; precomps with `st` offsets; static text layers; image layers (the host resolves the asset); solid-color layers. |
| **L2** | Topology-changing morphs: rejected by default with `UnsupportedMorph`; `CompileOptions { lenient_morph: true }` resamples and reports every normalization. |

Gaps the compiler detects are reported in `Report { converted,
approximated, unsupported }` and printed by the diagnostic example:

```sh
cargo run -p bitras-animation-lottie --example lottie_report -- file.json
```

That covers masks, mattes, layer effects, visibility windows, expressions,
separate-dimension properties, dash arrays, gradient strokes, trim on
animated paths, animated text (first keyframe used), precomp loop/stretch,
star roundness, 3D values projected to 2D, time remapping, missing assets,
and precomp cycles. Unsupported geometry is not truncated; strict
topology-changing morphs fail at compile time instead of guessing.

See [`docs/lottie-guide.md`](docs/lottie-guide.md) for the full walkthrough,
per-feature support matrix, strict/lenient behavior, and diagnostic workflow.

## Workspace

| Path | Crate / role |
|---|---|
| `types/` | `bitras-types` -- shared leaf value types (`Color`, `Rect`) re-exported by core and animation. |
| `textlayout/` | `bitras-textlayout` -- shared text shaping and layout cache helpers used by the CPU backends. |
| `core/` | `bitras-core` -- scene graph, render commands, geometry, color, SVG parser, image store. Stable surface: `bitras_core::api`. |
| `fonts/` | `bitras-fonts` -- single process-wide `FontSystem`, loader, and version gate. |
| `backends/software/` | `bitras-software` -- CPU rasterizer (tiny-skia). |
| `backends/opengl/` | `bitras-opengl` -- OpenGL 3.3 core compositor. |
| `backends/vulkan/` | `bitras-vulkan` -- Vulkan compositor. |
| `backends/webgpu/` | `bitras-webgpu` -- WebGPU compositor. |
| `backends/vello-cpu/` | `bitras-vello-cpu` -- optional hybrid CPU backend. |
| `animation/` | `bitras-animation` -- deterministic keyframe IR and evaluator. |
| `integration/iced/` | `bitras-iced` -- iced 0.15-dev renderer and compositor. |
| `integration/animation-bitras/` | `bitras-animation-bitras` -- evaluated animation scenes to `bitras-core` scenes. |
| `integration/lottie-bitras/` | `bitras-animation-lottie` -- offline Lottie compiler with diagnostics. |
| `integration/native-window/` | X11/EWMH and Wayland window-policy types. |
| `integration/layer-shell/` | Wayland layer-shell dock surface lifecycle helper. |
| `integration/notify/` | Linux notifications client (`org.freedesktop.Notifications` via `zbus`). |
| `integration/tray/` | Minimal tray service skeleton. |
| `tools/compare-png/`, `tools/read-meta/` | Pixel-diff gate and PNG frame-metadata judge. |
| `examples/` | `showcase`, `depth-25d`, `backgrounds`, `charts`, `candle-3d`, `widget-glass`, `dashboard-tab`, `widget-kit`, `widget-iced`. |

`tools/bench-compare/` is an isolated comparison harness outside the
workspace. The complete iced application example is
`integration/iced/examples/iced_app.rs`; the Lottie compiler examples are
`integration/lottie-bitras/examples/minimal_compile.rs` and `lottie_report.rs`.

## Tools

Widget composition, theming, and text editing are provided by the iced
layer above Bitras -- applications build their interface with iced's
`view`/`update` API and `Theme`, and Bitras renders the result. Purpose-built
designer, theme-editor, and scene-inspector applications are not shipped in
this repository yet (see [Roadmap](#roadmap)); scenes are authored in code.
The inspection workflow the workspace provides instead:

- **Theme as code.** `bitras_iced::theme` defines semantic color roles
  (`ThemeMode::Dark`/`Light`, `palette()`, the opt-in contrast-checked
  `accessible_palette()`, and `lighter`/`darker` state derivation), so
  palettes are reviewed and versioned like any other source.
- **Example scenes as inspectable states.** `examples/widget-kit` builds a
  dashboard from the retained widget tree with `--state idle|hover|press`
  captures; `widget-glass`, `dashboard-tab`, and `showcase` render fixed
  layouts (including Arabic RTL) to PNG.
- **Deterministic captures.** Example renders write PNGs through
  `SoftwareBackend`; `--frames N` fails if any frame differs, so a capture
  is a checked artifact, not a screenshot.
- **Diffing.** `tools/compare-png` is the pixel-diff gate against committed
  references, and `tools/read-meta` judges PNG frame metadata.
- **Benchmark harness.** `tools/bench-compare/` (outside the workspace)
  compares Bitras against `vello` on shared scenes; published results are
  in [`docs/perf-vs-vello.md`](docs/perf-vs-vello.md).

Text editing support ships as a library feature rather than a tool:
`bitras_iced::editor` implements iced's text editor (cursor, selection,
motions, edits) on the shared font stack.

## Validation and performance

Every change is checked by local gates and the CI workflow
(`.github/workflows/ci.yml`):

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo check --workspace` on MSRV 1.93, plus a base 1.90 subset check
- `cargo test --workspace --no-fail-fast`
- feature-matrix compilation via `scripts/ci-feature-gate.sh`
- GPU health suites and the cross-backend parity harness under xvfb with
  llvmpipe/lavapipe (`BITRAS_STRICT_GPU_TESTS=1`)
- hardware GL performance gate via `scripts/ci-perf-gpu.sh` on the
  self-hosted GT 1030 runner (strict `perf-gpu` job, no deferred gate;
  uploads comparable JSON/log artifacts). Thresholds, schema and runner
  labels: [`docs/perf-sw-vs-gl.md`](docs/perf-sw-vs-gl.md)
- pixel and performance gates via `scripts/ci-pixel-gate.sh` and
  `scripts/ci-perf-gate.sh`
- repository hygiene via `scripts/ci-hygiene.sh`: fix-log index, vendor
  hashes, file-size guards, production panic budget, absolute-path checks,
  and symlink checks

Published measurements, thresholds and their methodology are in
[`docs/perf-2026-12-16.md`](docs/perf-2026-12-16.md),
[`docs/perf-vs-vello.md`](docs/perf-vs-vello.md) and
[`docs/perf-sw-vs-gl.md`](docs/perf-sw-vs-gl.md).

## Documentation

- [`docs/README.md`](docs/README.md) -- documentation map and authoritative
  status sources.
- [`docs/iced-0.15-guide.md`](docs/iced-0.15-guide.md) -- iced 0.15-dev consumer
  setup, minimal application, backend selection, and migration notes.
- [`docs/cosmic-text-unification.md`](docs/cosmic-text-unification.md) --
  iced git pin and local cosmic-text patch.
- [`docs/lottie-guide.md`](docs/lottie-guide.md) -- Lottie compiler API,
  support matrix, and diagnostics.
- [`docs/native-window-policy.md`](docs/native-window-policy.md) -- X11/EWMH
  and Wayland window policy.
- [`docs/RAM-budgets.md`](docs/RAM-budgets.md) -- memory and cache budgets.
- [`CHANGELOG.md`](CHANGELOG.md) -- release-level summary;
  [`API_CHANGES.md`](API_CHANGES.md) -- detailed API log.
- [`FIX_LOG.md`](FIX_LOG.md) -- defect index with archives under
  [`docs/fix-log/`](docs/fix-log/).
- [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) -- third-party
  components and notices.

## Security

Bitras parses untrusted SVG, image, and Lottie inputs, so treat crashes,
resource exhaustion, or memory-safety issues in those parsers as security
bugs. Report suspected vulnerabilities privately through the
[Security tab](https://github.com/HtoZ27/Bitras/security) rather than opening
a public issue, and allow time for a fix before public disclosure. Include a
minimal reproducer and the affected crate or backend when possible. CI runs
`cargo audit` and `cargo deny` against the dependency graph on every push and
pull request.

## Roadmap

Not shipped yet; listed here so the boundary is explicit. Items are grouped
by area and carry no dates or release order.

**Scene graph and tooling**

- **Visual designer.** A graphical tool for composing windows and scenes
  and editing element properties. Until it exists, scenes are authored in
  code (see the workspace examples) and rendered through Bitras.
- **Theme editor.** A graphical editor over the semantic roles in
  `bitras_iced::theme`. Until it exists, palettes are defined in code.
- **Scene inspector.** Runtime inspection and editing of scene graph nodes
  and their properties. Until it exists, inspection uses deterministic
  example captures plus `tools/compare-png` (see [Tools](#tools)).
- **Unified scene and widget tree.** Reconcile the per-frame `Scene` and
  the retained `WidgetTree` in `bitras-core` behind one managed tree so
  runtime tooling and inspection have a single structure to walk.

**Effects and text**

- **Multi-family GPU filter layers.** Compose lighting, turbulence,
  displacement, and morphology/convolve in the same GPU layer instead of
  honoring only the highest-priority family (`layer_filter_kind`); the
  software backend already applies them in sequence.
- **Text effect parity.** Replace the per-glyph gradient/pattern tint with
  continuous run-level fills, and replace the 8-stamp outline and hard
  shadow with blurred text effects.
- **Custom shaders on the software backend.** Execute `DrawCustomShader`
  on CPU rendering (currently skipped with a warning) or expose an
  explicit capability query for callers.

**Backend parity**

- **Uniform effect capabilities.** Close the declared gaps: projective
  transforms for text, images, and SVG on software (currently affine-only);
  the large-region blur/glass downscaling and radius caps on OpenGL; the
  whole-frame software fallback in `vello-cpu` for unsupported commands;
  and the nested clip/layer caps on Vulkan and WebGPU.
- **WebGPU browser target.** WebGPU currently targets desktop only; a
  browser/WASM target is not supported.
- **Parity gates.** Expand the cross-backend parity harness so new commands
  and effects cannot ship with undeclared per-backend divergence.

**Public API and packaging**

- **crates.io distribution.** Every workspace crate is `publish = false`
  and consumed by path or vendoring; versioned crates.io packages and a
  stable 1.0 SemVer surface are pending.
- **FFI and non-Rust bindings.** No C ABI or language bindings exist yet.
- **Stable iced dependency.** Drop the iced 0.15-dev git pin and the local
  cosmic-text `[patch]` once stable iced 0.15 and a compatible cosmic-text
  release are available.

**Non-goals**

- **Depth-tested 3D.** `Node.transform` remains a 2.5D projective matrix on
  the `z = 0` plane; `candle-3d` computes 3D in example code and renders
  through Bitras paths and gradients.

## License

Bitras is free software licensed under the GNU General Public License v3.0
only (`GPL-3.0-only`). See [`LICENSE`](LICENSE) for the full text.
