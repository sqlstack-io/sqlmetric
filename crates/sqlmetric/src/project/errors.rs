//! Errors that stop a project being read at all.

use std::path::PathBuf;

/// A project that could not be read: a missing file, or a file that does not parse.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The project root has no `sqlmetric.toml`.
    #[error("{0} has no sqlmetric.toml")]
    MissingProjectFile(PathBuf),
    /// A file could not be read.
    #[error("cannot read {path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// The reason.
        source: std::io::Error,
    },
    /// A file is not valid for its format.
    #[error("{path}: {message}")]
    Parse {
        /// The file.
        path: PathBuf,
        /// What is wrong, with its line where the parser knows it.
        message: String,
    },
}
