"""`record_differential`: records PostgreSQL's answers to the differential corpus's queries."""

from __future__ import annotations

from pathlib import Path

import psycopg

from scripts.bi_replay._helpers.differential import differential_text, load_differential
from scripts.bi_replay._helpers.postgres import SESSION, postgres_answer, type_names
from scripts.bi_replay.models import (
    ANSWERS,
    FAILS,
    OTHER_ROWS,
    SAME_ERROR,
    DifferentialQuery,
)


def record_differential(conninfo: str, corpus: Path, check: bool) -> list[str]:
    """Records into `corpus` the PostgreSQL at `conninfo`'s answer to each of its queries,
    keeping each query's `dev` while it still fits; with `check`, writes nothing and returns the
    names of the queries whose recorded answer differs instead."""
    header, recorded = load_differential(corpus)
    with psycopg.connect(conninfo, autocommit=True) as connection:
        for setting in SESSION:
            connection.execute(setting.encode("ascii"))
        names = type_names(connection)
        queries = [
            recorded_again(
                query,
                postgres_answer(connection, query.sql, names),
            )
            for query in recorded
        ]
    if check:
        return [old.name for old, new in zip(recorded, queries, strict=True) if old != new]
    corpus.write_text(differential_text(header, queries), encoding="utf-8")
    return []


def recorded_again(
    query: DifferentialQuery,
    answer: tuple[tuple[str, ...], tuple[str, ...], tuple[tuple[str, ...], ...]] | str,
) -> DifferentialQuery:
    """`query` with PostgreSQL's `answer`, and the `dev` outcome that still fits it: the recorded
    one while PostgreSQL answers as before, and otherwise the closest that fits, for the replay
    test to correct: a query dev refused with PostgreSQL's old SQLSTATE now fails."""
    columns, types, rows, error = (
        (None, None, None, answer) if isinstance(answer, str) else (*answer, None)
    )
    unchanged = (columns, types, rows, error) == (
        query.postgres_columns,
        query.postgres_types,
        query.postgres_rows,
        query.postgres_error,
    )
    never_recorded = query.postgres_columns is None and query.postgres_error is None
    dev = (
        FAILS
        if never_recorded
        else query.dev
        if unchanged or query.dev == FAILS
        else FAILS
        if query.dev == SAME_ERROR
        else ANSWERS
        if error is not None
        else OTHER_ROWS
    )
    kept = query.dev_answer if dev == query.dev else None
    return DifferentialQuery(query.name, query.sql, columns, types, rows, error, dev, kept)
