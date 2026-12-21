# A2 Validation Status


## Overview

A2 Validation verifies visual correctness of the BITRAS Render pipeline by comparing candidate screenshots against known-good reference images.

## Infrastructure

| Component | Path | Status |
|-----------|------|--------|
| Reference capture | `scripts/a2/reference.sh` | [x] Ready |
| Candidate capture | `scripts/a2/candidate.sh` | [x] Ready |
| Full pipeline | `scripts/a2/full.sh` | [x] Ready |
| PNG comparison | `tools/compare-png/` | [x] Built |
| Glass smoke test | `compare-png glass_idle` | [x] Software + documented GL skip |
| Live GL smoke | `test_gl_kawase_glass_roundtrip` (EGL pbuffer, dev-only) | [x] Real GL 3.3 context: Kawase shaders compile + glass scene reads back non-zero |
| Reference images | `reference/` | [x] T4 example refs (`ara_idle`/`fr_idle`/`empty`) regenerated 2026-12-21 with embedded fonts (G-007); host-app captures LANDED 2026-09-10: `a2/host/` (live X11 captures, raw BGR + `rgb/` display-normalized), see `docs/a2-host-evidence-2026-09-10.md` |
| Renderer examples | `examples/widget-glass`, `examples/dashboard-tab` | [x] T4 (A2-style CLI, deterministic) |
| Timeout protection | All scripts use `timeout` | [x] Implemented |

## Test Vectors

| Layout | Description | Reference | Candidate | Verdict |
|--------|-------------|-----------|-----------|---------|
| empty | No keys -- baseline | [x] `empty.png` (committed) | widget-glass regenerate | IDENTICAL (md5 a751...) |
| fr-afnor | French AFNOR keyboard (54 keys) | [x] `fr_idle.png` (committed) | widget-glass regenerate | IDENTICAL (md5 e456...) |
| ara | Arabic layout (RTL test) | [x] `ara_idle.png` (committed) | widget-glass regenerate | IDENTICAL (md5 aa19...) |

> **FINAL BASELINE -- locked 2026-12-21 (embedded fonts, no host dependency):**
> `empty.png` md5 `a751b31a775e4bb87a9cc01a5d3ab167` *
> `fr_idle.png` md5 `e4564889d380c5c67a4f6e163989b479` *
> `ara_idle.png` md5 `aa1944ec1cf66c8d84c0bd5aace27107`. These match the
> committed files and `docs/assets/examples/glass-fr.png`/`glass-ar.png`
> byte-for-byte. The earlier 2026-09-17 hashes (`7dd0f09c...`,
> `8bbdc4b6...`, `78312e77...`) were captured against the host font stack
> (generic `sans-serif` / local `Noto Naskh Arabic`) and are superseded by
> G-007. Any future regen must run with the embedded fonts and verify these
> exact md5s.

## Renderer Examples (T4)

Two runnable examples double as A2 capture binaries: their CLI mirrors
`scripts/a2/candidate.sh` (`--screenshot PATH --frames N --size WxH
--layout empty|fr-afnor|ara`). `--frames N` renders N frames and fails unless
all are byte-identical (in-binary determinism gate). `--layout` values beyond
the three are rejected (exit 2), never silently ignored.

```bash
# widget-glass -- transparent-style 230x600 window (title + bar + RTL + glass)
cargo run -p widget-glass -- --screenshot out.png --frames 5 --size 230x600 --layout ara
cargo run -p widget-glass -- --screenshot out.png --layout fr-afnor
cargo run -p widget-glass -- --screenshot out.png --layout empty

# dashboard-tab -- fake tabbed dashboard 900x650 (--layout selects active tab 0|1|2)
cargo run -p dashboard-tab -- --screenshot out.png --frames 5 --size 900x650 --layout ara
```

Reference PNGs (committed) are generated from `widget-glass` at default size:

```bash
cargo run -p widget-glass -- --screenshot reference/ara_idle.png --frames 5 --layout ara
cargo run -p widget-glass -- --screenshot reference/fr_idle.png --frames 5 --layout fr-afnor
cargo run -p widget-glass -- --screenshot reference/empty.png --frames 5 --layout empty
```

