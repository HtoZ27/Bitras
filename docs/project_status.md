# BITRAS Render -- Project Status

> **Historical snapshot (last substantive update: 2026-12-16).**
> This file is kept for narrative context and is not updated per commit.
> For current state use `git log`, [`CHANGELOG.md`](../CHANGELOG.md),
> [`API_CHANGES.md`](../API_CHANGES.md) and [`FIX_LOG.md`](../FIX_LOG.md).
> See [`docs/README.md`](README.md) for the full documentation map.

## Overview

BITRAS Render is a backend-agnostic 2D render engine designed as a drop-in replacement for `iced_tiny_skia` in the Iced GUI framework. It uses `cosmic-text` for text shaping and `swash` for rasterization.

## Architecture

```
core/               -> Types + Traits (Scene, Command, Backend, Batcher, Resources, ImageStore, SVG, Path2D, ClipPath)
backends/
  software/         -> Software rasterizer (lib.rs + gradient.rs + text.rs + tests.rs)
  opengl/           -> OpenGL 3.3 backend (lib.rs + shaders.rs + text.rs + shadow.rs)
  vulkan/           -> Vulkan backend (ash: geometry, gradients, clipping, text, images, Kawase/composite, readback)
  webgpu/           -> WebGPU backend (wgpu + WGSL: geometry, gradients, clipping, text, images, Kawase/composite, readback)
integration/iced/   -> Iced adapter (Compositor, Renderer, Paragraph, Editor, Font)
tools/              -> compare-png (pixel-level PNG comparison) + bench-compare (isolated bitras vs vello_cpu harness, NOT in workspace.members) + read-meta (frame-metadata judge: STABLE/REVIEW/FAIL, plus --compare median/max/p95/ratio + WIN|LOSS|TIE)
```

### Architecture Score: 98%
- [x] Scene is backend-agnostic (no GPU/CPU types)
- [x] RenderCommand is backend-agnostic
- [x] RenderBackend is the sole boundary trait
- [x] Image store lives in core (backend-agnostic, accessible by all backends)
- [x] Integration layer renderer has ZERO backend dependencies (pure SceneBuilder)
- [x] Four backends: Software + OpenGL + Vulkan + WebGPU (real GPU pipes for geometry, text, images, glass and readback). The score above grades architecture separation, not pixel parity: declared per-backend limits apply (see "Backend parity & known limits" in README.md, F-101).
- [x] SVG parser (rect, circle, ellipse, line, path, polygon; group/element transforms)
- [x] Path2D type with MoveTo, LineTo, QuadTo, CubicTo, Close
- [x] ClipPath with NonZero/EvenOdd fill rules
- [x] Full render pipeline: Scene -> Optimizer -> Batcher -> CommandEncoder -> RenderCommand -> Backend
- [x] CommandEncoder culls invisible commands (zero-size, transparent, empty text)
- [x] Optimizer culls transparent text/images and zero-size nodes
- [x] OpenGL texture cache for images (avoids per-frame create/delete)
- [x] Dynamic glyph atlas resize (doubles up to 4096x4096 when full)
- [x] No orphan files, no missing modules
- [x] Zero clippy warnings in core, opengl, iced

---

## What is Done

### Build & CI
- `cargo build` [x] (whole workspace: core + 4 backends + iced + layer-shell + tray + tools + examples)
- `cargo test -j 2 --workspace --lib` [x] 0 failed (latest verified 2026-12-04; the exact count comes from the command output -- it is intentionally not frozen here)
- `cargo clippy -j 2 --workspace --all-targets -- -D warnings` -> zero warnings [x]

### Four-Phase Architecture (ALL COMPLETE)

| Phase | Description | Status |
|-------|-------------|--------|
| 1 | Core cleanup (Scene, RenderCommand, Backend trait, Resources) | [x] Complete |
| 2 | Software Backend consumes RenderCommand | [x] Complete |
| 3 | Integration layer = pure SceneBuilder (no backend deps in renderer) | [x] Complete |
| 4 | New Backend: OpenGL 3.3 (glow) | [x] Complete |

