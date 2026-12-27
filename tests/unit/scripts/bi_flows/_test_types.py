"""Test types for the BI flows check."""

from __future__ import annotations

from dataclasses import dataclass

from scripts.bi_flows.models import Outcome, Statement


@dataclass(frozen=True)
class ComparedTestCase:
    description: str
    replayed: dict[Statement, Outcome]
    expected_failures: tuple[str, ...]
    expected_notices: tuple[str, ...]


@dataclass(frozen=True)
class LoggedStatementsTestCase:
    description: str
    lines: list[str]
    expected_statements: list[Statement]