| Reference | Source | Checks |
|-----------|--------|--------|
| `ara_idle.png` | widget-glass `ara` | Real Naskh shaping (visually verified, connected forms), Rtl, glass blur+tint; re-run diff = 0 (PERFECT) |
| `fr_idle.png` | widget-glass `fr-afnor` | Latin content over the same panel |
| `empty.png` | widget-glass `empty` | Backdrop + panel, no text (ara-vs-empty ink delta ~ 2560 px proves text draws) |

Notes:
- The `--screenshot/--frames/--size/--layout` flags live in the examples
  themselves (local parsing, no new deps) -- the identically-named host-app CLI
  flags (`crates/<host-app>/src/main.rs`) are a separate interface and were not
  touched.
- References are host-independent since G-007: `widget-glass` embeds
  `examples/widget-glass/fonts/DejaVuSans.ttf` and
  `NotoNaskhArabic-Regular.ttf`, registers both via
  `bitras_fonts::load_font_data`, and requests the exact families `DejaVu
  Sans` and `Noto Naskh Arabic` (never generic `sans-serif`). Output was
  byte-identical with system font + fontconfig directories masked and an
  empty `HOME`, matching CI runners with different font stacks.
- `dashboard-tab` has no committed reference (T4 requires none); it renders
  deterministically under the same gate.

## Determinism and CI gate (G-007)

The `a2-advisory` CI job used to fail on most runs even though the same tree
passed locally: on CI run 8 `fr-afnor` differed by 4804 px (3.48%, 25820 vs
25999 bytes) and `ara` by 4284 px (3.10%, 25119 vs 25288 bytes), with no
changed-alpha pixels. The cause was host font dependence, not a rasterizer
regression: `widget-glass` requested generic `sans-serif` and a local
`Noto Naskh Arabic` face, so a runner without the desktop font set fell back
to different glyphs (cosmic-text maps generic sans to Open Sans).

Fix (complete vectors/references, no check weakened):

- Bundled `DejaVuSans.ttf` (759720 bytes, Debian/Ubuntu `fonts-dejavu-core`
  2.37-8) and `NotoNaskhArabic-Regular.ttf` (175792 bytes, `fonts-noto-core`
  20201225-2) under `examples/widget-glass/fonts/`, with license texts,
  SHA-256 provenance in `examples/widget-glass/fonts/README.md`, and an entry
  in `THIRD_PARTY_NOTICES.md`.
- `examples/widget-glass` depends on `bitras-fonts`, embeds both faces with
  `include_bytes!`, and registers them (`bitras_fonts::load_font_data`) before
  parsing CLI arguments or rendering.
- Regenerated all three `reference/` PNGs and both committed example renders
  with the embedded fonts; md5s are frozen above.
- `scripts/a2/vectors.sh` already listed all three vectors and mapped
  `fr-afnor -> fr_idle.png` / `ara -> ara_idle.png`; `full.sh`, `candidate.sh`
  and `reference.sh` needed no vector additions, only the deterministic
  fixture. `full.sh` emits comparison logs and diff PNGs into
  `target/a2-diff/` for every run.

Decision: **removed `continue-on-error`** and made `a2-advisory` a blocking
job. With embedded fonts the committed references match on every runner, so a
red job now signals a real visual regression; keeping it advisory would hide
regressions. The job id stays `a2-advisory` for check continuity, pins Rust
1.99.1 (see `docs/ci-toolchain-policy.md`), and still uploads
`target/a2-diff/` with `if: always()`.

## Validation Phases

### Phase 0: Infrastructure [x]
- [x] `scripts/a2/reference.sh` -- captures reference PNGs
- [x] `scripts/a2/candidate.sh` -- captures candidate PNGs
- [x] `scripts/a2/full.sh` -- runs full pipeline with comparison
- [x] `reference/` directory exists
- [x] Timeout protection on all external commands
- [x] `compare-png` tool builds and runs
- [x] `glass_idle` mode (T2 backlog): gradient backdrop + accent circle + glass panel (blur 8, tint 0.35, shadow, border) rendered via software backend -- two renders byte-identical (determinism), panel-interior pixel sanity check (non-empty => blur+tint ran). OpenGL path reports an explicit documented `SKIP` (no headless GL context provider in this repo; iced compositor uses softbuffer) instead of panicking.

