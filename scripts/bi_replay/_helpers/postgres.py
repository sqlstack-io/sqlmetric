"""The columns PostgreSQL answers a query with."""

from __future__ import annotations

import psycopg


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
