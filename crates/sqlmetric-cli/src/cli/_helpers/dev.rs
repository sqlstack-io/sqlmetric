//! `sqlmetric dev`: serve the semantic views on 127.0.0.1.

use std::io::Write;
use std::process::ExitCode;

use sqlmetric::context::types::QueryContext;
use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::project::models::LoadedProject;
use sqlmetric_serve::dev::constants::DEV_HOST;
use sqlmetric_serve::dev::errors::ServeError;
use sqlmetric_serve::dev::models::DevSession;

use crate::cli::_helpers::column_types::with_column_types;
use crate::cli::_helpers::output::emit;
use crate::cli::_helpers::query::{query_context, read_only};
use crate::cli::constants::{EXECUTION_FAILURE, PROJECT_INVALID, QUERY_INVALID};
use crate::cli::models::DevArgs;

/// Lists the project's semantic views on 127.0.0.1 at `--port` until the process stops, naming what it serves on stdout and what it leaves out on stderr; fails when the project, the context or the warehouse is unusable.
pub(crate) fn dev_command(
    loaded: &LoadedProject,
    arguments: &DevArgs,
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let problems: Vec<Diagnostic> = sqlmetric::project_diagnostics(loaded);
    emit(stderr, &sqlmetric::render_diagnostics(&problems));
    if problems
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return ExitCode::from(PROJECT_INVALID);
    }
    let context: QueryContext = match query_context(&arguments.context) {
        Ok(context) => context,
        Err(message) => {
            emit(stderr, &message);
            return ExitCode::from(QUERY_INVALID);
        }
    };
    let connection: duckdb::Connection = match read_only(&arguments.target) {
        Ok(connection) => connection,
        Err(message) => {
            emit(stderr, &format!("error: {message}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    let typed: SemanticProject = with_column_types(&loaded.project, &connection);
    let session: DevSession = match sqlmetric_serve::dev_session(&typed, &connection, &context) {
        Ok(session) => session,
        Err(error) => {
            if let ServeError::NoViews { omitted } = &error {
                emit(stderr, &left_out_warnings(omitted));
            }
            emit(stderr, &format!("error: {error}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    drop(connection);
    emit(stderr, &left_out_warnings(&session.omitted));
    emit(
        stdout,
        &format!(
            "Starting on {DEV_HOST}:{} with {}, without signing anyone in: {}\n",
            arguments.port,
            plural_views(session.views.len()),
            session.views.join(", ")
        ),
    );
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            emit(stderr, &format!("error: {error}\n"));
            return ExitCode::from(EXECUTION_FAILURE);
        }
    };
    match runtime.block_on(sqlmetric_serve::serve_dev(session, arguments.port)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            emit(stderr, &format!("error: {error}\n"));
            ExitCode::from(EXECUTION_FAILURE)
        }
    }
}

/// One warning line for each view or column left out.
fn left_out_warnings(omitted: &[String]) -> String {
    omitted
        .iter()
        .map(|left_out| format!("warning: left out {left_out}\n"))
        .collect()
}

/// `1 semantic view`, `5 semantic views`.
fn plural_views(count: usize) -> String {
    if count == 1 {
        "1 semantic view".to_owned()
    } else {
        format!("{count} semantic views")
    }
}
