# Production panic triage (unwrap / expect)

Bitras runs against host-provided scenes, SVG and Lottie documents, so a
panic in production code is a robustness defect. The triage freezes the
remaining `expect` count and removed every bare `.unwrap()` from
non-test code.

## Current state

- **0** bare `.unwrap()` calls in production Rust (was 8 during this pass).
- **84** `.expect(...)` calls, all with a message; frozen per file in
  [`scripts/panic-budget.txt`](../scripts/panic-budget.txt).
- Checked by `python3 scripts/check-panic-budget.py` (run in
  `scripts/ci-hygiene.sh`). Tests, examples, benches, fuzz targets,
  `third_party/` and `#[cfg(test)]` modules are excluded; comments are
  stripped before counting.

After this pass the budget is a ceiling, not a target: new production
panics fail CI. Replace a panic with an error/fallback where the failure is
reachable; only raise the budget with a reviewed justification.

## What changed

- `backends/opengl/src/lib.rs` (SVG clip path): two `clip_path.as_ref().unwrap()`
  calls replaced by `is_some_and` / `if let Some(path)`.
- `backends/opengl/src/clip.rs`: arithmetic-filter destination `unwrap`
  became an explanatory `expect`.
- `backends/opengl/src/glass.rs`: `lit_fluence_tex` uses `?`; the backdrop
  texture uses `let ... else { return; }`.
- `backends/vello-cpu/src/capture.rs` and `backends/vulkan/src/frame/record/`
  (scratch/custom/blit pools, WebGPU texture cache): the guarded `unwrap`s
  became `expect("...")` naming the invariant.

## Remaining inventory by category

| Category | Files (top counts) | Why a panic is currently considered unreachable |
|---|---|---|
| Checked invariants | `backends/vello-cpu/src/capture.rs` (9), `backends/vulkan/src/frame/present.rs` (6), `backends/opengl/src/clip.rs` (4), `core/src/tessellate/dash.rs` (4) | Guarded by a preceding check or a non-empty collection invariant in the same function (`checked above`, `non-empty run`, `unique after freshen`). |
| Parser guards | `integration/lottie-bitras/src/{parse_anim,helpers,lib}.rs` (12), `core/src/svg/parse/{defs,filters/elements}.rs` (3) | JSON/SVG shape is validated before the `expect`; malformed input returns `CompileError` / `SvgError`. |
| Diagnostic binaries | `integration/layer-shell/src/bin/layer-probe.rs` (17), `tools/compare-png/src/main.rs` (4), `tools/bench-compare/src/*` (4) | Dev/bench tools intentionally fail fast on missing Wayland/ENV resources. `layer-probe` is not part of any library path. |
| Cache / pool invariants | `backends/software/src/{execute,gradient/tiles}.rs` (3), `backends/opengl/src/glass.rs` (2), `fonts/src/colr.rs` (2) | A lookup that was just populated or a stack that is never emptied. |

`#[track_caller]`: the workspace has no shared panic-wrapping error helper;
its error types (`ImageStoreError`, `SvgError`, `CompileError`,
`VulkanError`, `WebGpuError`) are plain enums constructed without panicking,
so there is no helper to annotate today. If a panicking helper is added,
mark it `#[track_caller]` so callers report their own location.

## Not done in this pass

- Enabling `clippy::unwrap_used` / `expect_used` globally (would flag tests);
  the budget script is the enforcement mechanism for now.
- `unsafe_op_in_unsafe_fn` and `cargo-geiger` (separate unsafe audit).
- Replacing fail-fast `expect`s in the diagnostic binaries with `Result`
  plumbing (no production impact).
