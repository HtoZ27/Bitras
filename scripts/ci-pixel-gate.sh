#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$PROJECT_ROOT"
COMPARE_PNG="$PROJECT_ROOT/target/release/compare-png"
TIMEOUT_SEC="${A2_TIMEOUT:-30}"

source "$SCRIPT_DIR/a2/vectors.sh"

cargo build --release -p compare-png -p widget-glass

export A2_CANDIDATE_DIR="$PROJECT_ROOT/target/a2-ci-run-a"
bash "$SCRIPT_DIR/a2/candidate.sh" "$PROJECT_ROOT/target/release/widget-glass" "230x600" > /dev/null
export A2_CANDIDATE_DIR="$PROJECT_ROOT/target/a2-ci-run-b"
bash "$SCRIPT_DIR/a2/candidate.sh" "$PROJECT_ROOT/target/release/widget-glass" "230x600" > /dev/null

fail=0
for layout in "${LAYOUTS[@]}"; do
    a="$PROJECT_ROOT/target/a2-ci-run-a/${layout}.png"
    b="$PROJECT_ROOT/target/a2-ci-run-b/${layout}.png"
    if [ ! -f "$a" ] || [ ! -f "$b" ]; then
        echo "FAIL $layout: missing capture"
        fail=1
        continue
    fi
    if timeout "$TIMEOUT_SEC" "$COMPARE_PNG" "$a" "$b" > /dev/null 2>&1; then
        echo "PASS $layout: deterministic"
    else
        echo "FAIL $layout: run-to-run pixels differ"
        fail=1
    fi
done
exit $fail
