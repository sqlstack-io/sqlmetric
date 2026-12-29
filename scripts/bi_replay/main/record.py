"""`record_corpus`: replays cubesql's BI queries on PostgreSQL and records the corpus."""

from __future__ import annotations

import subprocess
from pathlib import Path

import psycopg

from scripts.bi_replay._helpers.corpus import corpus_text, load_corpus
from scripts.bi_replay._helpers.cubesql import cubesql_queries
from scripts.bi_replay._helpers.postgres import postgres_columns
from scripts.bi_replay.models import ANSWERS, FAILS, OTHER_COLUMNS, ReplayQuery

HEADER = """\
Queries BI tools send over the PostgreSQL protocol, from the introspection tests of Cube's
cubesql (https://github.com/cube-js/cube, Apache License 2.0) at {revision}, with the columns
PostgreSQL {version} answers each with. `dev` records what sqlmetric dev does with each query:
answers it with PostgreSQL's column names ("same columns") or others ("other columns"), answers
one PostgreSQL refuses ("answers"), or fails with the SQLSTATE `dev_error` and the message
`dev_message`, beside the SQLSTATE PostgreSQL refuses it with, `postgres_error`. Where the two
SQLSTATEs differ, `fault` names the open fault. A driver test replays every query on dev and fails
when an outcome, SQLSTATE or message changes; update
`dev` when a change makes it better.
Record the queries again with `make bi-replay CUBE=<cube checkout> POSTGRES=<conninfo>`."""


def record_corpus(checkout: Path, conninfo: str, corpus: Path, check: bool) -> list[str]:
    """Writes `corpus` from `checkout` and the PostgreSQL at `conninfo`, keeping each query's
    recorded `dev`; with `check`, writes nothing and returns how the corpus differs instead."""
    recorded = {query.name: query for query in load_corpus(corpus)}
    revision = subprocess.run(
        ["git", "-C", str(checkout), "rev-parse", "--short=12", "HEAD"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    queries: list[ReplayQuery] = []
    with psycopg.connect(conninfo) as connection:
        version = str(connection.info.server_version // 10000)
        for name, sql in cubesql_queries(checkout):
            columns = postgres_columns(connection, sql)
            dev = kept_outcome(recorded.get(name), columns)
            kept = recorded.get(name) if dev == FAILS else None
            queries.append(
                ReplayQuery(
                    name,
                    sql,
                    columns,
                    dev,
                    dev_error=kept.dev_error if kept else None,
                    dev_message=kept.dev_message if kept else None,
                    postgres_error=kept.postgres_error if kept else None,
                    fault=kept.fault if kept else None,
                )
            )
    text = corpus_text(HEADER.format(revision=revision, version=version), queries)
    if not check:
        corpus.write_text(text, encoding="utf-8")
        return []
    if corpus.is_file() and corpus.read_text(encoding="utf-8") == text:
        return []
    current = {query.name: query for query in queries}
    differing = [name for name in current if recorded.get(name) != current[name]]
    stale = [f"{name} (no longer in cubesql)" for name in recorded if name not in current]
    return differing + stale or ["the corpus header"]


def kept_outcome(recorded: ReplayQuery | None, columns: tuple[str, ...] | None) -> str:
    """The `dev` outcome to keep for a query: its recorded one while it still fits whether
    PostgreSQL answers it, and otherwise the closest that does, for the driver test to correct."""
    if recorded is None or recorded.dev == FAILS:
        return FAILS
    if columns is None:
        return ANSWERS
    if recorded.dev == ANSWERS:
        return OTHER_COLUMNS
    return recorded.dev if columns == recorded.postgres_columns else OTHER_COLUMNS
