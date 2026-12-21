# BITRAS Render -- Project Context

## Overview

BITRAS Render is a **backend-agnostic 2D render engine** designed as a drop-in replacement for `iced_tiny_skia` in the [Iced](https://iced.rs/) GUI framework. It uses `cosmic-text` for text shaping and `swash` for glyph rasterization, with `tiny-skia` for software pixel output.

**Architecture**: `Scene` (widget tree) -> `Batcher` -> `RenderCommand[]` -> `RenderBackend` trait.

## Repository Structure

```
bitras/
+-- Cargo.toml                          # Workspace root
+-- PROJECT_CONTEXT.md                  # This file
+-- docs/
|   +-- project_status.md               # Detailed status per axis (A-I)
+-- core/                               # [crate] bitras-core
|   +-- src/
|       +-- lib.rs                      # Public module exports
|       +-- backend.rs                  # RenderBackend trait (begin/end/execute)
|       +-- scene.rs                    # Scene, Node, NodeKind, TextNode, RectNode, ImageNode
|       +-- command.rs                  # RenderCommand enum (FillRect, StrokeRect, DrawTextRun, DrawImage, DrawShadow, FillPath, DrawSvg, ...)
|       +-- render_graph/               # Scene -> Optimizer -> Batcher -> CommandEncoder -> Vec<RenderCommand>
|       +-- color.rs                    # Color, Gradient, LinearGradient, RadialGradient
|       +-- geometry.rs                 # Rect, Path2D
|       +-- image_store.rs              # Global backend-agnostic image store
|       +-- svg/                        # Lightweight SVG parser (depth/size-capped)
|       +-- resources/
|           +-- mod.rs
|           +-- handle.rs               # FontDescriptor, ImageHandle
+-- backends/
|   +-- software/                       # [crate] bitras-software
|   |   +-- src/lib.rs                  # SoftwareBackend (tiny-skia Pixmap + cosmic-text + SwashCache)
|   +-- opengl/                         # [crate] bitras-opengl (glow 3.3)
|   +-- vulkan/                         # [crate] bitras-vulkan (ash)
|   +-- webgpu/                         # [crate] bitras-webgpu (wgpu + WGSL)
+-- integration/
|   +-- iced/                           # [crate] bitras-iced
|       +-- src/
|           +-- lib.rs                  # Public re-exports
|           +-- compositor.rs           # BitrasCompositor (softbuffer window, screenshot, frame stats)
|           +-- renderer.rs             # BitrasRenderer (Scene builder from Iced draw calls)
|           +-- paragraph.rs            # BitrasParagraph (text::Paragraph impl)
|           +-- editor.rs               # BitrasEditor (cursor/selection/motions/edits)
|           +-- editor_trait.rs         # EditorTrait impl
|           +-- image_render.rs         # image::Renderer impl (load/measure/draw)
|           +-- conversions.rs          # iced -> bitras type converters
|           +-- font.rs                 # Font loader (Iced shared FontSystem + deferred queue)
+-- tools/
    +-- compare-png/                    # Binary for PNG pixel comparison
        +-- src/main.rs
```

## Build

```sh
cargo build -p bitras-iced                     # software backend (default)
cargo build -p bitras-iced --features opengl   # + EGL/OpenGL 3.3
cargo build -p bitras-iced --features vulkan   # + Vulkan
cargo build -p bitras-iced --features webgpu   # + WebGPU
```

Tested targets: Linux X11 and Wayland. CI: one `.github/workflows/ci.yml`
(workspace tests, fmt, clippy, packaging, MSRV, backend matrix, pixel and
perf gates); GPU suites run with `BITRAS_STRICT_GPU_TESTS=1`. The repository and its history live in
`git log`; defects and their fixes are recorded in `FIX_LOG.md` (index) and
`docs/fix-log/` (full entries). See `docs/README.md` for the docs/status map.

## Data Flow

```
Iced Widget Tree
      v (BitrasRenderer fills Scene)
   Scene { nodes: Vec<Node> }
      v (Batcher::batch)
   Vec<RenderCommand>
      v (RenderBackend::execute)
   SoftwareBackend (tiny-skia pixmap)
      v (softbuffer buffer_mut)
   Window
```

## Key Types

### RenderBackend trait (core/src/backend.rs)
```rust
pub trait RenderBackend {
    fn begin_frame(&mut self);
    fn end_frame(&mut self);
    fn execute(&mut self, commands: &[RenderCommand]);
    fn resize(&mut self, width: u32, height: u32);
    fn surface_size(&self) -> (u32, u32);
}
```

### RenderCommand (core/src/command.rs)
| Variant | Purpose | Status |
|---------|---------|--------|
| `FillRect` | Solid/gradient rectangle fill | [x] |
| `StrokeRect` | Rectangle border | [x] |
| `DrawTextRun` | Shaped + rasterized text | [x] |
| `DrawImage` | Image blit | [x] Implemented |

### Scene nodes (core/src/scene.rs)
- `RectNode`: rect, border_radius[4], border_width, border_color, fill, shadow
- `TextNode`: rect, text, font (FontDescriptor), font_size, color, horizontal_align, vertical_align
- `ImageNode`: rect, handle (ImageHandle)

## Backends

### SoftwareBackend (backends/software/src/lib.rs)
- Uses `tiny-skia::Pixmap` for pixel storage
- `cosmic-text::FontSystem` + `Buffer` for text layout & shaping
- `swash::SwashCache` for glyph rasterization
- Custom `HashMap<u64, GlyphEntry>` glyph cache (keyed by font_id + glyph_id + font_size + position)
- `FrameTiming` struct for per-frame profiling
- Rounded rect: all 4 per-corner radii with clamping to half-width/half-height (fill + gradient)

### Iced Integration (integration/iced/)
- **BitrasCompositor**: `Compositor` trait impl; owns `SoftwareBackend`; handles `present()` (batches, renders, copies to softbuffer), `screenshot()`, font loading
- **BitrasRenderer**: `Renderer` + `text::Renderer` trait impl; builds `Scene` from Iced draw calls (`fill_quad`, `fill_paragraph`, `fill_text`)
- **BitrasParagraph**: `text::Paragraph` impl; stores text/font/bounds/alignment metadata; no actual shaping (deferred to `SoftwareBackend::draw_text_run_impl`)
- **BitrasEditor**: `text::Editor` impl -- cursor tracking, selection highlight, 12 motions, edit actions
- **Font**: `load_font_data()` loads into both Iced's shared `FontSystem` and the deferred queue for `SoftwareBackend`

## Completed Work

- Architecture (90%) -- backend-agnostic, clean trait boundary, no orphan files
- Text pipeline (85%) -- layout -> widget tree -> scene -> command -> shaping -> rasterization
- Root cause fix: glyph position double-counting in rasterization (`CacheKey::new` + `adj_x`/`adj_y`)
- Glyph cache: 100% hit rate after frame 1
- Frame timing: rect_us, border_us, text_shape_us, swash_us, blit_us tracked per frame
- Screenshot API + `compare-png` tool + JSON metadata export
- Determinism confirmed (ref vs ref = 0 diff)
- Test vectors: empty, FR (afnor AZERTY), ARA (Arabic)
- FontDescriptor struct (family string + weight u16 + style u8) replaces bare FontHandle
- Alignment fields (horizontal + vertical) pass through Batcher -> DrawTextRun -> SoftwareBackend
- Deferred font loading via static `font_queue` (moved to `bitras-fonts` box in M1)
- M1: ONE process-wide `FontSystem` in the `bitras-fonts` box (all backends + measurement share it; core::font_queue removed)

## Known Gaps

| Priority | Issue | File | Line |
|----------|-------|------|------|
| **Medium** | Arabic/RTL: untested, fallback unconfirmed | -- | -- |
| **Low** | No examples or reference tests | -- | -- |
| **Low** | API not yet stable (FontDescriptor recently added) | -- | -- |

## Performance (typical)

- Glyph cache: 100% hit after frame 1 (warm)
- ~0 swash calls after warmup
- Frame timing varies by layout complexity (profiled every 60 frames)

## Dependencies

| Crate | Used In | Purpose |
|-------|---------|---------|
| `tiny-skia 0.12` | software, vello-cpu, compare-png | Pixel buffer, path rendering, PNG encode/decode |
| `cosmic-text 0.19` | software, integration | Text layout + shaping (hecrj `6adc236` fork + variations patch) |
| `swash` (via cosmic-text) | software | Glyph rasterization |
| `iced_core 0.15-dev` | integration | Renderer/Compositor/Paragraph/Editor traits (git pin) |
| `softbuffer 0.4` | integration | Window surface buffer (x11/wayland) |
| `bytemuck 1` | integration | Cast pixmap data to softbuffer slice |

## Testing

The test count is whatever `cargo test --workspace` reports (not frozen here): suites span core (incl. SVG depth/size caps), animation/fonts, the five backends (software, vello-cpu, OpenGL, Vulkan, WebGPU), the iced integration (DrawImage, rounded rects, conversions, editor, damage), the animation/Lottie adapters, layer-shell/tray/notify, tools and examples. Plus:
- Screenshot comparison (reference PNGs compared with `compare-png` tool)
- CLI flags: `--screenshot`, `--frames`, `--size`, `--layout`
- Determinism checks (ref vs ref = 0 diff)

## Git

Git repository; see `git log` for history and `FIX_LOG.md` (index) /
`docs/fix-log/` (full entries) / `NOTES.md` for the defect and architecture
records; `DECISIONS.md` is a local untracked downstream symlink.
