"""Query results as canonical CSV: columns in the query's order, one number form, rows sorted."""

from __future__ import annotations

import csv
import io

from scripts.metricflow_oracle.models import OracleQuery


def canonical_csv(query: OracleQuery, text: str) -> str:
    """MetricFlow's CSV for `query`: columns reordered, metrics in one form, rows sorted."""
    rows = list(csv.reader(io.StringIO(text)))
    if not rows:
        raise ValueError(f"query {query.name!r} returned no header")
    header, body = [asked_name(query, column) for column in rows[0]], rows[1:]
    missing = [column for column in query.columns if column not in header]
    extra = [column for column in header if column not in query.columns]
    if missing or extra:
        raise ValueError(
            f"query {query.name!r} returned columns {header}, expected {list(query.columns)}"
        )
    positions = [header.index(column) for column in query.columns]
    metrics = {header.index(metric) for metric in query.metrics}
    ordered = sorted(
        [number_text(row[p]) if p in metrics else row[p] for p in positions] for row in body
    )
    output = io.StringIO()
    writer = csv.writer(output, lineterminator="\n")
    writer.writerow(query.columns)
    writer.writerows(ordered)
    return output.getvalue()


def asked_name(query: OracleQuery, column: str) -> str:
    """`column` as `query` names it: MetricFlow names a time it was asked for without a grain after
    the grain it picked, such as `metric_time__month` for `metric_time`."""
    asked, _, _ = column.partition("__")
    if asked not in query.group_by or column in query.group_by:
        return column
    return asked


def number_text(cell: str) -> str:
    """A metric value to 12 significant digits, so `54897.0` reads `54897` and float noise drops."""
    return "" if cell == "" else format(float(cell), ".12g")
