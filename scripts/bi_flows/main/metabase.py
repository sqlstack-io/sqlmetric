"""`metabase_flows`: sets Metabase up on dev through its API and runs its default flows."""

from __future__ import annotations

import time
from typing import Any

from scripts.bi_flows._helpers.http import Api
from scripts.bi_flows.constants import (
    ADMIN_EMAIL,
    ADMIN_PASSWORD,
    CHANNEL,
    CHANNELS,
    COUNT_BY_CHANNEL,
    DATABASE,
    DEV_USER,
    ROW_COUNT,
    VIEW,
    VIEW_FIELDS,
)


def metabase_flows(url: str, dev_host: str, dev_port: int) -> list[str]:
    """Set up the Metabase at `url` with dev as a PostgreSQL database, then ask Count of rows, a
    count by channel, the table's rows and the channel's filter values; the answers that differ
    from dev's."""
    api = Api(url)
    api.wait_for("/api/health", 900)
    token = api.expect("GET", "/api/session/properties")["setup-token"]
    user = {
        "email": ADMIN_EMAIL,
        "password": ADMIN_PASSWORD,
        "first_name": "Flows",
        "last_name": "Check",
    }
    prefs = {"site_name": "flows", "allow_tracking": False}
    api.expect("POST", "/api/setup", {"token": token, "user": user, "prefs": prefs})
    session = api.expect(
        "POST", "/api/session", {"username": ADMIN_EMAIL, "password": ADMIN_PASSWORD}
    )
    api.headers["X-Metabase-Session"] = session["id"]
    details = {
        "host": dev_host,
        "port": dev_port,
        "dbname": DATABASE,
        "user": DEV_USER,
        "ssl": False,
    }
    database = api.expect(
        "POST",
        "/api/database",
        {"engine": "postgres", "name": DATABASE, "details": details, "is_full_sync": True},
    )["id"]
    table = synced_table(api, database)
    fields = {field["name"]: field["id"] for field in table["fields"]}
    print(f"Metabase synced {VIEW} as table {table['id']} with {len(fields)} fields")

    problems = field_problems(table["fields"])

    def ask(label: str, query: dict[str, Any]) -> Any:
        body = {
            "database": database,
            "type": "query",
            "query": {"source-table": table["id"], **query},
        }
        status, answer = api.call("POST", "/api/dataset", body)
        rows = answer.get("data", {}).get("rows") if isinstance(answer, dict) else None
        error = answer.get("error") if isinstance(answer, dict) else answer
        print(f"Metabase {label}: HTTP {status}, rows {rows}, error {error}")
        if not answered(status, rows, error):
            problems.append(f"Metabase's {label} did not answer with rows: {answer}")
        return rows

    rows = ask("Count of rows", {"aggregation": [["count"]]})
    if rows != [[ROW_COUNT]]:
        problems.append(f"Metabase's Count of rows answered {rows}, not [[{ROW_COUNT}]]")
    channel = ["field", fields[CHANNEL], None]
    rows = ask("count by channel", {"aggregation": [["count"]], "breakout": [channel]})
    if sorted(map(tuple, rows or [])) != sorted(COUNT_BY_CHANNEL):
        problems.append(
            f"Metabase's count by channel answered {rows}, not {list(COUNT_BY_CHANNEL)}"
        )
    rows = ask("opening the table", {})
    widths = {len(row) for row in rows or []}
    if len(rows or []) != ROW_COUNT or widths != {len(VIEW_FIELDS)}:
        problems.append(
            f"Metabase's opening the table answered {len(rows or [])} rows of {sorted(widths)} "
            f"columns, not {ROW_COUNT} rows of {len(VIEW_FIELDS)}"
        )
    values = field_values(api, fields[CHANNEL])
    print(f"Metabase filter values of {CHANNEL}: {values}")
    if values != [[value] for value in CHANNELS]:
        problems.append(f"Metabase's filter values of {CHANNEL} are {values}, not {list(CHANNELS)}")
    return problems


def answered(status: int, rows: Any, error: Any) -> bool:
    """Whether Metabase answered a question with rows. Every question the flows ask has an
    answer, so a refusal, which Metabase relays with HTTP 202 or 400 and dev's error, is a
    problem."""
    return error is None and status < 300 and isinstance(rows, list)


def field_problems(fields: list[dict[str, Any]]) -> list[str]:
    """How the view's columns Metabase synced differ from the view's, in name, order, the type
    dev lists each with, or the base type Metabase gives it."""
    ordered = sorted(fields, key=lambda field: field.get("position", 0))
    synced = [(f["name"], f.get("database_type"), f.get("base_type")) for f in ordered]
    if synced == list(VIEW_FIELDS):
        return []
    return [f"Metabase synced the columns {synced}, not {list(VIEW_FIELDS)}"]


def synced_table(api: Api, database: int) -> dict[str, Any]:
    """The view's table in `database` with its fields, once Metabase's first sync completes."""
    deadline = time.monotonic() + 900
    while api.expect("GET", f"/api/database/{database}").get("initial_sync_status") != "complete":
        if time.monotonic() > deadline:
            raise TimeoutError("Metabase's first sync of dev did not complete within 15 minutes")
        time.sleep(5)
    metadata = api.expect("GET", f"/api/database/{database}/metadata")
    return next(table for table in metadata["tables"] if table["name"] == VIEW)


def field_values(api: Api, field: int) -> list[Any]:
    """The values Metabase lists for `field` in a filter, reading them again from dev when its
    sync has not cached them yet."""
    values = api.expect("GET", f"/api/field/{field}/values").get("values")
    if not values:
        api.expect("POST", f"/api/field/{field}/rescan_values")
        deadline = time.monotonic() + 120
        while not values and time.monotonic() < deadline:
            time.sleep(5)
            values = api.expect("GET", f"/api/field/{field}/values").get("values")
    return values or []
