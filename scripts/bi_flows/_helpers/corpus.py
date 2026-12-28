"""The recorded corpus, the statements a run's query log holds, and how the two compare."""

from __future__ import annotations

import difflib
import json
import re
import tomllib
from pathlib import Path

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

# The column such an alias names.
NUMBERED_COLUMN = re.compile(r"^substring\d+$")

# A relation a statement names in the public schema, the schema and the relation each quoted or
# bare, such as "public"."sales", public."sales" or public.sales.
PUBLIC_RELATION = re.compile(r'(?:"public"|\bpublic)\.(?:"([^"]+)"|(\w+))', re.IGNORECASE)

# How the query log's protocol steps sent a statement; a statement only parsed was described.
STEPS = {"simple": SIMPLE, "execute": EXECUTE, "parse": DESCRIBE}


def load_corpus(path: Path) -> list[RecordedQuery]:
    """Every `[[query]]` in the corpus at `path`, with the outcome it records for dev."""
    queries = []
    for entry in tomllib.loads(path.read_text(encoding="utf-8"))["query"]:
        if entry["dev"] == "answers" and "dev_row_count" in entry:
            outcome = Outcome(columns=tuple(entry["dev_columns"]), row_count=entry["dev_row_count"])
        elif entry["dev"] == "answers":
            outcome = Outcome(
                columns=tuple(entry["dev_columns"]),
                rows=tuple(tuple(row) for row in entry["dev_rows"]),
            )
        else:
            outcome = Outcome(error=entry["dev_error"])
        queries.append(RecordedQuery(entry["name"], entry["flow"], entry["sql"].strip(), outcome))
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
    """`sql` with its whitespace collapsed and Metabase's numbered aliases unnumbered, so a
    statement matches its recording when only those differ."""
    return NUMBERED_ALIAS.sub('"substring"', " ".join(sql.split()))


def counted(outcome: Outcome, recorded: Outcome) -> Outcome:
    """`outcome` as only its columns, Metabase's numbered aliases unnumbered, and how many rows it
    holds when `recorded` records only how many, such as a table's first 2000 rows."""
    if recorded.row_count is None or outcome.error is not None:
        return outcome
    columns = tuple(NUMBERED_COLUMN.sub("substring", column) for column in outcome.columns)
    rows = len(outcome.rows) if outcome.row_count is None else outcome.row_count
    return Outcome(columns, row_count=rows)


def in_order(outcome: Outcome, sql: str) -> Outcome:
    """`outcome` with its rows sorted, unless `sql` holds ORDER BY and so sets their order."""
    if "ORDER BY" in " ".join(sql.split()).upper():
        return outcome
    return Outcome(
        outcome.columns,
        tuple(sorted(outcome.rows)),
        outcome.error,
        outcome.message,
        outcome.row_count,
    )


def compared(
    corpus: list[RecordedQuery],
    replayed: dict[Statement, Outcome],
    other_views: frozenset[str] = frozenset(),
    unreplayed: tuple[Statement, ...] = (),
) -> Report:
    """The failures and notices of a run whose statements dev met with `replayed`: a recorded
    statement whose outcome changed, a recorded one the run did not send, or a new one dev refuses,
    fails; a new one dev answers is a notice. The corpus records the flows on one view, so a
    statement naming any of `other_views`, such as a sync's sample of each view, is left out.
    `unreplayed` are statements sent with parameters, which are not replayed: the log records
    neither the parameters' types nor dev's outcome, and the corpus lists none of them."""
    recorded = {statement_key(query.sql): query for query in corpus}
    failures: list[str] = []
    notices: list[str] = []
    sent: set[str] = set()
    left_out = [statement for statement in replayed if named_views(statement.sql) & other_views]
    if left_out:
        notices.append(
            f"left out {len(left_out)} statements naming {', '.join(sorted(other_views))}, "
            "views the flows do not ask of"
        )
    if unreplayed:
        notices.append(
            f"not replayed: {len(unreplayed)} statements sent with parameters, whose types and "
            "outcome the log does not record:\n" + "\n".join(map(shown, unreplayed))
        )
    for statement, outcome in replayed.items():
        if statement in left_out:
            continue
        query = None if statement.params else recorded.get(statement_key(statement.sql))
        if query is not None:
            sent.add(query.name)
            before = counted(in_order(query.outcome, query.sql), query.outcome)
            after = counted(in_order(outcome, statement.sql), query.outcome)
            if before != after:
                failures.append(changed(query, before, after, statement.sql))
        elif outcome.error is not None:
            failures.append(
                f"a statement bi_flows.toml does not list, which dev refuses with {outcome.error}: "
                f"{outcome.message}\n{shown(statement)}"
            )
        else:
            notices.append(
                f"a statement bi_flows.toml does not list, which dev answers with "
                f"{len(outcome.rows)} rows:\n{shown(statement)}"
            )
    failures += [
        f"{query.name} ({query.flow}) was not sent in this run: the tool no longer sends the "
        f"statement bi_flows.toml records for it\n{shown(Statement(query.sql))}"
        for query in corpus
        if query.name not in sent
    ]
    return Report(tuple(failures), tuple(notices))


def named_views(sql: str) -> set[str]:
    """The relations `sql` names in the public schema."""
    return {quoted or bare for quoted, bare in PUBLIC_RELATION.findall(sql)}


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
        return ["answers " + " | ".join(outcome.columns), f"{outcome.row_count} rows"]
    return ["answers " + " | ".join(outcome.columns), *(" | ".join(row) for row in outcome.rows)]


def shown(statement: Statement) -> str:
    """`statement`'s SQL on one indented line, then its parameters when it has any."""
    params = f"\n    with parameters {list(statement.params)}" if statement.params else ""
    return "    " + " ".join(statement.sql.split()) + params
