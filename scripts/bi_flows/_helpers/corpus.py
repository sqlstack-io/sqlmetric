"""The recorded corpus, the statements a run's query log holds, and how the two compare."""

from __future__ import annotations

import difflib
import json
import re
import tomllib
from pathlib import Path

from scripts.bi_flows.models import Outcome, RecordedQuery, Report, Statement

# Metabase names each column its sync sample cuts with SUBSTRING after a counter that differs
# from run to run, such as "substring1569".
NUMBERED_ALIAS = re.compile(r'"substring\d+"')

# A relation a statement names in the public schema, quoted as Metabase quotes it or bare.
PUBLIC_RELATION = re.compile(r'"public"\."([^"]+)"|\bpublic\.(\w+)', re.IGNORECASE)

# The protocol steps the query log records a statement at.
STEPS = ("simple", "parse", "execute")


def load_corpus(path: Path) -> list[RecordedQuery]:
    """Every `[[query]]` in the corpus at `path`, with the outcome it records for dev."""
    queries = []
    for entry in tomllib.loads(path.read_text(encoding="utf-8"))["query"]:
        if entry["dev"] == "answers":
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
    one dev refuses to parse never runs, so a statement only ever parsed is taken from its parse."""
    entries = [json.loads(line) for line in lines if line.strip()]
    executed = {entry.get("sql") for entry in entries if entry.get("protocol") == "execute"}
    statements: dict[Statement, None] = {}
    for entry in entries:
        protocol, sql = entry.get("protocol"), entry.get("sql")
        if not sql or (protocol == "parse" and sql in executed):
            continue
        if protocol in STEPS:
            params = tuple(entry.get("params") or ())
            statements.setdefault(Statement(sql, params, protocol != "simple"), None)
    return list(statements)


def statement_key(sql: str) -> str:
    """`sql` with its whitespace collapsed and Metabase's numbered aliases unnumbered, so a
    statement matches its recording when only those differ."""
    return NUMBERED_ALIAS.sub('"substring"', " ".join(sql.split()))


def in_order(outcome: Outcome, sql: str) -> Outcome:
    """`outcome` with its rows sorted, unless `sql` holds ORDER BY and so sets their order."""
    if "ORDER BY" in " ".join(sql.split()).upper():
        return outcome
    return Outcome(outcome.columns, tuple(sorted(outcome.rows)), outcome.error, outcome.message)


def compared(
    corpus: list[RecordedQuery],
    replayed: dict[Statement, Outcome],
    other_views: frozenset[str] = frozenset(),
) -> Report:
    """The failures and notices of a run whose statements dev met with `replayed`: a recorded
    statement whose outcome changed, or a new one dev refuses, fails; a new one dev answers, or a
    recorded one the run did not send, is a notice. The corpus records the flows on one view, so
    a statement naming any of `other_views`, such as a sync's sample of each view, is left out."""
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
    for statement, outcome in replayed.items():
        if statement in left_out:
            continue
        query = None if statement.params else recorded.get(statement_key(statement.sql))
        if query is not None:
            sent.add(query.name)
            before = in_order(query.outcome, query.sql)
            after = in_order(outcome, statement.sql)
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
    notices += [
        f"{query.name} was not sent in this run ({query.flow})"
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
    return ["answers " + " | ".join(outcome.columns), *(" | ".join(row) for row in outcome.rows)]


def shown(statement: Statement) -> str:
    """`statement`'s SQL on one indented line, then its parameters when it has any."""
    params = f"\n    with parameters {list(statement.params)}" if statement.params else ""
    return "    " + " ".join(statement.sql.split()) + params
