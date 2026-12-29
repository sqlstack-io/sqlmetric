"""The BI flows check: the statements a query log holds and how they compare with the corpus."""

from __future__ import annotations

import json
import struct
from pathlib import Path
from typing import Any

import pytest

from scripts.bi_flows._helpers.corpus import (
    compared,
    judged_statements,
    load_corpus,
    logged_statements,
)
from scripts.bi_flows._helpers.wire import requests
from scripts.bi_flows.constants import VIEW_FIELDS
from scripts.bi_flows.main.metabase import answered as metabase_answered
from scripts.bi_flows.main.metabase import field_problems
from scripts.bi_flows.main.superset import answered as superset_answered
from scripts.bi_flows.models import DESCRIBE, EXECUTE, Outcome, RecordedQuery, Statement
from tests.unit.scripts.bi_flows._test_types import (
    AnsweredTestCase,
    ComparedTestCase,
    FieldsTestCase,
    LoggedStatementsTestCase,
    RequestsTestCase,
)

ROOT = Path(__file__).resolve().parents[4]
COUNT = RecordedQuery(
    "count", "a count", 'SELECT COUNT(*) AS "count" FROM sales', Outcome(("count",), (("1521",),))
)
SAMPLE = RecordedQuery(
    "sample",
    "a sync sample",
    'SELECT SUBSTRING(c, 1, 9) AS "substring1569" FROM sales',
    Outcome(
        ("substring1569",),
        row_count=2,
        # printf 'store\x1f\x1eweb\x1f\x1e' | sha256sum
        rows_digest="67590ee737275ba5f3d9e3dc86d67e4ce1f1beb846cc1ab507133680497b6bd6",
    ),
)
VALUES = RecordedQuery(
    "values",
    "filter values",
    "SELECT c FROM sales GROUP BY c ORDER BY c",
    Outcome(("c",), (("store",), ("web",))),
)
CORPUS = [COUNT, SAMPLE, VALUES]
BOUND = RecordedQuery(
    "bound", "a bound read", "SELECT $1", Outcome(("?column?",), (("7",),)), ("7",)
)
GRAINLESS = RecordedQuery(
    "grainless",
    "a read of a view with no row grain",
    "SELECT d FROM finance",
    Outcome(error="0A000", message='semantic view "finance" has no single row grain'),
)
VERSION = RecordedQuery(
    "version",
    "a connection statement",
    "select pg_catalog.version()",
    Outcome(("version",), (("PostgreSQL 17.12 (sqlmetric dev <release>)",),)),
)
SAMPLE_AGAIN = Statement('SELECT SUBSTRING(c, 1, 9)\n  AS "substring2001" FROM sales')
SAMPLED = Outcome(("substring2001",), (("web",), ("store",)))
SENT = {
    Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
    SAMPLE_AGAIN: SAMPLED,
    Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
}


