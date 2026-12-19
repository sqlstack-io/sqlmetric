//! Exit codes.

/// The project has errors.
pub(crate) const PROJECT_INVALID: u8 = 1;

/// The project could not be read at all.
pub(crate) const LOAD_FAILURE: u8 = 2;

/// A name names nothing in the project.
pub(crate) const NOT_FOUND: u8 = 3;

/// The command line is not a valid `sqlmetric` command.
pub(crate) const USAGE_ERROR: u8 = 64;
