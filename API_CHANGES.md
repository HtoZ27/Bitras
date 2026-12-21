# API CHANGES


## v0.3.5 (2026-12-21)

No public API changes. Version-only release; deferred follow-ups are
tracked in [`docs/deferred-issues.md`](docs/deferred-issues.md).

## v0.3.4 (2026-12-21)

### Fixed

- Vulkan composites allocate one descriptor set per recorded
  composite/style pass from a per-frame pool retired after the frame
  fence (internal only; no public API change).
- Workspace source is Clippy-clean on Rust 1.100 without public API
  changes.

## Unreleased (after v0.3.3)

### Changed
- **Breaking (F-212..F-233 round):** `bitras_iced::set_layout_meta`
  free function removed -- use `BitrasCompositor::set_layout_meta`
  (per-compositor; F-215). `bitras_core::theme` moved to
  `bitras_iced::theme` (crate-root `Palette`/`ThemeMode`
  re-exports preserved; F-216). Panicking constructors
  `FontFeature::new/enable/disable` and `FontVariation::new`
  removed -- use `try_new`/`try_enable`/`try_disable` (F-213).
  `bitras_core::scene::PathStroke` and
  `bitras_animation::StrokeStyle` gained `gradient` fields
  (struct literals must initialize them; use `..` update or set
  `gradient: None`) (F-221/F-232). New `Property::StrokeGradient`
  and `NodeOverrides::stroke_gradient` (F-232).
  `bitras_core::blur::MAX_PASSES` changed 6 -> 8 (F-224).
- **Breaking (D-11 / F-208):** gradient stop storage is now an open
  `Vec<GradientStop>` instead of a fixed `[GradientStop; MAX_GRADIENT_STOPS]`
  array plus `stop_count`.
  - Removed `bitras_core::color::MAX_GRADIENT_STOPS` (was 32) and the
    `stop_count` fields on `LinearGradient`, `RadialGradient` and
    `SweepGradient`; construct with `stops: vec![...]`. `Gradient::stops()`
    now returns the whole slice and `Gradient::stop_count()`/`for_each_stop_mut`
    follow `stops.len()`.
  - `Gradient`, `LinearGradient`, `RadialGradient` and `SweepGradient` no
    longer implement `Copy` (still `Clone`, `Debug`, `PartialEq`).
  - `bitras_core::gradient::sample_stops`, `sample_stops_spread` and
    `sample_stops_interp` take `&[GradientStop]` with no `stop_count`
    parameter (`sample_stops(stops, t)` etc).
  - SVG gradients keep every authored stop (parser safety limit 8192) and
    no longer resample to 32; `bitras_iced::style_to_fill` and
    `bitras_animation_bitras` pass all stops through. The generic
    `bitras_core::color::resample_stops(stops, max)` helper remains as an
    opt-in utility but is no longer called internally.
  - Removed `bitras_animation::MAX_GRADIENT_STOPS` (and its `value.rs`
    constant/re-export); `gradient_value_valid` and the lottie parser no
    longer reject ramps wider than 32.
  - OpenGL radial gradients with more than 32 stops take the shared
    vertex-colour `radial_mesh` path (no uniform truncation); <=32 stops
    keep the existing shader path. Software/Vulkan/WebGPU already sampled
    the open list.
