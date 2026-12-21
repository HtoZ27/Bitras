#!/usr/bin/env bash
# Feature-matrix gate: every supported feature combination must at
# least compile (lib + tests/examples targets). Regression coverage
# for the `--no-default-features` breakage class: a helper gated
# behind `svg-text` while its callers were unconditional kept the
# whole matrix green only because every internal consumer forced
# bitras-core's default features on. Consumers now declare
# `default-features = false` and forward features explicitly, so
# this matrix is the real contract.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$PROJECT_ROOT"

fail=0
check() {
    echo "== cargo check $*"
    if ! cargo check "$@" --all-targets; then
        echo "FAIL: cargo check $*"
        fail=1
    fi
}

# bitras-core: default, everything, nothing, and each opt-in alone.
check -p bitras-core
check -p bitras-core --all-features
check -p bitras-core --no-default-features
for f in simd svg-selectors svg-text svg-gradient svg-group-opacity svg-color-rotation; do
    check -p bitras-core --no-default-features --features "$f"
done

# Backends: defaults forward the SVG paints to core; bare builds
# must compile with core completely feature-free.
for p in bitras-software bitras-opengl bitras-vulkan bitras-webgpu bitras-vello-cpu; do
    check -p "$p"
    check -p "$p" --no-default-features
done

# Iced integration: defaults, each single backend bare (no SVG
# paints unless requested), and everything at once.
check -p bitras-iced
check -p bitras-iced --no-default-features --features software
check -p bitras-iced --no-default-features --features opengl
check -p bitras-iced --no-default-features --features vulkan
check -p bitras-iced --no-default-features --features webgpu
check -p bitras-iced --all-features

check -p bitras-iced --no-default-features --features vello-cpu
check -p bitras-iced --no-default-features --features vello-cpu,svg-color-rotation
check -p bitras-iced --no-default-features --features opengl,vello-cpu

# The original breakage was a compile failure, but feature-gated
# paint tests hid the same class at runtime: run the bare-core
# suite (svg paint tests are cfg-gated per feature) so a bare
# build is tested, not just compiled.
echo "== cargo test -p bitras-core --no-default-features"
if ! cargo test -p bitras-core --no-default-features; then
    echo "FAIL: cargo test -p bitras-core --no-default-features"
    fail=1
fi

exit $fail
