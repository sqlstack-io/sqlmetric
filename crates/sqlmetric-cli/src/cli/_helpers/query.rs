//! `sqlmetric compile` and `sqlmetric query` with query flags: plan a metric query, print or run its SQL.

use sqlmetric::context::models::ContextValue;
use sqlmetric::context::types::QueryContext;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};
use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::planner::models::{DialectSql, MetricQuery, PlannedQuery};
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::column_types::with_column_types;
use crate::cli::_helpers::output::{emit, json_text};
use crate::cli::constants::{EXECUTION_FAILURE, PROJECT_INVALID, QUERY_INVALID, USAGE_ERROR};
use crate::cli::models::{DialectArg, Format, QueryArgs, QueryCommandArgs, ResultFormat};

/// Prints the SQL answering the query to stdout, or its problems to stderr.
pub(crate) fn compile_query(
    loaded: &LoadedProject,
    (arguments, format): (&QueryArgs, Format),
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let (problems, outcome) = planned(loaded, arguments, &loaded.project);
    emit(stderr, &problems);
    let planned: PlannedQuery = match outcome {
        Ok(planned) => planned,
        Err(code) => return code,
    };
    let written: DialectSql = match sqlmetric::to_dialect(&planned, arguments.dialect.dialect()) {
        Ok(written) => written,
        Err(diagnostic) => {
            emit(stderr, &rendered(&[diagnostic]));
            return ExitCode::from(QUERY_INVALID);
        }
    };
    match format {
        Format::Text => emit(stdout, &statements(&written)),
        Format::Json => emit(
            stdout,
            &json_text(&json!({
                "dialect": written.dialect,
                "setup": written.setup,
                "sql": written.sql,
                "columns": planned.columns,
                "metrics": planned.metrics,
            })),
        ),
    }
    ExitCode::SUCCESS
}

/// The query as the planner writes it, or with setup statements first, each ended by a semicolon, for a SQL client to run in order.
fn statements(written: &DialectSql) -> String {
    if written.setup.is_empty() {
        return format!("{}\n", written.sql);
    }
    written
        .setup
        .iter()
        .chain(std::iter::once(&written.sql))
        .map(|statement| format!("{};\n", statement.trim_end().trim_end_matches(';')))
        .collect::<Vec<String>>()
        .join("\n")
}

