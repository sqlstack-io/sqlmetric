"""The shop's fixed shape: its regions, stores, catalogue and the period it trades in."""

from __future__ import annotations

from datetime import date

SEED: int = 20261219
"""The random seed; changing it changes every generated row and every recorded result."""

FIRST_DAY: date = date(2024, 1, 1)
LAST_DAY: date = date(2025, 12, 31)
FIRST_SIGNUP: date = date(2023, 1, 1)
INVENTORY_FIRST_DAY: date = date(2025, 1, 1)

CUSTOMERS: int = 420
ANONYMOUS_SESSIONS: int = 900

REGIONS: tuple[tuple[int, str, str], ...] = (
    (1, "North", "UK"),
    (2, "South", "UK"),
    (3, "Benelux", "NL"),
    (4, "DACH", "DE"),
    (5, "Nordics", "SE"),
    (6, "Iberia", "ES"),
)

STORES: tuple[tuple[int, int, str, date], ...] = (
    (1, 1, "flagship", date(2019, 3, 1)),
    (2, 1, "outlet", date(2021, 9, 15)),
    (3, 2, "standard", date(2020, 5, 1)),
    (4, 3, "flagship", date(2018, 11, 1)),
    (5, 4, "standard", date(2022, 2, 1)),
    (6, 4, "outlet", date(2024, 6, 15)),
    (7, 5, "standard", date(2025, 3, 12)),
)

CATEGORIES: tuple[tuple[str, tuple[str, ...]], ...] = (
    ("apparel", ("Northwind", "Fable", "Kestrel")),
    ("footwear", ("Kestrel", "Stride")),
    ("accessories", ("Fable", "Loop")),
    ("home", ("Hearth", "Loop")),
)

CITIES: dict[str, tuple[tuple[str, str], ...]] = {
    "UK": (("Leeds", "LS"), ("Bristol", "BS"), ("London", "SW")),
    "NL": (("Utrecht", "35"), ("Rotterdam", "30")),
    "DE": (("Berlin", "10"), ("Munich", "80")),
    "SE": (("Malmo", "21"), ("Uppsala", "75")),
    "ES": (("Valencia", "46"), ("Seville", "41")),
}

ACQUISITION_CHANNELS: tuple[str, ...] = ("organic", "paid_search", "social", "referral")
PLAN_TIERS: tuple[str, ...] = ("free", "plus", "pro")
SIGNUP_TIERS: tuple[str, ...] = ("free", "free", "free", "plus", "pro")
"""The plan a customer signs up on: mostly free, so the signup plan and the current one differ."""
DEVICES: tuple[str, ...] = ("mobile", "desktop", "tablet")
LANDING_PAGES: tuple[str, ...] = ("/", "/sale", "/new", "/footwear", "/home")
REFUND_REASONS: tuple[str, ...] = ("damaged", "wrong_size", "changed_mind", "late")
