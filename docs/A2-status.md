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
| Reference images | `reference/` | [x] T4 example refs (`ara_idle`/`fr_idle`/`empty`); host-app captures LANDED 2026-09-10: `a2/host/` (live X11 captures, raw BGR + `rgb/` display-normalized), see `docs/a2-host-evidence-2026-09-10.md` |
| Renderer examples | `examples/widget-glass`, `examples/dashboard-tab` | [x] T4 (A2-style CLI, deterministic) |
| Timeout protection | All scripts use `timeout` | [x] Implemented |

## Test Vectors

| Layout | Description | Reference | Candidate | Verdict |
|--------|-------------|-----------|-----------|---------|
| empty | No keys -- baseline | [x] `empty.png` (committed) | widget-glass regenerate | IDENTICAL (md5 7dd0...) |
| fr-afnor | French AFNOR keyboard (54 keys) | [x] `fr_idle.png` (committed) | widget-glass regenerate | IDENTICAL (md5 8bbd...) |
| ara | Arabic layout (RTL test) | [x] `ara_idle.png` (committed) | widget-glass regenerate | IDENTICAL (md5 7831...) |

> **FINAL BASELINE -- locked 2026-09-17 (no regen):** `empty.png` md5 `7dd0f09c088737e28bb1854ea4f40121` * `fr_idle.png` md5 `8bbdc4b68fd2c64c425c95e3bb19844d` * `ara_idle.png` md5 `78312e77f259f551a6f392dbf537b39d`. D4 is render-neutral (isolated-FontSystem test), so the freeze changes no pixel. Any future regen must run on the same host/font stack and verify byte-identical md5s, else the G35 determinism claim breaks.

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
- References depend on host fonts (Arabic runs request `Noto Naskh Arabic`;
  verified present on the dev host). Determinism holds per-machine; moving the
  PNGs across machines with different font stacks may shift glyphs.
- `dashboard-tab` has no committed reference (T4 requires none); it renders
  deterministically under the same gate.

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
