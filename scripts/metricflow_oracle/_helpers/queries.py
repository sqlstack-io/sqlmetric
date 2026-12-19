"""The query table: `[[query]]` entries in a TOML file."""

from __future__ import annotations

import re
import tomllib
from pathlib import Path

from scripts.metricflow_oracle.models import OracleQuery

NAME = re.compile(r"^[a-z][a-z0-9_]*$")
KEYS = frozenset(
    {"name", "description", "metrics", "group_by", "where", "start_time", "end_time", "saved_query"}
)
SHAPING = ("where", "start_time", "end_time")


def load_queries(path: Path) -> list[OracleQuery]:
    """The queries in `path`, in file order; a malformed entry raises ValueError naming it."""
    entries = tomllib.loads(path.read_text(encoding="utf-8")).get("query", [])
    queries = [parse_query(index, entry) for index, entry in enumerate(entries, start=1)]
    names = [query.name for query in queries]
    duplicates = sorted({name for name in names if names.count(name) > 1})
    if duplicates:
        raise ValueError(f"{path}: query names {', '.join(duplicates)} are used more than once")
    return queries


def parse_query(index: int, entry: dict[str, object]) -> OracleQuery:
    """Entry `index` as a query."""
    name = entry.get("name")
    where = f"query {index}" if not isinstance(name, str) else f"query {name!r}"
    unknown = sorted(set(entry) - KEYS)
    if unknown:
        raise ValueError(f"{where} has unknown keys {', '.join(unknown)}")
    if not isinstance(name, str) or not NAME.match(name):
        raise ValueError(f"{where} needs a name of lower-case letters, digits and underscores")
    metrics = names_list(entry, "metrics", where)
    if not metrics:
        raise ValueError(f"{where} lists no metrics")
    saved_query = text(entry, "saved_query", where)
    if saved_query is not None and not NAME.match(saved_query):
        raise ValueError(
            f"{where} needs a saved_query of lower-case letters, digits and underscores"
        )
    shaped = [key for key in SHAPING if key in entry]
    if saved_query is not None and shaped:
        raise ValueError(f"{where} asks a saved query, which takes no {', '.join(shaped)}")
    return OracleQuery(
        name=name,
        description=text(entry, "description", where) or "",
        metrics=metrics,
        group_by=names_list(entry, "group_by", where),
        where=names_list(entry, "where", where),
        start_time=text(entry, "start_time", where),
        end_time=text(entry, "end_time", where),
        saved_query=saved_query,
    )


def names_list(entry: dict[str, object], key: str, where: str) -> tuple[str, ...]:
    """The list of strings at `key`, empty when absent."""
    value = entry.get(key, [])
    if not isinstance(value, list) or not all(isinstance(item, str) for item in value):
        raise ValueError(f"{where}: {key} must be a list of strings")
    return tuple(value)


def text(entry: dict[str, object], key: str, where: str) -> str | None:
    """The string at `key`, or None when absent."""
    value = entry.get(key)
    if value is not None and not isinstance(value, str):
        raise ValueError(f"{where}: {key} must be a string")
    return value
