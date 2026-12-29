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


@dataclass(frozen=True)
class ReplayQuery:
    """A query a BI tool sends, the columns PostgreSQL answers it with and what dev does; for a
    query dev fails, the SQLSTATE and message dev refuses it with, the SQLSTATE PostgreSQL refuses
    it with and the open fault, if the two differ."""

    name: str
    sql: str
    postgres_columns: tuple[str, ...] | None
    dev: str
    dev_error: str | None = None
    dev_message: str | None = None
    postgres_error: str | None = None
    fault: str | None = None


@dataclass(frozen=True)
class DifferentialQuery:
    """A query, PostgreSQL's answer to it as column types and text, or the SQLSTATE it refuses it
    with, what dev does with it, and, for a query dev answers otherwise, the rows dev answers when
    the corpus pins them, with dev's columns and column types."""

    name: str
    sql: str
    postgres_columns: tuple[str, ...] | None
    postgres_types: tuple[str, ...] | None
    postgres_rows: tuple[tuple[str, ...], ...] | None
    postgres_error: str | None
    dev: str
    dev_answer: tuple[tuple[str, ...], tuple[str, ...], tuple[tuple[str, ...], ...]] | None = None