/// Runs the query on the DuckDB database `--target`, planned with the column types the project omits read from it, and prints its rows, sorted, in `--format`, or writes them to `--output`.
pub(crate) fn run_query(
    loaded: &LoadedProject,
    command: &QueryCommandArgs,
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    if command.query.dialect != DialectArg::Duckdb {
        emit(
            stderr,
            "error: query runs on DuckDB; --dialect only chooses what compile writes\n",
        );
        return ExitCode::from(USAGE_ERROR);
    }
    if let Some(message) = usage_problem(command) {
        emit(stderr, message);
        return ExitCode::from(USAGE_ERROR);
    }
    let connection: duckdb::Connection = match read_only(&command.target) {
        Ok(connection) => connection,
        Err(message) => {
            emit(stderr, &format!("error: {message}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    let typed: SemanticProject = with_column_types(&loaded.project, &connection);
    let (problems, outcome) = planned(loaded, &command.query, &typed);
    emit(stderr, &problems);
    let planned: PlannedQuery = match outcome {
        Ok(planned) => planned,
        Err(code) => return code,
    };
    match answered(command, &planned, &connection) {
        Ok(Some(text)) => emit(stdout, &text),
        Ok(None) => {}
        Err(message) => {
            emit(stderr, &format!("error: {message}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    }
    ExitCode::SUCCESS
}

/// Why the `query` flags do not fit together, if they do not.
fn usage_problem(command: &QueryCommandArgs) -> Option<&'static str> {
    if command.format == ResultFormat::Parquet && command.output.is_none() {
        return Some("error: --format parquet writes a file; name it with --output\n");
    }
    if command
        .output
        .as_deref()
        .is_some_and(|output| same_file(output, &command.target))
    {
        return Some("error: --output names the --target database, which query only reads\n");
    }
    None
}

/// Whether `output` and `target` are one existing file, by device and inode, so symlinks, relative paths and hard links all match.
#[cfg(unix)]
fn same_file(output: &Path, target: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let identity = |path: &Path| std::fs::metadata(path).map(|meta| (meta.dev(), meta.ino()));
    matches!((identity(output), identity(target)), (Ok(output), Ok(target)) if output == target)
}

/// Whether `output` and `target` are one existing file, by canonical path.
#[cfg(not(unix))]
fn same_file(output: &Path, target: &Path) -> bool {
    matches!((std::fs::canonicalize(output), std::fs::canonicalize(target)), (Ok(output), Ok(target)) if output == target)
}

/// The result as text for stdout, or `None` once it is written to `--output`; or why the query failed.
fn answered(
    command: &QueryCommandArgs,
    planned: &PlannedQuery,
    connection: &duckdb::Connection,
) -> Result<Option<String>, String> {
    if let (ResultFormat::Parquet, Some(output)) = (command.format, &command.output) {
        let absolute: PathBuf = std::path::absolute(output)
            .map_err(|error| format!("cannot resolve {}: {error}", output.display()))?;
        let path: &str = absolute
            .to_str()
            .ok_or_else(|| format!("cannot write {}: the path is not UTF-8", output.display()))?;
        let sql: String = format!(
            "COPY ({}) TO '{}' (FORMAT parquet)",
            ordered(planned, false),
            path.replace('\'', "''")
        );
        connection
            .prepare(&sql)
            .and_then(|mut statement| statement.execute([]))
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }
    let rows: Vec<Vec<Option<String>>> = text_rows(connection, planned)?;
    let text: String = match command.format {
        ResultFormat::Table => table(&planned.columns, &rows),
        ResultFormat::Csv => csv(&planned.columns, &rows),
        ResultFormat::Json | ResultFormat::Parquet => json_rows(planned, &rows),
    };
    match &command.output {
        Some(output) => std::fs::write(output, text)
            .map(|()| None)
            .map_err(|error| format!("cannot write {}: {error}", output.display())),
        None => Ok(Some(text)),
    }
}

/// What to write to stderr, and the query planned over `project` or the exit code saying why there is none; `loaded` is checked as declared.
fn planned(
    loaded: &LoadedProject,
    arguments: &QueryArgs,
    project: &SemanticProject,
) -> (String, Result<PlannedQuery, ExitCode>) {
    if arguments.metrics.is_empty() && arguments.view.is_none() && arguments.sql.is_none() {
        let message: &str = "error: a metric query needs --metrics, --view or --sql; --group-by, \
             --where, --start-time and --end-time only shape one\n";
        return (message.to_owned(), Err(ExitCode::from(USAGE_ERROR)));
    }
    let project_problems: Vec<Diagnostic> = sqlmetric::project_diagnostics(loaded);
    let mut problems: String = rendered(&project_problems);
    if project_problems
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return (problems, Err(ExitCode::from(PROJECT_INVALID)));
    }
    let context: QueryContext = match query_context(&arguments.context) {
        Ok(context) => context,
        Err(message) => {
            problems.push_str(&message);
            return (problems, Err(ExitCode::from(QUERY_INVALID)));
        }
    };
    let outcome = match &arguments.sql {
        Some(sql) => sqlmetric::plan_sql(project, sql, &context),
        None => match metric_query(arguments, context) {
            Ok(query) => sqlmetric::plan_query(project, &query),
            Err(message) => {
                problems.push_str(&message);
                return (problems, Err(ExitCode::from(QUERY_INVALID)));
            }
        },
    };
    match outcome {
        Ok(planned) => (problems, Ok(planned)),
        Err(diagnostics) => {
            problems.push_str(&rendered(&diagnostics));
            (problems, Err(ExitCode::from(QUERY_INVALID)))
        }
    }
}

/// The metric query the structured flags ask, or why a `--where` cannot be read.
fn metric_query(arguments: &QueryArgs, context: QueryContext) -> Result<MetricQuery, String> {
    let mut filters: Vec<String> = Vec::new();
    for filter in &arguments.filters {
        match sqlmetric::translate_where(filter) {
            Ok(translated) => filters.push(translated),
            Err(message) => return Err(format!("error: --where {message}\n")),
        }
    }
    Ok(MetricQuery {
        view: arguments.view.clone(),
        metrics: arguments.metrics.clone(),
        group_by: arguments.group_by.clone(),
        filters,
        start_time: arguments.start_time.clone(),
        end_time: arguments.end_time.clone(),
        context,
    })
}

/// The caller context `--context KEY=VALUE` gives: a JSON number or boolean keeps its type, a JSON string such as `"12"` is its text, and anything else is text; a key may be given once.
fn query_context(entries: &[String]) -> Result<QueryContext, String> {
    let pairs: Vec<(String, ContextValue)> = context_pairs(entries)?;
    let context: QueryContext = pairs.iter().cloned().collect();
    if context.len() < pairs.len() {
        return Err("error: --context names a key twice\n".to_owned());
    }
    Ok(context)
}

/// Each `--context KEY=VALUE` as a key and its typed value, in order.
fn context_pairs(entries: &[String]) -> Result<Vec<(String, ContextValue)>, String> {
    entries
        .iter()
        .map(String::as_str)
        .map(context_pair)
        .collect()
}

/// One `--context KEY=VALUE` as its key and typed value.
fn context_pair(entry: &str) -> Result<(String, ContextValue), String> {
    match entry.split_once('=') {
        Some((key, value)) if !key.is_empty() => Ok((key.to_owned(), typed_value(value))),
        _ => Err(format!(
            "error: --context takes KEY=VALUE, not \"{entry}\"\n"
        )),
    }
}

/// Each diagnostic rendered on its own lines.
pub(crate) fn rendered(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| format!("{}\n", sqlmetric::render_diagnostic(diagnostic)))
        .collect()
}

/// A read-only connection to the DuckDB database `target`.
fn read_only(target: &Path) -> Result<duckdb::Connection, String> {
    let config = duckdb::Config::default()
        .access_mode(duckdb::AccessMode::ReadOnly)
        .map_err(|error| error.to_string())?;
    duckdb::Connection::open_with_flags(target, config)
        .map_err(|error| format!("cannot open {}: {error}", target.display()))
}

/// `planned` sorted by its typed values, each column cast to text when `as_text`.
fn ordered(planned: &PlannedQuery, as_text: bool) -> String {
    let quoted: Vec<String> = planned
        .columns
        .iter()
        .map(|column| format!("\"{}\"", column.replace('"', "\"\"")))
        .collect();
    let selected: Vec<String> = quoted
        .iter()
        .map(|column| match as_text {
            true => format!("CAST(result.{column} AS VARCHAR) AS {column}"),
            false => format!("result.{column}"),
        })
        .collect();
    let order: Vec<String> = quoted
        .iter()
        .map(|column| format!("result.{column}"))
        .collect();
    format!(
        "SELECT {}\nFROM (\n{}\n) AS result\nORDER BY {}",
        selected.join(", "),
        planned.sql,
        order.join(", ")
    )
}

/// The rows `planned` returns, each value as DuckDB writes it as text, sorted by the typed values.
fn text_rows(
    connection: &duckdb::Connection,
    planned: &PlannedQuery,
) -> Result<Vec<Vec<Option<String>>>, String> {
    let mut statement = connection
        .prepare(&ordered(planned, true))
        .map_err(|error| error.to_string())?;
    let width: usize = planned.columns.len();
    let mut rows = statement.query([]).map_err(|error| error.to_string())?;
    let mut values: Vec<Vec<Option<String>>> = Vec::new();
    while let Some(row) = rows.next().map_err(|error| error.to_string())? {
        let mut cells: Vec<Option<String>> = Vec::new();
        for index in 0..width {
            cells.push(
                row.get::<_, Option<String>>(index)
                    .map_err(|error| error.to_string())?,
            );
        }
        values.push(cells);
    }
    Ok(values)
}

/// The rows as aligned columns under a header and a rule.
fn table(columns: &[String], rows: &[Vec<Option<String>>]) -> String {
    let mut widths: Vec<usize> = columns
        .iter()
        .map(|column| column.chars().count())
        .collect();
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.as_deref().unwrap_or_default().chars().count());
        }
    }
    let mut text: String = aligned(
        &columns.iter().map(String::as_str).collect::<Vec<_>>(),
        &widths,
    );
    let rules: Vec<String> = widths.iter().map(|width| "-".repeat(*width)).collect();
    text.push_str(&aligned(
        &rules.iter().map(String::as_str).collect::<Vec<_>>(),
        &widths,
    ));
    for row in rows {
        let cells: Vec<&str> = row
            .iter()
            .map(|cell| cell.as_deref().unwrap_or_default())
            .collect();
        text.push_str(&aligned(&cells, &widths));
    }
    text
}

/// One table line: each cell padded to its column's width.
fn aligned(cells: &[&str], widths: &[usize]) -> String {
    let padded: Vec<String> = cells
        .iter()
        .zip(widths)
        .map(|(cell, width)| format!("{cell:<width$}"))
        .collect();
    format!("{}\n", padded.join("  ").trim_end())
}

/// The rows as CSV under a header row; nulls are empty.
fn csv(columns: &[String], rows: &[Vec<Option<String>>]) -> String {
    let mut text: String = csv_line(columns.iter().map(String::as_str));
    for row in rows {
        text.push_str(&csv_line(
            row.iter().map(|cell| cell.as_deref().unwrap_or_default()),
        ));
    }
    text
}

/// One CSV line, quoting the fields that need it.
fn csv_line<'cell>(cells: impl Iterator<Item = &'cell str>) -> String {
    let fields: Vec<String> = cells
        .map(|cell| {
            if cell.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", cell.replace('"', "\"\""))
            } else {
                cell.to_owned()
            }
        })
        .collect();
    format!("{}\n", fields.join(","))
}

