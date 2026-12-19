"""Orders with their lines and refunds, and the web sessions around them."""

from __future__ import annotations

import random
from datetime import date, datetime, time, timedelta
from decimal import Decimal

from scripts.shop_data.constants import (
    ANONYMOUS_SESSIONS,
    DEVICES,
    FIRST_DAY,
    LANDING_PAGES,
    LAST_DAY,
    REFUND_REASONS,
    STORES,
)
from scripts.shop_data.models import Customer, Product, Table

CENT = Decimal("0.01")
SHIPPING = Decimal("4.95")
FREE_SHIPPING_FROM = Decimal("50")
BOUNDARY_ORDERS: tuple[datetime, ...] = (
    datetime(2024, 2, 29, 12, 0),
    datetime(2024, 12, 31, 23, 59, 59),
    datetime(2025, 1, 1, 0, 0),
)
"""Order times every boundary test needs: a leap day, the last second of a year, and the first."""

PLAN_CHANGE_ORDERS: int = 6
"""How many plan changes get an order just before the change and one at its first second."""


def sales_tables(
    rng: random.Random, catalogue: list[Product], people: list[Customer], plans: Table
) -> list[Table]:
    """The orders, order lines, refunds and sessions."""
    orders = Table(
        "raw_orders",
        (
            "order_id",
            "customer_id",
            "store_id",
            "ship_address_id",
            "bill_address_id",
            "ordered_at",
            "channel",
            "status",
            "net_amount",
            "discount_amount",
            "shipping_amount",
        ),
    )
    lines = Table(
        "raw_order_items",
        (
            "order_id",
            "line_number",
            "product_id",
            "ordered_at",
            "quantity",
            "unit_price",
            "line_amount",
        ),
    )
    refunds = Table(
        "raw_refunds", ("refund_id", "order_id", "refunded_at", "reason", "refund_amount")
    )
    sessions = Table(
        "raw_sessions", ("session_id", "customer_id", "started_at", "device", "landing_page")
    )
    times: list[tuple[datetime, Customer]] = order_times(rng, people) + plan_change_orders(
        people, plans
    )
    for ordered_at, person in sorted(times, key=lambda pair: (pair[0], pair[1].customer_id)):
        order_id = len(orders.rows) + 1
        store = store_for(rng, person, ordered_at.date())
        subtotal = add_lines(rng, lines, (order_id, ordered_at), catalogue)
        discount = (subtotal * Decimal(rng.choice([0, 0, 0, 5, 10, 20])) / 100).quantize(CENT)
        net = subtotal - discount
        shipping = SHIPPING if store is None and net < FREE_SHIPPING_FROM else Decimal("0.00")
        status = rng.choices(["completed", "cancelled", "returned"], weights=[89, 6, 5])[0]
        channel = "web" if store is None else "store"
        orders.rows.append(
            (
                order_id,
                person.customer_id,
                store,
                person.ship_address_id,
                person.bill_address_id,
                ordered_at,
                channel,
                status,
                net,
                discount,
                shipping,
            )
        )
        add_refund(rng, refunds, (order_id, ordered_at, status, net))
        if channel == "web":
            add_session(
                sessions,
                rng,
                person.customer_id,
                max(
                    ordered_at - timedelta(minutes=rng.randint(2, 90)),
                    datetime.combine(FIRST_DAY, time()),
                    person.signed_up_at,
                ),
            )
    add_browsing(rng, sessions, people)
    return [orders, lines, refunds, sessions]


def order_times(rng: random.Random, people: list[Customer]) -> list[tuple[datetime, Customer]]:
    """When each customer orders: busier in November and December, never before signing up."""
    times: list[tuple[datetime, Customer]] = []
    for person in people:
        first = max(person.signed_up_at, datetime.combine(FIRST_DAY, time()))
        last = datetime.combine(LAST_DAY, time(23, 59, 59))
        if first >= last:
            continue
        count = rng.choice([0, 1, 1, 2, 3, 3, 4, 5, 6, 8, 11])
        while count > 0:
            moment = first + timedelta(seconds=rng.randint(0, int((last - first).total_seconds())))
            if moment.month >= 11 or rng.random() < 0.75:
                times.append((moment, person))
                count -= 1
    for index, moment in enumerate(BOUNDARY_ORDERS):
        times.append((moment, people[index]))
    return times


