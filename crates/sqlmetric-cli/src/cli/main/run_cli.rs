//! `run_cli`: parses the process arguments and runs the command.

use std::io::Write;
use std::process::ExitCode;

use clap::Parser;
use sqlmetric::planner::types::Dialect;
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::compile::compile_command;
use crate::cli::_helpers::dev::dev_command;
use crate::cli::_helpers::query::run_query;
use crate::cli::_helpers::schema::schema_command;
use crate::cli::_helpers::serve::{connected_serve, serve_command};
use crate::cli::_helpers::source::read_source;
use crate::cli::constants::{LOAD_FAILURE, SERVE_NEEDS_HTTP, USAGE_ERROR};
use crate::cli::models::{Cli, Command};

/// Runs `sqlmetric` with the process arguments, writing results to stdout and problems to stderr.
pub fn run_cli() -> ExitCode {
    let cli: Cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if error.use_stderr() => {
            if misses_http(&error) {
                let _ = writeln!(std::io::stderr(), "error: {SERVE_NEEDS_HTTP}");
            }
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
    let loaded: LoadedProject = match read_source(&cli.source) {
        Ok(loaded) => loaded,
        Err(error) => {
            let _ = writeln!(stderr, "error: {error}");
            return ExitCode::from(LOAD_FAILURE);
        }
    };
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
        Command::Compile(arguments) => {
            compile_command(loaded, arguments, (&mut stdout, &mut stderr))
        }
        Command::Query(arguments) => run_query(loaded, arguments, (&mut stdout, &mut stderr)),
        Command::Schema(arguments) => {
            schema_command(&loaded, arguments, (&mut stdout, &mut stderr))
        }
        Command::Dev(arguments) => dev_command(&loaded, arguments, (&mut stdout, &mut stderr)),
        Command::Serve(arguments) => {
            serve_command(&loaded, (arguments, None), (&mut stdout, &mut stderr))
        }
    }
}

/// Whether `error` is clap's refusal of `sqlmetric serve` without `--http`, which `SERVE_NEEDS_HTTP` explains first.
fn misses_http(error: &clap::Error) -> bool {
    error.kind() == clap::error::ErrorKind::MissingRequiredArgument
        && matches!(
            error.get(clap::error::ContextKind::InvalidArg),
            Some(clap::error::ContextValue::Strings(missing))
                if missing.iter().any(|argument| argument.starts_with("--http"))
        )
}
