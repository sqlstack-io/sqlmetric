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
  Define semantic models and metrics in TOML, check them, and compile metric queries to warehouse SQL.
  <br>
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="https://github.com/sqlstack-io/sqlbuild">SQLBuild</a>
</p>

SQLMetric is a semantic layer in Rust. A metric is an aggregation or an expression over other
metrics, and any stage can change its grain, filters or time window, so ratios, shares of total
and year-over-year metrics need no special types. It also reads dbt's MetricFlow manifests and
SQLBuild's compiled semantics.

**Status:** early development. `compile`, `schema` and `query` work today, and `query` runs on
DuckDB only.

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

## Learn more

- [Projects](docs/projects.md): semantic models, entities, multi-stage metrics and the time spine
- [Queries](docs/queries.md): filters, time windows, output formats, and exact medians and percentiles
- [Semantic views](docs/views.md): views, semantic SQL, row-level rules on the caller context, and exports
- [MetricFlow manifests](docs/metricflow.md) and [SQLBuild projects](docs/sqlbuild.md)

SQLMetric's multi-stage metric model takes inspiration from
[Cube](https://github.com/cube-js/cube)'s Tesseract planner, and it reads
[MetricFlow](https://github.com/dbt-labs/metricflow) semantic manifests. See [NOTICE](NOTICE).
Licensed under the [Apache License 2.0](LICENSE).
