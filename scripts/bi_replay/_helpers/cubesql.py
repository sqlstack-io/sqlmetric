"""The queries cubesql's introspection tests send: each snapshot header records its SQL."""

from __future__ import annotations

import json
import re
from pathlib import Path

SNAPSHOTS = "rust/cubesql/cubesql/src/compile/test/snapshots"
PREFIX = "cubesql__compile__test__test_introspection__"
EXPRESSION = re.compile(r"^expression: (\".*\")$", re.MULTILINE | re.DOTALL)
CALL = re.compile(r"execute_query\(\s*(r#*)?\"")
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", '"': '"', "'": "'", "\\": "\\"}


def cubesql_queries(checkout: Path) -> list[tuple[str, str]]:
    """Each introspection test's name and the SQL it sends over the PostgreSQL protocol, by name."""
    queries: list[tuple[str, str]] = []
    for snapshot in sorted((checkout / SNAPSHOTS).glob(f"{PREFIX}*.snap")):
        header = snapshot.read_text(encoding="utf-8").split("\n---\n", 1)[0]
        found = EXPRESSION.search(header)
        if found is None:
            continue
        expression = json.loads(found.group(1))
        sql = rust_string(expression)
        if "DatabaseProtocol::PostgreSQL" in expression and sql:
            name = snapshot.name.removeprefix(PREFIX).removesuffix(".snap")
            queries.append((name, sql.strip()))
    return queries


def rust_string(expression: str) -> str | None:
    """The value of the string literal, raw or not, `execute_query(` is called with."""
    call = CALL.search(expression)
    if call is None:
        return None
    start = call.end()
    if call.group(1):
        return expression[start : expression.find('"' + call.group(1)[1:], start)]
    text: list[str] = []
    index = start
    while index < len(expression) and expression[index] != '"':
        if expression[index] != "\\":
            text.append(expression[index])
            index += 1
        elif expression[index + 1] == "\n":
            index += 2
            while index < len(expression) and expression[index] in " \t":
                index += 1
        else:
            text.append(ESCAPES[expression[index + 1]])
            index += 2
    return "".join(text)
