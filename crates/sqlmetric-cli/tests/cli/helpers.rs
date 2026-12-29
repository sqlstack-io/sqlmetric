//! Running `sqlmetric` on the shop projects, broken copies of them and their DuckDB warehouse.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::test_types::{AddedExport, DevServer, ParityQuery, ProjectSource, ShopEdit};

/// A simple query's rows as text and its RowDescription's type oid and modifier for each column, as the wire carries them.
type WireAnswer = (Vec<Vec<String>>, Vec<(u32, i32)>);
/// The SQLSTATE, if it sends one, and the message a server refuses a statement with.
type Refusal = (Option<String>, String);

/// The shop project's root.
pub(crate) fn shop_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/shop")
}

/// The exit code, stdout and stderr of `sqlmetric` run on `project`.
pub(crate) fn sqlmetric(project: &Path, arguments: &[&str]) -> (i32, String, String) {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_sqlmetric"))
        .arg("--project-dir")
        .arg(project)
        .args(arguments)
        .output()
        .expect("sqlmetric runs");
    (
        output.status.code().expect("exit code"),
        String::from_utf8(output.stdout).expect("utf-8 stdout"),
        String::from_utf8(output.stderr).expect("utf-8 stderr"),
    )
}

/// A copy of the shop project's `sqlmetric.toml` and `semantic/` files.
fn shop_copy() -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("temporary directory");
    let semantic = directory.path().join("semantic");
    std::fs::create_dir_all(&semantic).expect("semantic directory");
    std::fs::copy(
        shop_root().join("sqlmetric.toml"),
        directory.path().join("sqlmetric.toml"),
    )
    .expect("copy");
    for entry in std::fs::read_dir(shop_root().join("semantic")).expect("read semantic") {
        let path = entry.expect("entry").path();
        std::fs::copy(&path, semantic.join(path.file_name().expect("name"))).expect("copy");
    }
    directory
}

/// Replaces `edit.from` with `edit.to` in `edit.file` under `root`, where it occurs once.
fn apply(root: &Path, edit: &ShopEdit) {
    let path = root.join(edit.file);
    let text = std::fs::read_to_string(&path).expect("read fixture");
    assert_eq!(
        text.matches(edit.from).count(),
        1,
        "{} contains {:?} exactly once",
        edit.file,
        edit.from
    );
    std::fs::write(&path, text.replacen(edit.from, edit.to, 1)).expect("write fixture");
}

/// A directory holding `source`: the shop project, with its edits applied and its removed files gone.
pub(crate) fn project(source: &ProjectSource) -> tempfile::TempDir {
    let directory = shop_copy();
    source
        .edits
        .iter()
        .for_each(|edit| apply(directory.path(), edit));
    source
        .removed
        .iter()
        .for_each(|file| std::fs::remove_file(directory.path().join(file)).expect("remove file"));
    directory
}

/// The shop project with a `min` and a `max` metric of the order value, and a view offering them beside revenue by channel.
pub(crate) fn extremes_project() -> tempfile::TempDir {
    project(&ProjectSource {
        edits: vec![
            ShopEdit {
                file: "semantic/sales.toml",
                from: "[semantic_model.orders.metrics]\n",
                to: "[semantic_model.orders.metrics]\n\
                     smallest_order = { agg = \"min\", expr = \"net_amount\", filter = \"status <> 'cancelled'\" }\n\
                     largest_order = { agg = \"max\", expr = \"net_amount\", filter = \"status <> 'cancelled'\" }\n",
            },
            ShopEdit {
                file: "semantic/views.toml",
                from: "[semantic_view.sales]\n",
                to: "[semantic_view.order_sizes]\n\
                     metrics = [\"orders.revenue\", \"orders.smallest_order\", \"orders.largest_order\"]\n\
                     dimensions = [\"orders.channel\"]\n\n\
                     [semantic_view.sales]\n",
            },
        ],
        removed: Vec::new(),
    })
}

/// The shop project with the view `order_rows` of each order's channel and status, whose metrics all read the orders model: revenue, a sum, and the order count, a distinct count of the order key, both without cancelled orders; `kept_orders`, a count of the key without them; `placed_orders`, a count of every order; `mean_order`, an average of the order value without them; and the average order value, a ratio; with the `more` edits applied after these.
pub(crate) fn order_rows_project(more: Vec<ShopEdit>) -> tempfile::TempDir {
    let mut edits: Vec<ShopEdit> = vec![
        ShopEdit {
            file: "semantic/sales.toml",
            from: "[semantic_model.orders.metrics]\n",
            to: "[semantic_model.orders.metrics]\n\
                 kept_orders = { agg = \"count\", expr = \"order_id\", filter = \"status <> 'cancelled'\" }\n\
                 placed_orders = { agg = \"count\", expr = \"order_id\" }\n\
                 mean_order = { agg = \"average\", expr = \"net_amount\", filter = \"status <> 'cancelled'\" }\n",
        },
        ShopEdit {
            file: "semantic/views.toml",
            from: "[semantic_view.sales]\n",
            to: "[semantic_view.order_rows]\n\
                 metrics = [\"orders.revenue\", \"orders.order_count\", \"orders.kept_orders\", \"orders.placed_orders\", \"orders.mean_order\", \"orders.average_order_value\"]\n\
                 dimensions = [\"orders.channel\", \"orders.status\"]\n\
                 default_filters = [\"customers.is_employee = false\"]\n\n\
                 [semantic_view.sales]\n",
        },
    ];
    edits.extend(more);
    project(&ProjectSource {
        edits,
        removed: Vec::new(),
    })
}

/// The shop warehouse with `marts.fct_orders_repeated`: each order 70 times under order keys no two rows share, 113,260 orders that are no employee's, past the 100,000 rows an answer held whole once allowed of a view read one by one.
pub(crate) fn repeated_orders_warehouse() -> tempfile::TempDir {
    let directory = native_shop_warehouse();
    duckdb::Connection::open(directory.path().join("shop.duckdb"))
        .expect("open warehouse")
        .execute_batch(
            "CREATE VIEW marts.fct_orders_repeated AS \
             SELECT * EXCLUDE (copy) REPLACE (order_id * 100 + copy AS order_id) \
             FROM marts.fct_orders, (SELECT range AS copy FROM range(70))",
        )
        .expect("add the repeated orders");
    directory
}

/// The shop project with one edit.
pub(crate) fn edited(edit: ShopEdit) -> ProjectSource {
    ProjectSource {
        edits: vec![edit],
        removed: Vec::new(),
    }
}

/// The shop project without `file`.
pub(crate) fn without(file: &'static str) -> ProjectSource {
    ProjectSource {
        edits: Vec::new(),
        removed: vec![file],
    }
}

/// The texts of `texts` that `haystack` contains, or lacks when `wanted` is false.
pub(crate) fn mismatched(haystack: &str, texts: &[&str], wanted: bool) -> Vec<String> {
    texts
        .iter()
        .filter(|text| haystack.contains(**text) != wanted)
        .map(|text| (*text).to_owned())
        .collect()
}

/// The strings at `field` of each diagnostic in a `compile --json` report.
pub(crate) fn diagnostic_field(report: &serde_json::Value, field: &[&str]) -> Vec<String> {
    report["diagnostics"]
        .as_array()
        .map(|diagnostics| {
            diagnostics
                .iter()
                .map(|diagnostic| string_at(diagnostic, field))
                .collect()
        })
        .unwrap_or_default()
}

fn string_at(value: &serde_json::Value, field: &[&str]) -> String {
    field
        .iter()
        .fold(value, |value, key| &value[*key])
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The ledger project's root, whose postings are often negative.
pub(crate) fn ledger_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/ledger")
}

/// A directory holding `ledger.duckdb`, whose `main.postings` holds `rows`, each an account and its amount, running_total, balance, credit_limit and lifetime_total as SQL literals.
pub(crate) fn ledger_warehouse(rows: &[(&str, [&str; 5])]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("temporary directory");
    let values: Vec<String> = rows
        .iter()
        .enumerate()
        .map(|(index, (account, decimals))| {
            format!(
                "({index}, '{account}', TIMESTAMP '2026-03-01 09:00:00', {}, 0)",
                decimals.join(", ")
            )
        })
        .collect();
    duckdb::Connection::open(directory.path().join("ledger.duckdb"))
        .expect("open warehouse")
        .execute_batch(&format!(
            "CREATE TABLE main.postings (posting_id INTEGER, account VARCHAR, posted_at TIMESTAMP, \
             amount DECIMAL(12, 2), running_total DECIMAL(14, 2), balance DECIMAL(18, 2), \
             credit_limit DECIMAL, lifetime_total DECIMAL(38, 2), rate DECIMAL(38, 38));\n\
             INSERT INTO main.postings VALUES {}",
            values.join(", ")
        ))
        .expect("build the warehouse");
    directory
}

/// The exit code, stdout and stderr of `sqlmetric arguments`, run from the repository's `tests` directory.
pub(crate) fn sqlmetric_in_tests(arguments: &[&str]) -> (i32, String, String) {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_sqlmetric"))
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests"))
        .args(arguments)
        .output()
        .expect("sqlmetric runs");
    (
        output.status.code().expect("exit code"),
        String::from_utf8(output.stdout).expect("utf-8 stdout"),
        String::from_utf8(output.stderr).expect("utf-8 stderr"),
    )
}

/// The MetricFlow shop project's root.
fn shop_metricflow_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/shop_metricflow")
}

