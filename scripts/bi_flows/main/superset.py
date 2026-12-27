"""`superset_flows`: adds dev to Superset through its API and runs its default flows."""

from __future__ import annotations

from typing import Any

from scripts.bi_flows._helpers.http import Api
from scripts.bi_flows.constants import (
    ADMIN_PASSWORD,
    CHANNEL,
    CHANNELS,
    COUNT_BY_CHANNEL,
    DATABASE,
    DEV_USER,
    ROW_COUNT,
    VIEW,
)

# How Superset prefixes the error a PostgreSQL database refused a query with.
DATABASE_ERROR = "postgresql error:"

# The admin `superset fab create-admin` makes before the flows run.
ADMIN = "admin"


def superset_flows(url: str, dev_host: str, dev_port: int) -> list[str]:
    """Add dev to the Superset at `url` and create the view's dataset, then chart the default
    `count` metric ungrouped and by channel, list the channel's explore and dashboard filter values
    and preview the table in SQL Lab; the answers that differ from dev's."""
    api = Api(url)
    api.wait_for("/health", 900)
    login = {"username": ADMIN, "password": ADMIN_PASSWORD, "provider": "db", "refresh": True}
    token = api.expect("POST", "/api/v1/security/login", login)["access_token"]
    api.headers["Authorization"] = f"Bearer {token}"
    api.headers["X-CSRFToken"] = api.expect("GET", "/api/v1/security/csrf_token/")["result"]
    uri = f"postgresql+psycopg2://{DEV_USER}@{dev_host}:{dev_port}/{DATABASE}"
    database = api.expect(
        "POST",
        "/api/v1/database/",
        {"database_name": DATABASE, "sqlalchemy_uri": uri, "expose_in_sqllab": True},
    )["id"]
    dataset = api.expect(
        "POST", "/api/v1/dataset/", {"database": database, "schema": "public", "table_name": VIEW}
    )["id"]
    print(f"Superset added dev as database {database} and {VIEW} as dataset {dataset}")

    problems = []

    def chart(label: str, query: dict[str, Any]) -> Any:
        body = {
            "datasource": {"id": dataset, "type": "table"},
            "force": True,
            "queries": [{"row_limit": 10000, **query}],
            "result_format": "json",
            "result_type": "full",
        }
        status, answer = api.call("POST", "/api/v1/chart/data", body)
        result = answer["result"][0] if status < 300 else {"error": answer}
        rows, error = result.get("data"), result.get("error")
        print(f"Superset {label}: HTTP {status}, rows {rows}, error {error}")
        if not answered_or_refused(status, rows, answer):
            problems.append(
                f"Superset's {label} neither answered nor relayed dev's error: {answer}"
            )
        return rows

    rows = chart("default count metric", {"metrics": ["count"]})
    if rows != [{"count": ROW_COUNT}]:
        problems.append(f"Superset's count answered {rows}, not [{{'count': {ROW_COUNT}}}]")
    rows = chart("count by channel", {"metrics": ["count"], "columns": [CHANNEL]})
    answered = sorted((row.get(CHANNEL), row.get("count")) for row in rows or [])
    if answered != sorted(COUNT_BY_CHANNEL):
        problems.append(
            f"Superset's count by channel answered {rows}, not {list(COUNT_BY_CHANNEL)}"
        )
    status, answer = api.call("GET", f"/api/v1/datasource/table/{dataset}/column/{CHANNEL}/values/")
    values = answer.get("result") if isinstance(answer, dict) else answer
    print(f"Superset explore filter values of {CHANNEL}: HTTP {status}, {values}")
    if sorted(values or []) != list(CHANNELS):
        problems.append(
            f"Superset's explore filter values of {CHANNEL} are {values}, not {list(CHANNELS)}"
        )
    chart(
        "dashboard filter values",
        {"columns": [CHANNEL], "metrics": [], "orderby": [[CHANNEL, True]], "row_limit": 1000},
    )
    sql_lab = {
        "database_id": database,
        "sql": f"SELECT * FROM public.{VIEW}",
        "schema": "public",
        "runAsync": False,
        "queryLimit": 1000,
    }
    status, answer = api.call("POST", "/api/v1/sqllab/execute/", sql_lab)
    rows = answer.get("data") if isinstance(answer, dict) else None
    print(f"Superset SQL Lab preview: HTTP {status}, {str(answer)[:300]}")
    if not answered_or_refused(status, rows, answer):
        problems.append(
            f"Superset's SQL Lab preview neither answered nor relayed dev's error: {answer}"
        )
    return problems


def answered_or_refused(status: int, rows: Any, answer: Any) -> bool:
    """Whether Superset answered with rows, or relayed the error dev refused the query with,
    which psycopg2 reports and Superset prefixes "postgresql error:"."""
    if status < 300 and isinstance(rows, list):
        return True
    return status in (400, 500) and DATABASE_ERROR in str(answer)