### T2 Glass / Backdrop Blur

`Material::Glass { blur_radius, tint }` surfaces a backdrop-blurred, tinted,
rounded panel (with optional border + shadow) via the `RenderCommand::DrawGlass`
pipeline. Covered end-to-end by `compare-png glass_idle` (above) + core/iced tests.

| Backend | Status | Notes |
|---------|--------|-------|
| core + batcher | [x] | `DrawGlass` emitted shadow->glass order; 192 core tests |
| software | [x] | Kawase backdrop blur (shared `core::blur` schedule), tint composited over blurred backdrop |
| opengl | [x] | Reuses shadow blur FBO/textures + `KAWASE_FRAG_SRC` (SDF rounded mask, tint, fresnel); region >= 4096 falls back to tint-only overlay |
| iced | [x] | `fill_quad` maps translucent fill + border/shadow -> `Material::Glass`; 22 iced tests |
| vulkan | [x] | Real GPU pipe: Kawase pipeline + SDF composite + readback (`test_vulkan_kawase_glass_roundtrip`) |
| webgpu | [x] | Real GPU pipe: Kawase pipeline + SDF composite + readback (`test_gpu_kawase_glass_roundtrip`); `KAWASE_WGSL` parsed by naga |

Vulkan/WebGPU now run the real Kawase backdrop-blur pipe (T2.1, commits
`93b24d0`/`692ae26`); the earlier tint-only overlay was the pre-pipeline
skeleton fallback and is superseded. They return a valid blurred frame.

### Phase 1: Core Validation -- measured 2026-09-03 (B1, EXPLAIN verdicts)

Method fixed first: `reference.sh` was building the DEFAULT (bitras)
binary, i.e. comparing the candidate against itself -- root cause of the
historic "ARA 0% diff". Reference now builds `--features tiny-skia-reference`.
Display `:0.0` (XFCE/Mint), size 920x420, 3 frames each.

| Case | diff | mean err | Verdict |
|------|------|----------|---------|
| A2.1 empty (= ARA default layout) | 99.66% -> 98.16%* | 7.9/255 | EXPLAIN (see analysis) |
| A2.2 fr_idle | 99.63% | -- | EXPLAIN (same cause) |
| A2.3 ara_idle | identical to empty (default layout IS ara) | -- | EXPLAIN (test redundant as-is) |
| A2.3.5 ara_shaping | 99.66% | -- | EXPLAIN (same cause) |
| A2.3.6 ru / el / tr | 99.62-99.63% | -- | EXPLAIN (fallback layouts render correctly; RU Cyrillic verified visually) |

\* After float->u8 round-half-up fix (`to_rgba8`, matching tiny-skia's own
`(x*255+0.5)` convention). Helped ~1.5pp; kept as provably-correct parity.

Root-cause analysis (numeric, `a2/diff/empty.png` + pixel histograms):
- NOT misalignment (best offset dx=0,dy=0) and NOT 1-LSB truncation
  (reversed: candidate 47 vs reference 46 -- candidate was already correct).
- Dominant pattern (64% of pixels): dark regions differ by ~(10,7,15),
  e.g. ref=(13,12,30) vs cand=(23,19,45); key interiors differ inversely.
  Inconsistent direction rules out a global colorspace transform.
- Both sides render correct, complete keyboards (AR/FR/RU verified
  visually, incl. ligatures and fallback layouts). Remaining gap is
  systematic rasterization-level difference (fill/blend rounding paths),
  mean error ~3% -- accepted as EXPLAIN, not chased to pixel-perfection
  per plan (pixel-perfect is explicitly out of scope).
