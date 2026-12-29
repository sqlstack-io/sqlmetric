"""Test types for the BI flows check."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from scripts.bi_flows.models import Outcome, Statement


@dataclass(frozen=True)
class ComparedTestCase:
    description: str
    replayed: dict[Statement, Outcome]
    expected_failures: tuple[str, ...]
    expected_notices: tuple[str, ...]
    unreplayed: tuple[Statement, ...] = ()


@dataclass(frozen=True)
class LoggedStatementsTestCase:
    description: str
    lines: list[str]
    expected_statements: list[Statement]


@dataclass(frozen=True)
class RequestsTestCase:
    description: str
    statement: Statement
    expected_kinds: list[bytes]


@dataclass(frozen=True)
class AnsweredTestCase:
    description: str
    answered: bool
    expected: bool


@dataclass(frozen=True)
class FieldsTestCase:
    description: str
    fields: list[dict[str, Any]]
    differs: bool
