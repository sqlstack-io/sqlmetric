//! `native_module`: the `sqlmetric._native` module the `sqlmetric` package wraps.

use pyo3::types::{PyModule, PyModuleMethods};
use pyo3::{Bound, PyResult, pymodule, wrap_pyfunction};

use crate::bindings::_helpers::project_methods::load;
use crate::bindings::models::NativeProject;

/// Adds the module's loader, its project type and its version.
#[pymodule(name = "_native")]
pub fn native_module(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeProject>()?;
    module.add_function(wrap_pyfunction!(load, module)?)?;
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
