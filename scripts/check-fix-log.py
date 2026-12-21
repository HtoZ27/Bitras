#!/usr/bin/env python3
"""Check (or regenerate) the FIX_LOG.md index against docs/fix-log/*.md.

The full fix entries live in monthly/period archives under docs/fix-log/.
FIX_LOG.md is a compact index. `--fix` rewrites the generated part of the
index; the default mode is a read-only check used by CI.
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ARCHIVE_DIR = ROOT / "docs" / "fix-log"
INDEX = ROOT / "FIX_LOG.md"

INTRO = """# Fix Log -- BITRAS Render

كل إصلاح مرقم مع Severity وسبب وحل.

> **Archive split (2026-12-20):** the full entries live in
> [`docs/fix-log/`](docs/fix-log/); this file is the compact index. Add new
> entries to the archive for the current period, then run
> `python3 scripts/check-fix-log.py --fix` to refresh the index.
> Historical entries are never rewritten.

"""

ARCHIVE_LABELS = {
    "2026-06.md": "June 2026",
    "2026-12-early.md": "December 2026 -- early (7-9 Dec)",
    "2026-12-mid.md": "December 2026 -- mid (10-15 Dec)",
    "2026-12-late.md": "December 2026 -- late (16-17 Dec)",
}

HEADING_RE = re.compile(r"^## (.+?)\s*$")
ROW_RE = re.compile(r"^\| (.+?) \| \[[^\]]+\]\(docs/fix-log/([^)]+)\) \|$")


ARCHIVE_ORDER = [
    "2026-06.md",
    "2026-12-early.md",
    "2026-12-mid.md",
    "2026-12-late.md",
]


def archives() -> list[pathlib.Path]:
    def key(path: pathlib.Path) -> tuple[int, int | str]:
        if path.name in ARCHIVE_ORDER:
            return (0, ARCHIVE_ORDER.index(path.name))
        return (1, path.name)

    return sorted(ARCHIVE_DIR.glob("*.md"), key=key)


def collect() -> dict[str, list[tuple[str, str]]]:
    """Return {archive filename: [(heading, title), ...]}."""
    result: dict[str, list[tuple[str, str]]] = {}
    for path in archives():
        entries: list[tuple[str, str]] = []
        for line in path.read_text(encoding="utf-8").splitlines():
            match = HEADING_RE.match(line)
            if match:
                title = match.group(1).strip()
                entries.append((title, title))
        if not entries:
            raise SystemExit(f"error: {path} has no '## ' entries")
        result[path.name] = entries
    return result


def render(data: dict[str, list[tuple[str, str]]]) -> str:
    lines = [INTRO, "## Archives", "", "| Period | Entries | File |", "|---|---:|---|"]
    for name, entries in data.items():
        label = ARCHIVE_LABELS.get(name, name[:-3])
        lines.append(
            f"| {label} | {len(entries)} | [`docs/fix-log/{name}`](docs/fix-log/{name}) |"
        )
    lines += ["", "## Index", "", "| Entry | Archive |", "|---|---|"]
    for name, entries in data.items():
        for title, _ in entries:
            lines.append(
                f"| {title} | [`{name[:-3]}`](docs/fix-log/{name}) |"
            )
    lines.append("")
    return "\n".join(lines)


def parse_index(text: str) -> list[tuple[str, str]]:
    rows: list[tuple[str, str]] = []
    for line in text.splitlines():
        match = ROW_RE.match(line)
        if match:
            rows.append((match.group(1).strip(), match.group(2).strip()))
    return rows


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fix", action="store_true", help="regenerate FIX_LOG.md")
    args = parser.parse_args()

    data = collect()
    expected = render(data)
    if args.fix:
        INDEX.write_text(expected, encoding="utf-8")
        print(f"updated {INDEX.relative_to(ROOT)} ({sum(map(len, data.values()))} entries)")
        return 0

    actual = INDEX.read_text(encoding="utf-8")
    if actual != expected:
        actual_rows = parse_index(actual)
        expected_rows = [
            (title, name) for name, entries in data.items() for title, _ in entries
        ]
        missing = sorted(set(expected_rows) - set(actual_rows))
        extra = sorted(set(actual_rows) - set(expected_rows))
        print("error: FIX_LOG.md index is out of date with docs/fix-log/", file=sys.stderr)
        for title, name in missing[:20]:
            print(f"  missing: {name}: {title}", file=sys.stderr)
        for title, name in extra[:20]:
            print(f"  extra:   {name}: {title}", file=sys.stderr)
        print("run: python3 scripts/check-fix-log.py --fix", file=sys.stderr)
        return 1

    print(f"fix-log index OK ({sum(map(len, data.values()))} entries, {len(data)} archives)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
