# Multithreading repair plan for the software backend (revised 2026-12-16)

> **Completed at opt-in scope (see the closing status section).** Kept as a design record; current status sources are listed in `docs/README.md`.

Goal: real multi-threaded rasterization on top of tiny-skia (which is
single-pixmap by design) inside `bitras-software`, without giving up
the features that make the backend more than a path rasterizer
(SVG filters, patterns, COLRv1/SDF text, layered compositing).

Revision note: v1 of this plan was validated by an isolated-tree
experiment (copy in `/tmp/bitras-exp`, original tree
untouched): persistent band pool + lowered eligibility gate +
row-memcpy blit, measured on bench-compare geom/full. Results and
the reordering below come from that experiment. The original tree
passed all 252 software tests with only the plan document added.

## Evidence

Cheap facts first:

- tiny-skia has no multi-threaded mode and no global mutable state
  (no `thread_local`/`static mut` in its sources);
  `PixmapMut::from_bytes` over row slices exists. Parallelism is
  the caller's job -- and ours already partially does it:
  `try_execute_banded` (`backends/software/src/execute.rs`) replays
  the stream per band on scoped threads.
- The font system is already process-global
  (`fonts/src/lib.rs` `OnceLock<Mutex<FontSystem>>`, D-016);
  `load_font_data` writes there (`lib.rs:810`). Per-backend and
  *not* shared: glyph L2 cache, shape cache, mask tiles, template
  paths, text layout cache, image pixmaps, swash cache (plain maps
  with own LRU/byte accounting, `lib.rs:130+`).

Experiment results (bench-compare, medians of 100 frames, unpinned;
same binary for serial rows):

| Config | geom | full | RSS geom |
|---|---|---|---|
| Serial | 476us | 810us | 8592kB |
| Cold banding (fresh backend/band/frame) | 3313us | 39836us | 11072kB |
| + persistent pool (P1-lite) | 3229us | 4196us | 13004kB |
| + row-memcpy blit | 1021us | 1493us | 11396kB |
| + size-matched pool reuse | 852us | 1514us | 12252kB |

Findings:

1. **The final blit was the single biggest overhead found.**
   `draw_pixmap` (per-pixel shader pipeline) cost ~2.2ms -- more
   than the whole serial frame. Bands occupy disjoint row ranges
   over a freshly cleared transparent main pixmap, so a row
   `copy_from_slice` is equivalent *under that invariant* (guard
   in P1a below). This fix is independent of threading policy and
   would benefit the current opt-in banding path as-is.
2. **The pool alone does not make banding win.** It fixes the
   full-scene catastrophe (39836->4196us: warm swash/layout/glyph
   caches) but geom barely moves (3229us) -- cold template tiles
   were never geom's dominant cost. Best banded result is still
   ~1.8x *slower* than serial (852 vs 476us geom).
3. **Remaining gap = replay + per-frame thread spawn (not yet
   separated).** With warm caches and cheap blit, each band still
   executes the *whole* stream (full scene: glyph_count 148
   banded vs 74 serial -- every band shapes/blits all text), and
   threads are spawned per frame. Attribution experiment is P2.
4. **Pool reuse has a size-matching trap.** Pool members popped
   in LIFO order were handed to bands of different heights
   (last band is shorter), forcing a `Pixmap::new` reallocation
   every frame (~170us). Assignment must be deterministic by
   band index/size.
5. **Memory cost is real:** RSS geom 8592->12252kB (+43%) with a
   2-member pool -- per-member cache budgets multiply.
6. **Correctness in the experiment:** all 252 software tests pass
   with pool + memcpy blit + lowered gate; no race, panic, or
   reset-omission surfaced. Not covered: pixel-identity of the
   bench scenes themselves (bench JSON carries no pixels) -- the
   P0 oracle must add a pixel-hash comparison before anything
   lands.

Conclusion: threading over tiny-skia is achievable, but the win
requires *both* remaining levers together -- recording bucketing
(kills replay) and persistent workers (kills spawn) -- on top of
warm caches. Pool-only banding should not be the default.

## Phases (revised order)

### P0 -- Oracles (no behavior change) *[unchanged, extended]*

- Bench: bench-compare geom/full pinned + unpinned, banding
  on/off; raster us, RSS, aggregated cache hits/misses.
