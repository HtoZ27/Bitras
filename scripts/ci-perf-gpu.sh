#!/usr/bin/env bash
# G-003: hardware-GL Phase 0 sw-vs-gl gate. Runs the #[ignore]d benchmark
# tests in release + strict mode on a real GPU runner (GT 1030 class) and
# keeps the JSON report/log for CI artifact upload. Thresholds and report
# schema: docs/perf-sw-vs-gl.md.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

REPORT="${BITRAS_PERF_REPORT:-$ROOT/target/perf-sw-vs-gl.json}"
LOG="${BITRAS_PERF_LOG:-$ROOT/target/perf-sw-vs-gl.log}"
mkdir -p "$(dirname "$REPORT")" "$(dirname "$LOG")"
rm -f "$REPORT" "$LOG"

export BITRAS_PERF_REPORT="$REPORT"
export BITRAS_STRICT_GPU_TESTS="${BITRAS_STRICT_GPU_TESTS:-1}"
export EGL_PLATFORM="${EGL_PLATFORM:-surfaceless}"
export BITRAS_COMMIT="${BITRAS_COMMIT:-$(git rev-parse HEAD 2>/dev/null || true)}"

ARGS=(-p bitras-opengl --test bench_sw_vs_gl -- --include-ignored --nocapture --test-threads=1)
if [ "${BITRAS_PERF_DEBUG:-0}" != "1" ]; then
    ARGS=(--release "${ARGS[@]}")
fi

cargo test "${ARGS[@]}" 2>&1 | tee "$LOG"
test -s "$REPORT"
