//! `sqlmetric`: the command line.

use std::process::ExitCode;

use sqlmetric_cli::cli::main::run_cli::run_cli;

fn main() -> ExitCode {
    run_cli()
}
