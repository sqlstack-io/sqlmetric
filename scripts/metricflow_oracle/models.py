"""MetricFlow oracle models."""

from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class OracleQuery:
    """One metric query, asked of MetricFlow and later of sqlmetric with the same names."""

    name: str
    description: str
    metrics: tuple[str, ...]
    group_by: tuple[str, ...]
    where: tuple[str, ...] = ()
    start_time: str | None = None
    end_time: str | None = None
    saved_query: str | None = None

    @property
    def columns(self) -> tuple[str, ...]:
        """The result's columns: the group-bys, then the metrics, each in the order written."""
        return (*self.group_by, *self.metrics)