@pytest.mark.parametrize(
    "test_case",
    (
        ComparedTestCase(
            description="recorded statements, sent with other whitespace and alias numbers, keep their outcomes, a read recorded by its row count and digest in any row order",
            replayed={
                Statement('SELECT  COUNT(*) AS "count"\nFROM sales', (), EXECUTE): Outcome(
                    ("count",), (("1521",),)
                ),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
            },
            expected_failures=(),
        ),
        ComparedTestCase(
            description="version() of another sqlmetric release keeps the outcome recorded without one",
            replayed={
                **SENT,
                Statement(VERSION.sql): Outcome(
                    ("version",), (("PostgreSQL 17.12 (sqlmetric dev 0.46.0)",),)
                ),
            },
            expected_failures=(),
            extra=(VERSION,),
        ),
        ComparedTestCase(
            description="version() naming no release in the place of one changes the outcome",
            replayed={
                **SENT,
                Statement(VERSION.sql): Outcome(
                    ("version",), (("PostgreSQL 17.12 (sqlmetric dev unknown)",),)
                ),
            },
            expected_failures=(
                "version (a connection statement) changed its outcome:\n--- recorded in bi_flows.toml\n"
                "+++ dev now\n@@ -1,2 +1,2 @@\n answers version\n"
                "-PostgreSQL 17.12 (sqlmetric dev <release>)\n"
                "+PostgreSQL 17.12 (sqlmetric dev unknown)\n"
                "    select pg_catalog.version()",
            ),
            extra=(VERSION,),
        ),
        ComparedTestCase(
            description="version() of another PostgreSQL release changes the outcome",
            replayed={
                **SENT,
                Statement(VERSION.sql): Outcome(
                    ("version",), (("PostgreSQL 18.1 (sqlmetric dev 0.46.0)",),)
                ),
            },
            expected_failures=(
                "version (a connection statement) changed its outcome:\n--- recorded in bi_flows.toml\n"
                "+++ dev now\n@@ -1,2 +1,2 @@\n answers version\n"
                "-PostgreSQL 17.12 (sqlmetric dev <release>)\n"
                "+PostgreSQL 18.1 (sqlmetric dev <release>)\n"
                "    select pg_catalog.version()",
            ),
            extra=(VERSION,),
        ),
        ComparedTestCase(
            description="unordered rows compare in any order, ordered rows in the order sent",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("web",), ("store",))),
            },
            expected_failures=(
                "values (filter values) changed its outcome:\n--- recorded in bi_flows.toml\n+++ dev now\n"
                "@@ -1,3 +1,3 @@\n answers c\n+web\n store\n-web\n"
                "    SELECT c FROM sales GROUP BY c ORDER BY c",
            ),
        ),
        ComparedTestCase(
            description="a read recorded by its row count fails when dev answers it with another number of rows",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: Outcome(("substring2001",), (("web",),)),
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
            },
            expected_failures=(
                "sample (a sync sample) changed its outcome:\n--- recorded in bi_flows.toml\n+++ dev now\n"
                "@@ -1,2 +1,2 @@\n answers substring\n"
                "-2 rows with digest 67590ee737275ba5f3d9e3dc86d67e4ce1f1beb846cc1ab507133680497b6bd6\n"
                "+1 rows with digest 138a5475c0fafeda5e4423233caf4d93858790e8e05e76e7bd2dc84800bd2743\n"
                '    SELECT SUBSTRING(c, 1, 9) AS "substring2001" FROM sales',
            ),
        ),
        ComparedTestCase(
            description="a read recorded by its row count fails when dev answers as many rows with another value",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: Outcome(("substring2001",), (("web!",), ("store",))),
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
            },
            expected_failures=(
                "sample (a sync sample) changed its outcome:\n--- recorded in bi_flows.toml\n+++ dev now\n"
                "@@ -1,2 +1,2 @@\n answers substring\n"
                "-2 rows with digest 67590ee737275ba5f3d9e3dc86d67e4ce1f1beb846cc1ab507133680497b6bd6\n"
                "+2 rows with digest c3593cef16ffd0127e5d5ea4f2004a86c76c0305e8844c0362ee3c10e9e9c9c3\n"
                '    SELECT SUBSTRING(c, 1, 9) AS "substring2001" FROM sales',
            ),
        ),
        ComparedTestCase(
            description="a recorded refusal keeps its outcome only with the same message",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
                Statement(GRAINLESS.sql): Outcome(
                    error="0A000", message="sqlmetric dev does not answer this statement yet"
                ),
            },
            expected_failures=(
                "grainless (a read of a view with no row grain) changed its outcome:\n"
                "--- recorded in bi_flows.toml\n+++ dev now\n@@ -1 +1 @@\n"
                '-fails with 0A000: semantic view "finance" has no single row grain\n'
                "+fails with 0A000: sqlmetric dev does not answer this statement yet\n"
                "    SELECT d FROM finance",
            ),
            extra=(GRAINLESS,),
        ),
        ComparedTestCase(
            description="a recorded refusal with the same SQLSTATE and message keeps its outcome",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
                Statement(GRAINLESS.sql): GRAINLESS.outcome,
            },
            expected_failures=(),
            extra=(GRAINLESS,),
        ),
        ComparedTestCase(
            description="a recorded answer dev now refuses fails with both outcomes",
            replayed={
                Statement(COUNT.sql): Outcome(error="0A000", message="COUNT(*) is not supported"),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
            },
            expected_failures=(
                "count (a count) changed its outcome:\n--- recorded in bi_flows.toml\n+++ dev now\n"
                "@@ -1,2 +1 @@\n-answers count\n-1521\n+fails with 0A000: COUNT(*) is not supported\n"
                '    SELECT COUNT(*) AS "count" FROM sales',
            ),
        ),
        ComparedTestCase(
            description="a recorded statement the tools did not send fails, naming its entry and flow",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
            },
            expected_failures=(
                "sample (a sync sample) was not sent in this run: the tool no longer sends the "
                "statement bi_flows.toml records for it\n"
                '    SELECT SUBSTRING(c, 1, 9) AS "substring1569" FROM sales',
            ),
        ),
        ComparedTestCase(
            description="a recorded answer only described, so without its rows, fails",
            replayed={
                Statement(COUNT.sql, (), DESCRIBE): Outcome(("count",)),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
            },
            expected_failures=(
                "count (a count) changed its outcome:\n--- recorded in bi_flows.toml\n+++ dev now\n"
                "@@ -1,2 +1 @@\n answers count\n-1521\n"
                '    SELECT COUNT(*) AS "count" FROM sales',
            ),
        ),
        ComparedTestCase(
            description="a new statement fails whether dev refuses or answers it",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
                Statement("SELECT avg(x) FROM sales"): Outcome(error="0A000", message="no avg"),
                Statement("SELECT 7", (), EXECUTE): Outcome(("?column?",), (("7",),)),
            },
            expected_failures=(
                "a statement bi_flows.toml does not list, which dev refuses with 0A000: no avg\n"
                "    SELECT avg(x) FROM sales",
                "a statement bi_flows.toml does not list, which dev answers with 1 rows:\n"
                "    SELECT 7",
            ),
        ),
        ComparedTestCase(
            description="a statement sent with parameters keeps its recorded outcome only with the same parameters",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
                Statement(BOUND.sql, ("7",), EXECUTE): Outcome(("?column?",), (("7",),)),
                Statement(BOUND.sql, ("8",), EXECUTE): Outcome(("?column?",), (("8",),)),
            },
            extra=(BOUND,),
            expected_failures=(
                "a statement bi_flows.toml does not list, which dev answers with 1 rows:\n"
                "    SELECT $1\n    with parameters ['8']",
            ),
        ),
        ComparedTestCase(
            description="a statement naming another view is compared like any other",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
                Statement("SELECT * FROM public.web_funnel"): Outcome(("x",), (("1",),)),
            },
            expected_failures=(
                "a statement bi_flows.toml does not list, which dev answers with 1 rows:\n"
                "    SELECT * FROM public.web_funnel",
            ),
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_compared(test_case: ComparedTestCase) -> None:
    report = compared([*CORPUS, *test_case.extra], test_case.replayed)

    assert report.failures == test_case.expected_failures, test_case.description


