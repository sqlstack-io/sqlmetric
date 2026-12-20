# Semantic views

A semantic view is a curated set of metrics and dimensions. `--view sales` asks one: its default
filters apply, `--metrics` and `--group-by` may name only its metrics and dimensions, and without
them it reads all of them, as MetricFlow's `mf query --saved-query` does.

`--sql` asks a view in SQL instead, such as
`--sql "SELECT order__channel, revenue FROM sales WHERE order__status = 'returned' GROUP BY 1"`:
it selects metrics and dimensions by name and groups by every dimension it selects.

## Row-level rules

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
`--context store_id=12` keeps its type, while `--context store_code="12"` stays text. A value is
never read as SQL, and a query that lacks a value its view needs is refused with `SM014`, naming
the value.

## Exports

A view with an `export`, such as `export = { materialized = "table", schema = "bi_exports" }`,
can be written to the warehouse for BI tools that read tables. `compile --view sales --export`
prints the statements that write it: `CREATE SCHEMA IF NOT EXISTS`, then `CREATE OR REPLACE TABLE
"bi_exports"."sales" AS` (or `VIEW`) over the whole view, its metrics by its dimensions after its
default filters. `--json` also lists the relations the export reads, which a scheduler rebuilds it
after.

`SM016` refuses a view without an export, a view whose `rls` rules or default filters read
`@@CTX`, which no exported relation can apply per caller, and an export that would replace a
relation the project reads. A MetricFlow saved query's export is read the same way and named by
its alias, or else by its export's name.
