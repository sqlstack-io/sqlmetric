//! Finding and parsing the project's files.

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;

use crate::native::constants::{SEMANTIC_DIRECTORY, TOML_EXTENSION};
use crate::project::errors::LoadError;

/// The file at `path`, parsed as TOML into `T`.
pub(crate) fn read_toml<T: DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    let text = std::fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    toml::from_str(&text).map_err(|error| LoadError::Parse {
        path: path.to_path_buf(),
        message: error.to_string().trim_end().to_owned(),
    })
}

/// Every `.toml` file under `root/semantic`, at any depth, in path order.
pub(crate) fn semantic_files(root: &Path) -> Result<Vec<PathBuf>, LoadError> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut pending: Vec<PathBuf> = vec![root.join(SEMANTIC_DIRECTORY)];
    while let Some(directory) = pending.pop() {
        if !directory.is_dir() {
            continue;
        }
        let entries = std::fs::read_dir(&directory).map_err(|source| LoadError::Io {
            path: directory.clone(),
            source,
        })?;
        for entry in entries {
            let entry = entry.map_err(|source| LoadError::Io {
                path: directory.clone(),
                source,
            })?;
            let path = entry.path();
            let is_directory: bool = entry
                .file_type()
                .map_err(|source| LoadError::Io {
                    path: path.clone(),
                    source,
                })?
                .is_dir();
            if is_directory {
                pending.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| extension == TOML_EXTENSION)
            {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}
