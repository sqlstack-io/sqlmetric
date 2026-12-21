"""Test types for the BI query-replay recorder."""

from __future__ import annotations

from dataclasses import dataclass

from scripts.bi_replay.models import ReplayQuery


@dataclass(frozen=True)
class RustStringTestCase:
    description: str
    expression: str
    expected_sql: str | None


@dataclass(frozen=True)
class CorpusFileTestCase:
    description: str
    text: str
    expected_error: str


@dataclass(frozen=True)
class KeptOutcomeTestCase:
    description: str
    recorded: ReplayQuery | None
    postgres_columns: tuple[str, ...] | None
    expected_dev: str
