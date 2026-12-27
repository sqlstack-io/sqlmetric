"""The BI flows check: the statements a query log holds and how they compare with the corpus."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from scripts.bi_flows._helpers.corpus import compared, load_corpus, logged_statements
from scripts.bi_flows.models import Outcome, RecordedQuery, Statement
from tests.unit.scripts.bi_flows._test_types import ComparedTestCase, LoggedStatementsTestCase

ROOT = Path(__file__).resolve().parents[4]
COUNT = RecordedQuery(
    "count", "a count", 'SELECT COUNT(*) AS "count" FROM sales', Outcome(("count",), (("1521",),))
)
SAMPLE = RecordedQuery(
    "sample",
    "a sync sample",
    'SELECT SUBSTRING(c, 1, 9) AS "substring1569" FROM sales',
    Outcome(error="0A000"),
)
VALUES = RecordedQuery(
    "values",
    "filter values",
    "SELECT c FROM sales GROUP BY c ORDER BY c",
    Outcome(("c",), (("store",), ("web",))),
)
CORPUS = [COUNT, SAMPLE, VALUES]
SAMPLE_AGAIN = Statement('SELECT SUBSTRING(c, 1, 9)\n  AS "substring2001" FROM sales')


@pytest.mark.parametrize(
    "test_case",
    (
        ComparedTestCase(
            description="recorded statements, sent with other whitespace and alias numbers, keep their outcomes",
            replayed={
                Statement('SELECT  COUNT(*) AS "count"\nFROM sales', (), True): Outcome(
                    ("count",), (("1521",),)
                ),
                SAMPLE_AGAIN: Outcome(error="0A000", message="not supported"),
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
            },
            expected_failures=(),
            expected_notices=(),
        ),
        ComparedTestCase(
            description="unordered rows compare in any order, ordered rows in the order sent",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: Outcome(error="0A000"),
                Statement(VALUES.sql): Outcome(("c",), (("web",), ("store",))),
            },
            expected_failures=(
                "values (filter values) changed its outcome:\n--- recorded in bi_flows.toml\n+++ dev now\n"
                "@@ -1,3 +1,3 @@\n answers c\n+web\n store\n-web\n"
                "    SELECT c FROM sales GROUP BY c ORDER BY c",
            ),
            expected_notices=(),
        ),
        ComparedTestCase(
            description="a recorded answer dev now refuses fails with both outcomes",
            replayed={
                Statement(COUNT.sql): Outcome(error="0A000", message="COUNT(*) is not supported")
            },
            expected_failures=(
                "count (a count) changed its outcome:\n--- recorded in bi_flows.toml\n+++ dev now\n"
                "@@ -1,2 +1 @@\n-answers count\n-1521\n+fails with 0A000: COUNT(*) is not supported\n"
                '    SELECT COUNT(*) AS "count" FROM sales',
            ),
            expected_notices=(
                "sample was not sent in this run (a sync sample)",
                "values was not sent in this run (filter values)",
            ),
        ),
        ComparedTestCase(
            description="a new statement fails when dev refuses it and is a notice when dev answers it",
            replayed={
                Statement("SELECT avg(x) FROM sales"): Outcome(error="0A000", message="no avg"),
                Statement("SELECT $1", ("7",), True): Outcome(("?column?",), (("7",),)),
            },
            expected_failures=(
                "a statement bi_flows.toml does not list, which dev refuses with 0A000: no avg\n"
                "    SELECT avg(x) FROM sales",
            ),
            expected_notices=(
                "a statement bi_flows.toml does not list, which dev answers with 1 rows:\n"
                "    SELECT $1\n    with parameters ['7']",
                "count was not sent in this run (a count)",
                "sample was not sent in this run (a sync sample)",
                "values was not sent in this run (filter values)",
            ),
        ),
        ComparedTestCase(
            description="a statement naming a view the flows do not ask of is left out with a notice",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: Outcome(error="0A000"),
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
                Statement('SELECT "public"."finance"."x" FROM "public"."finance"'): Outcome(
                    error="0A000"
                ),
                Statement("SELECT * FROM public.web_funnel"): Outcome(error="0A000"),
            },
            expected_failures=(),
            expected_notices=(
                "left out 2 statements naming finance, web_funnel, views the flows do not ask of",
            ),
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_compared(test_case: ComparedTestCase) -> None:
    report = compared(CORPUS, test_case.replayed, frozenset({"finance", "web_funnel"}))

    assert report.failures == test_case.expected_failures, test_case.description
    assert report.notices == test_case.expected_notices, test_case.description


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
                Statement("SELECT $1", ("1",), True),
                Statement("SELECT $1", (None,), True),
            ],
        ),
        LoggedStatementsTestCase(
            description="a statement dev refused to parse, which so never ran, is taken from its parse",
            lines=[
                json.dumps({"client": "a", "protocol": "parse", "sql": "SELECT * FROM sales"}),
                json.dumps({"client": "a", "protocol": "parse", "sql": "SELECT 1"}),
                json.dumps({"client": "a", "protocol": "execute", "sql": "SELECT 1", "params": []}),
            ],
            expected_statements=[
                Statement("SELECT * FROM sales", (), True),
                Statement("SELECT 1", (), True),
            ],
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_logged_statements(test_case: LoggedStatementsTestCase) -> None:
    assert logged_statements(test_case.lines) == test_case.expected_statements, (
        test_case.description
    )


def test_the_recorded_corpus_loads_with_an_outcome_for_each_statement() -> None:
    corpus = load_corpus(ROOT / "tests/replay/bi_flows.toml")

    assert [query.outcome.error for query in corpus if query.name == "metabase_count_of_rows"] == [
        None
    ]
    assert all(query.outcome.columns or query.outcome.error for query in corpus)
