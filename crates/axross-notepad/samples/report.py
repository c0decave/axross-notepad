#!/usr/bin/env python3
"""Count the lines of every file below a folder, by extension."""
import sys
from collections import Counter
from pathlib import Path


def count_lines(path: Path) -> int:
    try:
        with path.open("rb") as f:
            return sum(1 for _ in f)
    except OSError as e:
        print(f"skipped {path}: {e}", file=sys.stderr)
        return 0


def main(root: str = ".") -> None:
    totals: Counter[str] = Counter()
    for p in Path(root).rglob("*"):
        if p.is_file() and ".git" not in p.parts:
            totals[p.suffix or "(none)"] += count_lines(p)
    width = max((len(k) for k in totals), default=0)
    for ext, n in totals.most_common(12):
        print(f"{ext:<{width}}  {n:>9,}")


if __name__ == "__main__":
    main(*sys.argv[1:2])
