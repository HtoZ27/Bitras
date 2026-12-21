# Performance: bitras vs vello_cpu (measured 2026-09-06)

Honest comparison record. No blanket superiority claim is made here; each
axis states exactly what was measured, on what machine, with what caveats.

## Method

- Harness: `tools/bench-compare` (isolated crate, NOT in workspace.members;
  vello_cpu is a dev-only dependency of the harness, never of production).
- Scene: the same OSK-class scene for both sides (55 nodes / 110 commands).
- Modes: `geom` (bitras full geometry incl. rounded-rect fast path),
  `vello` (vello_cpu 0.2.0 single-threaded; harness draws NO text on the
  vello side -- shaping pipeline out of scope there, see `src/bitras.rs`).
- Frames: WARMUP 20 + MEASURED 100 (120 total, first 20 discarded).
- Machine (PINNED): Intel i5-2320 (4 cores / 4 threads), rustc 1.95.0,
  every run pinned to one core (`taskset -c 0`). Governor `schedutil`
  (cpupower needs root on this box -- no hard frequency lock).
- Scene dimensions 900x320 -- identical to `ram_baseline::keyboard_scene`
  (55 nodes / 110 commands, confirmed from harness runtime output).
- Commits: pre-P1.5 baseline = `5d8b012` (temp worktree, since removed);
  post-P1.5 = `daba2cd`; measurement binary = working tree on `17069b2`.
  Same machine, same day, same harness binary flags.

## Numbers (medians over the 100 measured frames; pinned `taskset -c 0`)

| Metric (bitras geom) | pre-P1.5 (`5d8b012`) | post-P1.5 (`daba2cd`) | Delta |
|---|---|---|---|
| `raster_us` | ~1990 | ~780 (p95 860) | **-60%** |
| `rect_us` | ~835 | 276 | **-67%** |
| `border_us` | ~1038 | 391 | **-62%** |
| RSS | -- | 7440 kB stable | -- |

| Metric (vello_cpu, same scene, single-thread) | median (p95) |
|---|---|
| `raster_us` | 437 (470) |
| `record_us` | 1090 (1119) |
| `frame_us` | 1525 (1585) |
| RSS | 5656 kB stable |

| Metric (bitras `full` -- geom + Arabic/Latin labels) | median (p95) |
|---|---|
| `raster_us` | 1779 (1907) |
| `rect_us` / `border_us` | 277 / 393 |
| `text_shape_us` | 518 (563) |
| `swash_us` (post-warmup) | **0** (determinism signal) |
| `blit_us` | 278 (309) |
| RSS | 8352 kB |

Reproduce: `cargo run --release --manifest-path tools/bench-compare/Cargo.toml -- geom|vello`
Compare two runs: `read-meta --compare a.json b.json` (median/max/p95/ratio + WIN|LOSS|TIE).

## Honest axes (read carefully)

1. **Steady-state repeated frame, pre-built commands**: bitras `raster_us`
   780us vs vello `frame_us` 1525us. CAVEAT (methodological asymmetry):
   vello re-records the scene every frame (`record_us` 1090 is inside
   `frame_us`); bitras reuses pre-built `RenderCommand`s (build cost excluded
   from the frame loop). Favors bitras by construction -- do not cite as
   "bitras is 2x faster than vello" without this caveat.
2. **Pure raster throughput**: vello 437us vs bitras 780us -- **vello wins
   this micro-axis** (ratio 0.56, wider under pinning). The P1.5 win
   (-60%) is against bitras's own pre-P1.5 path, not against vello.
3. **Memory (process RSS)**: vello 5656 kB vs bitras 7440 kB -- vello wins
   (different allocators/scopes; process-level RSS, not a component audit).
4. **Text/determinism**: NOT comparable across sides (vello side draws no
   text). Bitras's text path is verified separately and stable: post-warmup
   `swash_calls` = 0, `shape_cache`/`glyph_cache` entries constant,
   `read-meta` verdict STABLE; `compare-png glass_idle` renders
   byte-identical across runs.

## Re-measurement 2026-12-16 (same machine, same harness, bitras @ `8be8175`+)

