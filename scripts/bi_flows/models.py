"""BI flow models."""

from __future__ import annotations

from dataclasses import dataclass, field

# How the corpus and the replay write a NULL, as PostgreSQL's COPY text format does.
NULL = "\\N"


# How a tool sent a statement: as a simple query, as a prepared statement it ran, or as one it
# only prepared and described, as pgjdbc does to read a statement's parameters and columns.
SIMPLE = "simple"
EXECUTE = "execute"
DESCRIBE = "describe"


@dataclass(frozen=True)
class Statement:
    """A statement a tool sent, how it sent it, and the parameters it bound when it ran it as a
    prepared statement."""

    sql: str
    params: tuple[str | None, ...] = ()
    step: str = SIMPLE


@dataclass(frozen=True)
class Outcome:
    """What dev does with a statement: answers it with `columns` and `rows` as text, or only
    `row_count` rows with the digest `rows_digest` when the corpus records only those, or refuses it
    with the SQLSTATE `error`. The message is shown but not compared."""

    columns: tuple[str, ...] = ()
    rows: tuple[tuple[str, ...], ...] = ()
    error: str | None = None
    message: str = field(default="", compare=False)
    row_count: int | None = None
    rows_digest: str | None = None


@dataclass(frozen=True)
class RecordedQuery:
    """A statement in tests/replay/bi_flows.toml, the flow that sent it, the parameters it was
    bound with when sent as a prepared statement, and dev's outcome."""

    name: str
    flow: str
    sql: str
    outcome: Outcome
    params: tuple[str | None, ...] = ()


@dataclass(frozen=True)
class Report:
    """What a run's statements show against the corpus: each failure fails the job."""

    failures: tuple[str, ...]
