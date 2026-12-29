"""SQLMetric: compile metric queries to SQL for your warehouse.

Load a project, describe its metrics and views, and compile a query to SQL in any dialect
SQLMetric writes. The library never runs a query: run the SQL on your own connection.
"""

from __future__ import annotations

import json
import math
from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from dataclasses import field as dataclass_field
from decimal import Decimal
from os import PathLike, fspath
from types import MappingProxyType
from typing import Any, Final

from sqlmetric import _native

__all__ = [
    "CompiledQuery",
    "Diagnostic",
    "Export",
    "Filter",
    "Location",
    "Metric",
    "Project",
    "Query",
    "SQLMetricError",
    "View",
    "load",
    "load_metricflow",
    "load_sqlbuild",
]

__version__: Final[str] = _native.__version__

# A value a filter compares with or a context key holds.
type Value = str | int | float | Decimal | bool

FILTER_OPS: Final[frozenset[str]] = frozenset(
    ["=", "!=", "<", "<=", ">", ">=", "in", "not in", "between", "is null", "is not null"]
)


@dataclass(frozen=True)
class Location:
    """Where a definition was read: its file and the item in it."""

    file: str
    item: str


@dataclass(frozen=True)
class Diagnostic:
    """One problem SQLMetric found, with its stable code, such as ``SM002``."""

    code: str
    severity: str
    message: str
    location: Location | None


class SQLMetricError(Exception):
    """SQLMetric refused a load, a query or an export; ``code`` is the first problem's SM code."""

    def __init__(self, diagnostics: Iterable[Diagnostic]) -> None:
        self.diagnostics: tuple[Diagnostic, ...] = tuple(diagnostics)
        errors = [d for d in self.diagnostics if d.severity == "error"] or list(self.diagnostics)
        self.code: str = errors[0].code
        self.message: str = errors[0].message
        super().__init__("\n".join(f"{d.code}: {d.message}" for d in errors))


@dataclass(frozen=True)
class Metric:
    """A metric: its name as queries use it, how it is computed and what it measures."""

    name: str
    summary: str
    description: str | None


@dataclass(frozen=True)
class View:
    """A semantic view: the metrics and dimensions it offers."""

    name: str
    description: str | None
    metrics: tuple[str, ...]
    dimensions: tuple[str, ...]


@dataclass(frozen=True)
class CompiledQuery:
    """Run ``setup``, then ``sql``. ``output_mapping`` maps changed labels to result names."""

    dialect: str
    sql: str
    setup: tuple[str, ...]
    columns: tuple[str, ...]
    metric_columns: tuple[str, ...]
    output_mapping: Mapping[str, str] = dataclass_field(default_factory=dict, hash=False)


@dataclass(frozen=True)
class Export:
    """A view's export: the relation it writes, as a table or a view, and the ``sql`` filling it.

    ``statements`` writes the relation in DuckDB; for another dialect it is empty and ``sql`` is the
    query to materialize.
    """

    view: str
    relation: str
    materialized: str
    dialect: str
    sql: str
    setup: tuple[str, ...]
    columns: tuple[str, ...]
    metric_columns: tuple[str, ...]
    statements: tuple[str, ...]
    output_mapping: Mapping[str, str] = dataclass_field(default_factory=dict, hash=False)


class Filter:
    """A filter on one dimension, given as data: ``Filter("orders.country", "in", ["GB", "FR"])``.

    SQLMetric checks the dimension against the project and writes each value as a literal of its
    type, so a value is never read as SQL. ``in``, ``not in`` and ``between`` take a list; the null
    checks take none; the comparisons take one value.
    """

    __slots__ = ("dimension", "op", "values")

    dimension: str
    op: str
    values: tuple[Value, ...]

    def __init__(
        self, dimension: str, op: str, values: Value | Iterable[Value] | None = None
    ) -> None:
        name = " ".join(op.lower().split())
        if name not in FILTER_OPS:
            raise SQLMetricError(
                [_refused("SM003", f'"{op}" is not a filter operator; use {_op_list()}')]
            )
        if values is None:
            listed: tuple[Value, ...] = ()
        elif isinstance(values, (str, bytes, int, float, Decimal)):
            listed = (values,)  # type: ignore[assignment]
        else:
            listed = tuple(values)
        object.__setattr__(self, "dimension", dimension)
        object.__setattr__(self, "op", name)
        object.__setattr__(self, "values", listed)

    def __setattr__(self, name: str, value: object) -> None:
        raise AttributeError("a Filter is immutable")

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Filter) and self._key() == other._key()

    def __hash__(self) -> int:
        return hash(self._key())

    def __repr__(self) -> str:
        return f"Filter({self.dimension!r}, {self.op!r}, {list(self.values)!r})"

    def _key(self) -> tuple[str, str, tuple[tuple[str, str], ...]]:
        return (self.dimension, self.op, tuple(_typed(value) for value in self.values))