/// A directory holding `shop.duckdb`: each seed in `main_raw` with dbt's column types, each model in `main_marts`.
pub(crate) fn shop_warehouse() -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("temporary directory");
    let root: PathBuf = shop_metricflow_root();
    let project: serde_norway::Value = serde_norway::from_str(
        &std::fs::read_to_string(root.join("dbt_project.yml")).expect("read dbt_project.yml"),
    )
    .expect("dbt_project.yml is YAML");
    let seeds: Vec<String> = project["seeds"]["shop"]
        .as_mapping()
        .into_iter()
        .flatten()
        .filter_map(seed_columns)
        .map(|(seed, columns)| {
            format!(
                "CREATE TABLE main_raw.{seed} AS SELECT * FROM read_csv('{}', header = true, columns = {{{columns}}})",
                root.join("seeds").join(format!("{seed}.csv")).display()
            )
        })
        .collect();
    let models: Vec<PathBuf> = mart_models();
    let statements: Vec<String> = [
        "CREATE SCHEMA main_raw".to_owned(),
        "CREATE SCHEMA main_marts".to_owned(),
    ]
    .into_iter()
    .chain(seeds)
    .chain(models.iter().map(|model| model_statement(model)))
    .collect();
    duckdb::Connection::open(directory.path().join("shop.duckdb"))
        .expect("open warehouse")
        .execute_batch(&statements.join(";\n"))
        .expect("build the warehouse");
    directory
}

/// The shop warehouse with each mart also under `marts`, and the time spine as `marts.dim_dates`, where the native shop project reads them.
pub(crate) fn native_shop_warehouse() -> tempfile::TempDir {
    let directory = shop_warehouse();
    let views: Vec<String> = mart_models()
        .iter()
        .filter_map(|model| model.file_stem().and_then(OsStr::to_str))
        .map(|name| format!("CREATE VIEW marts.{name} AS SELECT * FROM main_marts.{name}"))
        .collect();
    let statements: String = std::iter::once("CREATE SCHEMA marts".to_owned())
        .chain(views)
        .chain(std::iter::once(
            "CREATE VIEW marts.dim_dates AS SELECT date_day FROM main_marts.metricflow_time_spine"
                .to_owned(),
        ))
        .collect::<Vec<String>>()
        .join(";\n");
    duckdb::Connection::open(directory.path().join("shop.duckdb"))
        .expect("open warehouse")
        .execute_batch(&statements)
        .expect("add the marts views");
    directory
}

/// The shop's dbt mart models, in name order.
fn mart_models() -> Vec<PathBuf> {
    let mut models: Vec<PathBuf> = std::fs::read_dir(shop_metricflow_root().join("models/marts"))
        .expect("read models")
        .map(|entry| entry.expect("model").path())
        .filter(|path| path.extension() == Some(OsStr::new("sql")))
        .collect();
    models.sort();
    models
}

/// A seed under dbt_project.yml's `seeds.shop` and its `+column_types` as DuckDB `read_csv` columns.
fn seed_columns(
    (name, config): (&serde_norway::Value, &serde_norway::Value),
) -> Option<(String, String)> {
    let columns: Vec<String> = config
        .get("+column_types")?
        .as_mapping()?
        .iter()
        .map(read_csv_column)
        .collect();
    Some((name.as_str()?.to_owned(), columns.join(", ")))
}

/// One column and its type, such as `'unit_cost': 'decimal(12, 2)'`.
fn read_csv_column((name, kind): (&serde_norway::Value, &serde_norway::Value)) -> String {
    format!(
        "'{}': '{}'",
        name.as_str().unwrap_or_default(),
        kind.as_str().unwrap_or_default()
    )
}

/// The statement creating `model` in `main_marts`, each `{{ ref('raw_x') }}` read from `main_raw.raw_x`.
fn model_statement(model: &Path) -> String {
    let name: &str = model
        .file_stem()
        .and_then(OsStr::to_str)
        .expect("model name");
    let sql: String = std::fs::read_to_string(model).expect("read model");
    format!(
        "CREATE TABLE main_marts.{name} AS {}",
        sql.replace("{{ ref('", "main_raw.").replace("') }}", "")
    )
}

/// The answer recorded in `tests/parity/<file>`: MetricFlow's under `metricflow/`, an exact one under `exact/`.
pub(crate) fn recorded_answer(file: &str) -> String {
    std::fs::read_to_string(parity_root().join(file)).expect("recorded answer")
}

/// The repository's `tests/parity` directory.
fn parity_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/parity")
}

/// The first conversion blocker for each currently unsupported shop query.
pub(crate) fn refusal(dialect: &str, name: &str) -> Option<&'static str> {
    let groups: &[(&str, &[&str])] = &[
        (
            "no rule handles `qualify`",
            &[
                "session_to_order_conversion",
                "customers_converting",
                "conversion_by_month",
                "conversion_from_sale_pages_by_quarter",
                "conversion_by_day_in_march",
            ],
        ),
        (
            "the frame node has no fields",
            &[
                "orders.median_order_value",
                "orders.p90_order_value",
                "order_value_distribution",
            ],
        ),
        (
            "predicate needs matching operand types",
            &[
                "orders.repeat_customer_revenue",
                "revenue_of_frequent_visitors_by_region",
            ],
        ),
        (
            "unsupported declared expression `extract`",
            &[
                "orders.weekday_revenue",
                "weekday_revenue_by_week",
                "monday_revenue_in_december_and_january",
            ],
        ),
        (
            "unsupported AVG input",
            &["orders.average_daily_revenue", "view.sales"],
        ),
        (
            "ordering key is not unique",
            &[
                "filled_rolling_revenue_by_day",
                "filled_rolling_revenue_by_month",
            ],
        ),
        (
            "expected one value, partition and ordering key",
            &["filled_rolling_revenue_by_day_and_channel"],
        ),
        (
            "unsupported declared expression `concat`",
            &["units_by_order_line"],
        ),
        (
            "repeated CTE `b0_rows`",
            &["repeat_customer_revenue_by_plan_tier"],
        ),
    ];
    (dialect == "clickhouse")
        .then_some("ClickHouse support is in progress")
        .or_else(|| {
            groups
                .iter()
                .find(|(_, names)| names.contains(&name))
                .map(|(reason, _)| *reason)
        })
}

