<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/sqlmetric-logo-dark.png">
    <source media="(prefers-color-scheme: light)" srcset=".github/sqlmetric-logo-light.png">
    <img src=".github/sqlmetric-logo-light.png" alt="SQLMetric" width="420">
  </picture>
  <br>
  <sub>by <a href="https://sqlstack.io">SQLStack</a></sub>
</p>

<h3 align="center">Metrics you define once.</h3>

<p align="center">
  <a href="docs/projects.md">Projects</a> ·
  <a href="docs/queries.md">Queries</a> ·
  <a href="docs/views.md">Semantic views</a> ·
  <a href="docs/python.md">Python</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

SQLMetric is a semantic layer. You define metrics once in TOML, and SQLMetric checks them and compiles each query to SQL for your warehouse. Ratios, shares of a total and year-over-year comparisons are ordinary metrics, with no special types to learn. It also reads dbt's MetricFlow projects and SQLBuild projects.

**Status:** early development. `compile` writes DuckDB SQL and supports proven translations to
[Snowflake, BigQuery and Databricks](docs/queries.md#other-warehouses). `query` runs
on DuckDB only.

```bash
cargo install --git https://github.com/sqlstack-io/sqlmetric sqlmetric-cli
```

## Quick start

A project is a `sqlmetric.toml`, which may start empty, and the models in `semantic/`:

```toml
# semantic/orders.toml
[semantic_model.orders]
relation = "marts.fct_orders"

[semantic_model.orders.entities]
order = { type = "primary", expr = "order_id" }

[semantic_model.orders.dimensions]
status = {}

[semantic_model.orders.metrics]
revenue = { agg = "sum", expr = "amount" }
order_count = { agg = "count_distinct", expr = "order_id" }
```

```bash
touch sqlmetric.toml
sqlmetric compile
sqlmetric query --metrics orders.revenue,orders.order_count --group-by orders.status --target shop.duckdb
```

From Python, `pip install sqlmetric` compiles the same query in-process:

```python
import sqlmetric as sm

project = sm.load(".")
query = sm.Query(
    ["orders.revenue"], ["orders.status"], [sm.Filter("orders.status", "!=", "cancelled")]
)
print(project.compile(query, dialect="duckdb").sql)
```

AI agents find, describe and query the same metrics over MCP, in the same semantic SQL as
`--sql`: `sqlmetric dev` answers on your own machine without sign-in, and `sqlmetric serve --http`
signs each caller in with a token and answers with its own views. See
[Semantic views](docs/views.md#answering-agents-over-mcp).

## Learn more

- [Projects](docs/projects.md): semantic models, entities, multi-stage metrics and the time spine
- [Queries](docs/queries.md): filters, time windows, output formats, and exact medians and percentiles
- [Semantic views](docs/views.md): views, semantic SQL, row-level rules on the caller context, exports, and MCP for agents
- [Python](docs/python.md): the `sqlmetric` package, its queries, filters and errors
- [MetricFlow manifests](docs/metricflow.md) and [SQLBuild projects](docs/sqlbuild.md)

SQLMetric's multi-stage metric model takes inspiration from
[Cube](https://github.com/cube-js/cube)'s Tesseract planner, and it reads
[MetricFlow](https://github.com/dbt-labs/metricflow) semantic manifests. See [NOTICE](NOTICE).
Licensed under the [Apache License 2.0](LICENSE).
