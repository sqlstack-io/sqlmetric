"""The recorded corpus, the statements a run's query log holds, and how the two compare."""

from __future__ import annotations

import dataclasses
import difflib
import hashlib
import json
import re
import tomllib
from pathlib import Path

from scripts.bi_flows.constants import DRIVEN_ENTRIES
from scripts.bi_flows.models import (
    DESCRIBE,
    EXECUTE,
    SIMPLE,
    Outcome,
    RecordedQuery,
    Report,
    Statement,
)

# Metabase names each column its sync sample cuts with SUBSTRING after a counter that differs
# from run to run, such as "substring1569".
NUMBERED_ALIAS = re.compile(r'"substring\d+"')

# The session id Metabase names each connection's application after, which differs from run to
# run, such as "Metabase v0.66.3.4 [92061de5-68b6-4ebc-8529-b136ffe1eb82]".
SESSION_ID = re.compile(r"\[[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\]")

# Dev's release in its `version()` text, such as "PostgreSQL 17.12 (sqlmetric dev 0.45.0)", which
# the corpus records as "(sqlmetric dev <release>)" so a release changes no recorded answer.
DEV_RELEASE = re.compile(r"\(sqlmetric dev \d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?\)")

# The column such an alias names.
NUMBERED_COLUMN = re.compile(r"^substring\d+$")


# How the query log's protocol steps sent a statement; a statement only parsed was described.
STEPS = {"simple": SIMPLE, "execute": EXECUTE, "parse": DESCRIBE}


def load_corpus(path: Path) -> list[RecordedQuery]:
    """Every `[[query]]` in the corpus at `path`, with the outcome it records for dev."""
    queries = []
    for entry in tomllib.loads(path.read_text(encoding="utf-8"))["query"]:
        if entry["dev"] == "answers" and "dev_row_count" in entry:
            outcome = Outcome(
                columns=tuple(entry["dev_columns"]),
                row_count=entry["dev_row_count"],
                rows_digest=entry["dev_rows_sha256"],
            )
        elif entry["dev"] == "answers":
            outcome = Outcome(
                columns=tuple(entry["dev_columns"]),
                rows=tuple(tuple(row) for row in entry["dev_rows"]),
            )
        else:
            outcome = Outcome(error=entry["dev_error"], message=entry["dev_message"])
        params = tuple(entry.get("params", ()))
        queries.append(
            RecordedQuery(entry["name"], entry["flow"], entry["sql"].strip(), outcome, params)
        )
    return queries


def logged_statements(lines: list[str]) -> list[Statement]:
    """Each distinct statement a `sqlmetric dev --log-queries` file holds, in the order first sent.
    A prepared statement is logged when it is parsed and again with its parameters when it runs;
    one only parsed, such as one dev refused to parse or one pgjdbc only described, is taken from
    its parse."""
    entries = [json.loads(line) for line in lines if line.strip()]
    executed = {entry.get("sql") for entry in entries if entry.get("protocol") == "execute"}
    statements: dict[Statement, None] = {}
    for entry in entries:
        protocol, sql = entry.get("protocol"), entry.get("sql")
        if not sql or (protocol == "parse" and sql in executed):
            continue
        if protocol in STEPS:
            params = tuple(entry.get("params") or ())
            statements.setdefault(Statement(sql, params, STEPS[protocol]), None)
    return list(statements)


def statement_key(sql: str) -> str:
    """`sql` with its whitespace collapsed, Metabase's numbered aliases unnumbered and its session
    ids removed, so a statement matches its recording when only those differ."""
    return SESSION_ID.sub("[session]", NUMBERED_ALIAS.sub('"substring"', " ".join(sql.split())))


def counted(outcome: Outcome, recorded: Outcome) -> Outcome:
    """`outcome` as only its columns, Metabase's numbered aliases unnumbered, how many rows it
    holds and their digest when `recorded` records only those, such as a table's first 2000 rows."""
    if recorded.row_count is None or outcome.error is not None:
        return outcome
    columns = tuple(NUMBERED_COLUMN.sub("substring", column) for column in outcome.columns)
    if outcome.row_count is not None:
        return Outcome(columns, row_count=outcome.row_count, rows_digest=outcome.rows_digest)
    return Outcome(columns, row_count=len(outcome.rows), rows_digest=rows_digest(outcome.rows))


