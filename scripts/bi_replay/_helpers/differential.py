"""The differential corpus: hand-written `[[query]]` entries with PostgreSQL's recorded answers."""

from __future__ import annotations

import itertools
import json
import re
import tomllib
from pathlib import Path

from scripts.bi_replay.models import (
    ANSWERS,
    FAILS,
    OTHER_ROWS,
    ROW_OUTCOMES,
    SAME_ERROR,
    SAME_ROWS,
    DifferentialQuery,
)

SQLSTATE = re.compile(r"[0-9A-Z]{5}")
CONTROL = re.compile(r"[\x00-\x08\x0b-\x1f\x7f]")
KEYS = frozenset(
    {
        "name",
        "dev",
        "dev_columns",
        "dev_types",
        "dev_rows",
        "postgres_columns",
        "postgres_types",
        "postgres_rows",
        "postgres_error",
        "sql",
    }
)


def load_differential(path: Path) -> tuple[str, list[DifferentialQuery]]:
    """The comment lines `path` opens with and its queries, in file order; a malformed entry
    raises ValueError naming it. An entry not yet recorded has no PostgreSQL answer or error."""
    text = path.read_text(encoding="utf-8")
    header = "\n".join(
        line.removeprefix("# ").removeprefix("#")
        for line in itertools.takewhile(lambda line: line.startswith("#"), text.splitlines())
    )
    entries = tomllib.loads(text).get("query", [])
    return header, [parse_entry(index, entry) for index, entry in enumerate(entries, start=1)]


def parse_entry(index: int, entry: dict[str, object]) -> DifferentialQuery:
    """Entry `index` as a query."""
    name = entry.get("name")
    where = f"query {name!r}" if isinstance(name, str) else f"query {index}"
    unknown = sorted(set(entry) - KEYS)
    if unknown:
        raise ValueError(f"{where} has unknown keys {', '.join(unknown)}")
    sql, dev, error = entry.get("sql"), entry.get("dev"), entry.get("postgres_error")
    if not isinstance(name, str) or not isinstance(sql, str):
        raise ValueError(f"{where} needs a name and its sql")
    if dev not in ROW_OUTCOMES:
        raise ValueError(f"{where}: dev must be one of {', '.join(ROW_OUTCOMES)}")
    columns = string_list(where, "postgres_columns", entry.get("postgres_columns"))
    types = string_list(where, "postgres_types", entry.get("postgres_types"))
    if (types is None) != (columns is None) or len(types or ()) != len(columns or ()):
        raise ValueError(f"{where}: postgres_types needs one type per column in postgres_columns")
    rows = entry.get("postgres_rows")
    if rows is not None and (not isinstance(rows, list) or columns is None):
        raise ValueError(f"{where}: postgres_rows must be a list of rows, after postgres_columns")
    parsed_rows = None if rows is None else tuple(strings(where, "a row", row) for row in rows)
    if parsed_rows is not None and any(len(row) != len(columns or ()) for row in parsed_rows):
        raise ValueError(f"{where}: each row needs one value per column")
    if error is not None and (
        not isinstance(error, str) or not SQLSTATE.fullmatch(error) or columns is not None
    ):
        raise ValueError(f"{where}: postgres_error is a SQLSTATE, recorded instead of an answer")
    if columns is not None and parsed_rows is None:
        raise ValueError(f"{where}: postgres_columns needs postgres_rows")
    allowed = (
        (SAME_ROWS, OTHER_ROWS, FAILS)
        if columns is not None
        else (ANSWERS, SAME_ERROR, FAILS)
        if error is not None
        else (FAILS,)
    )
    if dev not in allowed:
        raise ValueError(f"{where}: dev is {dev!r}, which PostgreSQL's recorded answer rules out")
    dev_answer = pinned_answer(where, entry)
    if dev_answer is not None and dev not in (ANSWERS, OTHER_ROWS):
        raise ValueError(f'{where}: dev\'s answer is pinned only for dev "answers" or "other rows"')
    return DifferentialQuery(
        name=name,
        sql=sql.removesuffix("\n"),
        postgres_columns=columns,
        postgres_types=types,
        postgres_rows=parsed_rows,
        postgres_error=error,
        dev=str(dev),
        dev_answer=dev_answer,
    )


def pinned_answer(
    where: str, entry: dict[str, object]
) -> tuple[tuple[str, ...], tuple[str, ...], tuple[tuple[str, ...], ...]] | None:
    """The columns, column types and rows `entry` pins dev's answer to, None when it pins none;
    a pin missing a part, or a type or row that does not fit the columns, raises ValueError."""
    parts = [entry.get(key) for key in ("dev_columns", "dev_types", "dev_rows")]
    if all(part is None for part in parts):
        return None
    if any(part is None for part in parts) or not isinstance(parts[2], list):
        raise ValueError(f"{where}: dev_columns, dev_types and dev_rows pin dev's answer together")
    columns = strings(where, "dev_columns", parts[0])
    types = strings(where, "dev_types", parts[1])
    rows = tuple(strings(where, "a row", row) for row in parts[2])
    if len(types) != len(columns) or any(len(row) != len(columns) for row in rows):
        raise ValueError(f"{where}: dev_types and each of dev_rows need one value per dev column")
    return columns, types, rows


def string_list(where: str, key: str, value: object) -> tuple[str, ...] | None:
    """`value` as a tuple of strings, None when absent; anything else raises ValueError."""
    return None if value is None else strings(where, key, value)


def strings(where: str, key: str, value: object) -> tuple[str, ...]:
    """`value` as a tuple of strings; anything else raises ValueError."""
    if not isinstance(value, list) or not all(isinstance(item, str) for item in value):
        raise ValueError(f"{where}: {key} must be a list of strings")
    return tuple(value)


def differential_text(header: str, queries: list[DifferentialQuery]) -> str:
    """`queries` as the corpus file, after `header`, each line of which becomes a comment."""
    lines: list[str] = [f"# {line}".rstrip() for line in header.splitlines()]
    for query in queries:
        lines += ["", "[[query]]", f"name = {quoted(query.name)}", f"dev = {quoted(query.dev)}"]
        if query.postgres_columns is not None:
            lines.append(f"postgres_columns = {inline(query.postgres_columns)}")
            lines.append(f"postgres_types = {inline(query.postgres_types or ())}")
            rows = ", ".join(inline(row) for row in query.postgres_rows or ())
            lines.append(f"postgres_rows = [{rows}]")
        if query.postgres_error is not None:
            lines.append(f"postgres_error = {quoted(query.postgres_error)}")
        if query.dev_answer is not None:
            columns, types, rows = query.dev_answer
            lines.append(f"dev_columns = {inline(columns)}")
            lines.append(f"dev_types = {inline(types)}")
            lines.append(f"dev_rows = [{', '.join(inline(row) for row in rows)}]")
        if "'''" in query.sql or CONTROL.search(query.sql):
            raise ValueError(
                f"query {query.name!r}: its sql holds ''' or a control character, which the "
                "corpus cannot quote"
            )
        lines += ["sql = '''", query.sql, "'''"]
    return "\n".join(lines) + "\n"


def quoted(text: str) -> str:
    """`text` as a TOML basic string, which may not hold a raw DEL."""
    return json.dumps(text, ensure_ascii=False).replace("\x7f", "\\u007f")


def inline(values: tuple[str, ...]) -> str:
    """`values` as a TOML inline array of strings."""
    return "[" + ", ".join(quoted(value) for value in values) + "]"
