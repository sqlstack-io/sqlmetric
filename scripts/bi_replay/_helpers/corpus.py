"""The replay corpus: `[[query]]` entries in a TOML file, read and written."""

from __future__ import annotations

import json
import tomllib
from pathlib import Path

from scripts.bi_replay.models import (
    ANSWERS,
    FAILS,
    OTHER_COLUMNS,
    OUTCOMES,
    SAME_COLUMNS,
    ReplayQuery,
)

KEYS = frozenset(
    {
        "name",
        "dev",
        "dev_error",
        "dev_message",
        "postgres_error",
        "fault",
        "postgres_columns",
        "sql",
    }
)
REFUSAL_KEYS = ("dev_error", "dev_message", "postgres_error", "fault")


def load_corpus(path: Path) -> list[ReplayQuery]:
    """The queries in `path`, in file order, each without the line break the corpus closes its
    sql after; a malformed entry raises ValueError naming it."""
    if not path.is_file():
        return []
    entries = tomllib.loads(path.read_text(encoding="utf-8")).get("query", [])
    return [parse_query(index, entry) for index, entry in enumerate(entries, start=1)]


def parse_query(index: int, entry: dict[str, object]) -> ReplayQuery:
    """Entry `index` as a query."""
    name = entry.get("name")
    where = f"query {name!r}" if isinstance(name, str) else f"query {index}"
    unknown = sorted(set(entry) - KEYS)
    if unknown:
        raise ValueError(f"{where} has unknown keys {', '.join(unknown)}")
    sql = entry.get("sql")
    dev = entry.get("dev")
    columns = entry.get("postgres_columns")
    if not isinstance(name, str) or not isinstance(sql, str):
        raise ValueError(f"{where} needs a name and its sql")
    if columns is not None and (
        not isinstance(columns, list) or not all(isinstance(item, str) for item in columns)
    ):
        raise ValueError(f"{where}: postgres_columns must be a list of strings")
    if dev not in OUTCOMES:
        raise ValueError(f"{where}: dev must be one of {', '.join(OUTCOMES)}")
    allowed = (ANSWERS, FAILS) if columns is None else (SAME_COLUMNS, OTHER_COLUMNS, FAILS)
    if dev not in allowed:
        raise ValueError(
            f"{where}: dev is {dev!r}, which needs postgres_columns to be the other way"
        )
    refusal = [entry.get(key) for key in REFUSAL_KEYS]
    texts = [value for value in refusal if isinstance(value, str)]
    if len(texts) != sum(value is not None for value in refusal):
        raise ValueError(f"{where}: {', '.join(REFUSAL_KEYS)} must be strings")
    dev_error, dev_message, postgres_error, fault = (
        value if isinstance(value, str) else None for value in refusal
    )
    return ReplayQuery(
        name=name,
        sql=sql.removesuffix("\n"),
        postgres_columns=None if columns is None else tuple(columns),
        dev=str(dev),
        dev_error=dev_error,
        dev_message=dev_message,
        postgres_error=postgres_error,
        fault=fault,
    )


def corpus_text(header: str, queries: list[ReplayQuery]) -> str:
    """`queries` as the corpus file, after `header`, each line of which becomes a comment."""
    lines: list[str] = [f"# {line}".rstrip() for line in header.splitlines()]
    for query in queries:
        lines += [
            "",
            "[[query]]",
            f"name = {json.dumps(query.name)}",
            f"dev = {json.dumps(query.dev)}",
        ]
        refusal = (query.dev_error, query.dev_message, query.postgres_error, query.fault)
        lines += [
            f"{key} = {json.dumps(value)}"
            for key, value in zip(REFUSAL_KEYS, refusal, strict=True)
            if value
        ]
        if query.postgres_columns is not None:
            names = ", ".join(
                json.dumps(name, ensure_ascii=False) for name in query.postgres_columns
            )
            lines.append(f"postgres_columns = [{names}]")
        if "'''" in query.sql:
            raise ValueError(
                f"query {query.name!r}: its sql holds ''', which the corpus cannot quote"
            )
        lines += ["sql = '''", query.sql, "'''"]
    return "\n".join(lines) + "\n"
