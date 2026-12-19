"""Writes the shop test project's raw tables as dbt seeds."""

from __future__ import annotations

import argparse
from pathlib import Path

from scripts.shop_data.main.generate import write_seeds

SEEDS = Path(__file__).resolve().parent.parent / "tests" / "projects" / "shop_metricflow" / "seeds"


def main(argv: list[str] | None = None) -> int:
    """Regenerate the seeds; the same seed always writes the same files."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=SEEDS, help="the seeds directory")
    arguments = parser.parse_args(argv)
    for path in write_seeds(arguments.out):
        print(path.relative_to(Path.cwd()) if path.is_relative_to(Path.cwd()) else path)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
