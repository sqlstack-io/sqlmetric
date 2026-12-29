//! `run_cli`: parses the process arguments and runs the command.

use std::io::Write;
use std::process::ExitCode;

use clap::Parser;
use sqlmetric::planner::types::Dialect;
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::compile::compile_command;
use crate::cli::_helpers::column_types::with_column_types;
use crate::cli::_helpers::dev::dev_command;
use crate::cli::_helpers::export::compile_export;
use crate::cli::_helpers::query::{compile_query, read_only, run_query};
use crate::cli::_helpers::schema::schema_command;
use crate::cli::_helpers::serve::{connected_serve, serve_command};
use crate::cli::_helpers::source::read_source;
use crate::cli::constants::{EXECUTION_FAILURE, LOAD_FAILURE, USAGE_ERROR};
use crate::cli::models::{Cli, Command};

/// Runs `sqlmetric` with the process arguments, writing results to stdout and problems to stderr.
pub fn run_cli() -> ExitCode {
    let cli: Cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if error.use_stderr() => {
            let _ = error.print();
            return ExitCode::from(USAGE_ERROR);
        }
        Err(help) => {
            let _ = help.print();
            return ExitCode::SUCCESS;
        }
    };
    let mut stdout = std::io::stdout().lock();
    let mut stderr = std::io::stderr().lock();
    if let Some(served) = connected_serve(&cli, (&mut stdout, &mut stderr)) {
        return served;
    }
    let mut loaded: LoadedProject = match read_source(&cli.source) {
        Ok(loaded) => loaded,
        Err(error) => {
            let _ = writeln!(stderr, "error: {error}");
            return ExitCode::from(LOAD_FAILURE);
        }
    };
    if let Command::Compile(arguments) = &cli.command
        && let Some(target) = &arguments.target
    {
        let connection = match read_only(target) {
            Ok(connection) => connection,
            Err(message) => {
                let _ = writeln!(stderr, "error: {message}");
                return ExitCode::from(EXECUTION_FAILURE);
            }
        };
        loaded.project = with_column_types(&loaded.project, &connection);
    }
    match &cli.command {
        Command::Compile(arguments)
            if arguments.export && arguments.query.dialect != Dialect::Duckdb =>
        {
            let _ = writeln!(
                stderr,
                "error: --export writes DuckDB statements; --dialect only chooses what a compiled query writes"
            );
            ExitCode::from(USAGE_ERROR)
        }
        Command::Compile(arguments) if arguments.export => compile_export(
            &loaded,
            (
                arguments.query.view.as_deref().unwrap_or_default(),
                arguments.output.chosen(),
            ),
            (&mut stdout, &mut stderr),
        ),
        Command::Compile(arguments) if arguments.query.is_set() => compile_query(
            &loaded,
            (&arguments.query, arguments.output.chosen()),
            (&mut stdout, &mut stderr),
        ),
        Command::Compile(arguments) => compile_command(
            &loaded,
            arguments.output.chosen(),
            (&mut stdout, &mut stderr),
        ),
        Command::Query(arguments) => run_query(&loaded, arguments, (&mut stdout, &mut stderr)),
        Command::Schema(arguments) => {
            schema_command(&loaded, arguments, (&mut stdout, &mut stderr))
        }
        Command::Dev(arguments) => dev_command(&loaded, arguments, (&mut stdout, &mut stderr)),
        Command::Serve(arguments) => {
            serve_command(&loaded, (arguments, None), (&mut stdout, &mut stderr))
        }
    }
}
