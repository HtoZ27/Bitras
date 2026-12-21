#!/usr/bin/env python3
"""Count `.unwrap()` / `.expect(` in production Rust code (not tests).

The count is frozen in scripts/panic-budget.txt so new panics in production
code fail CI. Tests, examples, benches and fuzz targets are excluded, as are
`#[cfg(test)]` modules inside library files.

Usage:
    python3 scripts/check-panic-budget.py            # check against baseline
    python3 scripts/check-panic-budget.py --update   # rewrite baseline
    python3 scripts/check-panic-budget.py --list     # print per-file counts
"""

from __future__ import annotations

import argparse
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
BASELINE = ROOT / "scripts" / "panic-budget.txt"
PATTERN = re.compile(r"\.unwrap\(\)|\.expect\(")
SKIP_PARTS = ("/tests/", "/examples/", "/benches/", "/fuzz/", "/target/", "/third_party/")


def tracked_rust_files() -> list[str]:
    out = subprocess.check_output(["git", "ls-files", "-z", "*.rs"], cwd=ROOT)
    return sorted(p for p in out.decode().split("\0") if p)


def is_test_file(path: str) -> bool:
    name = pathlib.Path(path).name
    if any(part in f"/{path}" for part in SKIP_PARTS):
        return True
    if name == "tests.rs" or name.startswith("tests_") or name.endswith("_tests.rs"):
        return True
    if "tests" in pathlib.Path(path).parts:
        return True
    return False


def strip_cfg_test(text: str) -> str:
    """Remove `#[cfg(test)]` / `#[test]` items with brace tracking.

    This is a pragmatic line-based scanner: it strips line comments and
    string literals before counting braces, which is enough for the project's
    Rust layout. It never removes code after the test item's closing brace.
    """
    lines = text.splitlines(keepends=True)
    out: list[str] = []
    pending: str | None = None  # "cfg" or "test" attribute seen
    skip_depth: int | None = None
    skip_paren = 0
    for line in lines:
        stripped = line.strip()
        if skip_depth is None:
            if pending is None and (
                re.match(r"^#\[cfg\(test\)\]", stripped)
                or re.match(r"^#\[test\]", stripped)
            ):
                pending = "test"
                continue
            if pending is not None:
                # The attribute may be followed by more attributes/blank lines.
                if stripped.startswith("#["):
                    continue
                if stripped == "" or stripped.startswith("//"):
                    out.append(line)
                    continue
                if stripped.startswith("mod ") and stripped.endswith(";"):
                    pending = None
                    skip_paren = 0
                    continue
                skip_depth = 0
                skip_paren = 0
                # fall through to consume this line as part of the item
            else:
                out.append(line)
                continue
        # Inside a skipped item: update depth on this line.
        depth = skip_depth or 0
        paren = skip_paren
        in_str = False
        in_char = False
        escaped = False
        i = 0
        while i < len(line):
            ch = line[i]
            if escaped:
                escaped = False
                i += 1
                continue
            if ch == "\\" and (in_str or in_char):
                escaped = True
                i += 1
                continue
            if in_str:
                if ch == '"':
                    in_str = False
                i += 1
                continue
            if in_char:
                if ch == "'":
                    in_char = False
                i += 1
                continue
            if ch == '"':
                in_str = True
            elif ch == "'":
                # Lifetimes are common; only treat as char literal if closing
                # quote is nearby (e.g. 'x' or '\n').
                if i + 2 < len(line) and line[i + 2] == "'":
                    in_char = True
                elif i + 3 < len(line) and line[i + 1] == "\\" and line[i + 3] == "'":
                    in_char = True
            elif ch == "(":
                paren += 1
            elif ch == ")":
                paren = max(0, paren - 1)
            elif ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
            elif ch == "/" and i + 1 < len(line) and line[i + 1] == "/":
                break
            i += 1
        if depth <= 0 and paren <= 0:
            # Item finished (either a one-line item or the closing brace).
            pending = None
            skip_depth = None
            skip_paren = 0
        else:
            skip_depth = depth
            skip_paren = paren
    return "".join(out)


def strip_comments(text: str) -> str:
    """Drop `//` comments (including doc comments) outside string literals."""
    out: list[str] = []
    for line in text.splitlines():
        in_str = False
        in_char = False
        escaped = False
        cut = len(line)
        i = 0
        while i < len(line):
            ch = line[i]
            if escaped:
                escaped = False
                i += 1
                continue
            if ch == "\\" and (in_str or in_char):
                escaped = True
                i += 1
                continue
            if in_str:
                if ch == '"':
                    in_str = False
                i += 1
                continue
            if in_char:
                if ch == "'":
                    in_char = False
                i += 1
                continue
            if ch == '"':
                in_str = True
            elif ch == "'":
                if i + 2 < len(line) and line[i + 2] == "'":
                    in_char = True
                elif i + 3 < len(line) and line[i + 1] == "\\" and line[i + 3] == "'":
                    in_char = True
            elif ch == "/" and i + 1 < len(line) and line[i + 1] == "/":
                cut = i
                break
            i += 1
        out.append(line[:cut])
    return "\n".join(out)


def counts() -> dict[str, int]:
    result: dict[str, int] = {}
    for path in tracked_rust_files():
        if is_test_file(path):
            continue
        text = (ROOT / path).read_text(encoding="utf-8", errors="replace")
        prod = strip_comments(strip_cfg_test(text))
        n = len(PATTERN.findall(prod))
        if n:
            result[path] = n
    return result


def read_baseline() -> dict[str, int]:
    baseline: dict[str, int] = {}
    if not BASELINE.exists():
        return baseline
    for line in BASELINE.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        count, path = line.split(None, 1)
        baseline[path.strip()] = int(count)
    return baseline


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--update", action="store_true", help="rewrite baseline")
    parser.add_argument("--list", action="store_true", help="print per-file counts")
    args = parser.parse_args()

    actual = counts()
    total = sum(actual.values())
    if args.list:
        for path, n in sorted(actual.items(), key=lambda kv: (-kv[1], kv[0])):
            print(f"{n:3d} {path}")
        print(f"total {total}")
        return 0

    if args.update:
        lines = [
            "# Production panic budget (`.unwrap()` + `.expect(`), generated by",
            "# scripts/check-panic-budget.py --update. Lower is better; do not raise",
            "# a count without a reviewed reason.",
        ]
        for path, n in sorted(actual.items()):
            lines.append(f"{n} {path}")
        BASELINE.write_text("\n".join(lines) + "\n", encoding="utf-8")
        print(f"updated {BASELINE.relative_to(ROOT)} (total {total})")
        return 0

    baseline = read_baseline()
    problems: list[str] = []
    for path, n in sorted(actual.items()):
        allowed = baseline.get(path, 0)
        if n > allowed:
            problems.append(f"{path}: {n} (budget {allowed})")
    if problems:
        print("error: production panic budget exceeded:", file=sys.stderr)
        for p in problems:
            print(f"  {p}", file=sys.stderr)
        print("Replace the panic with an error/fallback, or justify and update", file=sys.stderr)
        print("scripts/panic-budget.txt with: python3 scripts/check-panic-budget.py --update", file=sys.stderr)
        return 1
    print(f"panic budget OK ({total} production unwrap/expect occurrences)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
