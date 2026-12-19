"""Shop data models."""

from __future__ import annotations

from dataclasses import dataclass, field
from datetime import date, datetime
from decimal import Decimal

Cell = int | str | bool | Decimal | date | datetime | None


@dataclass
class Table:
    """One raw table: its name, its columns and its rows in insertion order."""

    name: str
    columns: tuple[str, ...]
    rows: list[tuple[Cell, ...]] = field(default_factory=list)


@dataclass(frozen=True)
class Product:
    """A product as the generator prices it."""

    product_id: int
    category: str
    brand: str
    unit_cost: Decimal
    price: Decimal
    launched_at: date


@dataclass(frozen=True)
class Customer:
    """A customer with the addresses orders ship and bill to."""

    customer_id: int
    region_id: int
    country: str
    signed_up_at: datetime
    is_employee: bool
    bill_address_id: int
    ship_address_id: int


@dataclass
class Shop:
    """Every raw table, with the entities later tables draw from."""

    tables: dict[str, Table]
    products: list[Product]
    customers: list[Customer]