/// Every `[[query]]` entry in `tests/parity/queries.toml`, in order.
fn parity_entries() -> Vec<toml::Value> {
    let path: PathBuf =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/parity/queries.toml");
    let table: toml::Table = std::fs::read_to_string(path)
        .expect("read queries.toml")
        .parse()
        .expect("queries.toml is TOML");
    table
        .get("query")
        .and_then(toml::Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The names of the parity queries, in order.
pub(crate) fn parity_query_names() -> Vec<String> {
    parity_entries()
        .iter()
        .filter_map(|entry| text_at(entry, "name"))
        .collect()
}

/// The parity query called `name`.
pub(crate) fn parity_query(name: &str) -> ParityQuery {
    let entry: toml::Value = parity_entries()
        .into_iter()
        .find(|entry| text_at(entry, "name").as_deref() == Some(name))
        .expect("queries.toml has the query");
    ParityQuery {
        view: text_at(&entry, "saved_query"),
        metrics: list_at(&entry, "metrics"),
        group_by: list_at(&entry, "group_by"),
        filters: list_at(&entry, "where"),
        start_time: text_at(&entry, "start_time"),
        end_time: text_at(&entry, "end_time"),
    }
}

fn text_at(entry: &toml::Value, key: &str) -> Option<String> {
    entry
        .get(key)
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
}

fn list_at(entry: &toml::Value, key: &str) -> Vec<String> {
    entry
        .get(key)
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// The `sqlmetric query` flags asking `query`: a saved query as its view alone, otherwise its metrics and shape.
pub(crate) fn parity_arguments(query: &ParityQuery) -> Vec<String> {
    let listed: bool = query.view.is_none();
    let view = query.view.iter().map(|view| format!("--view={view}"));
    let metrics = query
        .metrics
        .iter()
        .filter(|_| listed)
        .map(|metric| format!("--metrics={metric}"));
    let group_by = query
        .group_by
        .iter()
        .filter(|_| listed)
        .map(|column| format!("--group-by={column}"));
    let filters = query
        .filters
        .iter()
        .map(|filter| format!("--where={filter}"));
    let start = query
        .start_time
        .iter()
        .map(|time| format!("--start-time={time}"));
    let end = query
        .end_time
        .iter()
        .map(|time| format!("--end-time={time}"));
    view.chain(metrics)
        .chain(group_by)
        .chain(filters)
        .chain(start)
        .chain(end)
        .collect()
}

/// `csv` as the recorder writes answers: metric cells as Python's `format(value, '.12g')`, rows sorted, nulls empty.
pub(crate) fn canonical(query: &ParityQuery, csv: &str) -> String {
    let directory = tempfile::tempdir().expect("temporary directory");
    let result: PathBuf = directory.path().join("result.csv");
    let answer: PathBuf = directory.path().join("answer.csv");
    std::fs::write(&result, csv).expect("write the result");
    let columns: Vec<String> = query
        .group_by
        .iter()
        .map(|column| quoted(column))
        .chain(query.metrics.iter().map(|metric| significant(metric)))
        .collect();
    duckdb::Connection::open_in_memory()
        .expect("open DuckDB")
        .execute_batch(&format!(
            "COPY (SELECT {} FROM read_csv('{}', header = true, all_varchar = true, delim = ',', \
             quote = '\"', escape = '\"') ORDER BY ALL NULLS FIRST) TO '{}' (HEADER, DELIMITER ',')",
            columns.join(", "),
            result.display(),
            answer.display()
        ))
        .expect("canonicalise the result");
    std::fs::read_to_string(answer).expect("read the canonical result")
}

/// `column` as a quoted SQL identifier.
fn quoted(column: &str) -> String {
    format!("\"{}\"", column.replace('"', "\"\""))
}

/// A metric column in 12 significant digits, which DuckDB's printf writes as Python's `format` does.
fn significant(metric: &str) -> String {
    format!(
        "printf('%.12g', CAST({0} AS DOUBLE)) AS {0}",
        quoted(metric)
    )
}

/// The column types of the Parquet file at `path`, and its rows as CSV, as DuckDB reads them.
pub(crate) fn parquet_contents(path: &Path) -> (Vec<String>, String) {
    let connection = duckdb::Connection::open_in_memory().expect("open DuckDB");
    let source: String = format!("'{}'", path.display());
    let mut described = connection
        .prepare(&format!(
            "SELECT column_type FROM (DESCRIBE SELECT * FROM {source})"
        ))
        .expect("describe the file");
    let types: Vec<String> = described
        .query_map([], |row| row.get::<_, String>(0))
        .expect("column types")
        .map(|kind| kind.expect("column type"))
        .collect();
    let csv: PathBuf = path.with_extension("csv");
    connection
        .execute_batch(&format!(
            "COPY (SELECT * FROM {source}) TO '{}' (HEADER, DELIMITER ',')",
            csv.display()
        ))
        .expect("copy the file to CSV");
    (types, std::fs::read_to_string(csv).expect("read the CSV"))
}

/// A directory holding `semantic.json`: the shop project as SQLBuild writes its compiled semantic declarations, one document per semantic file.
pub(crate) fn shop_semantic_json() -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("temporary directory");
    let settings: toml::Table = std::fs::read_to_string(shop_root().join("sqlmetric.toml"))
        .expect("read sqlmetric.toml")
        .parse()
        .expect("sqlmetric.toml is TOML");
    let mut files: Vec<PathBuf> = std::fs::read_dir(shop_root().join("semantic"))
        .expect("read semantic files")
        .map(|entry| entry.expect("semantic file").path())
        .collect();
    files.sort();
    let documents: Vec<serde_json::Value> = files
        .iter()
        .map(|path| {
            let declared: toml::Table = std::fs::read_to_string(path)
                .expect("read a semantic file")
                .parse()
                .expect("a semantic file is TOML");
            let mut document: serde_json::Value =
                serde_json::to_value(declared).expect("TOML converts to JSON");
            document["path"] = serde_json::Value::String(format!(
                "semantic/{}",
                path.file_name().and_then(OsStr::to_str).unwrap_or_default()
            ));
            document
        })
        .collect();
    let compiled = serde_json::json!({
        "semantic_version": 1,
        "time_spine": settings["semantic"]["time_spine"],
        "documents": documents,
    });
    std::fs::write(
        directory.path().join("semantic.json"),
        serde_json::to_string_pretty(&compiled).expect("JSON"),
    )
    .expect("write semantic.json");
    directory
}

/// A copy of the shop manifest in `directory` where each saved query of `exports` exports as its `export_as` into its schema under its alias.
pub(crate) fn manifest_with(directory: &Path, exports: &[(&str, AddedExport)]) -> PathBuf {
    let source: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests")
        .join("projects/shop_metricflow/semantic_manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(source).expect("read the manifest"))
            .expect("the manifest is JSON");
    for (name, (export_as, schema, alias)) in exports {
        let query = manifest["saved_queries"]
            .as_array_mut()
            .expect("saved queries")
            .iter_mut()
            .find(|query| query["name"] == *name)
            .expect("the saved query");
        query["exports"] = serde_json::json!([{
            "name": name,
            "config": { "export_as": export_as, "schema_name": schema, "alias": alias },
        }]);
    }
    let path: PathBuf = directory.join("semantic_manifest.json");
    std::fs::write(&path, manifest.to_string()).expect("write the manifest");
    path
}

/// The rows of `relation` in `connection` as CSV with a header row.
pub(crate) fn relation_csv(
    connection: &duckdb::Connection,
    relation: &str,
    directory: &Path,
) -> String {
    let path: PathBuf = directory.join("export.csv");
    connection
        .execute_batch(&format!(
            "COPY (SELECT * FROM {relation}) TO '{}' (HEADER, DELIMITER ',')",
            path.display()
        ))
        .expect("read the export");
    std::fs::read_to_string(path).expect("read the export CSV")
}

/// The month column and `column` of the recorded answer in `file`, with `column` renamed to `metric`.
pub(crate) fn recorded_column(file: &str, column: &str, metric: &str) -> String {
    let directory = tempfile::tempdir().expect("temporary directory");
    let source: std::path::PathBuf = directory.path().join("answer.csv");
    let target: std::path::PathBuf = directory.path().join("column.csv");
    std::fs::write(&source, recorded_answer(file)).expect("write the answer");
    duckdb::Connection::open_in_memory()
        .expect("open DuckDB")
        .execute_batch(&format!(
            "COPY (SELECT metric_time__month, \"{column}\" AS \"{metric}\" FROM read_csv('{}', \
             header = true, all_varchar = true)) TO '{}' (HEADER, DELIMITER ',')",
            source.display(),
            target.display()
        ))
        .expect("select the column");
    std::fs::read_to_string(target).expect("read the column")
}

/// The CSV `sql` returns, reading `BY_CHANNEL_AND_STATUS`, `BY_DAY`, `BY_ORDER_LINE` and the `CONVERSIONS_`, `MONTH_START_`, `REPEAT_CUSTOMERS`, `WEEKDAYS`, `FREQUENT_VISITORS` and `WINTER_MONDAYS` tables as MetricFlow's recorded answers.
pub(crate) fn derived_answer(sql: &str) -> String {
    let directory = tempfile::tempdir().expect("temporary directory");
    let mut sql: String = sql.to_owned();
    for (table, file) in [
        (
            "BY_CHANNEL_AND_STATUS",
            "metricflow/revenue_by_channel_and_status.csv",
        ),
        (
            "BY_DAY",
            "metricflow/revenue_by_week_and_day_boundaries.csv",
        ),
        ("BY_ORDER_LINE", "metricflow/units_by_order_line.csv"),
        (
            "MONTH_START_REVENUE",
            "metricflow/revenue_since_month_start_by_day.csv",
        ),
        (
            "MONTH_START_STOCK",
            "metricflow/stock_at_month_start_by_day.csv",
        ),
        ("CONVERSIONS_MONTHLY", "metricflow/conversion_by_month.csv"),
        (
            "CONVERSIONS_DAILY",
            "metricflow/conversion_by_day_in_march.csv",
        ),
        (
            "CONVERSIONS_FROM_SALE_PAGES",
            "metricflow/conversion_from_sale_pages_by_quarter.csv",
        ),
        (
            "REPEAT_CUSTOMERS",
            "metricflow/repeat_customer_revenue_by_plan_tier.csv",
        ),
        ("WEEKDAYS", "metricflow/weekday_revenue_by_week.csv"),
        (
            "FREQUENT_VISITORS",
            "metricflow/revenue_of_frequent_visitors_by_region.csv",
        ),
        (
            "WINTER_MONDAYS",
            "metricflow/monday_revenue_in_december_and_january.csv",
        ),
    ] {
        let path: std::path::PathBuf = directory.path().join(format!("{table}.csv"));
        std::fs::write(&path, recorded_answer(file)).expect("write the answer");
        sql = sql.replace(
            table,
            &format!("read_csv('{}', header = true)", path.display()),
        );
    }
    let target: std::path::PathBuf = directory.path().join("derived.csv");
    duckdb::Connection::open_in_memory()
        .expect("open DuckDB")
        .execute_batch(&format!(
            "COPY ({sql}) TO '{}' (HEADER, DELIMITER ',')",
            target.display()
        ))
        .expect("derive the answer");
    std::fs::read_to_string(target).expect("read the derived answer")
}

/// `future` run to completion on a runtime of its own.
pub(crate) fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(future)
}

/// `sqlmetric dev` on the native project at `project` and the warehouse in `warehouse`, with `arguments`, once it accepts connections.
pub(crate) fn dev_server((project, warehouse): (&Path, &Path), arguments: &[&str]) -> DevServer {
    started_server(
        (project, warehouse),
        ("dev", "--port={port}"),
        (arguments, &[]),
    )
}

/// `sqlmetric serve` on the native project at `project` and the warehouse in `warehouse`, on 127.0.0.1, with `arguments`, once it accepts connections.
pub(crate) fn serve_server((project, warehouse): (&Path, &Path), arguments: &[&str]) -> DevServer {
    serve_server_at((project, warehouse), "--listen=127.0.0.1:{port}", arguments)
}

/// `sqlmetric serve` on the native project at `project` and the warehouse in `warehouse`, listening as `listen` says of the port `{port}` stands for, with `arguments`, once it accepts connections on 127.0.0.1.
pub(crate) fn serve_server_at(
    (project, warehouse): (&Path, &Path),
    listen: &str,
    arguments: &[&str],
) -> DevServer {
    started_server((project, warehouse), ("serve", listen), (arguments, &[]))
}

/// `sqlmetric <command>` serving the native project at `project` and the warehouse in `warehouse` on a free port, given as `listen` says of the port `{port}` stands for, with `arguments` and the environment variables `env`, once it accepts connections on 127.0.0.1.
fn started_server(
    (project, warehouse): (&Path, &Path),
    (command, listen): (&str, &str),
    (arguments, env): (&[&str], &[(&str, &str)]),
) -> DevServer {
    let port: u16 = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    let cache_home = tempfile::tempdir().expect("cache home");
    let child = Command::new(env!("CARGO_BIN_EXE_sqlmetric"))
        .env("XDG_CACHE_HOME", cache_home.path())
        .envs(env.iter().copied())
        .arg("--project-dir")
        .arg(project)
        .arg(command)
        .arg(format!(
            "--target={}",
            warehouse.join("shop.duckdb").display()
        ))
        .arg(listen.replace("{port}", &port.to_string()))
        .args(arguments)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("sqlmetric starts");
    let listening: bool = (0..600).any(|_| {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            false
        }
    });
    assert!(
        listening,
        "sqlmetric {command} accepts connections on port {port}"
    );
    DevServer {
        child,
        port,
        cache_home,
    }
}

/// The connection string for `server`.
pub(crate) fn dev_address(server: &DevServer) -> String {
    format!(
        "host=127.0.0.1 port={} user=analyst dbname=sqlmetric",
        server.port
    )
}

/// A client connected to `server`, sending `parameters`, such as `application_name=probe`, on connecting.
pub(crate) async fn dev_client_with(
    server: &DevServer,
    parameters: &str,
) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::connect(
        &format!("{} {parameters}", dev_address(server)),
        tokio_postgres::NoTls,
    )
    .await
    .expect("connect to sqlmetric dev");
    tokio::spawn(connection);
    client
}