def rows_digest(rows: tuple[tuple[str, ...], ...]) -> str:
    """The SHA-256 the corpus records as `dev_rows_sha256` for `rows`, in their order: each value's
    text followed by U+001F, each row followed by U+001E."""
    text = "".join("".join(value + "\x1f" for value in row) + "\x1e" for row in rows)
    return hashlib.sha256(text.encode()).hexdigest()


def without_release(outcome: Outcome) -> Outcome:
    """`outcome` with dev's release in its rows written as the corpus records it."""
    rows = tuple(
        tuple(DEV_RELEASE.sub("(sqlmetric dev <release>)", value) for value in row)
        for row in outcome.rows
    )
    return dataclasses.replace(outcome, rows=rows)


def in_order(outcome: Outcome, sql: str) -> Outcome:
    """`outcome` with its rows sorted, unless `sql` holds ORDER BY and so sets their order."""
    if "ORDER BY" in " ".join(sql.split()).upper():
        return outcome
    return dataclasses.replace(outcome, rows=tuple(sorted(outcome.rows)))


def judged_statements(corpus: list[RecordedQuery], logged: list[Statement]) -> list[Statement]:
    """The statements a run is judged by: each one `logged`, then the statement of each `corpus`
    entry of a tool the check does not drive, sent as recorded, since no run sends those."""
    recorded = [
        Statement(query.sql, query.params, EXECUTE if query.params else SIMPLE)
        for query in corpus
        if not query.name.startswith(DRIVEN_ENTRIES)
    ]
    return [*logged, *recorded]


def compared(corpus: list[RecordedQuery], replayed: dict[Statement, Outcome]) -> Report:
    """The failures of a run whose statements dev met with `replayed`, each replayed with the
    parameters it was sent with: a recorded statement whose outcome changed, a recorded one the
    run did not send, or one the corpus does not list. A run's statements are judged by a replay
    after it, since the query log records no outcome."""
    recorded = {(statement_key(query.sql), query.params): query for query in corpus}
    failures: list[str] = []
    sent: set[str] = set()
    for statement, outcome in replayed.items():
        query = recorded.get((statement_key(statement.sql), statement.params))
        if query is not None:
            sent.add(query.name)
            before = counted(in_order(query.outcome, query.sql), query.outcome)
            after = counted(in_order(without_release(outcome), statement.sql), query.outcome)
            if before != after:
                failures.append(changed(query, before, after, statement.sql))
        elif outcome.error is not None:
            failures.append(
                f"a statement bi_flows.toml does not list, which dev refuses with {outcome.error}: "
                f"{outcome.message}\n{shown(statement)}"
            )
        else:
            failures.append(
                f"a statement bi_flows.toml does not list, which dev answers with "
                f"{len(outcome.rows)} rows:\n{shown(statement)}"
            )
    failures += [
        f"{query.name} ({query.flow}) was not sent in this run: the tool no longer sends the "
        f"statement bi_flows.toml records for it\n{shown(Statement(query.sql))}"
        for query in corpus
        if query.name not in sent
    ]
    return Report(tuple(failures))


def changed(query: RecordedQuery, before: Outcome, after: Outcome, sql: str) -> str:
    """The failure for `query`, whose recorded outcome `before` dev now meets with `after`."""
    diff = difflib.unified_diff(
        described(before), described(after), "recorded in bi_flows.toml", "dev now", lineterm=""
    )
    return f"{query.name} ({query.flow}) changed its outcome:\n" + "\n".join(
        [*diff, shown(Statement(sql))]
    )


def described(outcome: Outcome) -> list[str]:
    """`outcome` as lines: the refusal, or the columns and then each row."""
    if outcome.error is not None:
        return [f"fails with {outcome.error}" + (f": {outcome.message}" if outcome.message else "")]
    if outcome.row_count is not None:
        return [
            "answers " + " | ".join(outcome.columns),
            f"{outcome.row_count} rows with digest {outcome.rows_digest}",
        ]
    return ["answers " + " | ".join(outcome.columns), *(" | ".join(row) for row in outcome.rows)]


def shown(statement: Statement) -> str:
    """`statement`'s SQL on one indented line, then its parameters when it has any."""
    params = f"\n    with parameters {list(statement.params)}" if statement.params else ""
    return "    " + " ".join(statement.sql.split()) + params