class Query:
    """A metric query: immutable, hashable and reusable across dialects and projects.

    ``metrics`` and ``group_by`` name what to compute and group by, such as ``orders.revenue`` and
    ``metric_time__month``. Each ``where`` entry is a SQL condition, in the subset a query's filters
    may use, or a ``Filter``. ``start_time`` and ``end_time`` bound metric time, both included.
    ``view`` reads a semantic view, with its default filters and row-level rules, which read
    ``context`` values through ``@@CTX:key``.
    """

    __slots__ = ("context", "end_time", "group_by", "metrics", "start_time", "view", "where")

    metrics: tuple[str, ...]
    group_by: tuple[str, ...]
    where: tuple[str | Filter, ...]
    start_time: str | None
    end_time: str | None
    view: str | None
    context: tuple[tuple[str, Value], ...]

    # One parameter per query field, as the command line has one flag per field.
    def __init__(  # noqa: PLR0913
        self,
        metrics: Iterable[str] = (),
        group_by: Iterable[str] = (),
        where: Iterable[str | Filter] = (),
        start_time: str | None = None,
        end_time: str | None = None,
        view: str | None = None,
        context: Mapping[str, Value] | None = None,
    ) -> None:
        for field, names in (("metrics", metrics), ("group_by", group_by), ("where", where)):
            if isinstance(names, str):
                raise TypeError(f"Query {field} takes a list, not the string {names!r}")
        object.__setattr__(self, "metrics", tuple(metrics))
        object.__setattr__(self, "group_by", tuple(group_by))
        object.__setattr__(self, "where", tuple(where))
        object.__setattr__(self, "start_time", start_time)
        object.__setattr__(self, "end_time", end_time)
        object.__setattr__(self, "view", view)
        object.__setattr__(self, "context", tuple(sorted((context or {}).items())))

    def __setattr__(self, name: str, value: object) -> None:
        raise AttributeError("a Query is immutable")

    def __eq__(self, other: object) -> bool:
        return isinstance(other, Query) and self._key() == other._key()

    def __hash__(self) -> int:
        return hash(self._key())

    def __repr__(self) -> str:
        fields = ", ".join(f"{name}={getattr(self, name)!r}" for name in self.__slots__)
        return f"Query({fields})"

    def _key(self) -> tuple[object, ...]:
        context = tuple((key, _typed(value)) for key, value in self.context)
        return (
            self.metrics,
            self.group_by,
            self.where,
            self.start_time,
            self.end_time,
            self.view,
            context,
        )

    def _json(self) -> str:
        return json.dumps(
            {
                "metrics": list(self.metrics),
                "group_by": list(self.group_by),
                "where": [_condition(entry) for entry in self.where],
                "start_time": self.start_time,
                "end_time": self.end_time,
                "view": self.view,
                "context": {key: _value(value) for key, value in self.context},
            }
        )