- **Pixel-hash oracle (new, from experiment gap):** hash the
  banded framebuffer and the serial framebuffer for geom/full
  and for synthetic streams (shapes spanning band boundaries,
  fractional rects, clip paths crossing bands, rotated images,
  text on path, pattern-fill text = ineligible fallback).
  Existing banded==direct unit tests are the base.
- Ineligible-stream oracle: layers/masks/shadows/glass/backdrop/
  pattern-text fall back to serial, byte-identical to today.

### P1a -- Row-memcpy final blit (immediate, independent)

Replace `draw_pixmap` band compositing with row copies, gated on
the invariant that makes it equivalent: bands disjoint, main
pixmap freshly cleared by `begin_frame`, and
`self.clip_mask.is_none()` (the old blit respected a clip mask;
`begin_frame` resets it, but guard explicitly). Keep eligibility
rules unchanged. This alone removes the ~2.2ms blit tax from any
banded frame.

### P1b -- Persistent pool with deterministic assignment

- `band_pool: Vec<SoftwareBackend>`; members taken out for a
  banded frame and returned after join (experiment-proven shape).
- **Assign by band index/size deterministically** (experiment
  finding 4): member i serves band i; pixmap reallocated only
  when the surface size actually changes.
- Audit `begin_frame`/`reset_layers` for *every* field: fresh
  backends masked reset omissions (clip/mask buffers, layer
  pool, damage, stacks, timing and byte counters). Assert empty
  stacks at take/return in debug.
- Panic safety: a failed band thread quarantines its member
  (drop + lazy recreate); main pixmap written only after all
  joins succeed (existing discipline).
- Memory gate: cap bands by `available_parallelism`; measure
  RSS vs the +43% experiment data point; shrink per-member
  budgets if needed.

### P2 -- Attribution: replay vs spawn (measurement only)

Before committing to P4/P5, separate the remaining ~375us
(852-476us geom) between (a) whole-stream replay per band and
(b) per-frame `thread::scope` spawns. Cheap probes: spawn-cost
microbenchmark on this platform; a bucketing prototype behind a
flag in the experiment tree (batcher ranges, see P4) measured
against replay. P4/P5 proceed only with these numbers.

### P3 -- Recording bucketing in the batcher (elevated: required for a win)

- Reuse transform-stack-aware `cmd_bounds`
  (`core/src/render_graph/batcher.rs`, already used by
  `apply_layer_bounds`, F-238) for per-command bounds.
- Assign each command to every band its bounds intersect
  (stable order in-band; spanning commands execute in each
  intersecting band under the integer origin translate -- exact
  by the shared-replay argument, now test-covered).
- Execution takes band index ranges over the command slice
  (internal loop variant; no `RenderCommand` change).
- Fallback preserved: any ineligible command (layers, masks,
  glass, surfaces, custom shaders, backdrop, shadows;
  pattern-fill text) -> whole frame serial.
- `build()` has no surface size today: pass `(surface_h, band_h)`
  into a new internal pass, or compute ranges in the backend
  from a side-table. Decide in design; do not add a bounds
  field to every command variant.
- Bonus: bucketing also fixes observability -- counters stop
  summing replays (glyph_count doubled under replay).

### P4 -- Persistent workers (paired with P3)

Long-lived threads with one job slot per band replace per-frame
spawns, **only if P2 shows spawn cost matters**. If P2 shows
spawn is negligible, skip P4 entirely -- bucketing + pool may
suffice with `thread::scope`.

### P5 -- Cache sharing (demoted; only if warm-pool misses remain)

Pool members already amortize caches after frame 1 (experiment:
full 39836->4196us from warmth alone). Sharing via
`Arc<Mutex<...>>` (map + LRU + byte accounting in one struct,
locks only around map ops, double-checked insert) is justified
only if P1b/P3 measurements show miss costs or RSS duplication
that seeding cannot fix. Seeding (clone warm maps into members
once) remains the cheaper fallback.

### P6 -- Row-slice bands (optional, last)

Draw bands into `PixmapMut` row slices of the main pixmap:
removes band allocations and the memcpy blit, but forces
lifetime plumbing through `SoftwareBackend` (generic lifetime
or owned/borrowed pixmap enum) -- widest ripple, smallest
remaining win after P1a. Only if profiling demands it.

### P7 -- Default-on (last, gated by P3 numbers)

Eligibility by pixel count from P0 data (not `h >= 512`);
`BITRAS_BANDING` tri-state (unset=auto, 0=off, 1=force);
`set_banding` API unchanged. Rollback at any time via env.

