# MetricFlow manifests

To read a dbt project's MetricFlow definitions instead of a native project, run `dbt parse` and
pass its manifest:

```bash
sqlmetric --manifest target/semantic_manifest.json compile
```

MetricFlow's measures become hidden base metrics of their semantic models, and saved queries become
semantic views. A saved query's `order_by` and `limit` apply when its view is asked whole, with
`--view` alone or in its export, as `mf query --saved-query` applies them; a query's own
`--order` replaces only the order, and its own `--limit` only the limit, as MetricFlow does. Only DuckDB takes them today: compiling such a saved
query's view whole for Snowflake, BigQuery or Databricks is refused with `SM013`. Conversion metrics are read when their base and conversion inputs carry no filter
or fill of their own, and `offset_to_grain` reads the start of each row's period. A filter's
`date_part_name` becomes `EXTRACT`, with `dow` as ISO `isodow` (Monday is 1), and
`{{ Metric('order_count', group_by=['customer']) }}` becomes `customer__order_count`. Custom
granularities and metrics grouped by more than one entity are not supported yet; `compile` warns
about each one it leaves out. A metric of a type sqlmetric does not know is left out the same way,
and so is every metric that reads a left-out metric. A saved query grouped by a date part is left
out too, with a warning, and the rest of the project still loads.
