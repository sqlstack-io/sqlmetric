//! `load_sqlbuild`: reads SQLBuild's compiled `target/semantic.json` into the IR.

use std::path::Path;

use crate::project::errors::LoadError;
use crate::project::models::LoadedProject;
use crate::sqlbuild::main::read_sqlbuild::read_sqlbuild;

/// Reads the `semantic.json` at `path`; each document lowers as the semantic file it names would.
pub fn load_sqlbuild(path: &Path) -> Result<LoadedProject, LoadError> {
    let text: String = std::fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    read_sqlbuild(&text, path)
}