## Interference evaluation (تداخل) -- updated with experiment findings

| Touchpoint | Interaction | Disposition |
|---|---|---|
| Final blit vs clip mask | Old `draw_pixmap` respected `clip_mask`; memcpy ignores it. Safe only because `begin_frame` resets the mask and entry state is no-clip -- but this is now an explicit invariant to guard, not luck. | P1a guard `clip_mask.is_none()`; clip-crossing-band oracle in P0. |
| Pool member size vs band height | LIFO pop mismatched heights -> per-frame realloc (~170us measured). | P1b deterministic assignment by band index. |
| Pool RSS multiplication | +43% RSS measured (2 members, geom). Budgets are per-backend. | Cap bands; P5 only if needed; RSS gate per phase. |
| F-238 origin contract | Band backends already live on it (`origin` set after `begin_frame`). Pool reuse must re-run the ordering every frame. | Keep; parity tests incl. gradients exist. |
| Sized layers / masks / shadows / glass / backdrop | Banding-ineligible today; band layer pools must stay empty. | Unchanged eligibility; debug asserts at take/return. |
| Pattern-fill text | Device-space sampling; excluded from shared replay (clone path exists). | Keep clone path (P1b); whole-frame fallback (P3). |
| Begin-frame resets | Fresh backends masked omissions. Experiment: no failure in 252 tests, but coverage of banded reuse is thin (default-off path). | Audit + asserts in P1b; banded-reuse tests in P0. |
| Timing counters | Replay sums per-band counters -> distorted observability (glyph_count x2). | Fixed naturally by P3 bucketing. |
| Font system (global, D-016) | Already shared; late loads invalidate layouts by generation. | Verify pool members observe generations (P0 test). |
| Batcher recording pass (F-238) | P3 reuses `cmd_bounds`; layer-bounds semantics untouched. | Additive pass only. |
| GPU backends | Untouched (banding is software-only; D-31 GPU sizing separate). | No overlap. |

## Interconnection (ترابط)

- `backends/software/src/lib.rs` -- pool field, cache structs
  (P1b/P5), `begin_frame` reset audit.
- `backends/software/src/execute.rs` -- blit (P1a), pool
  take/return + quarantine (P1b), band ranges (P3), workers (P4).
- `backends/software/src/{gradient,text}.rs` -- origin contract
  unchanged; locks only if P5 happens.
- `core/src/render_graph/batcher.rs` -- `cmd_bounds` reuse (P3).
- `core/src/command.rs` -- `translate` (clone path retained).
- `fonts/src/*` -- already global; no change expected.
- `tools/bench-compare` -- P0 measurements + pixel-hash oracle.
- No public trait/API changes in any phase.

## Breakage assessment (هل تكسر شيئًا؟) -- updated

- **Public API: nothing breaks** in P0-P5/P7. P6 (deferred) is
  the only lifetime-rippling phase.
- **Pixels:** eligible streams remain byte-identical *by
  construction* (integer band offsets). Experiment caveat: the
  252-test suite passes with pool+memcpy+lowered gate, but
  bench-scene pixels were never compared -- hence the P0
  pixel-hash oracle is now a hard gate, and the memcpy guard
  (`clip_mask.is_none()`) is mandatory, not optional.
- **Ineligible streams:** unchanged serial path.
- **Concurrency:** one thread per member; main pixmap written
  only after all joins; panic quarantines a member. No locks
  until optional P5 (single-cache locks, map ops only).
- **Memory:** measured +43% RSS for a 2-member pool on geom --
  the main cost to manage; band cap + budgets are the levers.
- **Determinism:** fixed band assignment and blit order;
  output independent of scheduling.
- **Rollback:** `BITRAS_BANDING=0` restores today's serial path
  at every phase; each phase is an independently revertible
  commit. Experiment code itself lives only in the isolated
  copy and never touched the original tree.

## Verification gates (per phase)

- `cargo test -p bitras-software` green (252 + new parity and
  banded-reuse tests), clippy workspace `-D warnings`,
  `cargo fmt --check`.
- Pixel-hash oracle: banded == serial on bench scenes and
  synthetic crossing streams.
- bench-compare geom/full pinned + unpinned vs P0 baseline;
  RSS within cap; cache hits comparable to serial.
- Fallback suites byte-identical: SVG filters, layered scenes,
  pattern-text scene.

