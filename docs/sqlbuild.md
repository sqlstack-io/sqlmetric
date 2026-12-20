# SQLBuild projects

A SQLBuild project's semantics are read from its compiled `target/semantic.json` through the same
flag as a MetricFlow manifest:

```bash
sqlmetric --manifest target/semantic.json compile
```

The file names its format with `semantic_version`, which this release reads at 1, and refuses any
other version by name. Each entry of `documents` is one project file that declares semantics,
such as a model's `MODEL (semantic (...))` header or a `semantic/*.toml` file. It carries the
file's project-relative `path` and its `semantic_model`, `metric` and `semantic_view` tables in the
shape a native semantic file uses, so diagnostics point at the SQLBuild file. `time_spine` names
the relation SQLBuild builds for the spine model.

A metric in a semantic file or view may name a model's header metric without its model, such as
`total_revenue`, when only one model declares a metric of that name.
[tests/projects/sqlbuild_semantic_layer](../tests/projects/sqlbuild_semantic_layer) holds an
example.

A program that embeds the library and already holds the compiled semantics, such as SQLBuild
itself, reads them with `sqlmetric::read_sqlbuild(text, path)` instead of `load_sqlbuild(path)`.
`path` only names the file in diagnostics; nothing is read from it.

To print what the `sqlmetric` command prints, an embedding program calls the same renderers:
`render_catalog` and `render_details` for `schema`, `render_summary` and `render_diagnostics` for
a bare `compile`, `render_compiled` for a compiled query, `render_export` for a view's export, and
`render_rows` for a query's rows. It takes the rows by running `sorted_sql(planned, true)`, which
sorts them and casts each value to text. `sqlmetric query` plans with the column types the project
leaves out read from the warehouse, so an embedder plans over a project whose columns carry their
types to get the same SQL.