Method identical to above (i5-2320, `taskset -c 0`, WARMUP 20 + MEASURED 100,
900x320 OSK scene, release). Changes since 2026-09-06: harness now pins
vello_cpu **0.4.0** (sparse-strips, `multithreading` feature -- still
single-core under the pin; `threads=0` in its JSON) and the vello side
draws the text labels too (`vello-full`, 74 glyphs). Bitras per-phase
counters (`rect_us`/`border_us`/`text_shape_us`) are opt-in since F-196
(`BITRAS_PROFILE=1`), so they read 0 by default now -- `raster_us` is the
comparable total. A repeat pair (geom/vello) reproduced medians within
+/-3% (485 / 381 raster), so the numbers below are stable.

| Metric (median, 100 measured) | 2026-09-06 | 2026-12-16 | Delta |
|---|---|---|---|
| bitras `geom` raster | 780 us | **484 us** | **-38%** |
| bitras `full` raster (incl. text) | 1779 us | **779 us** | **-56%** |
| bitras RSS (geom / full) | 7440 / 8352 kB | 8568 / 9384 kB | +15% / +12% |
| vello `raster_us` (geom) | 437 us | 386 us | -12% |
| vello `record_us` | 1090 us | 1071 us | -2% |
| vello `frame_us` (record+raster) | 1525 us | 1463 us | -4% |
| vello RSS (geom) | 5656 kB | 6208 kB | +10% |
| vello `full` frame_us (incl. text) | n/a (no text) | 1908 us | new |
| vello RSS (full) | n/a | 10068 kB | new |

Updated honest axes:

1. **Pure raster (geom)**: vello still leads, but the gap narrowed from
   ratio 0.56 (437/780) to **0.80 (386/484)** -- bitras gained ~38% since
   September (profiling opt-out, layer pooling, sized layers, origin
   plumbing) against vello's ~12%.
2. **Steady frame**: unchanged methodological asymmetry (vello re-records
   every frame; bitras reuses prebuilt commands) -- bitras 484 us vs
   vello 1463 us frame. Do not cite without the caveat, as before.
3. **Text is comparable now on both sides**: `full` totals -- bitras
   779 us raster (shaping+caches included, post-warmup swash ~0) vs
   vello 1908 us frame (record 1494 + raster 407). Even raster-only,
   vello 407 us still beats bitras 779 us, but bitras's text-inclusive
   total is now lower than vello's record-dominated total.
4. **RSS**: geom -- vello still lower (6208 vs 8568 kB, +15% bitras growth
   from new subsystems); full -- bitras now lower (9384 vs 10068 kB).
5. **Architecture** (static evidence, marjaa `vello_cpu` 0.4.0): vello
   records drawables with strip bboxes (`record.rs`, `Drawable::bbox`)
   and renders sparse strips (`coarse`/`fine`) into the target; bitras
   (software) bands the shared command stream under an origin offset
   with sized layer surfaces (F-238) -- independently converged on the
   same shape. Text: vello via glifo CPU atlas; bitras via cosmic-text
   + swash with L1/L2 caches, SDF and COLRv1 paths bitras-only on CPU.
