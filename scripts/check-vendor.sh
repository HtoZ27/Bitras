#!/usr/bin/env bash
# Verify the vendored cosmic-text tree matches third_party/cosmic-text/VENDOR.sha256
# and that no unlisted file was added.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT/third_party/cosmic-text"

if [ ! -f VENDOR.sha256 ]; then
    echo "error: third_party/cosmic-text/VENDOR.sha256 is missing" >&2
    exit 1
fi

expected="$(cut -d' ' -f3- VENDOR.sha256 | LC_ALL=C sort)"
actual="$(find Cargo.toml src -type f -print | LC_ALL=C sort)"
if [ "$expected" != "$actual" ]; then
    echo "error: vendored cosmic-text files differ from VENDOR.sha256" >&2
    diff -u <(printf '%s\n' "$expected") <(printf '%s\n' "$actual") >&2 || true
    echo "If this is an intentional patch update, refresh VENDOR.sha256 and VENDOR.md." >&2
    exit 1
fi

sha256sum --check --quiet VENDOR.sha256
echo "cosmic-text vendor hashes OK ($(printf '%s\n' "$expected" | wc -l | tr -d ' ') files)"