/// A client connected to `server`.
pub(crate) async fn dev_client(server: &DevServer) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::connect(&dev_address(server), tokio_postgres::NoTls)
        .await
        .expect("connect to sqlmetric dev");
    tokio::spawn(connection);
    client
}

/// How many answers the result cache in `dir` keeps.
pub(crate) fn cached_answers(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .expect("read the cache directory")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .ends_with(".sqlmetric.parquet")
        })
        .count()
}

/// Waits until a target written just now is older than the time `sqlmetric dev` lets a change settle before keeping answers read from it.
pub(crate) fn let_target_settle() {
    std::thread::sleep(std::time::Duration::from_millis(2_500));
}

/// A client signed in to `server` with `token` as its password, or the error signing in fails with.
pub(crate) async fn serve_client(
    server: &DevServer,
    token: &str,
) -> Result<tokio_postgres::Client, tokio_postgres::Error> {
    let (client, connection) = tokio_postgres::connect(
        &format!("{} password={token}", dev_address(server)),
        tokio_postgres::NoTls,
    )
    .await?;
    tokio::spawn(connection);
    Ok(client)
}

/// A tokens file in `dir` naming each of `callers`, the SHA-256 of its token in hex, its name and its context as an inline TOML table.
pub(crate) fn tokens_file(dir: &Path, callers: &[(&str, &str, &str)]) -> std::path::PathBuf {
    let path: std::path::PathBuf = dir.join("tokens.toml");
    let text: String = callers
        .iter()
        .map(|(hash, name, context)| {
            format!("[tokens.{hash}]\nname = \"{name}\"\ncontext = {context}\n\n")
        })
        .collect();
    std::fs::write(&path, text).expect("write the tokens file");
    path
}

/// The SQLSTATE `result` fails with, or `ok` when it does not.
pub(crate) fn sqlstate<T>(result: &Result<T, tokio_postgres::Error>) -> String {
    result.as_ref().err().map_or_else(
        || "ok".to_owned(),
        |error| {
            error
                .as_db_error()
                .map_or_else(|| error.to_string(), |db| db.code().code().to_owned())
        },
    )
}

/// The SQLSTATE a client signing in to `server` with `password` fails with, else the one `sql` fails with, or `ok`.
pub(crate) async fn signed_in_sqlstate(server: &DevServer, password: &str, sql: &str) -> String {
    let signed_in = serve_client(server, password).await;
    let Ok(client) = signed_in else {
        return sqlstate(&signed_in);
    };
    sqlstate(&client.simple_query(sql).await)
}

/// The rows `sql` returns to a client signed in to `server` with `password`, as `dev_csv` writes them, or nothing when it cannot sign in.
pub(crate) async fn signed_in_csv(server: &DevServer, password: &str, sql: &str) -> String {
    let signed_in = serve_client(server, password).await;
    let Ok(client) = signed_in else {
        return String::new();
    };
    dev_csv(&client, sql).await
}

/// The values of the first column of `csv` after its header, each once, in order.
pub(crate) fn first_column(csv: &str) -> Vec<String> {
    let mut values: Vec<String> = csv
        .lines()
        .skip(1)
        .filter_map(|row| row.split(',').next().map(str::to_owned))
        .collect();
    values.dedup();
    values
}

/// A self-signed certificate for localhost and its key in `dir`, made with openssl, as `--tls-cert` and `--tls-key` arguments.
pub(crate) fn self_signed_certificate(dir: &Path) -> (String, String) {
    let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    let made: Output = Command::new("openssl")
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
        ])
        .args(["-subj", "/CN=localhost", "-keyout"])
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .output()
        .expect("openssl runs; see make test-drivers");
    assert!(made.status.success(), "openssl makes a certificate");
    (
        format!("--tls-cert={}", cert.display()),
        format!("--tls-key={}", key.display()),
    )
}

