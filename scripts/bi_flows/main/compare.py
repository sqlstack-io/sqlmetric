"""`compare_flows`: replays a run's logged statements on dev and compares them with the corpus."""

from __future__ import annotations

from pathlib import Path

from scripts.bi_flows._helpers.corpus import (
    compared,
    judged_statements,
    load_corpus,
    logged_statements,
)
from scripts.bi_flows._helpers.wire import replayed_outcome


def compare_flows(log: Path, corpus: Path, host: str, port: int) -> int:
    """Print how the statements in `log`, each replayed on dev with the parameters it was sent
    with, and those of `corpus`'s entries of tools the check does not drive differ from `corpus`;
    1 when a recorded statement's outcome changed or was not sent, or a statement the corpus does
    not list was sent."""
    statements = logged_statements(log.read_text(encoding="utf-8").splitlines())
    if not statements:
        print(f"{log} holds no statements: the tools sent dev nothing")
        return 1
    queries = load_corpus(corpus)
    replayed = {
        statement: replayed_outcome(host, port, statement)
        for statement in judged_statements(queries, statements)
    }
    report = compared(queries, replayed)
    print(f"{len(statements)} distinct statements in {log}")
    for failure in report.failures:
        print(f"\nFAIL: {failure}")
    print(f"\n::notice title=BI flows::{len(report.failures)} failures against {corpus.name}")
    if report.failures:
        print(
            "Update tests/replay/bi_flows.toml when a change is intended: its header says how to "
            "record a statement again."
        )
    return 1 if report.failures else 0