- `bitras-core`'s build script prints a `cargo:warning` when `svg-text`,
  `svg-gradient` and `svg-group-opacity` are all off; feature selection
  and the API are unchanged (14-#17).
- Large software frames no longer run parallel banding automatically; the
  default path stays single-threaded unless `BITRAS_BANDING=1` opts in
  (F-198).
- Software `DrawImage` with full UVs draws from a cached decoded pixmap
  (16 entries / 64 MiB per backend, LRU) instead of cloning the image
  store's RGBA buffer each frame; the store still validates the handle,
  so unregistered and evicted images are still reported as dropped.
  UV crops and mipmap prefiltering build a per-draw pixmap (F-197).
- Software `FrameTiming` microsecond fields (`rect_us`, `border_us`,
  `text_shape_us`, `swash_us`, `blit_us`) are zero unless profiling is
  enabled (F-196). Counters such as `glyph_count`, cache hits, and image
  drops stay live; only the per-draw clock reads are opt-in.
- Vulkan and WebGPU now accept up to 255 nested clip paths instead of 8
  (`D24S8` stencil counter: 0 = no clip). Deeper paths are still ignored
  with one warning and the frame continues; OpenGL/software behavior is
  unchanged. The declared limit in `RenderCommand::SetClipPath` rustdoc
  and README was corrected, along with the stale 4/6 layer-limit text.
- Image decoding (B-006): one decoded image now defaults to 48 MP and
  64 MiB (was 16 MP / 32 MiB). Both ceilings are configurable at runtime
  through `BITRAS_MAX_IMAGE_PIXELS` / `BITRAS_MAX_IMAGE_BYTES` (positive
  values only; empty/zero/junk falls back to the default). The
  `Handle::Path` reader uses the same byte cap (was a separate 8 MiB
  limit), so a photo passed by path is not rejected by a stricter
  secondary ceiling.
- A decode failure is now reported once per handle with its reason
  (byte cap, pixel cap with the declared dimensions, unsupported format,
  or corrupt/truncated container) instead of a single generic warning;
  `load_image` errors carry the reason in their message.
- **Breaking:** `bitras_core::image_store::register_image` now returns
  `Result<u64, ImageStoreError>` and is `#[must_use]`. Invalid
  dimensions, a non-RGBA8-length buffer and an image larger than the
  store budget are reported instead of returning an ID that silently
  missed on lookup. Callers usually add `.expect(...)`/`.ok()?`; the
  iced integration logs one warning and drops the image.
- `bitras-animation`, `bitras-animation-bitras` and
  `bitras-animation-lottie` are now `0.3.3` (were `0.3.0`), matching the
  rest of the workspace for the staged publish.

### Added
- `PathStroke::miter_limit` and `scene::DEFAULT_MITER_LIMIT` (4.0), plus
  `SvgShape`/`SvgPrimitive::miter_limit`: miter joins now honor
  `stroke-miterlimit` (values below 1 or non-finite inherit the default)
  instead of a hardcoded limit of 4. `tessellate::stroke_triangles` and
  `tessellate::stroke_outline_path` take the limit as an explicit
  parameter after `join` (F-207, eval D-09).
- `SoftwareBackend::set_banding` / `banding` (F-198): parallel banding is
  opt-in, and `BITRAS_BANDING=1` enables it at construction. It replays
  the command stream per band on cold backends, so it is off by default.
- `SoftwareBackend::set_profiling` / `profiling` (F-196): per-command
  `FrameTiming` microseconds are opt-in; `BITRAS_PROFILE=1` enables them
  at construction. Counters stay live either way.
- `BitrasRenderer::try_screenshot` and `BitrasCompositor::try_screenshot`
  return `Result<Vec<u8>, ScreenshotError>`, so an unavailable offscreen
  backend, a failed readback, or a PNG encode failure is a typed error
  instead of an empty vector. The iced trait methods (`Headless::screenshot`
  and `compositor::Renderer::screenshot`) keep their `Vec<u8>` signature,
  delegate to these methods, and log the reason before returning empty.
- `bitras_iced::take_image_failures()` drains `ImageFailure { handle,
  source, reason }` entries for images dropped since the last call,
  deduplicated once per handle and capped at 128 entries. This gives the
  application a programmatic channel alongside the existing `BITRAS_LOG`
  warning (B-006).
- WebP image decoding in the iced integration (B-006): lossy, lossless
  and alpha; the first frame of an animation. `.webp` icon paths and
  WebP bytes embedded in SVG documents decode through the same path
  (pure-Rust `image-webp` 0.2, MSRV 1.80).
- Adoption docs (B-015): a complete iced 0.15 application example
  (`integration/iced/examples/iced_app.rs`, with a CI `--smoke` mode)
  and `docs/iced-0.15-guide.md`, covering the consumer `Cargo.toml`,
  the mandatory cosmic-text patch, backend selection, and the migration
  from iced 0.14/`iced_tiny_skia`.
- `bitras_core::image_store::ImageScope` (RAII owner; `register`, `clear`,
  `len`) and `clear_image_store()` for a whole-store reset. The iced
  renderer and each cached SVG document own a scope, so teardown releases
  their pixels immediately instead of waiting for global LRU eviction.
- `bitras_core::api` now re-exports the scene building blocks
  (`RectNode`, `TextNode`, `ImageNode`, `SvgNode`, `PathNode`, `Fill`,
  `BlendMode`, `TextDirection`, `ClipRule`, `Material`, `Shadow`), the
  gradient types, stroke/dash contracts, and `SvgDocument`/`SvgError`/
  `MAX_SVG_BYTES`. The module documents an additive-within-minor SemVer
  policy.
- `bitras_fonts::FontBudget` (per-font, total and entry ceilings),
  `set_font_budget`, `font_budget`, and `FontLoadError`
  (`TooLarge`/`EntryLimit`/`BudgetExceeded`). The defaults accept a
  20-26MB CJK face; a 65th font or an oversized payload is an explicit
  error instead of a silent drop.

### Changed
- **Breaking (B6#16):** `bitras_core::scene::FilterGraph` gains
  `primitive_units_object_bounding_box: bool` (SVG `primitiveUnits`:
  `false` = `userSpaceOnUse` default; `true` = `objectBoundingBox`).
  Primitive subregion resolution and split emission follow it instead
  of `filterUnits`; userSpaceOnUse percentages in filter/mask/pattern
  regions resolve against the document viewport. Struct literals must
  initialize the new field.
- `bitras_fonts::load_font_data` and `bitras_iced::font::load_font_data`
  now return `Result<(), FontLoadError>` (duplicates are `Ok`, rejected
  payloads are logged with size and reason). Callers that ignore the
  result still get the log line, not silence.
- After box initialization the deferred queue is moved into fontdb and
  freed; dedup keeps 64-bit fingerprints only (previous behaviour kept
  a full copy of every embedded font for the process lifetime).
- SVG documents up to the parser limit (4MiB) are now cached; the cache
  budget is 16MiB total. Parsing runs on one persistent 64MiB-stack
  worker instead of spawning a thread per document, so cache misses no
  longer pay thread creation (and documents between 1 and 4MiB are no
  longer re-parsed on every frame).
- Backend selection follows iced's standard auto contract: an explicit
  `backend` argument wins, then `BITRAS_BACKEND`, otherwise a display
  server auto-selects the compiled GPU backend (OpenGL first, then
  Vulkan) and falls back to software with a logged reason. Builds with
  `--features opengl`/`vulkan` no longer stay on software unless the
  environment variable is set. The chosen backend is logged at startup.
- `BITRAS_BACKEND=software` is now a recognised explicit choice (and no
  longer logged as an unknown backend).

- `bitras-tray` default `TrayConfig` identity is now neutral
  (`bitras-tray` / `Bitras` / `bitras`) instead of the previous
  a private consumer's product and app-id defaults. Set the
  fields explicitly to brand a tray service (eval 2026-12-14 #7).
### Fixed
- OpenGL: masked arithmetic layers now apply the arithmetic kernel with
  the mask scaling the source (the previous fallback was SourceOver),
  and nested arithmetic composites into the parent layer target rather
  than the main framebuffer (F-203, eval D-35/F-096).
- OpenGL: drop shadows inside isolated layers, named surfaces and masks
  now composite into the current target instead of the main
  framebuffer, so layer opacity/isolation applies to the shadow
  (F-204).
- OpenGL: glass panels and drop shadows whose padded blur region is
  larger than 4096px now blur a downscaled copy and upsample it in the
  composite, keeping the screen-space radius, corner mask and fresnel;
  the previous tint-only overlay and hard-rect-with-fabricated-alpha
  fallbacks are gone (F-205, eval D-34).
- Stroke miter joins honor `PathStroke::miter_limit` / `stroke-miterlimit`
  in every backend (core tessellator, tiny-skia software stroking, and the
  GL/Vulkan/WebGPU SVG paths) instead of the fixed limit of 4; invalid
  limits fall back to 4 (F-207, eval D-09).
- Stroked round caps, joins and zero-length round dots now derive their
  segment count from the arc radius and a 0.25px sagitta budget instead
  of a fixed 12-gon / 15-degree step (F-206, eval D-08; internal
  tessellation change, no API additions).
- `svg::Handle::from_path` (iced's standard `Svg::from_path`) now reads
  the application-supplied file, bounded by the 4MiB parser cap, instead
  of measuring 100x100 and drawing nothing. External references inside
  SVG documents remain unfetched. A missing/unreadable file still
  degrades to 100x100 but logs one clear warning.
- PNG/JPEG images honour EXIF `Orientation` (1..8) for both in-memory
  and path handles, so phone photos are no longer sideways. A broken
  EXIF block is ignored rather than failing the image.
- Animated GIF/APNG decoding is capped at 128MiB of composited RGBA
  frames. Longer/huger animations are truncated (with one logged
  warning) instead of allocating up to ~4GiB for one image.
- Screenshots on an OpenGL backend now render through an offscreen
  surface over the live EGL context instead of returning an empty
  buffer. If the offscreen surface cannot be created, one explicit
  warning is logged (the iced trait can only report failure as an empty
  `Vec`). On GPU-only builds `Renderer::screenshot` logs that it needs
  the `software` feature or the compositor path.

- SVG parsing (eval #4): input that is not an XML document, has
  no `<svg>` root, or leaves the root unclosed now fails with
  `SvgError::InvalidFormat` instead of parsing as an empty
  document. Valid documents (closed or self-closing root)
  are unaffected.
- `bitras_fonts::load_font_data` rejects payloads that parse
  as no font face (empty/garbage bytes) with the new
  `FontLoadError::InvalidFontData { size }` instead of
  accepting them silently (eval #9). Budget errors
  (`TooLarge`/`EntryLimit`/`BudgetExceeded`) keep precedence.
## v0.3.3 (2026-12-14)

### Changed
- `BITRAS_GPU_PRESENT` and `BITRAS_VULKAN_PRESENT` are now
  explicit-enable allowlists: only `1`/`true`/`on`/`yes` enable
  the GPU present path when the variable is set; any other value
  (including `0`/`false`/`off`/`no` and unrecognised strings)
  keeps the copy path. An unset variable still defaults to on.
  The X11/Wayland gate examples mirror this contract.
- A softbuffer context/surface failure no longer aborts Vulkan
  compositor init; the Vulkan WSI present path continues without
  the copy fallback (OpenGL already behaved this way). Other
  backends keep the hard init failure.

### Fixed
- HiDPI screenshots (`BitrasRenderer::screenshot`) now scale the
  command stream by the window scale factor, so logical scene
  units fill the physical image instead of its top-left quadrant.
- OpenGL scissor intersection no longer grows a negative-origin
  damage/clip box: the origin is left for GL to clip and only the
  extent is clamped.
- Vulkan mono and colour atlas uploads share one staging offset,
  so a frame that updates both atlases can no longer corrupt the
  mono glyph data.
- SVG CDATA content stays literal through entity decoding.
- Gradient strokes fall back to the solid first-stop stroke when
  the gradient cannot be resolved.
- OpenGL present reports a failed default-framebuffer blit, and a
  successful EGL swap resets the failure budget.
- Self-intersecting contour splitting is budgeted, bounding the
  worst-case quadratic scan.

## v0.3.2 (2026-12-13)

### Changed
- OpenGL clip handling is now hybrid (stage-1, benchmarks in
  F-155 pending for deeper stages): forward axis-aligned rect
  clips render through the hardware scissor with CPU-computed
  intersection (libGDX/Godot/femtovg pattern) and no longer
  consume stencil bits -- rect nesting is no longer capped at
  8. Path clips (curves, rounded, transformed) keep the
  stencil stack with its existing depth-8 limit and warning.
  Pixel-identical for rect clips at integer coordinates;
  fractional rect edges scissor at pixel centers
  (floor/ceil), matching stencil coverage.

## v0.3.1 (2026-12-13)

Cosmic-text unification adopted standalone (D-021, downstream
proof in a host app): `third_party/iced_graphics`,
`third_party/iced_tiny_skia`, and `third_party/cryoglyph` are
vendored at 0.14.0/0.1.0 with their cosmic-text dependency
repointed to the vendored 0.19 by path, wired through the
workspace-root `[patch.crates-io]`. The shipped lock now
resolves exactly one cosmic-text (0.19.0); the former
"0.15 downstream necessity" limitation is resolved for
workspace consumers (standalone per-crate builds without the
root patch still resolve transitive 0.15 via iced 0.14).
Vendored `iced_graphics` additionally shapes buffers
explicitly (`shape_until_scroll` in `text::align` and editor
construction), matching 0.15's eager-shaping semantics under
0.19's deferred model. Full method:
`docs/cosmic-text-unification.md`. No public API changes.

## v0.3.0 (2026-12-13)

Feature round from the verified-remainder research (tiny-skia,
glifo, ash frames-in-flight patterns). Library crates are 0.3.0;
the animation family keeps its own 0.3.0 line.

### Added
- `bitras_core::tessellate::stroke_outline_path(...)`: filled
  stroke outline (tiny-skia pattern), used to render SVG
  gradient strokes as gradient fills clipped to the outline on
  every backend. Solid strokes are unchanged.
- Colour glyphs (COLRv1/CBDT/PNG bitmaps) now paint their own
  RGBA colours on OpenGL, Vulkan, and WebGPU via separate
  straight-alpha atlases (previously alpha-extracted
  monochrome silhouettes tinted by the run colour).

### Changed
- Vulkan isolated-layer targets beyond slot 3 are now a lazy
  pool (cap 4 -> 16, like WebGPU); descriptor sets for pooled
  targets are allocated on demand from the main pool.
- `rust-version` corrected 1.87 -> **1.90**: the declared floor
  was derived from our own API usage, but the dependency tree
  (`ordered-float 5.5`, `image 0.25.10`, `cosmic-text 0.19`,
  `smol_str 0.3.6`) requires 1.90. Verified by building with
  both 1.87 (fails on deps) and 1.90 (passes); CI gains an
  `msrv` job pinned to 1.90.

### Known limitations (unchanged)
- Vulkan still fence-waits per frame: the backend's synchronous
  readback contract (`copy_framebuffer` right after execute)
  makes frames-in-flight ineffective until a WSI present path
  exists; revisited then.
- GL clip depth 8 (stencil bits); gradient strokes on the iced
  canvas API still fall back to a solid first-stop colour
  (SVG document strokes render real gradients).
- cosmic-text: Bitras direct dependencies standardize on the
  vendored 0.19 line only; the 0.15 copy in the tree is a
  downstream necessity (the host app's pinned iced 0.14 pulls it
  transitively) and clears when that consumer upgrades.
- Software-raster speed vs vello_cpu measured but not closed
  (796/1099us vs 396/442us raster on the pinned host).

## v0.2.9 (2026-12-13)

Second adversarial-audit remainder pass (all claims re-verified
by probe before fixing). Library crates are 0.2.9; the
animation family keeps its 0.3.0 line.

### Added
- `bitras_core::color::resample_stops(stops, max)` and
  `bitras_core::tessellate::split_self_intersecting(contours)`.
- CDATA section support in SVG text, `<style>`, and element
  streams.
- `rust-version = "1.87"` declared on every first-party crate
  (derived floor from `usize::is_multiple_of`; not yet
  older-toolchain verified).

### Changed
- Text with a transparent base colour survives when spans, a
  gradient fill, or a pattern fill carry visible paint
  (optimizer + command encoder culling fixes).
- Over-cap gradient stops are resampled (ends preserved)
  instead of truncating the tail.
- Self-intersecting contours are split at crossings before
  classification on Vulkan/WebGPU (bowtie fills again);
  `classify_fill` itself is ~15x faster on many-contour paths
  (bbox rejection + memoized depth/winding).
- SVG documents without `<style>` rules skip ancestor-chain
  tracking (~4x faster `<use>`-heavy parses); `<use>`
  instantiations are budgeted (50k) against amplification.
- SVG caps raised: group depth 32 -> 128, input bytes
  1 MiB -> 4 MiB (whole-document failure semantics unchanged).
- Vulkan/WebGPU glyph atlas cap 1024^2 -> 2048^2 (GL parity);
  Vulkan gains a shared pipeline cache and a 32-set descriptor
  pool; WebGPU layer nesting cap 6 -> 16.
- CI gains a `gpu-backends` job running the three GPU suites
  on llvmpipe/lavapipe with `BITRAS_STRICT_GPU_TESTS=1`.

### Known limitations (unchanged, documented)
- Colour glyphs render as monochrome silhouettes on GPU
  backends (alpha extraction; software keeps RGBA).
- Gradient strokes paint via first-stop/fallback solid colour
  (no gradient-stroke rasterizer yet).
- Vulkan fence-waits every frame; layer caps Vulkan 4 /
  WebGPU 16; GL clip depth 8 (stencil bits).
- cosmic-text dual builds (0.15 transitive via iced + vendored
  0.19) pending an iced upgrade.

## v0.2.8 (2026-12-13)

Audit-remainder fixes (D-10, D-03/D-06/D-15/D-17/D-43/D-48
partials). Library crates are 0.2.8; the animation family keeps
its 0.3.0 line.

### Added
- `FontFeature::try_new` / `try_enable` / `try_disable` and
  `FontVariation::try_new`: non-panicking constructors for
  untrusted tags/values. `new` keeps its documented panic.
- `bitras_core::tessellate::adaptive_conic_steps(p0, c, p1, w, tol)`
  (weight-aware; `w = 1` matches the quadratic deviation).
- `SvgShape::stroke_gradient`: the gradient referenced by
  `stroke="url(#..)"`, preserved at parse time (solid painters
  use `stroke`, which now carries the explicit fallback paint
  or the gradient's first stop instead of `None`).

### Changed
- Zero-length linear gradients paint nothing in both the mesh
  and sampling paths (was: flat first-stop colour).
- Occlusion culling is blur-aware: blurred occluders cull only
  inside their opaque interior, blurred victims only when their
  expanded halo is contained (was: never cull either side).
- The iced compositor no longer `expect`-panics on softbuffer
  surface creation/resize (failures report `Lost`), and a
  softbuffer context failure no longer aborts OpenGL backend
  creation (EGL present still works; copy fallback reports
  `Lost`). Software/Vulkan/WebGPU keep the hard error.
- Lottie lenient morph also normalizes closedness changes (to
  the first keyframe's) at a common vertex count; strict
  remains the default.
- SVG tag scanning is quote-aware (`>` inside attribute values
  no longer truncates tags) and `&nbsp;` decodes to U+00A0.
  `SvgDocument::parse` runs on a large-stack worker so the
  group-depth cap (32) always triggers instead of overflowing.

## v0.2.7 (2026-12-13)

Engine release: the animation v0.3 line (Lottie L0-L2, Mixer,
springs, lenient morph), performance-plan counters/LRU/selectors
(F-145), differential goldens and SIMD (F-146), the adversarial
review fixes (F-149/F-150), and F-151 EGL window-surface present
with live X11 and Wayland gates (Weston, Sway, GNOME, KDE).

Library crates (`bitras-core`, `bitras-fonts`, `bitras-software`,
`bitras-opengl`, `bitras-vulkan`, `bitras-webgpu`, `bitras-iced`,
`bitras-layer-shell`, `bitras-tray`) are 0.2.7. The animation
family (`bitras-animation`, `bitras-animation-bitras`,
`bitras-animation-lottie`) keeps its own 0.3.0 line.

## Unreleased (F-151: EGL window-surface present, 2026-12-13)

### Added
- `BackendSurface::blit_to_default_framebuffer(width, height) -> bool`
  (default `false`; OpenGL blits its frame FBO into FBO 0).
- `BitrasCompositor::last_frame_stats() -> Option<&FrameStats>`,
  so gates and tests can assert the present path without parsing
  `[prof]` output.
- `BitrasCompositor::gpu_present_capable() -> bool` behind the
  `opengl` feature: whether an EGL window surface can be created
  for this host at all.
- `FrameStats::present_path: &'static str` with `"egl"`, `"copy"`,
  or `"skipped"`.
- `integration/iced/examples/egl_present_x11.rs` and
  `egl_present_wayland.rs` as live gates for window-surface
  present (feature `opengl`).

### Changed
- EGL window present is the default when the `opengl` feature is
  active (X11, Weston, Sway, GNOME, and KDE gates passed);
  `BITRAS_GPU_PRESENT=0` (also `false`/`off`/`no`) keeps the
  softbuffer copy path for diagnostics.
- OpenGL compositor creation now receives the compatible window
  and `Settings::vsync`; the EGL host is shared through `Rc`, and
  each `BitrasSurface` owns its own lazily created EGL window
  surface.
- `FrameStats.readback_us` and `FrameStats.pixels_copied` are 0
  when `present_path == "egl"` (previously every drawn frame
  reported a full-surface readback).
- EGL platform selection uses `eglGetPlatformDisplay` (X11,
  XCB, Wayland) with `eglGetDisplay` fallback; configs require
  window and pbuffer support and are validated with a probe
  window surface.
- WebGPU pipeline creation prefers `HighPerformance`; the
  software adapter is forced only by `BITRAS_WGPU_ADAPTER=cpu`
  (also `fallback`/`software`/`llvmpipe`) or when no hardware
  adapter exists.

### Fixed
- Frames no longer need a GPU->CPU readback to reach the window
  when EGL present is available; any failure falls back to the
  softbuffer copy path in the same frame, and window present is
  disabled after 3 consecutive failures.
- X11 EGL surfaces are recreated on resize (llvmpipe reported the
  stale 480x320 size after `XResizeWindow`); Wayland resizes use
  `wl_egl_window_resize`.
- WebGPU no longer forces the software adapter on every desktop.

## Unreleased (F-160: OpenGL exact path clips, unbounded nesting, 2026-12-14)

### Changed
- OpenGL path clips now use one stencil clip bit (`0x80`) plus seven
  winding bits (femtovg-style) instead of one bit per nesting level.
  NonZero and EvenOdd clips are exact at **any** depth: the 8-level
  cap and the depth-8 bbox approximation are gone. Only forward
  axis-aligned single-ring rectangles keep the hardware-scissor fast
  path (unchanged pixel behavior at integer coordinates).
- Filled paths under an active clip share the same winding field, so
  holes and self-intersections are exact at depth too; the earcut
  fallback used when stencil bits ran out is removed.
- Vulkan and WebGPU keep their declared 8-level clip cap (Vulkan
  `clip_depth >= 8` warning path unchanged); the software backend
  keeps its uncapped mask intersection.

### Performance (clip_bench_deep_nesting, 320x240, median, non-pinned)
- `ellipse8`: 384us -> ~460us (exact resolve plus winding cleanup per
  level), `ellipse16`: ~850us exact vs 246us for the old capped
  approximation, `rect16` ~80-160us (scissor fast path), `noclip`
  47us. Exactness replaces the bbox approximation; 16 exact levels
  stay cheaper than two 8-level stacks would extrapolate.

## Unreleased (F-159: Vulkan WSI live gates on GNOME/KDE, default on, 2026-12-14)

### Changed
- Vulkan WSI present is now **on by default** (`bitras-iced`
  `vulkan` feature). `BITRAS_VULKAN_PRESENT=0` / `false` / `off` /
  `no` keeps the softbuffer copy path; unset means Vulkan when
  the backend reports WSI capability. Unsupported hosts still
  fall back to copy in the same frame, and WSI disables itself
  after 3 consecutive failures.
- `vulkan_present_x11` / `vulkan_present_wayland` expect the
  Vulkan path when the variable is unset, matching the
  compositor default; the gates keep setting it explicitly.

## v0.3.3 (2026-12-14)

### Added
- `BackendSurface::attach_window_surface(&NativeWindowHandles) -> bool`,
  `window_present_capable() -> bool`, and
  `present_to_window(width, height) -> bool` (all default `false`),
  plus the platform-neutral `NativeWindowHandles` /
  `NativeWindowPlatform` types in `bitras_core::backend`.
- Vulkan WSI present: with `BITRAS_VULKAN_PRESENT=1`, the Vulkan
  compositor attaches the window surface (Xlib/XCB/Wayland) and
  presents via swapchain (RGBA raw copy, BGRA converting blit),
  `FrameStats.present_path == "vulkan"` with zero readback.
  Failures fall back to the softbuffer copy path in the same
  frame; WSI disables after 3 consecutive failures.
- Live gates `vulkan_present_x11` and `vulkan_present_wayland`
  (feature `vulkan`), mirroring the EGL harnesses.
- Vulkan frames-in-flight: the scene fence is waited at the start
  of the next frame (retire), not at submit; readback publishes
  at retire or on demand (`pixels()`/copy paths wait on demand).

### Changed
- `BitrasCompositor::gpu_present_capable()` also reports Vulkan
  WSI capability when the `vulkan` feature is compiled in.
- `FrameStats.present_path` gains the `"vulkan"` value.
- Vulkan device pick prefers discrete GPUs offering
  `VK_KHR_swapchain`; instance/device creation enables WSI
  extensions only when the loader/device reports them.

## Unreleased (F-150d: adaptive flattening, 2026-12-12)

### Changed
- Curve flattening is now adaptive at 0.25px tolerance
  (`FLATTEN_TOLERANCE`, `adaptive_quad_steps` /
  `adaptive_cubic_steps` in `bitras_core::tessellate`) instead
  of fixed 8/12 steps. Polyline point counts change; geometry
  stays within tolerance at any scale. Conic segments keep
  fixed rational sampling.

## Unreleased (F-150: adversarial-audit defect fixes, 2026-12-12)

### Fixed
- Software backend: inverse fills respect the active clip,
  empty forward clips fail closed, layer/mask pop mismatch on
  allocation failure fixed, layer composites are clipped,
  resize resets layer/damage state.
- iced: `Headless::screenshot` returns a real rendered PNG;
  canvas gradient strokes fall back to their first stop color;
  screenshot auto-exit reports write failure via exit code 1.

## Unreleased (F-149: dasharray test + image counter wiring, 2026-12-12)

### Fixed
- `core` image store exposes `registrations_total()` /
  `store_evictions_total()`; software/OpenGL `FrameTiming` now
  reports per-frame `registrations`/`store_evictions` deltas,
  carried into iced `FrameStats`. No API removals.

## Unreleased (F-147: lenient morph option + decision protocol, 2026-12-12)

### Added
- `bitras_animation_lottie::CompileOptions` and
  `compile_lottie_with_options`: `lenient_morph: true`
  resamples vertex-count-changing morphs instead of failing
  with `UnsupportedMorph` (reported in the compile Report).
  `compile_lottie` is unchanged (strict default). (v0.2.8:
  lenient mode also normalizes closedness changes.)

## Unreleased (F-146c: adversarial-audit quick fixes, 2026-12-12)

### Fixed
- SVG path parser: implicit command repetition for all
  commands, smooth `S`/`T` curves, elliptical `A` arcs
  (spec conversion to cubics); unknown command letters now
  drop the path instead of being silently skipped.
- SVG colors: full CSS named-color table (was 8 names),
  case-insensitive names, `#RGBA`, `rgb()` percentages.
- `parse_length`: absolute units (in/cm/mm/pt/pc) convert at
  96dpi instead of being stripped; unknown units rejected.
- `ellipsize_line` Start mode no longer panics when a single
  glyph exceeds the available width.
- `AnimationPlayer::advance`: overflowing dt*speed clamps to
  the duration instead of poisoning time with NaN.
- `FontVariation` Hash normalized for -0.0 (Eq/Hash contract).

## Unreleased (F-146: differential goldens + simd feature, 2026-12-12)

### Added
- Core feature `simd`: optional fearless_simd 1.3 flattening
  (bit-identical to scalar; measured 1.34x on the flatten bench).
  Default build unchanged and dependency-free.
- Software golden tests now compare decoded pixels with a
  +/-1/channel tolerance instead of exact PNG bytes (test-only).

## Unreleased (F-145d: svg-selectors feature, 2026-12-12)

### Added
- Core feature `svg-selectors`: full CSS selector engine via
  Servo `selectors` 0.39 (attribute selectors, `+`/`~` sibling
  combinators, structural pseudo-classes, `:not()`/`:is()`/
  `:where()`, crate-accurate specificity). Default build is
  unchanged and dependency-free (legacy subset matcher).
  Selectors needing following siblings/children (`:last-child`,
  `:nth-last-*`, `:only-child`, `:has()`, pseudo-elements) are
  rejected and fall back to the legacy matcher.

## Unreleased (F-145: perf-plan counters + LRU eviction, 2026-12-12)

### Added
- `FrameTiming` counters: `build_us`, `layout_us`, `present_us`,
  `readback_us`, `shape_calls`, `shape_hits`, `layout_calls`,
  `layout_hits`, `raster_calls`, `blit_calls`, `atlas_drops`,
  `cache_evictions`, `texture_uploads`, `upload_bytes`,
  `decode_us`, `registrations`, `store_evictions` (all default 0;
  additive fields, pre-1.0 note).
- Software/GL caches evict least-recently-used entries under byte
  budgets instead of flushing whole maps on overflow. GL glyph
  atlas now caps at 2048^2 with frame-boundary repack and counted
  drops (behavioral change: glyphs that previously grew the atlas
  to 4096 may drop for one frame, then recover after repack).

## Unreleased (F-144: gap fixes + interactive spring driver, 2026-12-12)

### Added
- `SpringDriver` / `SpringDriver2` (stateful interactive
  springs with velocity-preserving retargeting) and
  `BakeError::InvalidValue`.
- Lottie compiler honesty fixes: polystar roundness and
  per-layer visibility windows are reported; expression-only
  properties are skipped with a report entry instead of
  failing compilation.

## Unreleased (F-143: closure pass + 0.3.0 cut, 2026-12-12)

### Added
- `Transform::{skew, skew_axis}` and
  `Property::{Skew, SkewAxis}` (radians; Lottie `sk`/`sa`).
  Pre-1.0 API addition; old serde JSON still reads (default 0).
- Lottie compiler: trim paths (static paths, dense baking),
  polystar shapes, animated rc/el/sr, Text/Image/Solid layers,
  and Precomp recursion with cycle protection. Masks, mattes,
  layer effects, and non-trim shape modifiers are reported
  unsupported.
- Release cut: `bitras-animation` and `bitras-animation-bitras`
  are now version 0.3.0 (F-136..F-142 included);
  `bitras-animation-lottie` debuts at 0.1.0. Pushing pending
  (no git remote configured).

## Unreleased (F-142: animation Mixer, 2026-12-12)

### Added
- `bitras_animation::Mixer` with `Mixer::blend` /
  `Mixer::additive` / `Mixer::new`, `MixMode` and `MixError`:
  mixes several structurally identical validated animations on
  local values before composition. `mixer.validated()` returns
  the first source for adapters (`build_scene`).
- `Evaluator::evaluate` behavior unchanged (internal split into
  sampling + composition shared with the Mixer).

## Unreleased (F-141: gradient stroke core-blocked, 2026-12-12)

### Notes
- Lottie gradient strokes (`gs`) remain reported-unsupported:
  core `PathStroke` is solid-color only, so no gradient stroke
  can paint end-to-end without a core change (out of scope).
  No API changes in this entry; stroke/parenting behavior is
  now pixel-verified.

## Unreleased (F-140: lottie gradient fills, 2026-12-12)

### Added
- Lottie compiler: gradient fill items (`gf`, linear and radial)
  compile to `FillGradient` tracks (static gradients as
  single-frame tracks). Misaligned keyframe times across
  gradient sub-properties are an explicit compile error.

## Unreleased (F-139: lottie real-file spike hardening, 2026-12-12)

### Added
- Lottie compiler: static `rc`/`el` shape items, bare-scalar
  static properties (`"k": 90`), and 3-component value samples
  (z projected to 2D with a report entry when nonzero).
  Group-transform skew (`sk`/`sa`) remains reported-unsupported.
- `lottie_report` example driver in `bitras-animation-lottie`
  for diagnostics on arbitrary files.

## Unreleased (F-138: bitras-animation v0.3 authoring, 2026-12-12)

### Added
- `bitras_animation::authoring`: `SpringBake` / `SpringParams` /
  `BakeError` -- bake a spring response into ordinary linear
  keyframe tracks at authoring time (deterministic RK4, epsilon
  adaptive sampling, exact endpoints, `NotSettled` refusal).
  No IR variant changes; `Interpolation` unchanged.
- New workspace crate `bitras-animation-lottie`
  (`integration/lottie-bitras`): offline Lottie subset compiler
  (L0/L1, plan sec.19.3) producing a `ValidatedAnimation` plus a
  diagnostic `Report`; vertex-count morph changes fail with
  `CompileError::UnsupportedMorph`. Runtime crates gain no new
  dependencies; this crate depends on `serde_json` only.

## Unreleased (F-137: bitras-animation v0.2, 2026-12-12)

### Added
- `Property::{Path, FillGradient, ClipRect}` with `AnimValue::{Path, Gradient, Rect}`
  (Path/Gradient already existed as values; tracks now evaluate).
  Successive keyframes must be topologically compatible or
  validation fails (`TopologyIncompatible`).
- `EvaluatedScene.path_buffer` + `NodeOverrides.path`
  (`PathBufferRange`), `NodeOverrides.fill_gradient` and
  `NodeOverrides.clip`; `SceneNode.clip` base field (serde-default).
  `NodeOverrides`/`NodeState` are no longer `Copy` (pre-1.0).

## Unreleased (F-136: bitras-animation v0.1, 2026-12-12)

### Added
- New workspace crates: `bitras-animation` (deterministic animation
  IR: scene graph with dense `NodeId`s, keyframe `Track`s over
  `Property`, one-time `ValidatedAnimation` validation, preallocating
  `Evaluator` producing flat world-transform/effective-opacity state,
  `AnimationPlayer` clock; `no_std + alloc`, zero default deps,
  optional `serde` feature) and `bitras-animation-bitras`
  (`build_scene(validated, evaluated, resolve_image, resolve_font)`
  -> `bitras_core::scene::Scene`, pure per frame).
- No existing public API changed; `bitras-core` untouched. Text and
  Image adapter output is construction-tested only in v0.1 (core
  renders those kinds as projected AABBs); the Shape path is
  pixel-verified through the software backend.

## Unreleased (F-134: critical review fixes, 2026-12-11)

### Fixed
- Vulkan/WebGPU: clip nesting deeper than 8 no longer
  aborts the frame -- deeper clips are ignored (warned
  once), matching OpenGL.
- OpenGL: masked separable blends composite through the
  sep shader with mask multiply (were silently SourceOver);
  masked arithmetic warns once on fallback.
- OpenGL glass: 4096px fallback threshold now applies to
  the unpadded region.
- bitras-iced zero-backend error lists `webgpu` (valid).
- bitras-vulkan/-webgpu gain the svg-* feature forwarding
  software/opengl already had; Vulkan naga unified to 31.

## Unreleased (F-132: percent dash lengths, 2026-12-11)

### Changed (SVG subset)
- `stroke-dasharray` percentages resolve against the
  normalized viewBox diagonal.

## Unreleased (F-131: SVG textPath, 2026-12-11)

### Added
- `RenderCommand::DrawTextRunOnPath { text, rect, font,
  font_size, color, path, start_offset }` and SVG
  `<textPath>` parsing (`href`, `startOffset` px/%;
  `side` treated as left). Glyphs are placed by arc length
  rotated to the local tangent on all backends.

## Unreleased (F-130: CSS combinators, 2026-12-11)

### Changed (SVG CSS subset)
- `<style>` selectors support descendant/child combinators
  and compound selectors (`g > rect.hot`); specificity sums
  across parts. Sibling/pseudo selectors still unsupported.

## Unreleased (F-129: GL multi-atlas, 2026-12-11)

### Changed (backend-internal)
- OpenGL image atlas is a 4-slot LRU pool (was a single
  generation flushed whole when full).

## Unreleased (F-128: COLRv1 color glyphs, 2026-12-11)

### Added
- COLRv1 layered color glyphs render in color on all
  backends via `bitras_fonts::glyph_image` (skrifa paint
  traversal + bounded cache); COLRv0/CBDT and monochrome
  glyphs unchanged.

## Unreleased (F-127: gradient stops 32, 2026-12-11)

### Changed
- `MAX_GRADIENT_STOPS` 16 -> 32 (gradient stop arrays in
  core and the OpenGL shader widened to match).

## Unreleased (F-126: hit testing, 2026-12-11)

### Added
- `tessellate::hit_test_fill(path, x, y, rule)` and
  `tessellate::distance_to_outline(path, x, y)` for
  pixel-perfect shape picking (all four fill rules).

## Unreleased (F-125: non-scaling stroke, 2026-12-11)

### Added
- `PathStroke.non_scaling_stroke: bool` (default false):
  device-pixel stroke width/dash under node transforms and
  DPI scaling. Scaling strokes now follow the node
  transform's average scale in the batcher.

## Unreleased (F-124: named surfaces, 2026-12-11)

### Added
- `RenderCommand::PushSurface { slot }` / `PopSurface` /
  `DrawSurface { slot }`: named-surface rendering used by
  the SVG split for filter graphs (source drawn once,
  nodes compose surfaces). Slots are emitter-owned.
- `DisplacementMap::Surface(u16)`: displacement channels
  sampled from a rendered surface slot (distinct
  `feDisplacementMap in2` now resolves in SVG).

### Changed
- SVG filter chains execute via surfaces (legacy redraw
  expansion kept as fallback for graphs over 15 nodes).

## Unreleased (F-123: custom shaders, 2026-12-11)

### Added
- `RenderCommand::DrawCustomShader { rect, wgsl, uniforms }`:
  user WGSL fragment shader (`fs_main`, rect-local uv,
  binding 0 = 16 uniform floats, premultiplied replace).
  Vulkan/WebGPU/OpenGL execute it via naga-validated
  compilation; software skips (documented). Invalid WGSL
  skips the draw with a warning.

## Unreleased (F-121: font variations, 2026-12-11)

### Added
- `FontVariation { tag: [u8; 4], value: f32 }` +
  `FontDescriptor.variations` / `with_variations()` --
  variation-axis settings applied at rasterization via the
  vendored cosmic-text patch (`third_party/cosmic-text`).
  Shaping advances remain at the default instance.
- cosmic-text is now a path dependency on
  `third_party/cosmic-text` (vendored 0.19.0 + variations
  patch; see its VENDOR.md) instead of the git pin.

## Unreleased (F-120: layer depth raised, 2026-12-11)

### Changed (backend-internal)
- Vulkan isolated-layer nesting cap 3 -> 4 (new l3 slot);
  WebGPU cap 3 -> 6 (dynamic target pool). Deeper nesting
  still draws unisolated with a warning.

## Unreleased (F-119: LRU byte-budgeted caches, 2026-12-11)

### Changed (backend-internal)
- DrawSvg raster/tessellation caches and backdrop glass
  caches are multi-entry LRU with byte budgets (128 MiB
  raster/glass/backdrop, 64 MiB tessellation) instead of
  single-entry or clear-all-at-8 policies.

## Unreleased (F-118: displacement maps, 2026-12-11)

### Added (scene)
- `Displacement.map: Option<DisplacementMap>` +
  `DisplacementMap::Turbulence(Turbulence)` -- displacement
  channels read from a generated turbulence field instead of
  the layer itself. SVG parser resolves `feDisplacementMap`
  `in2` naming a turbulence result; other distinct rendered
  maps remain unresolved pending named surfaces.

### Changed (backend-internal)
- WebGPU layer composites allocate a per-pop uniform buffer
  (shared `blit_ub` aliased nested pops in one submit).

## Unreleased (F-117: GL separable blends, 2026-12-11)

### Changed (backend-internal)
- OpenGL honors separable layer blends (multiply/screen/
  overlay/darken/lighten/color-dodge/color-burn/hard-light/
  soft-light/difference/exclusion/hue/saturation/color/
  luminosity) via dst-copy + sep shader; masked separable
  layers remain SourceOver (documented).

## Unreleased (F-116: filter regions/subregions, 2026-12-11)

### Changed (scene SVG model)
- `SvgShape/SvgGroup.filter_chain` now holds `FilterGraph`
  (`nodes: Vec<FilterNode>` + `region: Option<FilterRegion>`)
  instead of a bare node list.
- `FilterNode` gains `subregion: Option<[f32; 4]>` (primitive
  x/y/width/height in filterUnits space, when all four attrs
  are present).
- New `FilterRegion { x, y, width, height, object_bounding_box }`
  for the `<filter>` effects region; the split clips graph
  results and subregion nodes accordingly.

## Unreleased (F-112: banded software execution, 2026-12-11)

### Added
- `RenderCommand::translate`, `Path2D::translate`,
  `Gradient::translate_geometry` (core, for banding);
  software backend parallel-bands large eligible frames.

## Unreleased (F-111: GL DrawSvg raster cache, 2026-12-11)

### Changed (backend-internal)
- OpenGL caches static DrawSvg rasters (same eligibility as
  software); Vulkan/WebGPU unchanged.

## Unreleased (F-110: GL backdrop blur cache, 2026-12-11)

### Changed (backend-internal)
- OpenGL caches blurred glass/backdrop regions across frames
  (command-prefix hash key); Vulkan/WebGPU unchanged.

## Unreleased (F-114: VK/WG backdrop blur cache, 2026-12-11)

### Changed (backend-internal)
- Vulkan/WebGPU cache blurred backdrops the same way
  (dedicated cache textures); #58 complete everywhere.

## Unreleased (F-115: VK/WG DrawSvg tessellation cache, 2026-12-11)

### Changed (backend-internal)
- Vulkan/WebGPU cache DrawSvg tessellation (exact vertex
  replay keyed by document/rect/rotation/matrix); #53
  complete everywhere.

## Unreleased (F-109: gradient dither flag, 2026-12-11)

### Added
- `dither: bool` on `LinearGradient`/`RadialGradient`/
  `SweepGradient` (+ `Gradient::dither()`), honored on all
  backends (Bayer8, RGB only). Default `false` (unchanged
  output).

## Unreleased (F-108: VK/WG mask style, 2026-12-11)

### Changed
- Vulkan/WebGPU honor `PushLayer.mask_style` (dedicated style
  pipelines); #42 complete on all four backends.

## Unreleased (F-107: GL mask style, 2026-12-11)

### Changed
- OpenGL honors `PushLayer.mask_style` (mode-8 style pass);
  Vulkan/WebGPU remain declared passthrough.

## Unreleased (F-106: named SVG filter graphs, 2026-12-11)

### Changed (scene SVG model)
- `SvgShape/SvgGroup.filter_chain` now holds
  `Vec<FilterNode>` (`prim` + `inputs: Vec<FilterInput>`);
  `FilterPrim::Merge`/`ClipIn` are unit variants and
  `Composite` drops `source_on_top` (operands live on the
  node). New `FilterPrim::Flood` for mid-chain floods.
  Named results, `SourceAlpha`, `feBlend`, and group graphs
  resolve; expansion is budget-capped (24 leaf draws).

## Unreleased (F-105: generic node mask filter, 2026-12-11)

### Added
- `Node.mask_filter: Option<MaskFilter>` (blur + `MaskStyle`)
  applied via isolated layers on all node kinds; software
  backend honors the style, GPU backends pass it through with
  a once-warning (declared). `PushLayer.mask_style` added.

## Unreleased (F-104: pattern affine transform, 2026-12-11)

### Added
- `Fill::Pattern.transform: Option<[f32; 6]>` (SVG matrix
  convention, pattern -> shape-local) and
  `PatternTextFill.transform`; `image_store::pattern_point`
  inverse mapping shared by all backends.

## Unreleased (F-103: pattern text fill, 2026-12-10)

### Added
- `TextNode.pattern_fill: Option<Fill>` (`Fill::Image` /
  `Fill::Pattern` honored) with `DrawTextRun.pattern_fill:
  Option<PatternTextFill>`; `image_store::sample_pattern{,_pixels}`
  shared nearest-texel sampler for all backends.

## Unreleased (F-102: text hinting + font features, 2026-12-10)

### Added
- `TextNode.hinting: TextHinting` (`Default` bit-exact,
  `Metrics` integral advance snapping, `Off` unhinted outlines)
  on all backends; `RenderCommand::DrawTextRun.hinting` and a
  `hinting` parameter on the `draw_text_run*` constructors.
- `FontDescriptor.features: Vec<FontFeature>` (OpenType tags)
  and `FontFeature::{new,enable,disable}` + `with_features`.

## Unreleased (F-101: declared backend limits, 2026-12-10)

### Changed (documentation contract)
- Per-backend limits are now declared in public rustdoc
  (`SetClipPath`, `PushLayer`, `DrawGlass`) and README:
  GL separable blends composite as SourceOver; GPU clip
  nesting caps at 8; Vulkan/WebGPU isolate at most 3 layers;
  GL glass has a 4096px tint-only fallback. Previously silent
  fallbacks now warn once per backend.

## Unreleased (F-100: SVG parser limit failures, 2026-12-10)

### Changed (breaking for over-limit inputs)
- `SvgDocument::parse` now fails with `SvgError::InvalidFormat`
  when any parser limit is exceeded (elements, group depth,
  gradients, definitions, path commands, text-run length)
  instead of silently returning a truncated document.

## Unreleased (F-099: bench-compare vello_cpu 0.4, 2026-12-10)

### Changed (dev harness only, no production API)
- `tools/bench-compare` drives vello_cpu 0.4.0 multithreaded with
  a `vello-full` text mode; perf gate tightened to 1.5x with a
  regenerated baseline and self-built `read-meta`.

## Unreleased (F-098: golden image tests, 2026-12-10)

### Added
- Software golden-image regression tests with stored PNG
  references (`BITRAS_UPDATE_GOLDEN=1` to regenerate).

## Unreleased (F-097: strict GPU test skips, 2026-12-10)

### Changed
- GPU test suites panic on init failure when
  `BITRAS_STRICT_GPU_TESTS` is set (no silent skips); CI scopes
  test steps to non-GPU packages explicitly.

## Unreleased (F-096: feComposite operators, 2026-12-10)

### Added
- `scene::FilterPrim::Composite { blend, source_on_top }` and
  `ClipIn { source_on_top }`: SVG `feComposite` in/out/atop/
  xor/arithmetic resolve in chains (two-operand subset).

## Unreleased (F-095: software raster cache, 2026-12-10)

### Changed
- Software backend caches rasterized SVG documents (integral,
  unrotated, meet-fit, transform-free only); pixel-identical.

## Unreleased (F-094: pattern fill, 2026-12-10)

### Added
- `Fill::Pattern { handle, repeat, filter, tile_scale }`:
  scaled image tiling for rect/path fills (uniform scale
  only; SVG pattern matrices stay document-level).

## Unreleased (F-093: parallel shadow blur, 2026-12-10)

### Changed
- Software separable shadow blur runs row-parallel (>=256k px);
  output bit-identical.

## Unreleased (F-092: input-region helper, 2026-12-10)

### Added
- `core::input_shape::{alpha_runs, merge_vertical_runs,
  input_region_from_alpha}`: opaque rectangles from an alpha
  mask for host input regions (additive, opt-in).

## Unreleased (F-089: wgpu 31 upgrade, 2026-12-10)

### Changed
- `bitras-webgpu` now compiles against wgpu 31.0.1
  (`texture_binding_view_dimension: None` at texture sites).
  No behavior change; iced's pinned wgpu unchanged.

## Unreleased (F-088: animated PNG playback, 2026-12-10)

### Added
- Animated PNGs play through the async decode path (all
  frames composited with blend/dispose ops, <=64 frames).
  Completes #51 (GIF + APNG).

## Unreleased (F-087: SVG text rotation/scale, 2026-12-10)

### Changed
- SVG `<text>` element transforms: anchor fully affine,
  uniform scale sizes glyphs, rotation wraps the run in a
  push-transform (shear/flip degrade to unrotated).

## Unreleased (F-086: image atlas batching, 2026-12-10)

### Changed
- GL/Vulkan/WebGPU pack non-MipMap images into one shared
  2048^2 atlas (fill-once; overflow/MipMap/oversize keep the
  per-image path). Pixel-identical output, fewer binds.

## Unreleased (F-085: parallel software layer passes, 2026-12-10)

### Changed
- Software morphology/convolve/displacement/lighting/
  turbulence/Kawase passes run row-parallel (>=256k px,
  <=8 threads); output bit-identical.

## Unreleased (F-084: SDF text, 2026-12-10)

### Added
- `TextNode.sdf: bool` + `DrawTextRun.sdf` (+ `core::sdf`):
  distance-field glyphs on all four backends (software CPU
  EDT, GL mode 2, VK/WG twin SDF pipelines). Default off.

## Unreleased (F-083: animated GIF playback, 2026-12-10)

### Added
- Animated GIFs play through the async decode path: all
  frames composited (disposal honored, <=64 frames), frame
  picked by elapsed time per draw, looping. APNG remains
  first-frame only.

## Unreleased (F-082: asynchronous image decode, 2026-12-10)

### Changed
- iced `Bytes`/`Path` images decode on background threads
  (<=4 concurrent, sync fallback); first frame draws a 1x1
  transparent placeholder, poll swaps real pixels in.
  `measure_image` never reports placeholder dims.

## Unreleased (F-081: #63 verification, 2026-12-10)

### Changed
- None (verification only): chart/background are library-only
  by design; sparkline end-to-end render test added.

## Unreleased (F-080: software backdrop blur cache, 2026-12-10)

### Changed
- Software backend caches blurred backdrop regions by content
  hash (8 entries): static glass/backdrop content blurs once.
  Pixel-identical output; GPU backends unchanged.

## Unreleased (F-079: SVG split cache, 2026-12-10)

### Changed
- SVG split expansions are cached per thread (16 entries,
  exact rect/rotation/transform keys; tinted docs bypass).
  Pixel-identical output; static SVGs no longer re-split
  every frame.

## Unreleased (F-078: arithmetic blend mode, 2026-12-10)

### Added
- `BlendMode::Arithmetic { k1, k2, k3, k4 }` (skia arithmetic
  blender) on isolated layers, all backends. `BlendMode` no
  longer derives `Eq` (f32 coefficients).

## Unreleased (F-077: bicubic image sampling, 2026-12-10)

### Added
- `ImageFilter::Bicubic` (Catmull-Rom): tiny-skia on software,
  16-tap shader kernel on GL/Vulkan/WebGPU. Completes #48.

## Unreleased (F-076: SVG lighting filters, 2026-12-10)

### Added
- `scene::Lighting` / `LightSource` + `FilterPrim::Lighting` +
  `PushLayer.lighting`: `feDiffuseLighting` /
  `feSpecularLighting` (distant/point/spot) on all backends.
  `core::lighting` holds the shared normal/shading math.

## Unreleased (F-075: image fills, 2026-12-10)

### Added
- `Fill::Image { handle, repeat, filter }`: raster image paint
  for rect and path fills (UV-cell tiling, clipped by the
  region geometry) on all backends.

## Unreleased (F-074: feMerge/feComposite-over, 2026-12-10)

### Added
- `scene::FilterPrim::Merge { source_on_top }`: SVG `feMerge`
  and `feComposite operator="over"` between the previous
  primitive result and SourceGraphic resolve in chains
  (shapes; split double-draws filtered + plain source).

## Unreleased (F-073: gradient text fill, 2026-12-10)

### Added
- `TextNode.gradient_fill: Option<Gradient>` and
  `RenderCommand::DrawTextRun.fill_gradient` (+
  `draw_text_run_gradient`): per-glyph gradient tint sampled
  at glyph centers (rect-local), all backends.

## Unreleased (F-072: image mipmaps, 2026-12-10)

### Added
- `ImageFilter::MipMap` (trilinear minification): full mip
  chains on GL/Vulkan/WebGPU, box prefilter on software.
  `image_store::mip_level_count` / `downscale_rgba8_box` helpers.

## Unreleased (F-071: text embolden, 2026-12-10)

### Added
- `TextNode.embolden: bool` (default false): fake-bold via
  four subpixel stamps under the main run (batcher-level, all
  backends). Advances unchanged.

## Unreleased (F-070: occlusion culling, 2026-12-10)

### Changed
- `Optimizer::optimize` drops nodes fully covered by a later
  opaque square-cornered rect (conservative bounds incl.
  border/shadow extents). Pixel-identical output; fewer
  commands reach the backends.

## Unreleased (F-069: image repeat + nine-slice, 2026-12-10)

### Added
- `ImageNode.repeat: ImageRepeat` (ClampToEdge/Repeat/Mirror)
  and `ImageNode.nine_slice: Option<[f32; 4]>` (source-px
  borders). Both expand in the batcher to per-cell
  `DrawImage { uv_rect }` commands on all backends.
- `RenderCommand::draw_image_uv(...)` constructor; `DrawImage`
  gained a `uv_rect: [f32; 4]` field (full `[0,0,1,1]` default).

## Unreleased (F-068: ordered dithering, 2026-12-10)

### Added
- `core::dither` (Bayer8 ordered dithering): `quantize_channel`,
  `quantize_framebuffer_f32`, `dither_u8_buffer`, and
  `Color::to_rgba8_dithered(x, y)`. Software analytical gradient
  paths now quantize with dithering (alpha stays plain);
  `Color::to_rgba8` unchanged.

## Unreleased (F-067: shadow mask styles, 2026-12-09)

### Added
- `Shadow.style: MaskStyle` (Normal/Outer/Inner/Solid):
  inner/outer glow shadows on all backends; Normal unchanged.

## Unreleased (F-066: ordered filter chains, 2026-12-09)

### Added
- `scene::FilterPrim` + `SvgShape/SvgGroup.filter_chain`:
  multi-layer-primitive filter chains replay in document order
  as nested layers (VK layer depth raised to 3).

## Unreleased (F-065: clip combine operations, 2026-12-09)

### Added
- `ClipCombine::{Intersect, Difference}` on
  `RenderCommand::SetClipPath` (+ `clip_op()` constructor):
  subtract a path from the active clip on all backends.

## Unreleased (F-064: general backdrop filter, 2026-12-09)

### Added
- `RenderCommand::BackdropFilter` / `backdrop_filter()`: blur
  the backdrop behind any rect in place (no tint/fresnel),
  on all backends.

## Unreleased (F-063: inverse fill rules, 2026-12-09)

### Added
- `ClipRule::InverseNonZero` / `InverseEvenOdd` (+ `inverse()` /
  `is_inverse()` / `base()` helpers): complement-of-interior
  fills and clips on all backends.

## Unreleased (F-062: gradient interpolation spaces, 2026-12-09)

### Added
- `InterpSpace` (Srgb/Oklab/Lab/Lch/Hsl/Hwb) on all gradient
  kinds + `core::color_space` conversions; `Gradient::interp_space`
  / `with_interp`.

## Unreleased (F-061: focal radial gradients, 2026-12-09)

### Added
- `RadialGradient.focal_radius` / `focal_center`: two-circle
  (conical) radial gradients on all backends; 0 keeps the
  concentric fill.

## Unreleased (F-060: turbulence + displacement filters, 2026-12-09)

### Added
- `Turbulence`/`Displacement` structs and `PushLayer.turbulence` /
  `PushLayer.displacement`; SVG lone `feTurbulence` /
  `feDisplacementMap` (and chains) on all backends. Lighting
  primitives remain unsupported.

## Unreleased (F-059: premultiplied gradient interpolation, 2026-12-09)

### Changed
- Gradient stops interpolate in premultiplied-alpha space on all
  backends (CSS semantics; translucent ramps change midpoints --
  e.g. red(a=1)->blue(a=0) now passes through half-alpha red).

## Unreleased (F-058: SVG filter chains, 2026-12-09)

### Added
- Chained `<filter>` primitives resolve when at most one is
  layer-affecting (blur/offset/morphology/convolve) and the rest
  are bakeable color-matrix/component-transfer primitives.

## Unreleased (F-057: SVG CSS subset, 2026-12-09)

### Added
- SVG inline `style=""` and `<style>` element rules (tag/class/
  id/universal selectors, specificity + `!important` cascade)
  merge over presentation attributes in the parser.

## Unreleased (F-056: text ellipsize, 2026-12-09)

### Added
- `TextNode.ellipsize: EllipsizeMode` (Off/Start/Middle/End) and
  `DrawTextRun.ellipsize`: overflow truncates with `...` on the
  first line instead of painting past the rect.

## Unreleased (F-055: `feConvolveMatrix` filters, 2026-12-09)

### Added
- `Convolve` kernel struct and `RenderCommand::PushLayer.convolve`;
  SVG lone `feConvolveMatrix` shapes/groups on all backends
  (order capped 5x5, edges clamp).

## Unreleased (F-054: `feMorphology` filters, 2026-12-09)

### Added
- `Morphology { op: MorphOp, radius: [f32; 2] }` and
  `RenderCommand::PushLayer.morphology`; SVG lone `feMorphology`
  shapes/groups erode/dilate on all backends (radius capped 32px).

## Unreleased (F-053: scene-node group opacity layers, 2026-12-09)

### Changed
- The batcher now wraps nodes with `opacity < 1` in isolated
  layers instead of distributing alpha into paints: overlapping
  paints within a node composite against each other first.

## Unreleased (F-052: alpha masks, 2026-12-09)

### Added
- SVG `mask-type="alpha"` resolves and composites by mask alpha
  (was parsed as luminance): `SvgMask.alpha`,
  `RenderCommand::PushMask { alpha }`.

## Unreleased (F-051: text outlines, 2026-12-09)

### Added
- `TextNode.outline: Option<TextOutline>` (`color` + `width`):
  eight offset stamps under the main glyphs on all backends.

## Unreleased (F-050: discrete + sum path effects, 2026-12-09)

### Added
- `tessellate::discrete_path` / `Path2D::discretized(segment_length,
  deviation, seed)` seeded perpendicular displacement, and
  `tessellate::sum_paths` concatenation (Compose = sequential
  application). Completes the #17 effect set.

## Unreleased (F-049: corner path effect, 2026-12-09)

### Added
- `bitras_core::tessellate::corner_path` / `Path2D::corner_rounded
  (radius, threshold_deg)`: round sharp corners with quad arcs.

## Unreleased (F-048: conic path verb, 2026-12-09)

### Added
- `PathCommand::ConicTo` / `Path2D::conic_to(cx, cy, x, y, w)` and
  `geometry::conic_point` rational evaluation; all backends flatten
  conics on their existing curve paths.

## Unreleased (F-047: separate stroke caps, 2026-12-09)

### Changed (breaking)
- `PathStroke.cap` replaced by `cap_start`/`cap_end`;
  `stroke_triangles` takes both. SVG/canvas single-cap sources set
  both ends.

## Unreleased (F-046: trim path effect, 2026-12-09)

### Added
- `bitras_core::tessellate::trim_path` / `Path2D::trimmed(start,
  end)`: cut each subpath to a fraction of its length.

## Unreleased (F-045: sharp text shadows, 2026-12-09)

### Added
- `TextNode.shadow: Option<TextShadow>` (`color` + `offset`): a
  hard-edged offset copy of the glyphs painted under the main run
  on all backends. No blur radius (documented).

## Unreleased (F-044: text letter-spacing, 2026-12-09)

### Added
- `TextNode.letter_spacing` (pixels, default 0) and the matching
  `RenderCommand::DrawTextRun.letter_spacing`: glyph tracking on
  all backends. Node-level only; iced widgets and SVG text runs
  use 0 (no input carries it).

## Unreleased (F-043: hairline strokes, 2026-12-09)

### Changed
- `PathStroke` width exactly `0` now paints a 1-device-pixel
  hairline on every backend (was invisible on GL/Vulkan/WebGPU).

## Unreleased (F-042: `GradientSpread::Decal`, 2026-12-09)

### Added
- `GradientSpread::Decal`: gradients are transparent outside their
  domain (`t` outside `[0, 1]`) on all backends.

## Unreleased (F-041: gradient stop cap 8 -> 16, 2026-12-09)

### Changed
- `MAX_GRADIENT_STOPS` raised from 8 to 16: gradients (including SVG
  ramps) now retain up to 16 stops on every backend.

## Unreleased (F-040: SVG `feComponentTransfer`, 2026-12-09)

### Added
- Lone `feComponentTransfer` shape filters (identity/table/discrete/
  linear/gamma per channel) baked into paints at parse time on all
  backends (documented nonlinear-gradient subset).

## Unreleased (F-039: WebGPU isolated layers, 2026-12-09)

### Behavior
- WebGPU now composites isolated layers for real: group opacity
  applies once at PopLayer, Porter-Duff blend modes are exact,
  separable modes run the W3C shader composite, luminance masks
  multiply, `feGaussianBlur` blurs through the layer (Kawase
  ping-pong), and `feOffset` shifts the composite. The earlier
  alpha-distribution fallback is gone. (F-032-F-036 sections below
  describe the earlier software/GL-only state.)
- Nesting deeper than 2 layers (or a second concurrent mask) falls
  back to direct paint on WebGPU, matching Vulkan.

## Unreleased (F-038: Vulkan isolated layers, 2026-12-09)

### Behavior
- Vulkan now composites isolated layers for real: group opacity
  applies once at PopLayer, Porter-Duff blend modes are exact,
  separable modes run the W3C shader composite, luminance masks
  multiply, `feGaussianBlur` blurs through the layer (Kawase
  ping-pong), and `feOffset` shifts the composite. (F-032-F-036
  sections below describe the earlier software/GL-only state.)
- Nesting deeper than 2 layers (or a second concurrent mask) falls
  back to direct paint on Vulkan.

## Unreleased (F-037: adaptive telemetry, 2026-12-09)

### Added
- `bitras_iced::compositor::FrameStats.quality` (`QualityLevel`):
  the iced compositor now feeds `bitras_core::adaptive` measured
  raster costs and reports the level. `QualityLevel` implements
  `Default` (Full).

## Unreleased (F-036: SVG `feFlood` + `feOffset`, 2026-12-09)

### Added
- Lone `feFlood` (region fill replacing the paint; all backends) and
  lone `feOffset` (`PushLayer.offset`; honored on software/OpenGL,
  ignored on Vulkan/WebGPU) shape/group filters.

## Unreleased (F-035: SVG `feGaussianBlur`, 2026-12-09)

### Added
- `RenderCommand::PushLayer.blur` and lone-`feGaussianBlur` shape/group
  filters (`SvgShape::blur` / `SvgGroup::blur`, sigmax2 Kawase radius).

### Behavior
- Blurred shapes/groups bleed past their edges on software/OpenGL;
  Vulkan/WebGPU currently paint sharp (documented fallback).

## Unreleased (F-034: SVG `<mask>`, 2026-12-09)

### Added
- `RenderCommand::PushMask` / `PopMask` and SVG `<mask>` resolution
  (`SvgShape::mask` / `SvgGroup::mask`, maskUnits/maskContentUnits,
  region defaults per SVG).

### Behavior
- Luminance masks multiply masked elements on software/OpenGL.
  Vulkan/WebGPU currently ignore masks (element paints unmasked).

### Known limitations
- `mask-type: alpha` composites as luminance; mask content inherits
  from the document root; deferred-renderer masking is a follow-up.

## Unreleased (F-033: blend modes, 2026-12-09)

### Added
- `bitras_core::scene::BlendMode` (Porter-Duff operators + W3C
  separable modes) and `RenderCommand::PushLayer.blend`.
- SVG `mix-blend-mode` on shapes/groups

### Behavior
- Software honors every blend mode at layer composite; OpenGL honors
  Porter-Duff ops exactly and composites separable modes as
  SourceOver; Vulkan/WebGPU currently composite as SourceOver.

## Unreleased (F-032: isolated opacity layers, 2026-12-09)

### Added
- `RenderCommand::PushLayer { opacity }` / `PopLayer`: isolated group
  compositing. SVG groups with `opacity < 1` now dissolve into layer
  brackets at batch time.

### Behavior
- Overlapping translucent SVG group content composites correctly
  (group alpha applied once) on software/OpenGL. Vulkan/WebGPU fall
  back to per-paint alpha distribution (pre-F-032 behavior, pinned
  by tests) until their deferred renderers grow layer segments.

## Unreleased (F-031: partial damage on Vulkan/WebGPU, 2026-12-09)

### Behavior
- Vulkan and WebGPU now honor `begin_frame_damage` (clear skipped,
  passes scissored to damage). All four backends support partial
  damage; CPU readback remains full-frame on the deferred renderers.

## Unreleased (F-030: SVG text baseline anchoring, 2026-12-09)

### Added
- `bitras_core::scene::VerticalAlign::Baseline`: `rect.y` is the first
  line's baseline (SVG `<text>` semantics).

### Behavior (fixed)
- SVG text glyphs now sit on their specified baseline on all backends
  (previously dropped ~1 ascent below it).

## Unreleased (F-029: SVG non-scaling-stroke, 2026-12-09)

### Added
- `vector-effect="non-scaling-stroke"`: `SvgShape::non_scaling_stroke`;
  stroke width and dash lengths stay in device pixels under viewBox
  fits and transforms, on all four backends.

### Known limitations
- Software counter-scaling is exact for uniform scales; `non-scaling-size`
  and `fixed-position` effects are unsupported.

## Unreleased (F-028: partial damage, 2026-12-09)

### Added
- `BackendSurface::begin_frame_damage(&[Rect]) -> bool` and
  `copy_framebuffer_bgra_region(...)` with safe full-redraw defaults.
  Software and OpenGL honor partial damage; Vulkan/WebGPU currently
  fall back to full frames (correct pixels, no savings yet).

### Behavior
- The iced compositor computes damage rects from the command diff
  (blur footprints expanded) and repaints/readbacks only those
  regions when the backend honors it.

### Known limitations
- GL scissors to the union bbox; damage bounds are conservative
  overestimates; >60% surface coverage degrades to a full redraw.

## Unreleased (F-027: SVG `feColorMatrix`, 2026-12-09)

### Added
- Shape-level SVG filters with a lone `feColorMatrix` primitive:
  baked into fill/stroke/gradient-stop colors at parse time on all
  backends.

### Known limitations
- Group filters, filter chains, other fe* primitives, and filter
  regions are unsupported (paints are left unfiltered).

## Unreleased (F-026: SVG `<tspan>`, 2026-12-09)

### Behavior
- SVG `<text>` now parses into one run per positioned chunk: `<tspan>`
  with absolute `x`/`y` or `dy` starts a new run there with its own
  inherited style (fill/font-size/family). Unpositioned and `dx`-only
  tspans flow into the current run.

### Known limitations
- `dx`-only tspan style overrides are dropped (no font metrics in the
  parser); x/y list values take the first.

## Unreleased (F-025: SVG `<pattern>` fills, 2026-12-09)

### Added
- SVG `<pattern>` fills: `SvgShape::fill_pattern: Option<SvgPattern>`
  (tile elements + geometry), resolved from `fill="url(#id)"`.
  Supports patternUnits/patternContentUnits
  (userSpaceOnUse/objectBoundingBox) and patternTransform.

### Behavior
- Pattern fills tile as clipped clones on all four backends
  (previously they fell back to a solid fill).

### Known limitations
- Stroke patterns unsupported; tile contents inherit from the document
  root; nested patterns inside tiles don't resolve; 4096-cell cap.

## Unreleased (F-024: SVG markers, 2026-12-09)

### Added
- SVG `<marker>` definitions with `marker` / `marker-start` /
  `marker-mid` / `marker-end` references: instances expand at parse
  time (orient auto/auto-start-reverse/fixed, markerUnits
  strokeWidth/userSpaceOnUse, viewBox fitting, refX/refY alignment).

### Behavior
- `<marker>` definitions no longer render at their definition site.

### Known limitations
- `context-fill`/`context-stroke` keywords inside marker contents are
  treated as plain inherited values.

## Unreleased (F-023: SVG `<image>`, 2026-12-09)

### Added
- SVG `<image>` with base64 `data:` URIs: `SvgElement::Image(SvgImage)`
  with `SvgImageSource::Encoded { mime, bytes }`.
- `SvgDocument::resolve_images(decode)` -- embedding-app decode hook
  (mime + bytes -> `ImageHandle`); the iced integration wires it to its
  PNG/JPEG/GIF/BMP decoders automatically.

### Behavior
- Decoded images paint via `DrawImage` on all four backends,
  `preserveAspectRatio`-fitted (default meet) into the element rect.
  Still-encoded or evicted images paint nothing.

### Known limitations
- External references and percent-encoded data URIs are unsupported;
  width/height default to 0 when absent.

## Unreleased (F-022: SVG `<clipPath>`, 2026-12-09)

### Added
- SVG parser resolves `clip-path="url(#id)"` on shapes and groups
  (`clipPathUnits` userSpaceOnUse/objectBoundingBox) into
  `bitras_core::svg::SvgClip { path, object_bounding_box }`, carried as
  `SvgShape::clip` / `SvgGroup::clip`.

### Behavior
- Clipped SVG shapes/groups paint only inside the clip geometry on all
  four backends; a shape's clip-path intersects its gradient fill clip
  and also clips its stroke.

### Known limitations
- Clip children union under NonZero (per-child `clip-rule` approximated);
  `<text>` clip children and nested clip-paths are ignored.

## Unreleased (F-021: SVG `<use>`, 2026-12-09)

### Added
- SVG parser resolves `<use href="#id">` / `xlink:href` by cloning the
  referenced element's shadow tree (shapes, groups, `<symbol>` with
  viewBox fitting, nested `<use>`), inheriting presentation attributes
  from the use element. Reference cycles are cut.

### Behavior
- `<defs>` content no longer renders directly (it only paints through
  references), matching SVG. `<symbol>` renders only via `<use>`.
- Missing coordinate attributes default to 0 per spec (`rect` x/y,
  `circle`/`ellipse` cx/cy, `line` x1-y2); present-but-invalid values
  still reject the element.

### Known limitations
- External references (`other.svg#x`) are skipped; use width/height
  default to the symbol viewBox size.

## Unreleased (F-020: gradient spread Repeat/Reflect, 2026-12-09)

### Added
- `bitras_core::color::GradientSpread { Pad, Repeat, Reflect }`.
- `LinearGradient::spread` and `RadialGradient::spread` fields;
  `Gradient::spread()` / `Gradient::with_spread()` accessors.
- `bitras_core::gradient::apply_spread` / `sample_stops_spread`.
- SVG parser honors `spreadMethod="repeat"|"reflect"` (previously any
  non-`pad` value rejected the whole gradient).

### Changed (breaking)
- Struct literals for `LinearGradient`/`RadialGradient` must now set
  `spread:` (use `GradientSpread::Pad` to keep the historical behavior).

### Behavior
- Repeat tiles the ramp with period 1; Reflect mirrors it (triangle
  wave). Tile seams are hard: the left tile ends at the last stop, the
  right tile restarts at the first.
- Sweep gradients ignore spread (`Gradient::spread()` reports `Pad`).

### Known limitations
- Vertex-mesh backends tile up to 512 periods per shape; beyond that a
  bounded per-vertex fan is used (software/tiny-skia wraps per pixel
  without a cap).

## Unreleased (F-019: SVG stroke-dasharray/dashoffset, 2026-12-09)

### Added
- SVG parser honors `stroke-dasharray` and `stroke-dashoffset`
  presentation attributes (inherited independently, root -> group -> self).
- `bitras_core::svg::SvgShape::dash: Option<DashPattern>` (`None` = solid).

### Behavior
- `stroke-dasharray: none` or an all-zero array paints solid; invalid,
  negative, non-finite or percentage declarations are ignored (the
  inherited value applies, per CSS). Odd-length arrays are duplicated
  once (SVG2), matching `DashPattern::new`.
- Dash lengths are user-space units: the software backend dashes before
  the transform (tiny-skia semantics); GPU backends scale segments and
  offset by the same factor as the stroke width, so dashes stay
  proportional under viewBox scaling.

### Known limitations
- Percentage dash lengths / dashoffsets are not resolved (declaration
  ignored, inherited value kept).

## Unreleased (F-018: stroke caps, joins and dashes, 2026-12-09)

### Added
- `bitras_core::geometry`: `StrokeCap`, `StrokeJoin`, `DashPattern`
  (validated: finite non-negative segments, even count, positive period;
  `phase()` wraps the offset into `[0, period)`, `scaled()` for HiDPI).
- `bitras_core::scene::PathStroke { color, width, cap, join, dash }`,
  `PathStroke::solid`, and `PathNode::stroke_styled`.
- `RenderCommand::stroke_path_styled(path, stroke)`.

### Changed (breaking)
- `bitras_core::scene::PathNode.stroke` is now `Option<PathStroke>`
  (was `Option<(Color, f32)>`).
- `RenderCommand::StrokePath` now carries `stroke: PathStroke` instead of
  separate `color`/`width` fields. `RenderCommand::stroke_path(path,
  color, width)` still builds the solid default.
- `bitras_core::tessellate::stroke_triangles` takes a fourth parameter:
  `dash: Option<&DashPattern>`.
- `bitras_core::svg::SvgLineCap`/`SvgLineJoin` are now re-export aliases of
  `geometry::StrokeCap`/`StrokeJoin` (same shape and defaults).

### Behavior
- iced canvas strokes preserve `line_cap`, `line_join` and `line_dash`
  (previously dropped); dash arrays that fail validation degrade to a
  solid stroke instead of failing.
- GPU `StrokePath` strokes now go through the shared tessellator, so
  joins/caps/dash render the same as batched SVG strokes instead of
  butt-ended quads; the software backend honors caps/joins/dashes natively
  via tiny-skia.
- Closed paths never cap at the start vertex: paint crossing it is one
  run, and a fully painted loop renders as a ring.

### Known limitations
- SVG `stroke-dasharray` is not parsed yet; batched SVG strokes are solid.


## Unreleased (F-017: canvas text through the shaped-text path, 2026-12-09)

### Changed (behavior, not API)
- iced canvas `fill_text` now routes through the shaped-text pipeline
  (`NodeKind::Text`) when the frame transform is a uniform axis-aligned
  scale + translation and `align_x != Justified`, mirroring tiny-skia. The
  scale is baked into the font size (absolute line heights scale too); the
  node itself is untransformed. Rotated/skewed/perspective/negative-scale
  frames and `Justified` still rasterize glyph outlines.
- Canvas text nodes anchored at a point carry a zero-width/zero-height
  rect by design; the batcher masks ink with the active clip instead of
  shrinking a layout box, the optimizer keeps anchored text (only bounded
  zero-width `Text`/`DrawTextRun` is still culled), and the encoder keeps
  non-empty visible text unless it is bounded-zero-width.
- Backend text layout (all four backends): unbounded Center/Right runs are
  no longer clamped at `x >= rect.x` -- a run wider than its box now
  overflows left (Center) / extends left of the box (Right), matching
  cosmic/tiny-skia anchor semantics. `VerticalAlign::Bottom` on a
  zero-height rect anchors the block's bottom edge to `rect.y` instead of
  painting from `rect.y`. Justified vertical sizing ignores non-positive
  `rect.height`.

### Known limitations
- Multi-line unbounded Center/Right canvas text is per-line anchored
  around the anchor point; tiny-skia block-aligns by the widest line.
  Single-line anchoring (the common canvas case) is exact.

## Unreleased (F-016: gradient path fills, 2026-12-09)

### Changed (breaking)
- `bitras_core::scene::PathNode.fill` is now `Option<bitras_core::scene::Fill>`
  (was `Option<Color>`). Use `PathNode::fill(path, color)` (unchanged
  signature, wraps in `Fill::Color`) or the new `PathNode::filled(path, fill)`
  for gradients. `scene::Fill` now derives `PartialEq`.

### Added
- iced canvas gradient fills (`Style::Gradient`, linear) are recorded and
  rendered through the path stencil instead of being dropped. Stops are
  sorted by offset, clamped to `MAX_GRADIENT_STOPS`; a gradient with no
  visible stop is skipped like a transparent solid fill.
- The batcher re-establishes the previously active clip after painting a
  path gradient, so strokes and later draws in the same node stay clipped.

### Known limitations
- Gradient strokes are still dropped. Radial/sweep gradients in iced canvas
  do not exist yet (iced only ships linear); bitras radial/sweep keep working
  for rect fills as before.
- This supersedes the "gradient path fills dropped" limitation listed under
  F-014 below; gradient *strokes* remain dropped.

## Unreleased (F-014: canvas geometry bridge, 2026-12-08)

### Added
- `bitras-iced` now implements `iced_graphics::geometry::Renderer` for
  `BitrasRenderer`, so the `iced::widget::canvas::Canvas` widget renders
  through the bitras scene graph. New `geometry` module:
  - `Image`, `Svg`, `Geometry`, `CachedGeometry`, `Frame` types implementing
    `geometry::frame::Backend` and `Cached`.
  - `draw_geometry` composes the renderer's current (`start_transformation`)
    transform as the outer frame transform (tiny-skia `Item::Group`
    semantics); paths/images/SVGs/text land as regular `Path`/`Image`/`Svg`
    nodes, so all four backends pick the canvas up with no per-backend code.
  - `Frame::with_clip` follows iced `with_clip` semantics (identity draft,
    clip region verbatim, intersection at paste time; empty clips drop items).

### Changed
- `image_render::draw_image_node` and `svg::push_svg_node` are now
  `pub(crate)` shared workers taking explicit `transform`/`clip`; the
  per-draw iced clip handling is unchanged for the normal draw paths.
- `iced-graphics` dependency of `bitras-iced` now enables `image` and `svg`
  features (needed for `Frame::draw_image`/`draw_svg`).

### Known limitations
- Gradient path fills were dropped at this point (added later, see F-016
  above); gradient strokes still are. Stroke
  `line_cap`/`line_join`/`line_dash` are ignored. Canvas text renders as glyph
  outlines. See F-014 in FIX_LOG for details.

## Unreleased (F-013: fill-rule plumbing, 2026-12-08)

### Changed
- `bitras_core::scene::PathNode` gained `fill_rule: bitras_core::scene::ClipRule`
  (`NonZero`/`EvenOdd`). All `PathNode` construction sites must set it; iced
  `fill.rule` is now honored end-to-end (previously hard-coded `NonZero`).

## Unreleased (F-012: image border_radius + snap, 2026-12-08)

### Added
- `ImageNode.border_radius: [f32; 4]` (TL,TR,BR,BL, clamped to half the
  shorter side) and `ImageNode.snap: bool`. iced `image::Image::border_radius`
  and `Image::snap` now map onto them.
- Images with non-zero radii are clipped by a rounded-rect `SetClipPath`
  emitted by the batcher (stencil/mask on every backend -- software,
  OpenGL, Vulkan, WebGPU), composed in the drawn quad's local frame so it
  tracks node transforms and `rotation` exactly like the image itself.
- Rounded images keep their full destination quad when partially clipped by
  an axis-aligned clip rect (no more corner-radius distortion); fully
  off-screen images are skipped.

## Unreleased (F-011: WebGPU backend wiring, 2026-12-08)

### Added
- `bitras-iced` `webgpu` feature: `BITRAS_BACKEND=webgpu` selects the
  WebGPU backend (`webgpu_context::create_webgpu_backend`), with an
  explicit error when the feature is not compiled in.
- `WebGpuBackend` now implements `BackendSurface` (offscreen surfaces for
  the screenshot path included). `take_frame_timing` returns
  `FrameTiming::default()` -- WebGPU has no timing instrumentation yet
  (documented limitation, stats only).

## Unreleased (F-010: full backend parity, 2026-12-08)

### Added
- OpenGL/Vulkan/WebGPU now render the full span property set (per-span
  colors, size/line-height, highlight backgrounds, underline/strikethrough)
  -- no longer Software-only. The glyph atlases reserve texel (0,0) as
  opaque white so solid decoration/highlight quads share the text batch in
  painter order.
- Vulkan and WebGPU honor `ImageFilter::Nearest` via twin samplers:
  `Desc::sampler_nearest` (+ per-texture twin descriptor sets) and
  `GpuPipe::sampler_nearest` (+ per-texture twin bind groups).
  `ImageOp.nearest` selects the binding at draw time.

### Changed
- Closes the documented F-008d (bilinear-only Vulkan/WebGPU) and F-009e
  (Software-only span properties) limitations -- all four backends now have
  feature parity for F-008/F-009 scope.

## Unreleased (F-009: rich text spans, 2026-12-08)

### Added
- `bitras_core::scene::TextSpan` now carries `size`, `color`, `line_height`,
  `highlight` (all `Option`) and `underline`, `strikethrough` (bool).
  `Default` is derived; `PartialEq`/`Hash` are manual (exact float/Color
  bits) to keep text-cache keys stable. Additive for struct-update users;
  exhaustive literals need `..Default::default()`.
- Software renders per-span colors, per-span size/line-height (cosmic
  `metrics_opt`), highlight backgrounds, and underline/strikethrough from
  cosmic `DecorationSpan` font metrics.

### Changed
- iced integration forwards the full `Span` property set (new internal
  `RichSpan`); single rich spans and custom fonts are no longer flattened
  away. Gradient highlight backgrounds are unsupported (documented).
- `hit_span`/`span_bounds` now resolve real span indices (cosmic
  `metadata(i)` is set for every span).
- GPU backends: per-span properties render on Software only for now
  (documented limitation in FIX_LOG F-009e).

## Unreleased (F-008: image rotation + filter method, 2026-12-08)

### Added
- `bitras_core::scene::ImageFilter { Bilinear, Nearest }` (default Bilinear).
- `ImageNode` and `RenderCommand::DrawImage` now carry `rotation: f32`
  (radians about the destination center) and `filter: ImageFilter`.
  `ImageNode::default()` provided; `RenderCommand::draw_image` keeps the
  old behavior (rotation 0, Bilinear).
- `RenderCommand::draw_image_styled(rect, handle, opacity, rotation, filter)`.
- `bitras_core::geometry::Rect::rotation_about_center(radians)` and
  `bitras_core::geometry::mat4_mul(a, b)` (column-major, `b` applied first).

### Changed
- iced integration forwards `Image::rotation` (`Radians` -> f32) and
  `Image::filter_method` instead of dropping them.
- Software honors rotation (tiny-skia `post_rotate_at` semantics) and
  Nearest sampling; OpenGL honors rotation and per-draw NEAREST/LINEAR.
- Vulkan/WebGPU honor rotation only; `filter` remains bilinear-only
  (documented in-code -- needs a second sampler + descriptor variants).

## Unreleased (F-007: HiDPI command scaling + iced integration fixes, 2026-12-07)

### Added
- `bitras_core::command::scale_commands(&mut [RenderCommand], scale)` and
  `RenderCommand::scale(scale)`: scale a whole command stream from logical
  to physical pixels (rects, text size/line height, radii, stroke widths,
  shadow offset/blur, path coordinates, gradient geometry; matrix commands
  are pre-multiplied `S * M`). No-op for scale ~ 1. Additive only.
- `bitras_core::geometry::Rect::scaled`, `Path2D::scale`,
  `bitras_core::color::Gradient::scale_geometry`: geometry helpers backing
  the above. Additive only.

### Changed
- `bitras-iced` compositor applies `scale_commands` with
  `viewport.scale_factor()` in `present` and `screenshot` (HiDPI fix).
- `bitras-iced` damage-skip state moved from `BitrasCompositor` into
  `BitrasSurface` (per-surface; fresh surfaces always draw their first
  frame). `BitrasCompositor` now keeps `last_commands` for the async
  screenshot path.
- `fill_text` honors iced's anchor semantics for `position` (Center/Right/
  Bottom shift the layout rect). Visual fix for centered/right icons.
- `Paragraph::min_bounds` is top-based (`line_top + line_height`), no
  longer baseline-based.
- Editor Backspace/Delete with an active selection remove only the
  selection (no extra grapheme).
- Per-draw `clip_bounds` are mapped through the active transformation
  before intersecting the layer clip (residual D4/D6 fix).
- `on_pre_present` is invoked right before `buffer.present()`.
## Unreleased (P0: native window policy, 2026-12-03)

### Added
- `bitras-native-window` crate: applies a `WidgetWindowPolicy` to a real
  window. X11 backend (`x11` feature) installs `ShapeInput` rectangles,
  `_NET_WM_WINDOW_TYPE_DOCK`, `_NET_WM_STATE_*`, `_NET_WM_STRUT[_PARTIAL]`,
  `_NET_WM_DESKTOP`, `WM_HINTS` focusability and X-level stacking.
  Wayland backend (`wayland` feature, `wayland-client 0.31` with the system
  libwayland) attaches to winit's existing `wl_display`, creates a
  `wl_region` on the surface's own connection, and installs
  `wl_surface.set_input_region` in surface-local logical pixels. The region
  object is destroyed after the request; unsupported xdg_toplevel policy
  pieces are returned in `limitations`.
  Pure planning helpers (`effective_region`, `physical_rects`,
  `planned_states`, `planned_strut`, `wayland_limitations`) are testable
  without a server.
- `ApplyReport::input_space` (`"physical"` for X11, `"surface-local"` for
  Wayland) and `ApplyReport::limitations` so a caller can log exactly which
  policy pieces the platform could not apply.
- `bitras-native-window::apply_raw`: apply from `RawWindowHandle` +
  `RawDisplayHandle` without the `raw-window-handle` traits.
- `bitras-layer-shell::policy`: maps `WidgetWindowPolicy` onto wlr-layer-shell
  (`layer`, `anchor`, `margins`, `exclusive_zone`, `keyboard_interactivity`,
  `size`, `input_rects`) plus the `layer-probe` validation binary.
- `InputRegionSink`: shared slot a surface publishes its laid-out hit
  region into; `WidgetView::with_input_region_sink` writes it after each
  layout.
- `bitras-iced` re-exports `InputRegion` / `InputRegionSink`.

### Changed
- `bitras_native_window::apply` now requires `HasWindowHandle +
  HasDisplayHandle` (it previously needed only the window handle). This is a
  breaking change; use `apply_raw` when only raw handles are available.

### Verified
- Wayland (sway 1.9 headless, real layer surface): region
  `(10,531,22,33)+(37,531,51,33)` makes the panel hole pass a click to the
  background surface while the refresh rectangle stays live;
  `PointerPolicy::{Widgets,Full,None}` produce 2/1/0 rectangles. Layer
  `Top`/`Overlay` receive the click over an xdg window, `Bottom` lets the xdg
  window receive it. A 44px exclusive zone shrinks the workspace to
  `0,44,1280,676`; zone 0 restores `0,0,1280,720`. `focusable=false` keeps
  keyboard focus on the xdg window, `true` moves it to the layer.
- Wayland protocol trace on the iced window: one `wl_region` with both hit
  rectangles, one `set_input_region`, region destroyed; a click at
  `(570,578)` activates refresh.
- X11: 2-rectangle shape passes clicks through panel holes and keeps both
  buttons live; `PointerPolicy::{Widgets, Full, None}` produce 2/1/0 rectangles.
- X11 + xfwm4: dock type, top strut `44`, work area `0,44,900,716`, EWMH
  stacking above a control window, and `focusable=false` keeps keyboard
  focus away while pointer clicks still work.
- X11 round-trip test (ignored by default): scale 2 produces a
  `(20,20,40,20)` input rectangle and an 88px strut.

## Unreleased (theme: engine-owned semantic palette)

### Added
- `bitras_core::theme`: `ThemeMode::{Dark, Light}`, `Palette`
  (shell/title/button/key/active/card/disabled roles), `ACCENT`,
  `accent(alpha)`, `palette(mode)`, `mix_towards`/`lighter`/`darker`
  derivation. Values migrated verbatim from the first consumer, so
  adoption is pixel-identical.
- `bitras-iced`: `theme::{self, Palette, ThemeMode}` re-export plus
  `bitras_color_to_iced` (engine -> iced color conversion for style code).

## Unreleased (G26: true justification as engine mechanism, 2026-09-22)

### Added
- `bitras_core::scene::TextAlign::Justified`: cosmic stretches wrapped
  non-last lines to the full width (space distribution); last-line rule
  unchanged (a lone paragraph never stretches).

### Changed
- `to_text_align_from_text` passes `Justified` through (was F1 Latin-legacy
  ->`Left`). `to_text_params`: Arabic+Justified -> (`Justified`, `Rtl`),
  Latin+Justified -> (`Justified`, `Auto`); other aligns byte-identical.
- Software/OpenGL/Vulkan text runs bind the wrap width only for
  `Justified`; other aligns reset Buffer defaults explicitly (pixel-identical).
- Policy note: apps wanting the old F1 Latin-legacy map `Justified`->`Left`
  on their side. Verified zero in-tree `Justified` users, so default
  rendering is unchanged.

## Unreleased (M1: one process-wide font box, 2026-09-21)

### Added
- `bitras-fonts` crate: the process-wide box owning the SINGLE
  `Mutex<cosmic_text::FontSystem>` (all backends + iced measurement resolve
  fonts through it; N-fontsplit holds unconditionally).
  - `bitras_fonts::font_system() -> &'static Mutex<FontSystem>`
  - `bitras_fonts::load_font_data(data: Vec<u8>)` (deduped deferred queue
    + live build/rebuild, generation `version()` bump on real face addition)
  - `bitras_fonts::version() -> u64` (shape-invalidation generation hook)

### Changed
- `bitras_software::shared_font_system()` is now a thin delegate to
  `bitras_fonts::font_system()` (same pointer, same DB).
- `SoftwareBackend::load_font_data` / OpenGL & Vulkan `BackendSurface::load_font_data`
  register into the box (live insert under the box lock).
- OpenGL/Vulkan `TextState` no longer owns a `FontSystem`; each render run
  takes ONE lock on the box, held across shape + swash. `Buffer::new` builds
  from that guard.
- `integration/iced::font::load_font_data` delegates to the box; the
  no-software `integration_font_system()` second database is gone
  (`cm_font_system()` is now unconditional).
- iced paragraph/editor shaping caches also gate on `bitras_fonts::version()`
  so a live font insertion re-shapes already-built text.

### Removed
- `bitras_core::font_queue` (module + `push_deferred`/`drain_deferred`):
  semantics moved into the box (non-destructive single DB, 64-entry/16 MiB caps).
- `bitras_iced::font::integration_font_system` + `INTEGRATION_FONT_SYSTEM` static.
- OpenGL/Vulkan `TextState::font_system` field.

## Unreleased (boot: single shared FontSystem, 2026-09-15)

### Added
- `bitras_software::shared_font_system()` -- process-wide shared
  cosmic-text `FontSystem` (system fonts + deferred queue, initialised once)

### Changed
- `SoftwareBackend` no longer owns a per-instance `FontSystem`; shaping and
  raster lock the shared instance per call (scratch `Buffer` stays per-backend)
- `bitras-iced` paragraph measurement uses the shared instance instead of
  its own -- one system scan per boot instead of two, one font-match cache
  instead of two (measured boot 1.36s -> ~1.0s, pixel-identical screenshots)
- `bitras_iced::font::load_font_data` only fills the deferred queue; it no
  longer touches iced's internal font system (unused by our render path)

### Removed
- `SoftwareBackend::font_system` field (private; same-crate tests updated)

## Unreleased (G5/G40 wave: production panic -> Result, 2026-09-09)

### Changed
- `OpenGLBackend::new` returns `Result<Self, String>` -- init-time GL failures
  (shader compile/link, object creation, FBO completeness) report upward
  instead of panicking (G5, G40)
- `compile_program` returns `Result<glow::Program, String>` (both shaders + link)
- `ShadowPipeline::new` returns `Result<Self, String>` (blur/compose object creation)
- `setup_fbo` returns `Result<()>`; `resize` degrades with `eprintln` on
  incomplete FBO
- Atlas texture + image-texture creation degrade (skip + `eprintln`) instead of
  panicking

### Verified
- OpenGL production path: zero panic/expect/assert points (all remaining are in
  `#[test]`)
- Full workspace green (219 + 46 + 11 + 81 + 17 + 17 + 8), clippy clean for
  default and `--features opengl`

## Unreleased (G3: grapheme-cluster editing + UAX #29 words, 2026-09-09)

### Changed
- `BitrasEditor` columns are **grapheme-cluster indices** (per
  `unicode-segmentation`) instead of Unicode scalar counts: combining marks, ZWJ
  sequences (family emoji, flags) are single units for cursor motion,
  backspace/delete, selection ranges and paste-advance
- `line_col_to_byte` maps grapheme columns (byte->col helper added);
  `line_visual_x`/`move_to_point`/`ensure_geometry` index per-grapheme prefixes
  (scalar advances summed per cluster), so click-landing/caret stay on cluster
  boundaries
- `WordLeft`/`WordRight` now use UAX #29 `unicode_word_indices` (alphanumeric
  runs): punctuation is skipped, words are not raw whitespace-delimited chunks
- Geometry fallback, `min_bounds`, `SelectAll` and selection drawing all compute
  line length in graphemes; removed now-dead `line_chars`

### Added
- Direct dependency `unicode-segmentation = "1.13"` (already in the lockfile via
  iced/iced_core -- no new transitive versions)
- `BitrasEditor::line_grapheme_count`; 5 editor tests (combining-mark motion &
  delete, ZWJ family single cluster, UAX #29 word jumps, cluster selection
  delete, cross-line wrap with graphemes)

## Unreleased (G2: editor geometry from real shaping, 2026-09-09)

### Changed
- `BitrasEditor` cursor/selection/hit-test/`min_bounds` now derive from real shaped
  glyph advances (`paragraph::measure_line`, same cosmic-text font system as the
  renderer) instead of `size * 0.6` -- caret, highlight and click-landing track
  the actual laid-out glyphs, mirrored on RTL lines
- `ctx_editor` cache is lazy and versioned: per-line widths + current-line
  prefixes re-measured only on edit/font/size change; `size * 0.6` remains only
  as the fallback when shaping produces no glyphs
- Removed stale `end = if ... { end_col } else { 1000 }` selection cap (now line
  length)
- `TextDirection::Auto` verified constant for the editor path (renderer passes
  it unconditionally)

### Added
- `paragraph::measure_line(text, font, size) -> (f32, Vec<f32>)` -- natural width
  + per-scalar logical advances (cluster advance split across its scalars)
- `BitrasEditor::with_text`; editor tests: real-advance caret, shaped midpoint
  hit-test round-trip, RTL right-edge mirroring, real-width `min_bounds`,
  cache invalidation on edit

## Unreleased (PLAN wave 3: C8+C-batch+P6+D5, 2026-09-03)

### Added
- `RenderCommand::stroke_rect_rounded()` builder; `StrokeRect::border_radius` field
- `dropped_images` / `glyph_misses` in `FrameTiming` + `FrameStats` + 60-frame log
- `criterion` bench harness (`core/benches/pipeline.rs`): optimize/batch/build baselines
- 8 new tests: C8 rounded stroke, C1/C2 geometry exact, C3 gsettings multi, C4 paragraph roundtrip, S-G2 counter

### Changed
- `RenderCommand::StrokeRect` gains `border_radius: [f32; 4]` (batcher forwards quad radii; software strokes rounded path when max_r > 0; opengl/webgpu skeletons ignore with `..`)
- `font_queue::drain_deferred()` is now non-destructive (snapshot) -- every backend creation sees the same fonts

### Removed
- `BitrasCompositor::request_screenshot` / `set_layout_name` (zero callers; env/OnceLock paths remain)

### Notes
- C5 (optimizer culling tests) skipped: already covered by 17 existing optimizer tests
- Baseline (200 nodes): optimize ~48us, build ~39us, batch ~20us -- X3 opts stay deferred behind this data

## Unreleased (PLAN execution wave 1: A6+A3+N1+N3+N4, 2026-09-03)

### Added
- `MAX_PNG_BYTES` (32 MiB) + `MAX_IMAGE_PIXELS` (16 MP) caps in `decode_png`
- `MAX_STORE_ENTRIES` (256) + `MAX_STORE_BYTES` (~256 MiB) + oldest-first eviction in `image_store`
- `lock_store()` -- poison-recovering lock helper (replaces all `.lock().unwrap()`)
- N1 regression test (load_image leak) + store budget/eviction/poison tests

### Changed
- `register_image` may evict oldest entries (incl. itself if over byte budget) -- all backends already skip on lookup miss
- `load_image` no longer registers (decode-for-size only); registration happens only in `draw_image` -- fixes one-leak-per-image
- OpenGL `render_image`: store lock narrowed to lookup-clone; texture cache bounded (evict-all + `delete_texture`)
- Wayland `present`: missing surface skips the frame instead of panicking (N4)

## Unreleased (analyst session 2026-09-03)

### Added
- `MAX_GROUP_DEPTH` (32) + `MAX_SVG_BYTES` (1 MiB) caps in `core/src/svg/mod.rs`
- 10 integration tests in `bitras-iced` (was 0): conversions, editor motions, R-003 DrawImage, R-004 rounded rect
- 2 SVG security tests (oversized-input rejection, nesting-depth bound)

### Changed
- `parse_elements()` takes a `depth` parameter (callers: `SvgDocument::parse` + recursive `<g>`)
- `BitrasRenderer::{transform, clip}` are now `pub(crate)` (shared with `image_render.rs`)
- `draw_image` forwards the active layer transform/clip instead of hardcoding `None`

### Removed
- `iced-widget` dependency from `bitras-iced` (only `iced_core` + `iced_graphics` used)

### Fixed
- SEC-1: SVG `<g>` nesting no longer unbounded (shadowed `depth` variable renamed to `nesting`)
- INT-1: images now respect active clip/transform layers

## v0.2.0 (Feature Expansion: Vulkan, WebGPU, SVG, Clipping Paths, Gaussian Blur)

### Added
- **Vulkan Backend** (`backends/vulkan/`) -- skeleton implementation using `ash` crate
- **WebGPU Backend** (`backends/webgpu/`) -- skeleton implementation using `wgpu` crate with WGSL shaders
- **SVG Support** (`core/src/svg/mod.rs`) -- lightweight SVG parser supporting `<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<path>`, `<polygon>`
- **Path2D** (`core/src/geometry.rs`) -- 2D path type with MoveTo, LineTo, QuadTo, CubicTo, Close commands
- **ClipPath** (`core/src/scene.rs`) -- advanced clipping with NonZero/EvenOdd fill rules
- **SvgNode** (`core/src/scene.rs`) -- scene node for SVG vector graphics
- **New RenderCommands**: FillPath, StrokePath, DrawSvg, SetClipPath, ResetClipPath
- **Path2D helpers**: `add_rect()`, `add_rounded_rect()`, `add_ellipse()`, `bounding_box()`
- **ImageHandle::INVALID** constant for null image handles
- 28 new tests (Path2D: 5, SVG: 10, Vulkan: 5, WebGPU: 6, clip path integration: 2)

### Changed
- `ImageHandle(pub usize)` -> `ImageHandle(pub u64)` to match `register_image()` return type
- `Node` struct: added `clip_path: Option<ClipPath>` field
- `NodeKind` enum: added `Svg(SvgNode)` variant
- Software backend shadow blur: box blur -> Gaussian blur (sigma = radius x 0.5)
- Optimizer: shadow-aware culling (checks `shadow.is_none()` before culling transparent fills)
- Workspace now includes 8 crates (was 6): added `bitras-vulkan`, `bitras-webgpu`

### Fixed
- N4: ImageHandle type consistency (usize -> u64)
- N5: Optimizer shadow culling bug
- N6: DrawShadow doc comment corrected
- M3+M5: image_render.rs dead code / memory leak
- M4: Software backend Gaussian blur matches OpenGL quality
- N1: shadow.rs module doc updated to "Gaussian blur"

## v0.1.0 (Phase 2 -- Evaluation Fixes)

### Added
- `MAX_GRADIENT_STOPS` constant (8) in `core/src/color.rs` -- documents gradient stop limit
- `OpenGLBackend::image_textures` -- texture cache (HashMap) avoids per-frame GL create/delete
- `AtlasState::resize()` -- dynamic glyph atlas resize (doubles up to 4096x4096)
- `SoftwareBackend::pixels()` -- returns `(width, height, &[u8])` for backend-agnostic pixel access
- 7 new software backend tests: DrawShadow (3), DrawTextRun (1), decode_png (2), pixels() (1)

### Changed
- `paragraph.rs`: char width constant unified from 0.5x to 0.6x (matches editor.rs)
- `conversions.rs`: uses `MAX_GRADIENT_STOPS` instead of hardcoded `8`
- `image_render.rs`: uses `bitras_software::decode_png` instead of local `png` crate decode
- Wayland backend docs: clarified that rendering uses SoftwareBackend (SHM copy)
- CommandEncoder docs: explained intentional culling overlap with Optimizer

### Removed
- `core/src/batcher.rs` -- obsolete single-line re-export (use `render_graph::Batcher`)
- `png` crate dependency from `bitras-iced` (now uses software backend's decode_png)
- Unused `let _ = (cr, cg, cb, ca)` suppression in OpenGL text.rs

### Fixed
- C1: Compositor already uses `render_graph::build()` (verified)
- C2: OpenGL image textures now cached across frames (HashMap<u64, glow::Texture>)
- C3: OpenGL glyph atlas dynamically resizes when full (up to 4096x4096)
- C4: Paragraph/Editor char width constants unified (0.6x)
- N1: Added `pixels()` method for backend-agnostic pixel access
- N2: Removed obsolete `core/src/batcher.rs` re-export
- N5: Deduplicated PNG decode (single implementation in software backend)

## v0.1.0 (Initial snapshot)

### Added
- (No changes yet -- initial snapshot)

### Changed
- `FrameTiming` fields now populated in `SoftwareBackend::end_frame()` (internal, no API change)

### Removed
- `FontHandle` and `FontId` types from `core/src/resources/handle.rs` (dead code, no external consumers)

### Fixed
- F-001: Dead code cleanup, FrameTiming wiring, clippy warnings (9 -> 0)
