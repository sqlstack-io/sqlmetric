"""BI flow models."""

from __future__ import annotations

from dataclasses import dataclass, field

# How the corpus and the replay write a NULL, as PostgreSQL's COPY text format does.
NULL = "\\N"


@dataclass(frozen=True)
class Statement:
    """A statement a tool sent, with the parameters it bound when it sent it as a prepared
    statement (`extended`) rather than as a simple query."""

    sql: str
    params: tuple[str | None, ...] = ()
    extended: bool = False


@dataclass(frozen=True)
class Outcome:
    """What dev does with a statement: answers it with `columns` and `rows` as text, or refuses it
    with the SQLSTATE `error`. The message is shown but not compared."""

    columns: tuple[str, ...] = ()
    rows: tuple[tuple[str, ...], ...] = ()
    error: str | None = None
    message: str = field(default="", compare=False)


@dataclass(frozen=True)
class RecordedQuery:
    """A statement in tests/replay/bi_flows.toml, the flow that sent it and dev's outcome."""

    name: str
    flow: str
    sql: str
    outcome: Outcome


@dataclass(frozen=True)
class Report:
    """What a run's statements show against the corpus: failures fail the job, notices do not."""

    failures: tuple[str, ...]
    notices: tuple[str, ...]
