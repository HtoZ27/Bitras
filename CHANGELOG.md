# Changelog

All notable user-visible changes to the Bitras workspace. The format
follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
versions follow Semantic Versioning. This is an internal, path-consumed
workspace (decision B-008): entries describe the tree, not crates.io
releases. `API_CHANGES.md` is the detailed API-level log; `FIX_LOG.md`
records every fix with its evidence.

## [0.3.5] - 2026-12-21

### Changed

- Version-only release after the 2026-12-21 review: workspace manifests
  move to 0.3.5 and deferred follow-up items from the CI/goal-fix round
  (F-309..F-313) are recorded in
  [`docs/deferred-issues.md`](docs/deferred-issues.md). No runtime
  behavior changed since 0.3.4.

## [0.3.4] - 2026-12-21

### Fixed

- Vulkan nested layers, masks and displacement filters render with
  per-draw descriptor sets instead of a shared set whose image
  bindings resolved to the last recorded pass (visible on Lavapipe);
  the surface-blit uniform binds as a dynamic descriptor with the
  full composite size.
- Rust 1.100 / Clippy compatibility across the workspace
  (`as_chunks`/`as_chunks_mut` instead of constant-size
  `chunks_exact`, `?` rewrites) and `no-default-features` dead-code
  warnings in `bitras-core`.
- CI installs `libxkbcommon-dev` for SCTK-dependent jobs and
  `libegl1`/`libgl1` for the GPU suite, and grants the audit job
  `checks: write`.

## [Unreleased]

### Added

- Gradient strokes end-to-end: `PathStroke` carries an optional
  gradient paint (the batcher clips to the stroke outline and
  fills it), the iced canvas recorder maps `Style::Gradient`
  strokes onto it, and Lottie `gs` items compile through a new
  animatable `StrokeGradient` property (F-221/F-232).
- TIFF, QOI and ICO image decoding in the iced integration (via
  the `image` crate's codecs; AVIF remains an explicit
  unsupported-format error) (F-231).
- Projective (perspective) node transforms now warp text, images
  and SVGs through `PushTransform` on the GPU backends; the
  software backend approximates with the affine part (F-226).
- SVG `side="right"` textPath layout (glyphs measured back from
  the path end, rotated 180 degrees) (F-223).
- Layer-shell dock surface lifecycle helper (`Dock`:
  creation/configure/closed hooks over smithay-client-toolkit)
  (F-233).
- WebGPU now presents directly to its window surface: offscreen
  target blit + `queue.present`, no synchronous readback while
  presenting (`present_path = "webgpu"`, `readback_us = 0`). Controlled
  by `BITRAS_WEBGPU_PRESENT` (on by default, fail-closed parsing);
  any failure falls back to the softbuffer copy path in the same
  frame, and a missing softbuffer context no longer aborts explicit
  `webgpu` compositor creation (F-209, eval D-03). Proven by
  `examples/webgpu_present_x11`.
- `SoftwareBackend::set_profiling` / `profiling` and `BITRAS_PROFILE=1`:
  detailed software frame timings are opt-in; glyph/cache counters stay
  live without per-draw clock reads (F-196).
- `BitrasRenderer::try_screenshot` and `BitrasCompositor::try_screenshot`
  return `Result<Vec<u8>, ScreenshotError>`, so screenshot failures are
  distinguishable from an empty image; the iced trait methods still return
  `Vec<u8>` and log the typed reason.
- `bitras_iced::take_image_failures()` exposes dropped images
  (`ImageFailure`) to the application as well as the log.
- WebP decoding in the iced integration (lossy, lossless, alpha; first
  frame of animations), including `.webp` paths and WebP bytes embedded
  in SVG documents.
- `ImageScope` (RAII image-store ownership) and `clear_image_store()`;
  the renderer and each cached SVG document release their pixels on
  teardown instead of waiting for global LRU eviction.
- `FontBudget` / `set_font_budget` / `FontLoadError`; garbage font
  payloads are rejected instead of silently adding no face.
- SVG documents up to the 4 MiB parser cap are cached (16 MiB budget)
  and parsed on a persistent worker.
- A complete iced 0.15 application example
  (`integration/iced/examples/iced_app.rs`) and
  `docs/iced-0.15-guide.md`.

### Changed

- Breaking: `bitras_iced::set_layout_meta` (free function) is gone;
  use `BitrasCompositor::set_layout_meta` (per-compositor state,
  F-215). Breaking: the semantic theme moved from
  `bitras_core::theme` to `bitras_iced::theme` (F-216).
  Breaking: panicking `FontFeature::new/enable/disable` and
  `FontVariation::new` constructors were removed in favor of the
  `try_*` constructors (F-213). `PathStroke` and animation
  `StrokeStyle` gained `gradient` fields (struct literals must
  set them) (F-221/F-232). See `API_CHANGES.md`.
