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

Entities are the keys models join through. A dimension that two join paths reach fails to compile,
naming both paths; name the path with its entities, such as `customer__region__region_name`.

```bash
sqlmetric compile           # check references, columns, join paths and the time spine
sqlmetric schema            # list the views, metrics and models
sqlmetric schema revenue_share
```

[tests/projects/shop](../tests/projects/shop) is a larger example: orders, their lines, refunds,
web sessions, daily inventory, and customers whose plan changes over time.
