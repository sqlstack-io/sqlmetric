"""`compare_flows`: replays a run's logged statements on dev and compares them with the corpus."""

from __future__ import annotations

from pathlib import Path

from scripts.bi_flows._helpers.corpus import compared, load_corpus, logged_statements
from scripts.bi_flows._helpers.wire import replayed_outcome
from scripts.bi_flows.constants import DRIVEN_ENTRIES, VIEW
from scripts.bi_flows.models import Statement

# The semantic views dev serves.
VIEWS = "SELECT table_name FROM information_schema.tables WHERE table_schema = 'public'"


def compare_flows(log: Path, corpus: Path, host: str, port: int) -> int:
    """Print how the statements in `log` and dev's outcome for each differ from `corpus`'s entries
    of the tools the check drives; 1 when a recorded statement's outcome changed or was not sent,
    or dev refuses a statement the corpus does not list. Statements sent with parameters are listed
    but not replayed."""
    statements = logged_statements(log.read_text(encoding="utf-8").splitlines())
    if not statements:
        print(f"{log} holds no statements: the tools sent dev nothing")
        return 1
    replayed = {
        statement: replayed_outcome(host, port, statement)
        for statement in statements
        if not statement.params
    }
    unreplayed = tuple(statement for statement in statements if statement.params)
    views = {row[0] for row in replayed_outcome(host, port, Statement(VIEWS)).rows}
    driven = [query for query in load_corpus(corpus) if query.name.startswith(DRIVEN_ENTRIES)]
    report = compared(driven, replayed, frozenset(views - {VIEW}), unreplayed)
    print(f"{len(statements)} distinct statements in {log}")
    for notice in report.notices:
        print(f"\nnotice: {notice}")
    for failure in report.failures:
        print(f"\nFAIL: {failure}")
    print(
        f"\n::notice title=BI flows::{len(report.notices)} notices, "
        f"{len(report.failures)} failures against {corpus.name}"
    )
    if report.failures:
        print(
            "Update tests/replay/bi_flows.toml when a change is intended: its header says how to "
            "record a statement again."
        )
    return 1 if report.failures else 0
