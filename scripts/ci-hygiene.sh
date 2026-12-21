#!/usr/bin/env bash
# Fast repository-hygiene gates (no Rust build): fix-log index, vendor
# integrity, file-size guards, production panic budget and absolute-path check.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

echo "== fix-log index =="
python3 scripts/check-fix-log.py

echo "== cosmic-text vendor hashes =="
bash scripts/check-vendor.sh

echo "== file-size guards =="
python3 scripts/check-file-sizes.py

echo "== production panic budget =="
python3 scripts/check-panic-budget.py

echo "== absolute home paths in tracked text =="
if git grep -nE "(^|[^[:alnum:]_:])/home/[[:alnum:]_.-]" -- \
    '*.md' '*.rs' '*.toml' '*.yml' '*.sh' '*.json'; then
    echo "error: absolute /home/ path in tracked text (use a relative path)" >&2
    exit 1
fi

echo "== tracked symlinks =="
if git ls-files -s | awk '$1 == 120000 {found=1; print "error: tracked symlink: " $4} END {exit found ? 1 : 0}'; then
    :
else
    exit 1
fi

echo "hygiene OK"
