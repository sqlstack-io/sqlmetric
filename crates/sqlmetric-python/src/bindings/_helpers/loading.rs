//! Reading a project in the format Python names.

use std::path::Path;

use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::project::errors::LoadError;
use sqlmetric::project::models::LoadedProject;

use crate::bindings::constants::{METRICFLOW_FORMAT, NATIVE_FORMAT, SQLBUILD_FORMAT};

/// The project at `path` in `format`: a SQLMetric project directory, MetricFlow's `semantic_manifest.json` or SQLBuild's `semantic.json`; or why it cannot be read, as SM017.
pub(crate) fn loaded(format: &str, path: &Path) -> Result<LoadedProject, Diagnostic> {
    let read: Result<LoadedProject, LoadError> = match format {
        NATIVE_FORMAT => sqlmetric::load_project(path),
        METRICFLOW_FORMAT => sqlmetric::load_manifest(path),
        SQLBUILD_FORMAT => sqlmetric::load_sqlbuild(path),
        other => {
            return Err(unreadable(format!(
                "\"{other}\" is not a project format; use {NATIVE_FORMAT}, {METRICFLOW_FORMAT} or {SQLBUILD_FORMAT}"
            )));
        }
    };
    read.map_err(|error: LoadError| unreadable(error.to_string()))
}

/// SM017 saying why a project cannot be read.
fn unreadable(message: String) -> Diagnostic {
    Diagnostic::error(DiagnosticCode::UnreadableProject, message, None)
}
