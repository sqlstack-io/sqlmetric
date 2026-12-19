"""Regions, stores, products, customers, their plans and their addresses."""

from __future__ import annotations

import random
from datetime import datetime, time, timedelta
from decimal import Decimal

from scripts.shop_data.constants import (
    ACQUISITION_CHANNELS,
    CATEGORIES,
    CITIES,
    CUSTOMERS,
    FIRST_SIGNUP,
    LAST_DAY,
    PLAN_TIERS,
    REGIONS,
    SIGNUP_TIERS,
    STORES,
)
from scripts.shop_data.models import Cell, Customer, Product, Table

CENT = Decimal("0.01")


def place_tables() -> list[Table]:
    """The regions and stores, which never change."""
    regions = Table("raw_regions", ("region_id", "region_name", "country"), list(REGIONS))
    stores = Table(
        "raw_stores",
        ("store_id", "region_id", "store_format", "opened_at"),
        list(STORES),
    )
    return [regions, stores]


def products(rng: random.Random) -> list[Product]:
    """Six products per category, spread over its brands, a few launched during the period."""
    catalogue: list[Product] = []
    for category, brands in CATEGORIES:
        for index in range(6):
            cost = Decimal(rng.randint(400, 6000)) / 100
            launched = FIRST_SIGNUP + timedelta(days=rng.randint(0, 900))
            catalogue.append(
                Product(
                    product_id=len(catalogue) + 1,
                    category=category,
                    brand=brands[index % len(brands)],
                    unit_cost=cost.quantize(CENT),
                    price=(cost * Decimal("2.2")).quantize(CENT),
                    launched_at=launched,
                )
            )
    return catalogue


def product_table(catalogue: list[Product]) -> Table:
    """The products as a raw table."""
    rows: list[tuple[Cell, ...]] = [
        (p.product_id, p.category, p.brand, p.unit_cost, p.launched_at) for p in catalogue
    ]
    return Table(
        "raw_products", ("product_id", "category", "brand", "unit_cost", "launched_at"), rows
    )


def customers(rng: random.Random) -> tuple[list[Customer], Table, Table]:
    """The customers, the customer table and the address table."""
    countries = {region_id: country for region_id, _, country in REGIONS}
    span = (LAST_DAY - FIRST_SIGNUP).days - 60
    people: list[Customer] = []
    addresses = Table("raw_addresses", ("address_id", "city", "postcode_area", "country"))
    table = Table(
        "raw_customers",
        ("customer_id", "region_id", "signed_up_at", "acquisition_channel", "is_employee"),
    )
    for customer_id in range(1, CUSTOMERS + 1):
        region_id = rng.choice([1, 1, 2, 3, 3, 4, 4, 5, 6])
        country = countries[region_id]
        day = FIRST_SIGNUP + timedelta(days=rng.randint(0, span))
        signed_up = datetime.combine(day, time()) + timedelta(seconds=rng.randint(0, 86399))
        bill = address(addresses, rng, country)
        ship = address(addresses, rng, country) if rng.random() < 0.25 else bill
        employee = rng.random() < 0.03
        people.append(Customer(customer_id, region_id, country, signed_up, employee, bill, ship))
        channel = rng.choice(ACQUISITION_CHANNELS)
        table.rows.append((customer_id, region_id, signed_up, channel, employee))
    return people, table, addresses


def address(addresses: Table, rng: random.Random, country: str) -> int:
    """A new address in `country`, appended to `addresses`, by id."""
    city, area = rng.choice(CITIES[country])
    address_id = len(addresses.rows) + 1
    addresses.rows.append((address_id, city, f"{area}{rng.randint(1, 30)}", country))
    return address_id


def plan_table(rng: random.Random, people: list[Customer]) -> Table:
    """One to three plan versions per customer, from one day to the day it ends; the last has none.

    Plans change at midnight, so a version holds whole days and its bounds are dates.
    """
    table = Table("raw_customer_plans", ("customer_id", "plan_tier", "valid_from", "valid_to"))
    for person in people:
        start = person.signed_up_at.date()
        tier = rng.choice(SIGNUP_TIERS)
        while True:
            change = start + timedelta(days=rng.randint(40, 500))
            ends = change <= LAST_DAY and rng.random() < 0.55
            table.rows.append((person.customer_id, tier, start, change if ends else None))
            if not ends:
                break
            start = change
            tier = rng.choice([other for other in PLAN_TIERS if other != tier])
    return table