6. **Filter breadth**: vello_cpu 0.4 ships gaussian blur + drop shadow
   (`filter/gaussian_blur.rs`, `drop_shadow.rs`); bitras additionally
   has morphology, 7x7 convolution, turbulence, displacement and
   lighting (F-220/F-237), arithmetic blending, and pattern fills.
   Bitras also ships three GPU backends (GL/Vulkan/WebGPU) where
   vello_cpu is CPU-only by definition (GPU vello is a different crate,
   out of this harness's scope).

Updated verdict: the pure-raster gap halved (0.56 -> 0.80) and the
full-scene totals now favor bitras even including its text path, under
the same recording asymmetry caveat as September. vello still leads
pure raster throughput and geom RSS. No blanket superiority claim --
the scope-2 gate from September stays as recorded there.

## Verdict

- P1.5 mask-tile gives a verified ~60% steady-raster reduction on
  repeated solid rounded-rect geometry (its own baseline).
- No blanket "bitras beats vello_cpu" claim is supported: vello leads on
  pure raster and RSS (437 vs 780us; 5656 vs 7440 kB); bitras leads on
  steady-frame-with-prebuilt-commands under the stated recording
  asymmetry, and its text path is fully exercised (~518us shape) with
  post-warmup `swash_us` = 0 (stable caches, deterministic workload).
- **Conditional gate (scope-2) = OPEN (2026-09-06)** by the plan's own
  rule (a measurable loss/tie on the geometry axis opens the gate). A
  true-raster/GL task is now a decision item -- it still requires its own
  separate design pass before any code.

## 2026-12-19 decision: software perf chapter closed; vello-cpu is the large-scene path

Measured sweep (10 sizes, interleaved rounds) after the December
perf work (`4848041` S4 SSE2 text blend +6.16% full, damage culling
and fast paths `4fdb402`/`203303e`, changed-command damage bounds
`a697c8a`):

| geomean us | geom | full |
|---|---:|---:|
| bitras software (serial) | 458.92 | 625.55 |
| vello_cpu 3 threads | 417.14 | 423.21 |
| vello_cpu 1 thread | 603.34 | 623.72 |

Ratios: software/vello-3t = 1.100 geom / 1.478 full; software/vello-1t
= 0.761 geom / 1.003 full. The full-frame gap is threads (single
thread parity is exact) plus text (software 73-232us vs vello ~0 via
glyph-atlas quads), the per-frame full clear (35% of frame at
1080p), and memory-bound mask-tile repaints (+306us geomean).
Direct-write banding (S5 prototype) measured only +2.0%/+2.7%
against a 15% gate and was removed; upstream tiny-skia is in
maintenance mode (#174) with band splitting (#118) and edge reuse
(#209) still open.

Decision:

- The tiny-skia software backend is feature-complete for its role:
  deterministic, zero-dependency, strongest at small/medium sizes
  and single-threaded. No further full-redraw performance work is
  planned there; the damage path (culled, tile/text/backdrop fast
  paths inside damage) is the real-world fast path.
- `bitras-vello-cpu` is the performance CPU backend for large
  scenes. The iced integration gained a `vello-cpu` feature:
  `BITRAS_BACKEND=vello-cpu` selects it explicitly, and auto
  selection prefers it over plain software when compiled in and no
  GPU backend wins. Its per-frame fallback to bitras-software keeps
  complex content (filters/SVG/text/images) correct.
- Default builds are unchanged: `software` remains the default
  feature (zero system dependencies).

## 2026-12-20 re-measurement vs `vello-main` (path deps) + GPU backends

Fresh temporary harness outside the repo
(`/tmp/perf-harness/{bitras,vello-main}`, not committed), built from
HEAD `f2fe02d` on `main`: same 900x320 OSK scene (55 keys, 110
geom commands; 74 glyphs full), `release`, WARMUP 20 + MEASURED 100, 3
independent repetitions, pinned (`taskset -c 0`) and unpinned on the same
i5-2320 (4 threads, `schedutil`, no frequency lock) + NVIDIA GT 1030
(driver 580.178.04), rustc/cargo 1.95.0.

Dependencies are path deps, not crates.io: `vello-main/{vello_cpu,vello_gpu,glifo}`
from the local `marjaa/vello-main` checkout (source files dated 2026-12-02,
not a git checkout); `vello_gpu` runs on wgpu 30 (Vulkan), while
`bitras-webgpu` links wgpu 31 and `bitras-vello-cpu` still wraps crates.io
`vello_cpu 0.4.0`. Bitras pre-builds `RenderCommand`s once; both vello
engines re-record every frame. In `full`, Bitras uses its layout/glyph
caches (55 layout hits, 74 glyph-cache hits, 0 swash calls after warmup),
vello_cpu/vello_gpu pre-shape labels once with cosmic-text then rasterize
outlines every frame (atlas cache off by default), and the
`bitras-vello-cpu` wrapper converts text to `BezPath`s and `fill_path`s them
per frame.

Timing scopes (do not compare `work_us` across engines blindly):

- `bitras-software` / `bitras-vello-cpu`: `work_us` = `begin_frame` +
  `execute` + `end_frame`; `readback_us` = `copy_framebuffer`; `total` =
  work + readback.
- `bitras-opengl`: `work_us` = draw/upload, excludes `glReadPixels`;
  `readback_us` = `glReadPixels`.
- `bitras-vulkan`: `end_frame` renders and waits for the previous frame
  (`retire_previous`); `readback_us` = `copy_framebuffer` (fence wait +
  readback); use `total`.
- `bitras-webgpu`: `end_frame` includes the synchronous readback (copy path,
  no surface); the readback column is a clone only; use `total`.
- `vello-cpu`: `work_us` = `record_us` (reset + fill/stroke/glyph record +
  flush) + `raster_us` (`render_with`); readback copies the pixmap;
  `threads=0` is single-thread.
- `vello-gpu`: `work_us` = `record_us` (scene build + CPU strip generation) +
  `submit_us` (encode + texture copy + submit); readback =
  `map_async` + `device.poll` + unmap + row strip; `total` = work + readback.

Validation: all 90 runs `rc=0` with 100 measured frames each; Bitras
`last_copy=true`, `bitras-vello-cpu` `fell_back=false` on every frame, and
all outputs non-blank (painted/bright: software 176000/0 geom, 176000/2534
full; vello 175560/0 and 175560/3469; GPU 169290/0 and 169290/2029-2323).
The slightly lower GPU painted count is an AA/coverage difference, not blank
output.

### Pinned single core (`taskset -c 0`; medians of 3x100 frames, us; p95 in parentheses)

| Path | Scene | work med (p95) | readback | total med (p95) | FPS | RSS kB |
|---|---|---:|---:|---:|---:|---:|
| bitras-software | geom | 236 (250) | 78 | 314 (334) | 3179.7 | 10596 |
| bitras-software | full | 345 (361) | 77 | 422 (440) | 2369.7 | 11476 |
| bitras-vello-cpu (1 thread) | geom | 1486 (1542) | 79 | 1564 (1628) | 639.2 | 11764 |
| bitras-vello-cpu (1 thread) | full | 12816 (13582) | 100 | 12936 (13726) | 77.3 | 13388 |
| bitras-opengl (EGL pbuffer) | geom | 388 (525) | 1346 | 1752 (2060) | 570.8 | 138928 |
| bitras-opengl (EGL pbuffer) | full | 498 (579) | 1300 | 1788 (1947) | 559.4 | 140980 |
| bitras-vulkan | geom | 612 (879) | 1645 | 2328 (3158) | 429.5 | 166012 |
| bitras-vulkan | full | 1138 (1301) | 1760 | 2912 (3396) | 343.4 | 166848 |
| bitras-webgpu (wgpu 31) | geom | 2186 (2364) | 283 | 2470 (2690) | 404.8 | 238676 |
| bitras-webgpu (wgpu 31) | full | 2312 (2435) | 282 | 2601 (2764) | 384.5 | 239896 |
| vello-cpu (vello-main, 1 thread) | geom | 1244 (1295) | 79 | 1325 (1389) | 754.7 | 8272 |
| vello-cpu (vello-main, 1 thread) | full | 1714 (1794) | 80 | 1793 (1880) | 557.7 | 11560 |
| vello-gpu (vello-main, wgpu 30) | geom | 1593 (1740) | 1151 | 2741 (2919) | 364.8 | 231032 |
| vello-gpu (vello-main, wgpu 30) | full | 1813 (1919) | 1148 | 2967 (3084) | 337.0 | 233444 |

Breakdowns: vello-cpu 1t geom = record 867 + raster 380, full = 1315 + 404;
vello-gpu geom = record 1204 + submit 383, full = 1406 + 371; Bitras Vulkan
full `gpu_record_us` 428 and `readback_us_timing` 1586 (geom 214 / 1506);
Bitras WebGPU `work_us` already contains its synchronous readback.

### Unpinned / multithread (medians, us)

| Path | geom work | geom total | full work | full total | full RSS kB |
|---|---:|---:|---:|---:|---:|
| bitras-software | 236 | 316 | 343 | 419 | 11580 |
| bitras-vello-cpu (3 threads) | 720 | 814 | 11976 | 12109 | 13628 |
| bitras-opengl | 379 | 1687 | 516 | 1816 | 140944 |
| bitras-vulkan | 961 | 2752 | 767 | 2460 | 167064 |
| bitras-webgpu | 2136 | 2411 | 2282 | 2558 | 239956 |
| vello-cpu (3 threads) | 692 | 790 | 799 | 894 | 11900 |
| vello-cpu (1 thread, unpinned) | 1258 | 1346 | 1758 | 1854 | 11480 |
| vello-gpu | 1424 | 2584 | 1886 | 3051 | 233560 |

Breakdowns: vello-cpu 3t geom = record 420 + raster 271, full = 513 + 269;
vello-cpu 1t unpinned geom = 870 + 381, full = 1345 + 412. With 3 threads
Bitras-vello-cpu's geom work scales 2.06x (1486 -> 720) while full barely
moves (12816 -> 11976, 6%).

### Against the published baselines (same machine; not identical code/sample)

| Axis (us) | 2026-09-06 | 2026-12-16 | 2026-12-20 |
|---|---:|---:|---:|
| bitras software geom (raster/work) | 780 | 484 | **236** |
| bitras software full | 1779 | 779 | **345** |
| vello 1t geom frame (record+raster) | 1525 | 1463 | **1244** (vello-main) |
| vello 1t full frame | n/a (no text) | 1908 | **1714** (vello-main) |
| vello 1t geom raster | 437 | 386 | **380** |
| vello 1t full raster | n/a | 407 | **404** |
| bitras RSS geom/full kB | 7440/8352 | 8568/9384 | 10596/11476* |
| vello RSS geom/full kB | 5656/n/a | 6208/10068 | 8272/11560* |

*The new harness binaries link multiple backends (Bitras links all five
backends; the vello binary links vello_cpu + vello_gpu/wgpu 30), so
process-level RSS is not directly comparable to the historical single-engine
harnesses. The 2026-12-19 10-size sweep (geomeans: software serial
458.92/625.55, vello_cpu 3t 417.14/423.21, 1t 603.34/623.72) used a
different size sample and remains a separate reference; this run is the single
900x320 scene.

Software improved -51% geom / -56% full vs 2026-12-16; vello-main 1t frame
improved -15% / -10% (raster essentially flat, -2% / -1%).

### Remaining lag (same-run ratios, same scene)

1. **Software vs vello-main CPU**: on one thread Bitras leads both raw raster
   and total: geom 236 vs 1244 work (vello raster 380 alone), full 345 vs
   1714 work (vello raster 404 alone). Against vello_cpu with 3 threads,
   Bitras total work still wins (236 vs 692 geom, 345 vs 799 full) because
   vello pays 420/513us re-recording per frame. **Raw raster only** with 3
   threads: Bitras is 13% faster on geom (236 vs 271) but **76us (~28%,
   1.28x) slower on full** (345 vs 269). Total incl. readback: Bitras 314/422
   vs vello 3t 790/894.
2. **`bitras-vello-cpu` full text -- biggest remaining debt**: 12816us pinned
   / 11976us 3t vs 345us for Bitras software (37x/35x slower) and vs
   1714us/799us for raw vello-main 1t/3t (7.3x/15x slower). Cause: the
   wrapper outlines text to BezPaths and fills them through vello_cpu each
   frame instead of using the glyph_run/atlas path; geom scales with threads,
   full does not. This was a newly confirmed performance limitation at this
   snapshot; the glyph outline cache follow-up below fixed it (2206us pinned /
   866us 3t work).
3. **RSS**: software geom 10.6 MB vs vello 8.3-8.7 MB (+22-28%), full at
   parity (11.5 vs 11.6-11.9 MB), with the multi-backend-binary caveat above.
4. **GPU**: every path is dominated by 1.1-1.8ms readback/sync, not drawing.
   Pinned totals: Bitras OpenGL 1752/1788us (work 388/498 + glReadPixels
   1346/1300), Vulkan 2328/2912us (work 612/1138 + readback 1645/1760),
   WebGPU 2470/2601us (work incl. readback 2186/2312 + clone 283/282),
   vello-gpu 2741/2967us (record 1204/1406 + submit 383/371 + readback
   1151/1148). Thus Bitras OpenGL total is 36-40% faster than vello_gpu,
   WebGPU 10-12% faster, Vulkan between -15% and +2% (scheduling noise and
   different work scopes). Do not compare `work_us` directly across engines;
   wgpu 30 (vello) vs wgpu 31 (Bitras WebGPU) and readback placement are
   documented above. On this small scene no major GPU deficit appears; large
   GPU workloads were not measured.
5. **FPS/budget**: every path except `bitras-vello-cpu` full exceeds ~328 FPS
   here (software 2370-3180, vello_cpu 3t 1118-1266, GPU 337-593), far above
   16.7ms and 8.3ms budgets; this does not represent large or animated scenes.

Fresh verdict: on the same machine/scene, Bitras software at `f2fe02d` leads
vello-main single-thread in raw raster and total, is competitive with
vello-main 3-thread (faster geom, ~28% behind on raw full raster), and wins
the steady frame including vello's re-record cost by 2.1x. At this snapshot
the main outstanding CPU performance debt was the `bitras-vello-cpu` full-text
wrapper (7-15x slower than raw vello-main; mostly closed by the outline-cache
follow-up below); GPU paths are competitive to faster in total on this
readback-limited small scene, with the stated wgpu/readback caveats. No
blanket superiority claim is made.

### 2026-12-20 follow-up -- `bitras-vello-cpu` glyph outline cache (`7c4f518`)

Diagnosis (an instrumented temporary copy outside the repo): in
`backends/vello-cpu/src/text.rs`, `translate_text_run` called
`scale_ctx.builder(font).size(...).hint(hinting_on).build()` and
`scale_outline` for every glyph on every frame. On the 55-label/74-glyph scene,
hinted outline generation took ~10.6-12.4ms of the ~11.1-13.0ms text time,
serialized on the main thread before `flush`/`render_with`. That is why the
3-thread `full` row barely improved over one thread. Disabling hinting
temporarily confirmed the cause (outline ~0.4ms), but was diagnostic only
because it changes glyph shapes.

Fix (`7c4f518`, `backends/vello-cpu/src/text.rs`, wired through
`VelloCpuBackend` and `TranslateCtx`/`capture.rs`): a bounded
`GlyphOutlineCache` (`HashMap<CacheKey, Arc<BezPath>>`, max 4096 entries /
8 MiB, invalidated when `bitras_fonts::version()` moves) stores glyph-space
outlines keyed by face, glyph, size, weight, variations and cache flags, with
`x_bin`/`y_bin` normalized to zero (outlines do not depend on pen position or
subpixel bins). Hinting stays enabled; misses take the exact old path; hits
reuse the cached `BezPath`. Regression test
`text_outline_cache_reuses_outlines_across_frames` asserts identical pixels
across two frames, zero outline rebuilds on frame 2, and all glyphs hitting the
cache.

Re-measured with the same harness (`/tmp/perf-harness/bitras`,
release, WARMUP=20 + MEASURED=100, 3 reps, same 900x320 scene and CPU; raw JSON
in `/tmp/perf-results-after-cache`):

| Path | Scene | Cond | before work/total (us) | after work med (p95) | after total med (p95) | speedup (total) | RSS kB |
|---|---|---:|---:|---:|---:|---:|---:|
| bitras-vello-cpu | full | pinned (1 thread) | 12816 / 12936 | 2206 (2311) | 2288 (2410) | 5.65x | 13664 |
| bitras-vello-cpu | full | unpinned (3 threads) | 11976 / 12109 | 866 (1036) | 962 (1145) | 12.59x | 13900 |
| bitras-vello-cpu | geom | pinned (1 thread) | 1486 / 1564 | 1528 (1641) | 1628 (1784) | ~1.0x | 11916 |
| bitras-vello-cpu | geom | unpinned (3 threads) | 720 / 814 | 720 (974) | 804 (1061) | ~1.0x | 12088 |

Validation: all 12 runs `rc=0`, `fell_back=false` on every frame,
painted/bright unchanged (`175560/2584` full; `175560/0` geom),
`cargo test -p bitras-vello-cpu` 59/59 pass, `cargo fmt --check`,
`git diff --check`, `scripts/ci-hygiene.sh` and `scripts/ci-feature-gate.sh`
all exit 0.

Updated position (same scene): `bitras-vello-cpu` full is now 2206us pinned
vs vello-main 1-thread 1714us (1.29x slower), and 866us with 3 threads vs
vello-main 3-thread 799us (1.08x slower; vs 1-thread unpinned 1758us, 2.03x
faster). It is still 6.4x behind Bitras software pinned (work 2206 vs 345us)
and 2.5x unpinned (866 vs 343us); the remaining gap is the per-glyph `BezPath`
fill path (bbox + transformed fill), not outline generation or thread scaling.

### 2026-12-20 follow-up -- `vello_cpu` 0.4.0 -> 0.5.0 dependency bump

`bitras-vello-cpu` was originally pinned to `vello_cpu 0.4` when the backend
landed (`35551f9`, 2026-12-16) and was never updated after `0.5.0` appeared.
It now depends on `vello_cpu = "0.5"` (`glifo 0.6.0`, `vello_common 0.5.0`);
`tools/bench-compare` tracks the same version. The only source change needed
was `RenderContext::reset_and_resize(w, h)` -> `reset_with(ResetOptions { size:
Some((w, h)), shrink: false })` in `resize`. The workspace `Cargo.lock`
still also contains `vello_cpu 0.4.0` because the pinned `iced` git
dependency (`iced_vello_cpu`) requires `^0.4`; the two versions coexist and
Bitras itself uses 0.5.0.

Same harness/scene/CPU (3 reps, raw JSON in
`/tmp/perf-results-vello-0.5`): full pinned work 2206 -> 2244us
(total 2288 -> 2332), full 3t work 866 -> 889us (total 962 -> 982); geom
pinned 1528 -> 1508us, geom 3t 720 -> 756us. All differences are within run
noise (~1-3%); this bump is for upstream API/bug fixes, not a measurable
speedup on this scene. `fell_back=false` on every frame and painted/bright
counts are unchanged (`175560/2584` full, `175560/0` geom). Validation:
`cargo test -p bitras-vello-cpu --lib` 59/59, `scripts/ci-feature-gate.sh`
exit 0, `cargo fmt --all -- --check`, `git diff --check`.

### 2026-12-20 follow-up -- default path fixes + `vello_cpu` 0.5 glyph atlas prototype (deferred to 0.6.0)

After the 0.5 bump, same harness/scene/CPU (5 reps, `/tmp/perf-results-full-total` for full; `/tmp/perf-results-compare` for geom):

| Path | Scene | Cond | work med (us) | total med (us) | RSS MB |
|---|---|---:|---:|---:|---:|
| vello-main vello_cpu | full | pinned | 1740 | 1823 | 11.6 |
| bitras-vello-cpu (default) | full | pinned | 2004 | 2090 | 14.1 |
| bitras-vello-cpu + atlas | full | pinned | 1900 | 1981 | 79.9 |
| vello-main vello_cpu | full | 3 threads | 771 | 861 | 12.0 |
| bitras-vello-cpu (default) | full | 3 threads | 843 | 936 | 14.8 |
| bitras-vello-cpu + atlas | full | 3 threads | 878 | 971 | 80.3 |
| vello-main vello_cpu | geom | pinned | 1260 | 1349 | 8.3 |
| bitras-vello-cpu (default) | geom | pinned | 1510 | 1593 | 12.1 |
| vello-main vello_cpu | geom | 3 threads | 685 | 797 | 8.9 |
| bitras-vello-cpu (default) | geom | 3 threads | 747 | 838 | 12.6 |

Remaining gaps on the default path: full pinned total is +14.6% vs
vello-main (+8.7% with atlas, +12.8% on 3 threads where atlas regresses), and
geom pinned work is +19.8% vs vello-main. Text is no longer the largest
deficit; the remaining ~250us pinned gap is geometry/border work. Estimated
text-only pinned cost is ~492us default vs ~450us vello-main (~417us with
atlas).

Two remaining costs in `translate_text_run` on cache hits (solid,
axis-aligned glyphs):

1. Each hit called `glyph_image` just to obtain tint/content and used
   `transform_path(...).bounding_box()` for ink bounds.
2. Each glyph allocated a transformed `BezPath` via `transform_path(outline,
   m)` before `fill_path`.

Safe default-path fix (`backends/vello-cpu/src/text.rs`):

- `GlyphOutlineCache` now stores `Outline { path, bbox }` or `Empty`, so a
  hit skips `glyph_image` and uses the cached glyph-space bbox for ink bounds.
- Outlines are filled in glyph space with
  `ctx.set_transform(prev_transform * affine)`, then the transform is
  restored; no per-glyph transformed path allocation.
- Output is bit-identical to the previous default path (0 differing bytes on
  the scene before/after). Same harness: full pinned work/total 2244/2332 ->
  2004/2090us (-10.7% work, -10.4% total); 3t 889/982 -> 843/936us (-5.2%
  work, -4.7% total). `cargo test -p bitras-vello-cpu --lib` 59/59 pass;
  `scripts/ci-feature-gate.sh`, `cargo fmt --check`, `git diff --check` clean.

#### Experimental Option B: upstream glyph atlas (`vello_cpu` 0.5)

An opt-in prototype (`BITRAS_VELLO_CPU_GLYPH_ATLAS=1`, default off) routes
eligible text through `glyph_run(resources, &font)
.font_size(...).hint(...).normalized_coords(&coords).atlas_cache(true)
.fill_glyphs(glyphs)`. It only runs for top-level, unclipped/uncaptured,
axis-aligned, identity-transform text with a solid fill, nonzero fill rule,
no gradient/pattern, no SDF, no `text_path`, `font_size` in `(0, 128]`, and no
fake-italic/pixel-font flags; everything else keeps the existing path.
`cosmic-text` gains the `peniko` feature for `FontData`. Gate:
`BITRAS_VELLO_CPU_GLYPH_ATLAS` is read once when `VelloCpuBackend` is created.

Measured trade-offs (same harness/scene):

- Pinned full: total 2090 -> 1981us (-5.2%), work 2004 -> 1900us, RSS
  ~14 -> ~80MB (+~66MB).
- 3-thread full: total 936 -> 971us (+3.7% regression), work 843 -> 878us,
  RSS ~15 -> ~80MB.
- Visual parity fails: vs the default path, 5592 pixels differ, bright pixels
  2584 -> 2761, max channel diff 186. `glifo 0.6.0` atlas rendering uses
  vertical-only hinting, quantized Y, and 4-bin X subpixel placement, while
  Bitras' default path uses swash full hinting and unquantized placement.
- `vello_cpu 0.5.0` keeps `glyph_run` atlas caching off by default and uses a
  fixed 4096x4096 atlas page (~64MiB for one page); page sizing/eviction
  budget is not exposed to the wrapper, and `Resources` can only be passed
  through, not configured.

Why this stays opt-in until `vello_cpu 0.6.0`: the speedup is small even on
one thread, regresses 3-thread scaling, costs ~66MiB RSS, and breaks pixel
parity. The default outline-cache/bbox/transform path remains the
production-safe configuration and preserves pixels and hinting.

#### `vello_cpu` 0.6.0 re-evaluation checklist

When 0.6.0 is available, bump the dependency and re-check:

1. Configurable atlas page size / memory budget and public resource APIs; can
   RSS stay near the ~14MB baseline instead of ~80MB?
2. Hinting/subpixel parity for atlas glyphs (full hinting, placement bins) or
   an option to match swash; otherwise keep outline fills for parity.
3. Default `glyph_run` atlas behavior and whether `Resources` must be shared
   across frames/threads; verify fallback coverage (COLR/color, gradient,
   pattern, SDF, on-path, rotated/non-identity, capture/layer/clip, fake
   italic/pixel font).
4. Re-run the 900x320 full/geom harness pinned + 3 threads, 5 reps, RSS and
   pixel-diff vs default + `bitras-software`. Promote the atlas path only if
   it is faster on both pinned and 3-thread, stays memory-bounded, and is
   pixel-identical or explicitly accepted as a hinting change.

Until then, do not enable `BITRAS_VELLO_CPU_GLYPH_ATLAS` by default; keep the
atlas prototype behind the env gate. The next performance target is not text
but the geometry/border path (geom pinned work +19.8% vs vello-main).
