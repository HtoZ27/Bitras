# Plan-completion review -- 2026-12-12 (F-148)

> **Historical audit snapshot.** Verdicts and commits below describe the tree at the review date; later entries in `FIX_LOG.md` supersede them. Current status sources are listed in `docs/README.md`.


Audit of every "completed" claim across three plan sources:
(1) the bitras-animation plan (sec.sec.1-19, external working document),
(2) the 2026-11-18 perf plan (`docs/plans/`, untracked),
(3) the project backlog items from the owner's GitHub/GitLab
research table (#12/#19/#52/#55/#60/#64/#65/#69/#71/#73, F-05/06/08).

Method: code-symbol existence + targeted greps + fresh test runs at
HEAD `fe6bb52` (+ vendor HEADs). Verdicts: [x] verified complete,
[half] partial (works within documented boundaries), [wait] deferred with
trigger/decision recorded, [blocked] blocked by core/by design,
[warn] claim overstated (finding).

## Test evidence at review HEAD

| Suite | Result |
|---|---|
| bitras-core (default) | 523 passed, **1 failed** (pre-existing dasharray, below) |
| bitras-core (`svg-selectors`+`simd` features separately) | same 1 pre-existing failure; feature tests pass |
| bitras-animation | 56 passed (+1 ignored perf probe) |
| bitras-animation-bitras | 7 passed |
| bitras-animation-lottie | 29 passed |
| bitras-fonts | 11 passed |
| bitras-software | 234 passed |
| bitras-opengl | 87 passed, 3 SVG pixel failures (headless-pre-existing, stash-verified during F-145) |
| host app (vendored) | 274 unit + 3 seam passed |

## 1. Animation plan sec.sec.1-19

| sec. | Claim | Verdict |
|---|---|---|
| sec.1-2 workspace, no_std+alloc, serde feature | [x] | `animation` depends only on optional serde; default build dependency-free. (Core gained *optional* deps behind features -- selectors/simd -- default unchanged.) |
| sec.3 time/math | [x] | Time/Vec2/Color/Transform/Matrix2D as specified; skew added later (F-143, additive, serde-defaulted). |
| sec.4 values | [x] | `AnimValue` closed set; morph topology by `paths_compatible`. |
| sec.5 easing | [x] | Linear/Hold/CubicBezier with 60-iteration bisection solver (frozen sec.16.2). |
| sec.6 keyframes | [x] | `find_segment` binary search; duplicate times rejected by validation. |
| sec.7 scene/animation validation | [x] | Dense ids, kindxproperty matrix, domain checks -- exercised by 9 evaluation + 6 mixer tests. |
| sec.8 evaluator | [warn] | Deterministic, preallocated, history-independent (bit tests pass). **Finding:** module doc claims `evaluate` "performs no allocation" -- true for all value types except `FillGradient`, whose sampled `Gradient` clones its stops `Vec` per evaluation. Doc/behavior mismatch, minor. |
| sec.9 player | [x] | States/loop/speed; overflow clamp added F-146c. |
| sec.10 adapter | [x] | Pixel-verified (original, morph, gradient, clip, stroke, parenting, mixer). |
| sec.11 | [half] | Short section; no separately verifiable claim extracted (Arabic body not re-audited line-by-line in this review -- see Limits). |
| sec.12 serde fixture | [x] | Round-trip tests pass under `--features serde`. |
| sec.13 future imports | [x] as decided | Lottie compiler landed in v0.3 instead of v0.4 slot; expressions dropped by design (determinism); FontRef opaque handle exists. |
| sec.14 core-integration facts | [x] at the time | `build_scene` against then-current core; core has since evolved (mask_filter etc.) and adapter tracks it (host-app checks green). |
| sec.15 core facts (CSS subset F-057 etc.) | [half] superseded | Legacy subset matcher still default; full engine now behind `svg-selectors` (F-145d). |
| sec.16 adversarial fixes F1-F18 | [x] aggregate | All suites green except the one pre-existing failure below; individual F-item mapping not re-audited line-by-line (Limits). |
| sec.17 execution/vendor | [x] | Atomic batches + gates followed; vendor synced at every phase boundary (host app `749d776`, second consumer in-place, both check-green). |
| sec.18 v0.2 morph/gradient/clip | [x] | Topology validation, path buffer, premultiplied gradient lerp, clip overrides; morph pixel-verified, gradient/clip construction-verified. |
| sec.19.1 no Spring in IR | [x] | `Interpolation` has exactly Linear/Hold/CubicBezier. |
| sec.19.2 spring baker | [x] | RK4 fixed-step bake, analytic cross-check test (deviation < 0.01 @ epsilon=0.002), NotSettled refusal. Interactive driver added F-144. |
| sec.19.3 Lottie tiers | [x] as amended | L0/L1 implemented + pixel-verified; L2 strict by default, lenient opt-in (F-147). |
| sec.19.4 batches/gates | [x] | Records R-049...R-065 per batch. |
| sec.19.7 perf measurement | [x] | Probe exists (`perf_evaluate.rs`, ignored); 4.24 us recorded at F-139. |
| sec.19.8 mixer correction | [x] | Mixer implemented + unit/pixel verified (F-142). |
| sec.19.9 closure (F-143) | [warn] stale in one line | "Tiger unsupported = mattes only" was superseded same-day by F-144 visibility reporting (now mattes 8 + visibility 9). Chain is documented; F-143 text read alone overstates. |
| sec.19.10 roadmap closure | [half] reclassified | v0.4/v0.5 items reclassified F-147 to deferred-with-triggers (sec.19.11). |
| sec.19.11 decision protocol | [x] applied | This review takes no new product decisions. |

## 2. Perf plan (2026-11-18)

| Phase | Verdict |
|---|---|
| 0 timers in iced | [x] pre-existing (D16 split) |
| 0 core counters | [half] fields complete (F-145a); software/GL wired. **Image-side counters (`texture_uploads`, `upload_bytes`, `decode_us`, `registrations`, `store_evictions`) exist but are never incremented anywhere** -- disclosed in perf report, still open. |
| 0 bench scenes T0-T9 | [ ] not built as specified (bench-compare has full/geom/vello). Tool itself repaired F-145c. |
| 0 baselines | [x] equivalent exists (`baseline-2026-12-10.json`, F-099) |
| 1 text caches | [half] software+GL layout/glyph caches with LRU byte eviction (F-145a/b); shared `fonts::TextCache` [ ] not built (caches duplicated per backend -- documented) |
| 1 raster keys V1/V2 | [half] V1 retained by decision (perf report sec.11) |
| 1 subpixel quantization | [ ] not implemented (deferred pending visual-diff study) |
| 1 `Arc<str>` ownership | [ ] not done (`String` clones remain) |
| 1 GL atlas | [x] 2048 cap + boundary repack + generation key (provisional per F-147) |
| 2 image store | [half] LRU-by-bytes pre-existing; `Arc<[u8]>` sharing [ ] (`get_image` clones pixels), TrackedImage fingerprint [ ] (dedup by handle only) |
| 2 async decode | [x] F-082 pre-existing |
| 2 GL texture residency | [ ] not implemented (counters exist, unwired) |
| 3 GPU present (EGL) | [blocked] blocked on display-capable verification env (documented; no dead code landed) |
| 4 gate/report | [x] thresholds + absolute `atlas_drops` fail (F-145c); status report at `docs/perf-2026-11-18.md` |

## 3. Backlog items (owner research table)

| Item | Verdict |
|---|---|
| snapshot differential (21 vs 20) | [x] F-146a |
| #71 SIMD flattening | [half] implemented opt-in behind `simd`, bit-identical, 1.34x measured; **off by default** -- downstream sees no effect unless enabled |
| #52 selectors | [half] implemented opt-in behind `svg-selectors`; **off by default** -- default builds still run the legacy subset (incl. no sibling/pseudo). Adoption != enabled |
| #52 side="right" | [wait] no-op per research (resvg #416 open upstream); current behavior not re-verified in this review |
| #69 hinted advances | [wait] upstream wait (harfrust #288) -- status accurate |
| #12 cosmic duplication | [wait] **confirmed still present**: lock contains cosmic-text 0.15.0 (iced transitive) and vendored 0.19.0 (direct) |
| #60 static-layer caching | [wait] not implemented (no layer-texture cache; F-05-dependent) |
| #73 gradient LUT | [wait] trigger-based; no LUT code exists (verified grep) |
| #64 cache ceilings | [x] budgets documented in code, aligned with reference approach |
| F-05 hierarchy | [half] flat parent-ref scene + surface pool (F-124) exist; RenderGroup-style model [ ] not implemented |
| F-06 GPU flattening | [blocked] architecture change, not started (CPU flatten shared by all backends) |
| F-08 stacks | [half] naga unified (single 31.0.1 in lock, verified); anyrender-style abstraction [ ] not done |
| #19 boolean ops | [blocked] scope-confirmed (kurbo #277 open upstream); only `Rect::intersect` exists |
| #55 Lottie | [x] owner decision: own compiler only (F-147); tlottie not adopted |
| #65 frame clock | [x] winit/compositor-owned (per research; no change) |

## Findings (new from this review)

1. **Evaluator doc overclaims**: "performs no allocation" is false for
   `FillGradient` tracks (stops clone per sample). Fix: doc wording or
   scratch-buffer sampling. (Minor.)
2. **Image-side FrameTiming counters unwired** (already disclosed in
   perf report; restated so the field list is not read as coverage).
3. **Opt-in != adopted-by-default**: `simd` and `svg-selectors` change
   nothing for default downstream builds. Any "done" claim for #71/#52
   must carry the feature flag.
4. **One pre-existing core failure** (`test_stroke_dasharray_invalid_
   inherits_and_percent_rejected`, values [10,10] vs [4,2]) fails on
   the clean tree at review HEAD -- it predates this session's work
   (stash-verified at F-145c) and blocks a fully-green core suite.
5. **GL SVG pixel tests (3) fail headless** on clean tree too
   (stash-verified); CI never runs GPU backends (evaluation P0#3
   stands). No new regression from F-145/F-146.
6. **F-143 closure line stale** re Tiger unsupported set (superseded
   by F-144 visibility reporting; chain documented, F-143 text alone
   overstates).

## Limits of this review

- Arabic plan bodies (sec.sec.11, 14-17 especially) were audited via
  headings, ASCII identifiers, code symbols, and test evidence -- not
  re-read line-by-line (the plan file's hidden control characters
  block direct reading; section claims were matched to code instead).
- Bench numbers (4.24 us evaluate, 1.34x SIMD) are prior records from
  F-139/F-146, not re-measured in this review.
- Windowed GL/host-app visual behavior remains unverifiable headless.
