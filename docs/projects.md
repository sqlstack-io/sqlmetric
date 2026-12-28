# Projects

A project is a `sqlmetric.toml` and the definitions in `semantic/*.toml`. A metric is either an
aggregation or an expression over other metrics, and any stage can change its grain, its filters
or its time window, so ratios, shares of total and year-over-year metrics need no special types.

```toml
# sqlmetric.toml
[semantic]
time_spine = { relation = "marts.dim_dates", column = "date_day", granularity = "day" }
```

The time spine is the table of one row per period that offsets, cumulative windows and fills read.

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

## Time shifts

A stage metric's `time_shift` reads its metric at other times: an offset such as `-1 year`, the
period to date with `wtd`, `mtd`, `qtd` or `ytd`, a window such as `rolling 28 days`, everything up
to each row with `cumulative`, or `start of month`, which gives each row the value of the period
at the start of its month, as MetricFlow's `offset_to_grain` does. Each day of March reads March 1,
and a month reads itself. By week, each week reads the start of the period its Monday falls in,
so the week of 28 April reads April 1. `SM012` refuses `start of` a grain finer than the query's
grain, and `start of` by week of a semi-additive metric.

## Default grain

A query that groups by `metric_time` without a grain, such as `--group-by metric_time`, reads it
by day, or by the coarsest grain of its metrics' time dimensions when that is coarser. A metric sets
its own default with `time_granularity`, such as `time_granularity = "month"`, and the query takes
the largest default among its metrics. An expression metric uses its own setting, not its inputs'.
This is MetricFlow's rule, and a MetricFlow metric's `time_granularity` is read the same way.

The default never goes below day, so a model whose time is by hour still answers an ungrained
`metric_time` by day; name the grain, such as `metric_time__hour`, to read it finer. A query's
`--where` filter on an ungrained `metric_time` reads it at the same default grain, while a metric's
own filter reads it at the grain of the model's time. `SM010` refuses a `time_granularity` finer
than the time the metric aggregates over.

## Grain and filter modifiers

A stage metric reads another metric at a different grain, or with different query filters:

- `grain = { exclude = ["orders.country"] }` groups by the query's dimensions without these, so each
  country row gets the total over every country. `grain = { keep_only = [] }` keeps only the dimensions
  listed, here none, for a grand total.
- `grain = { include = ["metric_time__day"], agg = "average" }` groups by these as well, then
  aggregates back to the query's grain: the average daily revenue of each month.
- `filter = { drop = ["orders.country"] }` ignores the query's filters on these dimensions, so a share
  keeps its denominator when a dashboard filters to one country. `filter = { replace = [...] }`
  ignores every query filter and applies only these. Neither removes a semantic view's default
  filters or `rls` rules.

A dimension matches however the query spells it: `orders.country`, `order__country` and `country`
name the same one, and a time dimension such as `metric_time` matches it at any grain.

A stage can't yet combine a grain with another grain, a time shift or a fill, and `include` can't
aggregate back with a median, percentile, `sum_boolean` or `count_distinct`; `query` refuses these
with `SM012`. A query also needs
at least one metric at its own grain, since one whose metrics all drop a group-by has no rows to
report each group on.

A conversion metric counts how often an entity follows a base event, such as a web session, with a
conversion event, such as an order:

```toml
[metric.session_to_order_conversion]
conversion = { base = "sessions.session_count", converted = "orders.customers_ordering", entity = "customer", window = "7 days" }
```

Each conversion row counts once, on the latest base row of the same entity at or before it and
inside the window, so it reports at that row's metric time and dimensions, as MetricFlow does.
Without a window, any earlier base row counts. `calculation = "count"` reports the conversions
instead of their share of the base metric, and `constant_properties = [{ base = "product",
converted = "product" }]` also requires a dimension or entity of each side to match. The base and converted
metrics must be aggregates without filters of their own, and the entity needs a single key. A
semantic view with default filters or `rls` rules can't offer a conversion yet, because they would
restrict only its base rows.

Entities are the keys models join through. A dimension that two join paths reach fails to compile,
naming both paths; name the path with its entities, such as `customer__region__region_name`.

An entity can have a composite key, such as `order_line = { type = "primary", expr = ["order_id",
"line_number"] }`. Grouping by it gives one column per key part, in key order:
`order_line__order_id` and `order_line__line_number`. Grouping by only one part, such as
`order_line__line_number`, fails with `SM012`, because one part alone doesn't identify a row.

```bash
sqlmetric compile           # check references, columns, join paths and the time spine
sqlmetric schema            # list the views, metrics and models
sqlmetric schema revenue_share
```

[tests/projects/shop](../tests/projects/shop) is a larger example: orders, their lines, refunds,
web sessions, daily inventory, and customers whose plan changes over time.
