//! The loader and the project methods `sqlmetric._native` offers, each answering in JSON.

use std::path::Path;

use pyo3::exceptions::PyValueError;
use pyo3::{PyResult, pyfunction, pymethods};
use serde::Serialize;
use sqlmetric::diagnostics::models::Diagnostic;

use crate::bindings::_helpers::answers::{compiled, exported};
use crate::bindings::_helpers::loading::loaded;
use crate::bindings::models::{Answer, NativeProject, QueryRequest};

/// The project at `path` in `format` (`sqlmetric`, `metricflow` or `sqlbuild`), and none with the JSON of the diagnostic saying why it cannot be read.
#[pyfunction]
pub(crate) fn load(format: &str, path: &str) -> PyResult<(Option<NativeProject>, String)> {
    match loaded(format, Path::new(path)) {
        Ok(loaded) => Ok((Some(NativeProject { loaded }), String::new())),
        Err(diagnostic) => Ok((None, json(&vec![diagnostic])?)),
    }
}

#[pymethods]
impl NativeProject {
    /// The project's diagnostics, errors and warnings, as JSON.
    fn diagnostics(&self) -> PyResult<String> {
        json(&sqlmetric::project_diagnostics(&self.loaded))
    }

    /// The project's views, metrics and models in short, as JSON.
    fn catalog(&self) -> PyResult<String> {
        json(&sqlmetric::project_catalog(&self.loaded.project))
    }

    /// Everything about each view, metric or model named `name`, as JSON.
    fn describe(&self, name: &str) -> PyResult<String> {
        json(&sqlmetric::describe(&self.loaded.project, name))
    }

    /// `query`, a query's JSON, compiled to `dialect`, as the JSON of the answer or of why there is none.
    fn compile(&self, query: &str, dialect: &str) -> PyResult<String> {
        let request: QueryRequest = serde_json::from_str(query)
            .map_err(|error| PyValueError::new_err(format!("unreadable query: {error}")))?;
        json(&answer(compiled(&self.loaded, request, dialect)))
    }

    /// The export of `view`, written in `dialect`, as the JSON of the answer or of why there is none.
    fn export(&self, view: &str, dialect: &str) -> PyResult<String> {
        json(&answer(exported(&self.loaded, view, dialect)))
    }
}

/// `outcome` as an answer.
fn answer<T>(outcome: Result<T, Vec<Diagnostic>>) -> Answer<T> {
    match outcome {
        Ok(value) => Answer::Ok(value),
        Err(diagnostics) => Answer::Error(diagnostics),
    }
}

/// `value` as JSON.
fn json(value: &impl Serialize) -> PyResult<String> {
    serde_json::to_string(value).map_err(|error| PyValueError::new_err(error.to_string()))
}