/// Whether psql signs in to `server` with `token` as its password and `sslmode` and answers `sql`, with its stdout and stderr.
pub(crate) fn psql_signed_in(
    server: &DevServer,
    (token, sslmode): (&str, &str),
    sql: &str,
) -> (bool, String, String) {
    let output: Output = Command::new("psql")
        .env("LC_ALL", "C")
        .env("PGPASSWORD", token)
        .args(["-X", "--csv", "-v", "ON_ERROR_STOP=1", "-d"])
        .arg(format!(
            "host=127.0.0.1 port={} dbname=sqlmetric user=analyst sslmode={sslmode}",
            server.port
        ))
        .args(["-c", sql])
        .output()
        .expect("psql runs; see make test-drivers");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// What `server` wrote to stdout and stderr, after stopping it.
pub(crate) fn dev_output(mut server: DevServer) -> (String, String) {
    let _ = server.child.kill();
    let _ = server.child.wait();
    let read = |stream: Option<&mut dyn Read>| -> String {
        let mut text: String = String::new();
        stream
            .map(|stream| stream.read_to_string(&mut text))
            .transpose()
            .expect("utf-8 output");
        text
    };
    let stdout: String = read(server.child.stdout.as_mut().map(|s| s as &mut dyn Read));
    let stderr: String = read(server.child.stderr.as_mut().map(|s| s as &mut dyn Read));
    (stdout, stderr)
}

/// The rows `sql` returns from `client` over the simple query protocol, as CSV with a header, every value as the server sent its text.
pub(crate) async fn dev_csv(client: &tokio_postgres::Client, sql: &str) -> String {
    let messages: Vec<tokio_postgres::SimpleQueryMessage> = client
        .simple_query(sql)
        .await
        .expect("the query is answered");
    messages_csv(&messages)
}

/// The rows of `messages`, a simple query's answer, as CSV with a header, every value as the server sent its text; empty when it answers no rows.
pub(crate) fn messages_csv(messages: &[tokio_postgres::SimpleQueryMessage]) -> String {
    let header = messages.iter().find_map(|message| {
        let tokio_postgres::SimpleQueryMessage::RowDescription(columns) = message else {
            return None;
        };
        Some(
            columns
                .iter()
                .map(|column| csv_field(column.name()))
                .collect::<Vec<String>>()
                .join(","),
        )
    });
    let rows = messages.iter().filter_map(|message| {
        let tokio_postgres::SimpleQueryMessage::Row(row) = message else {
            return None;
        };
        Some(
            (0..row.len())
                .map(|index| row.get(index).map(csv_field).unwrap_or_default())
                .collect::<Vec<String>>()
                .join(","),
        )
    });
    header
        .into_iter()
        .chain(rows)
        .map(|line| format!("{line}\n"))
        .collect()
}

/// The environment variable naming the pgjdbc jar the driver tests run their Java client with.
pub(crate) const PGJDBC_JAR: &str = "SQLMETRIC_PGJDBC_JAR";

/// The CSV the pgjdbc client prints for `step` against `server`: Metabase's catalog reads, a plain query or a prepared one, every field quoted as `dev_csv` quotes it.
pub(crate) fn pgjdbc_csv(server: &DevServer, step: &[&str]) -> String {
    let jar: String = std::env::var(PGJDBC_JAR)
        .unwrap_or_else(|_| panic!("{PGJDBC_JAR} names the pgjdbc jar; see make test-drivers"));
    let client: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cli/PgjdbcClient.java");
    let output: Output = Command::new("java")
        .arg("-cp")
        .arg(jar)
        .arg(client)
        .arg(server.port.to_string())
        .args(step)
        .output()
        .expect("java runs the pgjdbc client");
    assert!(
        output.status.success(),
        "the pgjdbc client answers {step:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf-8 rows")
}

pub(crate) const DRIVER_PYTHON: &str = "SQLMETRIC_PYTHON";

/// The CSV the SQLAlchemy and psycopg client prints for `step` against `server`: Superset's catalog reads, a plain query or a prepared one, every field quoted as `dev_csv` quotes it.
pub(crate) fn psycopg_csv(server: &DevServer, step: &[&str]) -> String {
    let python: String = std::env::var(DRIVER_PYTHON).unwrap_or_else(|_| {
        panic!("{DRIVER_PYTHON} names a Python with psycopg and SQLAlchemy; see make test-drivers")
    });
    let client: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cli/psycopg_client.py");
    let output: Output = Command::new(python)
        .arg(client)
        .arg(server.port.to_string())
        .args(step)
        .output()
        .expect("Python runs the psycopg client");
    assert!(
        output.status.success(),
        "the psycopg client answers {step:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf-8 rows")
}

/// The CSV the Npgsql 4.0.17 client prints for `step` against `server` from a machine in `time_zone`, where it shows each `timestamp with time zone`: Power BI's and Excel's catalog reads, a plain query or a prepared one, every field quoted as `dev_csv` quotes it. The client is built once, before the first run, so tests running at once do not build it together.
pub(crate) fn npgsql_csv(server: &DevServer, step: &[&str], time_zone: &str) -> String {
    static BUILT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    let client: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cli/NpgsqlClient.cs");
    BUILT.get_or_init(|| {
        let output: Output = Command::new("dotnet")
            .arg("build")
            .arg(&client)
            .output()
            .expect("dotnet builds the Npgsql client; see make test-drivers");
        assert!(
            output.status.success(),
            "the Npgsql client builds: {}",
            String::from_utf8_lossy(&output.stdout)
        );
    });
    let output: Output = Command::new("dotnet")
        .env("TZ", time_zone)
        .args(["run", "--no-build"])
        .arg(&client)
        .arg("--")
        .arg(server.port.to_string())
        .args(step)
        .output()
        .expect("dotnet runs the Npgsql client");
    assert!(
        output.status.success(),
        "the Npgsql client answers {step:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf-8 rows")
}

/// What psql prints with `--csv` for `script`, its meta-commands and queries read from standard input, against `server`, stopping at the first error; psql quotes a field only when it must.
pub(crate) fn psql_csv(server: &DevServer, script: &str) -> String {
    let mut psql: std::process::Child = Command::new("psql")
        .env("LC_ALL", "C")
        .args(["-X", "--csv", "-v", "ON_ERROR_STOP=1", "-d"])
        .arg(format!(
            "host=127.0.0.1 port={} dbname=sqlmetric user=analyst sslmode=disable",
            server.port
        ))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("psql runs; see make test-drivers");
    std::io::Write::write_all(
        &mut psql.stdin.take().expect("psql's standard input"),
        script.as_bytes(),
    )
    .expect("write the script to psql");
    let output: Output = psql.wait_with_output().expect("psql finishes");
    assert!(
        output.status.success(),
        "psql answers {script:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf-8 rows")
}

/// The CSV rows `sqlmetric query --target=<target> <arguments>` prints on the shop project; at least one row.
pub(crate) fn query_csv(target: &str, arguments: &[&str]) -> String {
    let arguments: Vec<&str> = ["query", target, "--format", "csv"]
        .into_iter()
        .chain(arguments.iter().copied())
        .collect();
    let (code, answered, stderr) = sqlmetric(&shop_root(), &arguments);
    assert_eq!(
        (code, answered.lines().count() > 1),
        (0, true),
        "sqlmetric query answers rows: {stderr}"
    );
    answered
}

/// `text` as one CSV field, quoted.
fn csv_field(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// The rows of `left` missing from `right` and those of `right` missing from `left`, each CSV read with DuckDB's detected types, so `1.50` and `1.5` are the same value.
pub(crate) fn csv_differences(left: &str, right: &str) -> Vec<String> {
    let directory = tempfile::tempdir().expect("temporary directory");
    let (left_path, right_path): (PathBuf, PathBuf) = (
        directory.path().join("left.csv"),
        directory.path().join("right.csv"),
    );
    std::fs::write(&left_path, left).expect("write the left rows");
    std::fs::write(&right_path, right).expect("write the right rows");
    let connection = duckdb::Connection::open_in_memory().expect("open DuckDB");
    let read = |path: &Path| {
        format!(
            "SELECT * FROM read_csv('{}', header = true)",
            path.display()
        )
    };
    let missing = |from: &Path, against: &Path, label: &str| -> Vec<String> {
        connection
            .prepare(&format!(
                "SELECT concat_ws(' | ', COLUMNS(*)) FROM ({} EXCEPT ALL {}) ORDER BY ALL",
                read(from),
                read(against)
            ))
            .expect("compare the rows")
            .query_map([], |row| row.get::<_, String>(0))
            .expect("read the differences")
            .map(|row| format!("{label}: {}", row.expect("a row")))
            .collect()
    };
    let mut differences: Vec<String> = missing(&left_path, &right_path, "only in dev");
    differences.extend(missing(&right_path, &left_path, "only in query"));
    differences
}

/// The rows `sql` answers over the warehouse `shop.duckdb` in `warehouse`, read without writing to it, as CSV with a header.
pub(crate) fn warehouse_csv(warehouse: &Path, sql: &str) -> String {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path: PathBuf = directory.path().join("rows.csv");
    let config = duckdb::Config::default()
        .access_mode(duckdb::AccessMode::ReadOnly)
        .expect("read only");
    duckdb::Connection::open_with_flags(warehouse.join("shop.duckdb"), config)
        .expect("open warehouse")
        .execute_batch(&format!("COPY ({sql}) TO '{}' (HEADER)", path.display()))
        .expect("answer the query over the warehouse");
    std::fs::read_to_string(&path).expect("read the rows")
}

/// The rows DuckDB's `query` answers over `rows`, the rows of `csv` read with DuckDB's detected types, such as `SELECT * FROM rows ORDER BY 2 DESC LIMIT 3`, written back as CSV.
pub(crate) fn shaped_csv(csv: &str, query: &str) -> String {
    let directory = tempfile::tempdir().expect("temporary directory");
    let (from, to): (PathBuf, PathBuf) = (
        directory.path().join("rows.csv"),
        directory.path().join("shaped.csv"),
    );
    std::fs::write(&from, csv).expect("write the rows");
    let connection = duckdb::Connection::open_in_memory().expect("open DuckDB");
    connection
        .execute_batch(&format!(
            "CREATE VIEW rows AS SELECT * FROM read_csv('{}', header = true); COPY ({query}) TO '{}' (HEADER)",
            from.display(),
            to.display()
        ))
        .expect("shape the rows");
    std::fs::read_to_string(&to).expect("read the shaped rows")
}

/// Where `left` and `right` differ row by row, in order, each CSV read with DuckDB's detected types, so `1.50` and `1.5` are the same value: each position whose rows differ, or that only one has.
pub(crate) fn ordered_csv_differences(left: &str, right: &str) -> Vec<String> {
    let numbered = |csv: &str| -> String {
        let shaped: String = shaped_csv(csv, "SELECT * FROM rows");
        let mut lines = shaped.lines();
        let header: String = format!("\"position\",{}\n", lines.next().unwrap_or_default());
        lines
            .enumerate()
            .map(|(index, line)| format!("{},{line}\n", index + 1))
            .fold(header, |numbered, row| numbered + &row)
    };
    csv_differences(&numbered(left), &numbered(right))
}

/// How `server` now differs from the outcomes `corpus`, a file under `tests/replay`, records for each query, one line per query: whether it answers, and with PostgreSQL's column names when PostgreSQL answers it, or the SQLSTATE and message dev refuses it with. Each query is prepared and run over the extended protocol, as Npgsql and pgjdbc send their catalog reads.
pub(crate) async fn replay_differences(server: &DevServer, corpus: &str) -> Vec<String> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/replay")
        .join(corpus);
    let text: String = std::fs::read_to_string(&path).expect("read the replay corpus");
    let corpus: toml::Table = text.parse().expect("the replay corpus is TOML");
    let queries = corpus["query"].as_array().expect("[[query]] entries");
    let client = dev_client(server).await;
    let mut differences: Vec<String> = Vec::new();
    for query in queries {
        let field = |key: &str| query.get(key).and_then(toml::Value::as_str);
        let (name, sql, recorded) = (
            field("name").expect("a name"),
            field("sql").expect("its sql"),
            field("dev").expect("its dev outcome"),
        );
        let postgres: Option<Vec<String>> = query.get("postgres_columns").map(|columns| {
            columns
                .as_array()
                .expect("a list of names")
                .iter()
                .map(|column| column.as_str().expect("a column name").to_owned())
                .collect()
        });
        let replayed: Result<Vec<String>, (String, String)> = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            replayed_columns(&client, sql),
        )
        .await
        .unwrap_or_else(|_| panic!("dev answers or refuses {name} within 30 seconds"));
        let columns: Option<Vec<String>> = replayed.as_ref().ok().cloned();
        assert!(
            !client.is_closed(),
            "dev keeps the connection open after {name}, so later queries are replayed too"
        );
        let outcome: &str = [
            (columns.is_none(), "fails"),
            (postgres.is_none(), "answers"),
            (columns == postgres, "same columns"),
            (true, "other columns"),
        ]
        .into_iter()
        .find_map(|(holds, outcome)| holds.then_some(outcome))
        .expect("the last outcome always holds");
        differences.extend((outcome != recorded).then(|| {
            format!("{name}: recorded {recorded:?}, dev now {outcome:?} with columns {columns:?}")
        }));
        differences.extend(
            (field("dev_error").is_some()
                && field("dev_error") != field("postgres_error")
                && field("fault").is_none())
            .then(|| {
                format!("{name}: dev's SQLSTATE differs from PostgreSQL's with no fault named")
            }),
        );
        differences.extend(
            replayed
                .as_ref()
                .err()
                .filter(|(code, message)| {
                    recorded == "fails"
                        && (Some(code.as_str()), Some(message.as_str()))
                            != (field("dev_error"), field("dev_message"))
                })
                .map(|(code, message)| {
                    format!(
                        "{name}: recorded {:?}: {:?}, dev now fails with {code:?}: {message:?}",
                        field("dev_error"),
                        field("dev_message")
                    )
                }),
        );
    }
    differences
}

