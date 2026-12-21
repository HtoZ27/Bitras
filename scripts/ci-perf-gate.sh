#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
BASELINE="$PROJECT_ROOT/docs/baseline-2026-12-10.json"
cd "$PROJECT_ROOT"
CURRENT="$PROJECT_ROOT/target/ci-perf-current.json"
READ_META="$PROJECT_ROOT/target/release/read-meta"
BENCH_COMPARE="$PROJECT_ROOT/tools/bench-compare/target/release/bench-compare"

cargo test --release -p bitras-software test_warm_raster_within_800us

cargo build --release --manifest-path "$PROJECT_ROOT/tools/bench-compare/Cargo.toml"
# read-meta is a workspace member; build it explicitly (F-099: the gate
# previously assumed a prebuilt binary and failed on a fresh runner).
cargo build --release -p read-meta
"$BENCH_COMPARE" full > "$CURRENT"

# Informational vello_cpu 0.4 parity numbers (F-099): same scenes through
# the current reference renderer, multithreaded, text included in
# vello-full. Not gated (runner hardware differs from the baseline
# machine) but recorded in the log so drift is visible. vello-full needs
# an Arabic+Latin covering font; warn instead of failing if absent.
"$BENCH_COMPARE" vello > "$PROJECT_ROOT/target/ci-perf-vello-geom.json" || echo "WARN: vello geom run failed"
"$BENCH_COMPARE" vello-full > "$PROJECT_ROOT/target/ci-perf-vello-full.json" || echo "WARN: vello-full run failed (font missing? set BITRAS_BENCH_FONT)"
"$READ_META" "$PROJECT_ROOT/target/ci-perf-vello-geom.json" 2>/dev/null || true
"$READ_META" "$PROJECT_ROOT/target/ci-perf-vello-full.json" 2>/dev/null || true

"$READ_META" "$CURRENT"

"$READ_META" --compare "$BASELINE" "$CURRENT" | tee /tmp/ci-perf-compare.txt
ratio() { awk -v m="$1" '$1==m {print $8}' /tmp/ci-perf-compare.txt; }

raster=$(ratio raster_us)
rss=$(ratio rss_kb)
hwm=$(ratio hwm_kb)
shape_b=$(ratio shape_cache_bytes)
shape_e=$(ratio shape_cache_entries)
glyphs=$(ratio glyph_count)

[ -n "$raster" ] && [ -n "$rss" ] && [ -n "$hwm" ] && [ -n "$shape_b" ] && [ -n "$shape_e" ] && [ -n "$glyphs" ] || exit 1
# Perf plan 8.2 (F-145c): any atlas glyph drop in the current run
# fails the gate outright (baseline predates the counter, so this
# checks absolute values in CURRENT, not a ratio).
python3 - "$CURRENT" << 'PYEOF'
import re, sys
text = open(sys.argv[1]).read()
drops = [int(x) for x in re.findall(r'"atlas_drops":(\d+)', text)]
if drops and max(drops) > 0:
    print(f"atlas_drops={max(drops)} GATE-FAIL (glyphs dropped; perf plan 5.5)")
    sys.exit(1)
print(f"atlas_drops max={max(drops) if drops else 0} OK")
PYEOF
python3 - "$raster" "$rss" "$hwm" "$shape_b" "$shape_e" "$glyphs" << 'EOF'
import sys
raster, rss, hwm, shape_b, shape_e, glyphs = map(float, sys.argv[1:])
# Tightened from 2.0 (F-099, adversarial review C3): a >50% regression
# against the recorded baseline now fails. The baseline was regenerated
# 2026-12-10 from current code (the September baseline predated several
# cache additions and failed on shape-entry count alone). Shape metrics
# get a band rather than exact equality (font sets differ per machine);
# glyph count stays near-exact (+/-10%).
ok = raster <= 1.5 and rss <= 1.5 and hwm <= 1.5
ok = ok and shape_b <= 1.5 and shape_e <= 1.5 and 0.9 <= glyphs <= 1.1
print(raster, rss, hwm, shape_b, shape_e, glyphs, "GATE-PASS" if ok else "GATE-FAIL")
sys.exit(0 if ok else 1)
EOF
