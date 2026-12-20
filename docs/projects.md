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
