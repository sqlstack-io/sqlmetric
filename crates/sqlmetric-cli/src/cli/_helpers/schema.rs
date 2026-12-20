//! `sqlmetric schema [name]`: the project's catalog, or one definition in full.

use std::io::Write;
use std::process::ExitCode;

use sqlmetric::catalog::models::{Catalog, Detail};
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::output::emit;
use crate::cli::constants::NOT_FOUND;
use crate::cli::models::{Format, SchemaArgs};

/// Writes the catalog, or every view, metric and model the name names; fails on an unknown name.
pub(crate) fn schema_command(
    loaded: &LoadedProject,
    arguments: &SchemaArgs,
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let format: Format = arguments.output.chosen();
    let Some(name) = &arguments.name else {
        let catalog: Catalog = sqlmetric::project_catalog(&loaded.project);
        emit(stdout, &sqlmetric::render_catalog(&catalog, format.into()));
        return ExitCode::SUCCESS;
    };
    let details: Vec<Detail> = sqlmetric::describe(&loaded.project, name);
    if details.is_empty() {
        let message: String = format!(
            "error: \"{name}\" names no view, metric or semantic model; run `sqlmetric schema` to list them\n"
        );
        emit(stderr, &message);
        return ExitCode::from(NOT_FOUND);
    }
    emit(stdout, &sqlmetric::render_details(&details, format.into()));
    ExitCode::SUCCESS
}