/// How `server` now differs from the outcomes `corpus`, a file under `tests/replay` holding PostgreSQL's recorded answers, records for each query, one line per query: whether it answers, and with PostgreSQL's columns, column types and text rows when PostgreSQL answers it, or refuses it with PostgreSQL's SQLSTATE when PostgreSQL refuses it. Each query is sent over the simple protocol, as psql sends it, and its types are read both from that answer's row description and from a Describe of the prepared query, as pgjdbc and Npgsql read them.
pub(crate) async fn differential_differences(server: &DevServer, corpus: &str) -> Vec<String> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/replay")
        .join(corpus);
    let text: String = std::fs::read_to_string(&path).expect("read the differential corpus");
    let corpus: toml::Table = text.parse().expect("the differential corpus is TOML");
    let queries = corpus["query"].as_array().expect("[[query]] entries");
    let names: HashMap<u32, String> = recorded_type_names();
    let client = dev_client(server).await;
    let mut wire: std::net::TcpStream = wire_connection(server);
    let mut differences: Vec<String> = Vec::new();
    for query in queries {
        let field = |key: &str| query.get(key).and_then(toml::Value::as_str);
        let (name, sql, recorded) = (
            field("name").expect("a name"),
            field("sql").expect("its sql"),
            field("dev").expect("its dev outcome"),
        );
        assert!(
            query.get("postgres_columns").is_some() || field("postgres_error").is_some(),
            "{name} has PostgreSQL's answer recorded: run make bi-replay"
        );
        let postgres: Option<Vec<Vec<String>>> =
            query.get("postgres_columns").map(|_| recorded_table(query));
        let postgres_types: Option<Vec<String>> = query.get("postgres_types").map(text_values);
        let replayed: Result<WireAnswer, Refusal> = wire_table(&mut wire, sql, name);
        let refused_as_postgres: bool = replayed
            .as_ref()
            .err()
            .and_then(|(code, _)| code.as_deref())
            == field("postgres_error");
        let answered: Option<Vec<Vec<String>>> =
            replayed.as_ref().ok().map(|(table, _)| table.clone());
        let sent_types: Option<Vec<String>> = replayed
            .as_ref()
            .ok()
            .map(|(_, types)| type_texts(&names, types));
        let described_types: Option<Vec<String>> =
            client.prepare(sql).await.ok().map(|statement| {
                let types: Vec<(u32, i32)> = statement
                    .columns()
                    .iter()
                    .map(|column| (column.type_().oid(), column.type_modifier()))
                    .collect();
                type_texts(&names, &types)
            });
        assert!(
            !client.is_closed(),
            "dev keeps the connection open after {name}, so later queries are replayed too"
        );
        let typed_as_postgres: bool =
            sent_types == postgres_types && described_types == postgres_types;
        let outcome: &str = [
            (answered.is_none() && refused_as_postgres, "same error"),
            (answered.is_none(), "fails"),
            (postgres.is_none(), "answers"),
            (answered == postgres && typed_as_postgres, "same rows"),
            (true, "other rows"),
        ]
        .into_iter()
        .find_map(|(holds, outcome)| holds.then_some(outcome))
        .expect("the last outcome always holds");
        differences.extend((outcome != recorded).then(|| {
            format!(
                "{name}: recorded {recorded:?}, dev now {outcome:?} with {answered:?}, sent types {sent_types:?}, described types {described_types:?}"
            )
        }));
    }
    differences
}

/// How `server` now differs from the outcomes `corpus`, a file under `tests/replay` holding what dev did with each statement a BI tool sent, records, one line per statement: the columns and text rows it answered with, in the order a statement's `ORDER BY` sets and else in any order, or how many rows and their digest when it records `dev_row_count` and `dev_rows_sha256`, or the SQLSTATE and message it failed with. Each statement is sent over the simple protocol.
pub(crate) fn recorded_outcome_differences(server: &DevServer, corpus: &str) -> Vec<String> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/replay")
        .join(corpus);
    let text: String = std::fs::read_to_string(&path).expect("read the recorded corpus");
    let corpus: toml::Table = text.parse().expect("the recorded corpus is TOML");
    let queries = corpus["query"].as_array().expect("[[query]] entries");
    assert!(!queries.is_empty(), "{} records statements", path.display());
    let in_order = |table: Vec<Vec<String>>, sorted: bool| -> Vec<Vec<String>> {
        let mut rows: Vec<Vec<String>> = table.iter().skip(1).cloned().collect();
        rows.sort_by_key(|row| (!sorted).then(|| row.clone()));
        table.into_iter().take(1).chain(rows).collect()
    };
    let mut wire: std::net::TcpStream = wire_connection(server);
    queries
        .iter()
        .filter_map(|query| {
            let field = |key: &str| query.get(key).and_then(toml::Value::as_str);
            let name: &str = field("name").expect("a name");
            let sql: String = bound(field("sql").expect("its sql"), query.get("params"));
            let sorted: bool = sql
                .split_whitespace()
                .collect::<Vec<&str>>()
                .join(" ")
                .to_ascii_uppercase()
                .contains("ORDER BY");
            let counted: Option<i64> = query.get("dev_row_count").and_then(toml::Value::as_integer);
            let recorded: Result<Vec<Vec<String>>, Refusal> = query
                .get("dev_columns")
                .map(|columns| {
                    counted.map_or_else(
                        || {
                            std::iter::once(columns)
                                .chain(query["dev_rows"].as_array().expect("rows"))
                                .map(text_values)
                                .collect()
                        },
                        |count| {
                            vec![
                                text_values(columns),
                                vec![
                                    format!("{count} rows"),
                                    field("dev_rows_sha256").expect("a digest").to_owned(),
                                ],
                            ]
                        },
                    )
                })
                .map(|table| in_order(table, sorted && counted.is_none()))
                .ok_or_else(|| {
                    (
                        field("dev_error").map(str::to_owned),
                        field("dev_message").expect("a message").to_owned(),
                    )
                });
            assert_eq!(
                field("dev") == Some("answers"),
                recorded.is_ok(),
                "{name} records columns and rows, or their count, exactly when dev answers it"
            );
            let replayed: Result<Vec<Vec<String>>, Refusal> = wire_table(&mut wire, &sql, name)
                .map(|(table, _)| {
                    counted.map_or_else(
                        || in_order(table.clone(), sorted),
                        |_| {
                            vec![
                                table[0].clone(),
                                vec![
                                    format!("{} rows", table.len() - 1),
                                    rows_digest(&in_order(table.clone(), sorted)[1..]),
                                ],
                            ]
                        },
                    )
                });
            (replayed != recorded)
                .then(|| format!("{name}: recorded {recorded:?}, dev now {replayed:?}"))
        })
        .collect()
}

/// The SHA-256 `bi_flows.toml` records as `dev_rows_sha256` for `rows`, in their order, in hex, as DuckDB's `sha256` takes it: each value's text followed by U+001F, each row followed by U+001E.
fn rows_digest(rows: &[Vec<String>]) -> String {
    let text: String = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| format!("{value}\u{1f}"))
                .collect::<String>()
                + "\u{1e}"
        })
        .collect();
    duckdb::Connection::open_in_memory()
        .expect("an in-memory DuckDB")
        .query_row("SELECT sha256(?)", [text], |row| row.get(0))
        .expect("DuckDB's SHA-256 of the rows")
}

/// `sql` with each `$n` replaced by the `n`th of `params`, the text a tool bound it with, as an untyped literal, or NULL, which PostgreSQL types as it types an untyped text parameter.
fn bound(sql: &str, params: Option<&toml::Value>) -> String {
    let params: Vec<String> = params.map(text_values).unwrap_or_default();
    params
        .iter()
        .enumerate()
        .rev()
        .fold(sql.to_owned(), |sql, (index, value)| {
            let literal: String = Some(value).filter(|value| *value != "\\N").map_or_else(
                || "NULL".to_owned(),
                |value| format!("'{}'", value.replace('\'', "''")),
            );
            sql.replace(&format!("${}", index + 1), &literal)
        })
}

/// A differential query's recorded columns, then each of its recorded rows.
fn recorded_table(query: &toml::Value) -> Vec<Vec<String>> {
    std::iter::once(&query["postgres_columns"])
        .chain(query["postgres_rows"].as_array().expect("rows").iter())
        .map(text_values)
        .collect()
}

/// A TOML list of strings.
fn text_values(values: &toml::Value) -> Vec<String> {
    values
        .as_array()
        .expect("a list of strings")
        .iter()
        .map(|value| value.as_str().expect("a string").to_owned())
        .collect()
}

/// Each type's `typname` by its oid, as PostgreSQL 17 names it in the `pg_type` rows recorded for sqlmetric dev, so the names do not depend on dev's own answers.
fn recorded_type_names() -> HashMap<u32, String> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../sqlmetric-serve/src/dev/pg_catalog/pg_type.jsonl");
    std::fs::read_to_string(path)
        .expect("read the recorded pg_type rows")
        .lines()
        .skip(1)
        .map(|line| {
            let row: Vec<serde_json::Value> =
                serde_json::from_str(line).expect("a recorded pg_type row");
            let text = |index: usize| row[index].as_str().expect("a text value").to_owned();
            (text(0).parse().expect("an oid"), text(1))
        })
        .collect()
}

