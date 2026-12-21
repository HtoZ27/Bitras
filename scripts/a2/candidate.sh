#!/usr/bin/env bash
# A2 Phase 0: Capture candidate screenshots from the current build.
#
# Usage: scripts/a2/candidate.sh [BINARY] [SIZE]
#   BINARY  -- default: target/release/widget-glass
#   SIZE    -- default: 230x600

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
CANDIDATE_DIR="${A2_CANDIDATE_DIR:-$PROJECT_ROOT/target/a2-candidate}"
TIMEOUT_SEC="${A2_TIMEOUT:-30}"
source "$SCRIPT_DIR/vectors.sh"

BINARY="${1:-$PROJECT_ROOT/target/release/widget-glass}"
SIZE="${2:-230x600}"

mkdir -p "$CANDIDATE_DIR"

echo "=== A2 Candidate Capture ==="
echo "  binary:   $BINARY"
echo "  size:     $SIZE"
echo "  output:   $CANDIDATE_DIR"
echo "  timeout:  ${TIMEOUT_SEC}s"
echo ""

if [ ! -x "$BINARY" ]; then
    echo "  Binary missing — building default capture binary..."
    if ! (cd "$PROJECT_ROOT" && cargo build --release -p widget-glass 2>/dev/null); then
        echo "ERROR: Binary not found or not executable: $BINARY"
        echo "  Build with: cargo build --release -p widget-glass"
        exit 1
    fi
fi

for layout in "${LAYOUTS[@]}"; do
    output="$CANDIDATE_DIR/${layout}.png"
    echo "  Capturing: $layout → $output"

    if timeout "$TIMEOUT_SEC" "$BINARY" \
        --screenshot "$output" \
        --frames 5 \
        --size "$SIZE" \
        --layout "$layout" 2>/dev/null; then
        if [ -f "$output" ]; then
            echo "    ✅ $(stat -c%s "$output" 2>/dev/null || stat -f%z "$output") bytes"
        else
            echo "    ❌ Screenshot file not created"
        fi
    else
        exit_code=$?
        if [ $exit_code -eq 124 ]; then
            echo "    ⏰ TIMEOUT after ${TIMEOUT_SEC}s"
        else
            echo "    ❌ Exit code: $exit_code"
        fi
    fi
done

echo ""
echo "=== Candidate capture complete ==="
ls -la "$CANDIDATE_DIR"/*.png 2>/dev/null || echo "  (no PNGs captured)"
