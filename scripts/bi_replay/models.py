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

# What `sqlmetric dev` does with a query PostgreSQL's own behaviour is recorded for: answers it
# with PostgreSQL's columns, column types and text rows, answers it otherwise, answers one
# PostgreSQL refuses, refuses one with PostgreSQL's SQLSTATE, or fails.
SAME_ROWS = "same rows"
OTHER_ROWS = "other rows"
SAME_ERROR = "same error"
ROW_OUTCOMES = (SAME_ROWS, OTHER_ROWS, ANSWERS, SAME_ERROR, FAILS)

# How the corpus writes a NULL, as PostgreSQL's COPY text format does.
NULL = "\\N"
# The corpus's mark for a condition PostgreSQL 17 holds true that only dev's fallback answers; the
# replay test writes the condition in its place, and PostgreSQL, which folds it, is asked `true`.
ON_THE_FALLBACK = "{on_the_fallback}"


@dataclass(frozen=True)
class ReplayQuery:
    """A query a BI tool sends, the columns PostgreSQL answers it with and what dev does."""

    name: str
    sql: str
    postgres_columns: tuple[str, ...] | None
    dev: str


@dataclass(frozen=True)
class DifferentialQuery:
    """A query, PostgreSQL's answer to it as column types and text, or the SQLSTATE it refuses it
    with, and what dev does with it."""

    name: str
    sql: str
    postgres_columns: tuple[str, ...] | None
    postgres_types: tuple[str, ...] | None
    postgres_rows: tuple[tuple[str, ...], ...] | None
    postgres_error: str | None
    dev: str
