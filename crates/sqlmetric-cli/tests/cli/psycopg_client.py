"""Asks sqlmetric dev what Superset asks through SQLAlchemy and psycopg, and prints each answer as
CSV with every field quoted, as the Rust tests print the rows they read.

Usage: `python psycopg_client.py <port> <step> [arguments]`, where the step is `tables`,
`columns <table>`, `query <sql>`, `prepared <sql> <text parameter>...`, `decimal <sql> <value>` or
`integer <sql> <value>`, which bind one typed parameter, `named <implementation> <sql>`, which
reads `sql` through a named (server-side) cursor with psycopg's `binary` or `python`
implementation, `refused <sql> <text parameter>...`,
which prints the SQLSTATE and message the statement is refused with, or `pipeline <sql>...`, which
sends the statements in one extended-protocol pipeline ended by one Sync and prints each one's
command tag, or the SQLSTATE and message the pipeline is refused with.
"""

from __future__ import annotations

import os
import subprocess
import sys
from collections.abc import Iterable, Sequence
from decimal import Decimal
from typing import LiteralString, cast

import psycopg
from sqlalchemy import create_engine, inspect


def main(arguments: Sequence[str]) -> None:
    port, step, *rest = arguments
    if step == "prepared":
        print_rows(*prepared(port, rest[0], rest[1:]))
        return
    if step in ("decimal", "integer"):
        value: object = Decimal(rest[1]) if step == "decimal" else int(rest[1])
        print_rows(*prepared(port, rest[0], [value]))
        return
    if step == "refused":
        try:
            prepared(port, rest[0], rest[1:])
        except psycopg.Error as error:
            print_rows(["code", "message"], [[error.sqlstate, error.diag.message_primary]])
            return
        raise SystemExit(f"{rest[0]} was answered")
    if step == "named":
        implementation, sql = rest
        environment = {**os.environ, "PSYCOPG_IMPL": implementation}
        child = [sys.executable, __file__, port, "named-in", sql]
        sys.stdout.write(
            subprocess.run(
                child, env=environment, check=True, stdout=subprocess.PIPE, text=True
            ).stdout
        )
        return
    if step == "named-in":
        print_rows(*named(port, rest[0]))
        return
    if step == "pipeline":
        print_rows(["outcome"], ([outcome] for outcome in pipelined(port, rest)))
        return
    engine = create_engine(f"postgresql+psycopg://analyst@127.0.0.1:{port}/sqlmetric")
    try:
        catalog = inspect(engine)
        if step == "tables":
            names = catalog.get_table_names(schema="public") + catalog.get_view_names("public")
            print_rows(["table_name"], ([name] for name in sorted(names)))
        elif step == "columns":
            columns = catalog.get_columns(rest[0], schema="public")
            print_rows(["name", "type"], ([column["name"], column["type"]] for column in columns))
        elif step == "query":
            with engine.connect() as connection:
                result = connection.exec_driver_sql(rest[0])
                print_rows(list(result.keys()), result)
        else:
            raise ValueError(f"unknown step {step}")
    finally:
        engine.dispose()


def prepared(
    port: str, sql: str, parameters: Sequence[object]
) -> tuple[list[str], list[tuple[object, ...]]]:
    """The labels and rows of `sql` with each `%s` bound server-side over the extended protocol."""

    url = f"host=127.0.0.1 port={port} dbname=sqlmetric user=analyst sslmode=disable"
    with psycopg.connect(url) as connection, connection.cursor() as cursor:
        cursor.execute(cast(LiteralString, sql), list(parameters), prepare=True)
        labels = [column.name for column in cursor.description or []]
        return labels, cursor.fetchall()


def named(port: str, sql: str) -> tuple[list[str], list[tuple[object, ...]]]:
    """The labels and rows of `sql` read through a named cursor: psycopg declares it, describes its
    portal and fetches it in batches of two rows."""

    url = f"host=127.0.0.1 port={port} dbname=sqlmetric user=analyst sslmode=disable"
    with psycopg.connect(url) as connection, connection.cursor(name="rows") as cursor:
        cursor.itersize = 2
        cursor.execute(cast(LiteralString, sql))
        labels = [column.name for column in cursor.description or []]
        return labels, list(cursor)


def pipelined(port: str, statements: Sequence[str]) -> list[str]:
    """The command tag of each of `statements`, sent in one pipeline ended by one Sync; when the
    server refuses one, the SQLSTATE and message it is refused with alone."""
    url = f"host=127.0.0.1 port={port} dbname=sqlmetric user=analyst sslmode=disable"
    with psycopg.connect(url, autocommit=True) as connection:
        try:
            with connection.pipeline() as pipeline:
                cursors = [connection.execute(cast(LiteralString, sql)) for sql in statements]
                pipeline.sync()
                return [cursor.statusmessage or "" for cursor in cursors]
        except psycopg.Error as error:
            return [f"{error.sqlstate}: {error.diag.message_primary}"]


def print_rows(labels: Sequence[str], rows: Iterable[Sequence[object]]) -> None:
    """A header line, then one line per row; NULL is an empty field."""

    sys.stdout.write(line(labels))
    for row in rows:
        sys.stdout.write(line(row))


def line(fields: Sequence[object]) -> str:
    return ",".join("" if value is None else quoted(str(value)) for value in fields) + "\n"


def quoted(text: str) -> str:
    return '"' + text.replace('"', '""') + '"'


if __name__ == "__main__":
    main(sys.argv[1:])
