"""Monthly revenue targets per store: a fact whose time is only as fine as a month."""

from __future__ import annotations

from datetime import date
from decimal import Decimal

from scripts.shop_data.constants import FIRST_DAY, LAST_DAY, STORES
from scripts.shop_data.models import Table

CENT = Decimal("0.01")
BASE_TARGETS: dict[str, Decimal] = {
    "flagship": Decimal("9000"),
    "standard": Decimal("6000"),
    "outlet": Decimal("4000"),
}
PEAK_MONTHS: frozenset[int] = frozenset({11, 12})


def store_target_table() -> Table:
    """Each store's monthly target from its first full month open, up 2% a month, higher at peak."""
    table = Table("raw_store_targets", ("store_id", "target_month", "revenue_target"))
    for store_id, _, store_format, opened_at in STORES:
        month = first_full_month(max(opened_at, FIRST_DAY))
        index = 0
        while month <= LAST_DAY:
            target = BASE_TARGETS[store_format] * (1 + Decimal("0.02") * index)
            if month.month in PEAK_MONTHS:
                target *= Decimal("1.4")
            table.rows.append((store_id, month, target.quantize(CENT)))
            month = next_month(month)
            index += 1
    return table


def first_full_month(day: date) -> date:
    """`day`'s month when it is the first of the month, otherwise the next."""
    return day if day.day == 1 else next_month(day.replace(day=1))


def next_month(month: date) -> date:
    """The first day of the month after `month`."""
    return date(month.year + month.month // 12, month.month % 12 + 1, 1)
