# Queries

`compile` with query flags prints the SQL answering a metric query, and `query` runs it:

```bash
sqlmetric compile --metrics orders.revenue,orders.order_count --group-by metric_time__month
sqlmetric query --metrics revenue_share --group-by orders.country --target shop.duckdb --format csv
```

`--where` adds a filter every metric applies, and `--start-time` and `--end-time` bound metric
time. `--view` and `--sql` ask a [semantic view](views.md).

## Ordering and limiting rows

Rows come sorted by their values, column by column. `--order` sorts them by the metrics and
dimensions it names first, and a leading `-` sorts that one largest first; `--limit` keeps only
the first rows after sorting:

```bash
sqlmetric query --metrics orders.revenue --group-by order__channel --order -orders.revenue --limit 1 --target shop.duckdb
```

Ties keep sorting by the other columns, so a limit returns the same rows each time. `--order` may
name only what the query selects; any other name is refused with the names it may use. The flags
follow MetricFlow's `mf query --order` and `--limit`.

Order and limit work on DuckDB, with `query` or `compile`. `compile --dialect snowflake`,
`bigquery` or `databricks` refuses a query with an order or a limit with `SM013`, rather than
write SQL that drops them. `--dialect clickhouse` refuses every query for now.

## What a filter may use

A query's filter, from `--where` or the `WHERE` of `--sql`, takes dimension names, literals,
comparisons, `AND`, `OR`, `NOT`, `IN` lists, `BETWEEN`, `LIKE`, `IS NULL`, arithmetic, `CASE`,
casts and these pure scalar functions: `EXTRACT`, `date_trunc`, `date_part`, `date_diff`,
`date_add`, `date_sub`, `make_date`, `strftime`, `last_day`, `epoch`, `year`, `quarter`, `month`,
`week`, `day`, `dayname`, `monthname`, `dayofweek`, `dayofmonth`, `dayofyear`, `isodow`, `isoyear`,
`yearweek`, `hour`, `minute`, `second`, `coalesce`, `nullif`, `ifnull`, `greatest`, `least`,
`abs`, `ceil`, `floor`, `round`, `sign`, `sqrt`, `power`, `mod`, `lower`, `upper`, `length`, `trim`,
`ltrim`, `rtrim`, `substring`, `concat`, `concat_ws`, `left`, `right`, `replace`, `lpad`, `rpad`,
`reverse`, `strpos`, `starts_with`, `ends_with` and `contains`.
Anything else is refused with `SM003`: subqueries, aggregates, window functions, regular
expressions, parameters, and functions that read the clock, the session or files, such as `now()`,
`version()`, `current_database()` or `read_csv()`. A filter that reads the clock would answer
differently on every run, so write the date as a literal instead. The project's own metric and
dimension expressions are not limited this way.

## Filters on metric time

A filter that reads only metric time picks the periods an offset, cumulative window or fill
reports, as MetricFlow does, so it never cuts off the earlier rows they read. With
`--where "metric_time__day >= '2025-03-15'"`, last year's revenue for March 2025 is all of March
2024, and year-to-date revenue still counts January. A metric's own filter on metric time behaves
the same when it sits at or above the metric that shifts. A view's `rls` rules and default
filters on metric time still restrict the rows an offset or cumulative window reads. A filter
that mixes metric time with another dimension through a shift is refused with `SM012`.

## Filters on a metric

A filter can read a metric per entity as `<entity>__<metric>`, such as
`--where "customer__orders.order_count >= 3"`. The metric is computed per customer over all time,
with its own filters but not the query's window or filters, and joined to each row through the
customer, as MetricFlow's `{{ Metric(...) }}` filter does. A filter on a date part is plain SQL,
such as `EXTRACT(isodow FROM metric_time__day) <= 5`.

## Results

`query` opens the DuckDB database read-only and prints `table`, `json` or `csv`; `--format
parquet --output result.parquet` writes the rows with their own types. DuckDB names a database after its
file, so relations that name a database, such as dbt's `"shop"."main_marts"."fct_orders"`, need
the file to be `shop.duckdb`.

## Other warehouses

Use `sqlmetric compile --metrics orders.revenue --dialect snowflake` to write Snowflake SQL.
You can also choose `bigquery` or `databricks`. The default is `duckdb`.
Run the resulting SQL on your own connection. `query` only runs on DuckDB.

Each warehouse supports different queries. SQLMetric returns `SM013` when SQLBabel has no proven
translation for your query.

To supply missing types, including the time spine, point `compile` at a DuckDB database:

```bash
sqlmetric compile --metrics orders.revenue_last_year --group-by metric_time__month \
  --dialect snowflake --target shop.duckdb
```

`--target` is a database file. SQLMetric opens it read-only to describe the source tables.
It does not run the metric query or save the types. Without a target, declare the DuckDB types
in the model's `columns`. For MetricFlow, keep dbt's `manifest.json` and `catalog.json` beside
`semantic_manifest.json`. SQLMetric reads declared types and fills gaps from matching catalog
relations. If they disagree, the error names both types. SQLMetric warns and skips a file it
cannot read or parse. DuckDB compilation without `--target` ignores these optional hints.
When compiling for another warehouse, `SM004` names a column missing from partial declarations.
Pass `--target` to check the model against the actual table. `SM013` names a relation missing types.

In Rust, use `sqlmetric::planner::types::Planning::Warehouse` with `plan_query`, `plan_sql`
or `plan_export` to check source types before calling `to_dialect`. You can supply
`SemanticModel.columns` and `TimeSpine.data_type` without a database. Use `DATE` or
`TIMESTAMP` for a daily spine. `TimeSpine::new` leaves its type unset.

## Medians and percentiles

A median or interpolated percentile of a `DECIMAL(w, s)` column returns a `DECIMAL(w, s)`: the
interpolation rounded half away from zero at the column's scale, so the P90 of -1.00 and 0.00 is
-0.10. This intentionally differs from MetricFlow on DuckDB, whose `PERCENTILE_CONT` truncates a
decimal's interpolation toward zero and answers -0.09.

The answer is exact at every width up to `DECIMAL(38, s)`: the planner ranks each group's values,
picks the two neighbours, and interpolates between them in decimal arithmetic rather than through
`DOUBLE`. A column whose scale plus the fraction's decimal digits exceeds 38, such as
`DECIMAL(38, 38)` for a median, or a fraction of more than 19 decimal digits, is refused with
`SM015` rather than rounded wrong.

If the column type is missing, `compile` returns `SM015`. Pass `--target` to read missing
types as `query` does. Medians and interpolated percentiles of expressions still return `SM015`.
