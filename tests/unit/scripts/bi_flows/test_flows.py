"""The live Metabase and Superset flows, driven through a faked HTTP API: each wrong, empty or refused
answer a tool can give is a problem, and the right answers are none."""

from __future__ import annotations

from typing import Any

import pytest

from scripts.bi_flows._helpers.http import Api
from scripts.bi_flows.constants import SQL_LAB_LIMIT, VIEW_FIELDS
from scripts.bi_flows.main.metabase import metabase_flows
from scripts.bi_flows.main.superset import superset_flows
from tests.unit.scripts.bi_flows._test_types import FlowTestCase

CHANNEL_FIELD = 3
FIELDS = [
    {
        "name": name,
        "id": CHANNEL_FIELD if name == "orders.channel" else 10 + position,
        "database_type": database_type,
        "base_type": base_type,
        "position": position,
    }
    for position, (name, database_type, base_type) in enumerate(VIEW_FIELDS)
]
TABLE = [[0] * len(VIEW_FIELDS)] * 1618
REFUSED = (400, {"error": 'ERROR: semantic view "sales" has no rows to read'})
SUPERSET_REFUSED = (500, {"message": "postgresql error: no rows to read"})

COUNT = (202, {"data": {"rows": [[1618]]}})
BY_CHANNEL = (202, {"data": {"rows": [["store", 488], ["web", 1130]]}})
OPEN_TABLE = (202, {"data": {"rows": TABLE}})
METABASE_ANSWERS = [COUNT, BY_CHANNEL, OPEN_TABLE]
OPENING = "Metabase's opening the table"


def charted(rows: list[dict[str, Any]], **result: Any) -> tuple[int, Any]:
    return 200, {"result": [{"data": rows, **result}]}


S_COUNT = charted([{"count": 1618}])
S_BY_CHANNEL = charted(
    [{"orders.channel": "store", "count": 488}, {"orders.channel": "web", "count": 1130}]
)
S_FILTERS = charted([{"orders.channel": "store"}, {"orders.channel": "web"}])
SUPERSET_ANSWERS = [S_COUNT, S_BY_CHANNEL, S_FILTERS]
EXPLORE = (200, {"result": ["store", "web"]})
SQL_LAB = (200, {"status": "success", "data": [{"x": 1}] * SQL_LAB_LIMIT})


def metabase(answers: list, fields: list[dict[str, Any]] = FIELDS) -> FlowTestCase:
    routes = {
        ("GET", "/api/health"): (200, {}),
        ("GET", "/api/session/properties"): (200, {"setup-token": "t"}),
        ("POST", "/api/session"): (200, {"id": "s"}),
        ("POST", "/api/database"): (200, {"id": 1}),
        ("GET", "/api/database/1/metadata"): (
            200,
            {"tables": [{"id": 9, "name": "sales", "fields": fields}]},
        ),
        ("GET", "/api/database/1"): (200, {"initial_sync_status": "complete"}),
        ("GET", f"/api/field/{CHANNEL_FIELD}/values"): (200, {"values": [["store"], ["web"]]}),
    }
    return FlowTestCase("", metabase_flows, routes, "/api/dataset", answers, ())


def superset(answers: list, explore: tuple = EXPLORE, sql_lab: tuple = SQL_LAB) -> FlowTestCase:
    routes = {
        ("GET", "/health"): (200, {}),
        ("POST", "/api/v1/security/login"): (200, {"access_token": "a"}),
        ("GET", "/api/v1/security/csrf_token/"): (200, {"result": "c"}),
        ("POST", "/api/v1/database/"): (200, {"id": 1}),
        ("POST", "/api/v1/dataset/"): (200, {"id": 2}),
        ("GET", "/api/v1/datasource/"): explore,
        ("POST", "/api/v1/sqllab/execute/"): sql_lab,
    }
    return FlowTestCase("", superset_flows, routes, "/api/v1/chart/data", answers, ())


def case(description: str, flow: FlowTestCase, *expected_problems: str) -> FlowTestCase:
    """`flow` named `description`, reporting problems that start, in order, with
    `expected_problems`."""
    return FlowTestCase(
        description, flow.flow, flow.routes, flow.asked, flow.answers, expected_problems
    )


