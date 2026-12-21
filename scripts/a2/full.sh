#!/usr/bin/env bash
# A2 Full Validation Pipeline
#
# Usage: scripts/a2/full.sh [BINARY] [SIZE]
#
# Steps:
#   1. Build compare-png tool
#   2. Capture candidate screenshots
#   3. Compare each candidate against its reference
#   4. Report pass/fail per test vector
#   5. Exit 0 if all pass, 1 if any fail

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
REFERENCE_DIR="$PROJECT_ROOT/reference"
CANDIDATE_DIR="$PROJECT_ROOT/target/a2-candidate"
DIFF_DIR="$PROJECT_ROOT/target/a2-diff"
COMPARE_PNG="$PROJECT_ROOT/target/release/compare-png"
TIMEOUT_SEC="${A2_TIMEOUT:-30}"
source "$SCRIPT_DIR/vectors.sh"

BINARY="${1:-$PROJECT_ROOT/target/release/widget-glass}"
SIZE="${2:-230x600}"

mkdir -p "$DIFF_DIR"

echo "╔══════════════════════════════════════════╗"
echo "║       A2 Validation Pipeline             ║"
echo "╚══════════════════════════════════════════╝"
echo ""

echo "── Step 1: Build compare-png + widget-glass ──"
if cargo build --release -p compare-png -p widget-glass 2>/dev/null; then
    echo "  ✅ compare-png + widget-glass built"
else
    echo "  ❌ Failed to build compare-png / widget-glass"
    exit 1
fi
echo ""

# Step 2: Capture candidates
echo "── Step 2: Capture candidates ──"
bash "$SCRIPT_DIR/candidate.sh" "$BINARY" "$SIZE"
echo ""

# Step 3: Compare
echo "── Step 3: Compare reference vs candidate ──"
echo ""

LAYOUTS=("empty" "fr-afnor" "ara")
PASS_COUNT=0
FAIL_COUNT=0
SKIP_COUNT=0

for layout in "${LAYOUTS[@]}"; do
    ref="$REFERENCE_DIR/$(ref_file "$layout")"
    cand="$CANDIDATE_DIR/${layout}.png"
    diff_out="$DIFF_DIR/${layout}-diff.png"

    echo "  [$layout]"

    if [ ! -f "$ref" ]; then
        echo "    ⏭️  SKIP — no reference image"
        echo "       Run: scripts/a2/reference.sh"
        SKIP_COUNT=$((SKIP_COUNT + 1))
        continue
    fi

    if [ ! -f "$cand" ]; then
        echo "    ❌ FAIL — no candidate image"
        FAIL_COUNT=$((FAIL_COUNT + 1))
        continue
    fi

    # Run compare-png with timeout. Do NOT pipe it into a `while`
    # loop: under `set -o pipefail`, `if pipeline` sends every
    # non-zero compare-png exit (1=REVIEW, 2=FAIL) to the else
    # branch, whose only case was TIMEOUT (124) -- failures were
    # silently swallowed and the script exited 0. Capture the
    # exit code directly instead.
    log_out="$DIFF_DIR/${layout}-compare.log"
    exit_code=0
    timeout "$TIMEOUT_SEC" "$COMPARE_PNG" "$ref" "$cand" --diff "$diff_out" >"$log_out" 2>&1 || exit_code=$?
    while IFS= read -r line; do
        echo "    $line"
    done <"$log_out"
    if [ "$exit_code" -eq 0 ]; then
        echo "    PASS"
        PASS_COUNT=$((PASS_COUNT + 1))
    elif [ "$exit_code" -eq 1 ]; then
        echo "    REVIEW (diff 0.1% - 1.0%, counted pass; FAIL in strict pixel gate)"
        PASS_COUNT=$((PASS_COUNT + 1))
    elif [ "$exit_code" -eq 124 ]; then
        echo "    TIMEOUT"
        FAIL_COUNT=$((FAIL_COUNT + 1))
    else
        echo "    FAIL (compare-png exit $exit_code)"
        FAIL_COUNT=$((FAIL_COUNT + 1))
    fi
    echo ""
done

# Step 4: Summary
echo "══════════════════════════════════════════"
echo "  Summary:"
echo "    PASS:  $PASS_COUNT"
echo "    FAIL:  $FAIL_COUNT"
echo "    SKIP:  $SKIP_COUNT"
echo "══════════════════════════════════════════"

if [ $FAIL_COUNT -gt 0 ]; then
    echo "  ❌ VALIDATION FAILED"
    echo "  Diff images in: $DIFF_DIR"
    exit 1
elif [ $SKIP_COUNT -gt 0 ]; then
    echo "  🔶 PARTIAL — some tests skipped (no reference images)"
    exit 0
else
    echo "  ✅ ALL TESTS PASSED"
    exit 0
fi
