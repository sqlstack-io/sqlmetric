<p align="center">
  <img src="https://raw.githubusercontent.com/sqlstack-io/sqlmetric/main/.github/sqlmetric-logo.png" alt="SQLMetric" width="420">
  <br>
  <sub>by <a href="https://sqlstack.io">SQLStack</a></sub>
</p>

<h2 align="center">Metrics you define once.</h2>

<p align="center">
  <strong>One metric model. Strict joins. Your warehouse's SQL.</strong>
  <br>
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="https://github.com/sqlstack-io/sqlbuild">SQLBuild</a>
</p>

SQLMetric is a semantic layer in Rust. You define semantic models and metrics in TOML, or point
it at a dbt project's MetricFlow manifest, and it checks them and compiles metric queries to
warehouse SQL. A metric is either an aggregation or an expression over other metrics, and any
stage can change its grain, its filters or its time window, so ratios, shares of total and
year-over-year metrics need no special types. A dimension that two join paths reach fails to
compile, naming both paths.

SQLMetric is in early development: `compile`, `schema` and `query` work on TOML projects and
MetricFlow manifests today, and DuckDB is the only warehouse `query` runs on so far.

```bash
cargo install --git https://github.com/sqlstack-io/sqlmetric sqlmetric-cli
```

## Quick start

A project is a `sqlmetric.toml` and the definitions in `semantic/`:

```toml
# sqlmetric.toml
[semantic]
time_spine = { relation = "marts.dim_dates", column = "date_day", granularity = "day" }
```

```toml
# semantic/orders.toml
[semantic_model.orders]
relation = "marts.fct_orders"
default_time_dimension = "ordered_at"

[semantic_model.orders.entities]
order = { type = "primary", expr = "order_id" }
customer = { type = "foreign", expr = "customer_id" }

[semantic_model.orders.dimensions]
ordered_at = { type = "time", granularity = "day" }
country = {}

[semantic_model.orders.metrics]
revenue = { agg = "sum", expr = "net_amount", filter = "status = 'paid'" }
order_count = { agg = "count_distinct", expr = "order_id" }
average_order_value = { expr = "revenue / order_count" }
revenue_last_year = { metric = "revenue", time_shift = "-1 year" }

[metric.revenue_share]
expr = "orders.revenue / global_revenue"

[metric.global_revenue]
metric = "orders.revenue"
grain = { exclude = ["orders.country"] }
```

```bash
sqlmetric compile           # check references, columns, join paths and the time spine
sqlmetric schema            # list the views, metrics and models
sqlmetric schema revenue_share
sqlmetric compile --metrics orders.revenue,orders.order_count --group-by metric_time__month  # print the SQL
sqlmetric query --metrics revenue_share --group-by orders.country --target shop.duckdb --format csv
```

`--where` adds a filter every metric applies, and `--start-time` and `--end-time` bound metric
time. `--view sales` asks a semantic view: its default filters apply, `--metrics` and
`--group-by` may name only its metrics and dimensions, and without them it reads all of them, as
MetricFlow's `mf query --saved-query` does. `--sql` asks a view in SQL instead, such as
`--sql "SELECT order__channel, revenue FROM sales WHERE order__status = 'returned' GROUP BY 1"`:
it selects metrics and dimensions by name and groups by every dimension it selects.

A view's `rls` rules restrict every query of it to the caller's rows, and no filter or query form
removes them:

```toml
[semantic_view.regional_sales]
metrics = ["orders.revenue"]
dimensions = ["metric_time", "customer__region__region_name"]
rls = ["customer__region__region_name = @@CTX:region"]
```

`@@CTX:region` reads the caller context, which `--context region=EMEA` sets on the command line.
The value is bound as a literal of its type: text is quoted, and a JSON number or boolean such as
`--context store_id=12` keeps its type, while `--context store_code="12"` stays text. A value is never read as SQL, and a query that lacks a
value its view needs is refused with `SM014`, naming the value.

A median or interpolated percentile of a `DECIMAL(w, s)` column returns a `DECIMAL(w, s)`: the
interpolation rounded half away from zero at the column's scale, so the P90 of -1.00 and 0.00 is
-0.10. This intentionally differs from MetricFlow on DuckDB, whose `PERCENTILE_CONT` truncates a
decimal's interpolation toward zero and answers -0.09. The answer is exact at every width up to
`DECIMAL(38, s)`: the planner ranks each group's values, picks the two neighbours, and
interpolates between them in decimal arithmetic rather than through `DOUBLE`. A column whose scale
plus the fraction's decimal digits exceeds 38, such as `DECIMAL(38, 38)` for a median, or a fraction
of more than 19 decimal digits, is refused with `SM015` rather than rounded wrong. The planner reads the column's type from
the model's `columns`, and `query` reads types a project leaves out from the target. `compile
--metrics` on a MetricFlow manifest, which declares no types, refuses such a metric with `SM015`
and names the fix, as it does a median or interpolated percentile of an expression.

`query` opens the DuckDB database read-only and prints `table`, `json` or `csv`; `--format
parquet --output result.parquet` writes the rows with their own types. DuckDB names a database after its
file, so relations that name a database, such as dbt's `"shop"."main_marts"."fct_orders"`, need
the file to be `shop.duckdb`.

`compile --dialect bigquery` or `--dialect databricks` writes the SQL through SQLBabel's proven
translations, and refuses a query none proves with `SM013`.

To read a dbt project's MetricFlow definitions instead, run `dbt parse` and pass its manifest:

```bash
sqlmetric --manifest target/semantic_manifest.json compile
```

MetricFlow's measures become hidden base metrics of their semantic models, and saved queries become
semantic views. Conversion metrics, `offset_to_grain`, custom granularities and metric filters are
not supported yet; `compile` warns about each one it leaves out.

A SQLBuild project's semantics are read from its compiled `target/semantic.json` through the same
flag:

```bash
sqlmetric --manifest target/semantic.json compile
```

The file names its format with `semantic_version`, which this release reads at 1, and refuses any
other version by name. Each entry of `documents` is one project file that declares semantics,
such as a model's `MODEL (semantic (...))` header or a `semantic/*.toml` file. It carries the
file's project-relative `path` and its `semantic_model`, `metric` and `semantic_view` tables in the
shape a native semantic file uses, so diagnostics point at the SQLBuild file. `time_spine` names
the relation SQLBuild builds for the spine model. A metric in a semantic file or view may name a
model's header metric without its model, such as `total_revenue`, when only one model declares a
metric of that name. [tests/projects/sqlbuild_semantic_layer](tests/projects/sqlbuild_semantic_layer)
holds an example.

## Prior art

SQLMetric's multi-stage metric model takes inspiration from
[Cube](https://github.com/cube-js/cube)'s Tesseract planner, and it reads
[MetricFlow](https://github.com/dbt-labs/metricflow) semantic manifests. See [NOTICE](NOTICE).

## License

[Apache License 2.0](LICENSE).
