//! `sqlmetric compile` and `sqlmetric query` with query flags: plan a metric query, print or run its SQL.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use serde_json::{Value, json};
use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::planner::models::{DialectSql, MetricQuery, PlannedQuery};
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::output::{emit, json_text};
use crate::cli::constants::{EXECUTION_FAILURE, PROJECT_INVALID, QUERY_INVALID, USAGE_ERROR};
use crate::cli::models::{DialectArg, Format, QueryArgs, ResultFormat};

/// Prints the SQL answering the query to stdout, or its problems to stderr.
pub(crate) fn compile_query(
    loaded: &LoadedProject,
    (arguments, format): (&QueryArgs, Format),
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let (problems, outcome) = planned(loaded, arguments);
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

/// The setup statements and the query, each ended by a semicolon, for a SQL client to run in order.
fn statements(written: &DialectSql) -> String {
    written
        .setup
        .iter()
        .chain(std::iter::once(&written.sql))
        .map(|statement| format!("{};\n", statement.trim_end().trim_end_matches(';')))
        .collect::<Vec<String>>()
        .join("\n")
}

/// Runs the query on the DuckDB database `target` and prints its rows, sorted, in `format`.
pub(crate) fn run_query(
    loaded: &LoadedProject,
    (arguments, target, format): (&QueryArgs, &Path, ResultFormat),
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    if arguments.dialect != DialectArg::Duckdb {
        emit(
            stderr,
            "error: query runs on DuckDB; --dialect only chooses what compile writes\n",
        );
        return ExitCode::from(USAGE_ERROR);
    }
    let (problems, outcome) = planned(loaded, arguments);
    emit(stderr, &problems);
    let planned: PlannedQuery = match outcome {
        Ok(planned) => planned,
        Err(code) => return code,
    };
    let rows: Vec<Vec<Option<String>>> = match execute(target, &planned) {
        Ok(rows) => rows,
        Err(message) => {
            emit(stderr, &format!("error: {message}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    let text: String = match format {
        ResultFormat::Table => table(&planned.columns, &rows),
        ResultFormat::Csv => csv(&planned.columns, &rows),
        ResultFormat::Json => json_rows(&planned, &rows),
    };
    emit(stdout, &text);
    ExitCode::SUCCESS
}

/// What to write to stderr, and the planned query or the exit code saying why there is none.
fn planned(
    loaded: &LoadedProject,
    arguments: &QueryArgs,
) -> (String, Result<PlannedQuery, ExitCode>) {
    if arguments.metrics.is_empty() && arguments.view.is_none() {
        let message: &str = "error: a metric query needs --metrics or --view; --group-by, --where, \
             --start-time and --end-time only shape one\n";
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
    let mut filters: Vec<String> = Vec::new();
    for filter in &arguments.filters {
        match sqlmetric::translate_where(filter) {
            Ok(translated) => filters.push(translated),
            Err(message) => {
                problems.push_str(&format!("error: --where {message}\n"));
                return (problems, Err(ExitCode::from(QUERY_INVALID)));
            }
        }
    }
    let query: MetricQuery = MetricQuery {
        view: arguments.view.clone(),
        metrics: arguments.metrics.clone(),
        group_by: arguments.group_by.clone(),
        filters,
        start_time: arguments.start_time.clone(),
        end_time: arguments.end_time.clone(),
    };
    match sqlmetric::plan_query(&loaded.project, &query) {
        Ok(planned) => (problems, Ok(planned)),
        Err(diagnostics) => {
            problems.push_str(&rendered(&diagnostics));
            (problems, Err(ExitCode::from(QUERY_INVALID)))
        }
    }
}

/// Each diagnostic rendered on its own lines.
fn rendered(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| format!("{}\n", sqlmetric::render_diagnostic(diagnostic)))
        .collect()
}

/// The rows `planned` returns on `target`, each value as DuckDB writes it as text, sorted by the typed values.
fn execute(target: &Path, planned: &PlannedQuery) -> Result<Vec<Vec<Option<String>>>, String> {
    let config = duckdb::Config::default()
        .access_mode(duckdb::AccessMode::ReadOnly)
        .map_err(|error| error.to_string())?;
    let connection = duckdb::Connection::open_with_flags(target, config)
        .map_err(|error| format!("cannot open {}: {error}", target.display()))?;
    let quoted: Vec<String> = planned
        .columns
        .iter()
        .map(|column| format!("\"{}\"", column.replace('"', "\"\"")))
        .collect();
    let texts: Vec<String> = quoted
        .iter()
        .map(|column| format!("CAST(result.{column} AS VARCHAR) AS {column}"))
        .collect();
    let order: Vec<String> = quoted
        .iter()
        .map(|column| format!("result.{column}"))
        .collect();
    let sql: String = format!(
        "SELECT {}\nFROM (\n{}\n) AS result\nORDER BY {}",
        texts.join(", "),
        planned.sql,
        order.join(", ")
    );
    let mut statement = connection
        .prepare(&sql)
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
