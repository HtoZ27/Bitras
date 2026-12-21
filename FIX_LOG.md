# Fix Log -- BITRAS Render

كل إصلاح مرقم مع Severity وسبب وحل.

> **Archive split (2026-12-20):** the full entries live in
> [`docs/fix-log/`](docs/fix-log/); this file is the compact index. Add new
> entries to the archive for the current period, then run
> `python3 scripts/check-fix-log.py --fix` to refresh the index.
> Historical entries are never rewritten.


## Archives

| Period | Entries | File |
|---|---:|---|
| June 2026 | 7 | [`docs/fix-log/2026-06.md`](docs/fix-log/2026-06.md) |
| December 2026 -- early (7-9 Dec) | 62 | [`docs/fix-log/2026-12-early.md`](docs/fix-log/2026-12-early.md) |
| December 2026 -- mid (10-15 Dec) | 114 | [`docs/fix-log/2026-12-mid.md`](docs/fix-log/2026-12-mid.md) |
| December 2026 -- late (16-17 Dec) | 121 | [`docs/fix-log/2026-12-late.md`](docs/fix-log/2026-12-late.md) |

## Index

| Entry | Archive |
|---|---|
| F-001: Dead Code + FrameTiming + Clippy Cleanup | [`2026-06`](docs/fix-log/2026-06.md) |
| F-002: R-001 Review Fixes | [`2026-06`](docs/fix-log/2026-06.md) |
| F-003: Rounded Rect -- 4 Radii Fix | [`2026-06`](docs/fix-log/2026-06.md) |
| F-004: Glyph Cache Eviction (Memory Leak) | [`2026-06`](docs/fix-log/2026-06.md) |
| F-005: Scratch Pixmap -- Reusable Pixmap per Glyph | [`2026-06`](docs/fix-log/2026-06.md) |
| F-006: DrawImage TODO (Deferred) -> [x] Resolved | [`2026-06`](docs/fix-log/2026-06.md) |
| Protocol Violations | [`2026-06`](docs/fix-log/2026-06.md) |
| F-007: Reference-Verification Defects (iced integration + core scaling) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-008: Image Rotation + Filter Method (iced parity) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-009: Rich Text Spans -- full iced Span properties | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-010: Full Backend Parity -- span properties on GPU + Nearest on Vulkan/WebGPU | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-011: WebGPU Backend Wiring (N5) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-012: Image `border_radius` + `snap` (#47, closes S4) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| Communication Log | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-013: Fill rule plumbing (iced `geometry::fill::Rule` -> batcher) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-014: Canvas `geometry::Renderer` for BitrasRenderer (N1, phase A) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-015: Linear gradient mesh left Pad regions unpainted (GPU) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-016: Linear gradient fills for path (canvas) nodes | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-017: Canvas `fill_text` routes to a shaped Text node (tiny-skia parity) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-018: Stroke caps, joins and dash patterns end-to-end (canvas + GPU parity) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-019: SVG `stroke-dasharray`/`stroke-dashoffset` parsed and threaded through all backends | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-020: Gradient spread Repeat/Reflect on all four backends (#21/#22) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-021: SVG `<use>` shadow-tree clones (#52, parser-side) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-022: SVG `<clipPath>` on shapes and groups (#52) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-023: SVG `<image>` with base64 data URIs (#52) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-024: SVG markers (`marker-start/mid/end`) (#52) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-025: SVG `<pattern>` fills via tiled clones (#52, #27) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-026: SVG `<tspan>` runs (absolute x/y, dy) (#11) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-027: SVG `feColorMatrix` shape filters (#37, first filter slice) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-028: Partial damage repaint (#56/#57) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-029: SVG `vector-effect="non-scaling-stroke"` (#72) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-030: SVG text baseline anchoring (`VerticalAlign::Baseline`) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-031: Partial damage on Vulkan/WebGPU (completes #56) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-032: Isolated opacity layers for SVG groups (#33) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-033: Blend modes on isolated layers (#30/#31) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-034: SVG `<mask>` luminance masks (#34/#52) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-035: SVG `feGaussianBlur` shape filters (#42) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-036: SVG `feFlood` + `feOffset` (#37/#41 subset) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-037: Wire adaptive quality policy into compositor telemetry (#63) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-038: Real isolated layers on Vulkan (blend/mask/blur/offset) (#30-36) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-039: Real isolated layers on WebGPU (blend/mask/blur/offset) (#30-36) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-040: SVG `feComponentTransfer` shape filters (#38) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-041: Raise gradient stop cap 8 -> 16 (#29) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-042: `GradientSpread::Decal` tile mode (#23) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-043: Hairline strokes (width 0 = 1px) (#16) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-044: Text letter-spacing (tracking) (#10) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-045: Sharp text shadows (#4) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-046: Trim path effect (#17 subset) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-047: Separate start/end stroke caps (#15) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-048: Conic path verb (#18) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-049: Corner path effect (#17 subset) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-050: Discrete + Sum path effects (#17 remainder) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-051: Text outlines via offset stamps (#4 remainder) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-052: Alpha masks (`mask-type="alpha"`) (#34 remainder) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-054: `feMorphology` neighborhood filters (#39) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-055: `feConvolveMatrix` kernel filters (#40) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-056: Text ellipsize (truncation) (#6) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-057: SVG CSS subset -- `style=""` and `<style>` rules (#52 remainder) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-058: SVG filter chains (subset) (#52 remainder) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-059: Premultiplied gradient interpolation (#26) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-060: `feTurbulence` + `feDisplacementMap` (#41 subset) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-061: Focal (two-circle) radial gradients (#24) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-062: Gradient interpolation color spaces (#25) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-063: Inverse fill rules (#20 remainder) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-064: General backdrop-filter command (#35) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-065: Clip combine operations (Intersect/Difference) (#36) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-066: Ordered filter chains (multiple layer primitives) (#52 remainder) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-067: Shadow mask blur styles (#42) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-053: Scene-node opacity as isolated layers (#33 remainder) | [`2026-12-early`](docs/fix-log/2026-12-early.md) |
| F-068: Ordered dithering for gradient banding (#28) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-069: Image repeat modes + nine-slice (#49/#50) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-070: Occlusion culling in the optimizer (#59) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-071: Fake-bold text emboldening (#9) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-072: Image mipmaps (trilinear minification) (#48) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-073: Gradient text fill (#5) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-074: feMerge + feComposite(over) chain prims (#52 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-075: Image fills for rects and paths (#27 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-076: feDiffuse/feSpecularLighting (#41 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-077: Bicubic image sampling (#48 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-078: Arithmetic blend mode (#32) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-079: SVG split command cache (#53) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-080: Software backdrop blur cache (#58, software scope) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-081: Verify #63 library-only modules are consumed (#63) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-082: Asynchronous image decode (#54) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-083: Animated GIF playback (#51, GIF scope) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-084: SDF text rendering on all four backends (#7) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-085: Parallel software layer passes (#61, software scope) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-086: Shared image-atlas batching (#62) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-087: SVG text rotation + element scale (#11 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-088: Animated PNG playback (#51 complete) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-089: Upgrade wgpu 30 -> 31 (reference evaluation) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-090: Evaluate three new marjaa references (no code change) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-091: Evaluate iced-master (0.15-dev) + cosmic-text-main direction | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-092: Input-region helper from alpha (#66) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-093: Parallel separable shadow blur (#61 remainder, software) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-094: Scene pattern fill (#27 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-095: Software SVG raster cache (#53, software scope) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-096: feComposite in/out/atop/xor/arithmetic (#52 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-097: Strict GPU-test skips + explicit CI scoping (C1) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-098: Stored golden-image regression tests (C2) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-099: bench-compare on vello_cpu 0.4 with text + multithreading (C3) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-100: Unified SVG parser-limit failure semantics (B1) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-101: Declared per-backend limits in the public API (A1-A3, C4) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-102: Text hinting policies + OpenType font features (#9 remainder, B3) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-103: Pattern/image text fill (#5 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-104: Scene pattern affine transform (#27 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-105: Generic node mask filter (#42 remainder, software scope) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-106: Named SVG filter graphs (#52/#44 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-107: Mask style on OpenGL layers (#42 GPU remainder, GL slice) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-108: Mask style on Vulkan/WebGPU layers (#42 complete) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-109: Opt-in ordered dithering on GPU gradients (#28 complete) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-110: OpenGL backdrop blur cache (#58 GL slice) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-111: OpenGL DrawSvg raster cache (#53 GL slice) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-112: Parallel banded software execution (#61 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-113: #66 host-consumption verification (no code change) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-114: Backdrop blur cache on Vulkan/WebGPU (#58 complete) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-115: DrawSvg tessellation cache on Vulkan/WebGPU (#53 complete) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-116: filter effects regions + primitive subregions | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-117: separable blend modes on OpenGL (dst-copy + sep shader) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-118: independent displacement maps (turbulence-generated) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-119: multi-entry LRU caches with byte budgets | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-120: raised VK/WG layer nesting depth cap | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-121: variation-axis settings via vendored cosmic-text patch (#8) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-122: #66 Wayland input region completed in the host app | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-123: custom WGSL shaders, narrow slice (#43 reopened) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-124: named-surface filter graphs on all backends (#37/#38/#44 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-125: scene-level non-scaling stroke (#72 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-126: pixel-perfect hit testing API (#74) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-127: gradient stop cap 16 -> 32 (#29 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-128: COLRv1 layered glyph rendering (#68) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-129: GL multi-atlas image pool (#70) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-130: CSS combinators + compounds in SVG subset (#52 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-131: SVG `<textPath>` (#52 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-132: percentage dasharray lengths (#52 remainder) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-133: assessed deferrals for the remaining catalog items | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-134: adversarial-review criticals fixed (F-01/F-02/F-03/F-10/F-11/F-13 + doc honesty) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-135: assessed dispositions for the remaining review items (F-05/F-06/F-09/F-14/F-15) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-136: bitras-animation IR core + bitras adapter (v0.1) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-137: bitras-animation v0.2 -- path morphing, gradient tracks, clip rects | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-138: bitras-animation v0.3 -- spring baking + Lottie subset compiler (plan sec.19) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-139: real-file spike + perf measurement (plan sec.19.7) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-140: gradient fills in the Lottie compiler + L0 pixel verification | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-141: gradient stroke closed as core-blocked; stroke/parenting pixel-verified | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-142: Mixer implemented for end users (consumer-gate correction) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-143: closure pass -- skew, trim, text/image/precomp, animated shapes, release cut | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-144: honesty gap fixes + SpringDriver + earlier-roadmap closure (sec.19.10) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-145: perf-plan execution pass (phases 0/1/2 slices + gate) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-146: differential golden tests + optional SIMD flattening (#71) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-147: decision protocol -- end-user choices restored, lenient morph option | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-148: plan-completion review (all plans audited against code) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-149: review findings fixed -- dasharray test, evaluator doc, image counters | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-150: adversarial-audit defect fixes -- software clip/layer + iced screenshot/stroke | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-151: GPU present via EGL window surfaces (X11 + Wayland), adapter fix | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-152: adversarial-audit remainders D-10/D-03/D-06/D-15/D-17/D-43/D-48 (2026-12-13) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-153: second adversarial-audit remainder pass (2026-12-13) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-154: reference-driven features -- gradient strokes, colour glyphs, VK layer pool, verified MSRV (2026-12-13) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-155: CI GPU job aligned with vello's proven setup; software profile recorded (2026-12-13) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-156: GL rect-clip scissor fast path (stage-1 hybrid clip) (2026-12-13) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-157: software tile-blit runs + Fedora Sway Wayland gate rerun (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-158: Vulkan WSI present + frames-in-flight; GL clip tessellation cache (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-159: GNOME/KDE live gates green; Vulkan WSI default on (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-160: OpenGL exact path clips at any depth (femtovg clip bit + winding) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-161: 2026-12-14 adversarial-review fixes (D-1..D-11) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-162: vendor-gate regression (F-162a) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-163: NOTES Phase 0 -- backend selection and file SVG (F-163a/b) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-163 (cont.): NOTES Phase 0 -- EXIF and animation budget (F-163c/d) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-164: NOTES Phase 0 -- OpenGL screenshots (B-010) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-165: NOTES Phase 0 -- embedded font budget and explicit rejection (B-005) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-166: NOTES Phase 0 -- SVG cache parity and persistent parser (B-007) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-167: NOTES Phase 0 -- documentation matches the code (B-011) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-168: NOTES Phase 0 -- formatting gate (B-017) (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-169: strict GPU gate -- serialize EGL test setup (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-170: B-008 packaging manifests and staged-publish boundary (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-171: B-009 one blocking CI workflow (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-172: B-012 -- public API facade covers the scene building blocks (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-173: B-013 -- image store isolation, explicit registration and reset (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-174: B-014 -- incremental eviction for bounded caches (2026-12-14) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-175: B-006 -- WebP decoding, configurable image caps, named decode failures (2026-12-15) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-176: B-008 -- internal-only packaging boundary enforced (2026-12-15) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-177: B-015 -- complete iced example + install/migration guide (2026-12-15) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-178: Lottie time remapping reported instead of silently ignored (2026-12-15) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-179: B-016 -- Lottie support table in README + named animation CI gate (2026-12-15) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-180: B-019 -- remove the browser/WebGPU platform claim (2026-12-15) | [`2026-12-mid`](docs/fix-log/2026-12-mid.md) |
| F-181: published performance measurements, 2026-12-16 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-182: expanded Lottie compiler guide + runnable minimal example (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-183: screenshot auto-exit no longer reports failure for a written PNG (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-184: merge upgrade/iced-0.15-dev into main (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-185: refresh bench-compare lockfile to 0.3.3 manifests (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-186: tick section-0 clean criteria 1 and 7 with recorded evidence (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-187: neutral tray identity; private consumer references genericized (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-188: pop_transform underflow is a no-op, not a panic (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-189: env-gated logging facade (BITRAS_LOG); migrate library stderr (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-190: reject garbage SVG documents and font payloads (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-191: root hygiene (CONTRIBUTING, A2 evidence move) and first doc-tests (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-192: private downstream names removed from code comments (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-193: private project names genericized across docs and logs (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-194: explicit screenshot and image-failure contracts (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-195: Vulkan/WebGPU clip depth is 255, not 8 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-196: opt-in software timings and pooled layer surfaces (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-197: decoded image pixmaps reused across frames (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-198: parallel banding is opt-in (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-199/F-200: MSRV split and build-time SVG feature warning (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-201: analytical gradient masks are recycled (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-202: OpenGL nested glass uses its parent layer (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-203: OpenGL masked and nested arithmetic layers (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-204: OpenGL drop shadows target the current layer (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-205: OpenGL blurs oversized glass/shadow regions at reduced resolution (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-206: Round stroke caps/joins scale their segment count with the radius (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-207: Stroke miter joins honor `stroke-miterlimit` and `PathStroke::miter_limit` (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-208: Gradients keep an open stop list instead of a fixed 32-stop cap (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-209: WebGPU presents directly to the window surface (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-210: One leaf Color/Rect shared by core and animation (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-211: Shared text-layout helpers extracted from the four backend text.rs copies (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-212..F-214, F-215..F-217: hash centralization, const constructors, panic-surface removal, layout-meta isolation, theme relocation, WebGPU timing parity (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-218 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-219 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-220 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-221 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-222 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-223 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-224 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-225 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-226 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-228 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-229 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-231 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-232 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-233 (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-234..F-235: Lottie additive static masks (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-238: Batcher recording-pass layer bounds, sized software layers, shared-stream banding (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-240: Banding P1a memcpy blit + P1b persistent band pool (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-241: Recording-bucketed banding, equal bands, DrawImage fallback (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-242: Adversarial-review fixes for bucketed banding (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-243: Hybrid blit -- frame_cleared gate for the memcpy band blit (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-244: SDF-text banding oracle + banded counter aggregation (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-245: Band-count rule from mathematical sweep (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-246: Hybrid vello_cpu backend (opt-in, per-frame fallback) (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-247: Direct row-span glyph blit in software backend (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-248: Precomputed blit spans for cached mask tiles (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-250: Content-sized layer targets for the OpenGL backend (D-31) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-249: WebGPU mask-style uniform buffer sized to the WGSL Push struct (2026-12-16) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-251: vello_cpu path encodes frame PNG from its own pixmap (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-252: Content-sized leaf-plain layer targets for WebGPU (D-31) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-253: Content-sized leaf-plain layer targets for Vulkan (D-31) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-254: Shared shaping loop extracted to bitras-textlayout (D-04 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-255: Software backend shaping migrated to the shared shape_run (D-04 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-256: Shared CPU atlas packer and layout cache for Vulkan/WebGPU (D-04 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-257: OpenGL layout cache migrated to the shared LayoutCache (D-04 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-258: Software layout cache migrated to the shared LayoutCache (D-04 completion) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-259: Lottie layer visibility windows compile to Visible tracks (D-43 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-260: Subtractive and inverted Lottie masks, plus adapter mask inheritance fix (D-43 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-261: Lottie time remapping baked at composition-frame steps (D-43 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-262: Animated additive Lottie masks (MaskPath tracks) (D-43 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-263: Animated subtractive/inverted Lottie masks (D-43 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-264: Time remapping inside precompositions (D-43 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-265: Core `Group` nodes with recursive batcher emission (D-43 groundwork) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-266: Gaussian Blur layer effects via core Group nodes (D-43 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-267: Nested content-sized plain layers on WebGPU (D-31 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-268: Filtered layers inside sized ancestors on WebGPU (D-31 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-269: Nested content-sized plain layers on Vulkan (D-31 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-270: Filtered layers inside sized ancestors on Vulkan (D-31 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-271: Separable/arithmetic blends as sized candidates (D-31 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-272: Surface displacement maps inside sized layers on WebGPU (D-31 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-273: Surface displacement maps inside sized layers on Vulkan (D-31 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-274: Filtered layers as sized candidates on OpenGL (D-31 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-275: Intersect masks as sequential clip levels (D-43 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-276: Lone difference masks compile as additive (D-43 slice) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-277: Native mono text rendering on the vello_cpu path (D-04 follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-278: Native raster images on the vello_cpu path (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-279: Dashed/gradient strokes and blur layers on the vello_cpu path (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-280: Layer offsets on the vello_cpu path (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-281: Conic path segments on the vello_cpu path (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-282: Clip-rule honesty + InverseEvenOdd fills on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-283: All gradient interpolation spaces + Decal spread on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-284: SVG documents on the vello_cpu path (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-285: Non-scaling stroke flag accepted on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-286: Named surfaces on the vello_cpu path (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-287: PushMask layers via capture-and-multiply on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-288: Morphology/convolve layer filters via CPU capture on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-289: Hyperbolic conics (w > 1) on the vello_cpu path (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-290: Inverse/Difference clips via captured coverage on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-291: Displacement/lighting layer filters via CPU capture on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-292: Turbulence layer filters via CPU capture on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-293: Dithered gradients admitted on vello_cpu (verified identity) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-294: Surfaces under active clips on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-295: InverseNonZero fills and outside-NonZero clips on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-296: Arithmetic layer blends via backdrop replay on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-297: Nested same-slot surfaces on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-298: Glass/backdrop filters via backdrop replay on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-299: Color glyph (COLR) bitmaps on the vello_cpu path (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-300: Pattern-filled text on the vello_cpu path (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-301: SDF text via tinted distance-field bitmaps on vello_cpu (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-302: Non-SourceOver masked/filtered layer blends via CPU composite (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-303: Blur + mask-style finish on captured layers (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-304: Clippy cleanup on vello_cpu (no behavior change) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-305: Stack-generalized capture pools -- nested masked/filtered/clip captures (vello gap follow-up) (2026-12-17) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-306: Repository hygiene batch -- fix-log split, CI triggers, vendor/size/panic guards, workspace metadata (2026-12-20) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-307: Refresh serde_json to 1.0.157 for RustSec advisories (2026-12-20) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-308: Use the user-edited Bitras artwork for the icon and social preview (2026-12-20) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-309: G-004 -- shared headless EGL test harness with retryable display init (2026-12-21) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-310: G-003 -- Hardware-GL sw-vs-gl gate with JSON artifacts and self-hosted CI runner (2026-12-21) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-311: G-002 -- WebGPU SIGSEGV root cause (Vulkan loader debug-utils race) and lock removal (2026-12-21) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-312: G-005 -- Pin CI Rust/Clippy 1.99.1 and document upgrade policy (2026-12-21) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
| F-313: G-007 -- Host-independent A2 fonts, deterministic references and blocking gate (2026-12-21) | [`2026-12-late`](docs/fix-log/2026-12-late.md) |