### Backend Isolation
- `core/`: Zero external dependencies. Owns types, traits, image store.
- `backends/software/`: tiny-skia + cosmic-text + swash. Implements RenderBackend.
- `backends/opengl/`: glow (OpenGL 3.3). Implements RenderBackend.
- `backends/vulkan/`: ash. Real GPU pipe (vertex emission + earcut, gradients, stencil clipping, glyph atlas, images, Kawase/composite, readback).
- `backends/webgpu/`: wgpu + WGSL. Real GPU pipe (same feature set as Vulkan).
- `integration/iced/renderer.rs`: ZERO references to any backend crate. Pure SceneBuilder.
- `integration/iced/compositor.rs`: Owns the backend (correct architectural boundary).

### Text Pipeline (C1-C6)
| Layer | Status | Evidence |
|-------|--------|----------|
| C1 Layout | [x] | Correct key names (FR afnor: 54 keys, 4 rows) |
| C2 Widget Tree | [x] | All sentinel keys present in widget tree |
| C3 Scene | [x] | TextNode carries correct text + alignment |
| C4 Command | [x] | DrawTextRun carries correct text + font descriptor |
| C5 Shaping | [x] | glyph_count > 0 for all sentinel keys |
| C6 Raster | [x] | Glyph position double-counting fixed |

### Paragraph & Editor
- `hit_test()`: [x] Coordinate -> character offset mapping
- `grapheme_position()`: [x] (line, index) -> Point
- `span_bounds()`: [x] Full paragraph bounds
- `min_bounds()`: [x] Accounts for multi-line text
- `BitrasEditor::perform()`: [x] Full text editing (Insert, Backspace, Delete, Enter, Paste, Indent, Unindent)
- `BitrasEditor::move_to()`: [x] All 12 motion types (Left/Right/Up/Down/Home/End/WordLeft/WordRight/PageUp/PageDown/DocumentStart/DocumentEnd)
- Cursor tracking: [x] (cursor_line, cursor_col, select_line, select_col)
- Cursor rendering: [x] Thin vertical line at cursor position
- Selection rendering: [x] Semi-transparent blue highlight over selected text

### Shadow Rendering
- Software backend: [x] Gaussian blur (sigma = radius x 0.5, separable H+V passes)
- OpenGL backend: [x] Gaussian blur shader (5-tap kernel, separable 2-pass)

### Glass / Backdrop Blur (Material::Glass)
- Core + batcher: [x] `DrawGlass` command, shadow->glass order (T2)
- Software backend: [x] Backdrop blur + tint (shared Kawase schedule, `core::blur`)
- OpenGL backend: [x] Shader-based Kawase pass pipeline (SDF mask, tint, fresnel), reuses shadow FBOs
- Vulkan backend: [x] Real GPU pipe -- Kawase pipeline + SDF composite + readback (T2.1), roundtrip test `test_vulkan_kawase_glass_roundtrip`
- WebGPU backend: [x] Real GPU pipe -- Kawase pipeline + SDF composite + readback (T2.1) with `KAWASE_WGSL` verified via naga, roundtrip test `test_gpu_kawase_glass_roundtrip`
- iced integration: [x] Translucent fill + border/shadow -> `Material::Glass`
- Live GL smoke: [x] `test_gl_kawase_glass_roundtrip` (EGL pbuffer, headless 3.3)
- Smoke test: [x] `compare-png glass_idle` (deterministic software render + documented GL skip)

### Image Handling
- Global image store in core: [x] `image_store::register_image()` / `unregister_image()`
- Software backend: [x] Reads from core image store
- OpenGL backend: [x] Uploads to GL texture per-draw (cached across frames)
- PNG/JPEG/GIF/BMP decoding: [x] unified magic-byte decoder in `integration/iced/src/image_render.rs` (works with every backend, normalises to premultiplied RGBA)
- ImageHandle: [x] u64-based with INVALID constant
- Image lifecycle (T5.1): [x] budget (MAX_STORE_ENTRIES 256 / MAX_STORE_BYTES ~256MiB) + eviction + `unregister_image` on drop-surface + store tests

