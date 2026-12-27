"""`warehouse_sql`: the DuckDB statements building the shop warehouse the native shop project
reads, as the CLI tests' `native_shop_warehouse` builds it."""

from __future__ import annotations

import re
from pathlib import Path

# A seed in dbt_project.yml and its column types, such as
# `raw_regions:\n      +column_types: {region_id: bigint, region_name: varchar}`.
SEED = re.compile(r"^    (\w+):\n      \+column_types: \{(.*)\}$", re.MULTILINE)
# One column of a seed's flow mapping, its type quoted when it holds a comma.
COLUMN = re.compile(r'(\w+): ("[^"]*"|[^,]+)')


def warehouse_sql(metricflow_root: Path) -> str:
    """Each seed of the dbt project at `metricflow_root` in `main_raw` with its column types, each
    mart model in `main_marts` and again as a view in `marts`, and the time spine as
    `marts.dim_dates`."""
    seeds = SEED.findall((metricflow_root / "dbt_project.yml").read_text(encoding="utf-8"))
    if not seeds:
        raise ValueError(f"no seed column types in {metricflow_root / 'dbt_project.yml'}")
    models = sorted((metricflow_root / "models/marts").glob("*.sql"))
    statements = ["CREATE SCHEMA main_raw", "CREATE SCHEMA main_marts"]
    for seed, columns in seeds:
        types = ", ".join(
            f"'{name}': '{kind.strip().strip(chr(34))}'" for name, kind in COLUMN.findall(columns)
        )
        path = (metricflow_root / "seeds" / f"{seed}.csv").resolve()
        statements.append(
            f"CREATE TABLE main_raw.{seed} AS SELECT * FROM read_csv('{path}', header = true, "
            f"columns = {{{types}}})"
        )
    for model in models:
        sql = (
            model.read_text(encoding="utf-8").replace("{{ ref('", "main_raw.").replace("') }}", "")
        )
        statements.append(f"CREATE TABLE main_marts.{model.stem} AS {sql}")
    statements.append("CREATE SCHEMA marts")
    statements += [
        f"CREATE VIEW marts.{model.stem} AS SELECT * FROM main_marts.{model.stem}"
        for model in models
    ]
    statements.append(
        "CREATE VIEW marts.dim_dates AS SELECT date_day FROM main_marts.metricflow_time_spine"
    )
    return ";\n".join(statements) + ";\n"
