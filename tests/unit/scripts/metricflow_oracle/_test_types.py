"""Test types for the MetricFlow oracle."""

from __future__ import annotations

from dataclasses import dataclass

from scripts.metricflow_oracle.models import OracleQuery


@dataclass(frozen=True)
class QueryFileTestCase:
    description: str
    text: str
    expected_error: str


@dataclass(frozen=True)
class ArgumentsTestCase:
    description: str
    query: OracleQuery
    expected_arguments: list[str]


@dataclass(frozen=True)
class CanonicalTestCase:
    description: str
    query: OracleQuery
    output: str
    expected_csv: str
