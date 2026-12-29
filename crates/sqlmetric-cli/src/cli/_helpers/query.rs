//! `sqlmetric compile` and `sqlmetric query` with query flags: plan a metric query, print or run its SQL.

use sqlmetric::context::models::ContextValue;
use sqlmetric::context::types::QueryContext;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::ir::models::OrderKey;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::ir::types::ProjectFormat;
use sqlmetric::planner::models::{DialectSql, MetricQuery, PlannedQuery};
use sqlmetric::planner::types::{Dialect, Planning};
use sqlmetric::project::models::LoadedProject;
use sqlmetric::render::types::RowFormat;

use crate::cli::_helpers::column_types::with_column_types;
use crate::cli::_helpers::output::emit;
use crate::cli::constants::{EXECUTION_FAILURE, PROJECT_INVALID, QUERY_INVALID, USAGE_ERROR};
use crate::cli::models::{Format, QueryArgs, QueryCommandArgs, ResultFormat};

/// Prints the SQL answering the query to stdout, or its problems to stderr.
pub(crate) fn compile_query(
    loaded: &LoadedProject,
    (arguments, format, planning): (&QueryArgs, Format, Planning),
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let (problems, outcome) = planned(loaded, arguments, (&loaded.project, planning));
    emit(stderr, &problems);
    let planned: PlannedQuery = match outcome {
        Ok(planned) => planned,
        Err(code) => return code,
    };
    let written: DialectSql =
        match sqlmetric::planner::main::translate::translate(&planned, arguments.dialect, planning)
        {
            Ok(written) => written,
            Err(diagnostic) => {
                emit(stderr, &sqlmetric::render_diagnostics(&[diagnostic]));
                return ExitCode::from(QUERY_INVALID);
            }
        };
    emit(
        stdout,
        &sqlmetric::render_compiled(&planned, &written, format.into()),
    );
    ExitCode::SUCCESS
}

/// Runs the query on the DuckDB database `--target`, planned with the column types the project omits read from it, and prints its rows, sorted, in `--format`, or writes them to `--output`.
pub(crate) fn run_query(
    mut loaded: LoadedProject,
    command: &QueryCommandArgs,
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    if command.query.dialect != Dialect::Duckdb {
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
    if loaded.project.format == ProjectFormat::MetricFlow {
        for (model, resolved) in loaded
            .project
            .semantic_models
            .iter_mut()
            .zip(&typed.semantic_models)
        {
            if model.columns_partial {
                model.clone_from(resolved);
            }
        }
    }
    let (problems, outcome) = planned(&loaded, &command.query, (&typed, Planning::Duckdb));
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
            sqlmetric::sorted_sql(planned, false),
            path.replace('\'', "''")
        );
        connection
            .prepare(&sql)
            .and_then(|mut statement| statement.execute([]))
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }
    let rows: Vec<Vec<Option<String>>> = text_rows(connection, planned)?;
    let format: RowFormat = match command.format {
        ResultFormat::Table => RowFormat::Table,
        ResultFormat::Csv => RowFormat::Csv,
        ResultFormat::Json | ResultFormat::Parquet => RowFormat::Json,
    };
    let text: String = sqlmetric::render_rows(planned, &rows, format);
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
    (project, planning): (&SemanticProject, Planning),
) -> (String, Result<PlannedQuery, ExitCode>) {
    if arguments.metrics.is_empty() && arguments.view.is_none() && arguments.sql.is_none() {
        let message: &str = "error: a metric query needs --metrics, --view or --sql; --group-by, \
             --where, --start-time and --end-time only shape one\n";
        return (message.to_owned(), Err(ExitCode::from(USAGE_ERROR)));
    }
    let project_problems: Vec<Diagnostic> = sqlmetric::project_diagnostics(loaded);
    let mut problems: String = sqlmetric::render_diagnostics(&project_problems);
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
        Some(sql) => planning.plan_sql(project, sql, &context),
        None => match metric_query(arguments, context) {
            Ok(query) => planning.plan_query(project, &query),
            Err(message) => {
                problems.push_str(&message);
                return (problems, Err(ExitCode::from(QUERY_INVALID)));
            }
        },
    };
    match outcome {
        Ok(planned) => (problems, Ok(planned)),
        Err(diagnostics) => {
            problems.push_str(&sqlmetric::render_diagnostics(&diagnostics));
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
        order_by: arguments
            .order
            .iter()
            .map(|name| match name.strip_prefix('-') {
                Some(descending) => OrderKey {
                    name: descending.to_owned(),
                    descending: true,
                },
                None => OrderKey {
                    name: name.clone(),
                    descending: false,
                },
            })
            .collect(),
        limit: arguments.limit,
    })
}

/// The caller context `--context KEY=VALUE` gives: a JSON number or boolean keeps its type, a JSON string such as `"12"` is its text, and anything else is text; a key may be given once.
pub(crate) fn query_context(entries: &[String]) -> Result<QueryContext, String> {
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

/// A read-only connection to the DuckDB database `target`.
pub(crate) fn read_only(target: &Path) -> Result<duckdb::Connection, String> {
    let config = duckdb::Config::default()
        .access_mode(duckdb::AccessMode::ReadOnly)
        .map_err(|error| error.to_string())?;
    duckdb::Connection::open_with_flags(target, config)
        .map_err(|error| format!("cannot open {}: {error}", target.display()))
}

/// The rows `planned` returns, each value as DuckDB writes it as text, sorted by the typed values.
fn text_rows(
    connection: &duckdb::Connection,
    planned: &PlannedQuery,
) -> Result<Vec<Vec<Option<String>>>, String> {
    let mut statement = connection
        .prepare(&sqlmetric::sorted_sql(planned, true))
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