- SVG parsing degrades gracefully at its safety caps (element
  count, group depth flattening, path/text truncation, gradient/
  definition counts, `<use>` budget) instead of failing the
  whole document; the 4 MiB input cap remains a hard error
  (F-222). Percentage `stroke-width`/`stroke-dashoffset` resolve
  against the normalized viewBox diagonal (F-219).
- Blur schedule now covers the full 64px radius (8 Kawase passes
  instead of 6) (F-224); turbulence octaves cap 8 -> 16,
  `kernelUnitLength` 16 -> 64, pattern cell caps 4096 -> 16384
  (F-220).
- `Color` and `Rect` are now defined once in the new leaf crate
  `bitras-types`, shared by `bitras-core` and `bitras-animation`
  (both re-export them, so existing paths are unchanged and the
  animation bridge no longer converts between twin structs; F-210,
  eval D-45). The six shared span/layout text helpers
  (`attrs_for`, `attrs_for_span`, `cosmic_to_bitras`, `spacing_em`,
  `stretch_from_number`, `text_layout_key`) moved from four copies
  in the backend `text.rs` files into the new `bitras-textlayout`
  crate (F-211, eval D-04 partial -- glyph atlases stay per-backend).
- Gradients now hold an open stop list (`stops: Vec<GradientStop>`) instead
  of a fixed `[GradientStop; 32]` array plus `stop_count`; the silent
  32-stop cap and SVG resampling are gone, so 40+ stop ramps survive core,
  SVG, every backend, the animation bridge and iced (F-208, eval D-11).
  `Gradient`/`LinearGradient`/`RadialGradient`/`SweepGradient` are no longer
  `Copy` (they stay `Clone`); OpenGL radial shaders keep their 32-stop
  uniform fast path and switch to the shared radial mesh above 32 stops
  (Vulkan/WebGPU already use meshes).
- The software analytical gradient sampler (Decal, varying-alpha,
  projective, dithered and non-sRGB gradients) reuses one coverage mask
  across draws instead of allocating and zeroing a surface-sized `Mask`
  per gradient; reuse clears only the previous path's footprint (F-201,
  eval D-31).
