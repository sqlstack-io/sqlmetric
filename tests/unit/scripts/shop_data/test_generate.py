"""The shop data: the committed seeds are the generator's output, and they hold what the tests rely on."""

from __future__ import annotations

import csv
from pathlib import Path

from scripts.shop_data.main.generate import write_seeds

SEEDS = Path(__file__).resolve().parents[4] / "tests/projects/shop_metricflow/seeds"


def read(path: Path) -> list[dict[str, str]]:
    with path.open(encoding="utf-8", newline="") as handle:
        return list(csv.DictReader(handle))


def test_given_the_seed_when_generating_then_the_committed_seeds_are_written_byte_for_byte(
    tmp_path: Path,
) -> None:
    written = {path.name: path.read_bytes() for path in write_seeds(tmp_path)}
    committed = {path.name: path.read_bytes() for path in SEEDS.glob("*.csv")}

    assert sorted(written) == sorted(committed)
    assert [name for name in written if written[name] != committed[name]] == []


def test_given_the_seeds_when_joining_orders_to_plans_then_each_order_has_exactly_one_plan() -> (
    None
):
    plans = read(SEEDS / "raw_customer_plans.csv")
    orders = read(SEEDS / "raw_orders.csv")

    matches = {
        order["order_id"]: sum(
            plan["customer_id"] == order["customer_id"]
            and plan["valid_from"] <= order["ordered_at"][:10]
            and (plan["valid_to"] == "" or order["ordered_at"][:10] < plan["valid_to"])
            for plan in plans
        )
        for order in orders
    }
    assert [order_id for order_id, count in matches.items() if count != 1] == []


def test_given_the_seeds_when_reading_boundaries_then_every_edge_the_parity_queries_need_is_present() -> (
    None
):
    orders = read(SEEDS / "raw_orders.csv")
    refunds = read(SEEDS / "raw_refunds.csv")
    plans = read(SEEDS / "raw_customer_plans.csv")
    sessions = read(SEEDS / "raw_sessions.csv")
    ordered_at = {order["order_id"]: order["ordered_at"] for order in orders}
    change_days = {(plan["customer_id"], plan["valid_to"]) for plan in plans if plan["valid_to"]}
    category = {p["product_id"]: p["category"] for p in read(SEEDS / "raw_products.csv")}
    series: dict[tuple[str, str], list[str]] = {}
    for row in read(SEEDS / "raw_inventory.csv"):
        series.setdefault((row["product_id"], row["store_id"]), []).append(row["snapshot_date"])

    edges = {
        "a leap-day order": any(o["ordered_at"].startswith("2024-02-29") for o in orders),
        "an order at the first second of 2025": any(
            o["ordered_at"] == "2025-01-01 00:00:00" for o in orders
        ),
        "a cancelled order": any(o["status"] == "cancelled" for o in orders),
        "a web order without a store": any(o["store_id"] == "" for o in orders),
        "a refund in a later month than its order": any(
            r["refunded_at"][:7] > ordered_at[r["order_id"]][:7] for r in refunds
        ),
        "orders at the first second of a customer's new plan": sum(
            (o["customer_id"], o["ordered_at"][:10]) in change_days
            and o["ordered_at"].endswith(" 00:00:00")
            for o in orders
        )
        >= 6,
        "stock in every category": len({category[p] for p, _ in series})
        == len(set(category.values())),
        "a stock series ending mid-month": any(
            days[-1] < "2025-12-31" and days[-1][8:] < "28" for days in series.values()
        ),
        "a stock series starting mid-month": any(days[0][8:] != "01" for days in series.values()),
        "an anonymous session": any(s["customer_id"] == "" for s in sessions),
    }
    assert [edge for edge, present in edges.items() if not present] == []
    assert all(r["refunded_at"] > ordered_at[r["order_id"]] for r in refunds)
