"""Records MetricFlow's answers to the parity queries on the shop project."""

from __future__ import annotations

import argparse
from pathlib import Path

from scripts.metricflow_oracle.main.record import record_results

ROOT = Path(__file__).resolve().parent.parent


def main(argv: list[str] | None = None) -> int:
    """Record the answers, or with --check fail when a recorded answer differs from MetricFlow's."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True, help="the directory holding dbt and mf")
    parser.add_argument("--queries", type=Path, default=ROOT / "tests/parity/queries.toml")
    parser.add_argument("--results", type=Path, default=ROOT / "tests/parity/metricflow")
    parser.add_argument("--project", type=Path, default=ROOT / "tests/projects/shop_metricflow")
    parser.add_argument("--check", action="store_true", help="compare instead of writing")
    arguments = parser.parse_args(argv)
    problems = record_results(
        arguments.queries,
        arguments.results,
        arguments.project,
        arguments.bin.resolve(),
        arguments.check,
    )
    for problem in problems:
        print(f"differs from MetricFlow: {problem}")
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
