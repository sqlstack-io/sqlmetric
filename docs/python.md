# Python

The `sqlmetric` package compiles metric queries in-process: load a project, then turn each query
into DuckDB SQL by default. Pass `dialect="snowflake"`, `"bigquery"` or
`"databricks"` to `project.compile` for [other warehouses](queries.md#other-warehouses).
Run the SQL on your own connection. The package never connects to a warehouse.

```bash
pip install sqlmetric
```

It needs Python 3.12 or later, and it installs the `sqlmetric` command of the same version.

```python
import sqlmetric as sm

project = sm.load("path/to/project")  # or sm.load_metricflow("target/semantic_manifest.json")
query = sm.Query(
    metrics=["orders.revenue", "orders.order_count"],
    group_by=["metric_time__month", "orders.channel"],
    where=[sm.Filter("orders.channel", "in", ["web", "store"]), "orders.status <> 'cancelled'"],
    start_time="2024-01-01",
    end_time="2024-12-31",
)
compiled = project.compile(query, dialect="duckdb")
print(compiled.sql)  # run compiled.setup first, if it holds any statements
print(compiled.columns)  # the columns the SQL returns, in order
```

For BigQuery, `compiled.columns` lists the logical labels. `compiled.output_mapping` maps each
changed label to its result field, such as `orders.revenue` to `orders__revenue`. After running
the SQL, look up each field from the returned schema. Keep unmapped names such as
`metric_time__month` intact.

```python
labels = {field: label for label, field in compiled.output_mapping.items()}
columns = [labels.get(field.name, field.name) for field in result.schema]
```

## Loading a project

`sm.load(directory)` reads a SQLMetric project, `sm.load_metricflow(path)` reads MetricFlow's
`semantic_manifest.json` and `sm.load_sqlbuild(path)` reads SQLBuild's `semantic.json`.

A project whose files cannot be read raises `SQLMetricError` with `SM017`, such as a directory
without `sqlmetric.toml` or a manifest that is not JSON. A project that loads but has problems,
such as a metric naming a column its model lacks, still loads: `project.diagnostics` lists every
problem, and a query that needs a broken definition raises its code.

## Queries

A `Query` is immutable and hashable, so one query may be cached, compared or compiled against
several projects and dialects. Its fields match the command line's flags: `metrics`, `group_by`,
`where`, `start_time` and `end_time`, and `view` and `context` for a
[semantic view](views.md) and the `@@CTX:key` values its rules read.

Each `where` entry is a SQL condition, in the subset [a query's filter](queries.md#what-a-filter-may-use)
may use, or a `Filter`. A `Filter` names a dimension, an operator and its values:
`=`, `!=`, `<`, `<=`, `>`, `>=` take one value, `in` and `not in` take one or more, `between` takes
two, and `is null` and `is not null` take none. SQLMetric checks the dimension against the project
and writes each value as a literal of its Python type: text, a whole number, a `float` or
`Decimal`, or a boolean. A value is never read as SQL, so a quote in it is only a quote.

## The catalog

`project.metrics()` and `project.views()` list what queries may name, as `schema` prints them.
`project.describe(name)` returns everything about a view, metric or model, as
`schema --describe` writes it in JSON. `project.export(view)` returns a view's
[export](views.md): the relation it writes and the statements that write it in DuckDB.

## Errors

Every refusal raises `SQLMetricError`. Its `code` is the first problem's code, such as `SM002`
for a name the project lacks, `SM003` for a filter outside the subset, or `SM013` for a query
with no proven translation to the dialect, and `diagnostics` holds every problem it found.
