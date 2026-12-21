"""BI query-replay models."""

from __future__ import annotations

from dataclasses import dataclass

# What `sqlmetric dev` does with a replayed query: answers it with PostgreSQL's column names,
# answers it with other names, answers one PostgreSQL itself refuses, or fails.
SAME_COLUMNS = "same columns"
OTHER_COLUMNS = "other columns"
ANSWERS = "answers"
FAILS = "fails"
OUTCOMES = (SAME_COLUMNS, OTHER_COLUMNS, ANSWERS, FAILS)


@dataclass(frozen=True)
class ReplayQuery:
    """A query a BI tool sends, the columns PostgreSQL answers it with and what dev does."""

    name: str
    sql: str
    postgres_columns: tuple[str, ...] | None
    dev: str
