"""Records the BI query-replay corpus from Cube's cubesql tests and a PostgreSQL server."""

from __future__ import annotations

import argparse
from pathlib import Path

from scripts.bi_replay.main.record import record_corpus

ROOT = Path(__file__).resolve().parent.parent


def main(argv: list[str] | None = None) -> int:
    """Record the corpus, or with --check fail when it differs from what would be recorded."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cube", type=Path, required=True, help="a checkout of cube-js/cube")
    parser.add_argument("--postgres", required=True, help="a libpq connection string")
    parser.add_argument("--corpus", type=Path, default=ROOT / "tests/replay/cubesql.toml")
    parser.add_argument("--check", action="store_true", help="compare instead of writing")
    arguments = parser.parse_args(argv)
    problems = record_corpus(arguments.cube, arguments.postgres, arguments.corpus, arguments.check)
    for problem in problems:
        print(f"differs from the recorded corpus: {problem}")
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
