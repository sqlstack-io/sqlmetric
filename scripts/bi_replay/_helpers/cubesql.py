"""The queries cubesql's introspection tests send: each snapshot header records its SQL."""

from __future__ import annotations

import json
import re
from pathlib import Path

SNAPSHOTS = "rust/cubesql/cubesql/src/compile/test/snapshots"
PREFIX = "cubesql__compile__test__test_introspection__"
EXPRESSION = re.compile(r"^expression: (\".*\")$", re.MULTILINE | re.DOTALL)
CALL = re.compile(r"execute_query\(\s*(r#*)?\"")
WHITESPACE = " \t\n\r"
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
        try:
            sql = rust_string(expression)
        except ValueError as error:
            raise ValueError(f"{snapshot.name}: {error}") from error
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
        end = expression.find('"' + call.group(1)[1:], start)
        return None if end < 0 else expression[start:end]
    text: list[str] = []
    index = start
    while index < len(expression) and expression[index] != '"':
        if expression[index] != "\\":
            text.append(expression[index])
            index += 1
            continue
        escape = expression[index + 1 : index + 2]
        if escape == "\n":
            index += 2
            while index < len(expression) and expression[index] in WHITESPACE:
                index += 1
        elif escape == "x":
            text.append(chr(int(expression[index + 2 : index + 4], 16)))
            index += 4
        elif escape == "u":
            close = expression.index("}", index)
            text.append(chr(int(expression[index + 3 : close], 16)))
            index = close + 1
        elif escape in ESCAPES:
            text.append(ESCAPES[escape])
            index += 2
        else:
            raise ValueError(f"an escape cubesql's snapshots use that this cannot read: \\{escape}")
    return "".join(text)