/// Column types as the differential corpus writes them: each `typname`, then `:` and its type modifier when it has one; a type PostgreSQL 17 does not know is written as its oid.
fn type_texts(names: &HashMap<u32, String>, types: &[(u32, i32)]) -> Vec<String> {
    types
        .iter()
        .map(|(oid, modifier)| {
            std::iter::once(
                names
                    .get(oid)
                    .cloned()
                    .unwrap_or_else(|| format!("oid {oid}")),
            )
            .chain((*modifier != -1).then(|| modifier.to_string()))
            .collect::<Vec<String>>()
            .join(":")
        })
        .collect()
}

/// A connection to `server` that speaks the PostgreSQL protocol directly, so a simple query's row description, which client libraries do not expose, can be read whole; a read waits at most 30 seconds.
fn wire_connection(server: &DevServer) -> std::net::TcpStream {
    use std::io::Write;
    let mut stream: std::net::TcpStream =
        std::net::TcpStream::connect(("127.0.0.1", server.port)).expect("connect to sqlmetric dev");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(30)))
        .expect("set a read timeout");
    let body: Vec<u8> = ["user", "analyst", "database", "sqlmetric", ""]
        .iter()
        .flat_map(|text| text.bytes().chain(std::iter::once(0)))
        .collect();
    let length: i32 = i32::try_from(body.len() + 8).expect("a short startup message");
    let startup: Vec<u8> = [&length.to_be_bytes()[..], &196_608_i32.to_be_bytes(), &body].concat();
    stream
        .write_all(&startup)
        .expect("send the startup message");
    let messages: Vec<(u8, Vec<u8>)> = wire_messages(&mut stream, "the startup");
    assert!(
        messages
            .iter()
            .all(|(kind, body)| *kind != b'E' && (*kind != b'R' || body[..4] == [0; 4])),
        "dev accepts the connection without a password: {messages:?}"
    );
    stream
}

/// The column names `stream` answers `sql`, the query `name`s, with over the simple protocol, then each row as the text it sent, a NULL as `\N`, together with each column's type oid and type modifier from its row description; the SQLSTATE, if it sends one, and the message it is refused with when it fails.
fn wire_table(
    stream: &mut std::net::TcpStream,
    sql: &str,
    name: &str,
) -> Result<WireAnswer, Refusal> {
    use std::io::Write;
    let length: i32 = i32::try_from(sql.len() + 5).expect("a short query");
    let query: Vec<u8> = [b"Q".as_slice(), &length.to_be_bytes(), sql.as_bytes(), &[0]].concat();
    stream.write_all(&query).expect("send the query");
    let messages: Vec<(u8, Vec<u8>)> = wire_messages(stream, name);
    let bodies = |wanted: u8| {
        messages
            .iter()
            .filter(move |(kind, _)| *kind == wanted)
            .map(|(_, body)| body.as_slice())
    };
    let refusal: Option<Refusal> = bodies(b'E').next().map(|body| {
        let field = |kind: u8| {
            body.split(|byte| *byte == 0)
                .find(|field| field.first() == Some(&kind))
                .map(|field| String::from_utf8_lossy(&field[1..]).into_owned())
        };
        (field(b'C'), field(b'M').unwrap_or_default())
    });
    let (names, types): (Vec<String>, Vec<(u32, i32)>) = bodies(b'T')
        .next()
        .map(|mut body| {
            (0..take_int16(&mut body))
                .map(|_| {
                    let name: String = take_text(&mut body);
                    let _place: &[u8] = take(&mut body, 6);
                    let oid: u32 =
                        u32::from_be_bytes(take(&mut body, 4).try_into().expect("4 bytes"));
                    let _length: &[u8] = take(&mut body, 2);
                    let modifier: i32 = take_int32(&mut body);
                    let _format: &[u8] = take(&mut body, 2);
                    (name, (oid, modifier))
                })
                .unzip()
        })
        .unwrap_or_default();
    let rows = bodies(b'D').map(|mut body| {
        (0..take_int16(&mut body))
            .map(|_| {
                usize::try_from(take_int32(&mut body)).map_or_else(
                    |_| "\\N".to_owned(),
                    |length| String::from_utf8_lossy(take(&mut body, length)).into_owned(),
                )
            })
            .collect::<Vec<String>>()
    });
    let table: Vec<Vec<String>> = std::iter::once(names).chain(rows).collect();
    refusal.map_or(Ok((table, types)), Err)
}

/// The messages `stream` sends until it is ready for the next query, each as its kind and its body; `waiting_on` names what dev answers in the panic when it takes longer than the read timeout.
fn wire_messages(stream: &mut std::net::TcpStream, waiting_on: &str) -> Vec<(u8, Vec<u8>)> {
    std::iter::repeat_with(|| {
        let mut head: [u8; 5] = [0; 5];
        stream
            .read_exact(&mut head)
            .unwrap_or_else(|error| panic!("dev answers or refuses {waiting_on} within 30 seconds and keeps the connection open: {error}"));
        let length: usize = usize::try_from(i32::from_be_bytes(head[1..].try_into().expect("4 bytes")) - 4)
            .expect("a message length");
        let mut body: Vec<u8> = vec![0; length];
        stream.read_exact(&mut body).expect("a whole message");
        (head[0], body)
    })
    .take_while(|(kind, _)| *kind != b'Z')
    .collect()
}

/// The next `count` bytes of a message body, which then starts after them.
fn take<'body>(body: &mut &'body [u8], count: usize) -> &'body [u8] {
    let (head, rest): (&[u8], &[u8]) = body.split_at(count);
    *body = rest;
    head
}

/// The next two-byte integer of a message body.
fn take_int16(body: &mut &[u8]) -> i16 {
    i16::from_be_bytes(take(body, 2).try_into().expect("2 bytes"))
}

/// The next four-byte integer of a message body.
fn take_int32(body: &mut &[u8]) -> i32 {
    i32::from_be_bytes(take(body, 4).try_into().expect("4 bytes"))
}

/// The next NUL-terminated string of a message body.
fn take_text(body: &mut &[u8]) -> String {
    let end: usize = body
        .iter()
        .position(|byte| *byte == 0)
        .expect("a terminated string");
    let text: String = String::from_utf8_lossy(take(body, end)).into_owned();
    let _nul: &[u8] = take(body, 1);
    text
}

/// The names of the columns `client` answers `sql` with, prepared then run, or None when it fails either. tokio-postgres reads every column in binary, so a query with a column of `aclitem`, which PostgreSQL has no binary output for and pgjdbc and Npgsql read as text, runs over the simple protocol instead.
async fn replayed_columns(
    client: &tokio_postgres::Client,
    sql: &str,
) -> Result<Vec<String>, (String, String)> {
    let refused = |error: tokio_postgres::Error| {
        let database = error.as_db_error();
        (
            database.map_or_else(String::new, |error| error.code().code().to_owned()),
            database.map_or_else(|| error.to_string(), |error| error.message().to_owned()),
        )
    };
    let statement: tokio_postgres::Statement = client.prepare(sql).await.map_err(refused)?;
    let text_only: bool = statement.columns().iter().any(|column| {
        matches!(
            *column.type_(),
            tokio_postgres::types::Type::ACLITEM | tokio_postgres::types::Type::ACLITEM_ARRAY
        )
    });
    if text_only {
        drop(client.simple_query(sql).await.map_err(refused)?);
    } else {
        drop(client.query(&statement, &[]).await.map_err(refused)?);
    }
    Ok(statement
        .columns()
        .iter()
        .map(|column| column.name().to_owned())
        .collect())
}

/// A port no process listens on at 127.0.0.1 now, for a server to listen on next.
pub(crate) fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port()
}

/// The status, headers and body `method` of `path` answers at 127.0.0.1:`port`, sending `token` as a bearer token when given and `body` as JSON.
pub(crate) async fn http_answer(
    port: u16,
    (method, path): (&str, &str),
    token: Option<&str>,
    body: &str,
) -> (u16, String, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream: tokio::net::TcpStream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("the HTTP server listens");
    let authorization: String = token.map_or_else(String::new, |token| {
        format!("Authorization: Bearer {token}\r\n")
    });
    let request: String = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
         {authorization}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("send the request");
    let mut answer: Vec<u8> = Vec::new();
    stream
        .read_to_end(&mut answer)
        .await
        .expect("read the answer");
    let answer: String = String::from_utf8(answer).expect("a UTF-8 answer");
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
    let status: u16 = head
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .expect("a status");
    (status, head.to_owned(), body.to_owned())
}

/// The status and JSON body MCP at 127.0.0.1:`port` answers the request `method` with `params`, signed in with `token` when given.
pub(crate) async fn mcp_answer(
    port: u16,
    token: Option<&str>,
    (method, params): (&str, serde_json::Value),
) -> (u16, serde_json::Value) {
    let request: serde_json::Value =
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let (status, _, body) = http_answer(port, ("POST", "/mcp"), token, &request.to_string()).await;
    (
        status,
        serde_json::from_str(&body).unwrap_or(serde_json::Value::Null),
    )
}

/// The rows `query_metrics` answers `sql` with at 127.0.0.1:`port` for `token`, as CSV with a header as `dev_csv` writes it, or the tool's error text when it refuses.
pub(crate) async fn mcp_query_csv(port: u16, token: &str, sql: &str) -> String {
    let (_, answer) = mcp_answer(
        port,
        Some(token),
        (
            "tools/call",
            serde_json::json!({"name": "query_metrics", "arguments": {"sql": sql}}),
        ),
    )
    .await;
    let result: &serde_json::Value = &answer["result"];
    let refusal: Option<String> = result["content"][0]["text"]
        .as_str()
        .filter(|_| result["isError"] != serde_json::Value::Bool(false))
        .map(str::to_owned);
    refusal.unwrap_or_else(|| tool_rows_csv(&result["structuredContent"]))
}