/// The rows as a JSON array of objects, keys in the query's column order.
fn json_rows(planned: &PlannedQuery, rows: &[Vec<Option<String>>]) -> String {
    let objects: Vec<String> = rows
        .iter()
        .map(|row| json_object(&planned.columns, &planned.metrics, row))
        .collect();
    if objects.is_empty() {
        return "[]\n".to_owned();
    }
    format!("[\n  {}\n]\n", objects.join(",\n  "))
}

/// One row as a JSON object on one line.
fn json_object(columns: &[String], metrics: &[String], row: &[Option<String>]) -> String {
    let pairs: Vec<String> = columns
        .iter()
        .zip(row)
        .map(|(column, cell)| {
            format!(
                "{}: {}",
                Value::from(column.as_str()),
                json_cell(cell.as_deref(), metrics.contains(column))
            )
        })
        .collect();
    format!("{{{}}}", pairs.join(", "))
}

/// A cell as JSON: null, a number for a metric value a JSON number holds exactly, otherwise text.
fn json_cell(cell: Option<&str>, metric: bool) -> Value {
    match cell {
        None => Value::Null,
        Some(text) if metric => exact_number(text).unwrap_or_else(|| Value::from(text)),
        Some(text) => Value::from(text),
    }
}

/// `text` as a JSON number when an integer or a double holds it exactly, such as 258720.70 or DuckDB's 1e+20 but not 0.1234567890123456789.
fn exact_number(text: &str) -> Option<Value> {
    let digits: &str = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    };
    match (text.parse::<i64>(), text.parse::<f64>()) {
        (Ok(integer), _) => Some(Value::from(integer)),
        (_, Ok(float))
            if float.is_finite() && (text.contains(['e', 'E']) || float.to_string() == digits) =>
        {
            Some(Value::from(float))
        }
        _ => None,
    }
}

/// A `--context` value: a JSON number or boolean keeps its type, a JSON string is its text, and anything else is text.
fn typed_value(value: &str) -> ContextValue {
    match serde_json::from_str::<serde_json::Value>(value) {
        Ok(serde_json::Value::Bool(flag)) => ContextValue::Boolean(flag),
        Ok(serde_json::Value::String(text)) => ContextValue::Text(text),
        Ok(serde_json::Value::Number(number)) => match number.as_i64() {
            Some(integer) => ContextValue::Integer(integer),
            None => ContextValue::Decimal(value.to_owned()),
        },
        _ => ContextValue::Text(value.to_owned()),
    }
}