- `bitras-core` emits a build-time `cargo:warning` when every SVG paint
  feature is disabled, so a `--no-default-features` build cannot silently
  render empty SVG text/gradients (14-#17).
- Toolchain floor is explicit: the workspace needs Rust 1.93
  (`bitras-iced` tracks iced 0.15-dev), while crates without `bitras-iced`
  keep `rust-version = "1.90"` and are checked on 1.90 in a dedicated CI
  job (F-199).
- Software parallel banding is opt-in (`BITRAS_BANDING=1`,
  `SoftwareBackend::set_banding`) instead of automatic for large frames:
  the default path no longer copies the command stream per band or spawns
  cold per-band backends (F-198).
- Software `DrawImage` with a full UV rect reuses a cached decoded pixmap
  (16 images / 64 MiB per backend, LRU) instead of cloning the store's RGBA
  buffer every frame; cropped and mipmapped draws stay per-frame (F-197).
- Software `PushLayer`/`PopLayer` recycle their screen-sized surfaces
  instead of allocating and freeing one per layer per frame (F-196).
- Image decode defaults are now 48 MP / 64 MiB (was 16 MP / 32 MiB),
  configurable at runtime through `BITRAS_MAX_IMAGE_PIXELS` /
  `BITRAS_MAX_IMAGE_BYTES`; a failure is reported once per handle with
  the reason.
- `image_store::register_image` returns
  `Result<u64, ImageStoreError>` and is `#[must_use]`.
- Backend auto-selection follows iced's contract: explicit backend,
  then `BITRAS_BACKEND`, then a display-server GPU backend (OpenGL,
  then Vulkan), then software with a logged reason.
- Library diagnostics go through the env-gated `bitras_error!` /
  `bitras_warn!` / `bitras_info!` facade (`BITRAS_LOG`).
- The animation crates are versioned `0.3.3` with the rest of the
  workspace.

### Fixed

- OpenGL glass inside an isolated layer reads the layer's backdrop and
  composites into that layer's framebuffer instead of sampling and
  drawing against the main framebuffer, which made the panel disappear
  under the layer content (F-202, eval D-35).
- OpenGL masked arithmetic layers use the arithmetic kernel with the
  mask multiplying the source (they previously fell back to a generic
  SourceOver composite), and nested arithmetic composites into the
  parent layer target instead of the main framebuffer (F-203,
  eval D-35/F-096).
- OpenGL drop shadows inside isolated layers, named surfaces and masks
  composite into the current target instead of the main framebuffer,
  so layer opacity, isolation and offsets now apply to the blurred
  shadow (F-204, eval D-35/F-096).
- Stroke miter joins honor `stroke-miterlimit` (`PathStroke::miter_limit`)
  instead of a fixed limit of 4, so sharp SVG corners and programmatic
  strokes keep their spikes up to the requested limit; values below 1 or
  non-finite fall back to the SVG default (F-207, eval D-09).
- Round stroke caps and joins adapt their segment count to the stroke
  radius (0.25px chord error, at most 128 segments) instead of the fixed
  12-gon / 15-degree step, so thick round borders and zero-length round
  dots stay smooth in every backend (F-206, eval D-08).
- OpenGL glass panels and drop shadows whose padded blur region exceeds
  4096px now blur a downscaled copy of the region and upsample it,
  instead of dropping the backdrop blur and painting a flat tint
  (glass) or a hard rectangle with a fabricated alpha (shadow). The
  screen-space blur radius, corner mask and fresnel stay unchanged
  (F-205, eval D-34).
- Vulkan and WebGPU accept up to 255 nested clip paths (the D24S8 stencil
  counter was mistaken for an 8-level budget); deeper paths still warn
  once and the frame continues.
- Garbage or truncated SVG documents and non-font payloads fail loudly
  instead of producing empty geometry or a silent fallback face.
- `Svg::from_path` reads the application-supplied file (bounded by the
  4 MiB cap); a missing/unreadable file warns once instead of drawing
  nothing.
- `pop_transform` underflow is a no-op, not a panic.
- `TrayConfig` defaults are project-neutral; downstream consumers set
  their own identity explicitly.
- PNG/JPEG EXIF orientation and animated GIF/APNG byte caps are
  honoured in the iced integration.

## [0.3.3] - 2026-12-14

### Added

- Vulkan WSI present path (`BITRAS_VULKAN_PRESENT=1`, Xlib/XCB/Wayland)
  with `FrameStats.present_path == "vulkan"`; failures fall back to the
  copy path in the same frame, and WSI disables itself after three
  consecutive failures.
- Vulkan frames-in-flight: the previous scene fence is retired at the
  start of the next frame, not at submit.
- `BackendSurface` window-present hooks and `NativeWindowHandles` /
  `NativeWindowPlatform` in `bitras_core::backend`.

### Changed

- `BITRAS_GPU_PRESENT` and `BITRAS_VULKAN_PRESENT` are explicit-enable
  allowlists: only `1`/`true`/`on`/`yes` enable the GPU present path
  when the variable is set; unset still defaults to on.
- A softbuffer context/surface failure no longer aborts Vulkan
  compositor init; the WSI path continues without the copy fallback.
- HiDPI screenshots scale the command stream by the window scale factor,
  so logical scene units fill the physical image.

### Fixed

- OpenGL scissor intersection no longer grows negative-origin damage or
  clip boxes.
- Vulkan mono and colour atlas uploads use separate staging offsets, so
  updating both atlases in one frame cannot corrupt mono glyph data.
- SVG CDATA content stays literal through entity decoding.
- Gradient strokes fall back to the solid first-stop stroke when the
  gradient cannot be resolved.
- OpenGL present reports a failed default-framebuffer blit, and a
  successful EGL swap resets the failure budget.
- Self-intersecting contour splitting is budgeted, bounding the
  worst-case quadratic scan.

## [0.3.2] - 2026-12-13

### Changed

- OpenGL rect clips use the hardware scissor with CPU-computed
  intersection and no longer consume stencil bits, so rect nesting is
  unbounded. Path clips keep the stencil stack and its depth-8 warning.

## [0.3.1] - 2026-12-13

### Changed

- Cosmic-text unification: the shipped lock resolves exactly one
  `cosmic-text 0.19.0`; the iced 0.14 unification vendoring and its
  workspace-root patch are documented in `docs/cosmic-text-unification.md`.

## [0.3.0] - 2026-12-13

### Added

- Verified-remainder feature round covering tiny-skia/glifo patterns,
  richer text shaping, and Vulkan frames-in-flight groundwork. See
  `API_CHANGES.md` for the full list.

Earlier releases are documented in `API_CHANGES.md`.
