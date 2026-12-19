# Exact answers

Answers for parity queries where MetricFlow's own answer on DuckDB is wrong. Each is computed from
the shop warehouse's rows with exact decimal arithmetic, not by either tool.

`order_value_distribution`: DuckDB's `PERCENTILE_CONT` of a `DECIMAL(12, 2)` truncates its
interpolation toward zero, so MetricFlow reports a store 2024 P90 of 435.42 for an exact 435.43,
and a web 2024 median of 216.58 for an exact 216.585. SQLMetric returns the interpolation rounded
half away from zero at the column's scale: 435.43 and 216.59. Every other value is the same as
MetricFlow's recorded answer in `metricflow/`.