@pytest.mark.parametrize(
    "test_case",
    (
        LoggedStatementsTestCase(
            description="simple queries and executes once each in the order first sent, without parses",
            lines=[
                json.dumps({"client": "a", "protocol": "simple", "sql": "SET x = 1"}),
                json.dumps({"client": "a", "protocol": "parse", "sql": "SELECT $1"}),
                json.dumps(
                    {"client": "a", "protocol": "execute", "sql": "SELECT $1", "params": ["1"]}
                ),
                "",
                json.dumps(
                    {"client": "b", "protocol": "execute", "sql": "SELECT $1", "params": ["1"]}
                ),
                json.dumps(
                    {"client": "b", "protocol": "execute", "sql": "SELECT $1", "params": [None]}
                ),
                json.dumps({"client": "b", "protocol": "simple", "sql": "SET x = 1"}),
            ],
            expected_statements=[
                Statement("SET x = 1"),
                Statement("SELECT $1", ("1",), EXECUTE),
                Statement("SELECT $1", (None,), EXECUTE),
            ],
        ),
        LoggedStatementsTestCase(
            description="a statement only parsed, refused or only described, is described",
            lines=[
                json.dumps({"client": "a", "protocol": "parse", "sql": "SELECT * FROM sales"}),
                json.dumps({"client": "a", "protocol": "parse", "sql": "SELECT $1::int"}),
                json.dumps({"client": "a", "protocol": "parse", "sql": "SELECT 1"}),
                json.dumps({"client": "a", "protocol": "execute", "sql": "SELECT 1", "params": []}),
            ],
            expected_statements=[
                Statement("SELECT * FROM sales", (), DESCRIBE),
                Statement("SELECT $1::int", (), DESCRIBE),
                Statement("SELECT 1", (), EXECUTE),
            ],
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_logged_statements(test_case: LoggedStatementsTestCase) -> None:
    assert logged_statements(test_case.lines) == test_case.expected_statements, (
        test_case.description
    )


def test_a_run_is_judged_by_its_log_and_the_recorded_statements_of_tools_it_does_not_drive() -> (
    None
):
    driven = RecordedQuery("metabase_count", "a count", "SELECT 1", Outcome(("one",), (("1",),)))
    desktop = RecordedQuery(
        "powerbi_bound", "a bound read", "SELECT $1", Outcome(("?column?",), (("7",),)), ("7",)
    )
    logged = [Statement("SELECT 2")]

    assert judged_statements([driven, desktop], logged) == [
        Statement("SELECT 2"),
        Statement("SELECT $1", ("7",), EXECUTE),
    ]


def test_the_recorded_corpus_loads_with_an_outcome_for_each_statement() -> None:
    corpus = load_corpus(ROOT / "tests/replay/bi_flows.toml")

    assert [query.outcome.error for query in corpus if query.name == "metabase_count_of_rows"] == [
        None
    ]
    assert {
        query.sql.split()[0].upper()
        for query in corpus
        if not (query.outcome.columns or query.outcome.error)
    } <= {"BEGIN", "COMMIT", "ROLLBACK", "SET"}
    assert {query.name for query in corpus if query.outcome.row_count is not None} == {
        "metabase_open_table",
        "metabase_sync_sample",
        "superset_sql_lab_preview",
        "powerbi_navigator_preview",
        "powerbi_load_preview",
    }


@pytest.mark.parametrize(
    "test_case",
    (
        RequestsTestCase(
            description="a described statement is parsed and described, never bound or run",
            statement=Statement("SELECT $1::int", (), DESCRIBE),
            expected_kinds=[b"P", b"D", b"S"],
        ),
        RequestsTestCase(
            description="a run statement is parsed, bound, described, run and synced",
            statement=Statement("SELECT 1", (), EXECUTE),
            expected_kinds=[b"P", b"B", b"D", b"E", b"S"],
        ),
        RequestsTestCase(
            description="a simple query is one Query message",
            statement=Statement("SELECT 1"),
            expected_kinds=[b"Q"],
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_requests(test_case: RequestsTestCase) -> None:
    sent = requests(test_case.statement)
    kinds, offset = [], 0
    while offset < len(sent):
        kinds.append(sent[offset : offset + 1])
        offset += 1 + struct.unpack_from("!i", sent, offset + 1)[0]

    assert kinds == test_case.expected_kinds, test_case.description
    if test_case.statement.step == DESCRIBE:
        assert b"D\x00\x00\x00\x06S\x00" in sent, "it describes the statement, not a portal"


REFUSAL = "ERROR: unsupported statement (SQLSTATE 0A000)"


@pytest.mark.parametrize(
    "test_case",
    (
        AnsweredTestCase("Metabase: rows answer", metabase_answered(202, [[1618]], None), True),
        AnsweredTestCase(
            "Metabase: an empty answer is still an answer", metabase_answered(200, [], None), True
        ),
        AnsweredTestCase(
            "Metabase: a relayed refusal is a problem", metabase_answered(202, None, REFUSAL), False
        ),
        AnsweredTestCase(
            "Metabase: a 400 refusal is a problem", metabase_answered(400, None, REFUSAL), False
        ),
        AnsweredTestCase("Superset: rows answer", superset_answered(200, [{"count": 1618}]), True),
        AnsweredTestCase(
            "Superset: a relayed refusal is a problem", superset_answered(400, None), False
        ),
        AnsweredTestCase(
            "Superset: a server error is a problem", superset_answered(500, None), False
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_answered(test_case: AnsweredTestCase) -> None:
    assert test_case.answered is test_case.expected, test_case.description


SYNCED: list[dict[str, Any]] = [
    {"name": name, "database_type": database_type, "base_type": base_type, "position": position}
    for position, (name, database_type, base_type) in enumerate(VIEW_FIELDS)
]


@pytest.mark.parametrize(
    "test_case",
    (
        FieldsTestCase(
            "the view's columns, in any listed order, match", list(reversed(SYNCED)), False
        ),
        FieldsTestCase(
            "a metric synced with another type differs",
            [
                {**field, "base_type": "type/Text"} if field["name"] == "orders.revenue" else field
                for field in SYNCED
            ],
            True,
        ),
        FieldsTestCase("a missing column differs", SYNCED[:-1], True),
        FieldsTestCase(
            "two columns in each other's places differ",
            [
                {**field, "position": 1 - field["position"]} if field["position"] < 2 else field
                for field in SYNCED
            ],
            True,
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_field_problems(test_case: FieldsTestCase) -> None:
    assert bool(field_problems(test_case.fields)) is test_case.differs, test_case.description
