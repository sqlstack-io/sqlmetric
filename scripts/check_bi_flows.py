"""Runs Metabase's and Superset's default flows on sqlmetric dev and checks the statements they
sent against tests/replay/bi_flows.toml. The BI flows workflow runs each step in turn:

    git diff --name-only BASE HEAD | python3 -m scripts.check_bi_flows due
    python3 -m scripts.check_bi_flows warehouse-sql | duckdb shop.duckdb
    python3 -m scripts.check_bi_flows metabase --url http://127.0.0.1:3000
    python3 -m scripts.check_bi_flows superset --url http://127.0.0.1:8088
    python3 -m scripts.check_bi_flows compare --log flows.jsonl
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from scripts.bi_flows.main.compare import compare_flows
from scripts.bi_flows.main.due import flows_due
from scripts.bi_flows.main.metabase import metabase_flows
from scripts.bi_flows.main.superset import superset_flows
from scripts.bi_flows.main.warehouse import warehouse_sql

ROOT = Path(__file__).resolve().parent.parent


def main(argv: list[str] | None = None) -> int:
    """Run the step the first argument names."""
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    steps = parser.add_subparsers(dest="step", required=True)
    steps.add_parser(
        "due", help="print true when the changed paths read from stdin make the flows due"
    )
    steps.add_parser(
        "warehouse-sql", help="print the DuckDB statements building the shop warehouse"
    )
    for tool in ("metabase", "superset"):
        flows = steps.add_parser(tool, help=f"set {tool} up on dev and run its flows")
        flows.add_argument("--url", required=True, help=f"{tool}'s address")
        flows.add_argument(
            "--dev-host", default="127.0.0.1", help="dev's address, as the tool reaches it"
        )
        flows.add_argument("--dev-port", type=int, default=5544)
    compare = steps.add_parser("compare", help="compare a run's statements with the corpus")
    compare.add_argument("--log", type=Path, required=True, help="the file dev --log-queries wrote")
    compare.add_argument("--corpus", type=Path, default=ROOT / "tests/replay/bi_flows.toml")
    compare.add_argument("--dev-host", default="127.0.0.1")
    compare.add_argument("--dev-port", type=int, default=5544)
    arguments = parser.parse_args(argv)
    if arguments.step == "due":
        print(str(flows_due(sys.stdin.read().splitlines())).lower())
        return 0
    if arguments.step == "warehouse-sql":
        sys.stdout.write(warehouse_sql(ROOT / "tests/projects/shop_metricflow"))
        return 0
    if arguments.step == "compare":
        return compare_flows(
            arguments.log, arguments.corpus, arguments.dev_host, arguments.dev_port
        )
    run = metabase_flows if arguments.step == "metabase" else superset_flows
    problems = run(arguments.url, arguments.dev_host, arguments.dev_port)
    for problem in problems:
        print(f"FAIL: {problem}")
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
