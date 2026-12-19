"""Daily stock positions of products from every category in every store."""

from __future__ import annotations

import random
from datetime import date, timedelta

from scripts.shop_data.constants import INVENTORY_FIRST_DAY, LAST_DAY, STORES
from scripts.shop_data.models import Product, Table

STOCKED_EVERY: int = 4
"""Every fourth product is stocked, which spans all four categories."""

DISCONTINUED: tuple[int, int, date] = (1, 2, date(2025, 8, 17))
"""A product, a store and the last day it was stocked there: a series that ends mid-month."""


def inventory_table(rng: random.Random, catalogue: list[Product]) -> Table:
    """End-of-day units on hand from each store's opening; sales draw down, restocks top up."""
    table = Table("raw_inventory", ("product_id", "store_id", "snapshot_date", "units_on_hand"))
    dropped_product, dropped_store, dropped_last = DISCONTINUED
    for product in catalogue[::STOCKED_EVERY]:
        for store_id, _, _, opened in STORES:
            units = rng.randint(20, 80)
            first = max(opened, INVENTORY_FIRST_DAY)
            dropped = (product.product_id, store_id) == (dropped_product, dropped_store)
            last = dropped_last if dropped else LAST_DAY
            for offset in range((last - first).days + 1):
                units = max(0, units - rng.choice([0, 0, 1, 1, 2, 3]))
                if units < 5:
                    units += rng.randint(30, 60)
                table.rows.append(
                    (product.product_id, store_id, first + timedelta(days=offset), units)
                )
    return table