## Verification addendum (isolated tree, 2026-12-16, after rev. above)

Three open questions from the experiment were verified in the
isolated copy (`/tmp/bitras-exp`); the original tree was
not modified by any of this.

1. **Pixel identity -- PASS.** A dedicated example renders the
   geom and full keyboard scenes serially and banded (pool +
   memcpy blit, warmed pools) and compares framebuffers:
   both scenes byte-identical (equal FNV hashes, 0 differing
   pixels, max channel diff 0). The P0 pixel-hash oracle is
   therefore satisfiable by construction/test on real scenes,
   not just unit streams. Clip-path-crossing-bands and rotated
   image probes remain to be added as unit tests before landing.
2. **Spawn cost -- measured, not dominant yet.** `thread::scope`
   spawn+join per frame on this machine: 2 threads 77us, 4
   threads 124us, 8 threads 297us. Against the remaining geom
   gap (852-476=376us) spawn is ~20%. It becomes relatively
   larger only after bucketing shrinks the raster wall time;
   P4 (persistent workers) stays conditional.
3. **Band imbalance -- a new, concrete term.** Fixed
   `BAND_H=256` splits a 320-row surface into 256+64: the large
   band carries ~80% of the work, so the wall floor is ~380us
   even with zero spawn/replay cost. Band sizing must target
   `available_parallelism` equal bands (P1b/P3), not fixed
   height. Pinned-to-2-cores banded geom measured 912us
   (~ unpinned 852us), confirming the gap is overhead/balance,
   not scheduler noise.
4. **Clip-mask guard for the memcpy blit -- confirmed necessary.**
   `begin_frame` resets the clip mask (`lib.rs` `reset_clip_mask`;
   damage frames are already banding-ineligible), so after a
   proper `begin_frame` the mask is None. But `execute()` is
   public trait API and can be called without `begin_frame`,
   leaving a stale clip from an unbalanced prior stream; the old
   `draw_pixmap` blit respected it, memcpy would not. P1a's
   `clip_mask.is_none()` guard is therefore mandatory.

Updated gap decomposition (geom, best experimental banded
852us vs serial 476us): band imbalance floor ~380us wall,
spawn+join ~77us, remainder (replay dispatch, duplicate
`begin_frame` fills, memcpy blit, join tail) ~395us. Bucketing
(P3) attacks the remainder and, with parallelism-sized equal
bands, the floor; persistent workers (P4) attack the 77us.

## P3 addendum (bucketing landed, default-on rejected on evidence)

Implemented after evaluation (interference / interconnection /
breakage / features):

- **Core:** `cmd_bounds` helpers extracted from `apply_layer_bounds`
  to module level and exported as `render_graph::command_bounds`
  (per-command device bounds, transform-stack aware; behavior of
  layer bounds unchanged, core suite green). One correctness fix
  fell out: `StrokeRect` bounds now pad by `width/2 + 1` (centered
  strokes spill outside the rect; the old unpadded bounds dropped
  the spill row at band boundaries -- and could under-size F-238
  layer targets by the same 1px).
- **Software:** dispatch loop extracted to `execute_iter`
  (serial and banded share one code path); band threads execute
  only intersecting commands (control commands with `None` bounds
  run in every band); bands sized by `available_parallelism`
  (64px floor) instead of fixed 256px.
- **Oracle finding:** tiny-skia image filtering is
  destination-height sensitive at band-edge rows (measured at
  rotation 0 and 0.6). Frames containing `DrawImage` are excluded
  from banding (serial fallback). Blast radius: banding is
  opt-in, so default rendering is untouched; opted-in image
  frames lose parallelism but were previously *wrong* at band
  edges. Clip paths crossing bands verified pixel-identical;
  rotated images verified serial-fallback-identical.

Measured (isolated copy, gate lowered for the 900x320 harness,
medians of 100, unpinned): geom serial 492us, replay-banded
759us, **bucketed 614us**; full serial 775us, replay 1291us,
**bucketed 742us**. Bucketing is a large improvement over replay
but at 288k pixels still does not beat serial on geom and only
ties on full -- spawn/join (~77-124us) and fill/blit tails eat
the raster win. **P7 (default-on) therefore fails its evaluation
at this size and is not implemented**; revisit at larger surfaces
or after P4. P4 (persistent workers) and P5 (cache sharing)
remain deferred: spawn is measured small, pool warmth suffices.

## P7 re-evaluation (2026-12-16, after F-243/F-244)