/// The columns and rows of a `query_metrics` answer, `rows`, as CSV with a header as `dev_csv` writes it.
fn tool_rows_csv(rows: &serde_json::Value) -> String {
    let header: String = rows["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|column| csv_field(column["name"].as_str().unwrap_or_default()))
        .collect::<Vec<String>>()
        .join(",");
    let lines = rows["rows"].as_array().into_iter().flatten().map(|row| {
        row.as_array()
            .into_iter()
            .flatten()
            .map(|value| value.as_str().map(csv_field).unwrap_or_default())
            .collect::<Vec<String>>()
            .join(",")
    });
    std::iter::once(header)
        .chain(lines)
        .map(|line| format!("{line}\n"))
        .collect()
}

/// An Ed25519 signing key made from the 32 bytes `seed`, and its public half as a JWK named `kid`, as an authorization server publishes it.
pub(crate) fn ed25519_key(seed: u8, kid: &str) -> (jsonwebtoken::EncodingKey, serde_json::Value) {
    let mut der: Vec<u8> = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend([seed; 32]);
    let key: jsonwebtoken::EncodingKey = jsonwebtoken::EncodingKey::from_ed_der(&der);
    let mut jwk: jsonwebtoken::jwk::Jwk =
        jsonwebtoken::jwk::Jwk::from_encoding_key(&key, jsonwebtoken::Algorithm::EdDSA)
            .expect("the public key of the signing key");
    jwk.common.key_id = Some(kid.to_owned());
    (key, serde_json::to_value(jwk).expect("the key as JSON"))
}

/// A JWT of `claims` signed with `key` by `algorithm`, naming `kid` in its header when given.
pub(crate) fn signed_token(
    (key, algorithm): (&jsonwebtoken::EncodingKey, jsonwebtoken::Algorithm),
    kid: Option<&str>,
    claims: &serde_json::Value,
) -> String {
    let mut header: jsonwebtoken::Header = jsonwebtoken::Header::new(algorithm);
    header.kid = kid.map(str::to_owned);
    jsonwebtoken::encode(&header, claims, key).expect("sign the token")
}

/// Seconds since the Unix epoch, as a token's `exp` and `nbf` count them.
pub(crate) fn epoch_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// An authorization server's key endpoint at 127.0.0.1 on the port it returns, answering every request with the JWKS document `keys` holds as it stands then, on a thread of its own until the tests end.
pub(crate) fn key_server(keys: std::sync::Arc<std::sync::Mutex<String>>) -> u16 {
    use std::io::{Read, Write};
    let listener: std::net::TcpListener =
        std::net::TcpListener::bind("127.0.0.1:0").expect("bind the key server");
    let port: u16 = listener.local_addr().expect("its address").port();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let mut socket: std::net::TcpStream = socket.expect("a key request");
            let mut request: Vec<u8> = vec![0; 4096];
            let _read = socket.read(&mut request);
            let document: String = keys.lock().expect("the published keys").clone();
            let response: String = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{document}",
                document.len()
            );
            let _written = socket.write_all(response.as_bytes());
        }
    });
    port
}

/// The location id connected tests read their project at.
pub(crate) const SQB_LOCATION: &str = "0190f2d4-5c6a-7b8c-9d0e-1f2a3b4c5d6e";

/// A SQLBuild server's semantic-document route at 127.0.0.1 on the port it returns, on a thread of its own until the tests end: a request without `key` as its bearer token, under the scheme written `Bearer` as DagNet accepts it, is answered 401, one whose If-None-Match names the ETag `published` holds then 304, and any other the document it holds, named by that ETag. The head of each request, lowercased, is kept in the list it returns.
pub(crate) fn semantic_server(
    published: std::sync::Arc<std::sync::Mutex<(String, String)>>,
    key: &'static str,
) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let listener: std::net::TcpListener =
        std::net::TcpListener::bind("127.0.0.1:0").expect("bind the SQLBuild server");
    let port: u16 = listener.local_addr().expect("its address").port();
    let seen: std::sync::Arc<std::sync::Mutex<Vec<String>>> = std::sync::Arc::default();
    let heads = std::sync::Arc::clone(&seen);
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let mut socket: std::net::TcpStream = socket.expect("a request");
            let mut request: Vec<u8> = vec![0; 8192];
            let read: usize = socket.read(&mut request).unwrap_or_default();
            let raw: String = String::from_utf8_lossy(&request[..read]).into_owned();
            let head: String = raw.to_lowercase();
            let (etag, document) = published.lock().expect("the published document").clone();
            let signed_in: bool = raw.lines().any(|line| {
                line.to_lowercase().starts_with("authorization:")
                    && line.ends_with(&format!(" Bearer {key}"))
            });
            let unchanged: bool = head.contains(&format!("if-none-match: {etag}"));
            heads.lock().expect("the requests seen").push(head);
            let served: [String; 2] = [
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{document}",
                    document.len()
                ),
                format!("HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\nConnection: close\r\n\r\n"),
            ];
            let answers: [String; 2] = [
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_owned(),
                served[usize::from(unchanged)].clone(),
            ];
            let response: &String = &answers[usize::from(signed_in)];
            let _written = socket.write_all(response.as_bytes());
        }
    });
    (port, seen)
}

/// Waits, for at most a minute, until the fake SQLBuild server that recorded `seen` has answered two requests beyond the `asked` it had answered. A connected server finishes serving each document it reads before it reads again, so by then it serves the document published before `asked` was counted, or has refused it.
pub(crate) fn follower_read_twice(seen: &std::sync::Mutex<Vec<String>>, asked: usize) {
    let read_twice: bool = (0..600).any(|_| {
        seen.lock().expect("the requests seen").len() >= asked + 2 || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            false
        }
    });
    assert!(
        read_twice,
        "the connected server read the SQLBuild server twice more within a minute, after {asked} reads"
    );
}

/// The shop project's `semantic.json` as SQLBuild publishes it.
pub(crate) fn whole_semantics() -> String {
    std::fs::read_to_string(shop_semantic_json().path().join("semantic.json"))
        .expect("read semantic.json")
}

/// The shop project's `semantic.json` cut short, so it is no JSON.
pub(crate) fn broken_semantics() -> String {
    let whole: String = whole_semantics();
    whole[..whole.len() / 2].to_owned()
}

/// The shop project's `semantic.json` without its finance view.
pub(crate) fn semantics_without_finance() -> String {
    let mut document: serde_json::Value = serde_json::from_str(&whole_semantics()).expect("JSON");
    document["documents"]
        .as_array_mut()
        .expect("documents")
        .iter_mut()
        .filter_map(|each| each.get_mut("semantic_view"))
        .filter_map(serde_json::Value::as_object_mut)
        .for_each(|views| {
            views.remove("finance");
        });
    document.to_string()
}

/// The `sqlmetric serve` arguments reading the shop project from the SQLBuild server at `server` at `SQB_LOCATION`, target `target`, every second.
pub(crate) fn connected_arguments(server: &str, target: &str) -> [String; 4] {
    [
        format!("--sqb-server={server}"),
        format!("--location={SQB_LOCATION}"),
        format!("--sqb-target={target}"),
        "--follow-seconds=1".to_owned(),
    ]
}

/// `sqlmetric serve` reading its project from the SQLBuild server on `port` with `key` in `SQLMETRIC_SQB_KEY`, on the shop warehouse in `warehouse`, with `arguments` besides, once it accepts connections.
pub(crate) fn connected_server(
    (port, key): (u16, &str),
    warehouse: &Path,
    arguments: &[&str],
) -> DevServer {
    let connected: [String; 4] = connected_arguments(&format!("http://127.0.0.1:{port}/"), "prod");
    let mut all: Vec<&str> = connected.iter().map(String::as_str).collect();
    all.extend_from_slice(arguments);
    started_server(
        (&shop_root(), warehouse),
        ("serve", "--listen=127.0.0.1:{port}"),
        (&all, &[("SQLMETRIC_SQB_KEY", key)]),
    )
}

/// The exit code and stderr of `sqlmetric serve` reading its project from the SQLBuild server at `server`, target `target`, with `key` in `SQLMETRIC_SQB_KEY`, when it stops before serving.
pub(crate) fn connected_refusal(
    ((server, target), key): ((&str, &str), &str),
    warehouse: &Path,
    tokens: &Path,
) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_sqlmetric"))
        .env("SQLMETRIC_SQB_KEY", key)
        .arg("serve")
        .arg(format!(
            "--target={}",
            warehouse.join("shop.duckdb").display()
        ))
        .arg(format!("--tokens={}", tokens.display()))
        .arg("--listen=127.0.0.1:0")
        .args(connected_arguments(server, target))
        .output()
        .expect("sqlmetric runs");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The CPU time, in seconds, the process `pid` spends over the next second, read from Linux's `/proc`; 0 where there is no `/proc`.
pub(crate) fn cpu_over_next_second(pid: u32) -> f64 {
    let ticks = || -> Option<u64> {
        let stat: String = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
        Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
    };
    let before: Option<u64> = ticks();
    std::thread::sleep(std::time::Duration::from_secs(1));
    ticks()
        .zip(before)
        .map_or(0.0, |(after, before)| (after - before) as f64 / 100.0)
}
