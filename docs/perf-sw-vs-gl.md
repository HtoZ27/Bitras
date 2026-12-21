# Performance gate: software vs OpenGL (Phase 0)

`backends/opengl/tests/bench_sw_vs_gl.rs` implements the Phase 0 atomic
decision gate for the software backend against the headless OpenGL backend.
Both render the same 800x320 OSK scene (60 labelled keys) for 120 frames in
the same process, measuring per-frame wall time (`begin_frame` +
`execute` + `end_frame`) and process RSS delta.

## Separation from health tests

The three benchmark tests (`bench_software_baseline`,
`bench_gl_headless`, `phase0_atomic_gate_decision`) are `#[ignore]d`.
Normal `cargo test` / the llvmpipe `gpu-backends` health job only compiles
the target and runs the fast threshold/renderer policy unit tests; it does
not execute or gate on benchmark numbers.

The blocking `perf-gpu` CI job runs `scripts/ci-perf-gpu.sh` on the
self-hosted hardware-GL runner:

- `runs-on: [self-hosted, gpu, gt-1030]`
- release profile, `BITRAS_STRICT_GPU_TESTS=1`, `EGL_PLATFORM=surfaceless`
- runs the ignored benchmark tests with `--include-ignored --nocapture
  --test-threads=1`
- uploads `target/perf-sw-vs-gl.json` and `target/perf-sw-vs-gl.log` as
  the `perf-sw-vs-gl-<run_id>` artifact with `if: always()` so failed
  gates still publish their measurements.

The script accepts `BITRAS_PERF_DEBUG=1` for a quick local non-release
smoke run; release is canonical for CI comparisons.

## Runner provisioning (one-time, outside the repo)

The workflow targets custom labels `gpu` and `gt-1030`. On the machine with
the NVIDIA GT 1030 (driver with EGL support; no display server is required
because the script requests surfaceless EGL):

1. Install the build prerequisites for the runner user
   (`build-essential pkg-config libegl1 libfontconfig-dev libfreetype6-dev
   libxkbcommon-dev`), Rust/cargo, and check out this repository as a GitHub
   self-hosted runner under repository Settings -> Actions -> Runners -> New
   self-hosted runner (Linux x64). The runner user must be able to open the
   GPU device nodes (`/dev/nvidia*`, e.g. via the `video`/`render` group).
2. Register the runner with the labels, using a short-lived token from the
   GitHub UI (never commit it):

   ```sh
   ./config.sh --url https://github.com/HtoZ27/Bitras --token <RUNNER_TOKEN> \
       --name bitras-gt1030 --labels gpu,gt-1030 --unattended
   ./run.sh
   ```

   Install it as a service if it should run unattended. The `perf-gpu` job
   stays queued until a runner with both custom labels is online.

## Thresholds and comparison policy

The gate compares the same-run software baseline against hardware GL, so
absolute wall times do not need to be portable across machines. Limits are
fixed constants in `bench_sw_vs_gl.rs` and recorded in the report:

| Budget | Pass condition | Limit |
|---|---|---|
| CPU (per-frame average) | `gl_avg_us <= sw_avg_us * 1.20` | at most 20% slower than software |
| RSS delta (VmRSS before -> after, kB) | `gl_rss_delta_kb <= sw_rss_delta_kb + 0.30 * max(sw_rss_delta_kb, 1024)` | at most 30% bloat over software delta, with a 1024 kB floor |

Decision is atomic OR: **PASS** when either the CPU budget or the RSS budget
holds; **FAIL** only when GL regresses more than 20% CPU **and** more than
30% RSS versus software. A failed hardware gate writes the JSON report
(`"gate":"fail"`) and then panics, so the test binary, cargo and CI exit
nonzero. Unit tests cover the CPU/RSS boundaries and the both-regress fail
case, including the 1024 kB RSS floor.

`cpu_diff_pct` is positive when GL is faster and negative when GL is slower;
`rss_diff_pct` uses the software RSS delta as denominator (with a 1 kB
floor for display only). The gate itself uses the formulas above.

### Hardware-only policy (no DEFERRED)

Software rasterizers (`llvmpipe`, `softpipe`, `swrast`, `swiftshader`,
or any renderer string containing `software`) are rejected:

- non-strict mode: prints `SKIP phase0_atomic_gate_decision: software
  renderer (...) is not hardware GL`, writes a report with
  `"gate":"skip"`, and returns without a gate verdict;
- strict mode (`BITRAS_STRICT_GPU_TESTS`, as used by CI): writes the
  report with `"gate":"fail"` and panics with
  `BITRAS_STRICT_GPU_TESTS: hardware GL required, got software renderer (...)`.

A missing EGL stack is handled by the shared harness in
`backends/opengl/tests/support/egl.rs`: non-strict prints
`SKIP phase0_atomic_gate_decision: <reason>` and strict panics with
`BITRAS_STRICT_GPU_TESTS: GPU unavailable, test did not run`. There is no
`DEFERRED` gate outcome.

## Report artifact and comparability

Default report path is `target/perf-sw-vs-gl.json` (override with
`BITRAS_PERF_REPORT`); the captured test output is
`target/perf-sw-vs-gl.log` (override with `BITRAS_PERF_LOG`). The report
is written before the panic on a failed gate. Schema
`bitras-perf-sw-vs-gl/v1` contains:

- provenance: `commit` (`GITHUB_SHA` or `BITRAS_COMMIT`), `runner`
  (`RUNNER_NAME`), `renderer`, scene `width`/`height`/`frames`;
- measurements: `sw_avg_us`, `gl_avg_us`, `sw_fps`, `gl_fps`,
  `sw_rss_delta_kb`, `gl_rss_delta_kb`, `cpu_diff_pct`, `rss_diff_pct`,
  plus `sw_frame_us` / `gl_frame_us` per-frame execute() durations;
- policy: `cpu_limit_pct`, `rss_limit_pct`, `rss_base_floor_kb`,
  `software_renderer`, `gate` (`pass` | `fail` | `skip`), `reason`.

Compare runs only when `schema` matches and the renderer/runner is the same
hardware class; the relative `cpu_diff_pct` and `rss_diff_pct` values and
`gate` are the primary comparable quantities. Absolute microseconds are
informational across machines. The artifact name includes the CI run id and
the JSON carries the commit, so results can be ordered and diffed by commit.
The artifact keeps 120 per-frame durations on each side so a rerun can be
judged for steady-state outliers before comparing averages; for example:

```sh
python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print({k: d[k] for k in ("schema","commit","renderer","gate","sw_avg_us","gl_avg_us","cpu_diff_pct","rss_diff_pct")})' target/perf-sw-vs-gl.json
```

## Reproduction

```sh
bash scripts/ci-perf-gpu.sh

# Equivalent explicit release run:
EGL_PLATFORM=surfaceless BITRAS_STRICT_GPU_TESTS=1 \
  cargo test --release -p bitras-opengl --test bench_sw_vs_gl \
  -- --include-ignored --nocapture --test-threads=1
```