Default-on was re-measured in the isolated tree (gate lowered for
the 900x320 harness; bench-compare, medians of 100, unpinned,
two independent runs):

- geom (288k px): serial 492/480us; bucketed 614/501us -- banded
  loses or ties.
- full (288k px): serial 775/802us; bucketed 742/747us -- banded
  wins ~5%.
- Band-count sensitivity at 288k (2/3/4 threads): geom
  611/481/540us, full 910/792/671us vs serial 480/802us. No band
  count wins both scenes; run-to-run variance (~10%) swamps the
  effect at this size. An adaptive formula (bands by pixel
  count) did not survive the data either.
- Larger surfaces (isolated timing example): 720p and 1080p
  bucketed ratios 0.78-0.95 across geom/full in one run, but
  serial baselines shifted between harnesses/runs enough that
  the win is not established beyond doubt.

**P7 remains rejected: banding stays opt-in** (`BITRAS_BANDING=1`
or `set_banding(true)`), eligibility `h >= 512 && pixels >=
256_000` unchanged. Revisit only with (a) persistent workers
removing spawn cost (P4) *and* fresh measurements, or (b) a
large-surface default-on threshold (e.g. >= 2Mpx) backed by
repeated same-process A/B measurements. F-244 closed the last
two residuals (SDF-text oracle passes as-is; layout/shape/blit
counters aggregate from band members).

## P4 evaluation (persistent workers) -- implemented, measured, rejected

A persistent-worker variant was implemented in the working tree
(channel jobs carrying pooled backends, lazy spawn, join-on-drop,
respawn-on-panic), all 260 software tests and workspace clippy
green, then measured in the isolated tree (gate lowered,
bench-compare, medians of 100, unpinned) against the scoped-thread
bucketed implementation:

- geom (288k px): serial 485us; scoped bucketed 614/501us (two
  runs); persistent workers 519us -- inside scoped variance.
- full (288k px): serial 794us; scoped bucketed 742/747us
  (two consistent runs); persistent workers 889us -- clearly
  worse. The per-frame `Arc<Vec<RenderCommand>>` clone plus
  channel wake-up latency ate the ~124us spawn saving.

**P4 is rejected on measurement** and was reverted before commit;
the scoped-thread implementation (F-240..F-244) stands. Spawn
cost is not the binding constraint at these sizes -- variance and
synchronization tails are. Revisit only if a future measurement
shows spawn dominating (e.g. many more bands at 4K+ surfaces).
With P7 already rejected and P4 now rejected on evidence, the
multithreading plan is complete at opt-in scope.

## F-245 addendum: band-count formula from measured rates

A mathematical-rules experiment (isolated tree, gate lowered)
swept band counts {1,2,3,4,6,8} over surfaces {900x320,
1280x720, 1920x1080} x scenes {geom, full} (medians; banded
wall us, serial in the same run as ratio):

- 900x320 geom: 602/619/492/474/547/603 (serial ~597) -- best 4.
- 900x320 full: 1114/1170/888/952/956/943 (serial ~1072) -- best 3.
- 720p geom: 2142/2666/2230/2285/2181/2194 (serial ~2138) -- none beats serial.
- 720p full: 3981/3852/3339/3993/4293/3841 (serial ~4116) -- best 3.
- 1080p geom: 5673/6730/5629/5199/6018/5460 (serial ~5626) -- best 4.
- 1080p full: 9581/9716/7690/8368/8398/8502 (serial ~9611) -- best 3.

(Bands=1 goes through the ineligible/serial path, so it tracks
the serial baselines and calibrates run-to-run drift ~5%.)

Rules that survive the data: 2 bands are never best and usually
worst (spawn+sync tails dominate at degree 2); 3-4 bands are
best-or-tied in every cell; >=6 never beats 4. Hence
`bands = cores >= 3 ? min(cores, 4) : 1` (F-245). A pixel-count
formula (`ceil(pixels/300k)` etc.) was also evaluated against
the same table and rejected: it picks 2 at 288k (worst) or
overshoots at 720p. Scene-aware formulas (text fraction) fit
within noise and were not adopted. Amdahl-style fit:
best ratios 0.79-0.84 at n=3-4 imply effective serial fractions
~0.5-0.65 once spawn (77-297us by degree), duplicate fills and
the memcpy blit are counted -- no formula recovers the remaining
gap at 288k, which is why P7 stays rejected.