### Path Primitives + Charts + Canvas Bridge (T3)
- `Path2D::arc(cx, cy, r, start, end)` -- cubic-sector arcs (<=8 sectors, constant 0.5522848), negative sweep normalized CCW; `Path2D::ellipse()` -- open 4-sector helpers. 30 geometry tests green.
- `core/src/chart.rs` (leaf module): `line_series` / `bar_series` / `sparkline` / `h_grid_lines` / `x_positions` -- pure `Path2D` generators, 11 tests green.
- Scene: `NodeKind::Path(PathNode { path, fill, stroke })` + `Node::path()` + `PathNode::fill()/stroke()` constructors.
- Batcher: `apply_transform_to_path` (affine on path commands, same column-major layout as rect) -> emits `FillPath(NonZero)` then `StrokePath`; optimizer passes Path through (identity-transform clear). 22 batcher tests green.
- iced canvas bridge (`integration/iced/src/canvas.rs`, leaf mod): `iced_graphics::geometry::Path` -> `Path2D` via lyon events; `fill_to_node`/`stroke_to_node` -> `NodeKind::Path`; `CanvasRecorder` respects node transform/clip/clip_path. `iced-graphics` 0.14 with `geometry` feature. 7 canvas tests green -> 36 iced tests.

### Rounded Rectangles
- [x] All 4 per-corner radii supported: `[tl, tr, br, bl]`
- [x] Proper clamping to half-width/half-height
- [x] Works for both FillRect and FillGradient

### Visual Verification Infrastructure
- Screenshot API (`--screenshot`, `--frames`, `--size`, `--layout`)
- `encode_rgba_png`: flate2 + demultiply, no ImageMagick
- `compare-png`: RGBA pixel comparison with `--diff` output
- Determinism confirmed: ref vs ref = 0 diff, cand vs cand = 0 diff
- Test vectors: empty, FR (afnor), ARA

### Performance
- Glyph cache: 100% hit after frame 1
- Two-level cache: L1 shape cache (persistent) + L2 glyph cache (per-frame)
- Frame timing breakdown: rect_us, border_us, text_shape_us, swash_us, blit_us
- `FrameTiming` struct with full per-frame statistics
- P1.5 mask-tile (2026-09-06, pinned `taskset -c 0`, 900x320): repeated solid rounded-rect raster ~1990us -> ~780us (-60%); rect 835->276 (-67%); border 1038->391 (-62%). Same-scene vello_cpu: raster 437/record 1090/frame 1525/RSS 5656kB vs bitras RSS 7440kB (geom)/8352kB (full). Honest axes + caveats + reproduce commands: `docs/perf-vs-vello.md` (no blanket superiority claim; **scope-2 conditional gate OPEN** -- measurement-based, design pass required before code)

---

## OpenGL Backend Status

| Feature | Status | Notes |
|---------|--------|-------|
| FillRect (solid) | [x] | Textured quad with 1x1 white texture |
| FillGradient (linear) | [x] | Per-vertex color interpolation |
| FillGradient (radial) | [x] | Per-pixel distance in GLSL fragment shader |
| StrokeRect | [x] | 4 thin filled rectangles |
| FillPath | [x] | earcut tessellation -> GL triangles |
| StrokePath | [x] | Line segments -> expanded quads |
| DrawSvg | [x] | SVG->GL commands with viewBox transform |
| SetClipPath / ResetClipPath | [x] | Stencil-based clipping |
| DrawShadow | [x] | Separable box blur (4-pass pipeline) |
| DrawGlass | [x] | Backdrop blur + tint + fresnel (reuses shadow FBOs; region >=4096 -> tint overlay) |
| DrawImage | [x] | Upload to GL texture + textured quad |
| DrawTextRun | [x] | Glyph atlas (shelf packing) + textured quads via cosmic-text + swash |
| FBO readback | [x] | `pixels()` returns RGBA8 for compositor |

---

## What is Open

### A2 Validation Framework
- Phase 0 (Infrastructure): [x] Scripts, reference dir, status dashboard
- Phase 1 (Core Validation): [x] Empty Window, FR Idle, ARA Idle, Arabic shaping + fallback layouts RU/EL/TR -- all EXPLAIN-verdict documented numerically (systematic rasterization gap ~3% is out of pixel-perfect scope)
- Phases 2-4: [ ] Visual behavior, stability, final sign-off -- needs display-capable path; headless route via `BitrasCompositor::screenshot()` documented as preferred

