# Needs the tagged release v0.45.1, the last whose sqlmetric dev answers the Postgres wire protocol.
"""Records the BI query-replay corpora: PostgreSQL's answers to the differential corpus and, with a
Cube checkout, the queries of Cube's cubesql tests."""

from __future__ import annotations

import argparse
from pathlib import Path

from scripts.bi_replay.main.record import record_corpus
from scripts.bi_replay.main.record_differential import record_differential

ROOT = Path(__file__).resolve().parent.parent


def main(argv: list[str] | None = None) -> int:
    """Record the corpora, or with --check fail when they differ from what would be recorded."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--postgres", required=True, help="a libpq connection string")
    parser.add_argument("--cube", type=Path, help="a checkout of cube-js/cube")
    parser.add_argument("--corpus", type=Path, default=ROOT / "tests/replay/cubesql.toml")
    parser.add_argument("--differential", type=Path, default=ROOT / "tests/replay/postgres.toml")
    parser.add_argument("--check", action="store_true", help="compare instead of writing")
    arguments = parser.parse_args(argv)
    problems = record_differential(arguments.postgres, arguments.differential, arguments.check)
    if arguments.cube is not None:
        problems += record_corpus(
            arguments.cube, arguments.postgres, arguments.corpus, arguments.check
        )
    for problem in problems:
        print(f"differs from the recorded corpus: {problem}")
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
