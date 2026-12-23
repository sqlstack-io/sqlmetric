"""The columns, their types, and the rows as text, PostgreSQL answers a query with."""

from __future__ import annotations

import psycopg
from psycopg import pq

from scripts.bi_replay.models import NULL

# The session settings the differential corpus is recorded under, set after connecting so they
# override the server's defaults and the recorder's PGTZ and PGDATESTYLE: those sqlmetric dev
# answers with.
SESSION = (
    "SET TimeZone = 'UTC'",
    "SET DateStyle = 'ISO, MDY'",
    "SET IntervalStyle = 'postgres'",
    "SET extra_float_digits = 1",
    "SET search_path = public",
)


# The results of a COPY, which libpq repeats until its data is read.
COPY = (pq.ExecStatus.COPY_OUT, pq.ExecStatus.COPY_IN, pq.ExecStatus.COPY_BOTH)


def postgres_columns(connection: psycopg.Connection, sql: str) -> tuple[str, ...] | None:
    """The names of the columns PostgreSQL answers `sql` with, or None when it refuses it."""
    try:
        with connection.cursor() as cursor:
            cursor.execute(sql.encode("utf-8"))
            return tuple(column.name for column in cursor.description or ())
    except psycopg.Error:
        return None
    finally:
        connection.rollback()


def type_names(connection: psycopg.Connection) -> dict[int, str]:
    """Each type's `typname` by its oid, as the PostgreSQL at `connection` names it."""
    with connection.cursor() as cursor:
        cursor.execute(b"SELECT oid::int8, typname::text FROM pg_catalog.pg_type")
        return {int(oid): str(name) for oid, name in cursor.fetchall()}


def postgres_answer(
    connection: psycopg.Connection, sql: str, names: dict[int, str]
) -> tuple[tuple[str, ...], tuple[str, ...], tuple[tuple[str, ...], ...]] | str:
    """The column names, column types and text rows PostgreSQL answers `sql` with as a simple
    query, each type as its `typname` in `names` followed by `:` and its type modifier when it
    has one and each NULL written as `\\N`, or the SQLSTATE it refuses it with; raises ValueError
    for a query that is not one statement returning rows."""
    connection.pgconn.send_query(sql.encode("utf-8"))
    results: list[pq.abc.PGresult] = []
    while (result := connection.pgconn.get_result()) is not None:
        if result.status in COPY:
            raise ValueError(f"{sql!r} copies data instead of returning rows")
        results.append(result)
    if len(results) != 1:
        raise ValueError(f"{sql!r} is not one statement")
    result = results[0]
    state = result.error_field(pq.DiagnosticField.SQLSTATE)
    if result.status == pq.ExecStatus.FATAL_ERROR and state:
        return state.decode("ascii")
    if result.status != pq.ExecStatus.TUPLES_OK:
        raise ValueError(f"{sql!r} returns no rows: {pq.ExecStatus(result.status).name}")
    columns = tuple(
        (result.fname(column) or b"").decode("utf-8") for column in range(result.nfields)
    )
    types = tuple(
        type_text(names[result.ftype(column)], result.fmod(column))
        for column in range(result.nfields)
    )
    rows = tuple(
        tuple(text_value(result.get_value(row, column)) for column in range(result.nfields))
        for row in range(result.ntuples)
    )
    return columns, types, rows


def type_text(name: str, modifier: int) -> str:
    """A column type as the corpus writes it: its `typname`, then `:` and its type modifier
    when it has one."""
    return name if modifier == -1 else f"{name}:{modifier}"


def text_value(value: bytes | None) -> str:
    """A value PostgreSQL sent as text, or the corpus's NULL."""
    return NULL if value is None else value.decode("utf-8")
