"""The BI flows check: the statements a query log holds and how they compare with the corpus."""

from __future__ import annotations

import io
import json
import struct
import sys
from pathlib import Path
from typing import Any

import pytest

from scripts import check_bi_flows
from scripts.bi_flows._helpers.corpus import compared, load_corpus, logged_statements
from scripts.bi_flows._helpers.wire import requests
from scripts.bi_flows.constants import VIEW_FIELDS
from scripts.bi_flows.main.due import flows_due
from scripts.bi_flows.main.metabase import answered as metabase_answered
from scripts.bi_flows.main.metabase import field_problems
from scripts.bi_flows.main.superset import answered as superset_answered
from scripts.bi_flows.models import DESCRIBE, EXECUTE, Outcome, RecordedQuery, Statement
from tests.unit.scripts.bi_flows._test_types import (
    AnsweredTestCase,
    ComparedTestCase,
    DueTestCase,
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
    Outcome(("substring1569",), row_count=2),
)
VALUES = RecordedQuery(
    "values",
    "filter values",
    "SELECT c FROM sales GROUP BY c ORDER BY c",
    Outcome(("c",), (("store",), ("web",))),
)
CORPUS = [COUNT, SAMPLE, VALUES]
SAMPLE_AGAIN = Statement('SELECT SUBSTRING(c, 1, 9)\n  AS "substring2001" FROM sales')
SAMPLED = Outcome(("substring2001",), (("web",), ("store",)))


@pytest.mark.parametrize(
    "test_case",
    (
        ComparedTestCase(
            description="recorded statements, sent with other whitespace and alias numbers, keep their outcomes, a read recorded by its row count whatever its rows hold",
            replayed={
                Statement('SELECT  COUNT(*) AS "count"\nFROM sales', (), EXECUTE): Outcome(
                    ("count",), (("1521",),)
                ),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
            },
            expected_failures=(),
            expected_notices=(),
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
            expected_notices=(),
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
                "@@ -1,2 +1,2 @@\n answers substring\n-2 rows\n+1 rows\n"
                '    SELECT SUBSTRING(c, 1, 9) AS "substring2001" FROM sales',
            ),
            expected_notices=(),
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
            expected_notices=(),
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
            expected_notices=(),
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
            expected_notices=(),
        ),
        ComparedTestCase(
            description="a new statement fails when dev refuses it and is a notice when dev answers it",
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
            ),
            expected_notices=(
                "a statement bi_flows.toml does not list, which dev answers with 1 rows:\n"
                "    SELECT 7",
            ),
        ),
        ComparedTestCase(
            description="statements sent with parameters are listed in a notice, not replayed",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
            },
            unreplayed=(Statement("SELECT $1", ("7",), EXECUTE),),
            expected_failures=(),
            expected_notices=(
                "not replayed: 1 statements sent with parameters, whose types and outcome the log "
                "does not record:\n    SELECT $1\n    with parameters ['7']",
            ),
        ),
        ComparedTestCase(
            description="a statement naming a view the flows do not ask of is left out with a notice",
            replayed={
                Statement(COUNT.sql): Outcome(("count",), (("1521",),)),
                SAMPLE_AGAIN: SAMPLED,
                Statement(VALUES.sql): Outcome(("c",), (("store",), ("web",))),
                Statement('SELECT "public"."finance"."x" FROM "public"."finance"'): Outcome(
                    error="0A000"
                ),
                Statement("SELECT * FROM public.web_funnel"): Outcome(error="0A000"),
                Statement('SELECT * FROM public."finance"'): Outcome(error="0A000"),
            },
            expected_failures=(),
            expected_notices=(
                "left out 3 statements naming finance, web_funnel, views the flows do not ask of",
            ),
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_compared(test_case: ComparedTestCase) -> None:
    report = compared(
        CORPUS, test_case.replayed, frozenset({"finance", "web_funnel"}), test_case.unreplayed
    )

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


def test_the_recorded_corpus_loads_with_an_outcome_for_each_statement() -> None:
    corpus = load_corpus(ROOT / "tests/replay/bi_flows.toml")

    assert [query.outcome.error for query in corpus if query.name == "metabase_count_of_rows"] == [
        None
    ]
    assert all(query.outcome.columns or query.outcome.error for query in corpus)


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


@pytest.mark.parametrize(
    "test_case",
    (
        DueTestCase("a pin with its lock", ["Cargo.toml", "Cargo.lock"], True),
        DueTestCase("a workspace dependency edit that leaves the lock", ["Cargo.toml"], True),
        DueTestCase("the lock alone", ["Cargo.lock"], True),
        DueTestCase("the CLI that starts dev", ["crates/sqlmetric-cli/src/commands/dev.rs"], True),
        DueTestCase("the core crate", ["crates/sqlmetric/src/planner/main/plan_query.rs"], True),
        DueTestCase("the shop project", ["tests/projects/shop/semantic/sales.yml"], True),
        DueTestCase(
            "the MetricFlow shop", ["tests/projects/shop_metricflow/semantic_manifest.json"], True
        ),
        DueTestCase(
            "the server, among docs", ["README.md", "crates/sqlmetric-serve/src/lib.rs"], True
        ),
        DueTestCase("docs and the changelog", ["README.md", "CHANGELOG.md"], False),
        DueTestCase("the Python crate's manifest", ["crates/sqlmetric-python/Cargo.toml"], False),
        DueTestCase("the CLI's tests", ["crates/sqlmetric-cli/tests/cli/test_order.rs"], False),
        DueTestCase("another test project", ["tests/projects/shop_extra/x.yml"], False),
        DueTestCase("a name that only starts like a pin", ["Cargo.toml.orig"], False),
        DueTestCase("no paths", [], False),
    ),
    ids=lambda test_case: test_case.description,
)
def test_given_changed_paths_when_deciding_then_the_flows_are_due_only_for_listed_paths(
    test_case: DueTestCase,
) -> None:
    assert flows_due(test_case.paths) is test_case.expected


@pytest.mark.parametrize(
    ("stdin", "expected"), (("README.md\nCargo.lock\n", "true\n"), ("README.md\n", "false\n"))
)
def test_given_changed_paths_on_stdin_when_running_due_then_it_prints_the_shell_value(
    stdin: str, expected: str, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(sys, "stdin", io.StringIO(stdin))

    code = check_bi_flows.main(["due"])

    assert (code, capsys.readouterr().out) == (0, expected)


def test_given_the_workflow_when_deciding_the_flows_then_the_due_step_reads_the_diff() -> None:
    workflow = (ROOT / ".github/workflows/bi-flows.yml").read_text()
    scope = workflow[workflow.index("  scope:") : workflow.index("  flows:")]

    assert 'paths="$(git diff --name-only "${BASE_SHA}" HEAD)"' in scope
    assert 'run="$(python3 -m scripts.check_bi_flows due <<< "${paths}")"' in scope
    assert "grep" not in scope