### Font System (Priority: Medium)
- [D2] `load_font()` implemented -- runtime font loading via `load_font_data()`
- [D4] Arabic fallback: Noto Naskh Arabic documented (`font.rs`) -- dedicated D4 test [x] PRESENT: `test_arabic_fallback_real_glyphs_isolated_font_system` (`backends/software/src/tests.rs:1464`, proves `glyph_id != 0` on an isolated FontSystem; skips loudly when the host has no Arabic faces)

### T5.2 Pipeline benchmark log
- `core/benches/pipeline.rs` (criterion) measured on `a708134`: optimize_200_nodes ~60.5us, build_200_nodes ~43.8us, batch_optimized_200 ~35.0us -- log to keep; prior (older) numbers were optimize ~48us/build ~39us/batch ~20us.

### T6 layer-shell / tray (Priority: Low, P2 optional)
- `integration/layer-shell/`: [x] config + anchor helper (`DockConfig`, validation tests) -- **not yet wired into the compositor window**
- `integration/tray/`: [x] `ksni::Tray` skeleton (`TrayConfig`, `SkeletonTray`) -- **not yet wired into the app**

### OpenGL Backend (Priority: Low)
- [x] FillPath/StrokePath: Implemented (earcut tessellation + line quad expansion)
- [x] DrawSvg: Implemented (SVG->GL command conversion with viewBox transform)
- [x] SetClipPath/ResetClipPath: Implemented (stencil-based clipping)

---

## Key Architectural Decisions

1. **Scene -> Command pattern**: Widget tree -> `Scene` nodes -> `Batcher` -> linear `RenderCommand` array. Decouples scene construction from rendering.

2. **RenderBackend trait**: Single interface for all backends. Software and OpenGL are first implementations.

3. **Backend isolation**: Integration layer renderer knows NOTHING about backends. Only the compositor owns the backend.

4. **Global image store**: Backend-agnostic store in core. All backends read from the same store.

5. **FontDescriptor struct**: `{ family: String, weight: u16, style: u8 }` replaces bare `FontHandle(FontId)`.

6. **cosmic-text + swash**: Used for shaping + rasterization in the software backend.

7. **Alignment pipeline**: `TextNode` carries `horizontal_align` + `vertical_align`. Pass through Batcher -> DrawTextRun -> Backend.

---

## Current Progression (High-Level)

| Axis | Score | Trend |
|------|-------|-------|
| A -- Integrity | 98% | [x] Stable |
| B -- Architecture | 98% | [x] Complete (4 phases) |
| C -- Text | 95% | [x] Rising (T1 RTL/bidi via cosmic-text 0.19) |
| D -- Fonts | 75% | [x] Rising (load_font implemented; D4 fallback test landed -- isolated-FontSystem glyph_id proof) |
| E -- Arabic | 80% | [x] Rising (T1: shaping + RTL + mixed bidi, 6 acceptance tests) |
| F -- Visual Verification | 80% | [*] Phase 0+1 done (EXPLAIN documented); Phases 2-4 need display/headless |
| G -- Performance | 85% | [x] Stable (P1.5 mask-tile -60%; bench log baseline measured) |
| H -- Wayland Backend | -- | [del] Removed (main show via softbuffer) |
| J -- Vulkan Backend | 80% | [x] Rising (Kawase glass pipe + readback roundtrip test) |
| K -- WebGPU Backend | 80% | [x] Rising (Kawase glass pipe + readback roundtrip test) |
| L -- SVG Support | 70% | [*] Parser complete, OpenGL + Software rendering implemented |
| M -- Clipping Paths | 70% | [*] Types defined, OpenGL stencil + Software mask rendering implemented |
| N -- Render Pipeline Tests | 95% | [x] Comprehensive (optimizer + batcher + command_encoder + pipeline integration) |
| O -- Paths/Charts/Canvas (T3) | 90% | [x] arc/ellipse + chart.rs + canvas bridge + batcher wiring |
| I -- Community Readiness | 25% | [wait] Deferred |

> **Text dependency note:** consumers on iced 0.15-dev get a single
> `cosmic-text` by patching the hecrj cosmic-text git source to bitras'
> vendored `0.19` fork -- see
> [`cosmic-text-unification.md`](cosmic-text-unification.md). The iced 0.14
> vendoring path is gone.
