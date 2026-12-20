"""`generate_shop_data`: writes the shop project's raw tables as dbt seeds."""

from __future__ import annotations

import csv
import random
from datetime import date, datetime
from pathlib import Path

from scripts.shop_data._helpers.people import (
    customers,
    place_tables,
    plan_table,
    product_table,
    products,
)
from scripts.shop_data._helpers.sales import sales_tables
from scripts.shop_data._helpers.stock import inventory_table
from scripts.shop_data._helpers.targets import store_target_table
from scripts.shop_data.constants import SEED
from scripts.shop_data.models import Cell, Table


def shop_tables(seed: int = SEED) -> list[Table]:
    """Every raw table of the shop, the same for the same seed."""
    rng = random.Random(seed)
    catalogue = products(rng)
    people, customer_table, address_table = customers(rng)
    plans = plan_table(rng, people)
    return [
        *place_tables(),
        product_table(catalogue),
        customer_table,
        address_table,
        plans,
        *sales_tables(rng, catalogue, people, plans),
        inventory_table(rng, catalogue),
        store_target_table(),
    ]


def write_seeds(directory: Path, seed: int = SEED) -> list[Path]:
    """Writes each table to `directory/<table>.csv` and returns the paths."""
    directory.mkdir(parents=True, exist_ok=True)
    paths: list[Path] = []
    for table in shop_tables(seed):
        path = directory / f"{table.name}.csv"
        with path.open("w", newline="", encoding="utf-8") as handle:
            writer = csv.writer(handle, lineterminator="\n")
            writer.writerow(table.columns)
            writer.writerows([cell_text(cell) for cell in row] for row in table.rows)
        paths.append(path)
    return paths


def cell_text(cell: Cell) -> str:
    """A cell as CSV text: empty for null, ISO for dates and times, lower-case booleans."""
    if cell is None:
        return ""
    if isinstance(cell, bool):
        return "true" if cell else "false"
    if isinstance(cell, datetime):
        return cell.strftime("%Y-%m-%d %H:%M:%S")
    if isinstance(cell, date):
        return cell.isoformat()
    return str(cell)
