#!/usr/bin/env python3
"""Repository size guards (tracked files only).

Limits are intentionally generous headroom over current sizes: they stop a
new multi-megabyte blob or an unbounded source/doc from landing, not a normal
edit. Structural splits of the largest Rust files are a 0.4 follow-up; this
guard freezes their current size in the meantime.
"""

from __future__ import annotations

import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
MAX_BYTES = 1024 * 1024  # 1 MiB for any tracked file
MAX_RS_LINES = 2200  # largest workspace file: backends/vulkan/src/lib.rs (~2100)
MAX_MD_LINES = 2500  # largest markdown: API_CHANGES.md (~2250)
MAX_FIX_LOG_BYTES = 128 * 1024
MAX_ARCHIVE_BYTES = 256 * 1024


def tracked() -> list[str]:
    out = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT)
    return sorted(p for p in out.decode().split("\0") if p)


def main() -> int:
    problems: list[str] = []
    for rel in tracked():
        path = ROOT / rel
        if not path.exists() or path.is_symlink():
            continue
        size = path.stat().st_size
        if size > MAX_BYTES:
            problems.append(f"{rel}: {size} bytes > {MAX_BYTES}")
        if rel.startswith("third_party/"):
            continue
        if rel.endswith(".rs") and rel != "build.rs":
            lines = path.read_text(encoding="utf-8", errors="replace").count("\n") + 1
            if lines > MAX_RS_LINES:
                problems.append(f"{rel}: {lines} lines > {MAX_RS_LINES}")
        if (
            rel.endswith(".md")
            and not rel.startswith("third_party/")
            and not rel.startswith("docs/fix-log/")
        ):
            lines = path.read_text(encoding="utf-8", errors="replace").count("\n") + 1
            if lines > MAX_MD_LINES:
                problems.append(f"{rel}: {lines} lines > {MAX_MD_LINES}")
        if rel == "FIX_LOG.md" and size > MAX_FIX_LOG_BYTES:
            problems.append(f"{rel}: {size} bytes > {MAX_FIX_LOG_BYTES} (index only)")
        if rel.startswith("docs/fix-log/") and size > MAX_ARCHIVE_BYTES:
            problems.append(f"{rel}: {size} bytes > {MAX_ARCHIVE_BYTES}")
    if problems:
        print("error: repository size guard failed:", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return 1
    print(f"size guard OK ({len(tracked())} tracked files)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