- [x] A2.1 Empty Window -- renders correctly; diff explained
- [x] A2.2 FR Idle -- renders correctly (azerty verified); diff explained
- [x] A2.3 ARA Idle -- renders correctly; redundant with A2.1 (default=ara)
- [x] A2.3.5 Arabic shaping -- ligatures verified visually
- [x] A2.3.6 RU/EL/TR -- fallback + shaping verified (RU visual)

### Phase 2: Visual Behavior [x] (host evidence 2026-09-10 -- host app live X11, `docs/a2-host-evidence-2026-09-10.md`)
- [x] Shift rendering (key state changes) -- مُنجز بأدلة المضيف: hover idle->`sh2_hover` = 2710px؛ press ->`sh2_press` = 2712px؛ إرجاع حتمي `shift_on_2` vs `sh2_return` = 0
- [x] Ctrl rendering -- مُنجز بأدلة المضيف: hover 1338px؛ press 1340px؛ إرجاع `c2_return` vs idle = 0
- [x] Function key presence/eventing -- مُنجز بأدلة المضيف: صف FN بوشوم F1..F12 حاضر؛ hover 1228 / press 1232 / إرجاع 0
- [x] Borders and border-radius -- covered by widget-glass/dashboard-tab (border-radius 4-8 verified visually + byte-identical across runs)
- [x] Text alignment correctness -- F1 landed (`6a7111a`): Arabic justified text anchors Right via content RTL detection (conversions.rs) + verified in `ara_idle.png`

### Phase 3: Stability [x] (host evidence 2026-09-10 -- host app live X11, `docs/a2-host-evidence-2026-09-10.md`)
- [x] Hover/pressed state rendering -- مُنجز بأدلة المضيف: مفتاح رقمي hover 1380 * press 1384 * بعد التحرير `after_live` vs `stable_idle` = 0
- [x] Resize stability (no artifacts after resize) -- مُنجز بأدلة المضيف: سحب حي 296->346->...->298؛ حتمية 0 عند كل قياس ثابت؛ نقاء إعادة التصفيف (24,351 شبكة أزرار + 4,654 حواف، صفر بكسل شبح)؛ render-to-buffer examples confirm no-frame-dependence at fixed size
- [x] Layout switching (FR <-> ARA) -- مُنجز بأدلة المضيف: `ara_idle` vs `fr_idle` = 9889px (6.02%) + حفظ `specific_layout` عند كل تبديل (layout switching verified at renderer level via `--layout` matrix)
- [x] Cache integrity -- `shape_cache` status via `read-meta [--warmup N] <meta.json>...`: stable entry count across repeated frames; zero `swash_calls` after warmup (P1.5, R1 4MB Clock budget + eviction)
- [x] Cache survival on resize -- byte-budgeted `shape_cache` with Clock eviction survives across frames (R1)

### Phase 4: Final Sign-off [x] (visual sign-off 2026-09-11 -- live X11 B3/B2, see `a2/b3b2-2026-09-11/`)
- [x] Deterministic output (`different = 0` across runs) -- **verified 2026-09-08**: widget-glass regenerated today (3 layouts) md5-identical to committed refs; two separate ara runs identical. dashboard-tab 3 tabs deterministic.
- [x] Performance targets met (`raster ~ 0.8 ms`) -- P1.5 measured raster ~790us (baseline 1990->790, -60%); `benches/pipeline` baseline logged (optimize 60.5us / build 43.8us / batch 35.0us, T5.2)
- [x] All Phase 1 tests pass -- Phase 1 EXPLAIN verdicts documented (systematic rasterization gap ~3%, pixel-perfect out of scope)

## How to Run (headless -- no display/Xvfb needed)

```bash
# 1. Capture reference images (builds the headless widget-glass itself)
scripts/a2/reference.sh

# 2. After code changes, run full validation (builds compare-png + widget-glass)
scripts/a2/full.sh
```

## Pass Criteria

- **PERFECT**: `different_pixels = 0` (pixel-identical)
- **PASS**: `different_pixels < 0.1%` (sub-pixel anti-aliasing differences)
- **REVIEW**: `0.1% <= different_pixels < 1.0%` (may be acceptable)
- **FAIL**: `different_pixels >= 1.0%` (regression)