def plan_change_orders(people: list[Customer], plans: Table) -> list[tuple[datetime, Customer]]:
    """Orders around a plan change: the old plan's last second and the new plan's first."""
    by_id = {person.customer_id: person for person in people}
    changes = [
        (datetime.combine(row[3], time()), by_id[row[0]])
        for row in plans.rows
        if isinstance(row[0], int) and isinstance(row[3], date) and FIRST_DAY < row[3] <= LAST_DAY
    ][:PLAN_CHANGE_ORDERS]
    before = [(moment - timedelta(seconds=1), person) for moment, person in changes]
    return before + changes


def store_for(rng: random.Random, person: Customer, day: date) -> int | None:
    """An open store in the customer's region for a third of orders, otherwise none: a web order."""
    open_stores = [
        s for s, region, _, opened in STORES if region == person.region_id and opened <= day
    ]
    if not open_stores or rng.random() < 0.65:
        return None
    return rng.choice(open_stores)


def add_lines(
    rng: random.Random, lines: Table, order: tuple[int, datetime], catalogue: list[Product]
) -> Decimal:
    """One to four lines of products launched by the order's day, and their total."""
    order_id, ordered_at = order
    launched = [p for p in catalogue if p.launched_at <= ordered_at.date()]
    total = Decimal("0.00")
    for line_number in range(1, rng.choice([1, 1, 2, 2, 3, 4]) + 1):
        product = rng.choice(launched)
        quantity = rng.choice([1, 1, 1, 2, 3])
        amount = (product.price * quantity).quantize(CENT)
        lines.rows.append(
            (order_id, line_number, product.product_id, ordered_at, quantity, product.price, amount)
        )
        total += amount
    return total


def add_refund(
    rng: random.Random, refunds: Table, order: tuple[int, datetime, str, Decimal]
) -> None:
    """A full refund of a returned order, or now and then a partial one of a completed order."""
    order_id, ordered_at, status, net = order
    partial = status == "completed" and rng.random() < 0.03
    if status != "returned" and not partial:
        return
    amount = (net * Decimal(rng.choice([25, 50]) if partial else 100) / 100).quantize(CENT)
    refunded_at = ordered_at + timedelta(days=rng.randint(2, 40), seconds=rng.randint(0, 86399))
    reason = "damaged" if partial else rng.choice(REFUND_REASONS)
    refunds.rows.append((len(refunds.rows) + 1, order_id, refunded_at, reason, amount))


def add_browsing(rng: random.Random, sessions: Table, people: list[Customer]) -> None:
    """Sessions that end in no order: some by signed-in customers, the rest anonymous."""
    span = int(
        (
            datetime.combine(LAST_DAY, time(23, 59, 59)) - datetime.combine(FIRST_DAY, time())
        ).total_seconds()
    )
    start = datetime.combine(FIRST_DAY, time())
    for _ in range(ANONYMOUS_SESSIONS * 2):
        person = rng.choice(people) if rng.random() < 0.5 else None
        moment = start + timedelta(seconds=rng.randint(0, span))
        if person is not None and moment < person.signed_up_at:
            person = None
        add_session(sessions, rng, person.customer_id if person else None, moment)


def add_session(
    sessions: Table, rng: random.Random, customer_id: int | None, started_at: datetime
) -> None:
    """One session, appended to `sessions`."""
    device = rng.choice(DEVICES)
    page = rng.choice(LANDING_PAGES)
    sessions.rows.append((len(sessions.rows) + 1, customer_id, started_at, device, page))