class Project:
    """A loaded project: its diagnostics, its catalog, and queries compiled from it."""

    __slots__ = ("_native",)

    def __init__(self, native: _native.Project) -> None:
        self._native = native

    @property
    def diagnostics(self) -> list[Diagnostic]:
        """Every problem the project has, errors and warnings."""
        return _diagnostics(self._native.diagnostics())

    def compile(self, query: Query, dialect: str = "duckdb") -> CompiledQuery:
        """Compile for duckdb (default), snowflake, bigquery or databricks."""
        answer = _answer(self._native.compile(query._json(), dialect))
        return CompiledQuery(
            dialect=answer["dialect"],
            output_mapping=MappingProxyType(answer["output_mapping"]),
            sql=answer["sql"],
            setup=tuple(answer["setup"]),
            columns=tuple(answer["columns"]),
            metric_columns=tuple(answer["metric_columns"]),
        )

    def metrics(self) -> list[Metric]:
        """The metrics queries may name, hidden ones left out."""
        catalog = json.loads(self._native.catalog())
        return [Metric(m["name"], m["summary"], m["description"]) for m in catalog["metrics"]]

    def views(self) -> list[View]:
        """The semantic views."""
        catalog = json.loads(self._native.catalog())
        return [
            View(v["name"], v["description"], tuple(v["metrics"]), tuple(v["dimensions"]))
            for v in catalog["views"]
        ]

    def describe(self, name: str) -> list[dict[str, Any]]:
        """Everything about each view, metric or model named ``name``.

        Each is a dict, as ``sqlmetric schema --describe`` writes it in JSON.
        """
        details: list[dict[str, Any]] = json.loads(self._native.describe(name))
        if not details:
            raise SQLMetricError([_refused("SM002", f'"{name}" names no view, metric or model')])
        return details

    def export(self, view: str, dialect: str = "duckdb") -> Export:
        """The export of ``view``, its query written in ``dialect``."""
        answer = _answer(self._native.export(view, dialect))
        return Export(
            view=answer["view"],
            output_mapping=MappingProxyType(answer["output_mapping"]),
            relation=answer["relation"],
            materialized=answer["materialized"],
            dialect=answer["dialect"],
            sql=answer["sql"],
            setup=tuple(answer["setup"]),
            columns=tuple(answer["columns"]),
            metric_columns=tuple(answer["metric_columns"]),
            statements=tuple(answer["statements"]),
        )


def load(path: str | PathLike[str]) -> Project:
    """The SQLMetric project in the directory ``path``, which holds its ``sqlmetric.toml``."""
    return _loaded("sqlmetric", path)


def load_metricflow(manifest: str | PathLike[str]) -> Project:
    """The project in MetricFlow's ``semantic_manifest.json`` at ``manifest``."""
    return _loaded("metricflow", manifest)


def load_sqlbuild(path: str | PathLike[str]) -> Project:
    """The project in SQLBuild's compiled ``semantic.json`` at ``path``."""
    return _loaded("sqlbuild", path)


def _loaded(format: str, path: str | PathLike[str]) -> Project:
    native, problems = _native.load(format, fspath(path))
    if native is None:
        raise SQLMetricError(_diagnostics(problems))
    return Project(native)


def _answer(text: str) -> dict[str, Any]:
    answer = json.loads(text)
    if "error" in answer:
        raise SQLMetricError(_parsed(answer["error"]))
    return answer["ok"]


def _diagnostics(text: str) -> list[Diagnostic]:
    return _parsed(json.loads(text))


def _parsed(entries: list[dict[str, Any]]) -> list[Diagnostic]:
    return [
        Diagnostic(
            code=entry["code"],
            severity=entry["severity"],
            message=entry["message"],
            location=Location(**entry["origin"]) if entry["origin"] else None,
        )
        for entry in entries
    ]


def _refused(code: str, message: str) -> Diagnostic:
    return Diagnostic(code=code, severity="error", message=message, location=None)


def _op_list() -> str:
    return ", ".join(sorted(FILTER_OPS))


def _condition(entry: str | Filter) -> dict[str, Any]:
    if isinstance(entry, Filter):
        return {
            "kind": "structured",
            "dimension": entry.dimension,
            "op": entry.op,
            "values": [_value(value) for value in entry.values],
        }
    if isinstance(entry, str):
        return {"kind": "sql", "sql": entry}
    raise TypeError(f"a where entry is a SQL string or a Filter, not {type(entry).__name__}")


def _value(value: Value) -> dict[str, Any]:
    kind, text = _typed(value)
    if kind == "integer":
        return {"type": kind, "value": int(text)}
    if kind == "boolean":
        return {"type": kind, "value": text == "true"}
    return {"type": kind, "value": text}


def _typed(value: Value) -> tuple[str, str]:
    if isinstance(value, bool):
        return ("boolean", "true" if value else "false")
    if isinstance(value, int):
        # A whole number past 64 bits goes as a decimal, which keeps every digit.
        return ("integer" if -(2**63) <= value < 2**63 else "decimal", str(value))
    if isinstance(value, float):
        if not math.isfinite(value):
            raise SQLMetricError([_refused("SM003", f"{value!r} is not a number SQL can hold")])
        return ("decimal", format(Decimal(repr(value)), "f"))
    if isinstance(value, Decimal):
        if not value.is_finite():
            raise SQLMetricError([_refused("SM003", f"{value!r} is not a number SQL can hold")])
        return ("decimal", format(value, "f"))
    if isinstance(value, str):
        return ("text", value)
    raise TypeError(f"a value is text, a number or a boolean, not {type(value).__name__}")
