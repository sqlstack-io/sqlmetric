# MetricFlow manifests

To read a dbt project's MetricFlow definitions instead of a native project, run `dbt parse` and
pass its manifest:

```bash
sqlmetric --manifest target/semantic_manifest.json compile
```

MetricFlow's measures become hidden base metrics of their semantic models, and saved queries become
semantic views. Conversion metrics, `offset_to_grain`, custom granularities and metric filters are
not supported yet; `compile` warns about each one it leaves out.