@pytest.mark.parametrize(
    "test_case",
    (
        case("Metabase: the right answers are no problem", metabase(METABASE_ANSWERS)),
        case(
            "Metabase: opening the table refused",
            metabase([COUNT, BY_CHANNEL, REFUSED]),
            f"{OPENING} did not answer with rows",
            f"{OPENING} answered 0 rows of [] columns",
        ),
        case(
            "Metabase: opening the table answers no rows",
            metabase([COUNT, BY_CHANNEL, (202, {"data": {"rows": []}})]),
            f"{OPENING} answered 0 rows of [] columns",
        ),
        case(
            "Metabase: opening the table answers a row short",
            metabase([COUNT, BY_CHANNEL, (202, {"data": {"rows": TABLE[:-1]}})]),
            f"{OPENING} answered 1617 rows of [18] columns",
        ),
        case(
            "Metabase: opening the table answers a column short",
            metabase([COUNT, BY_CHANNEL, (202, {"data": {"rows": [[0] * 17] * 1618}})]),
            f"{OPENING} answered 1618 rows of [17] columns",
        ),
        case(
            "Metabase: a column synced with another type",
            metabase(
                METABASE_ANSWERS,
                [
                    {**field, "base_type": "type/Text"}
                    if field["name"] == "orders.revenue"
                    else field
                    for field in FIELDS
                ],
            ),
            "Metabase synced the columns",
        ),
        case("Superset: the right answers are no problem", superset(SUPERSET_ANSWERS)),
        case(
            "Superset: a chart answering with rows and an error",
            superset(
                [charted([{"count": 1618}], error="postgresql error: x"), S_BY_CHANNEL, S_FILTERS]
            ),
            "Superset's default count metric did not answer with rows",
        ),
        case(
            "Superset: explore filter values with HTTP 500",
            superset(SUPERSET_ANSWERS, explore=(500, EXPLORE[1])),
            "Superset's explore filter values of orders.channel answered HTTP 500",
        ),
        case(
            "Superset: dashboard filter values empty",
            superset([S_COUNT, S_BY_CHANNEL, charted([])]),
            "Superset's dashboard filter values of orders.channel are [],",
        ),
        case(
            "Superset: dashboard filter values wrong",
            superset([S_COUNT, S_BY_CHANNEL, charted([{"orders.channel": "nope"}])]),
            "Superset's dashboard filter values of orders.channel are [{'orders.channel': 'nope'}]",
        ),
        case(
            "Superset: dashboard filter values refused",
            superset([S_COUNT, S_BY_CHANNEL, SUPERSET_REFUSED]),
            "Superset's dashboard filter values did not answer with rows",
            "Superset's dashboard filter values of orders.channel are None",
        ),
        case(
            "Superset: SQL Lab refused",
            superset(SUPERSET_ANSWERS, sql_lab=SUPERSET_REFUSED),
            "Superset's SQL Lab preview did not answer with rows",
        ),
        case(
            "Superset: SQL Lab answers no rows",
            superset(SUPERSET_ANSWERS, sql_lab=(200, {"status": "success", "data": []})),
            "Superset's SQL Lab preview answered 0 rows, not 1000",
        ),
        case(
            "Superset: SQL Lab answers a row short of its limit",
            superset(
                SUPERSET_ANSWERS,
                sql_lab=(200, {"status": "success", "data": SQL_LAB[1]["data"][:-1]}),
            ),
            "Superset's SQL Lab preview answered 999 rows, not 1000",
        ),
        case(
            "Superset: SQL Lab answers HTTP 500 with its rows",
            superset(SUPERSET_ANSWERS, sql_lab=(500, SQL_LAB[1])),
            "Superset's SQL Lab preview did not answer with rows",
        ),
        case(
            "Superset: SQL Lab failed with its rows",
            superset(
                SUPERSET_ANSWERS,
                sql_lab=(200, {**SQL_LAB[1], "status": "failed", "errors": [{"message": "x"}]}),
            ),
            "Superset's SQL Lab preview did not answer with rows",
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_flows(test_case: FlowTestCase, monkeypatch: pytest.MonkeyPatch) -> None:
    answers = list(test_case.answers)

    def call(self: Api, method: str, path: str, body: object = None) -> tuple[int, Any]:
        if path == test_case.asked:
            return answers.pop(0)
        for (route_method, prefix), answer in test_case.routes.items():
            if route_method == method and path.startswith(prefix):
                return answer
        return 200, {}

    monkeypatch.setattr(Api, "call", call)

    problems = test_case.flow("http://tool", "127.0.0.1", 5433)

    assert len(problems) == len(test_case.expected_problems), f"{test_case.description}: {problems}"
    for problem, expected in zip(problems, test_case.expected_problems, strict=True):
        assert problem.startswith(expected), f"{test_case.description}: {problem}"
