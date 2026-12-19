# MetricFlow manifests

`semantic_manifest.json` files generated from the semantic manifest YAML fixtures in
[MetricFlow](https://github.com/dbt-labs/metricflow) at commit `4dd212b`, under
`metricflow_semantics/test_helpers/semantic_manifest_yamls/`. MetricFlow is licensed under the
Apache License, Version 2.0; see [NOTICE](../../../NOTICE).

Each file is the fixture directory parsed with
`metricflow_semantic_interfaces.parsing.dir_to_model.parse_directory_of_yaml_files_to_semantic_manifest`
and its transformations applied, with `metadata.file_slice` removed and `repo_file_path` made
relative to the MetricFlow repository.
